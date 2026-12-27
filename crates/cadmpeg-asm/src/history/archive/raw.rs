// SPDX-License-Identifier: Apache-2.0
//! [`RawSabArchive`]: the single-pass byte-backed index of one ASM history
//! stream.
//!
//! One pass over the stream frames every `delta_state` header, bulletin-board
//! chain, and record span, and indexes each revision without storing its
//! tokens: exact byte extent, resolved slot, token and owned-string counts,
//! tag-preserving reference and integer chunks, the two subtype-reference
//! grammars, and attribute layout. Revisions resolve to entity slots in two
//! validated stages that accept exactly the streams `dense_record_archive`
//! accepts. The pass runs on a task context resumed from the caller's
//! checkpoint, so the caller's context is never charged; the recorded
//! [`DecodeTrace`] replays the framing admission where the caller accepts it.

use std::collections::HashSet;
use std::ops::Range;

use super::ids::{ArchiveKey, ArchiveRecordKey, ArchiveRevisions, RevisionId, SlotId};
use super::lease::ArchiveLease;
use super::summary::{
    AttributeBase, BinderSubtypeMeta, ChunkClass, ChunkRef, ChunkSummary, NeedsMaterialization,
    RecordKindTag, SparseChunk,
};
use crate::history::{
    after_state_separator, delta_state_offsets, inserted_count_of_changes, read_delta_state,
    snapshot_revision_ids, BulletinBoardItem, DeltaStateHeader, DeltaStateView, EntityChange,
    StateRecordView, ACTIVE_DATA_END, HISTORY_SECTION_END,
};
use crate::kernel_header::RefWidth;
use crate::sab::{RecordScan, RecordScanner, RecordSink, ScanToken, Token};
use crate::stream_error::StreamFailure;
use crate::units::LEN_TO_MM;
use cadmpeg_core::decode::{
    index_from_u32, u64_from_index, DecodeArena, DecodeContext, DecodeTrace, DepthGuard,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::identity_hash::FastBuildHasher;

/// Byte length above which a revision keeps no chunk descriptors; structural
/// queries on it stream through an [`ArchiveLease`] instead.
// resource-cap: MAX_RECORD_DESCRIPTOR_BYTES = N
pub const MAX_RECORD_DESCRIPTOR_BYTES: u64 = 1 << 20;

/// Record heads whose reference and integer chunks the archive summarizes.
const SUMMARY_HEADS: [&str; 13] = [
    "vertex", "tvertex", "coedge", "tcoedge", "edge", "tedge", "body", "face", "loop", "shell",
    "subshell", "lump", "wire",
];

/// Compact `start..start + len` range into one of the archive's flat tables.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Span {
    start: u32,
    len: u32,
}

impl Span {
    fn between(start: usize, end: usize) -> Option<Self> {
        Some(Self {
            start: u32::try_from(start).ok()?,
            len: u32::try_from(end.checked_sub(start)?).ok()?,
        })
    }

    fn range(self) -> Range<usize> {
        let start = index_from_u32(self.start);
        let end = start.checked_add(index_from_u32(self.len)).unwrap_or(start);
        start..end
    }
}

/// Per-revision metadata of a [`RawSabArchive`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RevisionMeta {
    byte_start: u64,
    byte_len: u64,
    resolved_slot: SlotId,
    kind: RecordKindTag,
    token_count: u32,
    estimated_string_bytes: u32,
    chunk_count: u32,
    flags: u16,
    attr_layout: u8,
    attr_next: Option<SlotId>,
    attr_owner: Option<SlotId>,
    chunk0: Option<ChunkRef>,
    chunks: Span,
    refs: Span,
    geometry: Span,
    binder_defs: Span,
    binder_refs: Span,
}

impl RevisionMeta {
    /// A `tvertex` whose tolerance is neither unset nor a positive length.
    pub const INVALID_TVERTEX_TOL: u16 = 1 << 0;
    /// A `tedge` whose tolerance is not a positive length.
    pub const INVALID_TEDGE_TOL: u16 = 1 << 1;
    /// The record name has an empty head.
    pub const EMPTY_HEAD: u16 = 1 << 2;
    /// The payload opens a subtype scope.
    pub const HAS_SUBTYPE_OPEN: u16 = 1 << 3;
    /// Raw payload token 8, identifiers counted, is a negative reference.
    pub const RAW_TOKEN8_NEG_REF: u16 = 1 << 4;
    /// The record exceeds [`MAX_RECORD_DESCRIPTOR_BYTES`] (or the tolerance
    /// scratch); it keeps no chunk descriptors.
    pub const OVERSIZED_STREAMING: u16 = 1 << 5;
    /// The record is an attribute.
    pub const IS_ATTRIBUTE: u16 = 1 << 6;
    /// The archive holds the record's reference and integer chunks.
    pub const SUMMARIZED: u16 = 1 << 7;
    /// Chunk 1 is a non-negative `Token::Long`.
    const KEYED_CHUNK1: u16 = 1 << 8;

    /// Byte offset of the record in the stream.
    #[must_use]
    pub const fn byte_start(&self) -> u64 {
        self.byte_start
    }

    /// Byte length of the record including its terminator.
    #[must_use]
    pub const fn byte_len(&self) -> u64 {
        self.byte_len
    }

    /// The entity slot of the revision.
    #[must_use]
    pub const fn resolved_slot(&self) -> SlotId {
        self.resolved_slot
    }

    /// The interned record name.
    #[must_use]
    pub const fn kind(&self) -> RecordKindTag {
        self.kind
    }

    /// Number of payload tokens, identifiers included.
    #[must_use]
    pub const fn token_count(&self) -> u32 {
        self.token_count
    }

    /// Owned string bytes the record's name, strings, and identifiers take
    /// once materialized.
    #[must_use]
    pub const fn estimated_string_bytes(&self) -> u32 {
        self.estimated_string_bytes
    }

    /// Number of payload value chunks (`Record::chunk_len`).
    #[must_use]
    pub const fn chunk_count(&self) -> u32 {
        self.chunk_count
    }

    /// The `RevisionMeta::*` flag bits.
    #[must_use]
    pub const fn flags(&self) -> u16 {
        self.flags
    }

    /// Whether every bit of `flag` is set.
    #[must_use]
    pub const fn has(&self, flag: u16) -> bool {
        self.flags & flag == flag
    }

    /// Attribute layout of an attribute record.
    #[must_use]
    pub const fn attr_layout(&self) -> Option<AttributeBase> {
        AttributeBase::from_bits(self.attr_layout)
    }

    /// Chunk `0` when it is a `Token::Ref`, resolved to an entity slot if
    /// non-negative. Populated for every record regardless of `SUMMARY_HEADS`
    /// or `OVERSIZED_STREAMING`.
    #[must_use]
    pub const fn chunk0(&self) -> Option<ChunkRef> {
        self.chunk0
    }

    /// Range of the record's [`SparseChunk`]s in the archive's chunk table.
    #[must_use]
    pub fn chunk_range(&self) -> Range<usize> {
        self.chunks.range()
    }

    /// Range of the record's non-negative references in the archive's
    /// resolved reference table.
    #[must_use]
    pub fn nonneg_ref_range(&self) -> Range<usize> {
        self.refs.range()
    }

    /// Bytes that materializing the record allocates: its tokens and its
    /// owned strings.
    #[must_use]
    pub fn materialization_bytes(&self) -> u64 {
        u64::from(self.token_count) * u64_from_index(std::mem::size_of::<Token>())
            + u64::from(self.estimated_string_bytes)
    }
}

/// One row of a state's record span: a snapshot revision or a boundary row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct StateRow {
    revision: Option<RevisionId>,
    byte_start: u64,
    byte_len: u64,
    kind: RecordKindTag,
}

/// One framed `delta_state` of the archive.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ArchiveState {
    header: DeltaStateHeader,
    changes: Span,
    rows: Span,
}

/// Single-pass byte-backed index of one ASM history stream. See the module
/// documentation.
#[derive(Debug)]
pub struct RawSabArchive {
    pub(super) key: ArchiveKey,
    pub(super) width: RefWidth,
    pub(super) byte_len: u64,
    pub(super) fingerprint: u64,
    save_format_version: Option<i64>,
    active_count: usize,
    pub(super) rev_to_slot: Box<[Option<SlotId>]>,
    pub(super) meta: Box<[RevisionMeta]>,
    chunks: Box<[SparseChunk]>,
    refs: Box<[SlotId]>,
    geometry_refs: Box<[u64]>,
    binder_defs: Box<[u32]>,
    binder_refs: Box<[Option<u64>]>,
    kinds: Box<[Box<str>]>,
    states: Box<[ArchiveState]>,
    changes: Box<[EntityChange]>,
    rows: Box<[StateRow]>,
    slots_keyed_earlier: HashSet<SlotId, FastBuildHasher>,
    unbound_parse_trace: DecodeTrace,
}

/// The outcome of [`RawSabArchive::build`].
#[derive(Debug)]
pub enum ArchiveOutcome {
    /// The stream frames and every revision resolves.
    Built(Box<RawSabArchive>),
    /// The stream does not frame into an archive. `trace` holds the framing
    /// admission made before the rejection.
    Rejected {
        /// Resource operations of the framing that ran.
        trace: DecodeTrace,
    },
    /// A resource limit refused the framing on the resumed task context. The
    /// caller executes the original bounded framing against its own context.
    Refused,
}

impl ArchiveOutcome {
    /// The archive, when one was built.
    #[must_use]
    pub fn built(self) -> Option<RawSabArchive> {
        match self {
            Self::Built(archive) => Some(*archive),
            Self::Rejected { .. } | Self::Refused => None,
        }
    }
}

impl RawSabArchive {
    /// Frame and index the history stream `bytes` of reference `width`,
    /// scanning `delta_state` markers from the solved-record boundary when
    /// the header names one (or byte `0` otherwise).
    ///
    /// The pass runs on a task context resumed from `ctx`'s checkpoint and
    /// charges `ctx` nothing; the archive's
    /// [`Self::unbound_parse_trace`] holds the framing admission. A
    /// non-resource operation failure is an error.
    pub fn build(
        ctx: &DecodeContext<'_>,
        key: ArchiveKey,
        bytes: &[u8],
        width: RefWidth,
    ) -> Result<ArchiveOutcome, CodecError> {
        let boundary = crate::asm_header::solved_record_limit(bytes).unwrap_or(0);
        Self::build_from_boundary(ctx, key, bytes, width, boundary)
    }

    /// [`Self::build`] starting `delta_state` marker discovery at
    /// `history_boundary` (scanning from `history_boundary.saturating_sub(1)`
    /// as `HistoryFraming::scan` does). Preserves independent failure
    /// semantics between byte `0` and the solved partition boundary.
    pub fn build_from_boundary(
        ctx: &DecodeContext<'_>,
        key: ArchiveKey,
        bytes: &[u8],
        width: RefWidth,
        history_boundary: usize,
    ) -> Result<ArchiveOutcome, CodecError> {
        let arena = DecodeArena::new();
        let local = ctx.checkpoint().resume(&arena);
        let result = Builder::new(&local, bytes, width, history_boundary).run();
        let trace = local.take_trace();
        match result {
            Ok(Some(parts)) if !trace.is_refused() => Ok(ArchiveOutcome::Built(Box::new(
                parts.finish(key, bytes, width, trace),
            ))),
            Ok(_) if trace.is_refused() => Ok(ArchiveOutcome::Refused),
            Ok(_) => Ok(ArchiveOutcome::Rejected { trace }),
            Err(StreamFailure::Resource(_)) => Ok(ArchiveOutcome::Refused),
            Err(StreamFailure::Operation(error)) => Err(error.into_codec_error()),
            Err(_) if trace.is_refused() => Ok(ArchiveOutcome::Refused),
            Err(_) => Ok(ArchiveOutcome::Rejected { trace }),
        }
    }

    /// The logical identity of the stream.
    #[must_use]
    pub const fn key(&self) -> ArchiveKey {
        self.key
    }

    /// Reference width of the stream.
    #[must_use]
    pub const fn width(&self) -> RefWidth {
        self.width
    }

    /// Byte length of the stream the archive indexes.
    #[must_use]
    pub const fn byte_len(&self) -> u64 {
        self.byte_len
    }

    /// The stream's ASM save format version.
    #[must_use]
    pub const fn save_format_version(&self) -> Option<i64> {
        self.save_format_version
    }

    /// Length of the active `RecordTable`: revisions `0..active_count`.
    #[must_use]
    pub const fn active_count(&self) -> usize {
        self.active_count
    }

    /// Number of revisions, active and archived.
    #[must_use]
    pub fn revision_count(&self) -> usize {
        self.meta.len()
    }

    /// The archived snapshot revision identifiers,
    /// `active_count..revision_count`.
    #[must_use]
    pub fn archived_ids(&self) -> Range<i64> {
        let start = i64::try_from(self.active_count).unwrap_or(0);
        let end = i64::try_from(self.meta.len()).unwrap_or(start);
        start..end
    }

    /// Resource operations of the archive's framing, replayable onto a
    /// committing context with `DecodeContext::accept_trace`.
    #[must_use]
    pub const fn unbound_parse_trace(&self) -> &DecodeTrace {
        &self.unbound_parse_trace
    }

    /// The checked handle of stream revision `revision`.
    #[must_use]
    pub fn record_key(&self, revision: i64) -> Option<ArchiveRecordKey> {
        let index = u32::try_from(revision).ok()?;
        (usize::try_from(index).ok()? < self.meta.len()).then_some(ArchiveRecordKey {
            archive: self.key,
            revision: RevisionId::from_index(index),
        })
    }

    /// The checked handle of `revision` where its record carries `slot`.
    #[must_use]
    pub fn key_at_slot(&self, revision: i64, slot: i64) -> Option<ArchiveRecordKey> {
        self.record_key(revision)
            .filter(|&key| self.slot_of(key).map(SlotId::get) == Some(slot))
    }

    /// The checked handle of `revision` where its record carries `slot` and
    /// names no record outside the `live` slots.
    #[must_use]
    pub fn closed_key_at_slot(
        &self,
        revision: i64,
        slot: i64,
        live: impl Fn(i64) -> bool,
    ) -> Option<ArchiveRecordKey> {
        self.key_at_slot(revision, slot)
            .filter(|&key| self.nonneg_refs(key).iter().all(|to| live(to.get())))
    }

    /// Validate stream revision identifiers into a batch owned by this
    /// archive; `None` when any identifier names no revision.
    #[must_use]
    pub fn validate_batch(&self, revisions: &[i64]) -> Option<ArchiveRevisions> {
        let ids = revisions
            .iter()
            .map(|&revision| self.record_key(revision).map(|key| key.revision))
            .collect::<Option<Box<[_]>>>()?;
        Some(ArchiveRevisions {
            archive: self.key,
            ids,
        })
    }

    /// Pair the archive with the stream it indexes; `None` when `bytes` is
    /// not that stream.
    #[must_use]
    pub fn lease<'a>(&'a self, bytes: &'a [u8]) -> Option<ArchiveLease<'a>> {
        ArchiveLease::new(self, bytes)
    }

    pub(super) fn meta_of(&self, key: ArchiveRecordKey) -> Option<&RevisionMeta> {
        (key.archive == self.key)
            .then(|| self.meta.get(key.revision.index()))
            .flatten()
    }

    /// Metadata of the revision `key` names.
    #[must_use]
    pub fn meta(&self, key: ArchiveRecordKey) -> Option<&RevisionMeta> {
        self.meta_of(key)
    }

    /// The entity slot of the revision `key` names.
    #[must_use]
    pub fn slot_of(&self, key: ArchiveRecordKey) -> Option<SlotId> {
        self.meta_of(key).map(RevisionMeta::resolved_slot)
    }

    /// The record name an interned kind stands for.
    #[must_use]
    pub fn kind_name(&self, kind: RecordKindTag) -> &str {
        usize::try_from(kind.0)
            .ok()
            .and_then(|index| self.kinds.get(index))
            .map_or("", |name| name)
    }

    /// The record name of the revision `key` names.
    #[must_use]
    pub fn record_name(&self, key: ArchiveRecordKey) -> Option<&str> {
        self.meta_of(key).map(|meta| self.kind_name(meta.kind))
    }

    /// The summarized reference and integer chunks of a revision.
    pub fn sparse_chunks(
        &self,
        key: ArchiveRecordKey,
    ) -> Result<&[SparseChunk], NeedsMaterialization> {
        let meta = self.meta_of(key).ok_or(NeedsMaterialization)?;
        if !meta.has(RevisionMeta::SUMMARIZED) {
            return Err(NeedsMaterialization);
        }
        self.chunks
            .get(meta.chunk_range())
            .ok_or(NeedsMaterialization)
    }

    /// Chunk `index` of a revision (`Record::chunk`), `Ok(None)` past its last
    /// chunk. A revision the archive does not summarize needs
    /// materialization.
    pub fn chunk(
        &self,
        key: ArchiveRecordKey,
        index: usize,
    ) -> Result<Option<ChunkSummary>, NeedsMaterialization> {
        let meta = self.meta_of(key).ok_or(NeedsMaterialization)?;
        self.chunk_of_meta(meta, index)
    }

    /// Chunk `index` of an already-resolved [`RevisionMeta`] without repeating
    /// the revision lookup.
    pub(super) fn chunk_of_meta(
        &self,
        meta: &RevisionMeta,
        index: usize,
    ) -> Result<Option<ChunkSummary>, NeedsMaterialization> {
        if !meta.has(RevisionMeta::SUMMARIZED) {
            return Err(NeedsMaterialization);
        }
        let chunks = self
            .chunks
            .get(meta.chunk_range())
            .ok_or(NeedsMaterialization)?;
        if u64_from_index(index) >= u64::from(meta.chunk_count) {
            return Ok(None);
        }
        let index = u32::try_from(index).map_err(|_| NeedsMaterialization)?;
        Ok(Some(
            chunks
                .binary_search_by_key(&index, |chunk| chunk.chunk_index)
                .map_or(ChunkSummary::Other, |pos| chunks[pos].value),
        ))
    }

    /// Attribute layout of a revision; `Ok(None)` for a record that is not an
    /// attribute or has no layout.
    pub fn attr_layout(
        &self,
        key: ArchiveRecordKey,
    ) -> Result<Option<AttributeBase>, NeedsMaterialization> {
        let meta = self.meta_of(key).ok_or(NeedsMaterialization)?;
        Ok(meta.attr_layout())
    }

    /// The next attribute of the chain (`brep::attribute_next`).
    pub fn attr_next(&self, key: ArchiveRecordKey) -> Result<Option<SlotId>, NeedsMaterialization> {
        let meta = self.meta_of(key).ok_or(NeedsMaterialization)?;
        Ok(meta.attr_next)
    }

    /// The owner of an attribute (`brep::attribute_owner`).
    pub fn attr_owner(
        &self,
        key: ArchiveRecordKey,
    ) -> Result<Option<SlotId>, NeedsMaterialization> {
        let meta = self.meta_of(key).ok_or(NeedsMaterialization)?;
        Ok(meta.attr_owner)
    }

    /// Resolved non-negative references of a revision, in token order.
    #[must_use]
    pub fn nonneg_refs(&self, key: ArchiveRecordKey) -> &[SlotId] {
        self.meta_of(key)
            .and_then(|meta| self.refs.get(meta.nonneg_ref_range()))
            .unwrap_or_default()
    }

    /// Subtype references of a revision in the geometry grammar
    /// (`nurbs::toks::subtype_refs`): `{ref N` or `{N}` with `N >= 0`.
    #[must_use]
    pub fn geometry_subtype_refs(&self, key: ArchiveRecordKey) -> &[u64] {
        self.meta_of(key)
            .and_then(|meta| self.geometry_refs.get(meta.geometry.range()))
            .unwrap_or_default()
    }

    /// Subtype definitions and references of a revision in the grammar of
    /// the history binder.
    #[must_use]
    pub fn binder_subtype_meta(&self, key: ArchiveRecordKey) -> BinderSubtypeMeta<'_> {
        let meta = self.meta_of(key);
        BinderSubtypeMeta {
            definitions: meta
                .and_then(|meta| self.binder_defs.get(meta.binder_defs.range()))
                .unwrap_or_default(),
            references: meta
                .and_then(|meta| self.binder_refs.get(meta.binder_refs.range()))
                .unwrap_or_default(),
        }
    }

    /// Slots that an `Update { old, new }` of the history enters from an
    /// `old` revision whose chunk 1 is a non-negative `Token::Long`.
    #[must_use]
    pub const fn slots_keyed_earlier(&self) -> &HashSet<SlotId, FastBuildHasher> {
        &self.slots_keyed_earlier
    }

    /// Whether `slot` was keyed before a change of the history replaced it.
    #[must_use]
    pub fn is_keyed_earlier(&self, slot: SlotId) -> bool {
        self.slots_keyed_earlier.contains(&slot)
    }

    /// Number of framed `delta_state` records.
    #[must_use]
    pub fn state_count(&self) -> usize {
        self.states.len()
    }

    /// Header of framed state `ordinal`.
    #[must_use]
    pub fn state_header(&self, ordinal: usize) -> Option<&DeltaStateHeader> {
        self.states.get(ordinal).map(|state| &state.header)
    }

    /// Bulletin-board changes of framed state `ordinal`, in stream order.
    #[must_use]
    pub fn state_changes(&self, ordinal: usize) -> &[EntityChange] {
        self.states
            .get(ordinal)
            .and_then(|state| self.changes.get(state.changes.range()))
            .unwrap_or_default()
    }

    /// Every bulletin-board change of the history, in stream order.
    #[must_use]
    pub fn all_changes(&self) -> &[EntityChange] {
        &self.changes
    }

    pub(super) fn state_views<'a>(&'a self, bytes: &'a [u8]) -> Vec<DeltaStateView<'a>> {
        self.states
            .iter()
            .map(|state| DeltaStateView {
                state_id: state.header.state_id,
                node_index: state.header.node_index,
                previous_ref: state.header.previous_ref(),
                next_ref: state.header.next_ref(),
                changes: self
                    .changes
                    .get(state.changes.range())
                    .unwrap_or_default()
                    .to_vec(),
                records: self
                    .rows
                    .get(state.rows.range())
                    .unwrap_or_default()
                    .iter()
                    .map(|row| StateRecordView {
                        revision_id: row.revision.map(RevisionId::raw),
                        byte_offset: row.byte_start,
                        raw_bytes: usize::try_from(row.byte_start)
                            .ok()
                            .zip(
                                row.byte_start
                                    .checked_add(row.byte_len)
                                    .and_then(|end| usize::try_from(end).ok()),
                            )
                            .and_then(|(start, end)| bytes.get(start..end))
                            .unwrap_or_default(),
                        name: self.kind_name(row.kind),
                    })
                    .collect(),
            })
            .collect()
    }

    /// Storage estimate of the archive's tables, excluding allocator overhead
    /// and the stream bytes.
    #[must_use]
    pub fn resident_bytes(&self) -> u64 {
        let bytes = std::mem::size_of_val(&*self.rev_to_slot)
            + std::mem::size_of_val(&*self.meta)
            + std::mem::size_of_val(&*self.chunks)
            + std::mem::size_of_val(&*self.refs)
            + std::mem::size_of_val(&*self.geometry_refs)
            + std::mem::size_of_val(&*self.binder_defs)
            + std::mem::size_of_val(&*self.binder_refs)
            + self.kinds.iter().map(|name| name.len()).sum::<usize>()
            + std::mem::size_of_val(&*self.states)
            + std::mem::size_of_val(&*self.changes)
            + std::mem::size_of_val(&*self.rows)
            + self.slots_keyed_earlier.capacity() * std::mem::size_of::<SlotId>();
        u64_from_index(bytes)
            .checked_add(self.unbound_parse_trace.retained_bytes_estimate())
            .unwrap_or_else(|| u64_from_index(bytes))
    }
}

/// Cheap identity of the stream bytes a lease must present.
pub(super) fn fingerprint(bytes: &[u8]) -> u64 {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0100_0000_01b3;
    let mut hash = OFFSET;
    let mut mix = |byte: u8| {
        hash ^= u64::from(byte);
        // wrapping-exception: FNV-1a 64-bit hash uses modular multiplication mod 2^64
        hash = hash.wrapping_mul(PRIME);
    };
    for byte in u64_from_index(bytes.len()).to_le_bytes() {
        mix(byte);
    }
    let edge = bytes.len().min(256);
    bytes[..edge].iter().copied().for_each(&mut mix);
    bytes[bytes.len() - edge..]
        .iter()
        .copied()
        .for_each(&mut mix);
    let step = (bytes.len() / 64).max(1);
    bytes.iter().step_by(step).copied().for_each(&mut mix);
    hash
}

fn record_head(name: &str) -> &str {
    name.split('-').next().unwrap_or_default()
}

fn is_attribute_name(name: &str) -> bool {
    name.strip_suffix("attrib")
        .is_some_and(|derived| derived.is_empty() || derived.ends_with('-'))
}

#[derive(Clone, Copy)]
enum GeometryRefState {
    Idle,
    Open,
    RefIdent,
    OpenLong(i64),
}

#[derive(Clone, Copy)]
enum BinderRefState {
    Idle,
    Open(u32),
    Ref,
}

/// Flat tables the index pass fills.
#[derive(Default)]
struct Tables {
    kinds: crate::fast_hash::FastMap<Box<str>, u32>,
    kind_names: Vec<Box<str>>,
    chunks: Vec<SparseChunk>,
    refs: Vec<i64>,
    geometry: Vec<u64>,
    binder_defs: Vec<u32>,
    binder_refs: Vec<Option<u64>>,
}

impl Tables {
    fn intern(&mut self, name: &str) -> Option<RecordKindTag> {
        if let Some(&tag) = self.kinds.get(name) {
            return Some(RecordKindTag(tag));
        }
        let tag = u32::try_from(self.kind_names.len()).ok()?;
        self.kind_names.push(Box::from(name));
        self.kinds.insert(Box::from(name), tag);
        Some(RecordKindTag(tag))
    }

    fn checkpoint(&self) -> [usize; 5] {
        [
            self.chunks.len(),
            self.refs.len(),
            self.geometry.len(),
            self.binder_defs.len(),
            self.binder_refs.len(),
        ]
    }

    fn rollback(&mut self, mark: [usize; 5]) {
        self.chunks.truncate(mark[0]);
        self.refs.truncate(mark[1]);
        self.geometry.truncate(mark[2]);
        self.binder_defs.truncate(mark[3]);
        self.binder_refs.truncate(mark[4]);
    }

    fn clear_entries(&mut self) {
        self.rollback([0; 5]);
    }
}

#[derive(Clone, Copy)]
enum EmbeddedNameState {
    Inactive,
    AwaitingHead,
    AwaitingTail,
}

const IDX_COLLECT_CHUNKS: u8 = 1 << 0;
const IDX_KEYED: u8 = 1 << 1;
const IDX_RAW8_NEGATIVE: u8 = 1 << 2;
const IDX_SUBTYPE_OPEN: u8 = 1 << 3;
const IDX_OVERFLOW: u8 = 1 << 4;
const IDX_CHUNK4_LONG: u8 = 1 << 5;

/// The streaming per-record index sink, and the framing nesting guards of the
/// span it frames.
struct RecordIndexer<'t, 'g, 'c, 'a> {
    ctx: &'c DecodeContext<'a>,
    guards: &'g mut Vec<DepthGuard<'c>>,
    tables: Option<&'t mut Tables>,
    embedded: EmbeddedNameState,
    token_count: u64,
    string_bytes: u64,
    chunk_index: u64,
    head: [ChunkClass; 5],
    head_refs: [Option<i64>; 5],
    /// Scalar double values at chunks `[5, 8, 10, 11]` for exact zero-alloc
    /// `tvertex` / `tedge` tolerance classification at any record size.
    tol_doubles: [Option<f64>; 4],
    state_bits: u8,
    geometry: GeometryRefState,
    binder: BinderRefState,
    starts: [usize; 5],
}

impl<'t, 'g, 'c, 'a> RecordIndexer<'t, 'g, 'c, 'a> {
    fn new(
        ctx: &'c DecodeContext<'a>,
        guards: &'g mut Vec<DepthGuard<'c>>,
        tables: Option<&'t mut Tables>,
    ) -> Self {
        let starts = tables.as_deref().map_or([0; 5], Tables::checkpoint);
        Self {
            ctx,
            guards,
            tables,
            embedded: EmbeddedNameState::Inactive,
            token_count: 0,
            string_bytes: 0,
            chunk_index: 0,
            head: [ChunkClass::Absent; 5],
            head_refs: [None; 5],
            tol_doubles: [None; 4],
            state_bits: 0,
            geometry: GeometryRefState::Idle,
            binder: BinderRefState::Idle,
            starts,
        }
    }

    fn classify_name_part(&mut self, part: &str, terminal: bool) {
        if matches!(self.embedded, EmbeddedNameState::AwaitingHead) {
            self.embedded = EmbeddedNameState::AwaitingTail;
            if SUMMARY_HEADS.contains(&record_head(part)) {
                self.state_bits |= IDX_COLLECT_CHUNKS;
            }
        }
        if terminal && is_attribute_name(part) {
            self.state_bits |= IDX_COLLECT_CHUNKS;
        }
    }

    fn geometry_step(&mut self, token: &ScanToken<'_>) {
        let previous = std::mem::replace(&mut self.geometry, GeometryRefState::Idle);
        let emitted = match (previous, token) {
            (GeometryRefState::Open, ScanToken::Ident(name)) if *name == "ref" => {
                self.geometry = GeometryRefState::RefIdent;
                None
            }
            (GeometryRefState::Open, ScanToken::Value(Token::Long(index))) => {
                self.geometry = GeometryRefState::OpenLong(*index);
                None
            }
            (GeometryRefState::RefIdent, ScanToken::Value(Token::Long(index))) => {
                u64::try_from(*index).ok()
            }
            (GeometryRefState::OpenLong(index), ScanToken::Value(Token::SubtypeClose)) => {
                u64::try_from(index).ok()
            }
            _ => None,
        };
        if let (Some(index), Some(tables)) = (emitted, self.tables.as_deref_mut()) {
            tables.geometry.push(index);
        }
        if matches!(token, ScanToken::Value(Token::SubtypeOpen)) {
            self.geometry = GeometryRefState::Open;
        }
    }

    fn binder_step(&mut self, token: &ScanToken<'_>, position: Option<u32>) {
        let previous = std::mem::replace(&mut self.binder, BinderRefState::Idle);
        let Some(tables) = self.tables.as_deref_mut() else {
            return;
        };
        match (previous, token) {
            (BinderRefState::Open(at), ScanToken::Ident(name) | ScanToken::SubIdent(name)) => {
                if *name == "ref" {
                    self.binder = BinderRefState::Ref;
                } else {
                    tables.binder_defs.push(at);
                }
            }
            (BinderRefState::Open(_), ScanToken::Value(Token::Long(index))) => {
                tables.binder_refs.push(u64::try_from(*index).ok());
            }
            (BinderRefState::Ref, ScanToken::Value(Token::Long(index))) => {
                tables.binder_refs.push(u64::try_from(*index).ok());
            }
            (BinderRefState::Ref, _) => tables.binder_refs.push(None),
            _ => {}
        }
        if matches!(token, ScanToken::Value(Token::SubtypeOpen)) {
            match position {
                Some(at) => self.binder = BinderRefState::Open(at),
                None => self.state_bits |= IDX_OVERFLOW,
            }
        }
    }

    /// Close the record's streaming state and return its metadata, with the
    /// slot and references still raw revision identifiers.
    fn finish(mut self, name: &str, byte_start: usize, byte_end: usize) -> Option<RevisionMeta> {
        if matches!(self.binder, BinderRefState::Ref) {
            if let Some(tables) = self.tables.as_deref_mut() {
                tables.binder_refs.push(None);
            }
        }
        let tables = self.tables.take()?;
        let byte_len = u64_from_index(byte_end.checked_sub(byte_start)?);
        let head = record_head(name);
        let attribute = is_attribute_name(name);
        let mut flags = 0_u16;
        if head.is_empty() {
            flags |= RevisionMeta::EMPTY_HEAD;
        }
        if self.state_bits & IDX_SUBTYPE_OPEN != 0 {
            flags |= RevisionMeta::HAS_SUBTYPE_OPEN;
        }
        if self.state_bits & IDX_RAW8_NEGATIVE != 0 {
            flags |= RevisionMeta::RAW_TOKEN8_NEG_REF;
        }
        if self.state_bits & IDX_KEYED != 0 {
            flags |= RevisionMeta::KEYED_CHUNK1;
        }
        if attribute {
            flags |= RevisionMeta::IS_ATTRIBUTE;
        }
        let oversized = byte_len > MAX_RECORD_DESCRIPTOR_BYTES;
        let summarized = (self.state_bits & IDX_COLLECT_CHUNKS != 0) && !oversized;
        if !summarized {
            tables.chunks.truncate(self.starts[0]);
        }
        if oversized {
            flags |= RevisionMeta::OVERSIZED_STREAMING;
        } else if summarized {
            flags |= RevisionMeta::SUMMARIZED;
        }
        if head == "tvertex" {
            let tol = if self.state_bits & IDX_CHUNK4_LONG != 0 {
                self.tol_doubles[1]
            } else {
                self.tol_doubles[0]
            };
            if tol.is_some_and(|value| {
                value != -1.0
                    && cadmpeg_ir::scalar::PositiveLength::new(value * LEN_TO_MM).is_none()
            }) {
                flags |= RevisionMeta::INVALID_TVERTEX_TOL;
            }
        } else if head == "tedge" {
            let tol = self.tol_doubles[2].or(self.tol_doubles[3]);
            if tol.is_some_and(|value| {
                cadmpeg_ir::scalar::PositiveLength::new(value * LEN_TO_MM).is_none()
            }) {
                flags |= RevisionMeta::INVALID_TEDGE_TOL;
            }
        }
        let layout = attribute
            .then(|| AttributeBase::classify(self.head))
            .flatten();
        let raw_ref = |chunk: usize| {
            self.head_refs
                .get(chunk)
                .copied()
                .flatten()
                .filter(|&value| value >= 0)
                .and_then(SlotId::new)
        };
        let attr_next = layout.and_then(|layout| raw_ref(layout.next_chunk()));
        let attr_owner = layout
            .and_then(AttributeBase::owner_chunk)
            .and_then(raw_ref);
        let chunk0 = self.head_refs[0].map(|value| match SlotId::new(value) {
            Some(raw) => ChunkRef::Resolved(raw),
            None => ChunkRef::Negative(value),
        });
        let string_bytes = self.string_bytes.checked_add(u64_from_index(name.len()))?;
        if self.state_bits & IDX_OVERFLOW != 0 {
            return None;
        }
        Some(RevisionMeta {
            byte_start: u64_from_index(byte_start),
            byte_len,
            resolved_slot: SlotId::ZERO,
            kind: tables.intern(name)?,
            token_count: u32::try_from(self.token_count).ok()?,
            estimated_string_bytes: u32::try_from(string_bytes).ok()?,
            chunk_count: u32::try_from(self.chunk_index).ok()?,
            flags,
            attr_layout: AttributeBase::to_bits(layout),
            attr_next,
            attr_owner,
            chunk0,
            chunks: Span::between(self.starts[0], tables.chunks.len())?,
            refs: Span::between(self.starts[1], tables.refs.len())?,
            geometry: Span::between(self.starts[2], tables.geometry.len())?,
            binder_defs: Span::between(self.starts[3], tables.binder_defs.len())?,
            binder_refs: Span::between(self.starts[4], tables.binder_refs.len())?,
        })
    }
}

impl<'b> RecordSink<'b> for RecordIndexer<'_, '_, '_, '_> {
    fn begin_payload(&mut self, parts: &[&'b str]) {
        if self.tables.is_none() {
            return;
        }
        if matches!(parts, ["End", "of", "ASM" | "ACIS", "History", "Section"]) {
            self.embedded = EmbeddedNameState::AwaitingHead;
            return;
        }
        let head = parts.first().map_or("", |part| record_head(part));
        if SUMMARY_HEADS.contains(&head) || parts.last().is_some_and(|part| is_attribute_name(part))
        {
            self.state_bits |= IDX_COLLECT_CHUNKS;
        }
    }

    fn token(&mut self, token: ScanToken<'b>) {
        let position = self.token_count;
        self.token_count += 1;
        if self.tables.is_none() {
            return;
        }
        if !matches!(self.embedded, EmbeddedNameState::Inactive) {
            match &token {
                ScanToken::SubIdent(part) => self.classify_name_part(part, false),
                ScanToken::Ident(part) => {
                    self.classify_name_part(part, true);
                    self.embedded = EmbeddedNameState::Inactive;
                }
                _ => self.embedded = EmbeddedNameState::Inactive,
            }
        }
        match &token {
            ScanToken::Str(value) => self.string_bytes += u64_from_index(value.len()),
            ScanToken::Ident(name) | ScanToken::SubIdent(name) => {
                self.string_bytes += u64_from_index(name.len());
            }
            ScanToken::Value(_) => {}
        }
        if position == 8 && matches!(token, ScanToken::Value(Token::Ref(value)) if value < 0) {
            self.state_bits |= IDX_RAW8_NEGATIVE;
        }
        if matches!(token, ScanToken::Value(Token::SubtypeOpen)) {
            self.state_bits |= IDX_SUBTYPE_OPEN;
        }
        self.geometry_step(&token);
        self.binder_step(&token, u32::try_from(position).ok());
        let chunk = match &token {
            ScanToken::Value(value) => Some(Some(value)),
            ScanToken::Str(_) => Some(None),
            ScanToken::Ident(_) | ScanToken::SubIdent(_) => None,
        };
        if let Some(value) = chunk {
            let index = self.chunk_index;
            self.chunk_index += 1;
            if let Some(slot) = usize::try_from(index).ok().filter(|&slot| slot < 5) {
                self.head[slot] = value.map_or(ChunkClass::Other, ChunkClass::of);
                if let Some(Token::Ref(reference)) = value {
                    self.head_refs[slot] = Some(*reference);
                }
            }
            if index == 1 && matches!(value, Some(Token::Long(key)) if *key >= 0) {
                self.state_bits |= IDX_KEYED;
            }
            if index == 4 && matches!(value, Some(Token::Long(_))) {
                self.state_bits |= IDX_CHUNK4_LONG;
            }
            if let Some(Token::Double(tol)) = value {
                match index {
                    5 => self.tol_doubles[0] = Some(*tol),
                    8 => self.tol_doubles[1] = Some(*tol),
                    10 => self.tol_doubles[2] = Some(*tol),
                    11 => self.tol_doubles[3] = Some(*tol),
                    _ => {}
                }
            }
            if let Some(tables) = self.tables.as_deref_mut() {
                if let Some(Token::Ref(reference)) = value {
                    if *reference >= 0 {
                        tables.refs.push(*reference);
                    }
                }
                if self.state_bits & IDX_COLLECT_CHUNKS != 0 {
                    let summary = value.map_or(ChunkSummary::Other, ChunkSummary::of_raw);
                    if !matches!(summary, ChunkSummary::Other) {
                        match u32::try_from(index) {
                            Ok(chunk_index) => tables.chunks.push(SparseChunk {
                                chunk_index,
                                value: summary,
                            }),
                            Err(_) => self.state_bits |= IDX_OVERFLOW,
                        }
                    }
                }
            }
        }
    }

    fn subtype_depth(&mut self, depth: usize) -> Result<(), StreamFailure> {
        while self.guards.len() < depth {
            let guard = self
                .ctx
                .enter_nested("frame SAB subtype")
                .map_err(StreamFailure::from_operation)?;
            self.guards.push(guard);
        }
        Ok(())
    }
}

/// Framed row of a state span.
struct Row {
    start: usize,
    end: usize,
    kind: RecordKindTag,
    snapshot: Option<usize>,
}

struct Parts {
    tables: Tables,
    active_count: usize,
    rev_to_slot: Box<[Option<SlotId>]>,
    meta: Box<[RevisionMeta]>,
    refs: Box<[SlotId]>,
    states: Vec<ArchiveState>,
    changes: Vec<EntityChange>,
    rows: Vec<StateRow>,
    keyed: HashSet<SlotId, FastBuildHasher>,
}

impl Parts {
    fn finish(
        self,
        key: ArchiveKey,
        bytes: &[u8],
        width: RefWidth,
        trace: DecodeTrace,
    ) -> RawSabArchive {
        RawSabArchive {
            key,
            width,
            byte_len: u64_from_index(bytes.len()),
            fingerprint: fingerprint(bytes),
            save_format_version: crate::asm_header::parse(bytes)
                .and_then(|header| header.metadata.save_format_version)
                .map(i64::from),
            active_count: self.active_count,
            rev_to_slot: self.rev_to_slot,
            meta: self.meta,
            chunks: self.tables.chunks.into_boxed_slice(),
            refs: self.refs,
            geometry_refs: self.tables.geometry.into_boxed_slice(),
            binder_defs: self.tables.binder_defs.into_boxed_slice(),
            binder_refs: self.tables.binder_refs.into_boxed_slice(),
            kinds: self.tables.kind_names.into_boxed_slice(),
            states: self.states.into_boxed_slice(),
            changes: self.changes.into_boxed_slice(),
            rows: self.rows.into_boxed_slice(),
            slots_keyed_earlier: self.keyed,
            unbound_parse_trace: trace,
        }
    }
}

struct Builder<'c, 'a, 'b> {
    ctx: &'c DecodeContext<'a>,
    bytes: &'b [u8],
    width: RefWidth,
    history_boundary: usize,
    tables: Tables,
}

impl<'c, 'a, 'b> Builder<'c, 'a, 'b> {
    fn new(
        ctx: &'c DecodeContext<'a>,
        bytes: &'b [u8],
        width: RefWidth,
        history_boundary: usize,
    ) -> Self {
        Self {
            ctx,
            bytes,
            width,
            history_boundary,
            tables: Tables::default(),
        }
    }

    fn charge(&self, population: usize, admitted: &mut u64) -> Result<(), StreamFailure> {
        let population = u64_from_index(population);
        if population > *admitted {
            self.ctx
                .admit_entities(population, admitted, "admit SAB native record")
                .map_err(StreamFailure::from_operation)?;
        }
        Ok(())
    }

    /// Frame `start..limit` as `frame_history` does, indexing each record.
    /// `each` returns whether the record's indexed table entries are kept;
    /// returning `false` rolls back `self.tables` so discarded boundary records
    /// never leak references into revision resolution.
    fn frame_span(
        &mut self,
        start: usize,
        limit: usize,
        mut each: impl FnMut(&mut Tables, &str, usize, usize, Option<RevisionMeta>) -> bool,
    ) -> Result<(), StreamFailure> {
        let ctx = self.ctx;
        let mut scanner = RecordScanner::new(self.bytes, limit, self.width, true)?;
        let mut guards = Vec::new();
        let mut admitted = 0_u64;
        let mut pos = start;
        let mut index = 0_usize;
        while pos < limit {
            let mark = self.tables.checkpoint();
            let mut sink = RecordIndexer::new(ctx, &mut guards, Some(&mut self.tables));
            let RecordScan::Record { end } = scanner.scan(pos, &mut sink)? else {
                break;
            };
            let meta = sink.finish(scanner.name(), pos, end);
            self.charge(index + 1, &mut admitted)?;
            if !each(&mut self.tables, scanner.name(), pos, end, meta) {
                self.tables.rollback(mark);
            }
            index += 1;
            pos = end;
        }
        Ok(())
    }

    fn run(mut self) -> Result<Option<Parts>, StreamFailure> {
        let bytes = self.bytes;
        let width = self.width;
        let scan_start = if self.history_boundary > 0 {
            (self.history_boundary - 1).min(bytes.len())
        } else {
            0
        };
        let offsets: Vec<usize> = delta_state_offsets(&bytes[scan_start..])
            .into_iter()
            .map(|offset| scan_start + offset)
            .collect();
        let mut states = Vec::with_capacity(offsets.len());
        let mut changes = Vec::new();
        let mut rows: Vec<Row> = Vec::new();
        let mut snapshots: Vec<(Option<RevisionMeta>, bool)> = Vec::new();
        let mut boundary = false;
        let mut only_boundaries = true;
        for (ordinal, &offset) in offsets.iter().enumerate() {
            let first_change = changes.len();
            let read = read_delta_state(bytes, offset, width, |item| {
                if let BulletinBoardItem::Change { kind, .. } = item {
                    changes.push(kind);
                }
            });
            let (header, body_end) = match read {
                Ok(Some(state)) => state,
                Ok(None) => {
                    changes.truncate(first_change);
                    continue;
                }
                Err(_) => return Ok(None),
            };
            let first_row = rows.len();
            let start = body_end + usize::from(bytes.get(body_end) == Some(&0x11));
            let start = after_state_separator(bytes, start, width).unwrap_or(start);
            let limit = offsets
                .get(ordinal + 1)
                .map_or(bytes.len(), |next| next + 1);
            if start < limit {
                self.frame_span(start, limit, |tables, name, row_start, row_end, meta| {
                    let keep = name != ACTIVE_DATA_END;
                    let snapshot = keep.then(|| {
                        let terminated =
                            row_end.checked_sub(1).and_then(|i| bytes.get(i)) == Some(&0x11);
                        snapshots.push((meta, terminated));
                        snapshots.len() - 1
                    });
                    boundary = true;
                    only_boundaries &= name == ACTIVE_DATA_END || name == HISTORY_SECTION_END;
                    rows.push(Row {
                        start: row_start,
                        end: row_end,
                        kind: tables.intern(name).unwrap_or(RecordKindTag(u32::MAX)),
                        snapshot,
                    });
                    keep
                })?;
            }
            let (Some(change_span), Some(row_span)) = (
                Span::between(first_change, changes.len()),
                Span::between(first_row, rows.len()),
            ) else {
                return Ok(None);
            };
            states.push(ArchiveState {
                header,
                changes: change_span,
                rows: row_span,
            });
        }
        if states.is_empty() {
            return Ok(None);
        }
        let ids = snapshot_revision_ids(changes.iter().copied(), snapshots.len());
        let active = match &ids {
            Some(ids) => usize::try_from(ids.start).ok().filter(|&count| count > 0),
            None if boundary && only_boundaries => {
                inserted_count_of_changes(changes.iter().copied())
            }
            None => None,
        };
        let archived = ids.as_ref().map_or(0, |_| snapshots.len());
        if archived == 0 {
            self.tables.clear_entries();
        }
        let Some((prefix, prefix_count)) = self.frame_prefix(active)? else {
            return Ok(None);
        };
        let Some(active) = active else {
            return Ok(None);
        };
        if prefix_count < active || (archived == 0 && prefix_count != active) {
            return Ok(None);
        }
        let mut meta = prefix;
        meta.truncate(active);
        if archived != 0 {
            for (row, (row_meta, terminated)) in rows
                .iter()
                .filter(|row| row.snapshot.is_some())
                .zip(&mut snapshots)
            {
                if *terminated {
                    self.ctx
                        .admit_entities(1, &mut 0, "admit SAB native record")
                        .map_err(StreamFailure::from_operation)?;
                } else if !self.frame_exact(row.start, row.end)? {
                    return Ok(None);
                }
                let Some(row_meta) = row_meta.take() else {
                    return Ok(None);
                };
                meta.push(row_meta);
            }
        }
        if meta.len() != active + archived || u32::try_from(meta.len()).is_err() {
            return Ok(None);
        }
        let state_rows = rows
            .iter()
            .map(|row| {
                let revision = match row.snapshot {
                    Some(at) if archived != 0 => {
                        Some(RevisionId::from_index(u32::try_from(active + at).ok()?))
                    }
                    _ => None,
                };
                Some(StateRow {
                    revision,
                    byte_start: u64_from_index(row.start),
                    byte_len: u64_from_index(row.end - row.start),
                    kind: row.kind,
                })
            })
            .collect::<Option<Vec<_>>>();
        let Some(state_rows) = state_rows else {
            return Ok(None);
        };
        Ok(resolve(self.tables, active, meta, &changes).map(
            |(tables, rev_to_slot, meta, refs, keyed)| Parts {
                tables,
                active_count: active,
                rev_to_slot,
                meta,
                refs,
                states,
                changes,
                rows: state_rows,
                keyed,
            },
        ))
    }

    /// Frame the active prefix as `frame` does and index its first `active`
    /// records. `None` where the stream has no record stream start.
    fn frame_prefix(
        &mut self,
        active: Option<usize>,
    ) -> Result<Option<(Vec<RevisionMeta>, usize)>, StreamFailure> {
        let bytes = self.bytes;
        let Some(start) = crate::asm_header::record_stream_start(bytes) else {
            return Ok(None);
        };
        let limit = crate::asm_header::solved_record_limit(bytes).unwrap_or(bytes.len());
        if start > limit {
            return Err(crate::stream_error::StreamError {
                format: crate::stream_error::StreamFormat::Binary,
                offset: start,
                reason: format!(
                    "record stream starts at byte {start} after its end at byte {limit}"
                ),
            }
            .into());
        }
        let ctx = self.ctx;
        let mut scanner = RecordScanner::new(bytes, limit, self.width, false)?;
        let mut guards = Vec::new();
        let mut admitted = 0_u64;
        let mut metas = Vec::new();
        let mut pos = start;
        let mut index = 0_usize;
        while pos < limit {
            let index_it = active.is_some_and(|active| index < active);
            let tables = index_it.then_some(&mut self.tables);
            let mut sink = RecordIndexer::new(ctx, &mut guards, tables);
            let RecordScan::Record { end } = scanner.scan(pos, &mut sink)? else {
                break;
            };
            if index_it {
                match sink.finish(scanner.name(), pos, end) {
                    Some(meta) => metas.push(meta),
                    None => return Ok(None),
                }
            }
            self.charge(index + 1, &mut admitted)?;
            index += 1;
            pos = end;
        }
        // Records past the active count frame and charge, and are dropped.
        Ok(Some((metas, index)))
    }

    /// Frame one unterminated snapshot row with the exact extent, as the
    /// dense archive re-frames it. Returns whether it framed to one record.
    fn frame_exact(&mut self, start: usize, end: usize) -> Result<bool, StreamFailure> {
        let ctx = self.ctx;
        let Ok(mut scanner) = RecordScanner::new(self.bytes, end, self.width, false) else {
            return Ok(false);
        };
        let mut guards = Vec::new();
        let mut sink = RecordIndexer::new(ctx, &mut guards, None);
        match scanner.scan(start, &mut sink) {
            Ok(RecordScan::Record { end: framed }) if framed == end => {
                self.charge(1, &mut 0)?;
                Ok(true)
            }
            Ok(_) => Ok(false),
            Err(failure @ (StreamFailure::Resource(_) | StreamFailure::Operation(_))) => {
                Err(failure)
            }
            Err(_) => Ok(false),
        }
    }
}

type Resolved = (
    Tables,
    Box<[Option<SlotId>]>,
    Box<[RevisionMeta]>,
    Box<[SlotId]>,
    HashSet<SlotId, FastBuildHasher>,
);

/// Stage A: map every revision to its slot from `0..active` and the old
/// references of all changes, refusing a revision two changes place. Stage
/// B: resolve every non-negative reference, refusing one that names no
/// placed revision. Both stages refuse exactly what `resolve_revisions`
/// refuses.
fn resolve(
    mut tables: Tables,
    active: usize,
    mut meta: Vec<RevisionMeta>,
    changes: &[EntityChange],
) -> Option<Resolved> {
    let total = meta.len();
    let mut rev_to_slot: Vec<Option<SlotId>> = Vec::with_capacity(total);
    for index in 0..total {
        rev_to_slot.push(if index < active {
            SlotId::new(i64::try_from(index).ok()?)
        } else {
            None
        });
    }
    for change in changes {
        let Some(old) = change.old_ref() else {
            continue;
        };
        let cell = rev_to_slot.get_mut(usize::try_from(old).ok()?)?;
        if cell
            .replace(SlotId::new(change.new_ref().unwrap_or(old))?)
            .is_some()
        {
            return None;
        }
    }
    let map = |raw: i64| -> Option<SlotId> { *rev_to_slot.get(usize::try_from(raw).ok()?)? };
    let refs = tables
        .refs
        .iter()
        .map(|&raw| map(raw))
        .collect::<Option<Box<[_]>>>()?;
    tables.refs = Vec::new();
    for chunk in &mut tables.chunks {
        if let ChunkSummary::Ref(ChunkRef::Resolved(raw)) = &mut chunk.value {
            *raw = map(raw.get())?;
        }
    }
    for (index, entry) in meta.iter_mut().enumerate() {
        entry.resolved_slot = (*rev_to_slot.get(index)?)?;
        entry.attr_next = match entry.attr_next {
            Some(raw) => Some(map(raw.get())?),
            None => None,
        };
        entry.attr_owner = match entry.attr_owner {
            Some(raw) => Some(map(raw.get())?),
            None => None,
        };
        if let Some(ChunkRef::Resolved(raw)) = &mut entry.chunk0 {
            *raw = map(raw.get())?;
        }
    }
    let mut keyed = HashSet::with_hasher(FastBuildHasher::default());
    for change in changes {
        if let EntityChange::Update { old, new } = *change {
            let earlier = usize::try_from(old)
                .ok()
                .and_then(|index| meta.get(index))
                .is_some_and(|entry| entry.has(RevisionMeta::KEYED_CHUNK1));
            if earlier {
                keyed.insert(SlotId::new(new)?);
            }
        }
    }
    Some((
        tables,
        rev_to_slot.into_boxed_slice(),
        meta.into_boxed_slice(),
        refs,
        keyed,
    ))
}
