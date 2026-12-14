// SPDX-License-Identifier: Apache-2.0
//! The body changes after the last feature that states a result.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::decode::{work_units, WorkBudget};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::report::loss::LossNote;

use super::body_closures::BodyClosures;
use super::history_states::PlacedState;
use crate::history_records::{AsmDeltaState, AsmHistoricalTopology, AsmHistory};
use crate::loss::F3dLossCode;

pub(crate) mod records;

/// Reserve work for state chains and cached body lookups.
// resource-cap: MAX_HISTORY_TAIL_WORK = 4
const MAX_HISTORY_TAIL_WORK: usize = 1 << 21;
/// Bound total closure construction and interval proofs in one pass.
// resource-cap: MAX_HISTORY_TAIL_TOTAL_WORK = 4
const MAX_HISTORY_TAIL_TOTAL_WORK: usize = 1 << 28;

/// Reserve closure walks and record comparisons for both touch modes.
fn tail_work_limit(slots: usize, ceiling: usize) -> usize {
    slots
        .checked_mul(16)
        .and_then(|allowance| MAX_HISTORY_TAIL_WORK.checked_add(allowance))
        .unwrap_or(ceiling)
        .min(ceiling)
}

fn topology_slots(topology: &AsmHistoricalTopology) -> Option<usize> {
    [
        &topology.bodies,
        &topology.regions,
        &topology.shells,
        &topology.faces,
        &topology.loops,
        &topology.coedges,
        &topology.edges,
        &topology.vertices,
        &topology.points,
        &topology.surfaces,
        &topology.curves,
        &topology.pcurves,
    ]
    .iter()
    .try_fold(0usize, |count, family| count.checked_add(family.len()))
}

/// Size the allowance from deltas without materializing state topologies.
fn tail_work(histories: &[AsmHistory]) -> WorkBudget {
    let slots = histories.iter().try_fold(0usize, |total, history| {
        let Some(order) = history.states_oldest_first() else {
            return Some(total);
        };
        let mut slots = 0usize;
        order.iter().try_fold(total, |total, &index| {
            let Some(transition) = &history.states()[index].transition else {
                return Some(total);
            };
            let delta = &transition.topology;
            let families = [
                &delta.bodies,
                &delta.regions,
                &delta.shells,
                &delta.faces,
                &delta.loops,
                &delta.coedges,
                &delta.edges,
                &delta.vertices,
                &delta.points,
                &delta.surfaces,
                &delta.curves,
                &delta.pcurves,
            ];
            let (inserted, deleted) =
                families
                    .iter()
                    .try_fold((0usize, 0usize), |(inserted, deleted), family| {
                        Some((
                            inserted.checked_add(family.inserted.len())?,
                            deleted.checked_add(family.deleted.len())?,
                        ))
                    })?;
            slots = slots.checked_sub(deleted)?.checked_add(inserted)?;
            total.checked_add(slots)
        })
    });
    WorkBudget::new(slots.map_or(0, |slots| {
        tail_work_limit(slots, MAX_HISTORY_TAIL_TOTAL_WORK)
    }))
}

#[derive(Debug)]
pub(crate) struct BodyHistoryTail {
    body: BodyId,
    previous: FeatureId,
    state: Option<i64>,
    start: TailStart,
    bounded: bool,
}

#[derive(Debug)]
enum TailStart {
    Unread,
    Known(i64),
    Repeated(i64),
}

/// Bodies that change after their last feature, or of which that is not known.
#[derive(Debug, Default)]
pub(crate) struct BodyHistoryTails {
    pub(crate) tails: Vec<BodyHistoryTail>,
    /// Bodies no decoded history holds, with the last feature that outputs each.
    pub(crate) unread: Vec<(BodyId, FeatureId)>,
}

/// An unsuppressed feature of a timeline, with the bodies that it makes or
/// changes.
pub(crate) struct Change<'a> {
    pub(crate) feature: &'a FeatureId,
    pub(crate) ordinal: u64,
    pub(crate) bodies: &'a [BodyId],
    pub(crate) placement: Option<PlacedState>,
}

pub(crate) fn collect(
    changes: &[Change<'_>],
    histories: &[AsmHistory],
    primary_brep: Option<&str>,
) -> BodyHistoryTails {
    let work = tail_work(histories);
    collect_with_work(changes, histories, primary_brep, &work)
}

fn collect_with_work(
    changes: &[Change<'_>],
    histories: &[AsmHistory],
    primary_brep: Option<&str>,
    work: &WorkBudget,
) -> BodyHistoryTails {
    let mut latest = BTreeMap::<&BodyId, &Change<'_>>::new();
    for change in changes {
        for body in change.bodies {
            if latest
                .get(body)
                .is_none_or(|previous| previous.ordinal < change.ordinal)
            {
                latest.insert(body, change);
            }
        }
    }
    let mut jobs = Vec::new();
    let mut unread = Vec::new();
    for (body, change) in latest {
        let Some(history_id) = super::history_bodies::output_history(
            std::iter::once(body.as_str()),
            histories,
            primary_brep,
        ) else {
            unread.push((body.clone(), change.feature.clone()));
            continue;
        };
        let Some((history_index, _)) = histories
            .iter()
            .enumerate()
            .find(|(_, history)| history.id == history_id)
        else {
            unread.push((body.clone(), change.feature.clone()));
            continue;
        };
        jobs.push((history_index, body, change));
    }
    let workers = cadmpeg_core::parallelism();
    if workers > 1 && jobs.iter().any(|job| job.0 != jobs[0].0) {
        let mut groups = BTreeMap::<_, Vec<_>>::new();
        for &job in &jobs {
            groups.entry(job.0).or_default().push(job);
        }
        let groups = groups.into_values().collect::<Vec<_>>();
        let limit = work.remaining();
        let pool = std::sync::Arc::new(cadmpeg_core::decode::AtomicWorkPool::new(limit, workers));
        let results = crate::scoped::ordered(groups.len(), |i| {
            let local = WorkBudget::drawing_from(&pool, limit);
            let tails = collect_group(changes, histories, &groups[i], &local);
            (!local.exhausted()).then_some(tails)
        });
        if results.iter().all(Option::is_some) && work.charge_by(limit - pool.remaining()) {
            let mut tails = results.into_iter().flatten().flatten().collect::<Vec<_>>();
            tails.sort_unstable_by(|a, b| a.body.cmp(&b.body));
            return BodyHistoryTails { tails, unread };
        }
    }
    let tails = collect_group(changes, histories, &jobs, work);
    BodyHistoryTails { tails, unread }
}

fn collect_group(
    changes: &[Change<'_>],
    histories: &[AsmHistory],
    jobs: &[(usize, &BodyId, &Change<'_>)],
    work: &WorkBudget,
) -> Vec<BodyHistoryTail> {
    let mut tails = Vec::new();
    let mut state_maps = HashMap::new();
    let mut revision_maps = HashMap::new();
    let mut touch_cache = HashMap::new();
    for &(history_index, body, change) in jobs {
        let history = &histories[history_index];
        let unproved = |start, state, bounded| BodyHistoryTail {
            body: body.clone(),
            previous: change.feature.clone(),
            state,
            start,
            bounded,
        };
        let Some(head) = history
            .states_oldest_first()
            .and_then(|order| order.last().copied())
        else {
            tails.push(unproved(TailStart::Unread, None, false));
            continue;
        };
        let head = &history.states()[head];
        let Some(placement) = change
            .placement
            .filter(|placement| placement.history == history_index)
        else {
            tails.push(unproved(TailStart::Unread, Some(head.state_id), false));
            continue;
        };
        let current = placement.state_id;
        let states = state_maps
            .entry(history_index)
            .or_insert_with(|| super::history_states::history_state_index(history));
        let revisions = revision_maps
            .entry(history_index)
            .or_insert_with(|| Revisions::new(history));
        if matches!(states.get(&current), Some(None)) {
            tails.push(unproved(
                TailStart::Repeated(current),
                Some(head.state_id),
                false,
            ));
            continue;
        }
        if current == head.state_id {
            // A final state that a feature places proves nothing about the
            // states before it: another body's feature can change this body
            // between two of its own features.
            if let Some(slot) = super::body_closures::stable_ref(body.as_str()) {
                if let Some((start, end, previous)) = interior_gap(
                    changes,
                    (history_index, history),
                    (body, slot, work),
                    (histories, &*states, &mut touch_cache, revisions),
                ) {
                    tails.push(BodyHistoryTail {
                        body: body.clone(),
                        previous,
                        state: Some(end),
                        start: TailStart::Known(start),
                        bounded: work.exhausted(),
                    });
                }
            }
            continue;
        }
        let Some(slot) = super::body_closures::stable_ref(body.as_str()) else {
            tails.push(unproved(
                TailStart::Known(current),
                Some(head.state_id),
                false,
            ));
            continue;
        };
        if changed_after_with_cache(
            history,
            histories,
            states,
            (current, head.state_id),
            slot,
            work,
            (&mut touch_cache, revisions),
        ) {
            tails.push(unproved(
                TailStart::Known(current),
                Some(head.state_id),
                work.exhausted(),
            ));
        }
    }
    tails
}

/// The cached touch result of each delta state and touch mode.
type TouchCache = HashMap<(*const AsmDeltaState, bool), CachedStateTouch>;

/// The first state of `body`'s history that changes the body, that no
/// projected feature outputting the body places, and that a state placed by
/// such a feature follows. Returns the nearest earlier placed state, the
/// state, and the feature that places the earlier state.
fn interior_gap(
    changes: &[Change<'_>],
    (history_index, history): (usize, &AsmHistory),
    (body, slot, work): (&BodyId, i64, &WorkBudget),
    (histories, states, touch_cache, revisions): (
        &[AsmHistory],
        &HashMap<i64, Option<&AsmDeltaState>>,
        &mut TouchCache,
        &mut Revisions<'_>,
    ),
) -> Option<(i64, i64, FeatureId)> {
    let placed = changes
        .iter()
        .filter(|change| change.bodies.contains(body))
        .filter_map(|change| {
            let placement = change.placement?;
            (placement.history == history_index).then_some((placement.state_id, change.feature))
        })
        .collect::<BTreeMap<_, _>>();
    let mut anchor = None;
    let mut pending = None;
    for index in history.states_oldest_first()? {
        let state = history.states().get(index)?;
        if let Some(feature) = placed.get(&state.state_id) {
            if pending.is_some() {
                return pending;
            }
            anchor = Some((state.state_id, (*feature).clone()));
            continue;
        }
        let (Some((start, feature)), None) = (&anchor, &pending) else {
            continue;
        };
        let Some(previous) = state
            .transition
            .as_ref()
            .and_then(|transition| transition.previous_state_id)
        else {
            continue;
        };
        if changed_after_with_cache(
            history,
            histories,
            states,
            (previous, state.state_id),
            slot,
            work,
            (&mut *touch_cache, &mut *revisions),
        ) {
            pending = Some((*start, state.state_id, feature.clone()));
        }
    }
    None
}

enum CachedStateTouch {
    NoChange,
    MissingTopology,
    Bounded,
    Touched(Option<Vec<i64>>),
}

#[cfg(test)]
fn changed_after(
    history: &AsmHistory,
    histories: &[AsmHistory],
    previous: i64,
    current: i64,
    body: i64,
    work: &WorkBudget,
) -> bool {
    let states = super::history_states::history_state_index(history);
    let mut touch_cache = HashMap::new();
    changed_after_with_cache(
        history,
        histories,
        &states,
        (previous, current),
        body,
        work,
        (&mut touch_cache, &mut Revisions::new(history)),
    )
}

fn changed_after_with_cache(
    history: &AsmHistory,
    histories: &[AsmHistory],
    states: &HashMap<i64, Option<&AsmDeltaState>>,
    (previous, current): (i64, i64),
    body: i64,
    work: &WorkBudget,
    (touch_cache, revisions): (&mut TouchCache, &mut Revisions<'_>),
) -> bool {
    if !work.charge_by(work_units(history.states().len())) {
        return true;
    }
    let Some(chain) =
        super::output_chain::OutputChain::resolve(histories, current, previous, Some(&history.id))
    else {
        return true;
    };
    // Walk oldest first: each state then materializes from the one before.
    for id in chain.states.into_iter().rev() {
        let Some(state) = states.get(&id).copied().flatten() else {
            return true;
        };
        let Some(transition) = state.transition.as_ref() else {
            return true;
        };
        if transition.geometry_unchanged {
            continue;
        }
        let Some(before) = transition
            .previous_state_id
            .and_then(|id| states.get(&id).copied().flatten())
        else {
            return true;
        };
        if attribute_only(before, state, work, revisions) {
            continue;
        }
        for (target_state, deleted) in [(state, false), (before, true)] {
            if !work.charge_by(1) {
                return true;
            }
            let cached = touch_cache
                .entry((std::ptr::from_ref(state), deleted))
                .or_insert_with(|| {
                    let changed = super::body_closures::changed_topology_family_refs(
                        &transition.topology,
                        deleted,
                    );
                    if changed.is_empty() {
                        return CachedStateTouch::NoChange;
                    }
                    let Some(topology) = history.topology(target_state) else {
                        return CachedStateTouch::MissingTopology;
                    };
                    let Some(slots) = topology_slots(&topology) else {
                        work.exhaust();
                        return CachedStateTouch::Bounded;
                    };
                    if !work.charge_by(work_units(slots)) {
                        return CachedStateTouch::Bounded;
                    }
                    let bodies = super::body_closures::bodies_touching(&topology, &[&changed])
                        .and_then(|touched| touched.into_iter().next())
                        .map(|bodies| {
                            changed_bodies(history, before, state, bodies, work, revisions)
                        });
                    if work.exhausted() {
                        return CachedStateTouch::Bounded;
                    }
                    CachedStateTouch::Touched(bodies)
                });
            match cached {
                CachedStateTouch::NoChange => {}
                CachedStateTouch::MissingTopology | CachedStateTouch::Bounded => return true,
                CachedStateTouch::Touched(bodies) => {
                    let Some(bodies) = bodies else {
                        return true;
                    };
                    if bodies.binary_search(&body).is_ok() {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// The bodies of `bodies` that [`same_body`] does not find unchanged from
/// `before` to `after`.
fn changed_bodies(
    history: &AsmHistory,
    before: &AsmDeltaState,
    after: &AsmDeltaState,
    bodies: Vec<i64>,
    work: &WorkBudget,
    revisions: &mut Revisions<'_>,
) -> Vec<i64> {
    if bodies.is_empty() {
        return bodies;
    }
    let (Some(archive), Some(left), Some(right)) = (
        history.tail_records(),
        history.topology(before),
        history.topology(after),
    ) else {
        return bodies;
    };
    let mut pair = StatePair {
        before,
        after,
        archive,
        cost: topology_slots(&left)
            .and_then(|left| topology_slots(&right).and_then(|right| left.checked_add(right))),
        left: &left,
        right: &right,
        left_closures: BodyClosures::new(&left),
        right_closures: BodyClosures::new(&right),
    };
    bodies
        .into_iter()
        .filter(|&body| !same_body(&mut pair, body, work, revisions))
        .collect()
}

/// Two states of a history, with the closure indexes of their topologies.
struct StatePair<'s> {
    before: &'s AsmDeltaState,
    after: &'s AsmDeltaState,
    archive: &'s super::binding::FastMap<i64, records::TailRecord>,
    /// The slots of both topologies.
    cost: Option<usize>,
    left: &'s AsmHistoricalTopology,
    right: &'s AsmHistoricalTopology,
    left_closures: BodyClosures<'s>,
    right_closures: BodyClosures<'s>,
}

fn same_body(
    pair: &mut StatePair<'_>,
    body: i64,
    work: &WorkBudget,
    revisions: &mut Revisions<'_>,
) -> bool {
    let StatePair {
        before,
        after,
        archive,
        cost,
        left,
        right,
        ..
    } = *pair;
    let Some(cost) = cost else {
        work.exhaust();
        return false;
    };
    if !work.charge_by(work_units(cost)) {
        return false;
    }
    let closure = |topology: &AsmHistoricalTopology, closures: &mut BodyClosures<'_>| {
        let mut slots = Vec::new();
        let bodies = if topology.bodies.contains(&body) {
            std::slice::from_ref(&body)
        } else {
            &[]
        };
        closures.walk(bodies, |_, slot| slots.push(slot))?;
        slots.sort_unstable();
        slots.dedup();
        Some(slots)
    };
    let (Some(left_slots), Some(right_slots)) = (
        closure(left, &mut pair.left_closures),
        closure(right, &mut pair.right_closures),
    ) else {
        return false;
    };
    if left_slots != right_slots {
        return false;
    }
    macro_rules! rows {
        ($field:ident, $key:ident) => {
            if left
                .$field
                .iter()
                .filter(|row| work.charge_by(1) && left_slots.binary_search(&row.$key).is_ok())
                .ne(right.$field.iter().filter(|row| {
                    work.charge_by(1) && right_slots.binary_search(&row.$key).is_ok()
                }))
            {
                return false;
            }
        };
    }
    rows!(body_regions, owner_ref);
    rows!(region_shells, owner_ref);
    rows!(shell_faces, owner_ref);
    rows!(shell_wire_edges, owner_ref);
    rows!(shell_free_vertices, owner_ref);
    rows!(face_loops, owner_ref);
    rows!(loop_coedges, owner_ref);
    rows!(coedge_topology, coedge);
    rows!(edge_vertices, edge);
    rows!(face_surfaces, entity);
    rows!(face_senses, face);
    rows!(edge_curves, entity);
    rows!(coedge_pcurves, entity);
    rows!(vertex_points, entity);
    rows!(point_positions, point);
    rows!(surface_radii, surface);
    rows!(surface_cylinders, surface);
    rows!(surface_planes, surface);
    rows!(surface_axes, surface);
    rows!(curve_axes, curve);
    rows!(edge_samples, edge);
    rows!(face_samples, face);
    let lookup = |versions: Option<&HashMap<i64, i64>>, topology: &AsmHistoricalTopology| {
        left_slots
            .iter()
            .map(|slot| {
                work.charge_by(1);
                versions
                    .filter(|_| topology.has_slot(*slot))
                    .and_then(|versions| versions.get(slot).copied())
            })
            .collect::<Vec<_>>()
    };
    let older = lookup(revisions.at(before, work), left);
    let newer = lookup(revisions.at(after, work), right);
    older.into_iter().zip(newer).all(|(older, newer)| {
        older
            .and_then(|revision| archive.get(&revision))
            .zip(newer.and_then(|revision| archive.get(&revision)))
            .is_some_and(|(before, after)| {
                let Some(cost) = before.tokens.checked_add(after.tokens) else {
                    work.exhaust();
                    return false;
                };
                work.charge_by(work_units(cost)) && before.same_content(after)
            })
    })
}

fn attribute_only(
    before: &crate::history_records::AsmDeltaState,
    after: &crate::history_records::AsmDeltaState,
    work: &WorkBudget,
    revisions: &mut Revisions<'_>,
) -> bool {
    let Some(transition) = &after.transition else {
        return false;
    };
    let mut topology = transition.topology.clone();
    topology.bodies.updated.clear();
    if topology != crate::history_records::AsmHistoricalTopologyDelta::default() {
        return false;
    }
    let Some(cached) = revisions.history.tail_records() else {
        return false;
    };
    let records = &transition.records;
    if !work.charge_by(work_units(
        records.updated.len() + records.inserted.len() + records.deleted.len(),
    )) {
        return false;
    }
    let lookup = |versions: &HashMap<i64, i64>, slots: &[i64]| {
        slots
            .iter()
            .map(|slot| versions.get(slot).and_then(|revision| cached.get(revision)))
            .collect::<Vec<_>>()
    };
    let Some((old_updated, old_deleted)) = revisions
        .at(before, work)
        .map(|old| (lookup(old, &records.updated), lookup(old, &records.deleted)))
    else {
        return false;
    };
    let Some((new_updated, new_inserted)) = revisions.at(after, work).map(|new| {
        (
            lookup(new, &records.updated),
            lookup(new, &records.inserted),
        )
    }) else {
        return false;
    };
    for ((slot, left), right) in records.updated.iter().zip(old_updated).zip(new_updated) {
        let (Some(left), Some(right)) = (left, right) else {
            return false;
        };
        if transition.topology.bodies.updated.contains(slot) {
            if left.shape.is_none() || left.shape != right.shape {
                return false;
            }
        } else if !left.attribute || !right.attribute {
            return false;
        }
    }
    old_deleted
        .into_iter()
        .chain(new_inserted)
        .all(|record| record.is_some_and(|record| record.attribute))
}

/// The record revision of each slot after a state of one history, replayed
/// oldest first. A request for a state older than the last one replays from
/// the oldest state.
struct Revisions<'h> {
    history: &'h AsmHistory,
    ranks: HashMap<*const AsmDeltaState, usize>,
    order: Vec<usize>,
    applied: usize,
    versions: HashMap<i64, i64>,
}

impl<'h> Revisions<'h> {
    fn new(history: &'h AsmHistory) -> Self {
        let order = history.states_oldest_first().unwrap_or_default();
        let ranks = order
            .iter()
            .enumerate()
            .filter_map(|(rank, &index)| {
                Some((std::ptr::from_ref(history.states().get(index)?), rank))
            })
            .collect();
        Self {
            history,
            ranks,
            order,
            applied: 0,
            versions: HashMap::new(),
        }
    }

    /// The revisions after `state`. `None` when `state` is not in the chain,
    /// a state up to it has no transition, or `work` runs out.
    fn at(&mut self, state: &AsmDeltaState, work: &WorkBudget) -> Option<&HashMap<i64, i64>> {
        let rank = *self.ranks.get(&std::ptr::from_ref(state))?;
        if self.applied > rank + 1 {
            self.applied = 0;
            self.versions.clear();
        }
        while self.applied <= rank {
            let index = *self.order.get(self.applied)?;
            let delta = self.history.states().get(index)?.transition.as_ref()?;
            if !work.charge_by(work_units(
                delta.records.deleted.len() + delta.record_revisions.len(),
            )) {
                return None;
            }
            for slot in &delta.records.deleted {
                self.versions.remove(slot);
            }
            self.versions.extend(
                delta
                    .record_revisions
                    .iter()
                    .map(|row| (row.entity_ref, row.record_ref)),
            );
            self.applied += 1;
        }
        Some(&self.versions)
    }
}

pub(crate) fn losses(found: &BodyHistoryTails, definitions: &[ProductDefinition]) -> Vec<LossNote> {
    let mut losses = Vec::new();
    for (body, feature) in &found.unread {
        losses.push(F3dLossCode::FeatureBodyHistoryUnread.note(format!(
            "No single decoded history holds body {body}; changes after feature {feature} are not checked."
        )));
    }
    for tail in &found.tails {
        let start = match tail.start {
            TailStart::Unread => "an unread state".into(),
            TailStart::Known(state) => format!("state {state}"),
            TailStart::Repeated(state) => format!("an ambiguous occurrence of state {state}"),
        };
        let end = tail
            .state
            .map_or_else(|| "an unread state".into(), |state| state.to_string());
        let mut owners = definitions
            .iter()
            .filter(|definition| definition.bodies.contains(&tail.body));
        let ownership = match (owners.next(), owners.next()) {
            (Some(definition), None) => {
                format!(" Product definition {} holds the body.", definition.id)
            }
            (first, _) => {
                let gap = if first.is_some() {
                    "several owners"
                } else {
                    "no owner"
                };
                losses.push(F3dLossCode::FeatureBodyHistoryOwnerUnresolved.note(format!(
                    "Body {} has {gap} in product definitions; the history interval from {start} to {end} remains unowned and retains the imported final shape.",
                    tail.body,
                )));
                String::new()
            }
        };
        let bound = if tail.bounded {
            " MAX_HISTORY_TAIL_WORK bounds the interval proof."
        } else {
            ""
        };
        losses.push(F3dLossCode::FeatureBodyHistoryIncomplete.note(format!(
            "No feature states the history interval of body {} from {start} to {end} after feature {}.{ownership}{bound}",
            tail.body,
            tail.previous,
        )));
    }
    losses
}

#[cfg(test)]
pub(crate) mod tests;
