// SPDX-License-Identifier: Apache-2.0
//! Byte-backed subtype definition index of one state's record table, its
//! bounded token lease cache, and edge-budgeted subtype reference reach.
//!
//! A definition is a subtype scope whose first payload token is a named
//! identifier other than `ref`; definitions number in record-table order and
//! opening order within a record, as `nurbs::toks::SubtypeTable` numbers
//! them. The index stores byte extents only. Under memory pressure it keeps
//! restartable checkpoints instead of every definition: each checkpoint
//! names its innermost enclosing open definition through a shared
//! parent-indexed [`EnclosingScopeNode`], so `D` nested definitions cost
//! `O(D)` nodes in total rather than one ancestor array per checkpoint.

#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use std::collections::VecDeque;
use std::ops::Range;
use std::sync::{Arc, Mutex};

use super::ids::{ArchiveKey, ArchiveRecordKey, ArchiveRevisions, RevisionId};
use super::lease::{ArchiveLease, BoundRevisions, MaterializeError, TokenCursor};
use super::ledger::{MemoryLedger, MemoryReservation};
use super::raw::RevisionMeta;
use crate::fast_hash::FastMap;
use crate::kernel_header::RefWidth;
use crate::sab::{lex, Lexed, Token};
use crate::stream_error::StreamError;
use cadmpeg_core::decode::u64_from_index;

/// Byte extent of one subtype definition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ByteSubtypeDef {
    ordinal: u32,
    archive: ArchiveKey,
    revision: RevisionId,
    byte_start: u64,
    byte_end: u64,
}

impl ByteSubtypeDef {
    /// The checked handle of the record that holds the definition.
    #[must_use]
    pub const fn record_key(&self) -> ArchiveRecordKey {
        ArchiveRecordKey {
            archive: self.archive,
            revision: self.revision,
        }
    }

    /// Ordinal of the definition in the table (`{ref N}` resolves to `N`).
    #[must_use]
    pub const fn ordinal(&self) -> u32 {
        self.ordinal
    }

    /// Offset of the opening subtype token.
    #[must_use]
    pub const fn byte_start(&self) -> u64 {
        self.byte_start
    }

    /// Offset after the closing subtype token.
    #[must_use]
    pub const fn byte_end(&self) -> u64 {
        self.byte_end
    }

    /// `byte_start..byte_end`.
    #[must_use]
    pub const fn byte_range(&self) -> Range<u64> {
        self.byte_start..self.byte_end
    }
}

/// One open enclosing definition shared by every checkpoint inside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EnclosingScopeNode {
    /// The node of the next enclosing open definition.
    pub parent: Option<u32>,
    /// Offset after the closing subtype token of the definition.
    pub byte_end: u64,
}

/// A definition the index stores explicitly, from which later definitions
/// are found by scanning forward.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubtypeCheckpoint {
    /// The definition.
    pub def: ByteSubtypeDef,
    /// Number of open definitions that enclose it.
    pub enclosing_depth: u32,
    /// Node of the innermost enclosing open definition.
    pub enclosing_scope: Option<u32>,
    /// Position of the definition's record in the table's batch.
    pub table_pos: u32,
}

/// Storage of a [`ByteSubtypeTable`].
#[derive(Debug)]
pub enum SubtypeIndexStorage {
    /// Every definition.
    Dense(Box<[ByteSubtypeDef]>),
    /// Sparse checkpoints with shared enclosing scope nodes.
    RestartableCheckpoints {
        /// Most definitions between consecutive checkpoints.
        max_stride_defs: usize,
        /// Most scanned bytes between consecutive checkpoints.
        max_stride_bytes: usize,
        /// Checkpoints in ordinal order.
        checkpoints: Box<[SubtypeCheckpoint]>,
        /// Shared parent-indexed open-scope nodes.
        scope_nodes: Box<[EnclosingScopeNode]>,
        /// Definitions longer than `max_stride_bytes`, by ordinal.
        oversized_spans: FastMap<u32, ByteSubtypeDef>,
        /// Number of definitions in the table.
        total_defs: usize,
    },
}

/// Storage the table builder chooses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StoragePreference {
    /// Dense where the ledger holds every definition, restartable otherwise.
    #[default]
    Auto,
    /// Always dense.
    Dense,
    /// Always restartable.
    Restartable,
}

/// Construction options of a [`ByteSubtypeTable`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubtypeIndexOptions {
    /// Storage choice.
    pub storage: StoragePreference,
    /// Most definitions between checkpoints.
    pub max_stride_defs: usize,
    /// Most scanned bytes between checkpoints.
    pub max_stride_bytes: usize,
    /// Most definitions the token lease cache holds.
    pub cache_entries: usize,
    /// Most decoded token bytes the token lease cache holds.
    pub cache_bytes: u64,
    /// Longest definition span, in stream bytes, the cache leases; longer
    /// definitions stream through a [`TokenCursor`].
    pub max_cached_span_bytes: u64,
}

impl Default for SubtypeIndexOptions {
    fn default() -> Self {
        Self {
            storage: StoragePreference::Auto,
            max_stride_defs: 1_024,
            max_stride_bytes: 1 << 20,
            cache_entries: 256,
            cache_bytes: 16 << 20,
            max_cached_span_bytes: 1 << 20,
        }
    }
}

/// Decoded tokens of one definition: leased from the cache, or streamed.
#[derive(Debug)]
pub enum SubtypeTokens<'a> {
    /// Tokens shared with the lease cache.
    Leased(Arc<[Token]>),
    /// A cursor over the definition bytes, for an oversized definition, a
    /// denied reservation, or a cache another reader holds.
    Streaming(TokenCursor<'a>),
}

#[derive(Debug, Default)]
struct CacheInner {
    entries: FastMap<u32, (Arc<[Token]>, MemoryReservation)>,
    order: VecDeque<u32>,
    bytes: u64,
}

/// Bounded cache of decoded definition tokens. Readers never wait on it.
#[derive(Debug)]
pub struct BoundedSubtypeLeaseCache {
    inner: Mutex<CacheInner>,
    max_entries: usize,
    max_bytes: u64,
    max_span_bytes: u64,
}

impl BoundedSubtypeLeaseCache {
    fn new(options: &SubtypeIndexOptions) -> Self {
        Self {
            inner: Mutex::new(CacheInner::default()),
            max_entries: options.cache_entries,
            max_bytes: options.cache_bytes,
            max_span_bytes: options.max_cached_span_bytes,
        }
    }

    /// Number of cached definitions, when no reader holds the cache.
    #[must_use]
    pub fn len(&self) -> Option<usize> {
        self.inner.try_lock().ok().map(|inner| inner.entries.len())
    }

    /// Whether the cache is empty, when no reader holds it.
    #[must_use]
    pub fn is_empty(&self) -> Option<bool> {
        self.len().map(|len| len == 0)
    }

    /// Bytes currently reserved by cached definitions, when no reader holds the cache.
    #[must_use]
    pub fn cached_bytes(&self) -> Option<u64> {
        self.inner.try_lock().ok().map(|inner| inner.bytes)
    }
}

/// Byte-backed subtype definition index of one state's record table.
#[derive(Debug)]
pub struct ByteSubtypeTable {
    save_format_version: Option<i64>,
    storage: SubtypeIndexStorage,
    cache: BoundedSubtypeLeaseCache,
    revisions: ArchiveRevisions,
    reservation: MemoryReservation,
}

/// Save format versions through which a revision loft carries no ASM
/// extension.
const LOFT_ASM_EXTENSION_ABSENT_THROUGH: i64 = 22_600;

/// Receiver of the definitions [`walk_defs`] finds.
trait DefVisitor {
    /// A definition opens at `start`; returns false to stop the walk.
    fn open(&mut self, start: u64) -> bool;
    /// The innermost open definition closes at `end`; returns false to stop.
    fn close(&mut self, end: u64) -> bool;
}

/// Walk the definitions of the payload in `bytes[start..end]`. A walk that
/// starts at a record start skips its name chain. Returns whether the visitor
/// stopped the walk.
fn walk_defs(
    bytes: &[u8],
    width: RefWidth,
    (start, end): (usize, usize),
    in_payload: bool,
    visitor: &mut impl DefVisitor,
) -> Result<bool, StreamError> {
    let bytes = bytes.get(..end).unwrap_or_default();
    let mut pos = start;
    let mut name_done = in_payload;
    let mut stack: Vec<bool> = Vec::new();
    let mut pending: Option<u64> = None;
    while pos < end {
        let token_start = pos;
        let (lexed, next) = lex(bytes, pos, width)?;
        pos = next;
        if !name_done {
            match lexed {
                Lexed::SubIdent(_) => continue,
                Lexed::Ident(_) => {
                    name_done = true;
                    continue;
                }
                Lexed::Value(Token::SubtypeClose) | Lexed::Terminator => {}
                _ => name_done = true,
            }
        }
        if let Some(open_at) = pending.take() {
            let named = match &lexed {
                Lexed::Ident(raw) | Lexed::SubIdent(raw) => {
                    raw.text().is_ok_and(|name| name != "ref")
                }
                _ => false,
            };
            if named {
                if let Some(top) = stack.last_mut() {
                    *top = true;
                }
                if !visitor.open(open_at) {
                    return Ok(true);
                }
            }
        }
        match lexed {
            Lexed::Terminator => break,
            Lexed::Value(Token::SubtypeOpen) => {
                stack.push(false);
                pending = Some(u64_from_index(token_start));
            }
            Lexed::Value(Token::SubtypeClose)
                if stack.pop() == Some(true) && !visitor.close(u64_from_index(pos)) =>
            {
                return Ok(true);
            }
            _ => {}
        }
    }
    Ok(false)
}

fn record_extent(meta: &RevisionMeta) -> Option<(usize, usize)> {
    let start = usize::try_from(meta.byte_start()).ok()?;
    Some((
        start,
        start.checked_add(usize::try_from(meta.byte_len()).ok()?)?,
    ))
}

/// Pre-scan `start..end` without allocating payload strings or tokens to
/// compute `token_count * size_of::<Token>() + string_bytes` before reserving
/// in `MemoryLedger` and `BoundedSubtypeLeaseCache`.
fn estimate_span_bytes(bytes: &[u8], width: RefWidth, start: u64, end: u64) -> Option<u64> {
    let start = usize::try_from(start).ok()?;
    let end = usize::try_from(end).ok()?;
    let slice = bytes.get(..end)?;
    let mut pos = start;
    let mut tokens = 0_u64;
    let mut string_bytes = 0_u64;
    while pos < end {
        let (lexed, next) = lex(slice, pos, width).ok()?;
        pos = next;
        match lexed {
            Lexed::Terminator => break,
            Lexed::Str(value) => {
                string_bytes = string_bytes.checked_add(u64_from_index(value.len()))?;
                tokens = tokens.checked_add(1)?;
            }
            Lexed::Ident(raw) | Lexed::SubIdent(raw) => {
                let text = raw.text().ok()?;
                string_bytes = string_bytes.checked_add(u64_from_index(text.len()))?;
                tokens = tokens.checked_add(1)?;
            }
            Lexed::Value(_) => {
                tokens = tokens.checked_add(1)?;
            }
        }
    }
    tokens
        .checked_mul(u64_from_index(std::mem::size_of::<Token>()))?
        .checked_add(string_bytes)
}

struct Counter(usize);

impl DefVisitor for Counter {
    fn open(&mut self, _start: u64) -> bool {
        let Some(next) = self.0.checked_add(1) else {
            return false;
        };
        self.0 = next;
        true
    }

    fn close(&mut self, _end: u64) -> bool {
        true
    }
}

struct DenseBuilder {
    archive: ArchiveKey,
    revision: RevisionId,
    defs: Vec<ByteSubtypeDef>,
    open: Vec<usize>,
    overflow: bool,
}

impl DefVisitor for DenseBuilder {
    fn open(&mut self, start: u64) -> bool {
        let Ok(ordinal) = u32::try_from(self.defs.len()) else {
            self.overflow = true;
            return false;
        };
        self.open.push(self.defs.len());
        self.defs.push(ByteSubtypeDef {
            ordinal,
            archive: self.archive,
            revision: self.revision,
            byte_start: start,
            byte_end: start,
        });
        true
    }

    fn close(&mut self, end: u64) -> bool {
        if let Some(def) = self.open.pop().and_then(|at| self.defs.get_mut(at)) {
            def.byte_end = end;
        }
        true
    }
}

struct OpenDef {
    ordinal: u32,
    start: u64,
    node: Option<u32>,
    checkpoint: Option<usize>,
}

struct CheckpointBuilder {
    archive: ArchiveKey,
    revision: RevisionId,
    table_pos: u32,
    record_start: u64,
    record_end: u64,
    next_ordinal: u32,
    max_stride_defs: usize,
    max_stride_bytes: u64,
    defs_since: usize,
    bytes_before_record: u64,
    last: Option<(u32, u64)>,
    checkpoints: Vec<SubtypeCheckpoint>,
    nodes: Vec<EnclosingScopeNode>,
    open: Vec<OpenDef>,
    noded: usize,
    oversized: FastMap<u32, ByteSubtypeDef>,
    overflow: bool,
}

impl CheckpointBuilder {
    fn due(&self, start: u64) -> bool {
        let Some((table_pos, cp_start)) = self.last else {
            return true;
        };
        let scanned = if table_pos == self.table_pos {
            start.checked_sub(cp_start)
        } else {
            start
                .checked_sub(self.record_start)
                .and_then(|delta| self.bytes_before_record.checked_add(delta))
        };
        self.defs_since >= self.max_stride_defs
            || scanned.is_none_or(|bytes| bytes >= self.max_stride_bytes)
    }

    fn def(&self, ordinal: u32, start: u64, end: u64) -> ByteSubtypeDef {
        ByteSubtypeDef {
            ordinal,
            archive: self.archive,
            revision: self.revision,
            byte_start: start,
            byte_end: end,
        }
    }
}

impl DefVisitor for CheckpointBuilder {
    fn open(&mut self, start: u64) -> bool {
        let ordinal = self.next_ordinal;
        let Some(next) = ordinal.checked_add(1) else {
            self.overflow = true;
            return false;
        };
        self.next_ordinal = next;
        let checkpoint = if self.due(start) {
            for at in self.noded..self.open.len() {
                let parent = at
                    .checked_sub(1)
                    .and_then(|below| self.open.get(below))
                    .and_then(|entry| entry.node);
                let Ok(node) = u32::try_from(self.nodes.len()) else {
                    self.overflow = true;
                    return false;
                };
                self.nodes.push(EnclosingScopeNode {
                    parent,
                    byte_end: 0,
                });
                if let Some(entry) = self.open.get_mut(at) {
                    entry.node = Some(node);
                }
            }
            self.noded = self.open.len();
            let Ok(enclosing_depth) = u32::try_from(self.open.len()) else {
                self.overflow = true;
                return false;
            };
            self.checkpoints.push(SubtypeCheckpoint {
                def: self.def(ordinal, start, start),
                enclosing_depth,
                enclosing_scope: self.open.last().and_then(|open| open.node),
                table_pos: self.table_pos,
            });
            self.defs_since = 0;
            self.bytes_before_record = 0;
            self.last = Some((self.table_pos, start));
            self.checkpoints.len().checked_sub(1)
        } else {
            None
        };
        let Some(defs_since) = self.defs_since.checked_add(1) else {
            self.overflow = true;
            return false;
        };
        self.defs_since = defs_since;
        self.open.push(OpenDef {
            ordinal,
            start,
            node: None,
            checkpoint,
        });
        true
    }

    fn close(&mut self, end: u64) -> bool {
        let Some(open) = self.open.pop() else {
            return true;
        };
        self.noded = self.noded.min(self.open.len());
        if let Some(node) = open.node.and_then(|node| usize::try_from(node).ok()) {
            if let Some(node) = self.nodes.get_mut(node) {
                node.byte_end = end;
            }
        }
        if let Some(checkpoint) = open.checkpoint.and_then(|at| self.checkpoints.get_mut(at)) {
            checkpoint.def.byte_end = end;
        }
        if open.checkpoint.is_none()
            && end
                .checked_sub(open.start)
                .is_some_and(|len| len > self.max_stride_bytes)
        {
            let def = self.def(open.ordinal, open.start, end);
            self.oversized.insert(open.ordinal, def);
        }
        true
    }
}

struct Seek {
    next: u32,
    target: u32,
    start: Option<u64>,
    depth_at_target: usize,
    open: usize,
    end: Option<u64>,
}

impl DefVisitor for Seek {
    fn open(&mut self, start: u64) -> bool {
        let ordinal = self.next;
        let Some(next) = self.next.checked_add(1) else {
            return false;
        };
        self.next = next;
        let Some(open) = self.open.checked_add(1) else {
            return false;
        };
        self.open = open;
        if ordinal == self.target {
            self.start = Some(start);
            self.depth_at_target = self.open;
        }
        true
    }

    fn close(&mut self, end: u64) -> bool {
        if self.start.is_some() && self.open == self.depth_at_target {
            self.end = Some(end);
            return false;
        }
        if let Some(next) = self.open.checked_sub(1) {
            self.open = next;
        }
        true
    }
}

impl ByteSubtypeTable {
    /// Index the definitions of the records of `bound`, in batch order.
    pub fn build(
        bound: &BoundRevisions<'_>,
        ledger: &MemoryLedger,
        options: SubtypeIndexOptions,
    ) -> Result<Self, MaterializeError> {
        let lease = bound.lease();
        let bytes = lease.bytes();
        let width = lease.archive().width();
        let archive = lease.archive().key();
        let records = (0..bound.len())
            .filter_map(|pos| {
                let meta = bound.meta_at(pos)?;
                meta.has(RevisionMeta::HAS_SUBTYPE_OPEN)
                    .then(|| Some((pos, bound.key_at(pos)?.revision, record_extent(meta)?)))
            })
            .collect::<Option<Vec<_>>>()
            .ok_or(MaterializeError::UnknownRevision)?;
        let walk = |visitor: &mut dyn FnMut(
            usize,
            RevisionId,
            (usize, usize),
        ) -> Result<(), StreamError>| {
            records
                .iter()
                .try_for_each(|&(pos, revision, extent)| visitor(pos, revision, extent))
                .map_err(|error| {
                    MaterializeError::Malformed(cadmpeg_core::CodecError::malformed(error))
                })
        };
        let mut counter = Counter(0);
        walk(&mut |_, _, extent| walk_defs(bytes, width, extent, false, &mut counter).map(drop))?;
        let total = counter.0;
        let dense_bytes = u64_from_index(total)
            .checked_mul(u64_from_index(std::mem::size_of::<ByteSubtypeDef>()))
            .ok_or_else(|| {
                MaterializeError::Malformed(cadmpeg_core::CodecError::malformed(
                    "subtype definition table byte size overflows u64",
                ))
            })?;
        let dense_reservation = match options.storage {
            StoragePreference::Dense => Some(ledger.reserve_mandatory(dense_bytes)),
            StoragePreference::Auto => ledger.try_reserve(dense_bytes),
            StoragePreference::Restartable => None,
        };
        let (storage, reservation) = if let Some(reservation) = dense_reservation {
            let mut defs = Vec::new();
            defs.try_reserve_exact(total).map_err(|_| {
                MaterializeError::Malformed(cadmpeg_core::CodecError::malformed(
                    "subtype definition table allocation failed",
                ))
            })?;
            let mut dense = DenseBuilder {
                archive,
                revision: RevisionId::from_index(0),
                defs,
                open: Vec::new(),
                overflow: false,
            };
            walk(&mut |_, revision, extent| {
                dense.revision = revision;
                dense.open.clear();
                walk_defs(bytes, width, extent, false, &mut dense).map(drop)
            })?;
            if dense.overflow {
                return Err(MaterializeError::Malformed(
                    cadmpeg_core::CodecError::malformed("subtype definition count exceeds u32"),
                ));
            }
            (
                SubtypeIndexStorage::Dense(dense.defs.into_boxed_slice()),
                reservation,
            )
        } else {
            let mut builder = CheckpointBuilder {
                archive,
                revision: RevisionId::from_index(0),
                table_pos: 0,
                record_start: 0,
                record_end: 0,
                next_ordinal: 0,
                max_stride_defs: options.max_stride_defs.max(1),
                max_stride_bytes: u64_from_index(options.max_stride_bytes.max(1)),
                defs_since: 0,
                bytes_before_record: 0,
                last: None,
                checkpoints: Vec::new(),
                nodes: Vec::new(),
                open: Vec::new(),
                noded: 0,
                oversized: FastMap::default(),
                overflow: false,
            };
            walk(&mut |pos, revision, (start, end)| {
                if let Some((last_pos, cp_start)) = builder.last {
                    let from = if last_pos == builder.table_pos {
                        cp_start
                    } else {
                        builder.record_start
                    };
                    if let Some(total) = builder
                        .record_end
                        .checked_sub(from)
                        .and_then(|delta| builder.bytes_before_record.checked_add(delta))
                    {
                        builder.bytes_before_record = total;
                    }
                }
                builder.revision = revision;
                let Ok(table_pos) = u32::try_from(pos) else {
                    builder.overflow = true;
                    return Ok(());
                };
                builder.table_pos = table_pos;
                builder.record_start = u64_from_index(start);
                builder.record_end = u64_from_index(end);
                builder.open.clear();
                builder.noded = 0;
                walk_defs(bytes, width, (start, end), false, &mut builder).map(drop)
            })?;
            if builder.overflow {
                return Err(MaterializeError::Malformed(
                    cadmpeg_core::CodecError::malformed("subtype definition count exceeds u32"),
                ));
            }
            let bytes_held = (|| -> Option<u64> {
                let entry_bytes =
                    std::mem::size_of::<u32>().checked_add(std::mem::size_of::<ByteSubtypeDef>())?;
                let extra = builder.oversized.capacity().checked_mul(entry_bytes)?;
                u64_from_index(std::mem::size_of_val(builder.checkpoints.as_slice()))
                    .checked_add(u64_from_index(std::mem::size_of_val(
                        builder.nodes.as_slice(),
                    )))?
                    .checked_add(u64_from_index(extra))
            })()
            .ok_or_else(|| {
                MaterializeError::Malformed(cadmpeg_core::CodecError::malformed(
                    "subtype index size overflows u64",
                ))
            })?;
            (
                SubtypeIndexStorage::RestartableCheckpoints {
                    max_stride_defs: builder.max_stride_defs,
                    max_stride_bytes: options.max_stride_bytes.max(1),
                    checkpoints: builder.checkpoints.into_boxed_slice(),
                    scope_nodes: builder.nodes.into_boxed_slice(),
                    oversized_spans: builder.oversized,
                    total_defs: total,
                },
                ledger.reserve_mandatory(bytes_held),
            )
        };
        Ok(Self {
            save_format_version: lease.archive().save_format_version(),
            storage,
            cache: BoundedSubtypeLeaseCache::new(&options),
            revisions: bound.batch().clone(),
            reservation,
        })
    }

    /// Replace the save format version the archive header states.
    #[must_use]
    pub fn with_save_format_version(mut self, version: Option<i64>) -> Self {
        self.save_format_version = version;
        self
    }

    /// The stream's ASM save format version.
    #[must_use]
    pub const fn save_format_version(&self) -> Option<i64> {
        self.save_format_version
    }

    /// Whether a revision loft carries the ASM extension: the version is
    /// unknown or after 22600.
    #[must_use]
    pub fn revision_loft_carries_asm_extension(&self) -> bool {
        self.save_format_version
            .is_none_or(|version| version > LOFT_ASM_EXTENSION_ABSENT_THROUGH)
    }

    /// The index storage.
    #[must_use]
    pub const fn storage(&self) -> &SubtypeIndexStorage {
        &self.storage
    }

    /// The token lease cache.
    #[must_use]
    pub const fn cache(&self) -> &BoundedSubtypeLeaseCache {
        &self.cache
    }

    /// Number of definitions.
    #[must_use]
    pub fn def_count(&self) -> usize {
        match &self.storage {
            SubtypeIndexStorage::Dense(defs) => defs.len(),
            SubtypeIndexStorage::RestartableCheckpoints { total_defs, .. } => *total_defs,
        }
    }

    /// Ledger bytes the index storage holds.
    #[must_use]
    pub fn reserved_bytes(&self) -> u64 {
        self.reservation.bytes()
    }

    /// Definition `ordinal`; a restartable index scans forward from the
    /// nearest checkpoint through `lease`.
    #[must_use]
    pub fn def(&self, lease: &ArchiveLease<'_>, ordinal: usize) -> Option<ByteSubtypeDef> {
        if lease.archive().key() != self.revisions.archive() {
            return None;
        }
        let ordinal_u32 = u32::try_from(ordinal).ok()?;
        match &self.storage {
            SubtypeIndexStorage::Dense(defs) => defs.get(ordinal).copied(),
            SubtypeIndexStorage::RestartableCheckpoints {
                checkpoints,
                oversized_spans,
                total_defs,
                ..
            } => {
                if ordinal >= *total_defs {
                    return None;
                }
                if let Some(def) = oversized_spans.get(&ordinal_u32) {
                    return Some(*def);
                }
                let at = checkpoints
                    .partition_point(|checkpoint| checkpoint.def.ordinal <= ordinal_u32)
                    .checked_sub(1)?;
                let checkpoint = checkpoints.get(at)?;
                if checkpoint.def.ordinal == ordinal_u32 {
                    return Some(checkpoint.def);
                }
                self.seek(lease, checkpoint, ordinal_u32)
            }
        }
    }

    fn seek(
        &self,
        lease: &ArchiveLease<'_>,
        checkpoint: &SubtypeCheckpoint,
        target: u32,
    ) -> Option<ByteSubtypeDef> {
        let bytes = lease.bytes();
        let width = lease.archive().width();
        let mut seek = Seek {
            next: checkpoint.def.ordinal,
            target,
            start: None,
            depth_at_target: 0,
            open: 0,
            end: None,
        };
        let first = usize::try_from(checkpoint.table_pos).ok()?;
        for pos in first..self.revisions.len() {
            let key = self.revisions.key_at(pos)?;
            let meta = lease.archive().meta(key)?;
            if !meta.has(RevisionMeta::HAS_SUBTYPE_OPEN) {
                continue;
            }
            let (record_start, end) = record_extent(meta)?;
            let (start, in_payload) = if pos == first {
                (usize::try_from(checkpoint.def.byte_start).ok()?, true)
            } else {
                (record_start, false)
            };
            seek.open = 0;
            if seek.start.is_some() {
                return None;
            }
            walk_defs(bytes, width, (start, end), in_payload, &mut seek).ok()?;
            if let (Some(byte_start), Some(byte_end)) = (seek.start, seek.end) {
                return Some(ByteSubtypeDef {
                    ordinal: target,
                    archive: key.archive,
                    revision: key.revision,
                    byte_start,
                    byte_end,
                });
            }
        }
        None
    }

    /// The `byte_end` of each open definition enclosing checkpoint `index`,
    /// innermost first.
    #[must_use]
    pub fn enclosing_scope_ends(&self, index: usize) -> Vec<u64> {
        let SubtypeIndexStorage::RestartableCheckpoints {
            checkpoints,
            scope_nodes,
            ..
        } = &self.storage
        else {
            return Vec::new();
        };
        let mut ends = Vec::new();
        let mut node = checkpoints
            .get(index)
            .and_then(|checkpoint| checkpoint.enclosing_scope);
        while let Some(at) = node.and_then(|at| usize::try_from(at).ok()) {
            let Some(scope) = scope_nodes.get(at) else {
                break;
            };
            ends.push(scope.byte_end);
            node = scope.parent;
        }
        ends
    }

    /// Decoded tokens of definition `ordinal`, from its opening to its
    /// closing subtype token. The cache leases a definition the ledger holds;
    /// an oversized definition, a denied reservation, or a cache another
    /// reader holds yields a nonblocking [`TokenCursor`] instead.
    #[must_use]
    pub fn span_tokens<'l>(
        &self,
        lease: &ArchiveLease<'l>,
        ordinal: usize,
        ledger: &MemoryLedger,
    ) -> Option<SubtypeTokens<'l>> {
        let def = self.def(lease, ordinal)?;
        let cursor = lease.span_cursor(def.byte_start, def.byte_end)?;
        let span = def.byte_end.checked_sub(def.byte_start)?;
        if span > self.cache.max_span_bytes || self.cache.max_entries == 0 {
            return Some(SubtypeTokens::Streaming(cursor));
        }
        let Ok(mut inner) = self.cache.inner.try_lock() else {
            return Some(SubtypeTokens::Streaming(cursor));
        };
        if let Some((tokens, _)) = inner.entries.get(&def.ordinal) {
            return Some(SubtypeTokens::Leased(Arc::clone(tokens)));
        }
        let bytes = estimate_span_bytes(
            lease.bytes(),
            lease.archive().width(),
            def.byte_start,
            def.byte_end,
        )?;
        if bytes > self.cache.max_bytes {
            return Some(SubtypeTokens::Streaming(cursor));
        }
        while inner
            .bytes
            .checked_add(bytes)
            .is_none_or(|next| next > self.cache.max_bytes)
            || inner.entries.len() >= self.cache.max_entries
        {
            let Some(oldest) = inner.order.pop_front() else {
                break;
            };
            if let Some((_, evicted)) = inner.entries.remove(&oldest) {
                if let Some(remaining) = inner.bytes.checked_sub(evicted.bytes()) {
                    inner.bytes = remaining;
                }
            }
        }
        let Some(reservation) = ledger.try_reserve(bytes) else {
            return Some(SubtypeTokens::Streaming(cursor));
        };
        let tokens = cursor.clone().collect::<Result<Arc<[Token]>, _>>().ok()?;
        inner
            .entries
            .insert(def.ordinal, (Arc::clone(&tokens), reservation));
        inner.order.push_back(def.ordinal);
        if let Some(total) = inner.bytes.checked_add(bytes) {
            inner.bytes = total;
        }
        Some(SubtypeTokens::Leased(tokens))
    }

    /// Storage estimate of the index, excluding the cache.
    #[must_use]
    pub fn resident_bytes(&self) -> u64 {
        let bytes = match &self.storage {
            SubtypeIndexStorage::Dense(defs) => {
                Some(u64_from_index(std::mem::size_of_val(&**defs)))
            }
            SubtypeIndexStorage::RestartableCheckpoints {
                checkpoints,
                scope_nodes,
                oversized_spans,
                ..
            } => {
                let entry_bytes =
                    std::mem::size_of::<u32>().checked_add(std::mem::size_of::<ByteSubtypeDef>());
                entry_bytes
                    .and_then(|entry| oversized_spans.len().checked_mul(entry))
                    .and_then(|extra| {
                        u64_from_index(std::mem::size_of_val(&**checkpoints))
                            .checked_add(u64_from_index(std::mem::size_of_val(&**scope_nodes)))?
                            .checked_add(u64_from_index(extra))
                    })
            }
        };
        let Some(bytes) = bytes else {
            return u64::MAX;
        };
        bytes
            .checked_add(self.revisions.resident_bytes())
            .unwrap_or(bytes)
    }
}

#[derive(Clone, Copy)]
enum RefState {
    Idle,
    Open,
    RefIdent,
    OpenLong(i64),
}

/// The geometry-grammar subtype references (`nurbs::toks::subtype_refs`)
/// of a token stream.
struct GeometryRefs<'a> {
    cursor: TokenCursor<'a>,
    state: RefState,
}

impl Iterator for GeometryRefs<'_> {
    type Item = usize;

    fn next(&mut self) -> Option<usize> {
        for token in self.cursor.by_ref() {
            let token = token.ok()?;
            let previous = std::mem::replace(&mut self.state, RefState::Idle);
            let emitted = match (previous, &token) {
                (RefState::Open, Token::Ident(name)) if name == "ref" => {
                    self.state = RefState::RefIdent;
                    None
                }
                (RefState::Open, Token::Long(index)) => {
                    self.state = RefState::OpenLong(*index);
                    None
                }
                (RefState::RefIdent, Token::Long(index)) => usize::try_from(*index).ok(),
                (RefState::OpenLong(index), Token::SubtypeClose) => usize::try_from(index).ok(),
                _ => None,
            };
            if matches!(token, Token::SubtypeOpen) {
                self.state = RefState::Open;
            }
            if emitted.is_some() {
                return emitted;
            }
        }
        None
    }
}

fn geometry_refs<'a>(lease: &ArchiveLease<'a>, def: &ByteSubtypeDef) -> Option<GeometryRefs<'a>> {
    Some(GeometryRefs {
        cursor: lease.span_cursor(def.byte_start, def.byte_end)?,
        state: RefState::Idle,
    })
}

const UNVISITED: usize = usize::MAX;

#[derive(Debug)]
enum Edges {
    Stored(Vec<usize>),
    Lazy(ByteSubtypeDef),
}

enum EdgeCursor<'a> {
    Stored(usize),
    Lazy(GeometryRefs<'a>),
}

/// Bytes one interned vertex takes across the traversal tables.
const VERTEX_BYTES: u64 = 8 * 8;

/// Edge-budgeted depth of the subtype reference graph over a
/// [`ByteSubtypeTable`]: for each definition, the most definitions a chain of
/// `{ref N}` references follows from it, as `nurbs::toks::ReferenceReach`
/// computes it. Vertices, stored edges, and traversal scratch are reserved in
/// a [`MemoryLedger`]. A definition whose outgoing references would exceed
/// the edge budget keeps no edge list; its references are read again from
/// its byte range each time the traversal needs them, so nested definitions
/// that share a long reference suffix never duplicate it per enclosing
/// definition.
#[derive(Debug)]
pub struct ReferenceReach {
    def_count: usize,
    local: FastMap<usize, usize>,
    global: Vec<usize>,
    order: Vec<usize>,
    low: Vec<usize>,
    on_stack: Vec<bool>,
    component: Vec<usize>,
    edges: Vec<Edges>,
    followed: Vec<bool>,
    reach: Vec<usize>,
    next_order: usize,
    edge_budget: usize,
    stored_edges: usize,
    lazy_vertices: usize,
    reservation: MemoryReservation,
}

impl ReferenceReach {
    /// A traversal over `table` that stores at most `edge_budget` edges.
    #[must_use]
    pub fn new(table: &ByteSubtypeTable, ledger: &MemoryLedger, edge_budget: usize) -> Self {
        Self {
            def_count: table.def_count(),
            local: FastMap::default(),
            global: Vec::new(),
            order: Vec::new(),
            low: Vec::new(),
            on_stack: Vec::new(),
            component: Vec::new(),
            edges: Vec::new(),
            followed: Vec::new(),
            reach: Vec::new(),
            next_order: 0,
            edge_budget,
            stored_edges: 0,
            lazy_vertices: 0,
            reservation: MemoryReservation::empty(ledger),
        }
    }

    /// Number of edges stored in edge lists.
    #[must_use]
    pub const fn stored_edges(&self) -> usize {
        self.stored_edges
    }

    /// Number of definitions whose references are read lazily.
    #[must_use]
    pub const fn lazy_vertices(&self) -> usize {
        self.lazy_vertices
    }

    /// Ledger bytes the traversal holds.
    #[must_use]
    pub fn reserved_bytes(&self) -> u64 {
        self.reservation.bytes()
    }

    fn intern(&mut self, global_idx: usize) -> usize {
        if let Some(&local_idx) = self.local.get(&global_idx) {
            return local_idx;
        }
        let local_idx = self.global.len();
        self.local.insert(global_idx, local_idx);
        self.global.push(global_idx);
        self.order.push(UNVISITED);
        self.low.push(0);
        self.on_stack.push(false);
        self.component.push(UNVISITED);
        self.edges.push(Edges::Stored(Vec::new()));
        self.followed.push(false);
        if let Some(held) = self.reservation.bytes().checked_add(VERTEX_BYTES) {
            self.reservation.resize_mandatory(held);
        }
        local_idx
    }

    /// Reach of definition `index`; `0` for an index past the table.
    pub fn of(
        &mut self,
        table: &ByteSubtypeTable,
        lease: &ArchiveLease<'_>,
        index: usize,
    ) -> usize {
        if index >= self.def_count {
            return 0;
        }
        let local_idx = self.intern(index);
        if self.order.get(local_idx).copied() == Some(UNVISITED) {
            self.explore(table, lease, local_idx);
        }
        let component = self.component.get(local_idx).copied().unwrap_or(UNVISITED);
        if component == UNVISITED {
            0
        } else {
            self.reach.get(component).copied().unwrap_or(0)
        }
    }

    fn visit(
        &mut self,
        table: &ByteSubtypeTable,
        lease: &ArchiveLease<'_>,
        local_idx: usize,
        stack: &mut Vec<usize>,
    ) {
        let Some(next_order) = self.next_order.checked_add(1) else {
            return;
        };
        if let Some(slot) = self.order.get_mut(local_idx) {
            *slot = self.next_order;
        }
        if let Some(slot) = self.low.get_mut(local_idx) {
            *slot = self.next_order;
        }
        self.next_order = next_order;
        stack.push(local_idx);
        if let Some(slot) = self.on_stack.get_mut(local_idx) {
            *slot = true;
        }
        let Some(&global_idx) = self.global.get(local_idx) else {
            return;
        };
        let Some(def) = table.def(lease, global_idx) else {
            return;
        };
        let Some(refs) = geometry_refs(lease, &def) else {
            return;
        };
        if let Some(slot) = self.followed.get_mut(local_idx) {
            *slot = true;
        }
        let mut targets = Vec::new();
        let mut lazy = false;
        let def_count = self.def_count;
        for target in refs.filter(|&target| target < def_count) {
            let held = self
                .reservation
                .bytes()
                .checked_add(u64_from_index(std::mem::size_of::<usize>()));
            if self
                .stored_edges
                .checked_add(targets.len())
                .is_none_or(|total| total >= self.edge_budget)
                || !held.is_some_and(|bytes| self.reservation.resize(bytes))
            {
                lazy = true;
                break;
            }
            targets.push(target);
        }
        if lazy {
            if let Some(drop_bytes) = targets.len().checked_mul(std::mem::size_of::<usize>()) {
                if let Some(held) = self
                    .reservation
                    .bytes()
                    .checked_sub(u64_from_index(drop_bytes))
                {
                    self.reservation.shrink(held);
                }
            }
            if let Some(next_lazy) = self.lazy_vertices.checked_add(1) {
                self.lazy_vertices = next_lazy;
            }
            if let Some(slot) = self.edges.get_mut(local_idx) {
                *slot = Edges::Lazy(def);
            }
            return;
        }
        if let Some(next_stored) = self.stored_edges.checked_add(targets.len()) {
            self.stored_edges = next_stored;
        }
        let targets = targets
            .into_iter()
            .map(|target| self.intern(target))
            .collect();
        if let Some(slot) = self.edges.get_mut(local_idx) {
            *slot = Edges::Stored(targets);
        }
    }

    fn next_target(&mut self, index: usize, cursor: &mut EdgeCursor<'_>) -> Option<usize> {
        match cursor {
            EdgeCursor::Stored(position) => {
                let Edges::Stored(edges) = self.edges.get(index)? else {
                    return None;
                };
                let target = *edges.get(*position)?;
                *position = position.checked_add(1)?;
                Some(target)
            }
            EdgeCursor::Lazy(refs) => {
                let def_count = self.def_count;
                let target = refs.find(|&target| target < def_count)?;
                Some(self.intern(target))
            }
        }
    }

    fn cursor_of<'l>(&self, lease: &ArchiveLease<'l>, index: usize) -> EdgeCursor<'l> {
        match self.edges.get(index) {
            Some(Edges::Stored(_)) => EdgeCursor::Stored(0),
            Some(Edges::Lazy(def)) => match geometry_refs(lease, def) {
                Some(refs) => EdgeCursor::Lazy(refs),
                None => EdgeCursor::Stored(usize::MAX),
            },
            None => EdgeCursor::Stored(usize::MAX),
        }
    }

    fn explore(&mut self, table: &ByteSubtypeTable, lease: &ArchiveLease<'_>, root: usize) {
        let mut stack = Vec::new();
        self.visit(table, lease, root, &mut stack);
        let mut frames = vec![(root, self.cursor_of(lease, root))];
        let scratch = VERTEX_BYTES;
        if let Some(held) = self.reservation.bytes().checked_add(scratch) {
            self.reservation.resize_mandatory(held);
        }
        while let Some((index, mut cursor)) = frames.pop() {
            if let Some(target) = self.next_target(index, &mut cursor) {
                frames.push((index, cursor));
                let order = self.order.get(target).copied().unwrap_or(UNVISITED);
                if order == UNVISITED {
                    self.visit(table, lease, target, &mut stack);
                    let target_cursor = self.cursor_of(lease, target);
                    frames.push((target, target_cursor));
                } else if self.on_stack.get(target).copied().unwrap_or(false) {
                    if let Some(slot) = self.low.get_mut(index) {
                        *slot = (*slot).min(order);
                    }
                }
                continue;
            }
            let index_low = self.low.get(index).copied().unwrap_or(UNVISITED);
            if let Some(&(parent, _)) = frames.last() {
                if let Some(slot) = self.low.get_mut(parent) {
                    *slot = (*slot).min(index_low);
                }
            }
            if index_low == self.order.get(index).copied().unwrap_or(UNVISITED) {
                self.close_component(lease, index, &mut stack);
            }
        }
        if let Some(held) = self.reservation.bytes().checked_sub(scratch) {
            self.reservation.shrink(held);
        }
    }

    fn close_component(&mut self, lease: &ArchiveLease<'_>, root: usize, stack: &mut Vec<usize>) {
        let component = self.reach.len();
        let mut members = Vec::new();
        while let Some(member) = stack.pop() {
            if let Some(slot) = self.on_stack.get_mut(member) {
                *slot = false;
            }
            if let Some(slot) = self.component.get_mut(member) {
                *slot = component;
            }
            members.push(member);
            if member == root {
                break;
            }
        }
        let mut below = 0_usize;
        let followed = members
            .iter()
            .filter(|&&member| self.followed.get(member).copied().unwrap_or(false))
            .count();
        for &member in &members {
            let mut cursor = self.cursor_of(lease, member);
            while let Some(target) = self.next_target(member, &mut cursor) {
                let other = self.component.get(target).copied().unwrap_or(UNVISITED);
                if other != UNVISITED && other != component {
                    below = below.max(self.reach.get(other).copied().unwrap_or(0));
                }
            }
        }
        let reach = match followed.checked_add(below) {
            Some(total) => total,
            None => usize::MAX,
        };
        self.reach.push(reach);
    }
}
