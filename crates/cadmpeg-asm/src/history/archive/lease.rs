// SPDX-License-Identifier: Apache-2.0
//! Validated pairing of a [`RawSabArchive`] with its stream bytes, batch
//! binding, and budgeted single-record materialization.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::fmt;
use std::sync::Arc;

use super::ids::{ArchiveRecordId, ArchiveRecordKey, ArchiveRevisions, SlotId};
use super::ledger::{ExecutionAuthority, MemoryLedger, MemoryReservation};
use super::raw::{fingerprint, RawSabArchive, RevisionMeta};
use super::summary::ChunkSummary;
use crate::history::DeltaStateView;
use crate::kernel_header::RefWidth;
use crate::sab::{
    lex, Extent, Lexed, Record, RecordScan, RecordScanner, RecordSink, ScanToken, SymStr, Token,
    TokenSlice,
};
use crate::stream_error::StreamError;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::CodecError;

/// Decoded token and owned-string bytes above which only
/// [`ExecutionAuthority::GlobalCoordinator`] materializes one record, and
/// only as a mandatory reservation.
// resource-cap: MAX_MATERIALIZED_RECORD_BYTES = N
pub const MAX_MATERIALIZED_RECORD_BYTES: u64 = 256 << 20;

/// Why a record did not materialize.
#[derive(Debug)]
#[non_exhaustive]
pub enum MaterializeError {
    /// The handle names a revision of another archive.
    ForeignArchive,
    /// The handle names no revision of the archive.
    UnknownRevision,
    /// The ledger did not hold the record's decoded bytes; nothing was
    /// allocated.
    ReservationDenied {
        /// Decoded token and owned-string bytes the record needs.
        requested: u64,
    },
    /// The leased bytes do not frame to the indexed record.
    Malformed(CodecError),
}

impl fmt::Display for MaterializeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ForeignArchive => f.write_str("the record handle names another archive"),
            Self::UnknownRevision => f.write_str("the record handle names no archived revision"),
            Self::ReservationDenied { requested } => write!(
                f,
                "the memory ledger refused {requested} bytes of decoded record tokens"
            ),
            Self::Malformed(error) => write!(f, "the leased record does not frame: {error}"),
        }
    }
}

impl std::error::Error for MaterializeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Malformed(error) => Some(error),
            _ => None,
        }
    }
}

fn malformed(reason: &str) -> MaterializeError {
    MaterializeError::Malformed(CodecError::malformed(reason))
}

/// Read-only record materialized from an archive and bound to its
/// [`ArchiveRecordId`]. It exposes the record immutably only; converting it
/// to a mutable record consumes it and strips the identity, so a mutated
/// record can never poison an archive-keyed cache.
#[derive(Debug)]
pub struct ArchivedRecord {
    id: ArchiveRecordId,
    record: Record,
    reservation: MemoryReservation,
}

impl ArchivedRecord {
    /// The archive identity of the record.
    #[must_use]
    pub const fn id(&self) -> ArchiveRecordId {
        self.id
    }

    /// The record, with its index the entity slot and its references
    /// resolved to slots.
    #[must_use]
    pub const fn as_record(&self) -> &Record {
        &self.record
    }

    /// Bytes the record holds in its ledger while it lives.
    #[must_use]
    pub fn reserved_bytes(&self) -> u64 {
        self.reservation.bytes()
    }

    /// The record without its archive identity or ledger reservation.
    #[must_use]
    pub fn into_untracked_record(self) -> Record {
        self.record
    }
}

/// Batch of records materialized from one [`BoundRevisions`] into a shared
/// [`Token`] slab under one [`MemoryReservation`].
#[derive(Debug)]
pub struct MaterializedBatch {
    records: Vec<Record>,
    reservation: Option<MemoryReservation>,
}

impl MaterializedBatch {
    /// The materialized records in batch position order.
    #[must_use]
    pub fn records(&self) -> &[Record] {
        &self.records
    }

    /// Bytes held in the ledger while this batch lives.
    #[must_use]
    pub fn reserved_bytes(&self) -> u64 {
        self.reservation
            .as_ref()
            .map_or(0, MemoryReservation::bytes)
    }
}

/// Validated pairing of one [`RawSabArchive`] with the stream bytes it
/// indexes.
#[derive(Clone, Copy, Debug)]
pub struct ArchiveLease<'a> {
    archive: &'a RawSabArchive,
    bytes: &'a [u8],
}

impl<'a> ArchiveLease<'a> {
    pub(super) fn new(archive: &'a RawSabArchive, bytes: &'a [u8]) -> Option<Self> {
        (u64_from_index(bytes.len()) == archive.byte_len
            && fingerprint(bytes) == archive.fingerprint)
            .then_some(Self { archive, bytes })
    }

    /// The leased archive.
    #[must_use]
    pub const fn archive(&self) -> &'a RawSabArchive {
        self.archive
    }

    /// The leased stream bytes.
    #[must_use]
    pub const fn bytes(&self) -> &'a [u8] {
        self.bytes
    }

    /// Bind a batch of this archive's revisions; `None` for a batch of
    /// another archive.
    #[must_use]
    pub fn bind<'l>(&'l self, batch: &'l ArchiveRevisions) -> Option<BoundRevisions<'l>> {
        (batch.archive == self.archive.key).then_some(BoundRevisions { lease: self, batch })
    }

    /// The stored bytes of the revision `key` names.
    #[must_use]
    pub fn record_bytes(&self, key: ArchiveRecordKey) -> Option<&'a [u8]> {
        let meta = self.archive.meta_of(key)?;
        Self::extent(meta).and_then(|(start, end)| self.bytes.get(start..end))
    }

    /// The states of the history as the shared history walks read them,
    /// record bytes borrowed from the lease.
    #[must_use]
    pub fn state_views(&self) -> Vec<DeltaStateView<'a>> {
        self.archive.state_views(self.bytes)
    }

    fn extent(meta: &RevisionMeta) -> Option<(usize, usize)> {
        let start = usize::try_from(meta.byte_start()).ok()?;
        let end = start.checked_add(usize::try_from(meta.byte_len()).ok()?)?;
        Some((start, end))
    }

    fn meta_checked(&self, key: ArchiveRecordKey) -> Result<&'a RevisionMeta, MaterializeError> {
        if key.archive != self.archive.key {
            return Err(MaterializeError::ForeignArchive);
        }
        self.archive
            .meta_of(key)
            .ok_or(MaterializeError::UnknownRevision)
    }

    /// Materialize the revision `key` names as a speculative worker: the
    /// ledger must hold its decoded bytes. Never charges a `DecodeContext`.
    pub fn materialize(
        &self,
        key: ArchiveRecordKey,
        ledger: &MemoryLedger,
    ) -> Result<ArchivedRecord, MaterializeError> {
        self.materialize_as(key, ledger, ExecutionAuthority::SpeculativeWorker)
    }

    /// Materialize the revision `key` names. The decoded token and
    /// owned-string bytes are reserved in `ledger` before any token is
    /// allocated. A speculative worker is refused when the ledger does not
    /// hold them or they exceed [`MAX_MATERIALIZED_RECORD_BYTES`]; the global
    /// coordinator reserves them as mandatory. The record keeps its exact
    /// stream offset and length, takes its slot as index, and has its
    /// non-negative references resolved to slots.
    pub fn materialize_as(
        &self,
        key: ArchiveRecordKey,
        ledger: &MemoryLedger,
        authority: ExecutionAuthority,
    ) -> Result<ArchivedRecord, MaterializeError> {
        let meta = self.meta_checked(key)?;
        let requested = meta.materialization_bytes();
        let reservation = match authority {
            ExecutionAuthority::SpeculativeWorker => (requested <= MAX_MATERIALIZED_RECORD_BYTES)
                .then(|| ledger.try_reserve(requested))
                .flatten()
                .ok_or(MaterializeError::ReservationDenied { requested })?,
            ExecutionAuthority::GlobalCoordinator => ledger
                .try_reserve(requested)
                .unwrap_or_else(|| ledger.reserve_mandatory(requested)),
        };
        Ok(ArchivedRecord {
            id: ArchiveRecordId {
                archive: key.archive,
                revision: key.revision,
            },
            record: self.own_record(meta)?,
            reservation,
        })
    }

    /// The records of the revisions `keys` name, in `keys` order, each as
    /// [`Self::materialize_as`] reads it without its identity's ledger
    /// reservation, and `None` where it refuses the key. The records share
    /// one [`Token`] slab. The ledger holds the decoded bytes of all of them
    /// while they are read; a speculative worker that it refuses that sum
    /// reads them one at a time.
    #[must_use]
    pub fn materialize_untracked(
        &self,
        keys: &[ArchiveRecordKey],
        ledger: &MemoryLedger,
        authority: ExecutionAuthority,
    ) -> Vec<Option<(ArchiveRecordId, Record)>> {
        let one_at_a_time = || {
            keys.iter()
                .map(|&key| {
                    let archived = self.materialize_as(key, ledger, authority).ok()?;
                    Some((archived.id(), archived.into_untracked_record()))
                })
                .collect()
        };
        let mut metas = Vec::with_capacity(keys.len());
        let mut total_bytes = 0_u64;
        let mut total_tokens = 0_u32;
        for &key in keys {
            let meta = self.meta_checked(key).ok().filter(|meta| {
                authority == ExecutionAuthority::GlobalCoordinator
                    || meta.materialization_bytes() <= MAX_MATERIALIZED_RECORD_BYTES
            });
            if let Some(meta) = meta {
                let (Some(bytes), Some(tokens)) = (
                    total_bytes.checked_add(meta.materialization_bytes()),
                    total_tokens.checked_add(meta.token_count()),
                ) else {
                    return one_at_a_time();
                };
                total_bytes = bytes;
                total_tokens = tokens;
            }
            metas.push(meta);
        }
        let reservation = match authority {
            ExecutionAuthority::SpeculativeWorker => match ledger.try_reserve(total_bytes) {
                Some(reservation) => reservation,
                None => return one_at_a_time(),
            },
            ExecutionAuthority::GlobalCoordinator => ledger
                .try_reserve(total_bytes)
                .unwrap_or_else(|| ledger.reserve_mandatory(total_bytes)),
        };
        let Ok(capacity) = usize::try_from(total_tokens) else {
            return one_at_a_time();
        };
        let mut slab = Vec::with_capacity(capacity);
        let spans: Vec<_> = keys
            .iter()
            .zip(metas)
            .map(|(&key, meta)| {
                let tok_start = slab.len();
                let span = meta.and_then(|meta| {
                    let (record, flags) = self.read_record(meta, &mut slab).ok()?;
                    let tok_start = u32::try_from(tok_start).ok()?;
                    let tok_len = u32::try_from(slab.len()).ok()?.checked_sub(tok_start)?;
                    Some((key, record, tok_start, tok_len, flags))
                });
                if span.is_none() {
                    slab.truncate(tok_start);
                }
                span
            })
            .collect();
        let slab: Option<Arc<[Token]>> = (!slab.is_empty()).then(|| Arc::from(slab));
        drop(reservation);
        spans
            .into_iter()
            .map(|span| {
                let (key, mut record, tok_start, tok_len, flags) = span?;
                if let (Some(slab), 1..) = (&slab, tok_len) {
                    record.tokens =
                        TokenSlice::from_slab_parts(Arc::clone(slab), tok_start, tok_len, flags);
                }
                Some((
                    ArchiveRecordId {
                        archive: key.archive,
                        revision: key.revision,
                    },
                    record,
                ))
            })
            .collect()
    }

    /// The record of `meta` over tokens of its own.
    fn own_record(&self, meta: &RevisionMeta) -> Result<Record, MaterializeError> {
        let capacity = usize::try_from(meta.token_count())
            .map_err(|_| malformed("record token count exceeds the address space"))?;
        let mut tokens = Vec::with_capacity(capacity);
        let (mut record, flags) = self.read_record(meta, &mut tokens)?;
        record.tokens = match u32::try_from(tokens.len()) {
            Ok(0) => TokenSlice::empty(),
            Ok(count) => TokenSlice::from_slab_parts(tokens.into(), 0, count, flags),
            Err(_) => TokenSlice::from_vec(tokens),
        };
        Ok(record)
    }

    /// Append the tokens of the record of `meta` to `tokens`. Gives the record
    /// without its tokens, and the summary flags of the tokens.
    fn read_record(
        &self,
        meta: &RevisionMeta,
        tokens: &mut Vec<Token>,
    ) -> Result<(Record, u8), MaterializeError> {
        let (start, end) =
            Self::extent(meta).ok_or_else(|| malformed("record extent overflows"))?;
        let mut sink = SlotSink {
            lease: self,
            tokens,
            flags: 0,
            unplaced: false,
        };
        let scan = RecordScanner::new(self.bytes, start..end, self.archive.width, Extent::OpenEnd)
            .and_then(|mut scanner| {
                scanner.scan_after(start, usize::from(meta.header_len()), &mut sink)
            })
            .map_err(|error| MaterializeError::Malformed(CodecError::malformed(error)))?;
        if scan != (RecordScan::Record { end }) {
            return Err(malformed("leased record does not frame to its extent"));
        }
        if sink.unplaced {
            return Err(malformed("leased record names an unplaced revision"));
        }
        let index = meta
            .resolved_slot()
            .index()
            .ok_or_else(|| malformed("record slot exceeds the address space"))?;
        let record = Record {
            index,
            name: self.archive.kind_name(meta.kind()).to_owned(),
            tokens: TokenSlice::empty(),
            offset: start,
            len: end
                .checked_sub(start)
                .ok_or_else(|| malformed("record extent is inverted"))?,
        };
        Ok((record, TokenSlice::summary(sink.flags)))
    }

    fn resolve(&self, revision: i64) -> Option<SlotId> {
        *self
            .archive
            .rev_to_slot
            .get(usize::try_from(revision).ok()?)?
    }

    /// A nonblocking cursor over the payload tokens of the revision `key`
    /// names, references resolved to slots. It allocates per token only.
    #[must_use]
    pub fn cursor(&self, key: ArchiveRecordKey) -> Option<TokenCursor<'a>> {
        self.payload_cursor(self.archive.meta_of(key)?)
    }

    fn payload_cursor(&self, meta: &RevisionMeta) -> Option<TokenCursor<'a>> {
        let (start, end) = Self::extent(meta)?;
        let payload = start.checked_add(usize::from(meta.header_len()))?;
        Some(TokenCursor::new(*self, payload, end, payload > start))
    }

    /// A nonblocking cursor over the payload tokens of the byte span
    /// `start..end`, which starts inside a payload.
    #[must_use]
    pub fn span_cursor(&self, start: u64, end: u64) -> Option<TokenCursor<'a>> {
        let start = usize::try_from(start).ok()?;
        let end = usize::try_from(end).ok()?;
        (start <= end && end <= self.bytes.len()).then(|| TokenCursor::new(*self, start, end, true))
    }

    /// Chunk `index` of a revision, answered from the archive summary where
    /// it holds the record and by streaming its bytes otherwise.
    pub fn chunk(
        &self,
        key: ArchiveRecordKey,
        index: usize,
    ) -> Result<Option<ChunkSummary>, MaterializeError> {
        let meta = self.meta_checked(key)?;
        if index == 0 {
            if let Some(chunk_ref) = meta.chunk0() {
                return Ok(Some(ChunkSummary::Ref(chunk_ref)));
            }
        }
        if let Ok(summary) = self.archive.chunk_of_meta(meta, index) {
            return Ok(summary);
        }
        if u64_from_index(index) >= u64::from(meta.chunk_count()) {
            return Ok(None);
        }
        let mut chunks = self
            .payload_cursor(meta)
            .ok_or(MaterializeError::UnknownRevision)?
            .filter(|token| !matches!(token, Ok(Token::Ident(_) | Token::SubIdent(_))));
        for _ in 0..index {
            if let Some(Err(error)) = chunks.next() {
                return Err(MaterializeError::Malformed(CodecError::malformed(error)));
            }
        }
        chunks
            .next()
            .transpose()
            .map(|token| token.as_ref().map(ChunkSummary::of_raw))
            .map_err(|error| MaterializeError::Malformed(CodecError::malformed(error)))
    }
}

/// The payload of one leased record, its references resolved to slots.
struct SlotSink<'s, 'a> {
    lease: &'s ArchiveLease<'a>,
    tokens: &'s mut Vec<Token>,
    flags: u8,
    /// Whether a reference names a revision without a slot.
    unplaced: bool,
}

impl<'b> RecordSink<'b> for SlotSink<'_, '_> {
    type Refusal = StreamError;

    #[inline]
    fn token(&mut self, token: ScanToken<'b>) {
        let mut token = token.into_token();
        if let Token::Ref(reference @ 0..) = &mut token {
            match self.lease.resolve(*reference) {
                Some(slot) => *reference = slot.get(),
                None => self.unplaced = true,
            }
        }
        self.flags |= TokenSlice::flags_of(&token);
        self.tokens.push(token);
    }

    fn subtype_depth(&mut self, _depth: usize) -> Result<(), StreamError> {
        Ok(())
    }
}

/// Validated binding of an [`ArchiveRevisions`] batch to an
/// [`ArchiveLease`]. Records materialize strictly by position
/// `0..self.len()` inside the batch; no API takes a bare revision.
#[derive(Clone, Copy, Debug)]
pub struct BoundRevisions<'a> {
    lease: &'a ArchiveLease<'a>,
    batch: &'a ArchiveRevisions,
}

impl<'a> BoundRevisions<'a> {
    /// Number of revisions in the batch.
    #[must_use]
    pub fn len(&self) -> usize {
        self.batch.len()
    }

    /// Whether the batch holds no revision.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.batch.is_empty()
    }

    /// The lease the batch is bound to.
    #[must_use]
    pub const fn lease(&self) -> &'a ArchiveLease<'a> {
        self.lease
    }

    pub(super) const fn batch(&self) -> &'a ArchiveRevisions {
        self.batch
    }

    /// The checked handle of the revision at `pos`.
    #[must_use]
    pub fn key_at(&self, pos: usize) -> Option<ArchiveRecordKey> {
        self.batch.key_at(pos)
    }

    /// Metadata of the revision at `pos`.
    #[must_use]
    pub fn meta_at(&self, pos: usize) -> Option<&'a RevisionMeta> {
        self.lease.archive.meta_of(self.batch.key_at(pos)?)
    }

    /// The entity slot of the revision at `pos`.
    #[must_use]
    pub fn slot_at(&self, pos: usize) -> Option<SlotId> {
        self.meta_at(pos).map(RevisionMeta::resolved_slot)
    }

    /// Materialize the revision at `pos` as a speculative worker.
    pub fn materialize_at(
        &self,
        pos: usize,
        ledger: &MemoryLedger,
    ) -> Result<ArchivedRecord, MaterializeError> {
        self.materialize_at_as(pos, ledger, ExecutionAuthority::SpeculativeWorker)
    }

    /// Materialize the revision at `pos` under `authority`.
    pub fn materialize_at_as(
        &self,
        pos: usize,
        ledger: &MemoryLedger,
        authority: ExecutionAuthority,
    ) -> Result<ArchivedRecord, MaterializeError> {
        let key = self
            .batch
            .key_at(pos)
            .ok_or(MaterializeError::UnknownRevision)?;
        self.lease.materialize_as(key, ledger, authority)
    }

    /// Materialize every revision of this batch into one shared [`Token`] slab
    /// under one [`MemoryReservation`].
    pub fn materialize_all_as(
        &self,
        ledger: &MemoryLedger,
        authority: ExecutionAuthority,
    ) -> Result<MaterializedBatch, MaterializeError> {
        let count = self.len();
        if count == 0 {
            return Ok(MaterializedBatch {
                records: Vec::new(),
                reservation: None,
            });
        }
        let mut total_requested = 0_u64;
        let mut total_tokens = 0_usize;
        let mut overflow_slab = false;
        for pos in 0..count {
            let key = self
                .batch
                .key_at(pos)
                .ok_or(MaterializeError::UnknownRevision)?;
            let meta = self.lease.meta_checked(key)?;
            let requested = meta.materialization_bytes();
            if authority == ExecutionAuthority::SpeculativeWorker
                && requested > MAX_MATERIALIZED_RECORD_BYTES
            {
                return Err(MaterializeError::ReservationDenied { requested });
            }
            total_requested = total_requested
                .checked_add(requested)
                .ok_or_else(|| malformed("batch materialization bytes overflow"))?;
            let tok_len = usize::try_from(meta.token_count())
                .map_err(|_| malformed("record token count exceeds the address space"))?;
            match total_tokens.checked_add(tok_len) {
                Some(sum) => total_tokens = sum,
                None => overflow_slab = true,
            }
        }
        if u32::try_from(total_tokens).is_err() {
            overflow_slab = true;
        }
        let reservation =
            match authority {
                ExecutionAuthority::SpeculativeWorker => ledger
                    .try_reserve(total_requested)
                    .ok_or(MaterializeError::ReservationDenied {
                        requested: total_requested,
                    })?,
                ExecutionAuthority::GlobalCoordinator => ledger
                    .try_reserve(total_requested)
                    .unwrap_or_else(|| ledger.reserve_mandatory(total_requested)),
            };

        let metas =
            (0..count).map(|pos| self.meta_at(pos).ok_or(MaterializeError::UnknownRevision));
        let records = if overflow_slab {
            metas
                .map(|meta| self.lease.own_record(meta?))
                .collect::<Result<Vec<_>, _>>()?
        } else {
            let mut slab = Vec::with_capacity(total_tokens);
            let mut read = Vec::with_capacity(count);
            for meta in metas {
                let first = slab.len();
                let (record, flags) = self.lease.read_record(meta?, &mut slab)?;
                let part = u32::try_from(first)
                    .ok()
                    .zip(u32::try_from(slab.len()).ok())
                    .and_then(|(first, end)| end.checked_sub(first).map(|len| (first, len)))
                    .ok_or_else(|| malformed("batch token slab exceeds u32 index space"))?;
                read.push((record, part, flags));
            }
            let slab: Arc<[Token]> = slab.into();
            read.into_iter()
                .map(|(mut record, (first, len), flags)| {
                    if len > 0 {
                        record.tokens =
                            TokenSlice::from_slab_parts(Arc::clone(&slab), first, len, flags);
                    }
                    record
                })
                .collect()
        };
        Ok(MaterializedBatch {
            records,
            reservation: Some(reservation),
        })
    }
}

/// Nonblocking cursor over the payload tokens of one leased byte span. It
/// reads one token per step straight from the stream, resolves non-negative
/// references to slots, and holds no lock and no token buffer, so an
/// oversized record or subtype definition is read without materializing it.
#[derive(Clone, Debug)]
pub struct TokenCursor<'a> {
    lease: ArchiveLease<'a>,
    pos: usize,
    end: usize,
    name_done: bool,
    done: bool,
}

impl<'a> TokenCursor<'a> {
    fn new(lease: ArchiveLease<'a>, start: usize, end: usize, in_payload: bool) -> Self {
        Self {
            lease,
            pos: start,
            end,
            name_done: in_payload,
            done: false,
        }
    }

    fn width(&self) -> RefWidth {
        self.lease.archive.width
    }
}

impl Iterator for TokenCursor<'_> {
    type Item = Result<Token, StreamError>;

    fn next(&mut self) -> Option<Self::Item> {
        let bytes = self.lease.bytes.get(..self.end)?;
        loop {
            if self.done || self.pos >= self.end {
                return None;
            }
            let (lexed, next) = match lex(bytes, self.pos, self.width()) {
                Ok(lexed) => lexed,
                Err(error) => {
                    self.done = true;
                    return Some(Err(error));
                }
            };
            self.pos = next;
            let token = match lexed {
                Lexed::Terminator => {
                    self.done = true;
                    return None;
                }
                Lexed::SubIdent(_) if !self.name_done => continue,
                Lexed::Ident(_) if !self.name_done => {
                    self.name_done = true;
                    continue;
                }
                Lexed::Ident(raw) => match raw.text() {
                    Ok(name) => Token::Ident(SymStr::intern(name)),
                    Err(error) => return Some(Err(error)),
                },
                Lexed::SubIdent(raw) => match raw.text() {
                    Ok(name) => Token::SubIdent(SymStr::intern(name)),
                    Err(error) => return Some(Err(error)),
                },
                Lexed::Str(value) => {
                    self.name_done = true;
                    Token::Str(value.into_owned())
                }
                Lexed::Value(Token::Ref(reference)) if reference >= 0 => {
                    self.name_done = true;
                    match self.lease.resolve(reference) {
                        Some(slot) => Token::Ref(slot.get()),
                        None => Token::Ref(reference),
                    }
                }
                Lexed::Value(value) => {
                    self.name_done = true;
                    value
                }
            };
            return Some(Ok(token));
        }
    }
}
