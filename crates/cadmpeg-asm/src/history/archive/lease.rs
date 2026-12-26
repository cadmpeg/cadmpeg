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
use crate::sab::{lex, Lexed, Record, ScanToken, SymStr, Token, TokenSlice};
use crate::stream_error::{StreamError, StreamFormat};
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
        let capacity = usize::try_from(meta.token_count())
            .map_err(|_| malformed("record token count exceeds the address space"))?;
        let mut tokens = Vec::with_capacity(capacity);
        let mut parts = SmallStrParts::default();
        let mut embedded = SmallStrParts::default();
        let mut embedded_len = None::<usize>;
        let width = self.archive.width;
        let mut pos = start;
        let mut depth = 0_usize;
        let mut name_done = false;
        let mut payload_start = true;
        let mut unresolved_ref = false;
        let mut flags = 0_u8;

        loop {
            if pos == end && depth == 0 && !parts.is_empty() {
                break;
            }
            let token_offset = pos;
            let (lexed, next) = lex(bytes, pos, width)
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
                    parts.push(text);
                }
                Lexed::Ident(raw) if !name_done => {
                    let text = raw.text().map_err(|error| {
                        MaterializeError::Malformed(CodecError::malformed(error))
                    })?;
                    parts.push(text);
                    name_done = true;
                    if parts.first() == Some("delta_state") {
                        return Err(malformed("leased record does not frame to its extent"));
                    }
                }
                Lexed::Ident(raw) => {
                    let identifier = raw.text().map_err(|error| {
                        MaterializeError::Malformed(CodecError::malformed(error))
                    })?;
                    if payload_start && parts.is_history_section_chain() {
                        embedded.push(identifier);
                        embedded_len = Some(embedded.len());
                    }
                    payload_start = false;
                    if !unresolved_ref {
                        flags |= TokenSlice::FLAG_HAS_PAYLOAD_IDENT;
                        if identifier == "nubs" || identifier == "nurbs" {
                            flags |= TokenSlice::FLAG_HAS_BSPLINE_MARKER;
                        }
                        tokens.push(Token::Ident(SymStr::intern(identifier)));
                    }
                }
                Lexed::SubIdent(raw) => {
                    let identifier = raw.text().map_err(|error| {
                        MaterializeError::Malformed(CodecError::malformed(error))
                    })?;
                    if payload_start && parts.is_history_section_chain() {
                        embedded.push(identifier);
                    } else {
                        payload_start = false;
                    }
                    if !unresolved_ref {
                        flags |= TokenSlice::FLAG_HAS_PAYLOAD_IDENT;
                        tokens.push(Token::SubIdent(SymStr::intern(identifier)));
                    }
                }
                Lexed::Str(value) => {
                    payload_start = false;
                    name_done = true;
                    if !unresolved_ref {
                        tokens.push(ScanToken::Str(value).into_token());
                    }
                }
                Lexed::Value(Token::SubtypeOpen) => {
                    payload_start = false;
                    depth += 1;
                    name_done = true;
                    if !unresolved_ref {
                        flags |= TokenSlice::FLAG_HAS_SUBTYPE_OPEN;
                        tokens.push(Token::SubtypeOpen);
                    }
                }
                Lexed::Value(Token::SubtypeClose) => {
                    payload_start = false;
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
                    payload_start = false;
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
                    payload_start = false;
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
        let name = match embedded_len {
            Some(len) => embedded.join_prefix(len),
            None => parts.join_all(),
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
        if let Ok(summary) = self.archive.chunk_of_meta(meta, index) {
            return Ok(summary);
        }
        if u64_from_index(index) >= u64::from(meta.chunk_count()) {
            return Ok(None);
        }
        let (start, end) = Self::extent(meta).ok_or(MaterializeError::UnknownRevision)?;
        let Some(bytes) = self.bytes.get(..end) else {
            return Ok(None);
        };
        let width = self.archive.width;
        let mut pos = start;
        let mut depth = 0_usize;
        let mut name_done = false;
        let mut chunk = 0_usize;
        while pos < end {
            let (lexed, next) = lex(bytes, pos, width)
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

/// Stack-backed name-part buffer avoiding per-record heap allocations when
/// materializing leased records (falls back to a `Vec` only beyond 8 parts).
#[derive(Default)]
struct SmallStrParts<'a> {
    inline: [&'a str; 8],
    inline_len: usize,
    overflow: Vec<&'a str>,
}

impl<'a> SmallStrParts<'a> {
    #[inline]
    fn push(&mut self, part: &'a str) {
        if self.overflow.is_empty() && self.inline_len < self.inline.len() {
            self.inline[self.inline_len] = part;
            self.inline_len += 1;
        } else {
            if self.overflow.is_empty() {
                self.overflow.reserve(self.inline_len + 4);
                self.overflow
                    .extend_from_slice(&self.inline[..self.inline_len]);
            }
            self.overflow.push(part);
        }
    }

    #[inline]
    fn as_slice(&self) -> &[&'a str] {
        if self.overflow.is_empty() {
            &self.inline[..self.inline_len]
        } else {
            &self.overflow
        }
    }

    #[inline]
    fn is_empty(&self) -> bool {
        self.as_slice().is_empty()
    }

    #[inline]
    fn len(&self) -> usize {
        self.as_slice().len()
    }

    #[inline]
    fn first(&self) -> Option<&'a str> {
        self.as_slice().first().copied()
    }

    #[inline]
    fn is_history_section_chain(&self) -> bool {
        matches!(
            self.as_slice(),
            ["End", "of", "ASM" | "ACIS", "History", "Section"]
        )
    }

    fn join_all(&self) -> String {
        Self::join_slice(self.as_slice())
    }

    fn join_prefix(&self, len: usize) -> String {
        let slice = self.as_slice();
        Self::join_slice(slice.get(..len).unwrap_or_default())
    }

    fn join_slice(parts: &[&str]) -> String {
        match parts {
            [] => String::new(),
            [only] => (*only).to_owned(),
            many => {
                let total = many
                    .iter()
                    .map(|p| p.len())
                    .sum::<usize>()
                    .checked_add(many.len() - 1)
                    .unwrap_or(0);
                let mut out = String::with_capacity(total);
                for (index, part) in many.iter().enumerate() {
                    if index > 0 {
                        out.push('-');
                    }
                    out.push_str(part);
                }
                out
            }
        }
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
