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

#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use std::borrow::Cow;
use std::collections::HashSet;
use std::ops::Range;

use super::ids::{ArchiveKey, ArchiveRecordKey, ArchiveRevisions, RevisionId, SlotId};
use super::lease::ArchiveLease;
use super::summary::{
    BinderSubtypeMeta, ChunkRef, ChunkSummary, NeedsMaterialization, RecordKindTag, SparseChunk,
};
use crate::history::{
    active_span, delta_state_offsets, dense_revision_slots, ends_at_terminator, holds_active,
    read_delta_state, state_records_start, BulletinBoardItem, DeltaStateHeader, DeltaStateView,
    EntityChange, SnapshotBinding, SnapshotCensus, StateRecordView,
};
use crate::kernel_header::RefWidth;
use crate::sab::{
    edge_tolerance, history_section_chain, is_attribute_name, is_invalid_vertex_tolerance,
    vertex_tolerance, AttributeBase, ChunkClass, Extent, FrameGate, RecordScan, RecordScanner,
    RecordSink, ScanToken, SessionGate, Token, TOLERANCE_CHUNKS,
};
use crate::stream_error::StreamFailure;
use crate::units::tolerance_length;
use cadmpeg_core::decode::{
    index_from_u32, u64_from_index, DecodeArena, DecodeContext, DecodeTrace,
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

/// Compact `start..end` range into one of the archive's flat tables.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Span {
    start: u32,
    end: u32,
}

impl Span {
    fn between(start: usize, end: usize) -> Option<Self> {
        if end < start {
            return None;
        }
        Some(Self {
            start: u32::try_from(start).ok()?,
            end: u32::try_from(end).ok()?,
        })
    }

    fn shift(self, offset: u32) -> Option<Self> {
        Some(Self {
            start: self.start.checked_add(offset)?,
            end: self.end.checked_add(offset)?,
        })
    }

    fn range(self) -> Range<usize> {
        index_from_u32(self.start)..index_from_u32(self.end)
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
    header_len: u16,
    attr_layout: Option<AttributeBase>,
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

    /// Byte length of the record header up to the first payload byte when
    /// precomputed during framing, else `0`.
    #[must_use]
    pub const fn header_len(&self) -> u16 {
        self.header_len
    }

    /// Whether every bit of `flag` is set.
    #[must_use]
    pub const fn has(&self, flag: u16) -> bool {
        self.flags & flag == flag
    }

    /// Attribute layout of an attribute record.
    #[must_use]
    pub const fn attr_layout(&self) -> Option<AttributeBase> {
        self.attr_layout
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
        let Some(total) = u64::from(self.token_count)
            .checked_mul(u64_from_index(std::mem::size_of::<Token>()))
            .and_then(|bytes| bytes.checked_add(u64::from(self.estimated_string_bytes)))
        else {
            return u64::MAX;
        };
        total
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
        let boundary = crate::kernel_header::BinaryHeader::parse(bytes)
            .and_then(|header| header.solved_record_limit(bytes))
            .unwrap_or(0);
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
        Self::build_at(ctx, key, bytes, (width, history_boundary), None)
    }

    /// [`Self::build_from_boundary`] for a caller that already has the
    /// [`delta_state_offsets`] of the stream from that boundary, relative to
    /// byte `0`.
    pub fn build_from_offsets(
        ctx: &DecodeContext<'_>,
        key: ArchiveKey,
        bytes: &[u8],
        width: RefWidth,
        history_boundary: usize,
        offsets: &[usize],
    ) -> Result<ArchiveOutcome, CodecError> {
        Self::build_at(ctx, key, bytes, (width, history_boundary), Some(offsets))
    }

    fn build_at(
        ctx: &DecodeContext<'_>,
        key: ArchiveKey,
        bytes: &[u8],
        (width, history_boundary): (RefWidth, usize),
        offsets: Option<&[usize]>,
    ) -> Result<ArchiveOutcome, CodecError> {
        let arena = DecodeArena::new();
        let local = ctx.checkpoint().resume(&arena);
        let result = Builder::new(&local, bytes, width, history_boundary).run(offsets);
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
                .ok()
                .and_then(|pos| chunks.get(pos))
                .map_or(ChunkSummary::Other, |chunk| chunk.value),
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
        let mut bytes = 0_u64;
        let mut add = |term: usize| {
            if let Some(next) = bytes.checked_add(u64_from_index(term)) {
                bytes = next;
            } else {
                bytes = u64::MAX;
            }
        };
        add(std::mem::size_of_val(&*self.rev_to_slot));
        add(std::mem::size_of_val(&*self.meta));
        add(std::mem::size_of_val(&*self.chunks));
        add(std::mem::size_of_val(&*self.refs));
        add(std::mem::size_of_val(&*self.geometry_refs));
        add(std::mem::size_of_val(&*self.binder_defs));
        add(std::mem::size_of_val(&*self.binder_refs));
        for name in &self.kinds {
            add(name.len());
        }
        add(std::mem::size_of_val(&*self.states));
        add(std::mem::size_of_val(&*self.changes));
        add(std::mem::size_of_val(&*self.rows));
        let Some(total) = self
            .slots_keyed_earlier
            .capacity()
            .checked_mul(std::mem::size_of::<SlotId>())
            .and_then(|term| bytes.checked_add(u64_from_index(term)))
        else {
            return u64::MAX;
        };
        total
            .checked_add(self.unbound_parse_trace.retained_bytes_estimate())
            .unwrap_or(total)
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
    if let Some(head) = bytes.get(..edge) {
        head.iter().copied().for_each(&mut mix);
    }
    if let Some(tail) = bytes
        .len()
        .checked_sub(edge)
        .and_then(|start| bytes.get(start..))
    {
        tail.iter().copied().for_each(&mut mix);
    }
    let step = (bytes.len() / 64).max(1);
    bytes.iter().step_by(step).copied().for_each(&mut mix);
    hash
}

fn record_head(name: &str) -> &str {
    name.split('-').next().unwrap_or_default()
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
        let [chunks, refs, geometry, binder_defs, binder_refs] = mark;
        self.chunks.truncate(chunks);
        self.refs.truncate(refs);
        self.geometry.truncate(geometry);
        self.binder_defs.truncate(binder_defs);
        self.binder_refs.truncate(binder_refs);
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
struct RecordIndexer<'t, 'g, G> {
    gate: &'g mut G,
    tables: Option<&'t mut Tables>,
    embedded: EmbeddedNameState,
    token_count: u64,
    string_bytes: u64,
    chunk_index: u64,
    head: [ChunkClass; 5],
    head_refs: [Option<i64>; 5],
    /// The doubles at [`TOLERANCE_CHUNKS`].
    tol_doubles: [Option<f64>; 4],
    state_bits: u8,
    geometry: GeometryRefState,
    binder: BinderRefState,
    starts: [usize; 5],
}

impl<'t, 'g, G: FrameGate<Refusal = StreamFailure>> RecordIndexer<'t, 'g, G> {
    fn new(gate: &'g mut G, tables: Option<&'t mut Tables>) -> Self {
        let starts = tables.as_deref().map_or([0; 5], Tables::checkpoint);
        Self {
            gate,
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
    fn finish(
        mut self,
        name: &str,
        byte_start: usize,
        byte_end: usize,
        header_len: u16,
    ) -> Option<RevisionMeta> {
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
        let [s_chunks, s_refs, s_geom, s_bdefs, s_brefs] = self.starts;
        if !summarized {
            tables.chunks.truncate(s_chunks);
        }
        if oversized {
            flags |= RevisionMeta::OVERSIZED_STREAMING;
        } else if summarized {
            flags |= RevisionMeta::SUMMARIZED;
        }
        let stored = |chunk| {
            let slot = TOLERANCE_CHUNKS.iter().position(|&at| at == chunk)?;
            self.tol_doubles.get(slot).copied().flatten()
        };
        if head == "tvertex" {
            let long_fifth = self.state_bits & IDX_CHUNK4_LONG != 0;
            if vertex_tolerance(long_fifth, stored).is_some_and(is_invalid_vertex_tolerance) {
                flags |= RevisionMeta::INVALID_TVERTEX_TOL;
            }
        } else if head == "tedge"
            && edge_tolerance(stored).is_some_and(|value| tolerance_length(value).is_none())
        {
            flags |= RevisionMeta::INVALID_TEDGE_TOL;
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
        let [head_ref0, ..] = self.head_refs;
        let chunk0 = head_ref0.map(|value| match SlotId::new(value) {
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
            header_len,
            attr_layout: layout,
            attr_next,
            attr_owner,
            chunk0,
            chunks: Span::between(s_chunks, tables.chunks.len())?,
            refs: Span::between(s_refs, tables.refs.len())?,
            geometry: Span::between(s_geom, tables.geometry.len())?,
            binder_defs: Span::between(s_bdefs, tables.binder_defs.len())?,
            binder_refs: Span::between(s_brefs, tables.binder_refs.len())?,
        })
    }
}

impl<'b, G: FrameGate<Refusal = StreamFailure>> RecordSink<'b> for RecordIndexer<'_, '_, G> {
    type Refusal = StreamFailure;

    fn begin_payload(&mut self, parts: &[&'b str]) {
        if self.tables.is_none() {
            return;
        }
        if history_section_chain(parts) {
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
        match self.token_count.checked_add(1) {
            Some(next) => self.token_count = next,
            None => self.state_bits |= IDX_OVERFLOW,
        }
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
            ScanToken::Str(value) => {
                match self.string_bytes.checked_add(u64_from_index(value.len())) {
                    Some(next) => self.string_bytes = next,
                    None => self.state_bits |= IDX_OVERFLOW,
                }
            }
            ScanToken::Ident(name) | ScanToken::SubIdent(name) => {
                match self.string_bytes.checked_add(u64_from_index(name.len())) {
                    Some(next) => self.string_bytes = next,
                    None => self.state_bits |= IDX_OVERFLOW,
                }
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
            match self.chunk_index.checked_add(1) {
                Some(next) => self.chunk_index = next,
                None => self.state_bits |= IDX_OVERFLOW,
            }
            if let Some(slot) = usize::try_from(index).ok().filter(|&slot| slot < 5) {
                if let Some(cell) = self.head.get_mut(slot) {
                    *cell = value.map_or(ChunkClass::Other, ChunkClass::of);
                }
                if let Some(Token::Ref(reference)) = value {
                    if let Some(cell) = self.head_refs.get_mut(slot) {
                        *cell = Some(*reference);
                    }
                }
            }
            if index == 1 && matches!(value, Some(Token::Long(key)) if *key >= 0) {
                self.state_bits |= IDX_KEYED;
            }
            if index == 4 && matches!(value, Some(Token::Long(_))) {
                self.state_bits |= IDX_CHUNK4_LONG;
            }
            if let Some(Token::Double(tol)) = value {
                if let Some(slot) = TOLERANCE_CHUNKS
                    .iter()
                    .position(|&at| u64_from_index(at) == index)
                {
                    if let Some(cell) = self.tol_doubles.get_mut(slot) {
                        *cell = Some(*tol);
                    }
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
        self.gate.nest(depth)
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
            save_format_version: crate::kernel_header::BinaryHeader::parse(bytes)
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

    /// Frame the records of `span` and give each one to `each` with its name,
    /// its extent and, for the first `indexed` ones, its metadata. Where `each`
    /// returns `false`, the table entries of the record are rolled back, so
    /// that a discarded record never leaks references into revision
    /// resolution. Returns how many records the span frames to.
    fn frame_span(
        &mut self,
        span: Range<usize>,
        extent: Extent,
        indexed: usize,
        each: impl FnMut(&mut Tables, &str, Range<usize>, Option<RevisionMeta>) -> bool,
    ) -> Result<usize, StreamFailure> {
        let mut gate = SessionGate::new(self.ctx);
        self.frame_span_with_gate(span, extent, indexed, &mut gate, each)
    }

    fn frame_span_with_gate<G: FrameGate<Refusal = StreamFailure>>(
        &mut self,
        span: Range<usize>,
        extent: Extent,
        indexed: usize,
        gate: &mut G,
        mut each: impl FnMut(&mut Tables, &str, Range<usize>, Option<RevisionMeta>) -> bool,
    ) -> Result<usize, StreamFailure> {
        let mut scanner = RecordScanner::new(self.bytes, span.clone(), self.width, extent)?;
        let mut pos = span.start;
        let mut count = 0_usize;
        while pos < span.end {
            let mark = self.tables.checkpoint();
            let tables = (count < indexed).then_some(&mut self.tables);
            let mut sink = RecordIndexer::new(gate, tables);
            let RecordScan::Record { end } = scanner.scan(pos, &mut sink)? else {
                break;
            };
            let meta = sink.finish(scanner.name(), pos, end, scanner.header_len());
            count = count.checked_add(1).ok_or_else(|| {
                StreamFailure::from_operation(CodecError::malformed("record count overflow"))
            })?;
            gate.admit(count)?;
            if !each(&mut self.tables, scanner.name(), pos..end, meta) {
                self.tables.rollback(mark);
            }
            pos = end;
        }
        Ok(count)
    }

    fn frame_delta_states_serial(
        &mut self,
        offsets: &[usize],
        census: &mut SnapshotCensus,
    ) -> Result<Option<DeltaStateParts>, StreamFailure> {
        let bytes = self.bytes;
        let width = self.width;
        let mut states = Vec::new();
        if states.try_reserve_exact(offsets.len()).is_err() {
            return Ok(None);
        }
        let mut changes = Vec::new();
        let mut rows: Vec<Row> = Vec::new();
        let mut snapshots: Vec<(Option<RevisionMeta>, bool)> = Vec::new();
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
            let start = state_records_start(bytes, body_end, width);
            let limit = match ordinal.checked_add(1).and_then(|next| offsets.get(next)) {
                Some(&next) => match next.checked_add(1) {
                    Some(end) => end,
                    None => return Ok(None),
                },
                None => bytes.len(),
            };
            if start < limit {
                self.frame_span(
                    start..limit,
                    Extent::OpenEnd,
                    usize::MAX,
                    |tables, name, row, meta| {
                        let keep = census.count(name);
                        let snapshot = if keep {
                            let at = snapshots.len();
                            snapshots.push((meta, ends_at_terminator(bytes, &row)));
                            Some(at)
                        } else {
                            None
                        };
                        rows.push(Row {
                            start: row.start,
                            end: row.end,
                            kind: tables.intern(name).unwrap_or(RecordKindTag(u32::MAX)),
                            snapshot,
                        });
                        keep
                    },
                )?;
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
        Ok(Some(DeltaStateParts {
            states,
            changes,
            rows,
            snapshots,
        }))
    }

    fn frame_delta_states_parallel(
        &mut self,
        offsets: &[usize],
        scan_start: usize,
        avail_helpers: usize,
    ) -> Option<(DeltaStateParts, SnapshotCensus)> {
        let workers = cadmpeg_core::parallelism()
            .min(avail_helpers.checked_add(1).unwrap_or(avail_helpers))
            .min(8)
            .min(offsets.len());
        self.frame_delta_states_parallel_with_workers(offsets, scan_start, workers)
    }

    fn frame_delta_states_parallel_with_workers(
        &mut self,
        offsets: &[usize],
        scan_start: usize,
        workers: usize,
    ) -> Option<(DeltaStateParts, SnapshotCensus)> {
        let bytes = self.bytes;
        let width = self.width;
        let headroom = usize::try_from(self.ctx.nesting_headroom()).ok();
        let entity_cap = usize::try_from(self.ctx.policy().limits.max_entities).ok()?;
        let workers = workers.min(8).min(offsets.len());
        if workers < 2 {
            return None;
        }
        let ranges = partition_delta_offsets(offsets, scan_start, bytes.len(), workers);
        if ranges.len() < 2 {
            return None;
        }
        let remaining = std::sync::atomic::AtomicUsize::new(entity_cap);
        let chunks: Vec<Option<DeltaStateChunk>> =
            cadmpeg_core::parallelism::Schedule::at_once(workers).map(ranges.len(), |idx| {
                let range = ranges.get(idx)?;
                let mut tables = Tables::default();
                let mut states = Vec::new();
                if states.try_reserve_exact(range.len()).is_err() {
                    return None;
                }
                let mut changes = Vec::new();
                let mut rows: Vec<Row> = Vec::new();
                let mut snapshots: Vec<(Option<RevisionMeta>, bool)> = Vec::new();
                let mut local_census = SnapshotCensus::default();
                let mut max_depth = 0_usize;
                let mut admitted = 0_usize;
                let mut quota = 0_usize;
                let result = (|| {
                    for ordinal in range.clone() {
                        let offset = *offsets.get(ordinal)?;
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
                            Err(_) => return None,
                        };
                        let first_row = rows.len();
                        let start = state_records_start(bytes, body_end, width);
                        let limit = match ordinal.checked_add(1).and_then(|next| offsets.get(next))
                        {
                            Some(&next) => next.checked_add(1)?,
                            None => bytes.len(),
                        };
                        if start < limit {
                            let mut gate = ChunkDepthGate {
                                depth_cap: headroom,
                                max_depth: 0,
                                remaining: &remaining,
                                quota,
                            };
                            let span_res = (|| {
                                let mut scanner =
                                    RecordScanner::new(bytes, start..limit, width, Extent::OpenEnd)
                                        .ok()?;
                                let mut pos = start;
                                let mut count = 0_usize;
                                while pos < limit {
                                    let mark = tables.checkpoint();
                                    let mut sink = RecordIndexer::new(&mut gate, Some(&mut tables));
                                    let RecordScan::Record { end } =
                                        scanner.scan(pos, &mut sink).ok()?
                                    else {
                                        break;
                                    };
                                    let name = scanner.name();
                                    let meta = sink.finish(name, pos, end, scanner.header_len());
                                    count = count.checked_add(1)?;
                                    gate.admit(count).ok()?;
                                    let keep = local_census.count(name);
                                    let row_range = pos..end;
                                    let snapshot = if keep {
                                        let at = snapshots.len();
                                        snapshots
                                            .push((meta, ends_at_terminator(bytes, &row_range)));
                                        Some(at)
                                    } else {
                                        None
                                    };
                                    rows.push(Row {
                                        start: row_range.start,
                                        end: row_range.end,
                                        kind: tables
                                            .intern(name)
                                            .unwrap_or(RecordKindTag(u32::MAX)),
                                        snapshot,
                                    });
                                    if !keep {
                                        tables.rollback(mark);
                                    }
                                    pos = end;
                                }
                                Some(count)
                            })();
                            quota = gate.quota;
                            let count = span_res?;
                            max_depth = max_depth.max(gate.max_depth);
                            admitted = admitted.checked_add(count)?;
                        }
                        let (Some(change_span), Some(row_span)) = (
                            Span::between(first_change, changes.len()),
                            Span::between(first_row, rows.len()),
                        ) else {
                            return None;
                        };
                        states.push(ArchiveState {
                            header,
                            changes: change_span,
                            rows: row_span,
                        });
                    }
                    Some(DeltaStateChunk {
                        tables,
                        states,
                        changes,
                        rows,
                        snapshots,
                        max_depth,
                        admitted,
                    })
                })();
                if quota > 0 {
                    remaining.fetch_add(quota, std::sync::atomic::Ordering::Relaxed);
                }
                result
            });

        // Pre-validate every chunk and all merged index bounds before mutating
        // `self.ctx` or `self.tables` so any refusal falls back cleanly.
        let mut total_chunks = self.tables.chunks.len();
        let mut total_refs = self.tables.refs.len();
        let mut total_geom = self.tables.geometry.len();
        let mut total_bdefs = self.tables.binder_defs.len();
        let mut total_brefs = self.tables.binder_refs.len();
        let mut total_kinds = self.tables.kind_names.len();
        let mut total_states = 0_usize;
        let mut total_changes = 0_usize;
        let mut total_rows = 0_usize;
        let mut total_snapshots = 0_usize;
        let mut total_admitted = 0_usize;
        let mut max_depth = 0_usize;
        let mut ready = Vec::new();
        if ready.try_reserve_exact(chunks.len()).is_err() {
            return None;
        }
        for chunk_opt in chunks {
            let chunk = chunk_opt?;
            let [tc_off, tr_off, tg_off, tbd_off, tbr_off] = [
                u32::try_from(total_chunks).ok()?,
                u32::try_from(total_refs).ok()?,
                u32::try_from(total_geom).ok()?,
                u32::try_from(total_bdefs).ok()?,
                u32::try_from(total_brefs).ok()?,
            ];
            let change_offset = u32::try_from(total_changes).ok()?;
            let row_offset = u32::try_from(total_rows).ok()?;
            total_chunks = total_chunks.checked_add(chunk.tables.chunks.len())?;
            total_refs = total_refs.checked_add(chunk.tables.refs.len())?;
            total_geom = total_geom.checked_add(chunk.tables.geometry.len())?;
            total_bdefs = total_bdefs.checked_add(chunk.tables.binder_defs.len())?;
            total_brefs = total_brefs.checked_add(chunk.tables.binder_refs.len())?;
            total_kinds = total_kinds.checked_add(chunk.tables.kind_names.len())?;
            total_states = total_states.checked_add(chunk.states.len())?;
            total_changes = total_changes.checked_add(chunk.changes.len())?;
            total_rows = total_rows.checked_add(chunk.rows.len())?;
            total_snapshots = total_snapshots.checked_add(chunk.snapshots.len())?;
            total_admitted = total_admitted.checked_add(chunk.admitted)?;
            max_depth = max_depth.max(chunk.max_depth);
            for (meta, _) in &chunk.snapshots {
                if let Some(meta) = meta {
                    let kind_idx = usize::try_from(meta.kind.0).ok()?;
                    if kind_idx >= chunk.tables.kind_names.len() {
                        return None;
                    }
                    if meta.chunks.shift(tc_off).is_none()
                        || meta.refs.shift(tr_off).is_none()
                        || meta.geometry.shift(tg_off).is_none()
                        || meta.binder_defs.shift(tbd_off).is_none()
                        || meta.binder_refs.shift(tbr_off).is_none()
                    {
                        return None;
                    }
                }
            }
            for row in &chunk.rows {
                if row.kind.0 != u32::MAX {
                    let kind_idx = usize::try_from(row.kind.0).ok()?;
                    if kind_idx >= chunk.tables.kind_names.len() {
                        return None;
                    }
                }
            }
            for state in &chunk.states {
                if state.changes.shift(change_offset).is_none()
                    || state.rows.shift(row_offset).is_none()
                {
                    return None;
                }
            }
            ready.push(chunk);
        }
        if u32::try_from(total_chunks).is_err()
            || u32::try_from(total_refs).is_err()
            || u32::try_from(total_geom).is_err()
            || u32::try_from(total_bdefs).is_err()
            || u32::try_from(total_brefs).is_err()
            || u32::try_from(total_kinds).is_err()
            || u32::try_from(total_changes).is_err()
            || u32::try_from(total_rows).is_err()
        {
            return None;
        }
        if headroom.is_some_and(|cap| max_depth > cap) {
            return None;
        }

        // Probe nesting and entity admission on an isolated checkpoint before
        // committing any mutation, so refusal falls back to the serial loop.
        let probe_arena = cadmpeg_core::decode::DecodeArena::new();
        let probe_ctx = self.ctx.checkpoint().resume(&probe_arena);
        {
            let mut probe_gate = SessionGate::new(&probe_ctx);
            if probe_gate.nest(max_depth).is_err() || probe_gate.admit(total_admitted).is_err() {
                return None;
            }
        }
        if !self.ctx.accept_trace(&probe_ctx.take_trace()) {
            return None;
        }

        let mut states = Vec::new();
        let mut changes = Vec::new();
        let mut rows = Vec::new();
        let mut snapshots = Vec::new();
        if states.try_reserve_exact(total_states).is_err()
            || changes.try_reserve_exact(total_changes).is_err()
            || rows.try_reserve_exact(total_rows).is_err()
            || snapshots.try_reserve_exact(total_snapshots).is_err()
        {
            return None;
        }
        let mut census = SnapshotCensus::default();
        for chunk in ready {
            let [tc_off, tr_off, tg_off, tbd_off, tbr_off] = [
                u32::try_from(self.tables.chunks.len()).ok()?,
                u32::try_from(self.tables.refs.len()).ok()?,
                u32::try_from(self.tables.geometry.len()).ok()?,
                u32::try_from(self.tables.binder_defs.len()).ok()?,
                u32::try_from(self.tables.binder_refs.len()).ok()?,
            ];
            let change_offset = u32::try_from(changes.len()).ok()?;
            let row_offset = u32::try_from(rows.len()).ok()?;
            let snapshot_offset = snapshots.len();
            let mut kind_remap = Vec::new();
            if kind_remap
                .try_reserve_exact(chunk.tables.kind_names.len())
                .is_err()
            {
                return None;
            }
            for name in chunk.tables.kind_names {
                kind_remap.push(self.tables.intern(&name)?);
            }
            self.tables.chunks.extend(chunk.tables.chunks);
            self.tables.refs.extend(chunk.tables.refs);
            self.tables.geometry.extend(chunk.tables.geometry);
            self.tables.binder_defs.extend(chunk.tables.binder_defs);
            self.tables.binder_refs.extend(chunk.tables.binder_refs);
            for mut state in chunk.states {
                state.changes = state.changes.shift(change_offset)?;
                state.rows = state.rows.shift(row_offset)?;
                states.push(state);
            }
            changes.extend(chunk.changes);
            for mut row in chunk.rows {
                if row.kind.0 != u32::MAX {
                    let kind_idx = usize::try_from(row.kind.0).ok()?;
                    row.kind = *kind_remap.get(kind_idx)?;
                    if let Some(name) = self
                        .tables
                        .kind_names
                        .get(usize::try_from(row.kind.0).ok()?)
                    {
                        // discarded-value: row snapshot membership was already recorded by each chunk
                        let _ = census.count(name);
                    }
                }
                row.snapshot = row.snapshot.and_then(|at| snapshot_offset.checked_add(at));
                rows.push(row);
            }
            for (meta_opt, terminated) in chunk.snapshots {
                let rebased = match meta_opt {
                    Some(mut meta) => {
                        let kind_idx = usize::try_from(meta.kind.0).ok()?;
                        meta.kind = *kind_remap.get(kind_idx)?;
                        meta.chunks = meta.chunks.shift(tc_off)?;
                        meta.refs = meta.refs.shift(tr_off)?;
                        meta.geometry = meta.geometry.shift(tg_off)?;
                        meta.binder_defs = meta.binder_defs.shift(tbd_off)?;
                        meta.binder_refs = meta.binder_refs.shift(tbr_off)?;
                        Some(meta)
                    }
                    None => None,
                };
                snapshots.push((rebased, terminated));
            }
        }
        Some((
            DeltaStateParts {
                states,
                changes,
                rows,
                snapshots,
            },
            census,
        ))
    }

    fn run(mut self, offsets: Option<&[usize]>) -> Result<Option<Parts>, StreamFailure> {
        let bytes = self.bytes;
        let width = self.width;
        let scan_start = self
            .history_boundary
            .checked_sub(1)
            .map_or(0, |boundary| boundary.min(bytes.len()));
        let offsets = match offsets {
            Some(offsets) => Cow::Borrowed(offsets),
            None => {
                let Some(found) = bytes.get(scan_start..).and_then(|tail| {
                    delta_state_offsets(tail, width)
                        .into_iter()
                        .map(|offset| scan_start.checked_add(offset))
                        .collect()
                }) else {
                    return Ok(None);
                };
                Cow::Owned(found)
            }
        };
        let avail = cadmpeg_core::parallelism::available_helpers();
        let (delta_parts, census) = if offsets.len() >= PARALLEL_DELTA_MIN_STATES
            && bytes
                .len()
                .checked_sub(scan_start)
                .is_some_and(|span| span >= PARALLEL_DELTA_MIN_BYTES)
            && cadmpeg_core::parallelism() >= 2
            && avail >= 2
            && self.ctx.resource_refusal().is_none()
        {
            if let Some(parallel) = self.frame_delta_states_parallel(&offsets, scan_start, avail) {
                parallel
            } else {
                let mut census = SnapshotCensus::default();
                let Some(serial) = self.frame_delta_states_serial(&offsets, &mut census)? else {
                    return Ok(None);
                };
                (serial, census)
            }
        } else {
            let mut census = SnapshotCensus::default();
            let Some(serial) = self.frame_delta_states_serial(&offsets, &mut census)? else {
                return Ok(None);
            };
            (serial, census)
        };
        let DeltaStateParts {
            states,
            changes,
            rows,
            snapshots,
        } = delta_parts;
        if states.is_empty() {
            return Ok(None);
        }
        let SnapshotBinding { ids, active } = census.bind(changes.iter().copied());
        let archived = ids.map_or(0, |_| snapshots.len());
        if archived == 0 {
            self.tables.clear_entries();
        }
        let Some((prefix, prefix_count)) = self.frame_prefix(active)? else {
            return Ok(None);
        };
        let Some(active) = active else {
            return Ok(None);
        };
        if !holds_active(prefix_count, active, archived != 0) {
            return Ok(None);
        }
        let mut meta = prefix;
        meta.truncate(active);
        if archived != 0 {
            SessionGate::new(self.ctx).admit(archived)?;
            for (row_meta, terminated) in snapshots {
                let Some(row_meta) = row_meta.filter(|_| terminated) else {
                    return Ok(None);
                };
                meta.push(row_meta);
            }
        }
        if active.checked_add(archived) != Some(meta.len()) || u32::try_from(meta.len()).is_err() {
            return Ok(None);
        }
        let state_rows = rows
            .iter()
            .map(|row| {
                let revision = match row.snapshot {
                    Some(at) if archived != 0 => Some(RevisionId::from_index(
                        u32::try_from(active.checked_add(at)?).ok()?,
                    )),
                    _ => None,
                };
                Some(StateRow {
                    revision,
                    byte_start: u64_from_index(row.start),
                    byte_len: u64_from_index(row.end.checked_sub(row.start)?),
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
        let Some(span) = active_span(self.bytes) else {
            return Ok(None);
        };
        let workers = cadmpeg_core::parallelism();
        let avail = cadmpeg_core::parallelism::available_helpers();
        if let Some(active_count) = active {
            if self.bytes.len() >= PARALLEL_PREFIX_MIN_BYTES
                && active_count >= PARALLEL_PREFIX_MIN_ACTIVE
                && workers >= 2
                && avail >= 2
                && self.ctx.resource_refusal().is_none()
            {
                if let Some(result) = self.frame_prefix_parallel(span.clone(), active_count, avail)
                {
                    return Ok(Some(result));
                }
            }
        }
        let mut metas = Vec::new();
        let count =
            self.frame_span(span, Extent::Exact, active.unwrap_or(0), |_, _, _, meta| {
                metas.extend(meta);
                true
            })?;
        // Records past the active count frame and charge, and are dropped.
        Ok((metas.len() == active.unwrap_or(0).min(count)).then_some((metas, count)))
    }

    fn frame_prefix_parallel(
        &mut self,
        span: Range<usize>,
        active: usize,
        avail_helpers: usize,
    ) -> Option<(Vec<RevisionMeta>, usize)> {
        let bytes = self.bytes;
        let width = self.width;
        let limit = span.end;
        let headroom = usize::try_from(self.ctx.nesting_headroom()).ok();
        let entity_cap = usize::try_from(self.ctx.policy().limits.max_entities).ok()?;
        if active > entity_cap {
            return None;
        }
        let k = avail_helpers.checked_add(1)?.min(8);
        let mut starts = vec![span.start];
        for i in 1..k {
            let offset = span.len().checked_mul(i)?.checked_div(k)?;
            let target = span.start.checked_add(offset)?;
            if let Some(cand) = find_candidate_prefix_start(bytes, target, limit, width) {
                if let Some(after_start) = span.start.checked_add(1) {
                    if (after_start..limit).contains(&cand) {
                        starts.push(cand);
                    }
                }
            }
        }
        starts.sort_unstable();
        starts.dedup();
        if starts.len() < 2 {
            return None;
        }

        let depth_cap = headroom.map_or(SPECULATIVE_PREFIX_MAX_DEPTH, |cap| {
            cap.min(SPECULATIVE_PREFIX_MAX_DEPTH)
        });
        let remaining = std::sync::atomic::AtomicUsize::new(entity_cap);
        let chunks: Vec<Option<PrefixChunk>> =
            cadmpeg_core::parallelism::Schedule::at_once(k).map(starts.len(), |idx| {
                let start = *starts.get(idx)?;
                let end = idx
                    .checked_add(1)
                    .and_then(|next| starts.get(next))
                    .copied()
                    .unwrap_or(limit);
                let cap = if idx == 0 { headroom } else { Some(depth_cap) };
                frame_prefix_chunk(bytes, start..end, limit, width, cap, &remaining)
            });

        let mut chunk_iter = starts.into_iter().zip(chunks).peekable();
        let (_, first_opt) = chunk_iter.next()?;
        let first = first_opt?;
        let mut cur_pos = first.end_pos;
        let mut total_count = first.metas.len();
        let mut max_depth = first.max_depth;
        let mut stitched = vec![first];

        while cur_pos < limit {
            while chunk_iter.next_if(|(start, _)| *start < cur_pos).is_some() {}
            let next_chunk = match chunk_iter
                .next_if(|(start, _)| *start == cur_pos)
                .and_then(|(_, ch)| ch)
            {
                Some(ch) => ch,
                None => {
                    let gap_end = chunk_iter.peek().map_or(limit, |(start, _)| *start);
                    let gap_budget =
                        std::sync::atomic::AtomicUsize::new(entity_cap.checked_sub(total_count)?);
                    frame_prefix_chunk(
                        bytes,
                        cur_pos..gap_end,
                        limit,
                        width,
                        headroom,
                        &gap_budget,
                    )?
                }
            };
            total_count = total_count.checked_add(next_chunk.metas.len())?;
            if total_count > active {
                return None;
            }
            max_depth = max_depth.max(next_chunk.max_depth);
            cur_pos = next_chunk.end_pos;
            stitched.push(next_chunk);
        }

        if cur_pos != limit || total_count != active {
            return None;
        }
        if headroom.is_some_and(|cap| max_depth > cap) {
            return None;
        }

        let mut total_chunks = self.tables.chunks.len();
        let mut total_refs = self.tables.refs.len();
        let mut total_geom = self.tables.geometry.len();
        let mut total_bdefs = self.tables.binder_defs.len();
        let mut total_brefs = self.tables.binder_refs.len();
        let mut total_kinds = self.tables.kind_names.len();
        for chunk in &stitched {
            let [tc_off, tr_off, tg_off, tbd_off, tbr_off] = [
                u32::try_from(total_chunks).ok()?,
                u32::try_from(total_refs).ok()?,
                u32::try_from(total_geom).ok()?,
                u32::try_from(total_bdefs).ok()?,
                u32::try_from(total_brefs).ok()?,
            ];
            total_chunks = total_chunks.checked_add(chunk.tables.chunks.len())?;
            total_refs = total_refs.checked_add(chunk.tables.refs.len())?;
            total_geom = total_geom.checked_add(chunk.tables.geometry.len())?;
            total_bdefs = total_bdefs.checked_add(chunk.tables.binder_defs.len())?;
            total_brefs = total_brefs.checked_add(chunk.tables.binder_refs.len())?;
            total_kinds = total_kinds.checked_add(chunk.tables.kind_names.len())?;
            for meta in &chunk.metas {
                let kind_idx = usize::try_from(meta.kind.0).ok()?;
                if kind_idx >= chunk.tables.kind_names.len() {
                    return None;
                }
                if meta.chunks.shift(tc_off).is_none()
                    || meta.refs.shift(tr_off).is_none()
                    || meta.geometry.shift(tg_off).is_none()
                    || meta.binder_defs.shift(tbd_off).is_none()
                    || meta.binder_refs.shift(tbr_off).is_none()
                {
                    return None;
                }
            }
        }
        if u32::try_from(total_chunks).is_err()
            || u32::try_from(total_refs).is_err()
            || u32::try_from(total_geom).is_err()
            || u32::try_from(total_bdefs).is_err()
            || u32::try_from(total_brefs).is_err()
            || u32::try_from(total_kinds).is_err()
        {
            return None;
        }

        // Probe nesting and entity admission on an isolated checkpoint before
        // touching `self.ctx` or `self.tables`, so any refusal falls back to
        // serial `frame_span` with zero mutation or double-charge.
        let probe_arena = cadmpeg_core::decode::DecodeArena::new();
        let probe_ctx = self.ctx.checkpoint().resume(&probe_arena);
        {
            let mut probe_gate = SessionGate::new(&probe_ctx);
            if probe_gate.nest(max_depth).is_err() || probe_gate.admit(total_count).is_err() {
                return None;
            }
        }
        if !self.ctx.accept_trace(&probe_ctx.take_trace()) {
            return None;
        }

        let mut metas = Vec::new();
        if metas.try_reserve_exact(active).is_err() {
            return None;
        }
        for chunk in stitched {
            let [tc_off, tr_off, tg_off, tbd_off, tbr_off] = [
                u32::try_from(self.tables.chunks.len()).ok()?,
                u32::try_from(self.tables.refs.len()).ok()?,
                u32::try_from(self.tables.geometry.len()).ok()?,
                u32::try_from(self.tables.binder_defs.len()).ok()?,
                u32::try_from(self.tables.binder_refs.len()).ok()?,
            ];
            let mut kind_remap = Vec::new();
            if kind_remap
                .try_reserve_exact(chunk.tables.kind_names.len())
                .is_err()
            {
                return None;
            }
            for name in chunk.tables.kind_names {
                kind_remap.push(self.tables.intern(&name)?);
            }
            self.tables.chunks.extend(chunk.tables.chunks);
            self.tables.refs.extend(chunk.tables.refs);
            self.tables.geometry.extend(chunk.tables.geometry);
            self.tables.binder_defs.extend(chunk.tables.binder_defs);
            self.tables.binder_refs.extend(chunk.tables.binder_refs);
            for mut meta in chunk.metas {
                let kind_idx = usize::try_from(meta.kind.0).ok()?;
                meta.kind = *kind_remap.get(kind_idx)?;
                meta.chunks = meta.chunks.shift(tc_off)?;
                meta.refs = meta.refs.shift(tr_off)?;
                meta.geometry = meta.geometry.shift(tg_off)?;
                meta.binder_defs = meta.binder_defs.shift(tbd_off)?;
                meta.binder_refs = meta.binder_refs.shift(tbr_off)?;
                metas.push(meta);
            }
        }
        Some((metas, total_count))
    }
}

const PARALLEL_PREFIX_MIN_BYTES: usize = 8 << 20;
const PARALLEL_PREFIX_MIN_ACTIVE: usize = 4_096;
const PARALLEL_PREFIX_SCAN_BYTES: usize = 64 << 10;
const SPECULATIVE_PREFIX_MAX_DEPTH: usize = 256;
const PARALLEL_PREFIX_ENTITY_BATCH: usize = 512;
const PARALLEL_DELTA_MIN_STATES: usize = 8;
const PARALLEL_DELTA_MIN_BYTES: usize = 256 * 1024;

struct DeltaStateParts {
    states: Vec<ArchiveState>,
    changes: Vec<EntityChange>,
    rows: Vec<Row>,
    snapshots: Vec<(Option<RevisionMeta>, bool)>,
}

struct DeltaStateChunk {
    tables: Tables,
    states: Vec<ArchiveState>,
    changes: Vec<EntityChange>,
    rows: Vec<Row>,
    snapshots: Vec<(Option<RevisionMeta>, bool)>,
    max_depth: usize,
    admitted: usize,
}

fn partition_delta_offsets(
    offsets: &[usize],
    scan_start: usize,
    bytes_len: usize,
    workers: usize,
) -> Vec<Range<usize>> {
    let chunk_count = workers.min(offsets.len());
    if chunk_count < 2 {
        let mut single = Vec::new();
        if !offsets.is_empty() {
            single.push(0..offsets.len());
        }
        return single;
    }
    let Some(total_bytes) = bytes_len.checked_sub(scan_start) else {
        return Vec::new();
    };
    let mut ranges = Vec::new();
    if ranges.try_reserve(chunk_count).is_err() {
        return Vec::new();
    }
    let mut start = 0_usize;
    for idx in 1..chunk_count {
        if start >= offsets.len() {
            break;
        }
        let target = total_bytes
            .checked_mul(idx)
            .and_then(|num| num.checked_div(chunk_count))
            .and_then(|delta| scan_start.checked_add(delta))
            .unwrap_or(bytes_len);
        let mut end = start;
        while offsets.get(end).is_some_and(|&offset| offset < target) {
            let Some(next) = end.checked_add(1) else {
                break;
            };
            end = next;
        }
        if end == start {
            let Some(next) = end.checked_add(1) else {
                break;
            };
            end = next;
        }
        ranges.push(start..end);
        start = end;
    }
    if start < offsets.len() {
        ranges.push(start..offsets.len());
    }
    ranges
}

fn draw_prefix_entity_quota(remaining: &std::sync::atomic::AtomicUsize) -> usize {
    let mut current = remaining.load(std::sync::atomic::Ordering::Relaxed);
    loop {
        if current == 0 {
            return 0;
        }
        let take = current.min(PARALLEL_PREFIX_ENTITY_BATCH);
        let Some(next) = current.checked_sub(take) else {
            return 0;
        };
        match remaining.compare_exchange_weak(
            current,
            next,
            std::sync::atomic::Ordering::Relaxed,
            std::sync::atomic::Ordering::Relaxed,
        ) {
            Ok(_) => return take,
            Err(observed) => current = observed,
        }
    }
}

struct PrefixChunk {
    tables: Tables,
    metas: Vec<RevisionMeta>,
    end_pos: usize,
    max_depth: usize,
}

struct ChunkDepthGate<'q> {
    depth_cap: Option<usize>,
    max_depth: usize,
    remaining: &'q std::sync::atomic::AtomicUsize,
    quota: usize,
}

impl FrameGate for ChunkDepthGate<'_> {
    type Refusal = StreamFailure;

    fn nest(&mut self, depth: usize) -> Result<(), StreamFailure> {
        self.max_depth = self.max_depth.max(depth);
        if self.depth_cap.is_some_and(|cap| depth > cap) {
            return Err(StreamFailure::from_operation(CodecError::malformed(
                "speculative prefix chunk exceeded depth cap",
            )));
        }
        Ok(())
    }

    fn admit(&mut self, _records: usize) -> Result<(), StreamFailure> {
        if self.quota == 0 {
            self.quota = draw_prefix_entity_quota(self.remaining);
        }
        self.quota = self.quota.checked_sub(1).ok_or_else(|| {
            StreamFailure::from_operation(CodecError::malformed(
                "speculative prefix chunk exceeded entity quota",
            ))
        })?;
        Ok(())
    }
}

struct ProbeSink {
    depth_ok: bool,
}

impl<'b> RecordSink<'b> for ProbeSink {
    type Refusal = StreamFailure;

    fn token(&mut self, _token: ScanToken<'b>) {}

    fn subtype_depth(&mut self, depth: usize) -> Result<(), StreamFailure> {
        if depth > SPECULATIVE_PREFIX_MAX_DEPTH {
            self.depth_ok = false;
            return Err(StreamFailure::from_operation(CodecError::malformed(
                "probe exceeded depth",
            )));
        }
        Ok(())
    }
}

fn find_candidate_prefix_start(
    bytes: &[u8],
    target: usize,
    limit: usize,
    width: RefWidth,
) -> Option<usize> {
    let scan_start = target.max(1);
    let scan_end = target
        .checked_add(PARALLEL_PREFIX_SCAN_BYTES)
        .map_or(limit, |end| end.min(limit));
    let mut pos = scan_start;
    while let Some(probe_end) = pos.checked_add(2) {
        if probe_end >= scan_end {
            break;
        }
        if let Some(prev) = pos.checked_sub(1) {
            if bytes.get(prev) == Some(&0x11) && matches!(bytes.get(pos), Some(0x0d | 0x0e)) {
                let len = usize::from(*bytes.get(pos.checked_add(1)?)?);
                if (1..=64).contains(&len) {
                    if let Some(word_end) = probe_end.checked_add(len) {
                        if word_end <= limit
                            && bytes.get(probe_end..word_end).is_some_and(|word| {
                                word.iter()
                                    .all(|&b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                            })
                            && probe_prefix_records(bytes, pos, limit, width)
                        {
                            return Some(pos);
                        }
                    }
                }
            }
        }
        pos = pos.checked_add(1)?;
    }
    None
}

fn probe_prefix_records(bytes: &[u8], start: usize, limit: usize, width: RefWidth) -> bool {
    let Ok(mut scanner) = RecordScanner::new(bytes, start..limit, width, Extent::Exact) else {
        return false;
    };
    let mut pos = start;
    for _ in 0..3 {
        if pos >= limit {
            return true;
        }
        let mut sink = ProbeSink { depth_ok: true };
        match scanner.scan(pos, &mut sink) {
            Ok(RecordScan::Record { end }) if sink.depth_ok && end > pos => {
                pos = end;
            }
            _ => return false,
        }
    }
    true
}

struct ChunkIndexer<'t, 'g, 'q> {
    gate: &'g mut ChunkDepthGate<'q>,
    tables: &'t mut Tables,
    embedded: EmbeddedNameState,
    token_count: u64,
    string_bytes: u64,
    chunk_index: u64,
    head: [ChunkClass; 5],
    head_refs: [Option<i64>; 5],
    tol_doubles: [Option<f64>; 4],
    state_bits: u8,
    geometry: GeometryRefState,
    binder: BinderRefState,
    starts: [usize; 5],
}

impl<'t, 'g, 'q> ChunkIndexer<'t, 'g, 'q> {
    fn new(gate: &'g mut ChunkDepthGate<'q>, tables: &'t mut Tables) -> Self {
        let starts = tables.checkpoint();
        Self {
            gate,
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
        if let Some(index) = emitted {
            self.tables.geometry.push(index);
        }
        if matches!(token, ScanToken::Value(Token::SubtypeOpen)) {
            self.geometry = GeometryRefState::Open;
        }
    }

    fn binder_step(&mut self, token: &ScanToken<'_>, position: Option<u32>) {
        let previous = std::mem::replace(&mut self.binder, BinderRefState::Idle);
        match (previous, token) {
            (BinderRefState::Open(at), ScanToken::Ident(name) | ScanToken::SubIdent(name)) => {
                if *name == "ref" {
                    self.binder = BinderRefState::Ref;
                } else {
                    self.tables.binder_defs.push(at);
                }
            }
            (BinderRefState::Open(_), ScanToken::Value(Token::Long(index))) => {
                self.tables.binder_refs.push(u64::try_from(*index).ok());
            }
            (BinderRefState::Ref, ScanToken::Value(Token::Long(index))) => {
                self.tables.binder_refs.push(u64::try_from(*index).ok());
            }
            (BinderRefState::Ref, _) => self.tables.binder_refs.push(None),
            _ => {}
        }
        if matches!(token, ScanToken::Value(Token::SubtypeOpen)) {
            match position {
                Some(at) => self.binder = BinderRefState::Open(at),
                None => self.state_bits |= IDX_OVERFLOW,
            }
        }
    }

    fn finish(
        self,
        name: &str,
        byte_start: usize,
        byte_end: usize,
        header_len: u16,
    ) -> Option<RevisionMeta> {
        if matches!(self.binder, BinderRefState::Ref) {
            self.tables.binder_refs.push(None);
        }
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
        let [s_chunks, s_refs, s_geom, s_bdefs, s_brefs] = self.starts;
        if !summarized {
            self.tables.chunks.truncate(s_chunks);
        }
        if oversized {
            flags |= RevisionMeta::OVERSIZED_STREAMING;
        } else if summarized {
            flags |= RevisionMeta::SUMMARIZED;
        }
        let stored = |chunk| {
            let slot = TOLERANCE_CHUNKS.iter().position(|&at| at == chunk)?;
            self.tol_doubles.get(slot).copied().flatten()
        };
        if head == "tvertex" {
            let long_fifth = self.state_bits & IDX_CHUNK4_LONG != 0;
            if vertex_tolerance(long_fifth, stored).is_some_and(is_invalid_vertex_tolerance) {
                flags |= RevisionMeta::INVALID_TVERTEX_TOL;
            }
        } else if head == "tedge"
            && edge_tolerance(stored).is_some_and(|value| tolerance_length(value).is_none())
        {
            flags |= RevisionMeta::INVALID_TEDGE_TOL;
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
        let [head_ref0, ..] = self.head_refs;
        let chunk0 = head_ref0.map(|value| match SlotId::new(value) {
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
            kind: self.tables.intern(name)?,
            token_count: u32::try_from(self.token_count).ok()?,
            estimated_string_bytes: u32::try_from(string_bytes).ok()?,
            chunk_count: u32::try_from(self.chunk_index).ok()?,
            flags,
            header_len,
            attr_layout: layout,
            attr_next,
            attr_owner,
            chunk0,
            chunks: Span::between(s_chunks, self.tables.chunks.len())?,
            refs: Span::between(s_refs, self.tables.refs.len())?,
            geometry: Span::between(s_geom, self.tables.geometry.len())?,
            binder_defs: Span::between(s_bdefs, self.tables.binder_defs.len())?,
            binder_refs: Span::between(s_brefs, self.tables.binder_refs.len())?,
        })
    }
}

impl<'b> RecordSink<'b> for ChunkIndexer<'_, '_, '_> {
    type Refusal = StreamFailure;

    fn begin_payload(&mut self, parts: &[&'b str]) {
        if history_section_chain(parts) {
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
        match self.token_count.checked_add(1) {
            Some(next) => self.token_count = next,
            None => self.state_bits |= IDX_OVERFLOW,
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
            ScanToken::Str(value) => {
                match self.string_bytes.checked_add(u64_from_index(value.len())) {
                    Some(next) => self.string_bytes = next,
                    None => self.state_bits |= IDX_OVERFLOW,
                }
            }
            ScanToken::Ident(name) | ScanToken::SubIdent(name) => {
                match self.string_bytes.checked_add(u64_from_index(name.len())) {
                    Some(next) => self.string_bytes = next,
                    None => self.state_bits |= IDX_OVERFLOW,
                }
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
            match self.chunk_index.checked_add(1) {
                Some(next) => self.chunk_index = next,
                None => self.state_bits |= IDX_OVERFLOW,
            }
            if let Some(slot) = usize::try_from(index).ok().filter(|&slot| slot < 5) {
                if let Some(cell) = self.head.get_mut(slot) {
                    *cell = value.map_or(ChunkClass::Other, ChunkClass::of);
                }
                if let Some(Token::Ref(reference)) = value {
                    if let Some(cell) = self.head_refs.get_mut(slot) {
                        *cell = Some(*reference);
                    }
                }
            }
            if index == 1 && matches!(value, Some(Token::Long(key)) if *key >= 0) {
                self.state_bits |= IDX_KEYED;
            }
            if index == 4 && matches!(value, Some(Token::Long(_))) {
                self.state_bits |= IDX_CHUNK4_LONG;
            }
            if let Some(Token::Double(tol)) = value {
                if let Some(slot) = TOLERANCE_CHUNKS
                    .iter()
                    .position(|&at| u64_from_index(at) == index)
                {
                    if let Some(cell) = self.tol_doubles.get_mut(slot) {
                        *cell = Some(*tol);
                    }
                }
            }
            if let Some(Token::Ref(reference)) = value {
                if *reference >= 0 {
                    self.tables.refs.push(*reference);
                }
            }
            if self.state_bits & IDX_COLLECT_CHUNKS != 0 {
                let summary = value.map_or(ChunkSummary::Other, ChunkSummary::of_raw);
                if !matches!(summary, ChunkSummary::Other) {
                    match u32::try_from(index) {
                        Ok(chunk_index) => self.tables.chunks.push(SparseChunk {
                            chunk_index,
                            value: summary,
                        }),
                        Err(_) => self.state_bits |= IDX_OVERFLOW,
                    }
                }
            }
        }
    }

    fn subtype_depth(&mut self, depth: usize) -> Result<(), StreamFailure> {
        self.gate.nest(depth)
    }
}

fn frame_prefix_chunk(
    bytes: &[u8],
    span: Range<usize>,
    limit: usize,
    width: RefWidth,
    depth_cap: Option<usize>,
    remaining: &std::sync::atomic::AtomicUsize,
) -> Option<PrefixChunk> {
    let mut scanner = RecordScanner::new(bytes, span.start..limit, width, Extent::Exact).ok()?;
    let mut gate = ChunkDepthGate {
        depth_cap,
        max_depth: 0,
        remaining,
        quota: 0,
    };
    let result = (|| {
        let mut tables = Tables::default();
        let mut metas = Vec::new();
        let mut pos = span.start;
        while pos < span.end {
            let mut sink = ChunkIndexer::new(&mut gate, &mut tables);
            let RecordScan::Record { end } = scanner.scan(pos, &mut sink).ok()? else {
                return None;
            };
            let meta = sink.finish(scanner.name(), pos, end, scanner.header_len())?;
            metas.push(meta);
            gate.admit(metas.len()).ok()?;
            pos = end;
        }
        Some(PrefixChunk {
            tables,
            metas,
            end_pos: pos,
            max_depth: gate.max_depth,
        })
    })();
    remaining.fetch_add(gate.quota, std::sync::atomic::Ordering::Relaxed);
    result
}

type Resolved = (
    Tables,
    Box<[Option<SlotId>]>,
    Box<[RevisionMeta]>,
    Box<[SlotId]>,
    HashSet<SlotId, FastBuildHasher>,
);

/// Stage A: map every revision to its slot with [`dense_revision_slots`].
/// Stage B: resolve every non-negative reference, refusing one that names no
/// placed revision.
fn resolve(
    mut tables: Tables,
    active: usize,
    mut meta: Vec<RevisionMeta>,
    changes: &[EntityChange],
) -> Option<Resolved> {
    let rev_to_slot = dense_revision_slots(active, &meta, changes)?;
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

#[cfg(test)]
mod tests {
    use super::{partition_delta_offsets, Builder, Span};
    use crate::history::SnapshotCensus;
    use crate::kernel_header::RefWidth;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceLimits};

    #[test]
    fn span_shift_advances_both_bounds_and_rejects_end_overflow() {
        let span = Span::between(3, 8).expect("valid span");
        assert_eq!(span.range(), 3..8);
        let shifted = span.shift(10).expect("shift fits in u32");
        assert_eq!(shifted.range(), 13..18);

        let start = usize::try_from(u32::MAX - 4).expect("u32 fits in usize");
        let end = usize::try_from(u32::MAX - 1).expect("u32 fits in usize");
        let near_max = Span::between(start, end).expect("valid span near u32::MAX");
        let shifted_start = usize::try_from(u32::MAX - 3).expect("u32 fits in usize");
        let shifted_end = usize::try_from(u32::MAX).expect("u32 fits in usize");
        assert_eq!(
            near_max.shift(1).map(Span::range),
            Some(shifted_start..shifted_end)
        );
        // `start + 2` still fits in u32, while `end + 2` overflows u32.
        assert!(near_max.shift(2).is_none());
        assert!(Span::between(8, 3).is_none());
    }

    #[test]
    fn partition_delta_offsets_is_contiguous_and_non_empty() {
        let offsets = vec![100, 120, 140, 500, 510, 900, 910, 950];
        for workers in 1..=10 {
            let ranges = partition_delta_offsets(&offsets, 0, 1000, workers);
            assert!(!ranges.is_empty());
            let mut next = 0_usize;
            for r in &ranges {
                assert!(!r.is_empty());
                assert_eq!(r.start, next);
                next = r.end;
            }
            assert_eq!(next, offsets.len());
        }
    }

    fn synthetic_delta_stream(count: usize) -> (Vec<u8>, Vec<usize>) {
        let mut bytes = Vec::new();
        let mut offsets = Vec::with_capacity(count);
        for idx in 0..count {
            offsets.push(bytes.len());
            // Marker: 0x11 0x0d 0x0b "delta_state"
            bytes.extend_from_slice(b"\x11\x0d\x0bdelta_state");
            // HEADER_TAGS: [0x04, 0x04, 0x04, 0x0c, 0x0c, 0x0c, 0x0c, 0x0c]
            let state_id = i32::try_from(idx).expect("idx fits in i32");
            for (tag, val) in [
                (0x04_u8, state_id),
                (0x04, 0),
                (0x04, 0),
                (0x0c, -1),
                (0x0c, -1),
                (0x0c, state_id),
                (0x0c, -1),
                (0x0c, -1),
            ] {
                bytes.push(tag);
                bytes.extend_from_slice(&val.to_le_bytes());
            }
            // Body open (0x0b), empty bulletin boards terminator (0x11),
            // and state separator (0x04 0 0x11).
            bytes.push(0x0b);
            bytes.push(0x11);
            bytes.push(0x04);
            bytes.extend_from_slice(&0_i32.to_le_bytes());
            bytes.push(0x11);
            // One small "point" record after each state
            bytes.extend_from_slice(b"\x0d\x05point");
            bytes.push(0x0c);
            bytes.extend_from_slice(&(-1_i32).to_le_bytes());
            bytes.push(0x11);
        }
        (bytes, offsets)
    }

    #[test]
    fn parallel_delta_framing_matches_serial_and_falls_back_on_refusal() {
        let (bytes, offsets) = synthetic_delta_stream(12);
        let policy = DecodePolicy::desktop();

        let serial_arena = DecodeArena::new();
        let (serial_ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &serial_arena, &policy).expect("serial ctx");
        let mut serial_builder = Builder::new(&serial_ctx, &bytes, RefWidth::Four, 0);
        let mut serial_census = SnapshotCensus::default();
        let serial_parts = serial_builder
            .frame_delta_states_serial(&offsets, &mut serial_census)
            .expect("serial framing ok")
            .expect("serial parts");

        let par_arena = DecodeArena::new();
        let (par_ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &par_arena, &policy).expect("parallel ctx");
        let mut par_builder = Builder::new(&par_ctx, &bytes, RefWidth::Four, 0);
        let (par_parts, par_census) = par_builder
            .frame_delta_states_parallel_with_workers(&offsets, 0, 4)
            .expect("parallel parts");

        assert_eq!(par_parts.states.len(), 12);
        assert!(!par_parts.rows.is_empty());
        assert_eq!(par_parts.states.len(), serial_parts.states.len());
        assert_eq!(par_parts.rows.len(), serial_parts.rows.len());
        assert_eq!(par_parts.changes.len(), serial_parts.changes.len());
        assert_eq!(par_parts.snapshots.len(), serial_parts.snapshots.len());
        assert_eq!(par_census.snapshots(), serial_census.snapshots());
        assert_eq!(
            par_builder.tables.kind_names,
            serial_builder.tables.kind_names
        );
        for (a, b) in par_parts.rows.iter().zip(serial_parts.rows.iter()) {
            assert_eq!(
                (a.start, a.end, a.kind, a.snapshot),
                (b.start, b.end, b.kind, b.snapshot)
            );
        }

        // Tight entity budget must force parallel refusal without mutating builder tables.
        let tight = DecodePolicy {
            limits: ResourceLimits {
                max_entities: 2,
                ..policy.limits
            },
            ..policy
        };
        let tight_arena = DecodeArena::new();
        let (tight_ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &tight_arena, &tight).expect("tight ctx");
        let mut tight_builder = Builder::new(&tight_ctx, &bytes, RefWidth::Four, 0);
        assert!(tight_builder
            .frame_delta_states_parallel_with_workers(&offsets, 0, 4)
            .is_none());
        assert!(tight_builder.tables.kind_names.is_empty());
        assert!(tight_ctx.resource_refusal().is_none());
    }
}
