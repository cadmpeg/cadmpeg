// SPDX-License-Identifier: Apache-2.0
//! ASM `delta_state` history: `BulletinBoard` chain framing and historical
//! `RecordTable` materialization (`docs/formats/asm.md` section 3.2).

use crate::kernel_header::RefWidth;
use crate::nurbs::reader::take_tagged_int;
use crate::sab::{Record, Token};
use crate::stream_error::StreamFailure;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::identity_hash::FastBuildHasher;
use std::collections::{BTreeMap, HashMap};
use std::ops::ControlFlow;

pub mod archive;
pub mod content;

pub use archive::{
    symbolic_binding_census, ArchiveKey, ArchiveLease, ArchiveOutcome, ArchiveRecordId,
    ArchiveRecordKey, ArchiveRevisions, ArchivedRecord, AttributeBase, BinderSubtypeMeta,
    BindingCensus, BoundRevisions, BoundedSubtypeLeaseCache, ByteSubtypeDef, ByteSubtypeTable,
    ChunkRef, ChunkSummary, EnclosingScopeNode, ExecutionAuthority, IntegerTag, MaterializeError,
    MaterializedBatch, MemoryLedger, MemoryReservation, NeedsMaterialization, RawSabArchive,
    RecordKindTag, ReferenceReach, RevisionId, RevisionMeta, SlotId, SparseChunk,
    StoragePreference, SubtypeCheckpoint, SubtypeIndexOptions, SubtypeIndexStorage, SubtypeTokens,
    SymbolicVersions, TokenCursor, MAX_MATERIALIZED_RECORD_BYTES, MAX_RECORD_DESCRIPTOR_BYTES,
};

/// Classified entity change of a `BulletinBoard` entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntityChange {
    /// Null to entity.
    Insert {
        /// Reference of the inserted entity.
        new: i64,
    },
    /// Entity to null.
    Delete {
        /// Reference of the deleted entity.
        old: i64,
    },
    /// Entity to entity.
    Update {
        /// Reference of the previous revision.
        old: i64,
        /// Reference of the new revision.
        new: i64,
    },
}

/// One framed item of a `BulletinBoard` chain, in stream order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BulletinBoardItem {
    /// A board header.
    Board {
        /// Byte offset of the board header.
        offset: usize,
        /// Owner reference.
        owner_ref: i64,
        /// Board number.
        number: i64,
    },
    /// A change of the most recent board.
    Change {
        /// Byte offset of the change.
        offset: usize,
        /// Classified change.
        kind: EntityChange,
    },
}

/// Walk the `BulletinBoard` chain at `position` and return the offset after
/// it, or `None` when the chain is malformed.
pub fn walk_bulletin_boards(
    bytes: &[u8],
    mut position: usize,
    width: RefWidth,
    mut visit: impl FnMut(BulletinBoardItem),
) -> Option<usize> {
    if bytes.get(position) == Some(&0x11) {
        return Some(position);
    }
    loop {
        let board_offset = position;
        let present = take_tagged_int(bytes, &mut position, 0x04, width)?;
        if present == 0 {
            break;
        }
        let owner_ref = take_tagged_int(bytes, &mut position, 0x0c, width)?;
        let number = take_tagged_int(bytes, &mut position, 0x04, width)?;
        visit(BulletinBoardItem::Board {
            offset: board_offset,
            owner_ref,
            number,
        });
        loop {
            let change_offset = position;
            let present = take_tagged_int(bytes, &mut position, 0x04, width)?;
            if present == 0 {
                break;
            }
            let old = take_tagged_int(bytes, &mut position, 0x0c, width)?;
            let new = take_tagged_int(bytes, &mut position, 0x0c, width)?;
            let kind = match (old >= 0, new >= 0) {
                (false, true) => EntityChange::Insert { new },
                (true, false) => EntityChange::Delete { old },
                (true, true) => EntityChange::Update { old, new },
                (false, false) => return None,
            };
            visit(BulletinBoardItem::Change {
                offset: change_offset,
                kind,
            });
        }
    }
    Some(position)
}

/// The records of `slots` in slot order. `None` when there is no slot or
/// `load` gives no record for one.
pub fn materialize_slots<S: Ord, T>(
    slots: impl IntoIterator<Item = S>,
    load: impl FnMut(S) -> Option<T>,
) -> Option<Vec<T>> {
    let mut slots: Vec<_> = slots.into_iter().collect();
    slots.sort_unstable();
    let records: Vec<_> = slots.into_iter().map(load).collect::<Option<_>>()?;
    (!records.is_empty()).then_some(records)
}

/// The record table of one historical state, ordered by slot. `versions` maps
/// each live entity slot to its record revision, `live` tells whether it holds
/// a slot, and `lookup` resolves a revision to its archived record. `None`
/// when the state has no slot, a revision is missing, a record does not carry
/// its slot, or a non-negative reference names a slot that is not live.
pub fn materialize_record_refs<'v, 'a>(
    versions: impl IntoIterator<Item = (&'v i64, &'v i64)>,
    live: impl Fn(i64) -> bool,
    lookup: impl Fn(i64) -> Option<&'a Record>,
) -> Option<Vec<&'a Record>> {
    materialize_slots(versions, |(&slot, &revision)| {
        let record = lookup(revision)?;
        let dead = |token: &Token| matches!(token, Token::Ref(to) if *to >= 0 && !live(*to));
        (i64::try_from(record.index) == Ok(slot) && !record.tokens.iter().any(dead))
            .then_some(record)
    })
}

/// The table of [`materialize_record_refs`], read from an archive that packs
/// its records.
pub fn materialize_archived_records<'v>(
    versions: impl IntoIterator<Item = (&'v i64, &'v i64)>,
    live: impl Fn(i64) -> bool,
    lease: &ArchiveLease<'_>,
    ledger: &MemoryLedger,
    authority: ExecutionAuthority,
) -> Option<Vec<ArchivedRecord>> {
    let archive = lease.archive();
    materialize_slots(versions, |(&slot, &revision)| {
        let key = archive.key_at_slot(revision, slot)?;
        let closed = archive.nonneg_refs(key).iter().all(|to| live(to.get()));
        closed.then(|| lease.materialize_as(key, ledger, authority).ok())?
    })
}

pub(crate) const HISTORY_SECTION_END: &str = "End-of-ASM-History-Section";
pub(crate) const ACTIVE_DATA_END: &str = "End-of-ASM-data";

/// One record of a `delta_state`, as the history walks read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StateRecordView<'a> {
    /// Revision identifier of an archived record; `None` for a boundary record.
    pub revision_id: Option<i64>,
    /// Byte offset of the record in the stream.
    pub byte_offset: u64,
    /// Stored bytes of the record.
    pub raw_bytes: &'a [u8],
    /// Record name.
    pub name: &'a str,
}

/// One `delta_state`, as the history walks read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeltaStateView<'a> {
    /// State identifier of the `delta_state` header.
    pub state_id: i64,
    /// Node index of the state.
    pub node_index: i64,
    /// Node index of the previous state; `None` for the head.
    pub previous_ref: Option<i64>,
    /// Node index of the next state; `None` for the last state.
    pub next_ref: Option<i64>,
    /// Bulletin-board changes of the state, in stream order.
    pub changes: Vec<EntityChange>,
    /// Records of the state, in stream order.
    pub records: Vec<StateRecordView<'a>>,
}

impl DeltaStateView<'_> {
    /// The node links of the state.
    #[must_use]
    pub fn links(&self) -> StateLinks {
        StateLinks {
            node_index: self.node_index,
            previous_ref: self.previous_ref,
            next_ref: self.next_ref,
        }
    }
}

impl EntityChange {
    /// The superseded revision, if any.
    pub fn old_ref(self) -> Option<i64> {
        match self {
            Self::Insert { .. } => None,
            Self::Delete { old } | Self::Update { old, .. } => Some(old),
        }
    }

    /// The live slot after the change, if any.
    pub fn new_ref(self) -> Option<i64> {
        match self {
            Self::Delete { .. } => None,
            Self::Insert { new } | Self::Update { new, .. } => Some(new),
        }
    }
}

fn is_history_boundary_record(record: &StateRecordView<'_>) -> bool {
    matches!(record.name, HISTORY_SECTION_END | ACTIVE_DATA_END)
}

/// Active `RecordTable` length of a history whose archived revision
/// identifiers form the run `n..n + count` with `n > 0`; `n` is the length.
pub fn archived_active_record_count(
    states: &[DeltaStateView<'_>],
) -> Result<Option<usize>, CodecError> {
    let archived: Vec<i64> = states
        .iter()
        .flat_map(|state| &state.records)
        .filter_map(|record| record.revision_id)
        .collect();
    let Some(&active_count) = archived.iter().min() else {
        return Ok(None);
    };
    i64::try_from(archived.len())
        .map_err(|_| CodecError::malformed("archived revision count exceeds i64"))?;
    if active_count <= 0 || contiguous_run(&archived).is_none() {
        return Ok(None);
    }
    Ok(usize::try_from(active_count).ok())
}

/// Active `RecordTable` length of a history that has no archived snapshot.
/// Insert-only chains use the active records themselves as every revision, so
/// their bulletin-board references cover every non-header slot exactly once.
pub fn insert_only_active_record_count(states: &[DeltaStateView<'_>]) -> Option<usize> {
    let mut has_boundary_record = false;
    for record in states.iter().flat_map(|state| &state.records) {
        if record.revision_id.is_some() || !is_history_boundary_record(record) {
            return None;
        }
        has_boundary_record = true;
    }
    if !has_boundary_record {
        return None;
    }
    inserted_record_count(states)
}

/// Check the slot coverage of an insert-only chain after the caller has
/// verified that the stream contains only boundary records.
pub fn inserted_record_count(states: &[DeltaStateView<'_>]) -> Option<usize> {
    inserted_count_of_changes(
        states
            .iter()
            .flat_map(|state| state.changes.iter().copied()),
    )
}

/// [`inserted_record_count`] over a stream of changes: every change inserts,
/// and the inserted slots are exactly `1..=M`. Linear time; the seen-bitset
/// is allocated only after the slot range is checked against the count.
pub(crate) fn inserted_count_of_changes(
    changes: impl Iterator<Item = EntityChange>,
) -> Option<usize> {
    let mut inserted = Vec::new();
    for change in changes {
        let new_ref = change.new_ref().filter(|_| change.old_ref().is_none())?;
        if new_ref <= 0 {
            return None;
        }
        inserted.push(new_ref);
    }
    let run = contiguous_run(&inserted)?;
    if run.start != 1 {
        return None;
    }
    usize::try_from(run.end).ok()
}

/// The run `first..first + n` that the `n` values of `values` form, each
/// exactly once, or `None`. Two linear passes: the minimum and maximum bound
/// the run, and a seen-bitset of `n` bits refuses a repeat. The bitset is
/// allocated only once `max - min + 1 == n` holds, so a claimed range never
/// allocates more than the values themselves.
pub(crate) fn contiguous_run(values: &[i64]) -> Option<std::ops::Range<i64>> {
    let (&first, rest) = values.split_first()?;
    let (min, max) = rest.iter().fold((first, first), |(min, max), &value| {
        (min.min(value), max.max(value))
    });
    let count = i64::try_from(values.len()).ok()?;
    if max.checked_sub(min)?.checked_add(1)? != count {
        return None;
    }
    let mut seen: Vec<u64> = (0..values.len().div_ceil(64)).map(|_| 0_u64).collect();
    for &value in values {
        let offset = usize::try_from(value - min).ok()?;
        let (word, bit) = (offset / 64, 1_u64 << (offset % 64));
        let cell = seen.get_mut(word)?;
        if *cell & bit != 0 {
            return None;
        }
        *cell |= bit;
    }
    Some(min..min.checked_add(count)?)
}

/// Node links of one state of a `delta_state` chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StateLinks {
    /// Node index of the state.
    pub node_index: i64,
    /// Node index of the previous state; `None` for the head.
    pub previous_ref: Option<i64>,
    /// Node index of the next state; `None` for the last state.
    pub next_ref: Option<i64>,
}

/// The order that the links of a `delta_state` chain give its states.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateChain {
    /// Ordinals of the states from the head along the `next` links, up to a
    /// link that names no state or a state before it in the order. Empty
    /// where the chain has no single head or two states share a node index.
    pub ordinals: Vec<usize>,
    /// The order holds every state and its last state has no `next` link.
    pub complete: bool,
}

impl StateChain {
    /// Follow the links that `links` gives for each of `states`.
    pub fn new<T>(states: &[T], links: impl Fn(&T) -> StateLinks) -> Self {
        let mut chain = Self {
            ordinals: Vec::new(),
            complete: false,
        };
        let mut by_node = HashMap::<i64, usize, FastBuildHasher>::with_capacity_and_hasher(
            states.len(),
            FastBuildHasher::default(),
        );
        let mut head = None;
        for (ordinal, state) in states.iter().enumerate() {
            let state = links(state);
            let second_head = state.previous_ref.is_none() && head.replace(ordinal).is_some();
            if second_head || by_node.insert(state.node_index, ordinal).is_some() {
                return chain;
            }
        }
        let Some(mut ordinal) = head else {
            return chain;
        };
        chain.ordinals.reserve_exact(states.len());
        let mut visited = vec![false; states.len()];
        while !std::mem::replace(&mut visited[ordinal], true) {
            chain.ordinals.push(ordinal);
            let Some(next) = links(&states[ordinal]).next_ref else {
                chain.complete = chain.ordinals.len() == states.len();
                break;
            };
            let Some(&next) = by_node.get(&next) else {
                break;
            };
            ordinal = next;
        }
        chain
    }
}

/// Walk the state chain from its head and give each state's entity-to-record
/// version map to `visit`, before that state's changes apply. Returns false,
/// after a partial walk, when the chain or a change is inconsistent with the
/// sorted `archived_ids`, or when the walk does not end at `{0: 0}`.
pub fn walk_entity_versions(
    states: &[DeltaStateView<'_>],
    active_count: i64,
    archived_ids: &[i64],
    mut visit: impl FnMut(usize, &BTreeMap<i64, i64>),
) -> bool {
    matches!(
        walk_entity_versions_until(states, active_count, archived_ids, |ordinal, versions| {
            visit(ordinal, versions);
            true
        }),
        ControlFlow::Continue(true)
    )
}

/// [`walk_entity_versions`] that stops when `visit` returns false. Returns
/// `Break` for a stopped walk and `Continue` with the result of the full walk
/// otherwise.
pub fn walk_entity_versions_until(
    states: &[DeltaStateView<'_>],
    active_count: i64,
    archived_ids: &[i64],
    mut visit: impl FnMut(usize, &BTreeMap<i64, i64>) -> bool,
) -> ControlFlow<(), bool> {
    let chain = StateChain::new(states, DeltaStateView::links);
    let archived = ArchivedIds::new(archived_ids);
    let mut versions = (0..active_count)
        .map(|id| (id, id))
        .collect::<BTreeMap<_, _>>();
    for ordinal in chain.ordinals {
        if !visit(ordinal, &versions) {
            return ControlFlow::Break(());
        }
        if !archived.rewind(&mut versions, &states[ordinal].changes) {
            return ControlFlow::Continue(false);
        }
    }
    ControlFlow::Continue(chain.complete && versions.is_origin())
}

/// Dense slot-to-revision map storing non-negative slots `0..dense.len()` in a
/// flat `Vec<i64>` and routing out-of-range slots or `i64::MIN` values to an
/// overflow map.
#[derive(Debug, Clone)]
pub struct SlotVersions {
    dense: Vec<i64>,
    overflow: HashMap<i64, i64, FastBuildHasher>,
    len: usize,
}

impl SlotVersions {
    const ABSENT: i64 = i64::MIN;

    /// Build the identity version map `{id: id}` for `0..active_count`.
    #[must_use]
    pub fn new(active_count: i64) -> Self {
        let cap = usize::try_from(active_count).unwrap_or(0);
        let mut dense = Vec::with_capacity(cap);
        for id in 0..active_count {
            dense.push(id);
        }
        let len = dense.len();
        Self {
            dense,
            overflow: HashMap::with_hasher(FastBuildHasher::default()),
            len,
        }
    }

    /// Number of live slots in the map.
    #[must_use]
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether the map holds no live slots.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Whether any slot or revision lives outside the dense `0..dense.len()` array.
    #[must_use]
    pub fn has_overflow(&self) -> bool {
        !self.overflow.is_empty()
    }

    /// Revision of `slot`, if live.
    #[must_use]
    pub fn get(&self, slot: i64) -> Option<i64> {
        if let Ok(idx) = usize::try_from(slot) {
            if let Some(&rev) = self.dense.get(idx) {
                if rev != Self::ABSENT {
                    return Some(rev);
                }
                return self.overflow.get(&slot).copied();
            }
        }
        self.overflow.get(&slot).copied()
    }

    /// Whether `slot` is live in the map.
    #[must_use]
    pub fn contains_key(&self, slot: i64) -> bool {
        self.get(slot).is_some()
    }

    /// Set `slot` to `rev`, returning the prior revision if `slot` was live.
    pub fn insert(&mut self, slot: i64, rev: i64) -> Option<i64> {
        if let Ok(idx) = usize::try_from(slot) {
            if let Some(cell) = self.dense.get_mut(idx) {
                if rev != Self::ABSENT {
                    let prev = if *cell == Self::ABSENT {
                        self.overflow.remove(&slot)
                    } else {
                        Some(*cell)
                    };
                    *cell = rev;
                    if prev.is_none() {
                        self.len += 1;
                    }
                    return prev;
                }
                let prev = if *cell == Self::ABSENT {
                    self.overflow.insert(slot, rev)
                } else {
                    let old = *cell;
                    *cell = Self::ABSENT;
                    self.overflow.insert(slot, rev);
                    Some(old)
                };
                if prev.is_none() {
                    self.len += 1;
                }
                return prev;
            }
        }
        let prev = self.overflow.insert(slot, rev);
        if prev.is_none() {
            self.len += 1;
        }
        prev
    }

    /// Remove `slot` from the map, returning its prior revision if live.
    pub fn remove(&mut self, slot: i64) -> Option<i64> {
        if let Ok(idx) = usize::try_from(slot) {
            if let Some(cell) = self.dense.get_mut(idx) {
                let prev = if *cell == Self::ABSENT {
                    self.overflow.remove(&slot)
                } else {
                    let old = *cell;
                    *cell = Self::ABSENT;
                    Some(old)
                };
                if prev.is_some() {
                    self.len -= 1;
                }
                return prev;
            }
        }
        let prev = self.overflow.remove(&slot);
        if prev.is_some() {
            self.len -= 1;
        }
        prev
    }

    /// Iterate all live `(slot, revision)` pairs. When [`Self::has_overflow`]
    /// is false, pairs are yielded in strictly ascending `slot` order.
    pub fn iter(&self) -> impl Iterator<Item = (i64, i64)> + '_ {
        self.dense
            .iter()
            .enumerate()
            .filter_map(|(idx, &rev)| {
                if rev == Self::ABSENT {
                    None
                } else {
                    i64::try_from(idx).ok().map(|slot| (slot, rev))
                }
            })
            .chain(self.overflow.iter().map(|(&slot, &rev)| (slot, rev)))
    }

    /// Iterate all live slots. When [`Self::has_overflow`] is false, slots are
    /// yielded in strictly ascending order.
    pub fn keys(&self) -> impl Iterator<Item = i64> + '_ {
        self.iter().map(|(slot, _)| slot)
    }

    /// Undo `state`'s bulletin-board changes on this version map without
    /// archived-id validation.
    pub fn apply_undo(&mut self, state: &DeltaStateView<'_>) {
        for change in &state.changes {
            match *change {
                EntityChange::Update { old, new } => {
                    self.insert(new, old);
                }
                EntityChange::Insert { new } => {
                    self.remove(new);
                }
                EntityChange::Delete { old } => {
                    self.insert(old, old);
                }
            }
        }
    }
}

/// Incremental state-chain walker yielding each state's ordinal and dense
/// [`SlotVersions`] from head to oldest state.
pub struct EntityVersionWalker<'a> {
    states: &'a [DeltaStateView<'a>],
    archived: ArchivedIds<'a>,
    rest: std::vec::IntoIter<usize>,
    current: Option<usize>,
    sound: bool,
    versions: SlotVersions,
}

impl<'a> EntityVersionWalker<'a> {
    /// Prepare a walker starting at the unique head state of `states`.
    #[must_use]
    pub fn new(
        states: &'a [DeltaStateView<'a>],
        active_count: i64,
        archived_ids: &'a [i64],
    ) -> Self {
        let chain = StateChain::new(states, DeltaStateView::links);
        Self {
            states,
            archived: ArchivedIds::new(archived_ids),
            rest: chain.ordinals.into_iter(),
            current: None,
            sound: chain.complete,
            versions: SlotVersions::new(active_count),
        }
    }

    /// Advance to the next state in the chain and return its ordinal in `states`.
    /// [`Self::versions`] holds that state's version map before its own changes apply.
    pub fn next_step(&mut self) -> Option<usize> {
        if let Some(last) = self.current.take() {
            if !self
                .archived
                .rewind(&mut self.versions, &self.states[last].changes)
            {
                self.sound = false;
                self.rest = Vec::new().into_iter();
            }
        }
        self.current = self.rest.next();
        self.current
    }

    /// Version map of the state returned by the latest [`Self::next_step`] call.
    #[must_use]
    pub fn versions(&self) -> &SlotVersions {
        &self.versions
    }

    /// Whether the full walk finished cleanly and ended at `{0: 0}`.
    #[must_use]
    pub fn complete(&self) -> bool {
        self.sound
            && self.current.is_none()
            && self.rest.as_slice().is_empty()
            && self.versions.is_origin()
    }

    /// Drain all remaining steps and report whether the full walk is complete.
    pub fn finish(&mut self) -> bool {
        while self.next_step().is_some() {}
        self.complete()
    }
}

struct ArchivedIds<'a> {
    ids: &'a [i64],
    run: Option<(i64, i64)>,
}

impl<'a> ArchivedIds<'a> {
    fn new(ids: &'a [i64]) -> Self {
        let run = ids
            .windows(2)
            .all(|pair| pair[1].checked_sub(pair[0]) == Some(1))
            .then(|| Some((*ids.first()?, *ids.last()?)))
            .flatten();
        Self { ids, run }
    }

    #[inline]
    fn contains(&self, id: i64) -> bool {
        match self.run {
            Some((first, last)) => id >= first && id <= last,
            None => self.ids.binary_search(&id).is_ok(),
        }
    }

    fn rewind(&self, versions: &mut impl VersionMap, changes: &[EntityChange]) -> bool {
        changes.iter().all(|&change| match change {
            EntityChange::Update { old, new } => {
                let undone = versions.contains_slot(new) && self.contains(old);
                if undone {
                    versions.set_slot(new, old);
                }
                undone
            }
            EntityChange::Insert { new } => versions.remove_slot(new),
            EntityChange::Delete { old } => {
                let undone = !versions.contains_slot(old) && self.contains(old);
                if undone {
                    versions.set_slot(old, old);
                }
                undone
            }
        })
    }
}

/// A slot-to-record map that a state walk rewinds.
trait VersionMap {
    fn contains_slot(&self, slot: i64) -> bool;
    fn set_slot(&mut self, slot: i64, record: i64);
    /// Returns whether the slot was live.
    fn remove_slot(&mut self, slot: i64) -> bool;
    /// Whether the map is `{0: 0}`.
    fn is_origin(&self) -> bool;
}

impl VersionMap for BTreeMap<i64, i64> {
    fn contains_slot(&self, slot: i64) -> bool {
        self.contains_key(&slot)
    }

    fn set_slot(&mut self, slot: i64, record: i64) {
        self.insert(slot, record);
    }

    fn remove_slot(&mut self, slot: i64) -> bool {
        self.remove(&slot).is_some()
    }

    fn is_origin(&self) -> bool {
        self.len() == 1 && self.get(&0) == Some(&0)
    }
}

impl VersionMap for SlotVersions {
    fn contains_slot(&self, slot: i64) -> bool {
        self.contains_key(slot)
    }

    fn set_slot(&mut self, slot: i64, record: i64) {
        self.insert(slot, record);
    }

    fn remove_slot(&mut self, slot: i64) -> bool {
        self.remove(slot).is_some()
    }

    fn is_origin(&self) -> bool {
        self.len() == 1 && self.get(0) == Some(0)
    }
}

/// Framed records of a history stream: the active `RecordTable` and the
/// archived revisions keyed by revision identifier.
#[derive(Debug)]
pub struct RecordArchiveFrames {
    /// Active records; the record at position `i` has index `i`.
    pub active: Vec<Record>,
    /// Archived records by revision identifier.
    pub archived: HashMap<i64, Record>,
}

fn propagated_error(failure: StreamFailure) -> Option<CodecError> {
    match failure {
        StreamFailure::Resource(error) => Some(error.into()),
        StreamFailure::Operation(error) => Some(error.into_codec_error()),
        _ => None,
    }
}

/// Frame the active records and every archived record of a history stream.
/// Returns `None` when the stream does not agree with the states: the active
/// count is undetermined, an archived record's bytes differ from the stream, an
/// archived record does not frame to one record of its name, a revision
/// identifier repeats, or an active record's index differs from its position.
pub fn decode_record_archive(
    ctx: &DecodeContext<'_>,
    states: &[DeltaStateView<'_>],
    bytes: &[u8],
    width: RefWidth,
) -> Result<Option<RecordArchiveFrames>, CodecError> {
    decode_record_archive_with_frames(ctx, states, bytes, width, None, None)
}

/// The records that framing read from `bytes[start..limit]` with `width`.
#[derive(Debug)]
pub struct FramedSpan {
    /// Byte offset of the first record.
    pub start: usize,
    /// Byte offset that ends the framing.
    pub limit: usize,
    /// Reference width of the framing.
    pub width: RefWidth,
    /// The framed records.
    pub records: Vec<Record>,
}

/// Variant of [`decode_record_archive`] that takes records that are framed
/// already: the active records of `active` when it frames the same span with
/// the same width, and the history records of `preframed` whose length and name
/// match the stream.
pub fn decode_record_archive_with_frames(
    ctx: &DecodeContext<'_>,
    states: &[DeltaStateView<'_>],
    bytes: &[u8],
    width: RefWidth,
    active: Option<FramedSpan>,
    mut preframed: Option<&mut PreframedRecords>,
) -> Result<Option<RecordArchiveFrames>, CodecError> {
    let Some(start) = crate::asm_header::record_stream_start(bytes) else {
        return Ok(None);
    };
    let active_limit = crate::asm_header::solved_record_limit(bytes).unwrap_or(bytes.len());
    let reused = active
        .filter(|span| span.start == start && span.limit == active_limit && span.width == width);
    let mut framed = match reused {
        Some(span) => span.records,
        None => match crate::sab::frame(ctx, bytes, start, active_limit, width, None) {
            Ok(records) => records,
            Err(failure) => return propagated_error(failure).map_or(Ok(None), Err),
        },
    };

    let insert_only = insert_only_active_record_count(states);
    let archived_count = archived_active_record_count(states)?;
    let Some(active_count) = archived_count.or(insert_only) else {
        return Ok(None);
    };
    if insert_only.is_some() && framed.len() != active_count {
        return Ok(None);
    }
    if framed.len() < active_count {
        return Ok(None);
    }
    framed.truncate(active_count);
    let estimated_archived = states
        .iter()
        .map(|state| state.records.len())
        .sum::<usize>();
    let mut archived_frames = HashMap::with_capacity(estimated_archived);
    for record in states
        .iter()
        .flat_map(|state| &state.records)
        .filter(|record| record.revision_id.is_some())
    {
        let Some(revision_id) = record.revision_id else {
            return Ok(None);
        };
        let Some(offset) = usize::try_from(record.byte_offset).ok() else {
            return Ok(None);
        };
        let Some(limit) = offset.checked_add(record.raw_bytes.len()) else {
            return Ok(None);
        };
        if bytes.get(offset..limit) != Some(record.raw_bytes) {
            return Ok(None);
        }
        let reused = preframed
            .as_deref_mut()
            .and_then(|map| map.remove(&offset))
            .filter(|rec| rec.len == record.raw_bytes.len() && rec.name == record.name);
        let archived = if let Some(mut pre) = reused {
            let mut admitted = 0_u64;
            ctx.admit_entities(1, &mut admitted, "admit SAB native record")?;
            pre.index = 0;
            pre
        } else {
            let mut archived = match crate::sab::frame(ctx, bytes, offset, limit, width, None) {
                Ok(records) => records,
                Err(failure) => return propagated_error(failure).map_or(Ok(None), Err),
            };
            if archived.len() != 1 {
                return Ok(None);
            }
            let Some(archived) = archived.pop() else {
                return Ok(None);
            };
            if archived.name != record.name {
                return Ok(None);
            }
            archived
        };
        if archived_frames.insert(revision_id, archived).is_some() {
            return Ok(None);
        }
    }
    if framed
        .iter()
        .enumerate()
        .any(|(index, record)| record.index != index)
    {
        return Ok(None);
    }
    Ok(Some(RecordArchiveFrames {
        active: framed,
        archived: archived_frames,
    }))
}

/// Assemble a snapshot in revision order. Each span comes directly from
/// [`frame_state_records`] on this stream. A final unterminated record must
/// also pass the stricter framing of an individual archived revision.
pub fn dense_record_archive(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    width: RefWidth,
    states: &[DeltaStateView<'_>],
    spans: Vec<StateRecords>,
    active_count: Option<usize>,
    archived_count: usize,
) -> Result<Option<Vec<Record>>, CodecError> {
    dense_record_archive_with_prefix(
        ctx,
        bytes,
        width,
        states,
        spans,
        (active_count, archived_count),
        None,
    )
}

/// [`dense_record_archive`], reusing an already-framed active prefix when the
/// caller overlapped its framing on a committed decode-context fork.
pub fn dense_record_archive_with_prefix(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    width: RefWidth,
    states: &[DeltaStateView<'_>],
    spans: Vec<StateRecords>,
    (active_count, archived_count): (Option<usize>, usize),
    prefetched_prefix: Option<Vec<Record>>,
) -> Result<Option<Vec<Record>>, CodecError> {
    let mut records = match prefetched_prefix {
        Some(records) => records,
        None => {
            let Some(start) = crate::asm_header::record_stream_start(bytes) else {
                return Ok(None);
            };
            let limit = crate::asm_header::solved_record_limit(bytes).unwrap_or(bytes.len());
            match crate::sab::frame(ctx, bytes, start, limit, width, None) {
                Ok(records) => records,
                Err(failure) => return propagated_error(failure).map_or(Ok(None), Err),
            }
        }
    };
    let Some(active) = active_count else {
        return Ok(None);
    };
    if records.len() < active || (archived_count == 0 && records.len() != active) {
        return Ok(None);
    }
    records.truncate(active);
    records.reserve(archived_count);
    if archived_count != 0 {
        for span in spans {
            let rows = match span {
                StateRecords::Empty => continue,
                StateRecords::Unframed { start, limit, .. } => {
                    if let Err(failure) = crate::sab::frame(ctx, bytes, start, limit, width, None) {
                        return propagated_error(failure).map_or(Ok(None), Err);
                    }
                    return Ok(None);
                }
                StateRecords::Framed(rows) => rows,
            };
            for row in rows {
                if row.name == ACTIVE_DATA_END {
                    continue;
                }
                if row.bytes_in(bytes)?.last() == Some(&0x11) {
                    ctx.admit_entities(1, &mut 0, "admit SAB native record")?;
                    records.push(row);
                } else {
                    let framed = match crate::sab::frame(
                        ctx,
                        bytes,
                        row.offset,
                        row.offset + row.len,
                        width,
                        None,
                    ) {
                        Ok(records) => records,
                        Err(failure) => return propagated_error(failure).map_or(Ok(None), Err),
                    };
                    if framed.len() != 1 || framed[0].name != row.name {
                        return Ok(None);
                    }
                    records.extend(framed);
                }
            }
        }
    }
    if records.len() - active != archived_count {
        return Ok(None);
    }
    Ok(resolve_revisions(states, active, records))
}

fn resolve_revisions(
    states: &[DeltaStateView<'_>],
    active: usize,
    mut records: Vec<Record>,
) -> Option<Vec<Record>> {
    let mut slots = vec![None; records.len()];
    for (index, slot) in slots.iter_mut().take(active).enumerate() {
        *slot = Some(i64::try_from(index).ok()?);
    }
    for change in states.iter().flat_map(|state| &state.changes) {
        let Some(old) = change.old_ref() else {
            continue;
        };
        let slot = slots.get_mut(usize::try_from(old).ok()?)?;
        if slot.replace(change.new_ref().unwrap_or(old)).is_some() {
            return None;
        }
    }
    let parallel = records.len() >= 4_096 && cadmpeg_core::parallelism() > 1;
    let remap_record = |slot: &Option<i64>, record: &mut Record| -> bool {
        let Some(index) = slot.and_then(|s| usize::try_from(s).ok()) else {
            return false;
        };
        record.index = index;
        if !record.tokens.has_ref() {
            return true;
        }
        let mut any_changed = false;
        for token in &*record.tokens {
            if let Token::Ref(reference) = token {
                if *reference >= 0 {
                    let Some(mapped) = usize::try_from(*reference)
                        .ok()
                        .and_then(|i| slots.get(i))
                        .and_then(|s| *s)
                    else {
                        return false;
                    };
                    if mapped != *reference {
                        any_changed = true;
                    }
                }
            }
        }
        if any_changed {
            record.tokens.with_mut(|tokens| {
                for token in tokens {
                    if let Token::Ref(reference) = token {
                        if *reference >= 0 {
                            if let Some(Some(mapped)) =
                                usize::try_from(*reference).ok().and_then(|i| slots.get(i))
                            {
                                *reference = *mapped;
                            }
                        }
                    }
                }
            });
        }
        true
    };
    let ok = if parallel {
        let workers = cadmpeg_core::parallelism().min(12);
        let chunk_len = records.len().div_ceil(workers);
        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(workers);
            for (slot_chunk, rec_chunk) in
                slots.chunks(chunk_len).zip(records.chunks_mut(chunk_len))
            {
                handles.push(scope.spawn(move || {
                    for (slot, record) in slot_chunk.iter().zip(rec_chunk) {
                        if !remap_record(slot, record) {
                            return false;
                        }
                    }
                    true
                }));
            }
            let mut all_ok = true;
            for handle in handles {
                all_ok &= handle
                    .join()
                    .unwrap_or_else(|err| std::panic::resume_unwind(err));
            }
            all_ok
        })
    } else {
        slots
            .iter()
            .zip(&mut records)
            .all(|(slot, record)| remap_record(slot, record))
    };
    ok.then_some(records)
}

/// Re-key the framed records of a history stream by revision identifier, with
/// each record's index and each non-negative reference moved from revision
/// identifiers to entity slots. Returns `None` when a revision identifier
/// repeats, a revision names no entity slot, or a reference names a revision
/// that no change places.
pub fn historical_record_archive(
    states: &[DeltaStateView<'_>],
    frames: RecordArchiveFrames,
) -> Option<HashMap<i64, Record>> {
    let active_count = i64::try_from(frames.active.len()).ok()?;
    let total = frames.active.len() + frames.archived.len();
    let mut revision_entities =
        crate::fast_hash::FastMap::with_capacity_and_hasher(total, FastBuildHasher::default());
    for entity_ref in 0..active_count {
        revision_entities.insert(entity_ref, entity_ref);
    }
    for change in states.iter().flat_map(|state| &state.changes) {
        let Some(old_ref) = change.old_ref() else {
            continue;
        };
        let entity_ref = change.new_ref().unwrap_or(old_ref);
        if revision_entities.insert(old_ref, entity_ref).is_some() {
            return None;
        }
    }
    let mut records = HashMap::with_capacity(total);
    for (revision, record) in frames.active.into_iter().enumerate() {
        records.insert(i64::try_from(revision).ok()?, record);
    }
    for (revision_id, framed) in frames.archived {
        if records.insert(revision_id, framed).is_some() {
            return None;
        }
    }
    if records.len() != revision_entities.len() {
        return None;
    }
    for (&revision_ref, record) in &mut records {
        let &entity_ref = revision_entities.get(&revision_ref)?;
        record.index = usize::try_from(entity_ref).ok()?;
        if !record.tokens.has_ref() {
            continue;
        }
        let mut any_changed = false;
        for token in &*record.tokens {
            if let Token::Ref(reference) = token {
                if *reference >= 0 {
                    let &mapped = revision_entities.get(reference)?;
                    if mapped != *reference {
                        any_changed = true;
                    }
                }
            }
        }
        if any_changed {
            record.tokens.with_mut(|tokens| {
                for token in tokens {
                    if let Token::Ref(reference) = token {
                        if *reference >= 0 {
                            if let Some(&mapped) = revision_entities.get(reference) {
                                *reference = mapped;
                            }
                        }
                    }
                }
            });
        }
    }
    Some(records)
}

/// Marker that opens a `delta_state` record: the terminator of the record
/// before it, identifier tag, and the 11-byte class name.
pub const DELTA_STATE_MARKER: &[u8] = b"\x11\x0d\x0bdelta_state";

const HEADER_TAGS: [u8; 8] = [0x04, 0x04, 0x04, 0x0c, 0x0c, 0x0c, 0x0c, 0x0c];

/// Byte offsets of every `delta_state` marker of a history stream, in stream order.
pub fn delta_state_offsets(bytes: &[u8]) -> Vec<usize> {
    cadmpeg_core::bytes::find_iter(bytes, DELTA_STATE_MARKER).collect()
}

/// Fixed integer header of one `delta_state` record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeltaStateHeader {
    /// Byte offset of the record marker.
    pub offset: usize,
    /// State identifier.
    pub state_id: i64,
    /// Version flag.
    pub version_flag: i64,
    /// State flag.
    pub state_flag: i64,
    /// Node index of the previous state; negative for the head.
    pub previous: i64,
    /// Node index of the next state; negative for the last state.
    pub next: i64,
    /// Node index of the state.
    pub node_index: i64,
    /// Partner reference.
    pub partner: i64,
    /// Owner reference.
    pub owner_ref: i64,
    /// First byte after the `0x0b` marker that opens the state body.
    pub body_start: usize,
}

impl DeltaStateHeader {
    /// Node index of the previous state; `None` for the head.
    #[must_use]
    pub fn previous_ref(&self) -> Option<i64> {
        (self.previous >= 0).then_some(self.previous)
    }

    /// Node index of the next state; `None` for the last state.
    #[must_use]
    pub fn next_ref(&self) -> Option<i64> {
        (self.next >= 0).then_some(self.next)
    }

    fn read(bytes: &[u8], offset: usize, width: RefWidth) -> Result<Option<Self>, DeltaStateFault> {
        let mut position = offset + DELTA_STATE_MARKER.len();
        if position >= bytes.len() {
            return Ok(None);
        }
        let mut integers = [0; HEADER_TAGS.len()];
        for (value, tag) in integers.iter_mut().zip(HEADER_TAGS) {
            *value =
                take_tagged_int(bytes, &mut position, tag, width).ok_or(DeltaStateFault::Header)?;
        }
        let [state_id, version_flag, state_flag, previous, next, node_index, partner, owner_ref] =
            integers;
        Ok((bytes.get(position) == Some(&0x0b)).then_some(Self {
            offset,
            state_id,
            version_flag,
            state_flag,
            previous,
            next,
            node_index,
            partner,
            owner_ref,
            body_start: position + 1,
        }))
    }
}

/// The part of a `delta_state` record that does not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeltaStateFault {
    /// A header integer is missing or mistagged.
    Header,
    /// The bulletin boards do not frame.
    Boards,
}

/// Read the `delta_state` record whose marker is at `offset`: its header and,
/// through `visit`, its bulletin boards. Returns the header and the offset
/// after the boards, or `None` where the record states no state: its marker
/// ends the stream, or no state body follows its header.
pub fn read_delta_state(
    bytes: &[u8],
    offset: usize,
    width: RefWidth,
    visit: impl FnMut(BulletinBoardItem),
) -> Result<Option<(DeltaStateHeader, usize)>, DeltaStateFault> {
    let Some(header) = DeltaStateHeader::read(bytes, offset, width)? else {
        return Ok(None);
    };
    let end = walk_bulletin_boards(bytes, header.body_start, width, visit)
        .ok_or(DeltaStateFault::Boards)?;
    Ok(Some((header, end)))
}

/// Records framed between the end of one state's bulletin boards and the next
/// `delta_state` marker.
#[derive(Debug)]
pub enum StateRecords {
    /// The span holds no record.
    Empty,
    /// The span frames to these records.
    Framed(Vec<Record>),
    /// The span does not frame; `start..limit` is the span.
    Unframed {
        /// First byte of the span.
        start: usize,
        /// End of the span.
        limit: usize,
        /// Framing diagnostic.
        error: String,
    },
}

/// The offset after the `04 0 11` sequence at `position` that separates a state
/// body from the records after it. `None` where no such sequence is stored.
#[must_use]
pub fn after_state_separator(bytes: &[u8], mut position: usize, width: RefWidth) -> Option<usize> {
    (take_tagged_int(bytes, &mut position, 0x04, width)? == 0 && bytes.get(position) == Some(&0x11))
        .then_some(position + 1)
}

/// Frame the records of the state whose bulletin boards end at `state_end`;
/// `next_delta` is the marker offset of the next state. A resource or
/// operation failure is an error; any other framing failure is
/// [`StateRecords::Unframed`].
pub fn frame_state_records(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    state_end: usize,
    next_delta: Option<usize>,
    width: RefWidth,
) -> Result<StateRecords, CodecError> {
    let start = state_end + usize::from(bytes.get(state_end) == Some(&0x11));
    let start = after_state_separator(bytes, start, width).unwrap_or(start);
    let limit = next_delta.map_or(bytes.len(), |offset| offset + 1);
    if start >= limit {
        return Ok(StateRecords::Empty);
    }
    match crate::sab::frame_history(ctx, bytes, start, limit, width, None) {
        Ok(records) => Ok(StateRecords::Framed(records)),
        Err(StreamFailure::Resource(error)) => Err(error.into()),
        Err(StreamFailure::Operation(error)) => Err(error.into_codec_error()),
        Err(error) => Ok(StateRecords::Unframed {
            start,
            limit,
            error: format!("{error}"),
        }),
    }
}

/// Revision identifiers of the snapshot records of a history. The old
/// references of all changes, sorted, form a run `first..first + n`; the run
/// is the identifier list when `snapshot_record_count` equals `n`, and the
/// i-th snapshot record in stream order takes the i-th identifier.
pub fn snapshot_revision_ids(
    changes: impl Iterator<Item = EntityChange>,
    snapshot_record_count: usize,
) -> Option<std::ops::Range<i64>> {
    let old_references: Vec<i64> = changes.filter_map(EntityChange::old_ref).collect();
    if old_references.is_empty() || snapshot_record_count != old_references.len() {
        return None;
    }
    contiguous_run(&old_references)
}

/// One record framed in a `delta_state` span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainRecord {
    /// Revision identifier of an archived record; `None` for a boundary record.
    pub revision_id: Option<i64>,
    /// Byte offset of the record in the stream.
    pub offset: usize,
    /// Stored length of the record in bytes.
    pub len: usize,
    /// Record name.
    pub name: String,
}

/// One framed `delta_state`: its header, bulletin-board changes in stream
/// order, and records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainState {
    /// Header of the state.
    pub header: DeltaStateHeader,
    /// Changes of all boards of the state, in stream order.
    pub changes: Vec<EntityChange>,
    /// Records of the state, in stream order.
    pub records: Vec<ChainRecord>,
}

/// The framed `delta_state` chain of a history stream, in stream order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryChain {
    /// Byte offset of the first `delta_state` marker of the stream.
    pub start: usize,
    /// Framed states.
    pub states: Vec<ChainState>,
}

/// Outcome of framing the `delta_state` chain of a stream.
#[derive(Debug)]
pub enum ChainFraming {
    /// The stream holds no `delta_state` record.
    Absent,
    /// A header, bulletin-board chain, or record span does not frame.
    Unframed {
        /// Byte offset of the first `delta_state` marker of the stream.
        start: usize,
    },
    /// Every state frames.
    Framed(HistoryChain),
}

impl HistoryChain {
    /// Views of the states for the shared history walks; record bytes borrow
    /// from `bytes`, the stream the chain was framed from.
    #[must_use]
    pub fn views<'a>(&'a self, bytes: &'a [u8]) -> Vec<DeltaStateView<'a>> {
        self.states
            .iter()
            .map(|state| DeltaStateView {
                state_id: state.header.state_id,
                node_index: state.header.node_index,
                previous_ref: state.header.previous_ref(),
                next_ref: state.header.next_ref(),
                changes: state.changes.clone(),
                records: state
                    .records
                    .iter()
                    .map(|record| StateRecordView {
                        revision_id: record.revision_id,
                        byte_offset: cadmpeg_core::decode::u64_from_index(record.offset),
                        raw_bytes: record
                            .offset
                            .checked_add(record.len)
                            .and_then(|end| bytes.get(record.offset..end))
                            .unwrap_or_default(),
                        name: record.name.as_str(),
                    })
                    .collect(),
            })
            .collect()
    }
}

/// Frame the `delta_state` chain of a history stream: every state header, its
/// bulletin boards, and the records framed up to the next state, with the
/// snapshot revision identifiers bound. A record that states no state is
/// skipped. A resource or operation failure is an error.
pub fn frame_history_chain(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    width: RefWidth,
) -> Result<ChainFraming, CodecError> {
    frame_history_chain_inner(ctx, bytes, width, None)
}

/// Framed history records, by byte offset.
pub type PreframedRecords = HashMap<usize, Record, FastBuildHasher>;

/// Variant of [`frame_history_chain`] that also returns the framed [`Record`]
/// values keyed by byte offset so a subsequent [`decode_record_archive_with_frames`]
/// call can reuse them without re-lexing archived records.
pub fn frame_history_chain_with_preframed(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    width: RefWidth,
) -> Result<(ChainFraming, PreframedRecords), CodecError> {
    let mut preframed = PreframedRecords::default();
    let framing = frame_history_chain_inner(ctx, bytes, width, Some(&mut preframed))?;
    Ok((framing, preframed))
}

fn frame_history_chain_inner(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    width: RefWidth,
    mut preframed: Option<&mut PreframedRecords>,
) -> Result<ChainFraming, CodecError> {
    let offsets = delta_state_offsets(bytes);
    let Some(&start) = offsets.first() else {
        return Ok(ChainFraming::Absent);
    };
    let mut states = Vec::with_capacity(offsets.len());
    for (ordinal, &offset) in offsets.iter().enumerate() {
        let mut changes = Vec::new();
        let (header, body_end) = match read_delta_state(bytes, offset, width, |item| {
            if let BulletinBoardItem::Change { kind, .. } = item {
                changes.push(kind);
            }
        }) {
            Ok(Some(state)) => state,
            Ok(None) => continue,
            Err(_) => return Ok(ChainFraming::Unframed { start }),
        };
        let framed = match frame_state_records(
            ctx,
            bytes,
            body_end,
            offsets.get(ordinal + 1).copied(),
            width,
        )? {
            StateRecords::Empty => Vec::new(),
            StateRecords::Framed(records) => records,
            StateRecords::Unframed { .. } => return Ok(ChainFraming::Unframed { start }),
        };
        let mut chain_records = Vec::with_capacity(framed.len());
        for record in framed {
            if let Some(map) = preframed.as_deref_mut() {
                chain_records.push(ChainRecord {
                    revision_id: None,
                    offset: record.offset,
                    len: record.len,
                    name: record.name.clone(),
                });
                map.insert(record.offset, record);
            } else {
                chain_records.push(ChainRecord {
                    revision_id: None,
                    offset: record.offset,
                    len: record.len,
                    name: record.name,
                });
            }
        }
        states.push(ChainState {
            header,
            changes,
            records: chain_records,
        });
    }
    if states.is_empty() {
        return Ok(ChainFraming::Absent);
    }
    let snapshot_count = states
        .iter()
        .flat_map(|state| &state.records)
        .filter(|record| record.name != ACTIVE_DATA_END)
        .count();
    let changes = states
        .iter()
        .flat_map(|state| state.changes.iter().copied());
    if let Some(ids) = snapshot_revision_ids(changes, snapshot_count) {
        for (record, id) in states
            .iter_mut()
            .flat_map(|state| &mut state.records)
            .filter(|record| record.name != ACTIVE_DATA_END)
            .zip(ids)
        {
            record.revision_id = Some(id);
        }
    }
    Ok(ChainFraming::Framed(HistoryChain { start, states }))
}

#[cfg(test)]
mod tests;
