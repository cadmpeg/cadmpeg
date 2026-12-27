// SPDX-License-Identifier: Apache-2.0
//! Validated pairing of a [`RawSabArchive`] with its stream bytes, batch
//! binding, and budgeted single-record materialization.

use std::fmt;
use std::sync::Arc;

use super::ids::{ArchiveRecordId, ArchiveRecordKey, ArchiveRevisions, SlotId};
use super::ledger::{ExecutionAuthority, MemoryLedger, MemoryReservation};
use super::raw::{fingerprint, RawSabArchive, RevisionMeta};
use super::summary::ChunkSummary;
use crate::history::DeltaStateView;
use crate::kernel_header::RefWidth;
use crate::sab::{lex, lex_fast, Lexed, Record, ScanToken, SymStr, Token, TokenSlice};
use crate::stream_error::{StreamError, StreamFormat};
use cadmpeg_core::decode::{u64_from_index, View};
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
        let capacity = usize::try_from(meta.token_count())
            .map_err(|_| malformed("record token count exceeds the address space"))?;
        let mut tokens = Vec::with_capacity(capacity);
        let (start, end, flags) = match self.archive.width {
            RefWidth::Four => self.lex_record_into::<false>(meta, &mut tokens)?,
            RefWidth::Eight => self.lex_record_into::<true>(meta, &mut tokens)?,
        };
        let name = self.archive.kind_name(meta.kind()).to_owned();
        let token_slice = if tokens.is_empty() {
            TokenSlice::empty()
        } else if let Ok(len_u32) = u32::try_from(tokens.len()) {
            TokenSlice::from_slab_parts(Arc::<[Token]>::from(tokens), 0, len_u32, flags)
        } else {
            TokenSlice::from_vec(tokens)
        };
        let index = meta
            .resolved_slot()
            .index()
            .ok_or_else(|| malformed("record slot exceeds the address space"))?;
        Ok(ArchivedRecord {
            id: ArchiveRecordId {
                archive: key.archive,
                revision: key.revision,
            },
            record: Record {
                index,
                name,
                tokens: token_slice,
                offset: start,
                len: end - start,
            },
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
                let lexed = match self.archive.width {
                    RefWidth::Four => self.lex_record_into::<false>(meta?, &mut slab),
                    RefWidth::Eight => self.lex_record_into::<true>(meta?, &mut slab),
                };
                let span = lexed.ok().and_then(|(start, end, flags)| {
                    let index = meta?.resolved_slot().index()?;
                    let tok_start = u32::try_from(tok_start).ok()?;
                    let tok_len = u32::try_from(slab.len()).ok()?.checked_sub(tok_start)?;
                    Some((
                        key,
                        meta?.kind(),
                        index,
                        start,
                        end,
                        tok_start,
                        tok_len,
                        flags,
                    ))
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
                let (key, kind, index, start, end, tok_start, tok_len, flags) = span?;
                let tokens = match &slab {
                    Some(slab) if tok_len > 0 => {
                        TokenSlice::from_slab_parts(Arc::clone(slab), tok_start, tok_len, flags)
                    }
                    _ => TokenSlice::empty(),
                };
                let record = Record {
                    index,
                    name: self.archive.kind_name(kind).to_owned(),
                    tokens,
                    offset: start,
                    len: end - start,
                };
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

    fn lex_record_into<const WIDE: bool>(
        &self,
        meta: &RevisionMeta,
        tokens: &mut Vec<Token>,
    ) -> Result<(usize, usize, u8), MaterializeError> {
        #[inline]
        fn read_int_fast<const WIDE: bool>(bytes: &[u8], pos: usize) -> Option<i64> {
            if WIDE {
                View::i64_le_at(bytes, pos)
            } else {
                View::i32_le_at(bytes, pos).map(i64::from)
            }
        }
        let int_bytes: usize = if WIDE { 8 } else { 4 };
        let (start, end) =
            Self::extent(meta).ok_or_else(|| malformed("record extent overflows"))?;
        let Some(bytes) = self.bytes.get(..end) else {
            return Err(MaterializeError::Malformed(CodecError::malformed(
                StreamError {
                    format: StreamFormat::Binary,
                    offset: end,
                    reason: format!(
                        "record stream declares its end at byte {end}, but the stream holds {} bytes",
                        self.bytes.len()
                    ),
                },
            )));
        };
        let header_len = usize::from(meta.header_len());
        let (mut pos, mut name_done, mut first_part) =
            if header_len > 0 && start + header_len <= end {
                (start + header_len, true, Some(""))
            } else {
                (start, false, None::<&str>)
            };
        let mut depth = 0_usize;
        let mut unresolved_ref = false;
        let mut flags = 0_u8;

        loop {
            if pos == end && depth == 0 && first_part.is_some() {
                break;
            }
            let token_offset = pos;
            if name_done && pos < end {
                let tag = bytes[pos];
                let p = pos + 1;
                match tag {
                    0x0c => {
                        if let Some(reference) = read_int_fast::<WIDE>(bytes, p) {
                            pos = p + int_bytes;
                            if reference >= 0 {
                                if !unresolved_ref {
                                    match self.resolve(reference) {
                                        Some(slot) => {
                                            flags |= TokenSlice::FLAG_HAS_REF;
                                            tokens.push(Token::Ref(slot.get()));
                                        }
                                        None => {
                                            unresolved_ref = true;
                                        }
                                    }
                                }
                            } else if !unresolved_ref {
                                tokens.push(Token::Ref(reference));
                            }
                            continue;
                        }
                    }
                    0x04 => {
                        if let Some(v) = read_int_fast::<WIDE>(bytes, p) {
                            pos = p + int_bytes;
                            if !unresolved_ref {
                                tokens.push(Token::Long(v));
                            }
                            continue;
                        }
                    }
                    0x15 => {
                        if let Some(v) = read_int_fast::<WIDE>(bytes, p) {
                            pos = p + int_bytes;
                            if !unresolved_ref {
                                tokens.push(Token::Enum(v));
                            }
                            continue;
                        }
                    }
                    0x06 => {
                        if let Some(v) = View::f64_le_at(bytes, p) {
                            pos = p + 8;
                            if !unresolved_ref {
                                tokens.push(Token::Double(v));
                            }
                            continue;
                        }
                    }
                    0x0a => {
                        pos = p;
                        if !unresolved_ref {
                            tokens.push(Token::True);
                        }
                        continue;
                    }
                    0x0b => {
                        pos = p;
                        if !unresolved_ref {
                            tokens.push(Token::False);
                        }
                        continue;
                    }
                    0x0f => {
                        pos = p;
                        depth += 1;
                        if !unresolved_ref {
                            flags |= TokenSlice::FLAG_HAS_SUBTYPE_OPEN;
                            tokens.push(Token::SubtypeOpen);
                        }
                        continue;
                    }
                    0x10 => {
                        pos = p;
                        let Some(next_depth) = depth.checked_sub(1) else {
                            return Err(MaterializeError::Malformed(CodecError::malformed(
                                StreamError {
                                    format: StreamFormat::Binary,
                                    offset: token_offset,
                                    reason: "record closes an unopened subtype scope".to_string(),
                                },
                            )));
                        };
                        depth = next_depth;
                        if !unresolved_ref {
                            tokens.push(Token::SubtypeClose);
                        }
                        continue;
                    }
                    0x11 => {
                        pos = p;
                        if depth == 0 {
                            break;
                        }
                        return Err(MaterializeError::Malformed(CodecError::malformed(
                            StreamError {
                                format: StreamFormat::Binary,
                                offset: token_offset,
                                reason: "record terminates inside a subtype scope".to_string(),
                            },
                        )));
                    }
                    0x13 | 0x14 => {
                        if let Some(coords) = View::f64s_le_at(bytes, p) {
                            pos = p + 24;
                            if !unresolved_ref {
                                tokens.push(if tag == 0x13 {
                                    Token::Position(coords)
                                } else {
                                    Token::Vector3(coords)
                                });
                            }
                            continue;
                        }
                    }
                    0x0d | 0x0e => {
                        if let Some(&len_byte) = bytes.get(p) {
                            let len = usize::from(len_byte);
                            let ident_start = p + 1;
                            if let Some(slice) = bytes.get(ident_start..ident_start + len) {
                                pos = ident_start + len;
                                let sym = SymStr::intern_bytes(slice).map_err(|error| {
                                    MaterializeError::Malformed(CodecError::malformed(
                                        StreamError {
                                            format: StreamFormat::Binary,
                                            offset: ident_start + error.valid_up_to(),
                                            reason: format!(
                                                "payload for tag {tag:#04x} is not valid UTF-8"
                                            ),
                                        },
                                    ))
                                })?;
                                if !unresolved_ref {
                                    flags |= TokenSlice::FLAG_HAS_PAYLOAD_IDENT;
                                    if tag == 0x0d {
                                        if slice == b"nubs" || slice == b"nurbs" {
                                            flags |= TokenSlice::FLAG_HAS_BSPLINE_MARKER;
                                        }
                                        tokens.push(Token::Ident(sym));
                                    } else {
                                        tokens.push(Token::SubIdent(sym));
                                    }
                                }
                                continue;
                            }
                        }
                    }
                    _ => {}
                }
            }
            let (lexed, next) = lex_fast::<WIDE>(bytes, pos)
                .map_err(|error| MaterializeError::Malformed(CodecError::malformed(error)))?;
            pos = next;
            match lexed {
                Lexed::Terminator if depth == 0 => break,
                Lexed::Terminator => {
                    return Err(MaterializeError::Malformed(CodecError::malformed(
                        StreamError {
                            format: StreamFormat::Binary,
                            offset: token_offset,
                            reason: "record terminates inside a subtype scope".to_string(),
                        },
                    )));
                }
                Lexed::SubIdent(raw) if !name_done => {
                    let text = raw.text().map_err(|error| {
                        MaterializeError::Malformed(CodecError::malformed(error))
                    })?;
                    if first_part.is_none() {
                        first_part = Some(text);
                    }
                }
                Lexed::Ident(raw) if !name_done => {
                    let text = raw.text().map_err(|error| {
                        MaterializeError::Malformed(CodecError::malformed(error))
                    })?;
                    if first_part.is_none() {
                        first_part = Some(text);
                    }
                    name_done = true;
                    if first_part == Some("delta_state") {
                        return Err(malformed("leased record does not frame to its extent"));
                    }
                }
                Lexed::Ident(raw) => {
                    let sym = raw.intern().map_err(|error| {
                        MaterializeError::Malformed(CodecError::malformed(error))
                    })?;
                    if !unresolved_ref {
                        flags |= TokenSlice::FLAG_HAS_PAYLOAD_IDENT;
                        if raw.is_bspline_marker() {
                            flags |= TokenSlice::FLAG_HAS_BSPLINE_MARKER;
                        }
                        tokens.push(Token::Ident(sym));
                    }
                }
                Lexed::SubIdent(raw) => {
                    let sym = raw.intern().map_err(|error| {
                        MaterializeError::Malformed(CodecError::malformed(error))
                    })?;
                    if !unresolved_ref {
                        flags |= TokenSlice::FLAG_HAS_PAYLOAD_IDENT;
                        tokens.push(Token::SubIdent(sym));
                    }
                }
                Lexed::Str(value) => {
                    name_done = true;
                    if !unresolved_ref {
                        tokens.push(ScanToken::Str(value).into_token());
                    }
                }
                Lexed::Value(Token::SubtypeOpen) => {
                    depth += 1;
                    name_done = true;
                    if !unresolved_ref {
                        flags |= TokenSlice::FLAG_HAS_SUBTYPE_OPEN;
                        tokens.push(Token::SubtypeOpen);
                    }
                }
                Lexed::Value(Token::SubtypeClose) => {
                    let Some(next_depth) = depth.checked_sub(1) else {
                        return Err(MaterializeError::Malformed(CodecError::malformed(
                            StreamError {
                                format: StreamFormat::Binary,
                                offset: token_offset,
                                reason: "record closes an unopened subtype scope".to_string(),
                            },
                        )));
                    };
                    depth = next_depth;
                    if !unresolved_ref {
                        tokens.push(Token::SubtypeClose);
                    }
                }
                Lexed::Value(Token::Ref(reference)) if reference >= 0 => {
                    name_done = true;
                    if !unresolved_ref {
                        match self.resolve(reference) {
                            Some(slot) => {
                                flags |= TokenSlice::FLAG_HAS_REF;
                                tokens.push(Token::Ref(slot.get()));
                            }
                            None => {
                                unresolved_ref = true;
                            }
                        }
                    }
                }
                Lexed::Value(value) => {
                    name_done = true;
                    if !unresolved_ref {
                        tokens.push(value);
                    }
                }
            }
        }
        if pos != end {
            return Err(malformed("leased record does not frame to its extent"));
        }
        if unresolved_ref {
            return Err(malformed("leased record names an unplaced revision"));
        }
        if flags & TokenSlice::FLAG_HAS_PAYLOAD_IDENT == 0 {
            flags |= TokenSlice::FLAG_FLAT_CHUNKS;
        }
        Ok((start, end, flags))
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
        let meta = self.archive.meta_of(key)?;
        let (start, end) = Self::extent(meta)?;
        Some(TokenCursor::new(*self, start, end, false))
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
        let (start, end) = Self::extent(meta).ok_or(MaterializeError::UnknownRevision)?;
        match self.archive.width {
            RefWidth::Four => self.chunk_stream::<false>(start, end, meta.header_len(), index),
            RefWidth::Eight => self.chunk_stream::<true>(start, end, meta.header_len(), index),
        }
    }

    fn chunk_stream<const WIDE: bool>(
        &self,
        start: usize,
        end: usize,
        header_len: u16,
        index: usize,
    ) -> Result<Option<ChunkSummary>, MaterializeError> {
        let Some(bytes) = self.bytes.get(..end) else {
            return Ok(None);
        };
        let header_len = usize::from(header_len);
        let (mut pos, mut name_done) = if header_len > 0 && start + header_len <= end {
            (start + header_len, true)
        } else {
            (start, false)
        };
        let mut depth = 0_usize;
        let mut chunk = 0_usize;
        while pos < end {
            let (lexed, next) = lex_fast::<WIDE>(bytes, pos)
                .map_err(|error| MaterializeError::Malformed(CodecError::malformed(error)))?;
            pos = next;
            match lexed {
                Lexed::Terminator => return Ok(None),
                Lexed::SubIdent(_) if !name_done => {}
                Lexed::Ident(_) if !name_done => {
                    name_done = true;
                }
                Lexed::Ident(raw) | Lexed::SubIdent(raw) => {
                    // Validate UTF-8 identically to `TokenCursor` without interning.
                    if let Err(error) = raw.text() {
                        return Err(MaterializeError::Malformed(CodecError::malformed(error)));
                    }
                }
                Lexed::Str(_) => {
                    name_done = true;
                    if chunk == index {
                        return Ok(Some(ChunkSummary::Other));
                    }
                    chunk += 1;
                }
                Lexed::Value(value) => {
                    if matches!(value, Token::SubtypeOpen) {
                        name_done = true;
                        depth += 1;
                    } else if matches!(value, Token::SubtypeClose) {
                        if let Some(next_depth) = depth.checked_sub(1) {
                            depth = next_depth;
                        }
                    } else {
                        name_done = true;
                    }
                    if chunk == index {
                        let resolved = match value {
                            Token::Ref(reference) if reference >= 0 => {
                                match self.resolve(reference) {
                                    Some(slot) => Token::Ref(slot.get()),
                                    None => Token::Ref(reference),
                                }
                            }
                            other => other,
                        };
                        return Ok(Some(ChunkSummary::of_raw(&resolved)));
                    }
                    chunk += 1;
                }
            }
        }
        Ok(None)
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

        if overflow_slab {
            let mut records = Vec::with_capacity(count);
            for pos in 0..count {
                let key = self
                    .batch
                    .key_at(pos)
                    .ok_or(MaterializeError::UnknownRevision)?;
                let meta = self.lease.meta_checked(key)?;
                let capacity = usize::try_from(meta.token_count())
                    .map_err(|_| malformed("record token count exceeds the address space"))?;
                let mut tokens = Vec::with_capacity(capacity);
                let (start, end, flags) = match self.lease.archive.width {
                    RefWidth::Four => self.lease.lex_record_into::<false>(meta, &mut tokens)?,
                    RefWidth::Eight => self.lease.lex_record_into::<true>(meta, &mut tokens)?,
                };
                let token_slice = if tokens.is_empty() {
                    TokenSlice::empty()
                } else if let Ok(len_u32) = u32::try_from(tokens.len()) {
                    TokenSlice::from_slab_parts(Arc::<[Token]>::from(tokens), 0, len_u32, flags)
                } else {
                    TokenSlice::from_vec(tokens)
                };
                let index = meta
                    .resolved_slot()
                    .index()
                    .ok_or_else(|| malformed("record slot exceeds the address space"))?;
                records.push(Record {
                    index,
                    name: self.lease.archive.kind_name(meta.kind()).to_owned(),
                    tokens: token_slice,
                    offset: start,
                    len: end - start,
                });
            }
            return Ok(MaterializedBatch {
                records,
                reservation: Some(reservation),
            });
        }

        let mut slab_tokens = Vec::with_capacity(total_tokens);
        let mut spans: Vec<(u32, u32, u8, usize, String, usize, usize)> = Vec::with_capacity(count);
        match self.lease.archive.width {
            RefWidth::Four => self.lex_batch::<false>(&mut slab_tokens, &mut spans)?,
            RefWidth::Eight => self.lex_batch::<true>(&mut slab_tokens, &mut spans)?,
        }
        let slab: Option<Arc<[Token]>> =
            (!slab_tokens.is_empty()).then(|| Arc::<[Token]>::from(slab_tokens));
        let mut records = Vec::with_capacity(count);
        for (tok_start, tok_len, flags, index, name, offset, len) in spans {
            let tokens = match (&slab, tok_len) {
                (Some(slab), len_u32) if len_u32 > 0 => {
                    TokenSlice::from_slab_parts(Arc::clone(slab), tok_start, len_u32, flags)
                }
                _ => TokenSlice::empty(),
            };
            records.push(Record {
                index,
                name,
                tokens,
                offset,
                len,
            });
        }
        Ok(MaterializedBatch {
            records,
            reservation: Some(reservation),
        })
    }

    fn lex_batch<const WIDE: bool>(
        &self,
        slab_tokens: &mut Vec<Token>,
        spans: &mut Vec<(u32, u32, u8, usize, String, usize, usize)>,
    ) -> Result<(), MaterializeError> {
        for pos in 0..self.len() {
            let key = self
                .batch
                .key_at(pos)
                .ok_or(MaterializeError::UnknownRevision)?;
            let meta = self.lease.meta_checked(key)?;
            let tok_start = slab_tokens.len();
            let (start, end, flags) = self.lease.lex_record_into::<WIDE>(meta, slab_tokens)?;
            let tok_len = slab_tokens.len() - tok_start;
            let tok_start_u32 = u32::try_from(tok_start)
                .map_err(|_| malformed("batch token slab exceeds u32 index space"))?;
            let tok_len_u32 = u32::try_from(tok_len)
                .map_err(|_| malformed("record token count exceeds u32 index space"))?;
            let index = meta
                .resolved_slot()
                .index()
                .ok_or_else(|| malformed("record slot exceeds the address space"))?;
            spans.push((
                tok_start_u32,
                tok_len_u32,
                flags,
                index,
                self.lease.archive.kind_name(meta.kind()).to_owned(),
                start,
                end - start,
            ));
        }
        Ok(())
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
    depth: usize,
    name_done: bool,
    done: bool,
}

impl<'a> TokenCursor<'a> {
    fn new(lease: ArchiveLease<'a>, start: usize, end: usize, in_payload: bool) -> Self {
        Self {
            lease,
            pos: start,
            end,
            depth: 0,
            name_done: in_payload,
            done: false,
        }
    }

    /// Byte offset of the next token.
    #[must_use]
    pub const fn position(&self) -> usize {
        self.pos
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
                Lexed::Terminator if self.depth == 0 => {
                    self.done = true;
                    return None;
                }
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
                Lexed::Value(Token::SubtypeOpen) => {
                    self.name_done = true;
                    self.depth += 1;
                    Token::SubtypeOpen
                }
                Lexed::Value(Token::SubtypeClose) => {
                    if let Some(next) = self.depth.checked_sub(1) {
                        self.depth = next;
                    }
                    Token::SubtypeClose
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
