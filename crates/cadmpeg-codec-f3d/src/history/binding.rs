// SPDX-License-Identifier: Apache-2.0
//! Bind historical snapshots by replacing the dependency closure of each delta.

use super::topology_rows::{historical_topology, historical_topology_with_tags};
use crate::clock::Instant;
use crate::history_records::archive::HistoricalRecordArchive;
use crate::history_records::fast_map::{FastBuildHasher, FastMap, FastSet};
use crate::history_records::CachedRecordArchive;
use crate::history_records::{AsmDeltaState, AsmHistoricalTopology, AsmHistoricalTransition};
use cadmpeg_asm::brep::attributes::{attribute_next, attribute_owner};
use cadmpeg_asm::history::DeltaStateView;
#[cfg(test)]
use cadmpeg_asm::kernel_header::RefWidth;
use cadmpeg_asm::sab::{Record, Token, TokenSlice};
use cadmpeg_core::decode::{work_units, WorkBudget};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::ControlFlow;
use std::time::Duration;

mod dense;
mod indexed;
pub(crate) mod transition_geometry;
use dense::{CompactSet, DenseId, MarkSet, PartId, SlotId, SlotInterner, SmallList};
use indexed::IndexedTopology;
use transition_geometry::SlotVersions;

/// Local work cap for historical topology binding, in history records
/// decoded, shared by the history streams of one decode. A delta that the
/// incremental path cannot rebind decodes every live record again, so the
/// work grows with the state count times the live record count. A stream
/// that reaches the cap keeps its bulletin boards and history records
/// without historical topology.
// resource-cap: MAX_HISTORY_BINDING_WORK = 4
pub(crate) const MAX_HISTORY_BINDING_WORK: usize = 1 << 23;

#[derive(Debug, Default)]
pub(crate) struct Statistics {
    pub(crate) steps: usize,
    pub(crate) fallbacks: BTreeMap<&'static str, usize>,
    pub(crate) decoded_records: usize,
    pub(crate) full_records: usize,
    pub(crate) elapsed: Duration,
}

#[cfg(test)]
pub(crate) fn bind(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    states: &mut [AsmDeltaState],
    bytes: &[u8],
    width: RefWidth,
    work: &WorkBudget,
) -> Result<Statistics, cadmpeg_core::CodecError> {
    let Some(archive) = super::decode_record_archive(ctx, states, bytes, width)? else {
        return Ok(Statistics::default());
    };
    let views = super::delta_state_views(states);
    let Some(active_count) = super::archived_active_record_count(states)?
        .or_else(|| super::insert_only_active_record_count(states))
        .and_then(|n| i64::try_from(n).ok())
    else {
        return Ok(Statistics::default());
    };
    let archived_ids = views
        .iter()
        .flat_map(|state| &state.records)
        .filter_map(|r| r.revision_id)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let subtypes = super::history_bodies::archive_subtypes(
        &archive,
        cadmpeg_asm::asm_header::parse(bytes).and_then(|h| h.metadata.save_format_version),
    );
    let cached = CachedRecordArchive {
        archive,
        active_count,
        archived_ids,
        subtypes,
    };
    let views = views
        .into_iter()
        .map(|v| DeltaStateView {
            records: Vec::new(),
            ..v
        })
        .collect::<Vec<_>>();
    bind_with_views(
        ctx,
        states,
        &views,
        bytes,
        &cached,
        work,
        cadmpeg_core::parallelism(),
    )
}

pub(super) fn bind_with_views(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    states: &mut [AsmDeltaState],
    views: &[DeltaStateView<'_>],
    bytes: &[u8],
    cached: &CachedRecordArchive,
    work: &WorkBudget,
    workers: usize,
) -> Result<Statistics, cadmpeg_core::CodecError> {
    let started = Instant::now();
    let mut stats = Statistics::default();
    let archive = &cached.archive;
    let active_count = cached.active_count;
    let archived_ids = cached.archived_ids.as_slice();
    let source_subtypes = &cached.subtypes;
    let parsed_header = cadmpeg_asm::asm_header::parse(bytes).map(|header| header.metadata);
    let saved_limit = parsed_header
        .as_ref()
        .and_then(|header| header.entity_count)
        .and_then(|count| i64::try_from(count).ok());
    // Each step can decode at most one record table and one container
    // subset. When even that upper bound fits, a serial walk needs no
    // separate planning pass to predict budget exhaustion.
    let parallel = workers > 1 && states.len() >= 8 && bytes.len() >= 512 << 10;
    let upper = states
        .len()
        .checked_mul(work_units(archive.0.len()))
        .and_then(|units| units.checked_mul(2));
    if states.len() > 1 && (parallel || upper.is_none_or(|units| units > work.remaining())) {
        let env = ParallelBindEnv {
            archive,
            active_count,
            archived_ids,
            source_subtypes,
            header: parsed_header.as_ref(),
            saved_limit,
            bytes,
            work,
            workers,
            started,
        };
        let bound = match plan_steps(views, &env) {
            // The serial walk would charge at least the planned work and
            // drop every transition once the charge is refused.
            Planned::OverBudget => {
                work.exhaust();
                Some(std::mem::take(&mut stats))
            }
            planned => try_bind_parallel(ctx, states, &env, planned),
        };
        if let Some(stats) = bound {
            return Ok(stats);
        }
    }
    let mut binder = Binder::new(archive, saved_limit, work);
    binder.source_subtypes = Some(source_subtypes);
    binder.header = parsed_header.as_ref();
    let mut newer_index: Option<usize> = None;
    let mut current = IndexedTopology::default();
    let mut newer_versions = cadmpeg_asm::history::SlotVersions::new(0);
    let mut transitions = Vec::new();
    let mut failure = None;
    let mut walker = cadmpeg_asm::history::EntityVersionWalker::<FastBuildHasher>::new(
        views,
        active_count,
        archived_ids,
    );
    let mut broke = false;
    while let Some(ordinal) = walker.next_step() {
        let versions = walker.versions();
        stats.full_records += versions.len();
        if let Some(index) = newer_index {
            let changed: Slots = views[index]
                .changes
                .iter()
                .filter_map(|change| change.new_ref().or_else(|| change.old_ref()))
                .filter(|slot| {
                    match (
                        binder.live_record_at(*slot),
                        versions
                            .get(*slot)
                            .and_then(|revision| archive.get(revision)),
                    ) {
                        (Some(current), Some(next)) => !std::ptr::eq(current, next),
                        (None, None) => false,
                        _ => true,
                    }
                })
                .collect();
            stats.steps += 1;
            let (older_rows, newer_rows) = match binder.incremental(
                ctx,
                &mut current,
                &changed,
                versions,
                bytes,
                &mut stats,
            ) {
                Ok(Some(rows)) => rows,
                Ok(None) => {
                    broke = true;
                    break;
                }
                Err(error) => {
                    failure = Some(error);
                    broke = true;
                    break;
                }
            };
            let Some(mut transition) = transition_for_changes(
                states[ordinal].state_id,
                &older_rows,
                versions,
                states[index].state_id,
                &newer_rows,
                &newer_versions,
                &changed,
            ) else {
                broke = true;
                break;
            };
            transition.geometry_unchanged =
                transition_geometry::unchanged(&transition, versions, &newer_versions, archive);
            transitions.push((index, transition));
            for &slot in &changed {
                if let Some(revision) = versions.get(slot) {
                    newer_versions.insert(slot, revision);
                } else {
                    newer_versions.remove(slot);
                }
            }
        } else {
            let Some(init_ids) = binder.intern_slots(versions.keys()) else {
                broke = true;
                break;
            };
            if binder.update_ids(&init_ids, versions).is_none() {
                broke = true;
                break;
            }
            binder.rebuild_units();
            match binder.full(ctx, bytes, &mut stats) {
                Ok(Some(topology)) => current = topology.into(),
                Ok(None) => {
                    broke = true;
                    break;
                }
                Err(error) => {
                    failure = Some(error);
                    broke = true;
                    break;
                }
            }
            newer_versions = versions.clone();
        }
        newer_index = Some(ordinal);
    }
    let walked = if broke {
        ControlFlow::Break(())
    } else {
        ControlFlow::Continue(walker.complete())
    };
    drop(binder);
    if let Some(error) = failure {
        return Err(error);
    }
    if walked != ControlFlow::Continue(true) {
        return Ok(stats);
    }
    if let Some(ordinal) = newer_index {
        let topology = current.materialize();
        let mut final_versions: Vec<(i64, i64)> = newer_versions.iter().collect();
        final_versions.sort_unstable_by_key(|&(k, _)| k);
        let Some(transition) = AsmHistoricalTransition::between_sorted(
            None,
            (states[ordinal].state_id, &topology, &final_versions),
        ) else {
            return Ok(stats);
        };
        transitions.push((ordinal, transition));
    }
    for (ordinal, transition) in transitions {
        states[ordinal].transition = Some(transition);
    }
    stats.elapsed = started.elapsed();
    Ok(stats)
}

fn transition_for_changes<V: SlotVersions>(
    older_state_id: i64,
    old_topology: &AsmHistoricalTopology,
    older_versions: &V,
    newer_state_id: i64,
    new_topology: &AsmHistoricalTopology,
    newer_versions: &V,
    changed: &Slots,
) -> Option<AsmHistoricalTransition> {
    let mut slots: Vec<i64> = old_topology
        .slots()
        .into_iter()
        .chain(new_topology.slots())
        .chain(changed.iter().copied())
        .collect();
    slots.sort_unstable();
    slots.dedup();
    let project = |versions: &V| -> Vec<(i64, i64)> {
        slots
            .iter()
            .filter_map(|slot| {
                versions
                    .revision_of(*slot)
                    .map(|revision| (*slot, revision))
            })
            .collect()
    };
    let old_versions = project(older_versions);
    let new_versions = project(newer_versions);
    AsmHistoricalTransition::between_sorted(
        Some((older_state_id, old_topology, &old_versions)),
        (newer_state_id, new_topology, &new_versions),
    )
}

#[derive(Default)]
struct Subtypes {
    definitions: Vec<usize>,
    references: std::sync::Arc<[Option<usize>]>,
}

impl Subtypes {
    fn of(record: &Record) -> Self {
        if !record.tokens.has_subtype_open() {
            return Self::default();
        }
        let mut definitions = Vec::new();
        let mut references = Vec::new();
        for (pos, token) in record.tokens.iter().enumerate() {
            if !matches!(token, Token::SubtypeOpen) {
                continue;
            }
            match record.tokens.get(pos + 1) {
                Some(Token::Ident(name) | Token::SubIdent(name)) if name != "ref" => {
                    definitions.push(pos);
                }
                Some(Token::Ident(name) | Token::SubIdent(name)) if name == "ref" => {
                    references.push(match record.tokens.get(pos + 2) {
                        Some(Token::Long(index)) => usize::try_from(*index).ok(),
                        _ => None,
                    });
                }
                Some(Token::Long(index)) => references.push(usize::try_from(*index).ok()),
                _ => {}
            }
        }
        Self {
            definitions,
            references: std::sync::Arc::from(references),
        }
    }
}

/// Compare floats by bits so signed zeros and NaN payloads stay distinct.
fn same_tokens(left: &[Token], right: &[Token]) -> bool {
    left.len() == right.len()
        && left.iter().zip(right).all(|pair| match pair {
            (Token::Float(left), Token::Float(right)) => left.to_bits() == right.to_bits(),
            (Token::Double(left), Token::Double(right)) => left.to_bits() == right.to_bits(),
            (Token::Position(left), Token::Position(right))
            | (Token::Vector3(left), Token::Vector3(right)) => {
                left.map(f64::to_bits) == right.map(f64::to_bits)
            }
            (Token::Vector2(left), Token::Vector2(right)) => {
                left.map(f64::to_bits) == right.map(f64::to_bits)
            }
            (left, right) => left == right,
        })
}

type Slots = BTreeSet<i64>;

fn sorted_mark_i64(slots: &MarkSet<SlotId>, interner: &SlotInterner) -> Vec<i64> {
    let mut out: Vec<i64> = slots.items().iter().map(|&id| interner.slot(id)).collect();
    out.sort_unstable();
    out
}

fn sorted_mark_records<'a>(
    slots: &MarkSet<SlotId>,
    live: &Live<'a>,
    interner: &SlotInterner,
) -> Vec<&'a Record> {
    if interner.has_overflow() {
        let mut pairs: Vec<(i64, &'a Record)> = slots
            .items()
            .iter()
            .filter_map(|&id| live.table_get(id).map(|rec| (interner.slot(id), rec)))
            .collect();
        pairs.sort_unstable_by_key(|&(slot, _)| slot);
        pairs.into_iter().map(|(_, rec)| rec).collect()
    } else {
        let mut ids: Vec<SlotId> = slots
            .items()
            .iter()
            .copied()
            .filter(|&id| live.contains(id))
            .collect();
        ids.sort_unstable();
        ids.into_iter()
            .filter_map(|id| live.table_get(id))
            .collect()
    }
}

/// Returns `true` if `sorted` contains any element of `probe`.
#[inline]
fn sorted_meets_mark(sorted: &[SlotId], probe: &MarkSet<SlotId>) -> bool {
    if sorted.len() <= probe.len() {
        sorted.iter().any(|&id| probe.contains(id))
    } else {
        probe
            .items()
            .iter()
            .any(|id| sorted.binary_search(id).is_ok())
    }
}

/// Returns `true` if every element of `sub` is in `sup` (both sorted).
#[inline]
fn sorted_is_subset(sub: &[SlotId], sup: &[SlotId]) -> bool {
    if sub.len() > sup.len() {
        return false;
    }
    let mut j = 0_usize;
    for &id in sub {
        while j < sup.len() && sup[j] < id {
            j += 1;
        }
        if j >= sup.len() || sup[j] != id {
            return false;
        }
        j += 1;
    }
    true
}

/// Returns `true` if every element of `sub` is in `sup`.
#[inline]
fn slice_is_subset_mark(sub: &[SlotId], sup: &MarkSet<SlotId>) -> bool {
    sub.iter().all(|&id| sup.contains(id))
}

#[cfg(test)]
type Part = (i64, i64);
#[cfg(test)]
type Parts = FastSet<Part>;

struct BuiltPart {
    anchor: SlotId,
    slots: Vec<SlotId>,
    attribs: SmallList<SlotId>,
}

/// Built dependencies of one face before installation into [`Units`].
struct BuiltFaceUnit {
    parts: Vec<BuiltPart>,
    context: Vec<SlotId>,
    context_attribs: SmallList<SlotId>,
    chain: Vec<SlotId>,
    reached_edges: Vec<SlotId>,
}

impl BuiltFaceUnit {
    fn whole(
        face: SlotId,
        slots: Vec<SlotId>,
        attribs: SmallList<SlotId>,
        reached_edges: Vec<SlotId>,
    ) -> Self {
        Self {
            parts: vec![BuiltPart {
                anchor: face,
                slots,
                attribs,
            }],
            context: Vec::new(),
            context_attribs: SmallList::Empty,
            chain: Vec::new(),
            reached_edges,
        }
    }
}

struct PartEntry {
    face: SlotId,
    anchor: SlotId,
    slots: Vec<SlotId>,
    attribs: SmallList<SlotId>,
}

/// Installed dependencies of one face inside [`Units`].
struct StoredFaceUnit {
    parts: Vec<PartId>,
    context: Vec<SlotId>,
    context_attribs: SmallList<SlotId>,
    chain: Vec<SlotId>,
    reached_edges: Vec<SlotId>,
}

impl StoredFaceUnit {
    fn matches_built(&self, built: &BuiltFaceUnit, slab: &[Option<PartEntry>]) -> bool {
        self.chain == built.chain
            && self.context == built.context
            && self.context_attribs == built.context_attribs
            && self.reached_edges == built.reached_edges
            && self.parts.len() == built.parts.len()
            && self.parts.iter().zip(&built.parts).all(|(&pid, new_part)| {
                slab.get(pid.idx())
                    .and_then(Option::as_ref)
                    .is_some_and(|old_part| {
                        old_part.anchor == new_part.anchor
                            && old_part.slots == new_part.slots
                            && old_part.attribs == new_part.attribs
                    })
            })
    }

    fn same_split_with_built(&self, built: &BuiltFaceUnit) -> bool {
        !self.chain.is_empty() && self.chain == built.chain
    }

    fn is_subset_sorted(&self, slots: &[SlotId], slab: &[Option<PartEntry>]) -> bool {
        self.parts.iter().all(|pid| {
            slab.get(pid.idx())
                .and_then(Option::as_ref)
                .is_some_and(|part| sorted_is_subset(&part.slots, slots))
        })
    }

    fn is_subset_mark(&self, slots: &MarkSet<SlotId>, slab: &[Option<PartEntry>]) -> bool {
        self.parts.iter().all(|pid| {
            slab.get(pid.idx())
                .and_then(Option::as_ref)
                .is_some_and(|part| slice_is_subset_mark(&part.slots, slots))
        })
    }
}

/// Transitioned slots emitted by [`Units::replace_with_transitions`] so
/// incremental free-edge / free-vertex tables stay synchronized.
#[derive(Default)]
struct UnitTransitions {
    edges: Vec<SlotId>,
    slots: Vec<SlotId>,
}

impl UnitTransitions {
    fn clear(&mut self) {
        self.edges.clear();
        self.slots.clear();
    }
}

#[derive(Default)]
struct Units {
    faces: FastMap<SlotId, StoredFaceUnit>,
    slab: Vec<Option<PartEntry>>,
    free_parts: Vec<PartId>,
    pending_free_parts: Vec<PartId>,
    reverse: Vec<SmallList<PartId>>,
    edge_users: Vec<SmallList<SlotId>>,
}

impl Units {
    fn with_capacity(slot_cap: usize) -> Self {
        let mut reverse = Vec::new();
        reverse.resize_with(slot_cap, SmallList::default);
        let mut edge_users = Vec::new();
        edge_users.resize_with(slot_cap, SmallList::default);
        Self {
            faces: FastMap::default(),
            slab: Vec::new(),
            free_parts: Vec::new(),
            pending_free_parts: Vec::new(),
            reverse,
            edge_users,
        }
    }

    #[inline]
    fn ensure_cap(&mut self, slot_cap: usize) {
        if self.reverse.len() < slot_cap {
            self.reverse.resize_with(slot_cap, SmallList::default);
            self.edge_users.resize_with(slot_cap, SmallList::default);
        }
    }

    #[inline]
    fn edge_users_empty(&self, edge: SlotId) -> bool {
        self.edge_users
            .get(edge.idx())
            .is_none_or(SmallList::is_empty)
    }

    #[inline]
    fn reverse_empty(&self, slot: SlotId) -> bool {
        self.reverse.get(slot.idx()).is_none_or(SmallList::is_empty)
    }

    fn alloc_part(&mut self, entry: PartEntry) -> Option<PartId> {
        if let Some(pid) = self.free_parts.pop() {
            self.slab[pid.idx()] = Some(entry);
            Some(pid)
        } else {
            let pid = PartId::from_idx(self.slab.len())?;
            self.slab.push(Some(entry));
            Some(pid)
        }
    }

    fn free_part_later(&mut self, pid: PartId) {
        self.slab[pid.idx()] = None;
        self.pending_free_parts.push(pid);
    }

    fn flush_free_parts(&mut self) {
        self.free_parts.append(&mut self.pending_free_parts);
    }

    fn remove_with_transitions(&mut self, face: SlotId, transitions: &mut UnitTransitions) {
        let Some(unit) = self.faces.remove(&face) else {
            return;
        };
        for edge in unit.reached_edges {
            if let Some(users) = self.edge_users.get_mut(edge.idx()) {
                let was_nonempty = !users.is_empty();
                users.swap_remove(&face);
                if was_nonempty && users.is_empty() {
                    transitions.edges.push(edge);
                }
            }
        }
        for pid in unit.parts {
            if let Some(part) = self.slab[pid.idx()].as_ref() {
                for &slot in &part.slots {
                    if let Some(parts) = self.reverse.get_mut(slot.idx()) {
                        let was_nonempty = !parts.is_empty();
                        parts.swap_remove(&pid);
                        if was_nonempty && parts.is_empty() {
                            transitions.slots.push(slot);
                        }
                    }
                }
            }
            self.free_part_later(pid);
        }
    }

    fn insert_fresh(&mut self, face: SlotId, unit: BuiltFaceUnit) {
        let mut ignored = UnitTransitions::default();
        self.remove_with_transitions(face, &mut ignored);
        self.flush_free_parts();
        for &edge in &unit.reached_edges {
            if let Some(users) = self.edge_users.get_mut(edge.idx()) {
                users.insert_unique(face);
            }
        }
        let mut parts = Vec::with_capacity(unit.parts.len());
        for built_part in unit.parts {
            let entry = PartEntry {
                face,
                anchor: built_part.anchor,
                slots: built_part.slots,
                attribs: built_part.attribs,
            };
            let Some(pid) = self.alloc_part(entry) else {
                continue;
            };
            if let Some(part) = self.slab[pid.idx()].as_ref() {
                for &slot in &part.slots {
                    self.reverse[slot.idx()].push_unchecked(pid);
                }
            }
            parts.push(pid);
        }
        self.faces.insert(
            face,
            StoredFaceUnit {
                parts,
                context: unit.context,
                context_attribs: unit.context_attribs,
                chain: unit.chain,
                reached_edges: unit.reached_edges,
            },
        );
    }

    fn update_reverse_diff(
        reverse: &mut [SmallList<PartId>],
        pid: PartId,
        old_slots: &[SlotId],
        new_slots: &[SlotId],
        transitions: &mut UnitTransitions,
    ) {
        let mut i = 0_usize;
        let mut j = 0_usize;
        while i < old_slots.len() && j < new_slots.len() {
            let a = old_slots[i];
            let b = new_slots[j];
            match a.cmp(&b) {
                std::cmp::Ordering::Equal => {
                    i += 1;
                    j += 1;
                }
                std::cmp::Ordering::Less => {
                    let list = &mut reverse[a.idx()];
                    list.swap_remove(&pid);
                    if list.is_empty() {
                        transitions.slots.push(a);
                    }
                    i += 1;
                }
                std::cmp::Ordering::Greater => {
                    let list = &mut reverse[b.idx()];
                    if list.is_empty() {
                        transitions.slots.push(b);
                    }
                    list.push_unchecked(pid);
                    j += 1;
                }
            }
        }
        for &a in &old_slots[i..] {
            let list = &mut reverse[a.idx()];
            list.swap_remove(&pid);
            if list.is_empty() {
                transitions.slots.push(a);
            }
        }
        for &b in &new_slots[j..] {
            let list = &mut reverse[b.idx()];
            if list.is_empty() {
                transitions.slots.push(b);
            }
            list.push_unchecked(pid);
        }
    }

    fn update_edge_diff(
        edge_users: &mut [SmallList<SlotId>],
        face: SlotId,
        old_edges: &[SlotId],
        new_edges: &[SlotId],
        transitions: &mut UnitTransitions,
    ) {
        let mut i = 0_usize;
        let mut j = 0_usize;
        while i < old_edges.len() && j < new_edges.len() {
            let a = old_edges[i];
            let b = new_edges[j];
            match a.cmp(&b) {
                std::cmp::Ordering::Equal => {
                    i += 1;
                    j += 1;
                }
                std::cmp::Ordering::Less => {
                    let users = &mut edge_users[a.idx()];
                    users.swap_remove(&face);
                    if users.is_empty() {
                        transitions.edges.push(a);
                    }
                    i += 1;
                }
                std::cmp::Ordering::Greater => {
                    let users = &mut edge_users[b.idx()];
                    if users.is_empty() {
                        transitions.edges.push(b);
                    }
                    users.insert_unique(face);
                    j += 1;
                }
            }
        }
        for &a in &old_edges[i..] {
            let users = &mut edge_users[a.idx()];
            users.swap_remove(&face);
            if users.is_empty() {
                transitions.edges.push(a);
            }
        }
        for &b in &new_edges[j..] {
            let users = &mut edge_users[b.idx()];
            if users.is_empty() {
                transitions.edges.push(b);
            }
            users.insert_unique(face);
        }
    }

    /// Replaces each of `rebuilt` with its unit in `next`, keeping unchanged
    /// units intact and updating surviving `(face, anchor)` parts in place so
    /// existing [`PartId`]s remain valid across the replacement.
    fn replace_with_transitions(
        &mut self,
        rebuilt: &MarkSet<SlotId>,
        mut next: FastMap<SlotId, BuiltFaceUnit>,
        transitions: &mut UnitTransitions,
        dirty_new_anchors: &FastSet<(SlotId, SlotId)>,
        post_dirty_pids: &mut Vec<PartId>,
    ) {
        post_dirty_pids.clear();
        for &face in rebuilt.items() {
            match next.remove(&face) {
                Some(unit)
                    if self
                        .faces
                        .get(&face)
                        .is_some_and(|old| old.matches_built(&unit, &self.slab)) => {}
                Some(unit) => {
                    if let Some(mut old) = self.faces.remove(&face) {
                        Self::update_edge_diff(
                            &mut self.edge_users,
                            face,
                            &old.reached_edges,
                            &unit.reached_edges,
                            transitions,
                        );
                        let mut new_parts = Vec::with_capacity(unit.parts.len());
                        let mut i = 0_usize;
                        let mut j = 0_usize;
                        while i < old.parts.len() && j < unit.parts.len() {
                            let old_pid = old.parts[i];
                            let old_anchor = self.slab[old_pid.idx()]
                                .as_ref()
                                .map_or(SlotId(u32::MAX), |p| p.anchor);
                            let new_anchor = unit.parts[j].anchor;
                            match old_anchor.cmp(&new_anchor) {
                                std::cmp::Ordering::Equal => {
                                    let new_part = &unit.parts[j];
                                    if let Some(entry) = self.slab[old_pid.idx()].as_mut() {
                                        Self::update_reverse_diff(
                                            &mut self.reverse,
                                            old_pid,
                                            &entry.slots,
                                            &new_part.slots,
                                            transitions,
                                        );
                                        entry.slots.clone_from(&new_part.slots);
                                        entry.attribs = new_part.attribs.clone();
                                    }
                                    new_parts.push(old_pid);
                                    i += 1;
                                    j += 1;
                                }
                                std::cmp::Ordering::Less => {
                                    if let Some(entry) = self.slab[old_pid.idx()].as_ref() {
                                        for &s in &entry.slots {
                                            let list = &mut self.reverse[s.idx()];
                                            list.swap_remove(&old_pid);
                                            if list.is_empty() {
                                                transitions.slots.push(s);
                                            }
                                        }
                                    }
                                    self.free_part_later(old_pid);
                                    i += 1;
                                }
                                std::cmp::Ordering::Greater => {
                                    let new_part = &unit.parts[j];
                                    let want_dirty =
                                        dirty_new_anchors.contains(&(face, new_anchor));
                                    let entry = PartEntry {
                                        face,
                                        anchor: new_anchor,
                                        slots: new_part.slots.clone(),
                                        attribs: new_part.attribs.clone(),
                                    };
                                    if let Some(pid) = self.alloc_part(entry) {
                                        for &s in self.slab[pid.idx()]
                                            .as_ref()
                                            .map_or(&[][..], |p| &p.slots)
                                        {
                                            let list = &mut self.reverse[s.idx()];
                                            if list.is_empty() {
                                                transitions.slots.push(s);
                                            }
                                            list.push_unchecked(pid);
                                        }
                                        new_parts.push(pid);
                                        if want_dirty {
                                            post_dirty_pids.push(pid);
                                        }
                                    }
                                    j += 1;
                                }
                            }
                        }
                        for &old_pid in &old.parts[i..] {
                            if let Some(entry) = self.slab[old_pid.idx()].as_ref() {
                                for &s in &entry.slots {
                                    let list = &mut self.reverse[s.idx()];
                                    list.swap_remove(&old_pid);
                                    if list.is_empty() {
                                        transitions.slots.push(s);
                                    }
                                }
                            }
                            self.free_part_later(old_pid);
                        }
                        for new_part in &unit.parts[j..] {
                            let want_dirty = dirty_new_anchors.contains(&(face, new_part.anchor));
                            let entry = PartEntry {
                                face,
                                anchor: new_part.anchor,
                                slots: new_part.slots.clone(),
                                attribs: new_part.attribs.clone(),
                            };
                            if let Some(pid) = self.alloc_part(entry) {
                                for &s in
                                    self.slab[pid.idx()].as_ref().map_or(&[][..], |p| &p.slots)
                                {
                                    let list = &mut self.reverse[s.idx()];
                                    if list.is_empty() {
                                        transitions.slots.push(s);
                                    }
                                    list.push_unchecked(pid);
                                }
                                new_parts.push(pid);
                                if want_dirty {
                                    post_dirty_pids.push(pid);
                                }
                            }
                        }
                        old.parts = new_parts;
                        old.context = unit.context;
                        old.context_attribs = unit.context_attribs;
                        old.chain = unit.chain;
                        old.reached_edges = unit.reached_edges;
                        self.faces.insert(face, old);
                    } else {
                        for &edge in &unit.reached_edges {
                            let users = &mut self.edge_users[edge.idx()];
                            if users.is_empty() {
                                transitions.edges.push(edge);
                            }
                            users.insert_unique(face);
                        }
                        let mut parts = Vec::with_capacity(unit.parts.len());
                        for built_part in unit.parts {
                            let want_dirty = dirty_new_anchors.contains(&(face, built_part.anchor));
                            let entry = PartEntry {
                                face,
                                anchor: built_part.anchor,
                                slots: built_part.slots,
                                attribs: built_part.attribs,
                            };
                            let Some(pid) = self.alloc_part(entry) else {
                                continue;
                            };
                            if let Some(part) = self.slab[pid.idx()].as_ref() {
                                for &s in &part.slots {
                                    let list = &mut self.reverse[s.idx()];
                                    if list.is_empty() {
                                        transitions.slots.push(s);
                                    }
                                    list.push_unchecked(pid);
                                }
                            }
                            parts.push(pid);
                            if want_dirty {
                                post_dirty_pids.push(pid);
                            }
                        }
                        self.faces.insert(
                            face,
                            StoredFaceUnit {
                                parts,
                                context: unit.context,
                                context_attribs: unit.context_attribs,
                                chain: unit.chain,
                                reached_edges: unit.reached_edges,
                            },
                        );
                    }
                }
                None => self.remove_with_transitions(face, transitions),
            }
        }
    }

    #[inline]
    fn part(&self, pid: PartId) -> Option<&PartEntry> {
        self.slab.get(pid.idx()).and_then(Option::as_ref)
    }

    fn touching_into(&self, slots: &MarkSet<SlotId>, out: &mut MarkSet<PartId>) {
        for &slot in slots.items() {
            if let Some(parts) = self.reverse.get(slot.idx()) {
                out.extend(parts.iter());
            }
        }
    }

    fn slots_into(&self, parts: &MarkSet<PartId>, out: &mut MarkSet<SlotId>) {
        out.clear();
        for &pid in parts.items() {
            if let Some(part) = self.part(pid) {
                out.extend(part.slots.iter().copied());
            }
        }
    }

    fn context_into(
        &self,
        parts: &MarkSet<PartId>,
        seen_faces: &mut MarkSet<SlotId>,
        out: &mut MarkSet<SlotId>,
    ) {
        seen_faces.clear();
        for &pid in parts.items() {
            let Some(part) = self.part(pid) else {
                continue;
            };
            if seen_faces.insert(part.face) {
                if let Some(unit) = self.faces.get(&part.face) {
                    out.extend(unit.context.iter().copied());
                }
            }
        }
    }

    fn neighbours_into(&self, parts: &MarkSet<PartId>, out: &mut MarkSet<PartId>) {
        for &pid in parts.items() {
            let Some(part) = self.part(pid) else {
                continue;
            };
            for &slot in &part.slots {
                if let Some(users) = self.reverse.get(slot.idx()) {
                    out.extend(users.iter());
                }
            }
        }
    }

    /// Another face's walk that reaches a split face's loop competes for it,
    /// and reaching such a loop records its owner face.
    fn tangled(&self, parts: &MarkSet<PartId>, seen_faces: &mut MarkSet<SlotId>) -> bool {
        seen_faces.clear();
        for &pid in parts.items() {
            let Some(part) = self.part(pid) else {
                continue;
            };
            if !seen_faces.insert(part.face) {
                continue;
            }
            if self
                .faces
                .get(&part.face)
                .is_some_and(|unit| !unit.chain.is_empty())
                && self.reverse.get(part.face.idx()).is_some_and(|users| {
                    users
                        .iter()
                        .any(|user_pid| self.part(user_pid).is_some_and(|p| p.face != part.face))
                })
            {
                return true;
            }
        }
        false
    }
}

fn is_container_or_wire(record: &Record) -> bool {
    matches!(
        record.head(),
        "body" | "lump" | "region" | "shell" | "subshell" | "wire"
    )
}

/// Live indexes contain borrowed archive records. Only changed slots update them.
struct Live<'a> {
    records: Vec<Option<&'a Record>>,
    revisions: Vec<i64>,
    count: usize,
    kinds: FastMap<&'a str, CompactSet>,
    attributes: FastMap<SlotId, SmallList<SlotId>>,
    has_attribute: Vec<u64>,
    incoming: Vec<SmallList<SlotId>>,
    containers_and_wires: CompactSet,
    ref0_owners: FastMap<SlotId, SmallList<SlotId>>,
    non_attrib_ref0_targets: CompactSet,
    subtype_references: FastMap<SlotId, std::sync::Arc<[Option<usize>]>>,
    def_users: FastMap<usize, FastSet<SlotId>>,
    none_ref_slots: FastSet<SlotId>,
    max_def_user_idx: usize,
    seen_refs: Vec<SlotId>,
}

impl<'a> Live<'a> {
    fn new(slot_cap: usize) -> Self {
        let mut records = Vec::new();
        records.resize(slot_cap, None);
        let revisions = std::iter::repeat_n(0_i64, slot_cap).collect();
        let mut incoming = Vec::new();
        incoming.resize_with(slot_cap, SmallList::default);
        let has_attribute = std::iter::repeat_n(0_u64, slot_cap.div_ceil(64)).collect();
        Self {
            records,
            revisions,
            count: 0,
            kinds: FastMap::default(),
            attributes: FastMap::default(),
            has_attribute,
            incoming,
            containers_and_wires: CompactSet::default(),
            ref0_owners: FastMap::default(),
            non_attrib_ref0_targets: CompactSet::default(),
            subtype_references: FastMap::default(),
            def_users: FastMap::default(),
            none_ref_slots: FastSet::default(),
            max_def_user_idx: 0,
            seen_refs: Vec::with_capacity(16),
        }
    }

    #[inline]
    fn ensure_cap(&mut self, slot_cap: usize) {
        if self.records.len() < slot_cap {
            self.records.resize(slot_cap, None);
            self.revisions.resize(slot_cap, 0_i64);
            self.incoming.resize_with(slot_cap, SmallList::default);
            let words = slot_cap.div_ceil(64);
            if self.has_attribute.len() < words {
                self.has_attribute.resize(words, 0_u64);
            }
        }
    }

    #[inline]
    fn len(&self) -> usize {
        self.count
    }

    #[inline]
    fn table_get(&self, id: SlotId) -> Option<&'a Record> {
        self.records.get(id.idx()).copied().flatten()
    }

    #[inline]
    fn revision(&self, id: SlotId) -> i64 {
        self.revisions.get(id.idx()).copied().unwrap_or(0)
    }

    #[inline]
    fn contains(&self, id: SlotId) -> bool {
        self.records.get(id.idx()).is_some_and(Option::is_some)
    }

    #[inline]
    fn restamp(&mut self, id: SlotId, revision: i64, record: &'a Record) -> Option<()> {
        let slot = self.records.get_mut(id.idx())?.as_mut()?;
        *slot = record;
        if let Some(rev_slot) = self.revisions.get_mut(id.idx()) {
            *rev_slot = revision;
        }
        Some(())
    }

    #[inline]
    fn set_has_attribute(&mut self, id: SlotId, present: bool) {
        let idx = id.idx();
        let word = idx >> 6;
        let mask = 1_u64 << (idx & 63);
        if word >= self.has_attribute.len() {
            self.has_attribute.resize(word + 1, 0_u64);
        }
        if present {
            self.has_attribute[word] |= mask;
        } else {
            self.has_attribute[word] &= !mask;
        }
    }

    #[inline]
    fn attr_iter(&self, id: SlotId) -> SmallListIterRef<'_, SlotId> {
        let idx = id.idx();
        let word = idx >> 6;
        let has = self
            .has_attribute
            .get(word)
            .is_some_and(|bits| (bits & (1_u64 << (idx & 63))) != 0);
        if has {
            SmallListIterRef(self.attributes.get(&id).map(SmallList::iter))
        } else {
            SmallListIterRef(None)
        }
    }

    fn remove(&mut self, id: SlotId, interner: &SlotInterner) {
        let Some(record) = self.records.get_mut(id.idx()).and_then(Option::take) else {
            return;
        };
        self.count -= 1;
        if let Some(slots) = self.kinds.get_mut(record.head()) {
            slots.remove(id);
        }
        if is_container_or_wire(record) {
            self.containers_and_wires.remove(id);
        }
        self.non_attrib_ref0_targets.remove(id);
        if record.name.ends_with("-attrib") {
            if let Some(owner) = attribute_owner(record).and_then(|slot| interner.get(slot)) {
                if let Some(slots) = self.attributes.get_mut(&owner) {
                    slots.swap_remove(&id);
                    if slots.is_empty() {
                        self.attributes.remove(&owner);
                        self.set_has_attribute(owner, false);
                    }
                }
            }
        }
        if record.tokens.has_ref() {
            for token in record.tokens.iter() {
                if let Token::Ref(reference) = token {
                    if *reference >= 0 {
                        if let Some(target) = interner.get(*reference) {
                            self.incoming[target.idx()].swap_remove(&id);
                        }
                    }
                }
            }
        }
        if let Some(target) = record.ref_at(0).and_then(|slot| interner.get(slot)) {
            if let Some(owners) = self.ref0_owners.get_mut(&target) {
                owners.swap_remove(&id);
                if owners.is_empty() {
                    self.ref0_owners.remove(&target);
                    self.non_attrib_ref0_targets.remove(target);
                }
            }
        }
        if let Some(references) = self.subtype_references.remove(&id) {
            for &r in &*references {
                match r {
                    Some(idx) => {
                        if let Some(users) = self.def_users.get_mut(&idx) {
                            users.remove(&id);
                            if users.is_empty() {
                                self.def_users.remove(&idx);
                            }
                        }
                    }
                    None => {
                        self.none_ref_slots.remove(&id);
                    }
                }
            }
        }
    }

    fn insert(
        &mut self,
        id: SlotId,
        revision: i64,
        record: &'a Record,
        references: std::sync::Arc<[Option<usize>]>,
        interner: &mut SlotInterner,
    ) -> Option<()> {
        self.seen_refs.clear();
        if record.tokens.has_ref() {
            for token in record.tokens.iter() {
                if let Token::Ref(reference) = token {
                    if *reference >= 0 {
                        let target = interner.intern(*reference)?;
                        if !self.seen_refs.contains(&target) {
                            self.seen_refs.push(target);
                        }
                    }
                }
            }
        }
        let attr_owner = if record.name.ends_with("-attrib") {
            match attribute_owner(record) {
                Some(slot) => Some(interner.intern(slot)?),
                None => None,
            }
        } else {
            None
        };
        let ref0_target = match record.ref_at(0) {
            Some(slot) => Some(interner.intern(slot)?),
            None => None,
        };
        self.ensure_cap(interner.len());
        self.records[id.idx()] = Some(record);
        self.revisions[id.idx()] = revision;
        self.count += 1;
        self.kinds.entry(record.head()).or_default().insert(id);
        if is_container_or_wire(record) {
            self.containers_and_wires.insert(id);
        }
        if let Some(owner) = attr_owner {
            if self.attributes.entry(owner).or_default().insert_unique(id) {
                self.set_has_attribute(owner, true);
            }
        }
        for &target in &self.seen_refs {
            self.incoming[target.idx()].push_unchecked(id);
        }
        if !record.name.ends_with("-attrib") && self.ref0_owners.contains_key(&id) {
            self.non_attrib_ref0_targets.insert(id);
        }
        if let Some(target) = ref0_target {
            self.ref0_owners
                .entry(target)
                .or_default()
                .push_unchecked(id);
            if self
                .table_get(target)
                .is_some_and(|r| !r.name.ends_with("-attrib"))
            {
                self.non_attrib_ref0_targets.insert(target);
            }
        }
        if !references.is_empty() {
            for &r in &*references {
                match r {
                    Some(idx) => {
                        self.def_users.entry(idx).or_default().insert(id);
                        self.max_def_user_idx = self.max_def_user_idx.max(idx);
                    }
                    None => {
                        self.none_ref_slots.insert(id);
                    }
                }
            }
            self.subtype_references.insert(id, references);
        }
        Some(())
    }

    fn kind(&self, kind: &str) -> &[SlotId] {
        self.kinds.get(kind).map_or(&[], CompactSet::items)
    }

    fn valid_changes(&self, changed: &[SlotId], interner: &SlotInterner) -> bool {
        changed.iter().all(|&id| match self.table_get(id) {
            Some(record) => {
                if !record.tokens.has_ref() {
                    return true;
                }
                record.tokens.iter().all(|token| {
                    !matches!(token, Token::Ref(reference) if *reference >= 0 && interner.get(*reference).is_none_or(|target| !self.contains(target)))
                })
            }
            None => self.incoming.get(id.idx()).is_none_or(SmallList::is_empty),
        })
    }
}

struct SmallListIterRef<'a, T>(Option<dense::SmallListIter<'a, T>>);

impl<T: Copy> Iterator for SmallListIterRef<'_, T> {
    type Item = T;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        self.0.as_mut()?.next()
    }
}

#[derive(Default)]
struct FaceUnitScratch {
    unit: MarkSet<SlotId>,
    loop_guard: MarkSet<SlotId>,
    inner_guard: MarkSet<SlotId>,
    reached_edges: MarkSet<SlotId>,
    carriers: Vec<SlotId>,
    pending: Vec<SlotId>,
    chain: Vec<SlotId>,
    carrier_refs: FastMap<(SlotId, i64), SmallList<i64>>,
}

impl FaceUnitScratch {
    fn with_capacity(cap: usize) -> Self {
        Self {
            unit: MarkSet::with_capacity(cap),
            loop_guard: MarkSet::with_capacity(cap),
            inner_guard: MarkSet::with_capacity(cap),
            reached_edges: MarkSet::with_capacity(cap),
            carriers: Vec::with_capacity(32),
            pending: Vec::with_capacity(32),
            chain: Vec::with_capacity(8),
            carrier_refs: FastMap::default(),
        }
    }
}

fn finalize_part(anchor: SlotId, unit: &MarkSet<SlotId>, live: &Live<'_>) -> BuiltPart {
    let mut slots: Vec<SlotId> = unit.items().to_vec();
    slots.sort_unstable();
    let mut attribs = SmallList::Empty;
    for &id in &slots {
        if live
            .table_get(id)
            .is_some_and(|record| record.name.ends_with("-attrib"))
        {
            attribs.push_unchecked(id);
        }
    }
    BuiltPart {
        anchor,
        slots,
        attribs,
    }
}

/// Mirror the History walk and emit rules. Dependencies include dangling slots.
fn face_unit(
    live: &Live<'_>,
    interner: &SlotInterner,
    face: SlotId,
    scratch: &mut FaceUnitScratch,
) -> BuiltFaceUnit {
    scratch.unit.clear();
    scratch.reached_edges.clear();
    scratch.carriers.clear();
    scratch.unit.insert(face);
    let Some(record) = live.table_get(face) else {
        let part = finalize_part(face, &scratch.unit, live);
        return BuiltFaceUnit::whole(face, part.slots, part.attribs, Vec::new());
    };
    let mut walking = record.ref_at(5).is_some()
        && record
            .ref_at(7)
            .and_then(|surface| interner.get(surface))
            .is_some_and(|surface| live.contains(surface));
    if walking
        && owned_chain(
            live,
            interner,
            face,
            record,
            &mut scratch.inner_guard,
            &mut scratch.chain,
        )
        && scratch.chain.len() > 1
    {
        return split_face_unit(live, interner, face, record, scratch);
    }
    // keep_faces_and_carriers reads the surface and tests the shell reference.
    // Keeping a superset also tracks children of currently omitted faces.
    if let Some(surface) = record.ref_at(7).and_then(|s| interner.get(s)) {
        scratch.carriers.push(surface);
    }
    let mut loops = record.ref_at(4).and_then(|s| interner.get(s));
    scratch.loop_guard.clear();
    while let Some(slot) = loops {
        scratch.unit.insert(slot);
        if !scratch.loop_guard.insert(slot) {
            break;
        }
        let Some(lp) = live.table_get(slot) else {
            break;
        };
        // loop_chain follows next even after a wrong-kind loop. Track that tail.
        loops = lp.ref_at(3).and_then(|s| interner.get(s));
        if lp.head() != "loop" {
            walking = false;
            continue;
        }
        // emit_loops reads its owner face's kept status.
        if let Some(owner) = lp.ref_at(5).and_then(|s| interner.get(s)) {
            scratch.unit.insert(owner);
        }
        ring_unit(live, interner, lp, walking, scratch);
    }
    close_carriers(
        live,
        interner,
        &mut scratch.unit,
        &mut scratch.inner_guard,
        &mut scratch.carriers,
        &mut scratch.carrier_refs,
    );
    close_attributes(
        live,
        interner,
        &mut scratch.unit,
        &mut scratch.inner_guard,
        &mut scratch.pending,
    );
    let part = finalize_part(face, &scratch.unit, live);
    let mut reached_edges = scratch.reached_edges.items().to_vec();
    reached_edges.sort_unstable();
    BuiltFaceUnit::whole(face, part.slots, part.attribs, reached_edges)
}

/// The units of the `faces` that are live face records, built on worker
/// threads when there are many.
fn face_units(
    live: &Live<'_>,
    interner: &SlotInterner,
    faces: &MarkSet<SlotId>,
    serial_scratch: &mut FaceUnitScratch,
) -> FastMap<SlotId, BuiltFaceUnit> {
    let faces: Vec<SlotId> = faces
        .items()
        .iter()
        .copied()
        .filter(|&face| {
            live.table_get(face)
                .is_some_and(|record| record.head() == "face")
        })
        .collect();
    face_units_slice(live, interner, &faces, serial_scratch)
}

fn face_units_slice(
    live: &Live<'_>,
    interner: &SlotInterner,
    faces: &[SlotId],
    serial_scratch: &mut FaceUnitScratch,
) -> FastMap<SlotId, BuiltFaceUnit> {
    const CHUNK_SIZE: usize = 256;
    if faces.len() < 512 {
        let mut out = FastMap::with_capacity_and_hasher(faces.len(), FastBuildHasher::default());
        for &face in faces {
            out.insert(face, face_unit(live, interner, face, serial_scratch));
        }
        return out;
    }
    let slot_cap = interner.len();
    let chunks: Vec<&[SlotId]> = faces.chunks(CHUNK_SIZE).collect();
    let pool = std::sync::Mutex::new(Vec::<FaceUnitScratch>::new());
    let built = cadmpeg_core::parallelism::Schedule::default().ordered(
        chunks.len(),
        |ci| {
            let chunk = chunks[ci];
            let mut local = Vec::with_capacity(chunk.len());
            for &face in chunk {
                local.push((face, face_unit(live, interner, face, serial_scratch)));
            }
            local
        },
        || Some(&pool),
        |pool, ci| {
            let chunk = chunks[ci];
            let mut scratch = pool
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .pop()
                .unwrap_or_else(|| FaceUnitScratch::with_capacity(slot_cap));
            let mut local = Vec::with_capacity(chunk.len());
            for &face in chunk {
                local.push((face, face_unit(live, interner, face, &mut scratch)));
            }
            pool.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(scratch);
            local
        },
    );
    built
        .serial
        .into_iter()
        .chain(built.parallel)
        .flatten()
        .collect()
}

/// The loop chain of a face when every link is a distinct loop owned by the
/// face and the chain ends with a null reference.
fn owned_chain(
    live: &Live<'_>,
    interner: &SlotInterner,
    face: SlotId,
    record: &Record,
    seen: &mut MarkSet<SlotId>,
    chain: &mut Vec<SlotId>,
) -> bool {
    chain.clear();
    seen.clear();
    let face_slot = interner.slot(face);
    let mut next = record.ref_at(4);
    while let Some(slot) = next {
        let Some(id) = interner.get(slot) else {
            return false;
        };
        let Some(lp) = live
            .table_get(id)
            .filter(|lp| lp.head() == "loop" && lp.ref_at(5) == Some(face_slot))
        else {
            return false;
        };
        if !seen.insert(id) {
            return false;
        }
        chain.push(id);
        next = lp.ref_at(3);
    }
    true
}

fn split_face_unit(
    live: &Live<'_>,
    interner: &SlotInterner,
    face: SlotId,
    record: &Record,
    scratch: &mut FaceUnitScratch,
) -> BuiltFaceUnit {
    let chain = std::mem::take(&mut scratch.chain);
    scratch.unit.clear();
    scratch.unit.insert(face);
    scratch.carriers.clear();
    if let Some(surface) = record.ref_at(7).and_then(|s| interner.get(s)) {
        scratch.carriers.push(surface);
    }
    close_carriers(
        live,
        interner,
        &mut scratch.unit,
        &mut scratch.inner_guard,
        &mut scratch.carriers,
        &mut scratch.carrier_refs,
    );
    let mut context: Vec<SlotId> = Vec::with_capacity(scratch.unit.len() + chain.len());
    context.extend_from_slice(scratch.unit.items());
    context.extend_from_slice(&chain);
    context.sort_unstable();
    context.dedup();
    let mut context_attribs = SmallList::Empty;
    for &id in &context {
        if live
            .table_get(id)
            .is_some_and(|r| r.name.ends_with("-attrib"))
        {
            context_attribs.push_unchecked(id);
        }
    }
    close_attributes(
        live,
        interner,
        &mut scratch.unit,
        &mut scratch.inner_guard,
        &mut scratch.pending,
    );
    let mut parts = Vec::with_capacity(1 + chain.len());
    parts.push(finalize_part(face, &scratch.unit, live));
    scratch.reached_edges.clear();
    for &slot in &chain {
        scratch.unit.clear();
        scratch.unit.insert(slot);
        scratch.carriers.clear();
        if let Some(lp) = live.table_get(slot) {
            ring_unit(live, interner, lp, true, scratch);
        }
        close_carriers(
            live,
            interner,
            &mut scratch.unit,
            &mut scratch.inner_guard,
            &mut scratch.carriers,
            &mut scratch.carrier_refs,
        );
        close_attributes(
            live,
            interner,
            &mut scratch.unit,
            &mut scratch.inner_guard,
            &mut scratch.pending,
        );
        parts.push(finalize_part(slot, &scratch.unit, live));
    }
    parts.sort_unstable_by_key(|p| p.anchor);
    let mut reached_edges = scratch.reached_edges.items().to_vec();
    reached_edges.sort_unstable();
    BuiltFaceUnit {
        parts,
        context,
        context_attribs,
        chain,
        reached_edges,
    }
}

fn ring_unit(
    live: &Live<'_>,
    interner: &SlotInterner,
    lp: &Record,
    walking: bool,
    scratch: &mut FaceUnitScratch,
) {
    let unit = &mut scratch.unit;
    let guard = &mut scratch.inner_guard;
    let carriers = &mut scratch.carriers;
    let reached_edges = &mut scratch.reached_edges;
    let mut coedges = lp.ref_at(4).and_then(|s| interner.get(s));
    guard.clear();
    while let Some(ci) = coedges {
        unit.insert(ci);
        if !guard.insert(ci) {
            break;
        }
        let Some(ce) = live.table_get(ci) else { break };
        if !matches!(ce.head(), "coedge" | "tcoedge") {
            break;
        }
        // emit_coedges tests next, previous, partner, edge and owner loop.
        for field in [3, 4, 5, 6, 8] {
            if let Some(id) = ce.ref_at(field).and_then(|s| interner.get(s)) {
                unit.insert(id);
            }
        }
        coedges = ce.ref_at(3).and_then(|s| interner.get(s));
        // History pcurves are placeholders, but retain their carrier refs too.
        let pcurve_field = if matches!(ce.chunk(9), Some(Token::Long(_))) {
            10
        } else {
            9
        };
        if let Some(id) = ce.ref_at(pcurve_field).and_then(|s| interner.get(s)) {
            carriers.push(id);
        }
        if let Some((ei, edge)) = ce
            .ref_at(6)
            .and_then(|s| interner.get(s))
            .and_then(|id| live.table_get(id).map(|rec| (id, rec)))
        {
            if matches!(edge.head(), "edge" | "tedge") {
                if walking {
                    reached_edges.insert(ei);
                }
                // emit_edges and emit_vertices read both endpoints and points.
                for field in [3, 5] {
                    if let Some(vi) = edge.ref_at(field).and_then(|s| interner.get(s)) {
                        unit.insert(vi);
                        if let Some(vertex) = live.table_get(vi) {
                            if matches!(vertex.head(), "vertex" | "tvertex") {
                                let point_field = if matches!(vertex.chunk(4), Some(Token::Long(_)))
                                {
                                    5
                                } else {
                                    4
                                };
                                if let Some(pi) =
                                    vertex.ref_at(point_field).and_then(|s| interner.get(s))
                                {
                                    unit.insert(pi);
                                }
                            }
                        }
                    }
                }
                if let Some(curve) = edge.ref_at(8).and_then(|s| interner.get(s)) {
                    carriers.push(curve);
                }
            }
        }
    }
}

/// Carrier decoders may read referenced records. Never follow topology owners
/// from here. A carrier that names topology makes that step unsupported.
fn close_carriers(
    live: &Live<'_>,
    interner: &SlotInterner,
    unit: &mut MarkSet<SlotId>,
    visited: &mut MarkSet<SlotId>,
    carriers: &mut Vec<SlotId>,
    carrier_refs: &mut FastMap<(SlotId, i64), SmallList<i64>>,
) {
    visited.clear();
    while let Some(slot) = carriers.pop() {
        unit.insert(slot);
        if !visited.insert(slot) {
            continue;
        }
        if let Some(record) = live.table_get(slot) {
            if !is_topology(record) && record.tokens.has_ref() {
                let rev = live.revision(slot);
                if let Some(cached) = carrier_refs.get(&(slot, rev)) {
                    for r in cached.iter() {
                        if let Some(id) = interner.get(r) {
                            carriers.push(id);
                        }
                    }
                } else {
                    let mut extracted = SmallList::Empty;
                    for token in record.tokens.iter() {
                        if let Token::Ref(r) = token {
                            if *r >= 0 {
                                extracted.push_unchecked(*r);
                                if let Some(id) = interner.get(*r) {
                                    carriers.push(id);
                                }
                            }
                        }
                    }
                    carrier_refs.insert((slot, rev), extracted);
                }
            }
        }
    }
}

/// `emit_attributes` follows `ref_at(0)` and `attribute_next`, then scans
/// attributes whose owner chain reaches an emitted entity. The owner index
/// reverses it.
fn close_attributes(
    live: &Live<'_>,
    interner: &SlotInterner,
    unit: &mut MarkSet<SlotId>,
    attributes: &mut MarkSet<SlotId>,
    pending: &mut Vec<SlotId>,
) {
    // Every seed is already in the unit and is visited once. Only the
    // subsequent attribute walk needs a cycle guard.
    pending.clear();
    for &id in unit.items() {
        if let Some(attr) = live
            .table_get(id)
            .and_then(|record| record.ref_at(0))
            .and_then(|s| interner.get(s))
        {
            pending.push(attr);
        }
        pending.extend(live.attr_iter(id));
    }
    attributes.clear();
    while let Some(slot) = pending.pop() {
        if attributes.insert(slot) {
            unit.insert(slot);
            if let Some(next) = live
                .table_get(slot)
                .and_then(attribute_next)
                .and_then(|s| interner.get(s))
            {
                pending.push(next);
            }
            pending.extend(live.attr_iter(slot));
        }
    }
}

/// The point of a vertex: field 5 after an integer at field 4, else field 4.
fn vertex_point(vertex: &Record) -> Option<i64> {
    let field = if matches!(vertex.chunk(4), Some(Token::Long(_))) {
        5
    } else {
        4
    };
    vertex.ref_at(field)
}

fn is_topology(record: &Record) -> bool {
    matches!(
        record.head(),
        "body"
            | "lump"
            | "region"
            | "shell"
            | "subshell"
            | "face"
            | "loop"
            | "coedge"
            | "tcoedge"
            | "edge"
            | "tedge"
            | "vertex"
            | "tvertex"
            | "wire"
    )
}

// The container walk reads the next face, owner and surface, skipping loops and attributes.
fn face_container_links(face: &Record) -> [Option<i64>; 3] {
    [3, 5, 7].map(|field| face.ref_at(field))
}

#[derive(PartialEq, Eq)]
struct ContainerUnit {
    slots: Vec<SlotId>,
    shells: SmallList<SlotId>,
    saved_edges: SmallList<SlotId>,
    fast_eligible: bool,
    row_slots: Vec<SlotId>,
    kept_faces: Vec<i64>,
}

fn build_container_units(
    live: &Live<'_>,
    interner: &SlotInterner,
    bodies: &[SlotId],
    saved_limit: Option<i64>,
    unit_scratch: &mut MarkSet<SlotId>,
    pending_scratch: &mut Vec<SlotId>,
) -> Vec<Option<ContainerUnit>> {
    if bodies.len() >= 16 && cadmpeg_core::parallelism::available_helpers() >= 1 {
        let slot_cap = interner.len();
        let pool = std::sync::Mutex::new(Vec::<(MarkSet<SlotId>, Vec<SlotId>)>::new());
        let built = cadmpeg_core::parallelism::Schedule::default().ordered(
            bodies.len(),
            |at| {
                let body = bodies[at];
                if live
                    .table_get(body)
                    .is_none_or(|record| record.head() != "body")
                {
                    return None;
                }
                Some(container_unit(
                    live,
                    interner,
                    body,
                    saved_limit,
                    unit_scratch,
                    pending_scratch,
                ))
            },
            || Some(&pool),
            |pool, at| {
                let body = bodies[at];
                if live
                    .table_get(body)
                    .is_none_or(|record| record.head() != "body")
                {
                    return None;
                }
                let (mut unit, mut pending) = pool
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .pop()
                    .unwrap_or_else(|| (MarkSet::with_capacity(slot_cap), Vec::new()));
                let res = Some(container_unit(
                    live,
                    interner,
                    body,
                    saved_limit,
                    &mut unit,
                    &mut pending,
                ));
                pool.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push((unit, pending));
                res
            },
        );
        built.serial.into_iter().chain(built.parallel).collect()
    } else {
        bodies
            .iter()
            .map(|&body| {
                if live
                    .table_get(body)
                    .is_none_or(|record| record.head() != "body")
                {
                    return None;
                }
                Some(container_unit(
                    live,
                    interner,
                    body,
                    saved_limit,
                    unit_scratch,
                    pending_scratch,
                ))
            })
            .collect()
    }
}

/// Container closure follows complete chains, but does not enter face loops.
fn container_unit(
    live: &Live<'_>,
    interner: &SlotInterner,
    body: SlotId,
    saved_limit: Option<i64>,
    unit: &mut MarkSet<SlotId>,
    pending: &mut Vec<SlotId>,
) -> ContainerUnit {
    unit.clear();
    pending.clear();
    pending.push(body);
    while let Some(id) = pending.pop() {
        if !unit.insert(id) {
            continue;
        }
        let Some(record) = live.table_get(id) else {
            continue;
        };
        let slot_i64 = interner.slot(id);
        for child_id in live.incoming[id.idx()].iter() {
            let Some(child) = live.table_get(child_id) else {
                continue;
            };
            let matches_owner = match (record.head(), child.head()) {
                ("body", "lump" | "region") => child.ref_at(5) == Some(slot_i64),
                ("lump" | "region", "shell") => child.ref_at(7) == Some(slot_i64),
                ("shell" | "subshell", "subshell") => child.ref_at(3) == Some(slot_i64),
                _ => false,
            };
            if matches_owner {
                pending.push(child_id);
            }
        }
        if record.head() == "face" {
            for field in face_container_links(record).into_iter().flatten() {
                if let Some(child_id) = interner.get(field) {
                    pending.push(child_id);
                }
            }
        } else {
            // Includes region/shell chains, subshell ancestors, wires, their
            // coedge rings, endpoints, carriers, transforms and attribute chains.
            for token in record.tokens.iter() {
                if let Token::Ref(r) = token {
                    if *r >= 0 {
                        if let Some(child_id) = interner.get(*r) {
                            pending.push(child_id);
                        }
                    }
                }
            }
        }
    }
    let mut slots: Vec<SlotId> = unit.items().to_vec();
    slots.sort_unstable();
    let mut shells = SmallList::Empty;
    let mut saved_edges = SmallList::Empty;
    let mut fast_eligible = true;
    let mut row_slots = Vec::new();
    let mut kept_faces = Vec::new();
    for &id in &slots {
        let Some(record) = live.table_get(id) else {
            continue;
        };
        let head = record.head();
        if head == "shell" {
            shells.push_unchecked(id);
        }
        if matches!(head, "edge" | "tedge")
            && saved_limit.is_some_and(|limit| (1..limit).contains(&interner.slot(id)))
        {
            saved_edges.push_unchecked(id);
        }
        if fast_eligible {
            let bad_head = matches!(
                head,
                "wire" | "loop" | "coedge" | "tcoedge" | "edge" | "tedge" | "vertex" | "tvertex"
            );
            let bad_next_face = head == "face"
                && record
                    .ref_at(3)
                    .and_then(|next| interner.get(next))
                    .and_then(|next| live.table_get(next))
                    .is_some_and(|next| next.head() != "face");
            let bad_attr = record
                .ref_at(0)
                .and_then(|attr| interner.get(attr))
                .and_then(|attr| live.table_get(attr))
                .is_some_and(|attr| !attr.name.ends_with("-attrib"));
            if bad_head || bad_next_face || bad_attr {
                fast_eligible = false;
            }
        }
        if matches!(
            head,
            "body" | "lump" | "region" | "shell" | "subshell" | "face"
        ) || record.name.ends_with("-attrib")
        {
            row_slots.push(id);
            if head == "face"
                && record.ref_at(5).is_some()
                && record
                    .ref_at(7)
                    .and_then(|surface| interner.get(surface))
                    .is_some_and(|surface| live.contains(surface))
            {
                if let Ok(face_idx) = i64::try_from(record.index) {
                    kept_faces.push(face_idx);
                }
            }
        }
    }
    ContainerUnit {
        slots,
        shells,
        saved_edges,
        fast_eligible,
        row_slots,
        kept_faces,
    }
}

fn container_rows_precollected(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    records: &[&Record],
    kept_faces: &[i64],
    bytes: &[u8],
) -> Result<Option<AsmHistoricalTopology>, cadmpeg_core::CodecError> {
    use cadmpeg_asm::brep::{
        emit::{emit_attributes, emit_containers, ContainerInputs},
        AsmBrep, Reachable, WireShellTopology,
    };
    let by_index: HashMap<_, _, cadmpeg_ir::index::FastBuildHasher> = records
        .iter()
        .copied()
        .filter_map(|record| {
            i64::try_from(record.index)
                .ok()
                .map(|index| (index, record))
        })
        .collect();
    let mut reach = Reachable::default();
    reach.faces = kept_faces.iter().copied().collect();
    let mut out = AsmBrep::default();
    emit_containers(
        ctx,
        &mut out,
        &ContainerInputs {
            records,
            shell_bytes: Some(bytes),
            by_index: &by_index,
            reach: &reach,
            wire: &WireShellTopology::default(),
            stream: "",
            format: crate::ids::ID_FORMAT,
        },
    )?;
    emit_attributes(&mut out, records, &by_index, &reach, crate::ids::ID_FORMAT)?;
    Ok(historical_topology(&out)?.filter(IndexedTopology::ordered))
}

fn decode_record_refs(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    records: &[&Record],
    bytes: &[u8],
    header: Option<&cadmpeg_asm::kernel_header::KernelHeader>,
    subtypes: &cadmpeg_asm::nurbs::toks::SubtypeTable,
) -> Result<Option<AsmHistoricalTopology>, cadmpeg_core::CodecError> {
    let result = crate::brep::decode_history_with_subtypes(ctx, records, bytes, header, subtypes);
    let decoded = match result {
        Ok(decoded) => decoded,
        Err(error @ cadmpeg_core::CodecError::ResourceLimit(_)) => return Err(error),
        Err(_) => return Ok(None),
    };
    Ok(historical_topology_with_tags(&decoded)?.filter(IndexedTopology::ordered))
}

enum ParallelContainerPlan<'a> {
    None,
    Fast {
        records: Vec<&'a Record>,
        kept_faces: Vec<i64>,
    },
    Complex {
        records: Vec<&'a Record>,
    },
}

enum ParallelStepPlan<'a> {
    Initial {
        ordinal: usize,
        records: Vec<&'a Record>,
    },
    ReplaceFull {
        ordinal: usize,
        newer_ordinal: usize,
        changed: Slots,
        reason: &'static str,
        records: Vec<&'a Record>,
        diff: Vec<(i64, Option<i64>)>,
    },
    Incremental {
        ordinal: usize,
        newer_ordinal: usize,
        changed: Slots,
        restamped: Vec<i64>,
        input_records: Vec<&'a Record>,
        container: ParallelContainerPlan<'a>,
        ordered_keys: Vec<i64>,
        ordered_container_keys: Vec<i64>,
        diff: Vec<(i64, Option<i64>)>,
    },
}

impl ParallelStepPlan<'_> {
    fn work_cost(&self) -> usize {
        match self {
            Self::Initial { records, .. } | Self::ReplaceFull { records, .. } => {
                work_units(records.len())
            }
            Self::Incremental {
                input_records,
                container,
                ..
            } => {
                let base = work_units(input_records.len());
                let extra = match container {
                    ParallelContainerPlan::Complex { records } => work_units(records.len()),
                    ParallelContainerPlan::None | ParallelContainerPlan::Fast { .. } => 0,
                };
                base + extra
            }
        }
    }

    fn decoded_record_count(&self) -> usize {
        match self {
            Self::Initial { records, .. } | Self::ReplaceFull { records, .. } => records.len(),
            Self::Incremental {
                input_records,
                container,
                ..
            } => {
                let extra = match container {
                    ParallelContainerPlan::Complex { records } => records.len(),
                    ParallelContainerPlan::None | ParallelContainerPlan::Fast { .. } => 0,
                };
                input_records.len() + extra
            }
        }
    }
}

enum ParallelStepOutput {
    Full(Box<AsmHistoricalTopology>),
    Incremental {
        part: Box<AsmHistoricalTopology>,
        container_part: Option<Box<AsmHistoricalTopology>>,
    },
}

struct TransitionJob {
    newer_ordinal: usize,
    older_state_id: i64,
    topology: AsmHistoricalTopology,
    newer_state_id: i64,
    prior: AsmHistoricalTopology,
    changed: Slots,
}

impl SlotVersions for cadmpeg_asm::history::SlotVersions {
    #[inline]
    fn revision_of(&self, slot: i64) -> Option<i64> {
        self.get(slot)
    }
}

/// A slot may refer to an unchanged vertex outside the projected topology.
/// Keep its revision at each edit, in walk order, for independent comparisons.
struct StepVersions<'a> {
    initial: &'a cadmpeg_asm::history::SlotVersions,
    edits: &'a FastMap<i64, Vec<(usize, Option<i64>)>>,
    step: usize,
}

impl SlotVersions for StepVersions<'_> {
    fn revision_of(&self, slot: i64) -> Option<i64> {
        if let Some(edits) = self.edits.get(&slot) {
            let end = edits.partition_point(|(step, _)| *step < self.step);
            if let Some((_, revision)) = edits[..end].last() {
                return *revision;
            }
        }
        self.initial.get(slot)
    }
}

struct ParallelBindEnv<'a> {
    archive: &'a HistoricalRecordArchive,
    active_count: i64,
    archived_ids: &'a [i64],
    source_subtypes: &'a cadmpeg_asm::nurbs::toks::SubtypeTable,
    header: Option<&'a cadmpeg_asm::kernel_header::KernelHeader>,
    saved_limit: Option<i64>,
    bytes: &'a [u8],
    work: &'a WorkBudget,
    workers: usize,
    started: Instant,
}

/// The decode plans of a history's steps, measured against the work left.
enum Planned<'a> {
    /// Every step has a plan, and the plans together fit the work left.
    Fits {
        plans: Vec<ParallelStepPlan<'a>>,
        initial_versions: cadmpeg_asm::history::SlotVersions,
        stats: Statistics,
        total_work: usize,
    },
    /// The plans cost more than the work left.
    OverBudget,
    /// A step has no plan.
    Unplanned,
}

/// A step's plan costs more than the work left.
struct OverBudget;

/// The plan of one step, or that its plan costs more than the work left.
type PlanStep<'a> = Result<ParallelStepPlan<'a>, OverBudget>;

/// Plans each step, and stops at the first step whose plan takes the total
/// past the work left.
fn plan_steps<'a>(states: &[DeltaStateView<'_>], env: &ParallelBindEnv<'a>) -> Planned<'a> {
    let min_states = if env.active_count > 100_000 { 48 } else { 24 };
    if states.len() >= min_states && env.active_count <= 400_000 && env.workers >= 2 {
        if let Some(planned) = plan_steps_parallel(states, env) {
            return planned;
        }
    }
    plan_steps_serial(states, env)
}

fn advance_versions(versions: &mut cadmpeg_asm::history::SlotVersions, state: &DeltaStateView<'_>) {
    for change in &state.changes {
        match *change {
            cadmpeg_asm::history::EntityChange::Update { old, new } => {
                versions.insert(new, old);
            }
            cadmpeg_asm::history::EntityChange::Insert { new } => {
                versions.remove(new);
            }
            cadmpeg_asm::history::EntityChange::Delete { old } => {
                versions.insert(old, old);
            }
        }
    }
}

/// Plans independent segments of a long history chain in parallel and
/// concatenates their plans in exact ordinal order. Returns `None` to fall
/// back to [`plan_steps_serial`] if planning fails or exceeds budget.
fn plan_steps_parallel<'a>(
    states: &[DeltaStateView<'_>],
    env: &ParallelBindEnv<'a>,
) -> Option<Planned<'a>> {
    let target_k = if states.len() >= 160 {
        env.workers.min(8)
    } else if states.len() >= 120 {
        4
    } else if states.len() >= 72 {
        3
    } else {
        2
    };
    let k = env.workers.min(states.len() / 12).min(target_k);
    if k < 2 {
        return None;
    }
    let chunk = states.len().div_ceil(k);
    let mut walker = cadmpeg_asm::history::EntityVersionWalker::<FastBuildHasher>::new(
        states,
        env.active_count,
        env.archived_ids,
    );
    let mut ordinals = Vec::with_capacity(states.len());
    let mut raw_snapshots: Vec<(usize, Option<usize>, cadmpeg_asm::history::SlotVersions)> =
        Vec::with_capacity(k);
    let mut next_seg_start = 0_usize;
    let mut prev_ord = None;
    let mut prev_versions = cadmpeg_asm::history::SlotVersions::new(0);
    while let Some(ord) = walker.next_step() {
        let step_idx = ordinals.len();
        ordinals.push(ord);
        if raw_snapshots.len() < k && step_idx == next_seg_start {
            let init_v = if step_idx == 0 {
                walker.versions().clone()
            } else {
                prev_versions.clone()
            };
            raw_snapshots.push((step_idx, prev_ord, init_v));
            next_seg_start = step_idx.checked_add(chunk)?;
        }
        prev_ord = Some(ord);
        if raw_snapshots.len() < k && step_idx + 1 == next_seg_start {
            prev_versions = walker.versions().clone();
        }
    }
    if !walker.complete() || ordinals.len() < 24 || raw_snapshots.len() < 2 {
        return None;
    }
    let mut snapshots: Vec<(
        usize,
        usize,
        Option<usize>,
        cadmpeg_asm::history::SlotVersions,
    )> = Vec::with_capacity(raw_snapshots.len());
    for i in 0..raw_snapshots.len() {
        let end = raw_snapshots
            .get(i + 1)
            .map_or(ordinals.len(), |next| next.0);
        let (start, prev_ord, init_v) = (
            raw_snapshots[i].0,
            raw_snapshots[i].1,
            raw_snapshots[i].2.clone(),
        );
        snapshots.push((start, end, prev_ord, init_v));
    }

    let work_left = env.work.remaining();
    let archive = env.archive;
    let source_subtypes = env.source_subtypes;
    let header = env.header;
    let saved_limit = env.saved_limit;

    let results = crate::scoped::ordered(snapshots.len(), |seg_idx| {
        let (start, end, prev_ord, mut versions) = (
            snapshots[seg_idx].0,
            snapshots[seg_idx].1,
            snapshots[seg_idx].2,
            snapshots[seg_idx].3.clone(),
        );
        let local_work = WorkBudget::new(work_left);
        let mut binder = Binder::new(archive, saved_limit, &local_work);
        binder.source_subtypes = Some(source_subtypes);
        binder.header = header;

        let mut stats = Statistics::default();
        let mut plans: Vec<ParallelStepPlan<'a>> = Vec::with_capacity(end - start);
        let mut initial_versions = None;
        let mut total_work = 0_usize;

        let init_ids = binder.intern_slots(versions.keys())?;
        binder.update_ids(&init_ids, &versions)?;
        binder.rebuild_units();

        let mut newer_index = prev_ord;
        let mut start_pos = start;
        if newer_index.is_none() {
            let ordinal = ordinals[start];
            stats.full_records += versions.len();
            let cost = work_units(binder.live.len());
            if cost > work_left {
                return None;
            }
            initial_versions = Some(versions.clone());
            plans.push(ParallelStepPlan::Initial {
                ordinal,
                records: binder.ordered_records(),
            });
            total_work += cost;
            newer_index = Some(ordinal);
            start_pos = start + 1;
        }

        for &ordinal in &ordinals[start_pos..end] {
            let index = newer_index?;
            advance_versions(&mut versions, &states[index]);
            stats.full_records += versions.len();
            let left = work_left.checked_sub(total_work)?;
            let changed: Slots = states[index]
                .changes
                .iter()
                .filter_map(|change| change.new_ref().or_else(|| change.old_ref()))
                .filter(|slot| {
                    match (
                        binder.live_record_at(*slot),
                        versions
                            .get(*slot)
                            .and_then(|revision| archive.get(revision)),
                    ) {
                        (Some(current), Some(next)) => !std::ptr::eq(current, next),
                        (None, None) => false,
                        _ => true,
                    }
                })
                .collect();
            stats.steps += 1;
            let diff: Vec<(i64, Option<i64>)> = changed
                .iter()
                .map(|&slot| (slot, versions.get(slot)))
                .collect();
            match binder.plan_incremental_versions(ordinal, index, changed, &versions, diff, left) {
                Some(Ok(plan)) => {
                    let cost = plan.work_cost();
                    if cost > left {
                        return None;
                    }
                    total_work += cost;
                    plans.push(plan);
                }
                Some(Err(OverBudget)) | None => return None,
            }
            newer_index = Some(ordinal);
        }
        Some((plans, initial_versions, stats, total_work))
    });

    let mut all_plans = Vec::with_capacity(ordinals.len());
    let mut all_stats = Statistics::default();
    let mut total_work = 0_usize;
    let mut initial_versions = None;
    for res in results {
        let (plans, init_v, seg_stats, seg_work) = res?;
        total_work = total_work.checked_add(seg_work)?;
        if total_work > work_left {
            return None;
        }
        if initial_versions.is_none() {
            initial_versions = init_v;
        }
        all_stats.full_records += seg_stats.full_records;
        all_stats.steps += seg_stats.steps;
        all_plans.extend(plans);
    }
    Some(Planned::Fits {
        plans: all_plans,
        initial_versions: initial_versions?,
        stats: all_stats,
        total_work,
    })
}

fn plan_steps_serial<'a>(states: &[DeltaStateView<'_>], env: &ParallelBindEnv<'a>) -> Planned<'a> {
    let ParallelBindEnv {
        archive,
        active_count,
        archived_ids,
        source_subtypes,
        header,
        saved_limit,
        work,
        ..
    } = *env;

    let mut stats = Statistics::default();
    let mut binder = Binder::new(archive, saved_limit, work);
    binder.source_subtypes = Some(source_subtypes);
    binder.header = header;

    let mut plans: Vec<ParallelStepPlan<'_>> = Vec::with_capacity(states.len());
    let mut initial_versions = cadmpeg_asm::history::SlotVersions::new(0);
    let mut newer_index: Option<usize> = None;
    let work_left = work.remaining();
    let mut total_work = 0_usize;
    let mut over_budget = false;

    let mut walker = cadmpeg_asm::history::EntityVersionWalker::<FastBuildHasher>::new(
        states,
        active_count,
        archived_ids,
    );
    let mut broke = false;
    while let Some(ordinal) = walker.next_step() {
        let versions = walker.versions();
        stats.full_records += versions.len();
        // What the plans so far leave of the work.
        let left = work_left - total_work;
        let cost = if let Some(index) = newer_index {
            let changed: Slots = states[index]
                .changes
                .iter()
                .filter_map(|change| change.new_ref().or_else(|| change.old_ref()))
                .filter(|slot| {
                    match (
                        binder.live_record_at(*slot),
                        versions
                            .get(*slot)
                            .and_then(|revision| archive.get(revision)),
                    ) {
                        (Some(current), Some(next)) => !std::ptr::eq(current, next),
                        (None, None) => false,
                        _ => true,
                    }
                })
                .collect();
            stats.steps += 1;
            let diff: Vec<(i64, Option<i64>)> = changed
                .iter()
                .map(|&slot| (slot, versions.get(slot)))
                .collect();
            match binder.plan_incremental_versions(ordinal, index, changed, versions, diff, left) {
                Some(Ok(plan)) => {
                    let cost = plan.work_cost();
                    plans.push(plan);
                    Some(cost)
                }
                Some(Err(OverBudget)) => None,
                None => {
                    broke = true;
                    break;
                }
            }
        } else {
            let Some(init_ids) = binder.intern_slots(versions.keys()) else {
                broke = true;
                break;
            };
            if binder.update_ids(&init_ids, versions).is_none() {
                broke = true;
                break;
            }
            binder.rebuild_units();
            let cost = work_units(binder.live.len());
            (cost <= left).then(|| {
                initial_versions = versions.clone();
                plans.push(ParallelStepPlan::Initial {
                    ordinal,
                    records: binder.ordered_records(),
                });
                cost
            })
        };
        match cost.filter(|&cost| cost <= left) {
            Some(cost) => total_work += cost,
            None => {
                over_budget = true;
                broke = true;
                break;
            }
        }
        newer_index = Some(ordinal);
    }
    let walked = if broke {
        ControlFlow::Break(())
    } else {
        ControlFlow::Continue(walker.complete())
    };
    drop(binder);

    if over_budget {
        return Planned::OverBudget;
    }
    if walked != ControlFlow::Continue(true) || plans.is_empty() {
        return Planned::Unplanned;
    }
    Planned::Fits {
        plans,
        initial_versions,
        stats,
        total_work,
    }
}

/// The fork of one step's decode.
type StepFork = cadmpeg_core::decode::Forked<Option<ParallelStepOutput>>;
type BatchFork = cadmpeg_core::decode::Forked<Option<Box<cadmpeg_asm::brep::AsmBrep>>>;

enum SavedFork {
    Step(StepFork),
    Batch(BatchFork),
}

impl SavedFork {
    fn commit_into(&self, ctx: &cadmpeg_core::decode::DecodeContext<'_>) -> bool {
        match self {
            Self::Step(fork) => ctx.commit_fork(fork),
            Self::Batch(fork) => ctx.commit_fork(fork),
        }
    }
}

/// Decoded steps folded, in plan order, into the topology of the newest
/// state, and the transitions between states that they make.
struct Fold<'s> {
    states: &'s [AsmDeltaState],
    current: IndexedTopology,
    /// Per slot, the revision each step gives it, by step.
    edits: FastMap<i64, Vec<(usize, Option<i64>)>>,
    jobs: Vec<TransitionJob>,
    step_base: usize,
    transitions: Vec<(usize, AsmHistoricalTransition)>,
    last_ordinal: Option<usize>,
    stats: Statistics,
}

impl Fold<'_> {
    /// Folds the outputs of `plans`, and queues the transitions they make.
    /// Flushes queued jobs on each full replacement to bound live snapshot memory.
    fn steps(
        &mut self,
        plans: Vec<ParallelStepPlan<'_>>,
        outputs: Vec<Option<ParallelStepOutput>>,
        workers: usize,
        initial_versions: &cadmpeg_asm::history::SlotVersions,
        archive: &HistoricalRecordArchive,
    ) -> Option<()> {
        let states = self.states;
        for (plan, output) in plans.into_iter().zip(outputs) {
            self.stats.decoded_records += plan.decoded_record_count();
            let output = output?;
            if let ParallelStepPlan::ReplaceFull { diff, .. }
            | ParallelStepPlan::Incremental { diff, .. } = &plan
            {
                let step = self.step_base + self.jobs.len();
                for &(slot, revision) in diff {
                    self.edits.entry(slot).or_default().push((step, revision));
                }
            }
            let mut flush_now = false;
            match (plan, output) {
                (ParallelStepPlan::Initial { ordinal, .. }, ParallelStepOutput::Full(topology)) => {
                    self.current = (*topology).into();
                    self.last_ordinal = Some(ordinal);
                }
                (
                    ParallelStepPlan::ReplaceFull {
                        ordinal,
                        newer_ordinal,
                        changed,
                        reason,
                        ..
                    },
                    ParallelStepOutput::Full(topology),
                ) => {
                    let topology = *topology;
                    *self.stats.fallbacks.entry(reason).or_default() += 1;
                    let prior =
                        std::mem::replace(&mut self.current, topology.clone().into()).materialize();
                    self.jobs.push(TransitionJob {
                        newer_ordinal,
                        older_state_id: states[ordinal].state_id,
                        topology,
                        newer_state_id: states[newer_ordinal].state_id,
                        prior,
                        changed,
                    });
                    self.last_ordinal = Some(ordinal);
                    flush_now = true;
                }
                (
                    ParallelStepPlan::Incremental {
                        ordinal,
                        newer_ordinal,
                        changed,
                        restamped,
                        container,
                        ordered_keys,
                        ordered_container_keys,
                        ..
                    },
                    ParallelStepOutput::Incremental {
                        part,
                        container_part,
                    },
                ) => {
                    if matches!(container, ParallelContainerPlan::Complex { .. }) {
                        *self
                            .stats
                            .fallbacks
                            .entry("container-complex-decode")
                            .or_default() += 1;
                    }
                    let current = &mut self.current;
                    let mut prior = AsmHistoricalTopology::default();
                    let mut older = AsmHistoricalTopology::default();
                    current.replace_diff(
                        *part,
                        &ordered_keys,
                        &restamped,
                        &changed,
                        false,
                        (&mut prior, &mut older),
                    );
                    if let Some(cpart) = container_part {
                        current.replace_diff(
                            *cpart,
                            &ordered_container_keys,
                            &restamped,
                            &changed,
                            true,
                            (&mut prior, &mut older),
                        );
                    } else if !restamped.is_empty() {
                        current.project_both(&restamped, true, &mut prior, &mut older);
                    }
                    self.jobs.push(TransitionJob {
                        newer_ordinal,
                        older_state_id: states[ordinal].state_id,
                        topology: older,
                        newer_state_id: states[newer_ordinal].state_id,
                        prior,
                        changed,
                    });
                    self.last_ordinal = Some(ordinal);
                }
                _ => return None,
            }
            if flush_now {
                self.transitions(workers, initial_versions, archive)?;
            }
        }
        Some(())
    }

    /// Computes the queued transitions on up to `workers` threads and drops them.
    fn transitions(
        &mut self,
        workers: usize,
        initial_versions: &cadmpeg_asm::history::SlotVersions,
        archive: &HistoricalRecordArchive,
    ) -> Option<()> {
        if self.jobs.is_empty() {
            return Some(());
        }
        let jobs = &self.jobs;
        let edits = &self.edits;
        let step_base = self.step_base;
        let compute = |index: usize| {
            let job: &TransitionJob = &jobs[index];
            let versions = |step| StepVersions {
                initial: initial_versions,
                edits,
                step,
            };
            let older = versions(step_base + index + 1);
            let newer = versions(step_base + index);
            let mut transition = transition_for_changes(
                job.older_state_id,
                &job.topology,
                &older,
                job.newer_state_id,
                &job.prior,
                &newer,
                &job.changed,
            )?;
            transition.geometry_unchanged =
                transition_geometry::unchanged(&transition, &older, &newer, archive);
            Some((job.newer_ordinal, transition))
        };
        let computed = cadmpeg_core::parallelism::Schedule {
            workers,
            ..Default::default()
        }
        .ordered(jobs.len(), compute, || Some(()), |(), index| compute(index));
        for item in computed.serial.into_iter().chain(computed.parallel) {
            self.transitions.push(item?);
        }
        self.step_base += self.jobs.len();
        self.jobs.clear();
        Some(())
    }
}

fn try_bind_parallel(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    states: &mut [AsmDeltaState],
    env: &ParallelBindEnv<'_>,
    planned: Planned<'_>,
) -> Option<Statistics> {
    const WAVE_RECORD_BUDGET: usize = 1_200_000;
    const PARALLEL_FULL_MIN_RECORDS: usize = 16_384;
    let ParallelBindEnv {
        archive,
        bytes,
        header,
        source_subtypes,
        work,
        workers,
        started,
        ..
    } = *env;
    let Planned::Fits {
        plans,
        initial_versions,
        stats,
        total_work,
    } = planned
    else {
        return None;
    };

    if plans.len() < 8 || bytes.len() < 512 * 1024 {
        return None;
    }
    if workers < 2 {
        return None;
    }
    let workers = workers.min(plans.len());
    let decode_step = |local: &cadmpeg_core::decode::DecodeContext<'_>,
                       plan: &ParallelStepPlan<'_>| {
        let decode = |records: &[&Record]| {
            decode_record_refs(local, records, bytes, header, source_subtypes)
                .ok()
                .flatten()
                .map(Box::new)
        };
        let output = match plan {
            ParallelStepPlan::Initial { records, .. }
            | ParallelStepPlan::ReplaceFull { records, .. } => {
                ParallelStepOutput::Full(decode(records)?)
            }
            ParallelStepPlan::Incremental {
                input_records,
                container,
                ..
            } => {
                let part = decode(input_records)?;
                let container_part = match container {
                    ParallelContainerPlan::None => None,
                    ParallelContainerPlan::Fast {
                        records,
                        kept_faces,
                    } => Some(Box::new(
                        container_rows_precollected(local, records, kept_faces, bytes).ok()??,
                    )),
                    ParallelContainerPlan::Complex { records } => Some(decode(records)?),
                };
                ParallelStepOutput::Incremental {
                    part,
                    container_part,
                }
            }
        };
        Some(Some(output))
    };

    // Split plans into waves ending at each ReplaceFull (or once decoded
    // records hit WAVE_RECORD_BUDGET) so at most 1-2 Full topologies are live
    // simultaneously while keeping all fork traces for the atomic commit check.
    let total_plans = plans.len();
    let mut fold = Fold {
        states,
        current: IndexedTopology::default(),
        edits: FastMap::default(),
        jobs: Vec::with_capacity(total_plans),
        step_base: 0,
        transitions: Vec::with_capacity(total_plans),
        last_ordinal: None,
        stats,
    };
    let mut traces: Vec<SavedFork> = Vec::with_capacity(total_plans);
    let mut remaining_plans = plans;
    while !remaining_plans.is_empty() {
        let mut wave_records = 0usize;
        let mut wave_len = 0usize;
        for plan in &remaining_plans {
            let count = plan.decoded_record_count();
            let is_large_full = matches!(
                plan,
                ParallelStepPlan::Initial { .. } | ParallelStepPlan::ReplaceFull { .. }
            ) && count >= PARALLEL_FULL_MIN_RECORDS;
            if is_large_full {
                if wave_len == 0 {
                    wave_len = 1;
                }
                break;
            }
            let Some(next_records) = wave_records.checked_add(count) else {
                break;
            };
            if wave_len > 0 && next_records > WAVE_RECORD_BUDGET {
                break;
            }
            wave_records = next_records;
            wave_len += 1;
        }
        let rest = remaining_plans.split_off(wave_len);
        let wave = std::mem::replace(&mut remaining_plans, rest);
        let large_full_records = if wave.len() == 1 && workers >= 2 {
            match &wave[0] {
                ParallelStepPlan::Initial { records, .. }
                | ParallelStepPlan::ReplaceFull { records, .. }
                    if records.len() >= PARALLEL_FULL_MIN_RECORDS =>
                {
                    Some(records.as_slice())
                }
                _ => None,
            }
        } else {
            None
        };
        let (outputs, wave_traces): (Vec<Option<ParallelStepOutput>>, Vec<SavedFork>) =
            if let Some(records) = large_full_records {
                let batches =
                    cadmpeg_asm::brep::units::partition_record_batches(records, workers).ok()?;
                if batches.len() < 2 {
                    let pair = [Some(&wave[0]), None];
                    let mut wave_steps = ctx.fork_each_with(
                        cadmpeg_core::decode::ForkOptions {
                            workers: 2,
                            max_inflight_weight: None,
                        },
                        &pair,
                        |item| {
                            item.map_or(0, |plan| {
                                cadmpeg_core::decode::u64_from_index(plan.decoded_record_count())
                            })
                        },
                        |local, item| match item {
                            Some(plan) => decode_step(local, plan),
                            None => Some(None),
                        },
                    );
                    if wave_steps.len() != 2 {
                        return None;
                    }
                    let mut first = wave_steps.swap_remove(0);
                    let out = first.value.take();
                    (vec![out], vec![SavedFork::Step(first)])
                } else {
                    let mut batch_forks = ctx.fork_each_with(
                        cadmpeg_core::decode::ForkOptions {
                            workers: workers.min(batches.len()),
                            max_inflight_weight: None,
                        },
                        &batches,
                        |batch| cadmpeg_core::decode::u64_from_index(batch.len()),
                        |local, batch| {
                            let rows: Vec<&Record> =
                                batch.iter().map(|&pos| records[pos]).collect();
                            match cadmpeg_asm::brep::units::decode_history_batch(
                                local,
                                &rows,
                                bytes,
                                header,
                                crate::ids::ID_FORMAT,
                                source_subtypes,
                            ) {
                                Ok(graph) => Some(Some(Box::new(graph))),
                                Err(_) => None,
                            }
                        },
                    );
                    if batch_forks.len() != batches.len() {
                        return None;
                    }
                    let mut graphs = Vec::with_capacity(batch_forks.len());
                    for fork in &mut batch_forks {
                        graphs.push(*fork.value.take()?);
                    }
                    let merged = cadmpeg_asm::brep::units::merge_history_batches(graphs).ok()?;
                    let brep = crate::brep::Brep::from_asm(merged).ok()?;
                    let topology = historical_topology_with_tags(&brep)
                        .ok()
                        .flatten()
                        .filter(IndexedTopology::ordered)?;
                    let saved = batch_forks.into_iter().map(SavedFork::Batch).collect();
                    (
                        vec![Some(ParallelStepOutput::Full(Box::new(topology)))],
                        saved,
                    )
                }
            } else if wave.len() == 1 {
                // Run single-plan waves through `fork_each_with` so they draw
                // from the outer fork pool like multi-plan waves and commit via
                // `commit_fork` without a second pool draw.
                let pair = [Some(&wave[0]), None];
                let mut wave_steps = ctx.fork_each_with(
                    cadmpeg_core::decode::ForkOptions {
                        workers: 2,
                        max_inflight_weight: None,
                    },
                    &pair,
                    |item| {
                        item.map_or(0, |plan| {
                            cadmpeg_core::decode::u64_from_index(plan.decoded_record_count())
                        })
                    },
                    |local, item| match item {
                        Some(plan) => decode_step(local, plan),
                        None => Some(None),
                    },
                );
                if wave_steps.len() != 2 {
                    return None;
                }
                let mut first = wave_steps.swap_remove(0);
                let out = first.value.take();
                (vec![out], vec![SavedFork::Step(first)])
            } else {
                let mut wave_steps = ctx.fork_each_with(
                    cadmpeg_core::decode::ForkOptions {
                        workers: workers.min(wave.len()),
                        max_inflight_weight: None,
                    },
                    &wave,
                    |plan| cadmpeg_core::decode::u64_from_index(plan.decoded_record_count()),
                    decode_step,
                );
                if wave_steps.len() != wave.len() {
                    return None;
                }
                let outputs = wave_steps
                    .iter_mut()
                    .map(|step| step.value.take())
                    .collect();
                let saved = wave_steps.into_iter().map(SavedFork::Step).collect();
                (outputs, saved)
            };
        fold.steps(wave, outputs, workers, &initial_versions, archive)?;
        fold.transitions(workers, &initial_versions, archive)?;
        traces.extend(wave_traces);
    }
    let Fold {
        current,
        edits,
        mut transitions,
        last_ordinal,
        mut stats,
        ..
    } = fold;

    let mut newer_versions = initial_versions;
    for (slot, changes) in edits {
        match changes.last()?.1 {
            Some(revision) => {
                newer_versions.insert(slot, revision);
            }
            None => {
                newer_versions.remove(slot);
            }
        }
    }
    if let Some(ordinal) = last_ordinal {
        let topology = current.materialize();
        let mut final_versions: Vec<(i64, i64)> = newer_versions.iter().collect();
        final_versions.sort_unstable_by_key(|&(k, _)| k);
        let transition = AsmHistoricalTransition::between_sorted(
            None,
            (states[ordinal].state_id, &topology, &final_versions),
        )?;
        transitions.push((ordinal, transition));
    }
    // Check all steps before committing any. A fallback must start with
    // the same counters and binding allowance as a serial walk.
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let trial = ctx.checkpoint().resume(&arena);
    if !traces.iter().all(|step| step.commit_into(&trial)) || !work.charge_by(total_work) {
        return None;
    }
    for step in &traces {
        if !step.commit_into(ctx) {
            return None;
        }
    }
    for (ordinal, transition) in transitions {
        states[ordinal].transition = Some(transition);
    }
    stats.elapsed = started.elapsed();
    Some(stats)
}

#[cfg(test)]
fn decode_slots(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    live: &Live<'_>,
    interner: &SlotInterner,
    slots: &Slots,
    bytes: &[u8],
    stats: &mut Statistics,
    work: &WorkBudget,
) -> Result<Option<AsmHistoricalTopology>, cadmpeg_core::CodecError> {
    let records: Vec<&Record> = slots
        .iter()
        .filter_map(|&slot| interner.get(slot).and_then(|id| live.table_get(id)))
        .collect();
    decode_record_list(
        ctx,
        &records,
        bytes,
        &DecodeSlotsEnv {
            header: None,
            work,
            subtypes: None,
        },
        stats,
    )
}

struct DecodeSlotsEnv<'a> {
    header: Option<&'a cadmpeg_asm::kernel_header::KernelHeader>,
    work: &'a WorkBudget,
    subtypes: Option<&'a cadmpeg_asm::nurbs::toks::SubtypeTable>,
}

fn decode_record_list(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    records: &[&Record],
    bytes: &[u8],
    env: &DecodeSlotsEnv<'_>,
    stats: &mut Statistics,
) -> Result<Option<AsmHistoricalTopology>, cadmpeg_core::CodecError> {
    if !env.work.charge_by(work_units(records.len())) {
        return Ok(None);
    }
    stats.decoded_records += records.len();
    let parsed;
    let local;
    let (header, subtypes) = match env.subtypes {
        Some(table) => (env.header, table),
        None => {
            parsed = cadmpeg_asm::asm_header::parse(bytes).map(|header| header.metadata);
            local = cadmpeg_asm::nurbs::toks::SubtypeTable::from_record_refs(records)
                .with_save_format_version(
                    parsed
                        .as_ref()
                        .and_then(|header| header.save_format_version),
                );
            (parsed.as_ref(), &local)
        }
    };
    let result = crate::brep::decode_history_with_subtypes(ctx, records, bytes, header, subtypes);
    let decoded = match result {
        Ok(decoded) => decoded,
        Err(error @ cadmpeg_core::CodecError::ResourceLimit(_)) => return Err(error),
        Err(_) => return Ok(None),
    };
    Ok(historical_topology_with_tags(&decoded)?.filter(IndexedTopology::ordered))
}

#[inline]
fn sorted_meets_compact_set(sorted: &[SlotId], set: &CompactSet) -> bool {
    if sorted.len() <= set.len() {
        sorted.iter().any(|&id| set.contains(id))
    } else {
        set.items()
            .iter()
            .any(|id| sorted.binary_search(id).is_ok())
    }
}

#[inline]
fn sorted_meets_map(sorted: &[SlotId], map: &FastMap<SlotId, u32>) -> bool {
    if sorted.len() <= map.len() {
        sorted.iter().any(|id| map.contains_key(id))
    } else {
        map.keys().any(|id| sorted.binary_search(id).is_ok())
    }
}

#[inline]
fn compact_set_meets_mark(set: &CompactSet, probe: &MarkSet<SlotId>) -> bool {
    if set.len() <= probe.len() {
        set.items().iter().any(|&id| probe.contains(id))
    } else {
        probe.items().iter().any(|&id| set.contains(id))
    }
}

#[inline]
fn compact_set_meets_mark_filtered(
    set: &CompactSet,
    probe: &MarkSet<SlotId>,
    pred: impl Fn(SlotId) -> bool,
) -> bool {
    if set.len() <= probe.len() {
        set.items().iter().any(|&id| probe.contains(id) && pred(id))
    } else {
        probe.items().iter().any(|&id| set.contains(id) && pred(id))
    }
}

#[inline]
fn meets_map_mark(map: &FastMap<SlotId, u32>, probe: &MarkSet<SlotId>) -> bool {
    if map.len() <= probe.len() {
        map.keys().any(|&id| probe.contains(id))
    } else {
        probe.items().iter().any(|id| map.contains_key(id))
    }
}

#[inline]
fn meets_map_mark_filtered(
    map: &FastMap<SlotId, u32>,
    probe: &MarkSet<SlotId>,
    pred: impl Fn(SlotId) -> bool,
) -> bool {
    if map.len() <= probe.len() {
        map.keys().any(|&id| probe.contains(id) && pred(id))
    } else {
        probe
            .items()
            .iter()
            .any(|&id| map.contains_key(&id) && pred(id))
    }
}

#[inline]
fn refcount_inc(map: &mut FastMap<SlotId, u32>, key: SlotId) {
    *map.entry(key).or_insert(0) += 1;
}

#[inline]
fn refcount_dec(map: &mut FastMap<SlotId, u32>, key: SlotId) {
    if let std::collections::hash_map::Entry::Occupied(mut entry) = map.entry(key) {
        if *entry.get() <= 1 {
            entry.remove();
        } else {
            *entry.get_mut() -= 1;
        }
    }
}

fn sorted_slice_i64(slots: &[SlotId], interner: &SlotInterner) -> Vec<i64> {
    let mut out: Vec<i64> = slots.iter().map(|&id| interner.slot(id)).collect();
    if interner.has_overflow() {
        out.sort_unstable();
    }
    out
}

fn sorted_slice_records<'a>(
    slots: &[SlotId],
    live: &Live<'a>,
    interner: &SlotInterner,
) -> Vec<&'a Record> {
    if interner.has_overflow() {
        let mut pairs: Vec<(i64, &'a Record)> = slots
            .iter()
            .filter_map(|&id| live.table_get(id).map(|rec| (interner.slot(id), rec)))
            .collect();
        pairs.sort_unstable_by_key(|&(slot, _)| slot);
        pairs.into_iter().map(|(_, rec)| rec).collect()
    } else {
        slots.iter().filter_map(|&id| live.table_get(id)).collect()
    }
}

fn built_units_slot_set<'a>(
    units: impl Iterator<Item = &'a BuiltFaceUnit>,
    cap: usize,
) -> MarkSet<SlotId> {
    let mut set = MarkSet::with_capacity(cap);
    for unit in units {
        for part in &unit.parts {
            set.extend(part.slots.iter().copied());
        }
    }
    set
}

struct Definition {
    tokens: TokenSlice,
    position: usize,
}

enum ContainerOutcome {
    None,
    Borrowed(SlotId),
    Multi,
}

enum InertClass {
    Inert,
    NeedsSubtypeAdmission,
    Read,
}

struct PreparedIncremental {
    reason: Option<&'static str>,
    container: ContainerOutcome,
    fast_containers: bool,
}

struct Binder<'a, 'w> {
    interner: SlotInterner,
    live: Live<'a>,
    archive: &'a HistoricalRecordArchive,
    units: Units,
    containers: FastMap<SlotId, ContainerUnit>,
    container_reverse: Vec<SmallList<SlotId>>,
    orphan_containers: CompactSet,
    saved_edges: CompactSet,
    free_saved_edges: CompactSet,
    free_saved_edge_deps: FastMap<SlotId, u32>,
    free_edges: CompactSet,
    free_edge_targets: FastMap<SlotId, u32>,
    free_vertices: CompactSet,
    free_vertex_targets: FastMap<SlotId, u32>,
    wires: CompactSet,
    revision_subtypes: FastMap<i64, Subtypes>,
    saved_limit: Option<i64>,
    header: Option<&'a cadmpeg_asm::kernel_header::KernelHeader>,
    subtype_table: Option<cadmpeg_asm::nurbs::toks::SubtypeTable>,
    source_subtypes: Option<&'a cadmpeg_asm::nurbs::toks::SubtypeTable>,
    definitions: BTreeMap<i64, Vec<Definition>>,
    definitions_len: usize,
    def_starts: FastMap<i64, (usize, usize)>,
    def_starts_valid: bool,
    work: &'w WorkBudget,
    face_scratch: FaceUnitScratch,
    container_unit_scratch: MarkSet<SlotId>,
    container_pending_scratch: Vec<SlotId>,
    revisions_scratch: Vec<SlotId>,
    restamped_scratch: MarkSet<SlotId>,
    expanded_scratch: MarkSet<SlotId>,
    all_targets_scratch: MarkSet<SlotId>,
    targets_scratch: MarkSet<SlotId>,
    touched_scratch: MarkSet<PartId>,
    rebuilt_scratch: MarkSet<SlotId>,
    dirty_scratch: MarkSet<PartId>,
    first_scratch: MarkSet<PartId>,
    second_scratch: MarkSet<PartId>,
    old_first_scratch: MarkSet<SlotId>,
    new_first_scratch: MarkSet<SlotId>,
    keys_scratch: MarkSet<SlotId>,
    input_scratch: MarkSet<SlotId>,
    seen_faces_scratch: MarkSet<SlotId>,
    affected_bodies_scratch: MarkSet<SlotId>,
    old_inert_scratch: MarkSet<SlotId>,
    inert_subtype_admit_scratch: Vec<SlotId>,
    old_container_covered_scratch: MarkSet<SlotId>,
    container_keys_scratch: MarkSet<SlotId>,
    old_changed_edges_scratch: MarkSet<SlotId>,
    unit_transitions: UnitTransitions,
    post_dirty_pids: Vec<PartId>,
    dirty_new_anchors: FastSet<(SlotId, SlotId)>,
    wires_pending: Vec<SlotId>,
}

impl<'a, 'w> Binder<'a, 'w> {
    fn new(
        archive: &'a HistoricalRecordArchive,
        saved_limit: Option<i64>,
        work: &'w WorkBudget,
    ) -> Self {
        let mut record_count = 0_usize;
        let mut max_slot = 0_usize;
        let mut revision_subtypes = FastMap::default();
        for (revision, record) in archive.iter() {
            record_count += 1;
            max_slot = max_slot.max(record.index);
            let meta = Subtypes::of(record);
            if !meta.definitions.is_empty() || !meta.references.is_empty() {
                revision_subtypes.insert(revision, meta);
            }
        }
        let direct_cap = if record_count > 0
            && record_count
                .max(1024)
                .checked_mul(2)
                .is_none_or(|limit| max_slot < limit)
        {
            max_slot + 1
        } else {
            0
        };
        let interner = SlotInterner::new(direct_cap);
        let cap = interner.len();
        let mut container_reverse = Vec::new();
        container_reverse.resize_with(cap, SmallList::default);
        Self {
            interner,
            live: Live::new(cap),
            archive,
            units: Units::with_capacity(cap),
            containers: FastMap::default(),
            container_reverse,
            orphan_containers: CompactSet::default(),
            saved_edges: CompactSet::default(),
            free_saved_edges: CompactSet::default(),
            free_saved_edge_deps: FastMap::default(),
            free_edges: CompactSet::default(),
            free_edge_targets: FastMap::default(),
            free_vertices: CompactSet::default(),
            free_vertex_targets: FastMap::default(),
            wires: CompactSet::default(),
            revision_subtypes,
            saved_limit,
            header: None,
            subtype_table: None,
            source_subtypes: None,
            definitions: BTreeMap::new(),
            definitions_len: 0,
            def_starts: FastMap::default(),
            def_starts_valid: true,
            work,
            face_scratch: FaceUnitScratch::with_capacity(cap),
            container_unit_scratch: MarkSet::with_capacity(cap),
            container_pending_scratch: Vec::with_capacity(64),
            revisions_scratch: Vec::new(),
            restamped_scratch: MarkSet::with_capacity(cap),
            expanded_scratch: MarkSet::with_capacity(cap),
            all_targets_scratch: MarkSet::with_capacity(cap),
            targets_scratch: MarkSet::with_capacity(cap),
            touched_scratch: MarkSet::default(),
            rebuilt_scratch: MarkSet::with_capacity(cap),
            dirty_scratch: MarkSet::default(),
            first_scratch: MarkSet::default(),
            second_scratch: MarkSet::default(),
            old_first_scratch: MarkSet::with_capacity(cap),
            new_first_scratch: MarkSet::with_capacity(cap),
            keys_scratch: MarkSet::with_capacity(cap),
            input_scratch: MarkSet::with_capacity(cap),
            seen_faces_scratch: MarkSet::with_capacity(cap),
            affected_bodies_scratch: MarkSet::with_capacity(cap),
            old_inert_scratch: MarkSet::with_capacity(cap),
            inert_subtype_admit_scratch: Vec::new(),
            old_container_covered_scratch: MarkSet::with_capacity(cap),
            container_keys_scratch: MarkSet::with_capacity(cap),
            old_changed_edges_scratch: MarkSet::with_capacity(cap),
            unit_transitions: UnitTransitions::default(),
            post_dirty_pids: Vec::new(),
            dirty_new_anchors: FastSet::default(),
            wires_pending: Vec::new(),
        }
    }

    #[inline]
    fn ensure_slot_cap(&mut self) {
        let cap = self.interner.len();
        self.live.ensure_cap(cap);
        self.units.ensure_cap(cap);
        if self.container_reverse.len() < cap {
            self.container_reverse.resize_with(cap, SmallList::default);
        }
    }

    #[inline]
    fn live_record_at(&self, slot: i64) -> Option<&'a Record> {
        let id = self.interner.get(slot)?;
        self.live.table_get(id)
    }

    fn intern_slots(&mut self, slots: impl IntoIterator<Item = i64>) -> Option<Vec<SlotId>> {
        let mut out = Vec::new();
        for slot in slots {
            out.push(self.interner.intern(slot)?);
        }
        self.ensure_slot_cap();
        Some(out)
    }

    fn add_free_edge(&mut self, id: SlotId) {
        let Some(record) = self.live.table_get(id) else {
            return;
        };
        if !matches!(record.head(), "edge" | "tedge") || !self.units.edge_users_empty(id) {
            return;
        }
        if !self.free_edges.insert(id) {
            return;
        }
        for field in [3, 5, 8] {
            if let Some(target) = record.ref_at(field).and_then(|s| self.interner.get(s)) {
                refcount_inc(&mut self.free_edge_targets, target);
            }
        }
    }

    fn remove_free_edge(&mut self, id: SlotId) {
        if !self.free_edges.remove(id) {
            return;
        }
        let Some(record) = self.live.table_get(id) else {
            return;
        };
        for field in [3, 5, 8] {
            if let Some(target) = record.ref_at(field).and_then(|s| self.interner.get(s)) {
                refcount_dec(&mut self.free_edge_targets, target);
            }
        }
    }

    fn add_free_vertex(&mut self, id: SlotId) {
        let Some(record) = self.live.table_get(id) else {
            return;
        };
        if !matches!(record.head(), "vertex" | "tvertex") || !self.units.reverse_empty(id) {
            return;
        }
        if !self.free_vertices.insert(id) {
            return;
        }
        if record.tokens.has_ref() {
            for token in record.tokens.iter() {
                if let Token::Ref(r) = token {
                    if *r >= 0 {
                        if let Some(target) = self.interner.get(*r) {
                            refcount_inc(&mut self.free_vertex_targets, target);
                        }
                    }
                }
            }
        }
    }

    fn remove_free_vertex(&mut self, id: SlotId) {
        if !self.free_vertices.remove(id) {
            return;
        }
        let Some(record) = self.live.table_get(id) else {
            return;
        };
        if record.tokens.has_ref() {
            for token in record.tokens.iter() {
                if let Token::Ref(r) = token {
                    if *r >= 0 {
                        if let Some(target) = self.interner.get(*r) {
                            refcount_dec(&mut self.free_vertex_targets, target);
                        }
                    }
                }
            }
        }
    }

    fn add_free_saved_edge(&mut self, id: SlotId) -> bool {
        let Some(record) = self.live.table_get(id) else {
            return false;
        };
        if !self.saved_edges.contains(id)
            || !matches!(record.head(), "edge" | "tedge")
            || !self.units.edge_users_empty(id)
        {
            return false;
        }
        if !self.free_saved_edges.insert(id) {
            return false;
        }
        for field in [3, 5, 8] {
            if let Some(target) = record.ref_at(field).and_then(|s| self.interner.get(s)) {
                refcount_inc(&mut self.free_saved_edge_deps, target);
            }
        }
        true
    }

    fn remove_free_saved_edge(&mut self, id: SlotId) {
        if !self.free_saved_edges.remove(id) {
            return;
        }
        let Some(record) = self.live.table_get(id) else {
            return;
        };
        for field in [3, 5, 8] {
            if let Some(target) = record.ref_at(field).and_then(|s| self.interner.get(s)) {
                refcount_dec(&mut self.free_saved_edge_deps, target);
            }
        }
    }

    fn sync_unit_transitions(&mut self) {
        let edges = std::mem::take(&mut self.unit_transitions.edges);
        for edge in edges {
            if self.units.edge_users_empty(edge) {
                self.add_free_edge(edge);
                self.add_free_saved_edge(edge);
            } else {
                self.remove_free_edge(edge);
                self.remove_free_saved_edge(edge);
            }
        }
        let slots = std::mem::take(&mut self.unit_transitions.slots);
        for slot in slots {
            if self.units.reverse_empty(slot) {
                self.add_free_vertex(slot);
            } else {
                self.remove_free_vertex(slot);
            }
        }
        self.unit_transitions.clear();
    }

    fn definitions_changed_ids<V: SlotVersions>(&self, changed: &[SlotId], versions: &V) -> bool {
        changed.iter().any(|&id| {
            let slot = self.interner.slot(id);
            self.definitions.contains_key(&slot)
                || versions
                    .revision_of(slot)
                    .and_then(|r| self.revision_subtypes.get(&r))
                    .is_some_and(|s| !s.definitions.is_empty())
        })
    }

    // A byte-equivalent restamp only changes the revision. Its incoming
    // links, subtype positions and attribute ownership are unchanged.
    fn restamp_ids<V: SlotVersions>(&mut self, restamped: &[SlotId], versions: &V) -> Option<()> {
        for &id in restamped {
            let slot = self.interner.slot(id);
            let rev = versions.revision_of(slot)?;
            let next = self.archive.get(rev)?;
            if i64::try_from(next.index).ok() != Some(slot) {
                return None;
            }
            self.live.restamp(id, rev, next)?;
        }
        Some(())
    }

    #[cfg(test)]
    fn update(&mut self, changed: &Slots, versions: &FastMap<i64, i64>) -> Option<()> {
        let ids = self.intern_slots(changed.iter().copied())?;
        self.update_ids(&ids, versions).map(|_| ())
    }

    fn update_ids<V: SlotVersions>(&mut self, changed: &[SlotId], versions: &V) -> Option<bool> {
        let defs_changed = self.definitions_changed_ids(changed, versions);
        if defs_changed {
            self.subtype_table = None;
            for &id in changed {
                let slot = self.interner.slot(id);
                let new_defs = versions
                    .revision_of(slot)
                    .and_then(|revision| {
                        Some((
                            self.archive.get(revision)?,
                            self.revision_subtypes.get(&revision)?,
                        ))
                    })
                    .filter(|(_, meta)| !meta.definitions.is_empty())
                    .map(|(record, meta)| {
                        meta.definitions
                            .iter()
                            .map(|&position| Definition {
                                tokens: record.tokens.clone(),
                                position,
                            })
                            .collect::<Vec<_>>()
                    });
                match new_defs {
                    Some(defs) => {
                        let new_count = defs.len();
                        let prev = self.definitions.insert(slot, defs).map_or(0, |d| d.len());
                        if prev != new_count {
                            self.def_starts_valid = false;
                            self.definitions_len = self.definitions_len - prev + new_count;
                        }
                    }
                    None => {
                        let prev = self.definitions.remove(&slot).map_or(0, |d| d.len());
                        if prev != 0 {
                            self.def_starts_valid = false;
                            self.definitions_len -= prev;
                        }
                    }
                }
            }
        }
        for &id in changed {
            self.remove_free_edge(id);
            self.remove_free_vertex(id);
            self.remove_free_saved_edge(id);
            self.live.remove(id, &self.interner);
            let slot = self.interner.slot(id);
            if let Some(revision) = versions.revision_of(slot) {
                let record = self.archive.get(revision)?;
                if i64::try_from(record.index).ok() != Some(slot) {
                    return None;
                }
                let references = self.revision_subtypes.get(&revision).map_or_else(
                    || std::sync::Arc::from([]),
                    |meta| std::sync::Arc::clone(&meta.references),
                );
                self.live
                    .insert(id, revision, record, references, &mut self.interner)?;
                self.ensure_slot_cap();
                self.add_free_edge(id);
                self.add_free_vertex(id);
            }
        }
        let mut saved_edge_added = false;
        for &id in changed {
            self.refresh_orphan(id);
            let slot = self.interner.slot(id);
            if self
                .saved_limit
                .is_some_and(|limit| (1..limit).contains(&slot))
            {
                if self
                    .live
                    .table_get(id)
                    .is_some_and(|record| matches!(record.head(), "edge" | "tedge"))
                {
                    self.saved_edges.insert(id);
                    saved_edge_added |= self.add_free_saved_edge(id);
                } else {
                    self.saved_edges.remove(id);
                }
            }
        }
        self.live
            .valid_changes(changed, &self.interner)
            .then_some(saved_edge_added)
    }

    #[cfg(test)]
    fn resolution_changes(&mut self, changed: &Slots, versions: &FastMap<i64, i64>) -> Slots {
        let ids = self.intern_slots(changed.iter().copied()).unwrap();
        self.resolution_changes_into(&ids, versions);
        self.expanded_scratch
            .items()
            .iter()
            .map(|&id| self.interner.slot(id))
            .collect()
    }

    fn ensure_def_starts(&mut self) {
        if self.def_starts_valid {
            return;
        }
        self.def_starts.clear();
        self.def_starts.reserve(self.definitions.len());
        let mut cursor = 0_usize;
        for (&slot, defs) in &self.definitions {
            let end = cursor + defs.len();
            self.def_starts.insert(slot, (cursor, end));
            cursor = end;
        }
        self.def_starts_valid = true;
    }

    /// Expands `changed` with every unchanged record whose subtype references
    /// resolve differently after the change. When decoding against the fixed
    /// archive-wide `source_subtypes` table, a definition edit or insertion
    /// moves no other record's resolution, so changes stay local.
    fn resolution_changes_into<V: SlotVersions>(&mut self, changed: &[SlotId], versions: &V) {
        self.expanded_scratch.clear();
        if self.source_subtypes.is_some() || !self.definitions_changed_ids(changed, versions) {
            self.expanded_scratch.extend(changed.iter().copied());
            return;
        }
        let no_shift = changed.iter().all(|&id| {
            let slot = self.interner.slot(id);
            let old_count = self.definitions.get(&slot).map_or(0, Vec::len);
            let new_count = versions
                .revision_of(slot)
                .and_then(|r| self.revision_subtypes.get(&r))
                .map_or(0, |m| m.definitions.len());
            old_count == new_count
        });
        if no_shift {
            self.expanded_scratch.extend(changed.iter().copied());
            for &id in &self.live.none_ref_slots {
                self.expanded_scratch.insert(id);
            }
            let defs_len = self.definitions_len;
            if self.live.max_def_user_idx >= defs_len {
                for (&idx, users) in &self.live.def_users {
                    if idx >= defs_len {
                        self.expanded_scratch.extend(users.iter().copied());
                    }
                }
            }
            self.ensure_def_starts();
            let mut pending: Vec<SlotId> = self.expanded_scratch.items().to_vec();
            while let Some(owner_id) = pending.pop() {
                let owner_slot = self.interner.slot(owner_id);
                let Some(&(start, end)) = self.def_starts.get(&owner_slot) else {
                    continue;
                };
                for idx in start..end {
                    if let Some(users) = self.live.def_users.get(&idx) {
                        for &user in users {
                            if self.expanded_scratch.insert(user) {
                                pending.push(user);
                            }
                        }
                    }
                }
            }
            #[cfg(test)]
            {
                let reference = self.resolution_changes_full_set(changed, versions);
                let actual: Slots = self
                    .expanded_scratch
                    .items()
                    .iter()
                    .map(|&id| self.interner.slot(id))
                    .collect();
                assert_eq!(actual, reference);
            }
            return;
        }
        let out = self.resolution_changes_full_set(changed, versions);
        for slot in out {
            if let Some(id) = self.interner.intern(slot) {
                self.expanded_scratch.insert(id);
            }
        }
        self.ensure_slot_cap();
    }

    fn resolution_changes_full_set<V: SlotVersions>(
        &self,
        changed: &[SlotId],
        versions: &V,
    ) -> Slots {
        let mut next: BTreeMap<i64, &[Option<usize>]> = self
            .live
            .subtype_references
            .iter()
            .map(|(&id, references)| (self.interner.slot(id), &**references))
            .collect();
        for &id in changed {
            let slot = self.interner.slot(id);
            next.remove(&slot);
            if let Some(meta) = versions
                .revision_of(slot)
                .and_then(|r| self.revision_subtypes.get(&r))
            {
                if !meta.references.is_empty() {
                    next.insert(slot, &*meta.references);
                }
            }
        }
        let mut old = Vec::with_capacity(self.definitions_len);
        for (&slot, defs) in &self.definitions {
            for ordinal in 0..defs.len() {
                old.push((slot, ordinal));
            }
        }
        let mut changed_counts: Vec<(i64, usize)> = changed
            .iter()
            .map(|&id| {
                let slot = self.interner.slot(id);
                let count = versions
                    .revision_of(slot)
                    .and_then(|revision| self.revision_subtypes.get(&revision))
                    .map_or(0, |meta| meta.definitions.len());
                (slot, count)
            })
            .collect();
        changed_counts.sort_unstable_by_key(|&(slot, _)| slot);
        changed_counts.dedup_by_key(|(slot, _)| *slot);
        let mut new = Vec::with_capacity(self.definitions_len);
        let mut ci = 0_usize;
        for (&slot, defs) in &self.definitions {
            while ci < changed_counts.len() && changed_counts[ci].0 < slot {
                let (c_slot, count) = changed_counts[ci];
                for ordinal in 0..count {
                    new.push((c_slot, ordinal));
                }
                ci += 1;
            }
            if ci < changed_counts.len() && changed_counts[ci].0 == slot {
                let count = changed_counts[ci].1;
                for ordinal in 0..count {
                    new.push((slot, ordinal));
                }
                ci += 1;
            } else {
                for ordinal in 0..defs.len() {
                    new.push((slot, ordinal));
                }
            }
        }
        while ci < changed_counts.len() {
            let (c_slot, count) = changed_counts[ci];
            for ordinal in 0..count {
                new.push((c_slot, ordinal));
            }
            ci += 1;
        }
        let mut out: Slots = changed.iter().map(|&id| self.interner.slot(id)).collect();
        let mut users: BTreeMap<i64, Slots> = BTreeMap::new();
        let resolution = |references: &[Option<usize>], defs: &[(i64, usize)]| -> Vec<_> {
            references
                .iter()
                .map(|index| index.and_then(|i| defs.get(i).copied()))
                .collect()
        };
        for (&slot, meta) in &next {
            let before = self
                .interner
                .get(slot)
                .and_then(|id| self.live.subtype_references.get(&id))
                .map(|meta| resolution(meta, &old))
                .unwrap_or_default();
            let after = resolution(meta, &new);
            if before != after || before.iter().chain(&after).any(Option::is_none) {
                out.insert(slot);
            }
            for &(owner, _) in before.iter().chain(&after).flatten() {
                users.entry(owner).or_default().insert(slot);
            }
        }
        // A definition can itself refer to a changed definition. Propagate
        // through its owning record before choosing face and container units.
        let mut pending: Vec<_> = out.iter().copied().collect();
        while let Some(owner) = pending.pop() {
            for &slot in users.get(&owner).into_iter().flatten() {
                if out.insert(slot) {
                    pending.push(slot);
                }
            }
        }
        out
    }

    fn rebuild_units(&mut self) {
        self.ensure_slot_cap();
        let cap = self.interner.len();
        self.units = Units::with_capacity(cap);
        let faces = self.live.kind("face").to_vec();
        let built_faces =
            face_units_slice(&self.live, &self.interner, &faces, &mut self.face_scratch);
        for (face, unit) in built_faces {
            self.units.insert_fresh(face, unit);
        }
        wire_slots_into(
            &self.live,
            &self.interner,
            &mut self.wires,
            &mut self.wires_pending,
        );
        self.containers.clear();
        for list in &mut self.container_reverse {
            *list = SmallList::Empty;
        }
        self.orphan_containers.clear();
        for &id in self
            .live
            .kind("shell")
            .iter()
            .chain(self.live.kind("lump"))
            .chain(self.live.kind("region"))
        {
            self.orphan_containers.insert(id);
        }
        let bodies = self.live.kind("body").to_vec();
        let built = build_container_units(
            &self.live,
            &self.interner,
            &bodies,
            self.saved_limit,
            &mut self.container_unit_scratch,
            &mut self.container_pending_scratch,
        );
        for (body, unit) in bodies.into_iter().zip(built) {
            self.replace_container_diff(body, unit);
        }
        self.free_edges.clear();
        self.free_edge_targets.clear();
        for id in self
            .live
            .kind("edge")
            .iter()
            .chain(self.live.kind("tedge"))
            .copied()
            .collect::<Vec<_>>()
        {
            self.add_free_edge(id);
        }
        self.free_vertices.clear();
        self.free_vertex_targets.clear();
        for id in self
            .live
            .kind("vertex")
            .iter()
            .chain(self.live.kind("tvertex"))
            .copied()
            .collect::<Vec<_>>()
        {
            self.add_free_vertex(id);
        }
        self.free_saved_edges.clear();
        self.free_saved_edge_deps.clear();
        for id in self.saved_edges.items().to_vec() {
            self.add_free_saved_edge(id);
        }
    }

    fn build_container_unit(&mut self, body: SlotId) -> Option<ContainerUnit> {
        if self
            .live
            .table_get(body)
            .is_none_or(|record| record.head() != "body")
        {
            return None;
        }
        Some(container_unit(
            &self.live,
            &self.interner,
            body,
            self.saved_limit,
            &mut self.container_unit_scratch,
            &mut self.container_pending_scratch,
        ))
    }

    fn replace_container_diff(&mut self, body: SlotId, new_unit: Option<ContainerUnit>) {
        if let Some(ref unit) = new_unit {
            if self
                .containers
                .get(&body)
                .is_some_and(|old| old.slots == unit.slots)
            {
                if let Some(unit) = new_unit {
                    self.containers.insert(body, unit);
                }
                return;
            }
        }
        match (self.containers.remove(&body), new_unit) {
            (None, None) => {}
            (Some(old), None) => {
                for &id in &old.slots {
                    if let Some(bodies) = self.container_reverse.get_mut(id.idx()) {
                        bodies.swap_remove(&body);
                    }
                    self.refresh_orphan(id);
                }
            }
            (None, Some(unit)) => {
                for &id in &unit.slots {
                    if let Some(bodies) = self.container_reverse.get_mut(id.idx()) {
                        bodies.insert_unique(body);
                    }
                    self.refresh_orphan(id);
                }
                self.containers.insert(body, unit);
            }
            (Some(old), Some(unit)) => {
                let mut i = 0_usize;
                let mut j = 0_usize;
                while i < old.slots.len() && j < unit.slots.len() {
                    let a = old.slots[i];
                    let b = unit.slots[j];
                    match a.cmp(&b) {
                        std::cmp::Ordering::Equal => {
                            i += 1;
                            j += 1;
                        }
                        std::cmp::Ordering::Less => {
                            if let Some(bodies) = self.container_reverse.get_mut(a.idx()) {
                                bodies.swap_remove(&body);
                            }
                            self.refresh_orphan(a);
                            i += 1;
                        }
                        std::cmp::Ordering::Greater => {
                            if let Some(bodies) = self.container_reverse.get_mut(b.idx()) {
                                bodies.insert_unique(body);
                            }
                            self.refresh_orphan(b);
                            j += 1;
                        }
                    }
                }
                for &a in &old.slots[i..] {
                    if let Some(bodies) = self.container_reverse.get_mut(a.idx()) {
                        bodies.swap_remove(&body);
                    }
                    self.refresh_orphan(a);
                }
                for &b in &unit.slots[j..] {
                    if let Some(bodies) = self.container_reverse.get_mut(b.idx()) {
                        bodies.insert_unique(body);
                    }
                    self.refresh_orphan(b);
                }
                self.containers.insert(body, unit);
            }
        }
    }

    fn refresh_orphan(&mut self, id: SlotId) {
        if self
            .live
            .table_get(id)
            .is_some_and(|record| matches!(record.head(), "shell" | "lump" | "region"))
            && self
                .container_reverse
                .get(id.idx())
                .is_none_or(SmallList::is_empty)
        {
            self.orphan_containers.insert(id);
        } else {
            self.orphan_containers.remove(id);
        }
    }

    #[cfg(test)]
    fn keeps_container_links(&self, revisions: &Slots, versions: &FastMap<i64, i64>) -> bool {
        let ids: Vec<SlotId> = revisions
            .iter()
            .filter_map(|&s| self.interner.get(s))
            .collect();
        if ids.len() != revisions.len() {
            return revisions.iter().all(|&slot| {
                let next = versions
                    .revision_of(slot)
                    .and_then(|id| self.archive.get(id));
                next.is_none_or(|record| {
                    !matches!(
                        record.head(),
                        "body" | "lump" | "region" | "shell" | "subshell"
                    )
                })
            });
        }
        self.keeps_container_links_ids(&ids, versions)
    }

    fn keeps_container_links_ids<V: SlotVersions>(
        &self,
        revisions: &[SlotId],
        versions: &V,
    ) -> bool {
        revisions.iter().all(|&id| {
            let slot = self.interner.slot(id);
            let next = versions
                .revision_of(slot)
                .and_then(|rev| self.archive.get(rev));
            if self
                .container_reverse
                .get(id.idx())
                .is_none_or(SmallList::is_empty)
            {
                // Only a new root or an incoming owner link can add an outside
                // record without a change to a link inside the closure.
                return next.is_none_or(|record| {
                    !matches!(
                        record.head(),
                        "body" | "lump" | "region" | "shell" | "subshell"
                    )
                });
            }
            self.live.table_get(id).zip(next).is_some_and(|(old, new)| {
                old.head() == "face"
                    && new.head() == "face"
                    && face_container_links(old) == face_container_links(new)
            })
        })
    }

    fn update_containers_into(&mut self, reuse: bool) -> ContainerOutcome {
        let count = self.affected_bodies_scratch.len();
        if count == 0 {
            return ContainerOutcome::None;
        }
        if count == 1 {
            let body = self.affected_bodies_scratch.items()[0];
            if reuse && self.containers.contains_key(&body) {
                return ContainerOutcome::Borrowed(body);
            }
            let new_unit = self.build_container_unit(body);
            let same_slots = match (self.containers.get(&body), new_unit.as_ref()) {
                (Some(old), Some(new)) => old.slots == new.slots,
                (None, Some(_)) => true,
                _ => false,
            };
            if same_slots {
                self.replace_container_diff(body, new_unit);
                return if self.containers.contains_key(&body) {
                    ContainerOutcome::Borrowed(body)
                } else {
                    ContainerOutcome::None
                };
            }
            self.container_keys_scratch.clear();
            if let Some(old) = self.containers.get(&body) {
                self.container_keys_scratch
                    .extend(old.slots.iter().copied());
            }
            if let Some(ref unit) = new_unit {
                self.container_keys_scratch
                    .extend(unit.slots.iter().copied());
            }
            self.replace_container_diff(body, new_unit);
            return ContainerOutcome::Multi;
        }
        self.container_keys_scratch.clear();
        let mut to_build = Vec::new();
        for i in 0..count {
            let body = self.affected_bodies_scratch.items()[i];
            if let Some(old) = self.containers.get(&body) {
                self.container_keys_scratch
                    .extend(old.slots.iter().copied());
                if reuse {
                    continue;
                }
            }
            to_build.push(body);
        }
        let built = build_container_units(
            &self.live,
            &self.interner,
            &to_build,
            self.saved_limit,
            &mut self.container_unit_scratch,
            &mut self.container_pending_scratch,
        );
        for (body, new_unit) in to_build.into_iter().zip(built) {
            if let Some(ref unit) = new_unit {
                self.container_keys_scratch
                    .extend(unit.slots.iter().copied());
            }
            self.replace_container_diff(body, new_unit);
        }
        ContainerOutcome::Multi
    }

    fn extend_container_targets_from_expanded(&mut self) {
        self.container_unit_scratch.clear();
        self.container_pending_scratch.clear();
        self.container_pending_scratch
            .extend_from_slice(self.expanded_scratch.items());
        while let Some(id) = self.container_pending_scratch.pop() {
            if !self.container_unit_scratch.insert(id) {
                continue;
            }
            if let Some(rev) = self.container_reverse.get(id.idx()) {
                self.affected_bodies_scratch.extend(rev.iter());
            }
            if let Some(record) = self.live.table_get(id) {
                match record.head() {
                    "body" => {
                        self.affected_bodies_scratch.insert(id);
                    }
                    "lump" | "region" => {
                        if let Some(next) = record.ref_at(5).and_then(|s| self.interner.get(s)) {
                            self.container_pending_scratch.push(next);
                        }
                    }
                    "shell" => {
                        if let Some(next) = record.ref_at(7).and_then(|s| self.interner.get(s)) {
                            self.container_pending_scratch.push(next);
                        }
                    }
                    "subshell" => {
                        if let Some(next) = record.ref_at(3).and_then(|s| self.interner.get(s)) {
                            self.container_pending_scratch.push(next);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn attribute_targets_from_expanded(&mut self, to_all: bool) {
        let out = if to_all {
            &mut self.all_targets_scratch
        } else {
            &mut self.targets_scratch
        };
        let changed = &self.expanded_scratch;
        let visited = &mut self.seen_faces_scratch;
        out.clear();
        for &id in changed.items() {
            out.insert(id);
            let Some(mut next_owner) = self
                .live
                .table_get(id)
                .filter(|record| record.name.ends_with("-attrib"))
                .and_then(attribute_owner)
                .and_then(|s| self.interner.get(s))
            else {
                continue;
            };
            visited.clear();
            visited.insert(id);
            while visited.insert(next_owner) {
                out.insert(next_owner);
                let Some(owner) = self
                    .live
                    .table_get(next_owner)
                    .filter(|record| record.name.ends_with("-attrib"))
                    .and_then(attribute_owner)
                    .and_then(|s| self.interner.get(s))
                else {
                    break;
                };
                next_owner = owner;
            }
        }
    }

    /// Whether a change to a shell or subshell can add or remove a wire walk
    /// while wires are live. A shell starts its walks from its subshell (4)
    /// and wire (6) links alone. A subshell resolves its ancestor shell
    /// through owner chains, so while any subshell is live, every shell or
    /// subshell change counts.
    fn wire_roots_changed_mark<V: SlotVersions>(
        &self,
        changed: &MarkSet<SlotId>,
        versions: &V,
    ) -> bool {
        if self.wires.is_empty() {
            return false;
        }
        let subshells = !self.live.kind("subshell").is_empty();
        let roots = |record: Option<&Record>| match record {
            Some(record) if record.head() == "shell" => (record.ref_at(4), record.ref_at(6)),
            _ => (None, None),
        };
        changed.items().iter().any(|&id| {
            let slot = self.interner.slot(id);
            let old = self.live.table_get(id);
            let new = versions
                .revision_of(slot)
                .and_then(|revision| self.archive.get(revision));
            let walks = |record: Option<&Record>| {
                record.is_some_and(|record| {
                    record.head() == "subshell" || (subshells && record.head() == "shell")
                })
            };
            walks(old) || walks(new) || roots(old) != roots(new)
        })
    }

    /// Rows depend on record content, so a revision with identical content
    /// changes only the slot's version.
    fn same_content_id<V: SlotVersions>(&self, id: SlotId, slot: i64, versions: &V) -> bool {
        match (
            self.live.table_get(id),
            versions
                .revision_of(slot)
                .and_then(|revision| self.archive.get(revision)),
        ) {
            (Some(current), Some(next)) => {
                current.name == next.name && same_tokens(&current.tokens, &next.tokens)
            }
            _ => false,
        }
    }

    /// Whether the decode reads `record` from no walk while `covered` names
    /// the slots that the face, container, wire and free edge walks reach.
    /// Every record of a container, wire or face kind starts a walk, and
    /// every edge gives its curve a sense. Every vertex is read with its
    /// point. Other records are read only through a reference from a walked
    /// record.
    fn inert_id(&self, record: &Record, covered: impl Fn(SlotId) -> bool) -> bool {
        match record.head() {
            "body" | "lump" | "region" | "shell" | "subshell" | "wire" | "face" => false,
            "edge" | "tedge" => record
                .ref_at(8)
                .and_then(|curve| self.interner.get(curve))
                .is_none_or(|curve| !covered(curve)),
            "vertex" | "tvertex" => vertex_point(record)
                .and_then(|point| self.interner.get(point))
                .is_none_or(|point| !covered(point)),
            _ => true,
        }
    }

    /// The slots that the walks from saved-range edges without a face user
    /// read: the edge, its endpoints, their points, its curve carriers and
    /// their attributes. The walks of the other saved-range edges read only
    /// slots of their face units.
    fn free_edge_slots(&self) -> MarkSet<SlotId> {
        let cap = self.interner.len();
        let mut unit = MarkSet::with_capacity(cap);
        if self.free_saved_edges.is_empty() {
            return unit;
        }
        let mut carriers = Vec::new();
        for &edge in self.free_saved_edges.items() {
            let Some(record) = self.live.table_get(edge) else {
                continue;
            };
            unit.insert(edge);
            for field in [3, 5] {
                if let Some(vertex) = record.ref_at(field).and_then(|s| self.interner.get(s)) {
                    unit.insert(vertex);
                    if let Some(point) = self
                        .live
                        .table_get(vertex)
                        .filter(|v| matches!(v.head(), "vertex" | "tvertex"))
                        .and_then(vertex_point)
                        .and_then(|s| self.interner.get(s))
                    {
                        unit.insert(point);
                    }
                }
            }
            if let Some(curve) = record.ref_at(8).and_then(|s| self.interner.get(s)) {
                carriers.push(curve);
            }
        }
        let mut visited = MarkSet::with_capacity(cap);
        let mut pending = Vec::new();
        let mut carrier_refs = FastMap::default();
        close_carriers(
            &self.live,
            &self.interner,
            &mut unit,
            &mut visited,
            &mut carriers,
            &mut carrier_refs,
        );
        close_attributes(
            &self.live,
            &self.interner,
            &mut unit,
            &mut visited,
            &mut pending,
        );
        unit
    }

    /// The changed slots whose records before the change no walk reads.
    fn old_inert_from_expanded(&mut self) {
        self.old_inert_scratch.clear();
        let free_edges = std::cell::OnceCell::new();
        for &id in self.expanded_scratch.items() {
            let inert = self.live.table_get(id).is_none_or(|record| {
                let covered = |slot: SlotId| {
                    !self.units.reverse_empty(slot)
                        || self
                            .container_reverse
                            .get(slot.idx())
                            .is_some_and(|b| !b.is_empty())
                        || self.wires.contains(slot)
                        || free_edges
                            .get_or_init(|| self.free_edge_slots())
                            .contains(slot)
                };
                !covered(id) && self.inert_id(record, covered)
            });
            if inert {
                self.old_inert_scratch.insert(id);
            }
        }
    }

    /// How the decode treats an uncovered slot after the change.
    fn new_inert_class<V: SlotVersions>(
        &self,
        id: SlotId,
        versions: &V,
        free_edges: &MarkSet<SlotId>,
        covered: impl Fn(SlotId) -> bool,
    ) -> InertClass {
        let Some(record) = self.live.table_get(id) else {
            return InertClass::Inert;
        };
        let covered =
            |id: SlotId| covered(id) || self.wires.contains(id) || free_edges.contains(id);
        if covered(id) || !self.inert_id(record, covered) {
            return InertClass::Read;
        }
        let slot = self.interner.slot(id);
        if versions
            .revision_of(slot)
            .and_then(|revision| self.revision_subtypes.get(&revision))
            .is_some_and(|meta| !meta.references.is_empty())
        {
            InertClass::NeedsSubtypeAdmission
        } else {
            InertClass::Inert
        }
    }

    #[cfg(test)]
    fn prepare_incremental(
        &mut self,
        all: &Slots,
        versions: &FastMap<i64, i64>,
    ) -> Option<PreparedIncremental> {
        self.prepare_incremental_versions(all, versions)
    }

    fn prepare_incremental_versions<V: SlotVersions>(
        &mut self,
        all: &Slots,
        versions: &V,
    ) -> Option<PreparedIncremental> {
        self.revisions_scratch.clear();
        self.restamped_scratch.clear();
        for &slot in all {
            let id = self.interner.intern(slot)?;
            self.ensure_slot_cap();
            if self.same_content_id(id, slot, versions) {
                self.restamped_scratch.insert(id);
            } else {
                self.revisions_scratch.push(id);
            }
        }
        let revisions = std::mem::take(&mut self.revisions_scratch);
        self.resolution_changes_into(&revisions, versions);
        let had_free_saved = !self.free_saved_edges.is_empty();
        let saved_pre_touched = had_free_saved
            && (compact_set_meets_mark(&self.free_saved_edges, &self.expanded_scratch)
                || meets_map_mark(&self.free_saved_edge_deps, &self.expanded_scratch));
        let old_free_saved = saved_pre_touched.then(|| {
            (
                self.free_saved_edges.items().to_vec(),
                self.free_edge_slots(),
            )
        });
        let orphan_containers_pre = !self.orphan_containers.is_empty();
        self.attribute_targets_from_expanded(true);
        self.touched_scratch.clear();
        self.units
            .touching_into(&self.all_targets_scratch, &mut self.touched_scratch);
        if self.saved_limit.is_some() {
            self.old_changed_edges_scratch.clear();
            for &id in &revisions {
                if self
                    .live
                    .table_get(id)
                    .is_some_and(|record| matches!(record.head(), "edge" | "tedge"))
                {
                    self.old_changed_edges_scratch.insert(id);
                }
            }
        }
        self.affected_bodies_scratch.clear();
        self.extend_container_targets_from_expanded();
        let reuse_containers = self.keeps_container_links_ids(&revisions, versions);
        self.old_inert_from_expanded();
        self.old_container_covered_scratch.clear();
        for &id in self.expanded_scratch.items() {
            if self
                .container_reverse
                .get(id.idx())
                .is_some_and(|b| !b.is_empty())
            {
                self.old_container_covered_scratch.insert(id);
            }
        }
        let mut wire_changed = !self.wires.is_empty()
            && (compact_set_meets_mark(&self.wires, &self.expanded_scratch)
                || self.wire_roots_changed_mark(&self.expanded_scratch, versions));
        let restamped_ids = self.restamped_scratch.items().to_vec();
        let restamp_ok = self.restamp_ids(&restamped_ids, versions);
        let update_res = if restamp_ok.is_some() {
            self.update_ids(&revisions, versions)
        } else {
            None
        };
        self.revisions_scratch = revisions;
        let saved_edge_added = update_res?;
        self.attribute_targets_from_expanded(false);
        self.units
            .touching_into(&self.targets_scratch, &mut self.touched_scratch);
        self.rebuilt_scratch.clear();
        for &pid in self.touched_scratch.items() {
            if let Some(part) = self.units.part(pid) {
                self.rebuilt_scratch.insert(part.face);
            }
        }
        for &id in self.targets_scratch.items() {
            if self
                .live
                .table_get(id)
                .is_some_and(|record| record.head() == "face")
            {
                self.rebuilt_scratch.insert(id);
            }
        }
        self.all_targets_scratch
            .extend(self.targets_scratch.items().iter().copied());
        let next_units = face_units(
            &self.live,
            &self.interner,
            &self.rebuilt_scratch,
            &mut self.face_scratch,
        );
        self.dirty_scratch.clear();
        self.dirty_new_anchors.clear();
        for &face in self.rebuilt_scratch.items() {
            let old = self.units.faces.get(&face);
            let new = next_units.get(&face);
            let whole = !old
                .zip(new)
                .is_some_and(|(old, new)| old.same_split_with_built(new));
            if let Some(old_unit) = old {
                for &pid in &old_unit.parts {
                    if whole
                        || self.units.part(pid).is_some_and(|part| {
                            sorted_meets_mark(&part.slots, &self.all_targets_scratch)
                        })
                    {
                        self.dirty_scratch.insert(pid);
                    }
                }
            }
            if let Some(new_unit) = new {
                let mut by_anchor = FastMap::default();
                if let Some(old_unit) = old {
                    for &pid in &old_unit.parts {
                        if let Some(part) = self.units.part(pid) {
                            by_anchor.entry(part.anchor).or_insert(pid);
                        }
                    }
                }
                for built_part in &new_unit.parts {
                    if whole || sorted_meets_mark(&built_part.slots, &self.all_targets_scratch) {
                        if let Some(&old_pid) = by_anchor.get(&built_part.anchor) {
                            self.dirty_scratch.insert(old_pid);
                        } else {
                            self.dirty_new_anchors.insert((face, built_part.anchor));
                        }
                    }
                }
            }
        }
        self.extend_container_targets_from_expanded();
        let mut container_outcome = self.update_containers_into(reuse_containers);
        if wire_changed
            || self.revisions_scratch.iter().any(|&id| {
                self.live
                    .table_get(id)
                    .is_some_and(|record| record.head() == "wire")
            })
        {
            wire_slots_into(
                &self.live,
                &self.interner,
                &mut self.wires,
                &mut self.wires_pending,
            );
            wire_changed |= compact_set_meets_mark(&self.wires, &self.expanded_scratch);
        }
        let rebuilt_slots = std::cell::OnceCell::new();
        let covered = |id: SlotId| {
            !self.units.reverse_empty(id)
                || self.old_container_covered_scratch.contains(id)
                || self
                    .container_reverse
                    .get(id.idx())
                    .is_some_and(|b| !b.is_empty())
                || rebuilt_slots
                    .get_or_init(|| built_units_slot_set(next_units.values(), self.interner.len()))
                    .contains(id)
        };
        let free_edges = std::cell::OnceCell::new();
        self.inert_subtype_admit_scratch.clear();
        let mut old_covered = true;
        for &id in self.expanded_scratch.items() {
            if covered(id)
                || (!saved_edge_added
                    && old_free_saved
                        .as_ref()
                        .is_some_and(|(_, slots)| slots.contains(id)))
            {
                continue;
            }
            if !self.old_inert_scratch.contains(id) {
                old_covered = false;
                break;
            }
            match self.new_inert_class(
                id,
                versions,
                free_edges.get_or_init(|| self.free_edge_slots()),
                covered,
            ) {
                InertClass::Inert => {}
                InertClass::NeedsSubtypeAdmission => {
                    self.inert_subtype_admit_scratch.push(id);
                }
                InertClass::Read => {
                    old_covered = false;
                    break;
                }
            }
        }
        let mut old_edge_ownership: FastMap<SlotId, bool> = FastMap::default();
        if let Some(limit) = self.saved_limit {
            self.seen_faces_scratch.clear();
            self.seen_faces_scratch
                .extend(self.revisions_scratch.iter().copied());
            for id in self
                .rebuilt_scratch
                .items()
                .iter()
                .filter_map(|face| self.units.faces.get(face))
                .flat_map(|unit| unit.reached_edges.iter().copied())
                .chain(
                    next_units
                        .values()
                        .flat_map(|unit| unit.reached_edges.iter().copied()),
                )
            {
                let slot = self.interner.slot(id);
                if !(1..limit).contains(&slot) {
                    continue;
                }
                let is_edge = if self.seen_faces_scratch.contains(id) {
                    self.old_changed_edges_scratch.contains(id)
                } else {
                    self.live
                        .table_get(id)
                        .is_some_and(|record| matches!(record.head(), "edge" | "tedge"))
                };
                if is_edge {
                    old_edge_ownership.insert(id, !self.units.edge_users_empty(id));
                }
            }
        }
        let orphan_containers = orphan_containers_pre || !self.orphan_containers.is_empty();
        let saved_container_in_body = had_free_saved
            && match container_outcome {
                ContainerOutcome::None => false,
                ContainerOutcome::Borrowed(body) => {
                    let slots = &self.containers[&body].slots;
                    if saved_edge_added {
                        self.free_saved_edges.items().iter().any(|&id| {
                            !self.expanded_scratch.contains(id)
                                && (slots.binary_search(&id).is_ok()
                                    || self.live.table_get(id).is_some_and(|record| {
                                        [3, 5, 8]
                                            .iter()
                                            .filter_map(|&f| {
                                                record.ref_at(f).and_then(|s| self.interner.get(s))
                                            })
                                            .any(|dep| slots.binary_search(&dep).is_ok())
                                    }))
                        })
                    } else {
                        sorted_meets_compact_set(slots, &self.free_saved_edges)
                            || sorted_meets_map(slots, &self.free_saved_edge_deps)
                    }
                }
                ContainerOutcome::Multi => {
                    if saved_edge_added {
                        self.free_saved_edges.items().iter().any(|&id| {
                            !self.expanded_scratch.contains(id)
                                && (self.container_keys_scratch.contains(id)
                                    || self.live.table_get(id).is_some_and(|record| {
                                        [3, 5, 8]
                                            .iter()
                                            .filter_map(|&f| {
                                                record.ref_at(f).and_then(|s| self.interner.get(s))
                                            })
                                            .any(|dep| self.container_keys_scratch.contains(dep))
                                    }))
                        })
                    } else {
                        compact_set_meets_mark(&self.free_saved_edges, &self.container_keys_scratch)
                            || meets_map_mark(
                                &self.free_saved_edge_deps,
                                &self.container_keys_scratch,
                            )
                    }
                }
            };
        let saved_free_fallback =
            saved_container_in_body || (saved_pre_touched && saved_edge_added);
        let pre_fallback = orphan_containers || saved_free_fallback || wire_changed || !old_covered;
        if pre_fallback {
            self.units.replace_with_transitions(
                &self.rebuilt_scratch,
                next_units,
                &mut self.unit_transitions,
                &self.dirty_new_anchors,
                &mut self.post_dirty_pids,
            );
            self.units.flush_free_parts();
            self.sync_unit_transitions();
            let saved_ownership_changed = old_edge_ownership.iter().any(|(&id, &was_reached)| {
                self.live
                    .table_get(id)
                    .is_some_and(|record| matches!(record.head(), "edge" | "tedge"))
                    && was_reached == self.units.edge_users_empty(id)
            });
            let reason = if orphan_containers {
                "orphan-container"
            } else if saved_free_fallback {
                "saved-free-containers"
            } else if saved_ownership_changed {
                "saved-edge-ownership"
            } else if wire_changed {
                "wire-change"
            } else {
                "uncovered-change"
            };
            return Some(PreparedIncremental {
                reason: Some(reason),
                container: container_outcome,
                fast_containers: false,
            });
        }
        let saved_free_incremental = old_free_saved.filter(|_| saved_pre_touched);
        self.first_scratch.clone_from(&self.dirty_scratch);
        self.units
            .neighbours_into(&self.dirty_scratch, &mut self.first_scratch);
        self.units
            .slots_into(&self.first_scratch, &mut self.old_first_scratch);
        self.second_scratch.clear();
        if let Some((_, ref old_free_slots)) = saved_free_incremental {
            self.units
                .touching_into(old_free_slots, &mut self.second_scratch);
        }
        self.units
            .touching_into(&self.old_first_scratch, &mut self.second_scratch);
        self.second_scratch
            .extend(self.first_scratch.items().iter().copied());
        let mut tangled = self
            .units
            .tangled(&self.second_scratch, &mut self.seen_faces_scratch);
        self.units.replace_with_transitions(
            &self.rebuilt_scratch,
            next_units,
            &mut self.unit_transitions,
            &self.dirty_new_anchors,
            &mut self.post_dirty_pids,
        );
        self.sync_unit_transitions();
        for &pid in &self.post_dirty_pids {
            self.dirty_scratch.insert(pid);
            self.first_scratch.insert(pid);
        }
        self.units
            .neighbours_into(&self.dirty_scratch, &mut self.first_scratch);
        self.units
            .slots_into(&self.first_scratch, &mut self.new_first_scratch);
        self.keys_scratch.clone_from(&self.old_first_scratch);
        self.keys_scratch
            .extend(self.new_first_scratch.items().iter().copied());
        self.units
            .touching_into(&self.new_first_scratch, &mut self.second_scratch);
        let mut saved_free_overflow = false;
        let mut free_union_slots = Vec::new();
        if let Some((old_edges, old_free_slots)) = saved_free_incremental {
            for edge in old_edges {
                old_edge_ownership.entry(edge).or_insert(false);
            }
            let new_free_slots = self.free_edge_slots();
            let mut union_mark = MarkSet::with_capacity(self.interner.len());
            for &id in old_free_slots
                .items()
                .iter()
                .chain(new_free_slots.items().iter())
            {
                if union_mark.insert(id) {
                    if self.wires.contains(id)
                        || self
                            .container_reverse
                            .get(id.idx())
                            .is_some_and(|b| !b.is_empty())
                    {
                        saved_free_overflow = true;
                        break;
                    }
                    free_union_slots.push(id);
                }
            }
            if !saved_free_overflow && free_union_slots.len() > 4_096 {
                saved_free_overflow = true;
            }
            if !saved_free_overflow {
                self.units
                    .touching_into(&union_mark, &mut self.second_scratch);
            }
        }
        self.second_scratch
            .extend(self.first_scratch.items().iter().copied());
        tangled |= self
            .units
            .tangled(&self.second_scratch, &mut self.seen_faces_scratch);
        self.units
            .slots_into(&self.second_scratch, &mut self.input_scratch);
        let had_free_union = !saved_free_overflow && !free_union_slots.is_empty();
        if had_free_union {
            self.keys_scratch.extend(free_union_slots.iter().copied());
            self.input_scratch.extend(free_union_slots.iter().copied());
            match container_outcome {
                ContainerOutcome::None => {
                    self.container_keys_scratch.clear();
                    self.container_keys_scratch
                        .extend(free_union_slots.iter().copied());
                    container_outcome = ContainerOutcome::Multi;
                }
                ContainerOutcome::Borrowed(body) => {
                    self.container_keys_scratch.clear();
                    self.container_keys_scratch
                        .extend(self.containers[&body].slots.iter().copied());
                    self.container_keys_scratch
                        .extend(free_union_slots.iter().copied());
                    container_outcome = ContainerOutcome::Multi;
                }
                ContainerOutcome::Multi => {
                    self.container_keys_scratch
                        .extend(free_union_slots.iter().copied());
                }
            }
            if self.input_scratch.len() > 8_192 {
                saved_free_overflow = true;
            }
        }
        self.units.context_into(
            &self.second_scratch,
            &mut self.seen_faces_scratch,
            &mut self.input_scratch,
        );
        self.units.flush_free_parts();
        let saved_ownership_changed = old_edge_ownership.iter().any(|(&id, &was_reached)| {
            self.live
                .table_get(id)
                .is_some_and(|record| matches!(record.head(), "edge" | "tedge"))
                && was_reached == self.units.edge_users_empty(id)
        });
        let global_dep = !saved_ownership_changed
            && !saved_free_overflow
            && !tangled
            && self.global_dependency_check(if had_free_union {
                Some(&free_union_slots)
            } else {
                None
            });
        let empty_shell = || match container_outcome {
            ContainerOutcome::None => false,
            ContainerOutcome::Borrowed(body) => self.containers[&body].shells.iter().any(|id| {
                self.live.table_get(id).is_some_and(|record| {
                    record.head() == "shell"
                        && (record.ref_at(7).is_none()
                            || !shell_nonempty(&self.live, &self.interner, record))
                })
            }),
            ContainerOutcome::Multi => self.container_keys_scratch.items().iter().any(|&id| {
                self.live.table_get(id).is_some_and(|record| {
                    record.head() == "shell"
                        && (record.ref_at(7).is_none()
                            || !shell_nonempty(&self.live, &self.interner, record))
                })
            }),
        };
        let container_saved_edge = || match container_outcome {
            ContainerOutcome::None => false,
            ContainerOutcome::Borrowed(body) => {
                let unit = &self.containers[&body];
                unit.saved_edges.iter().any(|id| {
                    self.live
                        .table_get(id)
                        .is_some_and(|record| matches!(record.head(), "edge" | "tedge"))
                        && !self.units.edge_users_empty(id)
                        && self.units.edge_users[id.idx()].iter().all(|face| {
                            !self.units.faces.get(&face).is_some_and(|funit| {
                                funit.is_subset_sorted(&unit.slots, &self.units.slab)
                            })
                        })
                })
            }
            ContainerOutcome::Multi => {
                self.saved_limit.is_some()
                    && self.container_keys_scratch.items().iter().any(|&id| {
                        self.saved_edges.contains(id)
                            && self
                                .live
                                .table_get(id)
                                .is_some_and(|record| matches!(record.head(), "edge" | "tedge"))
                            && !self.units.edge_users_empty(id)
                            && self.units.edge_users[id.idx()].iter().all(|face| {
                                !self.units.faces.get(&face).is_some_and(|funit| {
                                    funit.is_subset_mark(
                                        &self.container_keys_scratch,
                                        &self.units.slab,
                                    )
                                })
                            })
                    })
            }
        };
        let reason = if saved_ownership_changed {
            Some("saved-edge-ownership")
        } else if saved_free_overflow {
            Some("saved-free-containers")
        } else if tangled {
            Some("shared-loop-chain")
        } else if global_dep {
            Some("global-dependency")
        } else if empty_shell() {
            Some("empty-shell")
        } else if container_saved_edge() {
            Some("container-saved-edge")
        } else {
            None
        };
        if reason.is_some() {
            return Some(PreparedIncremental {
                reason,
                container: container_outcome,
                fast_containers: false,
            });
        }
        let fast_containers = !had_free_union
            && self.wires.is_empty()
            && match container_outcome {
                ContainerOutcome::None => true,
                ContainerOutcome::Borrowed(body) => {
                    let unit = &self.containers[&body];
                    unit.fast_eligible
                        && (!reuse_containers
                            || self.revisions_scratch.iter().all(|&id| {
                                self.live.table_get(id).is_none_or(|record| {
                                    record
                                        .ref_at(0)
                                        .and_then(|attr| self.interner.get(attr))
                                        .and_then(|attr| self.live.table_get(attr))
                                        .is_none_or(|attr| attr.name.ends_with("-attrib"))
                                })
                            }))
                }
                ContainerOutcome::Multi => self.container_keys_scratch.items().iter().all(|&id| {
                    self.live.table_get(id).is_none_or(|record| {
                        !matches!(
                            record.head(),
                            "wire"
                                | "loop"
                                | "coedge"
                                | "tcoedge"
                                | "edge"
                                | "tedge"
                                | "vertex"
                                | "tvertex"
                        ) && (record.head() != "face"
                            || record
                                .ref_at(3)
                                .and_then(|next| self.interner.get(next))
                                .and_then(|next| self.live.table_get(next))
                                .is_none_or(|next| next.head() == "face"))
                            && record
                                .ref_at(0)
                                .and_then(|attribute| self.interner.get(attribute))
                                .and_then(|attribute| self.live.table_get(attribute))
                                .is_none_or(|attribute| attribute.name.ends_with("-attrib"))
                    })
                }),
            };
        Some(PreparedIncremental {
            reason: None,
            container: container_outcome,
            fast_containers,
        })
    }

    /// Compute the B-rep decode plan for one incremental step, updating all
    /// live/unit/container indices without reading `previous`.
    #[cfg(test)]
    fn plan_incremental(
        &mut self,
        ordinal: usize,
        newer_ordinal: usize,
        all: Slots,
        versions: &FastMap<i64, i64>,
        diff: Vec<(i64, Option<i64>)>,
        left: usize,
    ) -> Option<PlanStep<'a>> {
        self.plan_incremental_versions(ordinal, newer_ordinal, all, versions, diff, left)
    }

    fn plan_incremental_versions<V: SlotVersions>(
        &mut self,
        ordinal: usize,
        newer_ordinal: usize,
        all: Slots,
        versions: &V,
        diff: Vec<(i64, Option<i64>)>,
        left: usize,
    ) -> Option<PlanStep<'a>> {
        let prepared = self.prepare_incremental_versions(&all, versions)?;
        if let Some(reason) = prepared.reason {
            return Some(self.replace_full_plan(ordinal, newer_ordinal, all, reason, diff, left));
        }
        let input_live = self
            .input_scratch
            .items()
            .iter()
            .filter(|&&id| self.live.contains(id))
            .count()
            + self
                .inert_subtype_admit_scratch
                .iter()
                .filter(|&&id| !self.input_scratch.contains(id) && self.live.contains(id))
                .count();
        let container_cost = if prepared.fast_containers {
            0
        } else {
            work_units(match prepared.container {
                ContainerOutcome::None => 0,
                ContainerOutcome::Borrowed(body) => self.containers[&body]
                    .slots
                    .iter()
                    .filter(|&&id| self.live.contains(id))
                    .count(),
                ContainerOutcome::Multi => self
                    .container_keys_scratch
                    .items()
                    .iter()
                    .filter(|&&id| self.live.contains(id))
                    .count(),
            })
        };
        if work_units(input_live)
            .checked_add(container_cost)
            .is_none_or(|cost| cost > left)
        {
            return Some(Err(OverBudget));
        }
        let input_records = self.input_and_admit_records();
        let container = match prepared.container {
            ContainerOutcome::None => ParallelContainerPlan::None,
            ContainerOutcome::Borrowed(body) => {
                let unit = &self.containers[&body];
                if prepared.fast_containers {
                    ParallelContainerPlan::Fast {
                        records: sorted_slice_records(&unit.row_slots, &self.live, &self.interner),
                        kept_faces: unit.kept_faces.clone(),
                    }
                } else {
                    ParallelContainerPlan::Complex {
                        records: sorted_slice_records(&unit.slots, &self.live, &self.interner),
                    }
                }
            }
            ContainerOutcome::Multi => {
                if self.container_keys_scratch.is_empty() {
                    ParallelContainerPlan::None
                } else if prepared.fast_containers {
                    let all_records = sorted_mark_records(
                        &self.container_keys_scratch,
                        &self.live,
                        &self.interner,
                    );
                    let records: Vec<&'a Record> = all_records
                        .into_iter()
                        .filter(|record| {
                            matches!(
                                record.head(),
                                "body" | "lump" | "region" | "shell" | "subshell" | "face"
                            ) || record.name.ends_with("-attrib")
                        })
                        .collect();
                    let kept_faces: Vec<i64> = records
                        .iter()
                        .filter(|record| {
                            record.head() == "face"
                                && record.ref_at(5).is_some()
                                && record
                                    .ref_at(7)
                                    .and_then(|surface| self.interner.get(surface))
                                    .is_some_and(|surface| self.live.contains(surface))
                        })
                        .filter_map(|record| i64::try_from(record.index).ok())
                        .collect();
                    ParallelContainerPlan::Fast {
                        records,
                        kept_faces,
                    }
                } else {
                    ParallelContainerPlan::Complex {
                        records: sorted_mark_records(
                            &self.container_keys_scratch,
                            &self.live,
                            &self.interner,
                        ),
                    }
                }
            }
        };
        let ordered_keys = sorted_mark_i64(&self.keys_scratch, &self.interner);
        let ordered_container_keys = match prepared.container {
            ContainerOutcome::None => Vec::new(),
            ContainerOutcome::Borrowed(body) => {
                sorted_slice_i64(&self.containers[&body].slots, &self.interner)
            }
            ContainerOutcome::Multi => {
                sorted_mark_i64(&self.container_keys_scratch, &self.interner)
            }
        };
        let restamped = if self.restamped_scratch.is_empty() {
            Vec::new()
        } else {
            sorted_mark_i64(&self.restamped_scratch, &self.interner)
        };
        Some(Ok(ParallelStepPlan::Incremental {
            ordinal,
            newer_ordinal,
            changed: all,
            restamped,
            input_records,
            container,
            ordered_keys,
            ordered_container_keys,
            diff,
        }))
    }

    /// The plan that decodes every live record again, unless it costs more
    /// than `left`.
    fn replace_full_plan(
        &self,
        ordinal: usize,
        newer_ordinal: usize,
        changed: Slots,
        reason: &'static str,
        diff: Vec<(i64, Option<i64>)>,
        left: usize,
    ) -> PlanStep<'a> {
        if work_units(self.live.len()) > left {
            return Err(OverBudget);
        }
        Ok(ParallelStepPlan::ReplaceFull {
            ordinal,
            newer_ordinal,
            changed,
            reason,
            records: self.ordered_records(),
            diff,
        })
    }

    /// Input records for an incremental decode, including uncovered inert
    /// records whose subtype references must still be admitted.
    fn input_and_admit_records(&self) -> Vec<&'a Record> {
        if self.inert_subtype_admit_scratch.is_empty() {
            return sorted_mark_records(&self.input_scratch, &self.live, &self.interner);
        }
        let mut records: Vec<(i64, &'a Record)> = self
            .input_scratch
            .items()
            .iter()
            .chain(
                self.inert_subtype_admit_scratch
                    .iter()
                    .filter(|&&id| !self.input_scratch.contains(id)),
            )
            .filter_map(|&id| {
                self.live
                    .table_get(id)
                    .map(|record| (self.interner.slot(id), record))
            })
            .collect();
        records.sort_unstable_by_key(|&(slot, _)| slot);
        records.into_iter().map(|(_, record)| record).collect()
    }

    /// Every live record, in slot order.
    fn ordered_records(&self) -> Vec<&'a Record> {
        if self.interner.has_overflow() {
            let mut ordered: Vec<(i64, &'a Record)> = (0..self.interner.len())
                .filter_map(|idx| {
                    let id = SlotId::from_idx(idx)?;
                    let record = self.live.table_get(id)?;
                    Some((self.interner.slot(id), record))
                })
                .collect();
            ordered.sort_unstable_by_key(|&(slot, _)| slot);
            ordered.into_iter().map(|(_, record)| record).collect()
        } else {
            (0..self.interner.len())
                .filter_map(|idx| SlotId::from_idx(idx).and_then(|id| self.live.table_get(id)))
                .collect()
        }
    }

    /// Replace keyed rows and return the two sides of this transition.
    fn incremental<V: SlotVersions>(
        &mut self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        previous: &mut IndexedTopology,
        changed: &Slots,
        versions: &V,
        bytes: &[u8],
        stats: &mut Statistics,
    ) -> Result<Option<(AsmHistoricalTopology, AsmHistoricalTopology)>, cadmpeg_core::CodecError>
    {
        let Some(prepared) = self.prepare_incremental_versions(changed, versions) else {
            return Ok(None);
        };
        if let Some(reason) = prepared.reason {
            *stats.fallbacks.entry(reason).or_default() += 1;
            return self.replace_full(ctx, previous, bytes, stats);
        }
        if self.source_subtypes.is_none() && self.subtype_table.is_none() {
            let definitions = self
                .definitions
                .values()
                .flatten()
                .map(|definition| (definition.tokens.clone(), definition.position))
                .collect();
            let version = self.header.and_then(|h| h.save_format_version).or_else(|| {
                cadmpeg_asm::asm_header::parse(bytes).and_then(|h| h.metadata.save_format_version)
            });
            self.subtype_table = Some(
                cadmpeg_asm::nurbs::toks::SubtypeTable::from_definitions(definitions)
                    .with_save_format_version(version),
            );
        }
        let input_records = self.input_and_admit_records();
        let Some(part) = decode_record_list(
            ctx,
            &input_records,
            bytes,
            &DecodeSlotsEnv {
                header: self.header,
                work: self.work,
                subtypes: self.source_subtypes.or(self.subtype_table.as_ref()),
            },
            stats,
        )?
        else {
            *stats.fallbacks.entry("subset-decode").or_default() += 1;
            return self.replace_full(ctx, previous, bytes, stats);
        };
        let container_empty = match prepared.container {
            ContainerOutcome::None => true,
            ContainerOutcome::Borrowed(body) => self.containers[&body].slots.is_empty(),
            ContainerOutcome::Multi => self.container_keys_scratch.is_empty(),
        };
        let container_part = if container_empty {
            None
        } else if prepared.fast_containers {
            let res = match prepared.container {
                ContainerOutcome::None => Ok(None),
                ContainerOutcome::Borrowed(body) => {
                    let unit = &self.containers[&body];
                    let records = sorted_slice_records(&unit.row_slots, &self.live, &self.interner);
                    container_rows_precollected(ctx, &records, &unit.kept_faces, bytes)
                }
                ContainerOutcome::Multi => {
                    let all_records = sorted_mark_records(
                        &self.container_keys_scratch,
                        &self.live,
                        &self.interner,
                    );
                    let records: Vec<&'a Record> = all_records
                        .into_iter()
                        .filter(|record| {
                            matches!(
                                record.head(),
                                "body" | "lump" | "region" | "shell" | "subshell" | "face"
                            ) || record.name.ends_with("-attrib")
                        })
                        .collect();
                    let kept_faces: Vec<i64> = records
                        .iter()
                        .filter(|record| {
                            record.head() == "face"
                                && record.ref_at(5).is_some()
                                && record
                                    .ref_at(7)
                                    .and_then(|surface| self.interner.get(surface))
                                    .is_some_and(|surface| self.live.contains(surface))
                        })
                        .filter_map(|record| i64::try_from(record.index).ok())
                        .collect();
                    container_rows_precollected(ctx, &records, &kept_faces, bytes)
                }
            };
            match res {
                Ok(Some(part)) => Some(part),
                Err(error @ cadmpeg_core::CodecError::ResourceLimit(_)) => return Err(error),
                Ok(None) | Err(_) => {
                    *stats.fallbacks.entry("container-decode").or_default() += 1;
                    return self.replace_full(ctx, previous, bytes, stats);
                }
            }
        } else {
            *stats
                .fallbacks
                .entry("container-complex-decode")
                .or_default() += 1;
            let records = match prepared.container {
                ContainerOutcome::None => Vec::new(),
                ContainerOutcome::Borrowed(body) => {
                    sorted_slice_records(&self.containers[&body].slots, &self.live, &self.interner)
                }
                ContainerOutcome::Multi => {
                    sorted_mark_records(&self.container_keys_scratch, &self.live, &self.interner)
                }
            };
            let Some(part) = decode_record_list(
                ctx,
                &records,
                bytes,
                &DecodeSlotsEnv {
                    header: self.header,
                    work: self.work,
                    subtypes: self.source_subtypes.or(self.subtype_table.as_ref()),
                },
                stats,
            )?
            else {
                *stats.fallbacks.entry("container-decode").or_default() += 1;
                return self.replace_full(ctx, previous, bytes, stats);
            };
            Some(part)
        };
        let ordered_keys = sorted_mark_i64(&self.keys_scratch, &self.interner);
        let ordered_container_keys = match prepared.container {
            ContainerOutcome::None => Vec::new(),
            ContainerOutcome::Borrowed(body) => {
                sorted_slice_i64(&self.containers[&body].slots, &self.interner)
            }
            ContainerOutcome::Multi => {
                sorted_mark_i64(&self.container_keys_scratch, &self.interner)
            }
        };
        let restamped = if self.restamped_scratch.is_empty() {
            Vec::new()
        } else {
            sorted_mark_i64(&self.restamped_scratch, &self.interner)
        };
        let mut prior = AsmHistoricalTopology::default();
        let mut older = AsmHistoricalTopology::default();
        previous.replace_diff(
            part,
            &ordered_keys,
            &restamped,
            changed,
            false,
            (&mut prior, &mut older),
        );
        if let Some(cpart) = container_part {
            previous.replace_diff(
                cpart,
                &ordered_container_keys,
                &restamped,
                changed,
                true,
                (&mut prior, &mut older),
            );
        } else if !restamped.is_empty() {
            previous.project_both(&restamped, true, &mut prior, &mut older);
        }
        Ok(Some((older, prior)))
    }

    fn replace_full(
        &mut self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        previous: &mut IndexedTopology,
        bytes: &[u8],
        stats: &mut Statistics,
    ) -> Result<Option<(AsmHistoricalTopology, AsmHistoricalTopology)>, cadmpeg_core::CodecError>
    {
        let Some(topology) = self.full(ctx, bytes, stats)? else {
            return Ok(None);
        };
        let prior = std::mem::replace(previous, topology.clone().into()).materialize();
        Ok(Some((topology, prior)))
    }

    /// Whether a record of `input` is a container, or depends on a record
    /// outside `input` that a partial decode of `input` would not see.
    fn global_dependency_check(&mut self, free_union: Option<&[SlotId]>) -> bool {
        let input = &self.input_scratch;
        let second = &self.second_scratch;
        let seen_faces = &mut self.seen_faces_scratch;
        let p1 = compact_set_meets_mark(&self.live.containers_and_wires, input);
        let p2 = !self.free_edge_targets.is_empty()
            && meets_map_mark_filtered(&self.free_edge_targets, input, |id| {
                let Some(r) = self.live.table_get(id) else {
                    return false;
                };
                if r.name.ends_with("-attrib") {
                    return false;
                }
                let slot = self.interner.slot(id);
                self.live.incoming.get(id.idx()).is_some_and(|owners| {
                    owners.iter().any(|owner| {
                        !input.contains(owner)
                            && self.units.edge_users_empty(owner)
                            && self.live.table_get(owner).is_some_and(|c| {
                                matches!(c.head(), "edge" | "tedge") && edge_refers_to(c, slot)
                            })
                    })
                })
            });
        let p3 = !self.free_vertex_targets.is_empty()
            && meets_map_mark_filtered(&self.free_vertex_targets, input, |id| {
                let Some(r) = self.live.table_get(id) else {
                    return false;
                };
                if r.name.ends_with("-attrib") {
                    return false;
                }
                self.live.incoming.get(id.idx()).is_some_and(|owners| {
                    owners.iter().any(|owner| {
                        !input.contains(owner)
                            && self.units.reverse_empty(owner)
                            && self
                                .live
                                .table_get(owner)
                                .is_some_and(|c| matches!(c.head(), "vertex" | "tvertex"))
                    })
                })
            });
        let p4_ref0 = !self.live.non_attrib_ref0_targets.is_empty()
            && compact_set_meets_mark_filtered(&self.live.non_attrib_ref0_targets, input, |id| {
                self.live
                    .ref0_owners
                    .get(&id)
                    .is_some_and(|owners| owners.iter().any(|owner| !input.contains(owner)))
            });
        let p4_free_attr = free_union.is_some_and(|slots| {
            slots.iter().any(|&id| {
                self.live
                    .table_get(id)
                    .is_some_and(|r| r.name.ends_with("-attrib"))
                    && self
                        .live
                        .incoming
                        .get(id.idx())
                        .is_some_and(|owners| owners.iter().any(|owner| !input.contains(owner)))
            })
        });
        let p4_attr = if p1 || p2 || p3 || p4_ref0 || p4_free_attr {
            false
        } else {
            let mut hit = false;
            seen_faces.clear();
            for &pid in second.items() {
                let Some(part) = self.units.part(pid) else {
                    continue;
                };
                if part.attribs.iter().any(|a| {
                    self.live
                        .incoming
                        .get(a.idx())
                        .is_some_and(|owners| owners.iter().any(|owner| !input.contains(owner)))
                }) {
                    hit = true;
                    break;
                }
                if seen_faces.insert(part.face) {
                    if let Some(unit) = self.units.faces.get(&part.face) {
                        if unit.context_attribs.iter().any(|a| {
                            self.live.incoming.get(a.idx()).is_some_and(|owners| {
                                owners.iter().any(|owner| !input.contains(owner))
                            })
                        }) {
                            hit = true;
                            break;
                        }
                    }
                }
            }
            hit
        };
        let global = p1 || p2 || p3 || p4_ref0 || p4_free_attr || p4_attr;
        #[cfg(test)]
        assert_eq!(global, self.scanned_global_dependency_mark(input));
        global
    }

    /// [`Self::global_dependency_mark`] from every owner of every slot.
    #[cfg(test)]
    fn scanned_global_dependency_mark(&self, input: &MarkSet<SlotId>) -> bool {
        input.items().iter().any(|&id| {
            let Some(record) = self.live.table_get(id) else {
                return false;
            };
            if is_container_or_wire(record) {
                return true;
            }
            let Some(owners) = self.live.incoming.get(id.idx()) else {
                return false;
            };
            if owners.is_empty() {
                return false;
            }
            // Shared attributes must retain the global record-order winner.
            if record.name.ends_with("-attrib") {
                return owners.iter().any(|owner| !input.contains(owner));
            }
            let slot = self.interner.slot(id);
            owners.iter().any(|owner| {
                if input.contains(owner) {
                    return false;
                }
                let Some(candidate) = self.live.table_get(owner) else {
                    return false;
                };
                match candidate.head() {
                    // classify_edge_curve_senses also sees saved and wire-only edges.
                    "edge" | "tedge"
                        if self.units.edge_users_empty(owner)
                            && edge_refers_to(candidate, slot) =>
                    {
                        return true;
                    }
                    "vertex" | "tvertex" if self.units.reverse_empty(owner) => {
                        return true;
                    }
                    _ => {}
                }
                candidate.ref_at(0) == Some(slot)
            })
        })
    }

    fn full(
        &mut self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        bytes: &[u8],
        stats: &mut Statistics,
    ) -> Result<Option<AsmHistoricalTopology>, cadmpeg_core::CodecError> {
        let ordered = self.ordered_records();
        decode_record_list(
            ctx,
            &ordered,
            bytes,
            &DecodeSlotsEnv {
                header: self.header,
                work: self.work,
                subtypes: self.source_subtypes,
            },
            stats,
        )
    }
}

/// Whether field 3, 5 or 8 of an edge record refers to `slot`.
fn edge_refers_to(edge: &Record, slot: i64) -> bool {
    edge.chunks().take(9).enumerate().any(|(field, token)| {
        matches!(field, 3 | 5 | 8)
            && matches!(token, Token::Ref(target) if *target >= 0 && *target == slot)
    })
}

/// Avoid scratch retention by proving that each shell emits a container row.
fn shell_nonempty(live: &Live<'_>, interner: &SlotInterner, shell: &Record) -> bool {
    let mut face_roots = shell
        .ref_at(5)
        .and_then(|s| interner.get(s))
        .into_iter()
        .collect::<Vec<_>>();
    let mut wires = shell
        .ref_at(6)
        .and_then(|s| interner.get(s))
        .into_iter()
        .collect::<Vec<_>>();
    let mut subshells = shell
        .ref_at(4)
        .and_then(|s| interner.get(s))
        .into_iter()
        .collect::<Vec<_>>();
    let mut visited = FastSet::<SlotId>::default();
    while let Some(id) = subshells.pop() {
        if !visited.insert(id) {
            return false;
        }
        if let Some(record) = live
            .table_get(id)
            .filter(|record| record.head() == "subshell")
        {
            if let Some(f) = record.ref_at(6).and_then(|s| interner.get(s)) {
                face_roots.push(f);
            }
            if let Some(w) = record.ref_at(7).and_then(|s| interner.get(s)) {
                wires.push(w);
            }
            for field in [4, 5] {
                if let Some(sub) = record.ref_at(field).and_then(|s| interner.get(s)) {
                    subshells.push(sub);
                }
            }
        } else {
            return false;
        }
    }
    for mut current in face_roots.into_iter().map(Some) {
        let mut visited = FastSet::<SlotId>::default();
        while let Some(id) = current {
            if !visited.insert(id) {
                break;
            }
            let Some(record) = live.table_get(id) else {
                break;
            };
            if record.head() == "face"
                && record.ref_at(5).is_some()
                && record
                    .ref_at(7)
                    .and_then(|s| interner.get(s))
                    .is_some_and(|surface| live.contains(surface))
            {
                return true;
            }
            current = record.ref_at(3).and_then(|s| interner.get(s));
        }
    }
    for mut current in wires.into_iter().map(Some) {
        let mut visited = FastSet::<SlotId>::default();
        while let Some(id) = current {
            if !visited.insert(id) {
                break;
            }
            let Some(wire) = live.table_get(id).filter(|record| record.head() == "wire") else {
                break;
            };
            let mut coedge = wire.ref_at(4).and_then(|s| interner.get(s));
            let mut coedges = FastSet::<SlotId>::default();
            while let Some(cid) = coedge {
                if !coedges.insert(cid) {
                    break;
                }
                let Some(record) = live
                    .table_get(cid)
                    .filter(|record| matches!(record.head(), "coedge" | "tcoedge"))
                else {
                    break;
                };
                if record.ref_at(6).is_some() {
                    return true;
                }
                coedge = record.ref_at(3).and_then(|s| interner.get(s));
            }
            if wire.ref_at(4).is_none()
                && wire
                    .ref_at(6)
                    .and_then(|s| interner.get(s))
                    .and_then(|vid| live.table_get(vid))
                    .is_some_and(|record| matches!(record.head(), "vertex" | "tvertex"))
            {
                return true;
            }
            current = wire.ref_at(3).and_then(|s| interner.get(s));
        }
    }
    false
}

/// Wire reachability affects non-container rows, which the container splice
/// omits. Shells and subshells start the walks; `Binder::wire_roots_changed_mark`
/// tracks them.
fn wire_slots_into(
    live: &Live<'_>,
    interner: &SlotInterner,
    unit: &mut CompactSet,
    pending: &mut Vec<SlotId>,
) {
    unit.clear();
    pending.clear();
    pending.extend_from_slice(live.kind("wire"));
    while let Some(id) = pending.pop() {
        if !unit.insert(id) {
            continue;
        }
        let Some(record) = live.table_get(id) else {
            continue;
        };
        let fields: &[usize] = match record.head() {
            "wire" => &[0, 3, 4, 6],
            "coedge" | "tcoedge" => &[0, 3, 6],
            "edge" | "tedge" => &[0, 3, 5, 8],
            "vertex" | "tvertex" => {
                if matches!(record.chunk(4), Some(Token::Long(_))) {
                    &[0, 5]
                } else {
                    &[0, 4]
                }
            }
            "body" | "lump" | "region" | "shell" | "subshell" | "face" | "loop" => &[],
            _ => {
                if record.tokens.has_ref() {
                    for token in record.tokens.iter() {
                        if let Token::Ref(slot) = token {
                            if *slot >= 0 {
                                if let Some(target) = interner.get(*slot) {
                                    pending.push(target);
                                }
                            }
                        }
                    }
                }
                &[]
            }
        };
        for &field in fields {
            if let Some(target) = record.ref_at(field).and_then(|s| interner.get(s)) {
                pending.push(target);
            }
        }
        pending.extend(live.attr_iter(id));
    }
}

#[cfg(test)]
mod tests;
