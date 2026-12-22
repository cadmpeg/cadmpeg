// SPDX-License-Identifier: Apache-2.0
//! The body changes after the last feature that states a result.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::decode::{work_units, WorkBudget};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::report::loss::LossNote;

use super::body_closures::BodyClosures;
use crate::history_records::chain::SlidingTopologies;
use crate::history_records::fast_map::FastMap;
use crate::history_records::states::PlacedState;
use crate::history_records::tail::TailRecord;
use crate::history_records::{
    AsmDeltaState, AsmHistoricalTopology, AsmHistoricalTransition, AsmHistory,
};
use crate::loss::F3dLossCode;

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

pub(crate) fn cover_interval<'a>(change: Change<'a>, interval: &[PlacedState]) -> Vec<Change<'a>> {
    let covered = interval
        .iter()
        .filter(|state| {
            change
                .placement
                .is_some_and(|end| end.history == state.history)
        })
        .map(|state| Change {
            feature: change.feature,
            ordinal: change.ordinal,
            bodies: change.bodies,
            placement: Some(*state),
        })
        .collect::<Vec<_>>();
    std::iter::once(change).chain(covered).collect()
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
    if workers > 1 && !jobs.is_empty() {
        let mut by_history = BTreeMap::<usize, Vec<(usize, &BodyId, &Change<'_>)>>::new();
        for (job_index, &(history_index, body, change)) in jobs.iter().enumerate() {
            by_history
                .entry(history_index)
                .or_default()
                .push((job_index, body, change));
        }
        let mut groups = by_history.into_iter().collect::<Vec<_>>();
        groups.sort_by_key(|(history_index, group_jobs)| {
            let weight = histories[*history_index]
                .states()
                .len()
                .checked_mul(group_jobs.len());
            (weight.is_some(), std::cmp::Reverse(weight), *history_index)
        });
        let limit = work.remaining();
        let pool = std::sync::Arc::new(cadmpeg_core::decode::AtomicWorkPool::new(limit, workers));
        let results = if groups.len() < workers {
            groups
                .iter()
                .map(|&(history_index, ref group_jobs)| {
                    let history = &histories[history_index];
                    let states = crate::history_records::states::history_state_index(history);
                    let mut touch_cache = precompute_touch_cache(
                        changes,
                        history_index,
                        history,
                        &states,
                        group_jobs,
                        (&pool, limit, workers),
                    )?;
                    let local = WorkBudget::drawing_from(&pool, limit);
                    let mut revisions = None;
                    let mut group_tails = Vec::new();
                    let mut window = touch_cache
                        .is_empty()
                        .then(|| SlidingTopologies::new(history))
                        .flatten();
                    let mut store = if window.is_some() {
                        TouchStore::Window {
                            cache: &mut touch_cache,
                            window: &mut window,
                        }
                    } else {
                        TouchStore::Local(&mut touch_cache)
                    };
                    for &(job_index, body, change) in group_jobs {
                        if let Some(tail) = eval_job(
                            changes,
                            histories,
                            (history_index, history, body, change),
                            &local,
                            &states,
                            &mut store,
                            &mut revisions,
                        ) {
                            group_tails.push((job_index, tail));
                        }
                    }
                    drop(window);
                    (!local.exhausted()).then_some(group_tails)
                })
                .collect::<Vec<_>>()
        } else {
            crate::scoped::ordered(groups.len(), |g| {
                let (history_index, group_jobs) = &groups[g];
                let history_index = *history_index;
                let local = WorkBudget::drawing_from(&pool, limit);
                let history = &histories[history_index];
                let states = crate::history_records::states::history_state_index(history);
                let mut window = SlidingTopologies::new(history);
                let mut ordered_jobs = group_jobs.clone();
                if let Some(ref win) = window {
                    ordered_jobs.sort_by_key(|&(job_index, _, change)| {
                        let pos = change
                            .placement
                            .filter(|placement| placement.history == history_index)
                            .and_then(|placement| {
                                let state = states.get(&placement.state_id).copied().flatten()?;
                                win.position_of(state)
                            })
                            .map(|pos| {
                                if pos + 1 == history.states().len() {
                                    0
                                } else {
                                    pos
                                }
                            });
                        (pos.is_none(), pos, job_index)
                    });
                }
                let mut touch_cache = FastMap::default();
                let mut revisions = None;
                let mut group_tails = Vec::new();
                let mut store = TouchStore::Window {
                    cache: &mut touch_cache,
                    window: &mut window,
                };
                for (job_index, body, change) in ordered_jobs {
                    if let Some(tail) = eval_job(
                        changes,
                        histories,
                        (history_index, history, body, change),
                        &local,
                        &states,
                        &mut store,
                        &mut revisions,
                    ) {
                        group_tails.push((job_index, tail));
                    }
                }
                drop(window);
                (!local.exhausted()).then_some(group_tails)
            })
        };
        if results.iter().all(Option::is_some) && work.charge_by(limit - pool.remaining()) {
            let mut indexed = results.into_iter().flatten().flatten().collect::<Vec<_>>();
            indexed.sort_unstable_by_key(|(job_index, _)| *job_index);
            let tails = indexed
                .into_iter()
                .map(|(_, tail)| tail)
                .collect::<Vec<_>>();
            return BodyHistoryTails { tails, unread };
        }
    }
    let tails = collect_group(changes, histories, &jobs, work);
    BodyHistoryTails { tails, unread }
}

/// Evaluate each unique transition required by `group_jobs` once across
/// state-ordered parallel chunks, stepping one local `(prev, curr)` topology
/// pair forward per chunk. Returns `None` if work is exhausted so the caller
/// falls back to the exact serial walk.
fn precompute_touch_cache<'h>(
    changes: &[Change<'_>],
    history_index: usize,
    history: &'h AsmHistory,
    states: &HashMap<i64, Option<&'h AsmDeltaState>>,
    group_jobs: &[(usize, &BodyId, &Change<'_>)],
    (pool, limit, workers): (
        &std::sync::Arc<cadmpeg_core::decode::AtomicWorkPool>,
        usize,
        usize,
    ),
) -> Option<TouchCache> {
    let Some(order) = history.states_oldest_first() else {
        return Some(FastMap::default());
    };
    let len = order.len();
    if len < 8 || workers < 2 {
        return Some(FastMap::default());
    }
    let state_slice = history.states();
    let ptr_to_index: FastMap<*const AsmDeltaState, usize> = state_slice
        .iter()
        .enumerate()
        .map(|(i, s)| (std::ptr::from_ref(s), i))
        .collect();
    let mut rank_of: FastMap<i64, usize> = FastMap::default();
    for (pos, &state_index) in order.iter().enumerate() {
        rank_of.insert(state_slice[state_index].state_id, pos);
    }
    let mut needed: Vec<bool> = order.iter().map(|_| false).collect();
    for &(_, body, change) in group_jobs {
        let Some(placement) = change.placement.filter(|p| p.history == history_index) else {
            continue;
        };
        if matches!(states.get(&placement.state_id), Some(None)) {
            continue;
        }
        let Some(&cur_rank) = rank_of.get(&placement.state_id) else {
            continue;
        };
        if cur_rank + 1 == len {
            let mut placed_ranks = Vec::new();
            for c in changes {
                if c.bodies.contains(body) {
                    if let Some(p) = c.placement.filter(|p| p.history == history_index) {
                        if let Some(&r) = rank_of.get(&p.state_id) {
                            placed_ranks.push(r);
                        }
                    }
                }
            }
            if let Some(&first_placed) = placed_ranks.iter().min() {
                for flag in &mut needed[(first_placed + 1)..len] {
                    *flag = true;
                }
                for r in placed_ranks {
                    needed[r] = false;
                }
            }
        } else {
            for flag in &mut needed[(cur_rank + 1)..len] {
                *flag = true;
            }
        }
    }
    let mut transitions: Vec<(usize, usize, usize)> = Vec::new();
    for (pos, &need) in needed.iter().enumerate() {
        if !need {
            continue;
        }
        let state_index = order[pos];
        let state = &state_slice[state_index];
        let Some(transition) = state.transition.as_ref() else {
            continue;
        };
        if transition.geometry_unchanged {
            continue;
        }
        let Some(prev_id) = transition.previous_state_id else {
            continue;
        };
        let Some(Some(before)) = states.get(&prev_id) else {
            continue;
        };
        let Some(&before_index) = ptr_to_index.get(&std::ptr::from_ref(*before)) else {
            continue;
        };
        transitions.push((pos, state_index, before_index));
    }
    if transitions.len() < 4 {
        return Some(FastMap::default());
    }
    let max_needed_rank = transitions.last().map_or(0, |&(pos, _, _)| pos);
    let spacing = crate::history_records::chain::checkpoint_spacing(state_slice.len()).max(1);
    let needs_warm = !history.has_checkpoints_through(max_needed_rank);
    let ready = (
        std::sync::Mutex::new(if needs_warm { None } else { Some(usize::MAX) }),
        std::sync::Condvar::new(),
    );
    let chunk_count = workers.min(8).min(transitions.len() / 2).max(1);
    let chunk_len = transitions.len().div_ceil(chunk_count);
    let chunks: Vec<&[(usize, usize, usize)]> = transitions.chunks(chunk_len).collect();
    let chunk_results = crate::scoped::scope(|scope| {
        let producer = needs_warm.then(|| {
            scope.spawn(|| {
                history.warm_checkpoints_streaming(max_needed_rank, |bucket| {
                    let (lock, cvar) = &ready;
                    let mut cur = lock
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    *cur = Some(cur.map_or(bucket, |prev| prev.max(bucket)));
                    cvar.notify_all();
                });
            })
        });
        let results = crate::scoped::ordered(chunks.len(), |chunk_idx| {
            if let Some(&(first_pos, _, _)) = chunks[chunk_idx].first() {
                let needed = if first_pos > 0 {
                    (first_pos - 1) / spacing
                } else {
                    0
                };
                if needed > 0 {
                    let (lock, cvar) = &ready;
                    let mut cur = lock
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    while cur.is_none_or(|b| b < needed) {
                        cur = cvar
                            .wait(cur)
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                    }
                }
            }
            let local = WorkBudget::drawing_from(pool, limit);
            let mut revisions: Option<Revisions<'h>> = None;
            let mut prev_topo: Option<(usize, AsmHistoricalTopology)> = None;
            let mut entries: Vec<(usize, bool, CachedStateTouch)> = Vec::new();
            for &(pos, state_index, before_index) in chunks[chunk_idx] {
                let before = &state_slice[before_index];
                let state = &state_slice[state_index];
                let Some(transition) = state.transition.as_ref() else {
                    continue;
                };
                let revs = revisions.get_or_insert_with(|| Revisions::new(history));
                if attribute_only(before, state, &local, revs) {
                    continue;
                }
                let left_opt = match prev_topo.take() {
                    Some((prev_pos, mut topo))
                        if prev_pos < pos && order.get(pos - 1) == Some(&before_index) =>
                    {
                        let mut ok = true;
                        for step_pos in (prev_pos + 1)..pos {
                            let step_prev = order[step_pos - 1];
                            let step_curr = order[step_pos];
                            let step_state = &state_slice[step_curr];
                            let Some(step_tr) = step_state.transition.as_ref() else {
                                ok = false;
                                break;
                            };
                            if step_tr.previous_state_id != Some(state_slice[step_prev].state_id)
                                || step_tr.apply_topology_without_envelopes(&mut topo).is_err()
                            {
                                ok = false;
                                break;
                            }
                        }
                        if ok {
                            Some(topo)
                        } else {
                            history.topology(before).map(|arc| (*arc).clone())
                        }
                    }
                    _ => history.topology(before).map(|arc| (*arc).clone()),
                };
                let Some(left_topo) = left_opt else {
                    continue;
                };
                let mut right_topo = left_topo.clone();
                if transition
                    .apply_topology_without_envelopes(&mut right_topo)
                    .is_err()
                {
                    continue;
                }
                for deleted in [false, true] {
                    let changed = super::body_closures::changed_topology_family_refs(
                        &transition.topology,
                        deleted,
                    );
                    let computed = if changed.is_empty() {
                        CachedStateTouch::NoChange
                    } else {
                        let target = if deleted { &left_topo } else { &right_topo };
                        let Some(slots) = topology_slots(target) else {
                            local.exhaust();
                            return None;
                        };
                        if !local.charge_by(work_units(slots)) {
                            return None;
                        }
                        let bodies = super::body_closures::bodies_touching(target, &[&changed])
                            .and_then(|touched| touched.into_iter().next())
                            .map(|bodies| {
                                changed_bodies_with_topos(
                                    history,
                                    (before, state),
                                    (&left_topo, &right_topo),
                                    bodies,
                                    &local,
                                    revs,
                                )
                            });
                        if local.exhausted() {
                            return None;
                        }
                        CachedStateTouch::Touched(bodies)
                    };
                    entries.push((state_index, deleted, computed));
                }
                prev_topo = Some((pos, right_topo));
            }
            (!local.exhausted()).then_some(entries)
        });
        if let Some(handle) = producer {
            drop(handle.join());
        }
        results
    });
    if !chunk_results.iter().all(Option::is_some) {
        return None;
    }
    let mut cache = FastMap::default();
    for (state_index, deleted, entry) in chunk_results.into_iter().flatten().flatten() {
        cache.insert(
            (std::ptr::from_ref(&state_slice[state_index]), deleted),
            entry,
        );
    }
    Some(cache)
}

enum TouchStore<'a, 'h> {
    Local(&'a mut TouchCache),
    Window {
        cache: &'a mut TouchCache,
        window: &'a mut Option<SlidingTopologies<'h>>,
    },
}

impl TouchStore<'_, '_> {
    fn cache_mut(&mut self) -> &mut TouchCache {
        match self {
            TouchStore::Local(cache) | TouchStore::Window { cache, .. } => cache,
        }
    }

    fn pair(
        &mut self,
        before: &AsmDeltaState,
        after: &AsmDeltaState,
    ) -> Option<(
        Option<&AsmHistoricalTopology>,
        Option<&AsmHistoricalTopology>,
    )> {
        match self {
            TouchStore::Local(_) => None,
            TouchStore::Window { window, .. } => window.as_mut()?.pair(before, after),
        }
    }

    fn get_cached(&self, state: &AsmDeltaState, deleted: bool) -> Option<&CachedStateTouch> {
        let cache = match self {
            TouchStore::Local(cache) | TouchStore::Window { cache, .. } => cache,
        };
        cache.get(&(std::ptr::from_ref(state), deleted))
    }

    fn insert_cached(&mut self, state: &AsmDeltaState, deleted: bool, value: CachedStateTouch) {
        self.cache_mut()
            .insert((std::ptr::from_ref(state), deleted), value);
    }
}

fn collect_group(
    changes: &[Change<'_>],
    histories: &[AsmHistory],
    jobs: &[(usize, &BodyId, &Change<'_>)],
    work: &WorkBudget,
) -> Vec<BodyHistoryTail> {
    let mut tails = Vec::new();
    let mut state_maps = FastMap::default();
    let mut revision_maps = FastMap::default();
    let mut touch_cache = FastMap::default();
    for &(history_index, body, change) in jobs {
        let history = &histories[history_index];
        let states = state_maps
            .entry(history_index)
            .or_insert_with(|| crate::history_records::states::history_state_index(history));
        let mut touch_store = TouchStore::Local(&mut touch_cache);
        let mut revisions = revision_maps.remove(&history_index);
        if let Some(tail) = eval_job(
            changes,
            histories,
            (history_index, history, body, change),
            work,
            states,
            &mut touch_store,
            &mut revisions,
        ) {
            tails.push(tail);
        }
        if let Some(rev) = revisions {
            revision_maps.insert(history_index, rev);
        }
    }
    tails
}

fn eval_job<'h>(
    changes: &[Change<'_>],
    histories: &[AsmHistory],
    (history_index, history, body, change): (usize, &'h AsmHistory, &BodyId, &Change<'_>),
    work: &WorkBudget,
    states: &HashMap<i64, Option<&AsmDeltaState>>,
    touch_store: &mut TouchStore<'_, 'h>,
    revisions: &mut Option<Revisions<'h>>,
) -> Option<BodyHistoryTail> {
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
        return Some(unproved(TailStart::Unread, None, false));
    };
    let head = &history.states()[head];
    let Some(placement) = change
        .placement
        .filter(|placement| placement.history == history_index)
    else {
        return Some(unproved(TailStart::Unread, Some(head.state_id), false));
    };
    let current = placement.state_id;
    if matches!(states.get(&current), Some(None)) {
        return Some(unproved(
            TailStart::Repeated(current),
            Some(head.state_id),
            false,
        ));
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
                GapContext {
                    histories,
                    states,
                    touch_store,
                    revisions,
                },
            ) {
                return Some(BodyHistoryTail {
                    body: body.clone(),
                    previous,
                    state: Some(end),
                    start: TailStart::Known(start),
                    bounded: work.exhausted(),
                });
            }
        }
        return None;
    }
    let Some(slot) = super::body_closures::stable_ref(body.as_str()) else {
        return Some(unproved(
            TailStart::Known(current),
            Some(head.state_id),
            false,
        ));
    };
    if changed_after_with_store(
        history,
        histories,
        states,
        (current, head.state_id),
        slot,
        work,
        (touch_store, revisions),
    ) {
        return Some(unproved(
            TailStart::Known(current),
            Some(head.state_id),
            work.exhausted(),
        ));
    }
    None
}

/// The cached touch result of each delta state and touch mode.
type TouchCache = FastMap<(*const AsmDeltaState, bool), CachedStateTouch>;

struct GapContext<'a, 'b, 'h> {
    histories: &'a [AsmHistory],
    states: &'a HashMap<i64, Option<&'a AsmDeltaState>>,
    touch_store: &'a mut TouchStore<'b, 'h>,
    revisions: &'a mut Option<Revisions<'h>>,
}

/// The first state of `body`'s history that changes the body, that no
/// projected feature outputting the body places, and that a state placed by
/// such a feature follows. Returns the nearest earlier placed state, the
/// state, and the feature that places the earlier state.
fn interior_gap<'h>(
    changes: &[Change<'_>],
    (history_index, history): (usize, &'h AsmHistory),
    (body, slot, work): (&BodyId, i64, &WorkBudget),
    GapContext {
        histories,
        states,
        touch_store,
        revisions,
    }: GapContext<'_, '_, 'h>,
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
        if changed_after_with_store(
            history,
            histories,
            states,
            (previous, state.state_id),
            slot,
            work,
            (touch_store, revisions),
        ) {
            pending = Some((*start, state.state_id, feature.clone()));
        }
    }
    None
}

enum CachedStateTouch {
    NoChange,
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
    let states = crate::history_records::states::history_state_index(history);
    let mut touch_cache = FastMap::default();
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

#[cfg(test)]
fn changed_after_with_cache<'a>(
    history: &'a AsmHistory,
    histories: &[AsmHistory],
    states: &HashMap<i64, Option<&AsmDeltaState>>,
    pair: (i64, i64),
    body: i64,
    work: &WorkBudget,
    (touch_cache, revisions): (&mut TouchCache, &mut Revisions<'a>),
) -> bool {
    let mut touch_store = TouchStore::Local(touch_cache);
    let mut lazy = None;
    let changed = changed_after_with_store(
        history,
        histories,
        states,
        pair,
        body,
        work,
        (&mut touch_store, &mut lazy),
    );
    if let Some(used) = lazy {
        *revisions = used;
    }
    changed
}

fn changed_after_with_store<'h>(
    history: &'h AsmHistory,
    histories: &[AsmHistory],
    states: &HashMap<i64, Option<&AsmDeltaState>>,
    (previous, current): (i64, i64),
    body: i64,
    work: &WorkBudget,
    (touch_store, revisions): (&mut TouchStore<'_, 'h>, &mut Option<Revisions<'h>>),
) -> bool {
    if !work.charge_by(work_units(history.states().len())) {
        return true;
    }
    if current == previous
        || histories
            .iter()
            .filter(|item| item.id == history.id)
            .count()
            != 1
    {
        return true;
    }
    // The tail needs only the validated interval, not transient output bodies.
    let nodes = &revisions
        .get_or_insert_with(|| Revisions::new(history))
        .nodes;
    let mut chain = Vec::new();
    let mut cursor = current;
    while cursor != previous {
        let Some(Some(state)) = states.get(&cursor) else {
            return true;
        };
        let Some(predecessor) = state.transition.as_ref().and_then(|t| t.previous_state_id) else {
            return true;
        };
        if chain.len() >= states.len()
            || state
                .next_ref
                .and_then(|node| nodes.get(&node).copied().flatten())
                != Some(predecessor)
        {
            return true;
        }
        chain.push(*state);
        cursor = predecessor;
    }
    if !matches!(states.get(&previous), Some(Some(_))) {
        return true;
    }
    // Walk oldest first: each state then materializes from the one before.
    for state in chain.into_iter().rev() {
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
        let revs = revisions.get_or_insert_with(|| Revisions::new(history));
        // Each body pays for the transition and advances the revision replay.
        if attribute_only(before, state, work, revs) {
            continue;
        }
        for (target_state, deleted) in [(state, false), (before, true)] {
            if !work.charge_by(1) {
                return true;
            }
            let cached = match touch_store.get_cached(state, deleted) {
                Some(entry) => entry,
                None => {
                    let changed = super::body_closures::changed_topology_family_refs(
                        &transition.topology,
                        deleted,
                    );
                    let computed = if changed.is_empty() {
                        CachedStateTouch::NoChange
                    } else if let Some((left_opt, right_opt)) = touch_store.pair(before, state) {
                        let target_opt = if deleted { left_opt } else { right_opt };
                        let Some(topology) = target_opt else {
                            return true;
                        };
                        let Some(slots) = topology_slots(topology) else {
                            work.exhaust();
                            return true;
                        };
                        if !work.charge_by(work_units(slots)) {
                            return true;
                        }
                        let revs = revisions.get_or_insert_with(|| Revisions::new(history));
                        let bodies = super::body_closures::bodies_touching(topology, &[&changed])
                            .and_then(|touched| touched.into_iter().next())
                            .map(|bodies| {
                                if let (Some(left), Some(right)) = (left_opt, right_opt) {
                                    changed_bodies_with_topos(
                                        history,
                                        (before, state),
                                        (left, right),
                                        bodies,
                                        work,
                                        revs,
                                    )
                                } else {
                                    bodies
                                }
                            });
                        if work.exhausted() {
                            return true;
                        }
                        CachedStateTouch::Touched(bodies)
                    } else {
                        let Some(topology) = history.topology(target_state) else {
                            return true;
                        };
                        let Some(slots) = topology_slots(&topology) else {
                            work.exhaust();
                            return true;
                        };
                        if !work.charge_by(work_units(slots)) {
                            return true;
                        }
                        let revs = revisions.get_or_insert_with(|| Revisions::new(history));
                        let bodies = super::body_closures::bodies_touching(&topology, &[&changed])
                            .and_then(|touched| touched.into_iter().next())
                            .map(|bodies| {
                                changed_bodies(history, before, state, bodies, work, revs)
                            });
                        if work.exhausted() {
                            return true;
                        }
                        CachedStateTouch::Touched(bodies)
                    };
                    touch_store.insert_cached(state, deleted, computed);
                    match touch_store.get_cached(state, deleted) {
                        Some(entry) => entry,
                        None => return true,
                    }
                }
            };
            match cached {
                CachedStateTouch::NoChange => {}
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
fn changed_bodies_with_topos(
    history: &AsmHistory,
    (before, after): (&AsmDeltaState, &AsmDeltaState),
    (left, right): (&AsmHistoricalTopology, &AsmHistoricalTopology),
    bodies: Vec<i64>,
    work: &WorkBudget,
    revisions: &mut Revisions<'_>,
) -> Vec<i64> {
    if bodies.is_empty() {
        return bodies;
    }
    let Some(archive) = history.tail_records() else {
        return bodies;
    };
    let mut pair = StatePair {
        before,
        after,
        archive,
        cost: topology_slots(left)
            .and_then(|left| topology_slots(right).and_then(|right| left.checked_add(right))),
        left,
        right,
        left_closures: BodyClosures::new(left),
        right_closures: BodyClosures::new(right),
        max_row_charges: total_row_charges(left, right),
        field_sorted: [None; 22],
    };
    bodies
        .into_iter()
        .filter(|&body| !same_body(&mut pair, body, work, revisions))
        .collect()
}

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
    let (Some(left), Some(right)) = (history.topology(before), history.topology(after)) else {
        return bodies;
    };
    changed_bodies_with_topos(
        history,
        (before, after),
        (&left, &right),
        bodies,
        work,
        revisions,
    )
}

fn total_row_charges(left: &AsmHistoricalTopology, right: &AsmHistoricalTopology) -> Option<usize> {
    let lens = [
        left.body_regions
            .len()
            .checked_add(right.body_regions.len())?,
        left.region_shells
            .len()
            .checked_add(right.region_shells.len())?,
        left.shell_faces
            .len()
            .checked_add(right.shell_faces.len())?,
        left.shell_wire_edges
            .len()
            .checked_add(right.shell_wire_edges.len())?,
        left.shell_free_vertices
            .len()
            .checked_add(right.shell_free_vertices.len())?,
        left.face_loops.len().checked_add(right.face_loops.len())?,
        left.loop_coedges
            .len()
            .checked_add(right.loop_coedges.len())?,
        left.coedge_topology
            .len()
            .checked_add(right.coedge_topology.len())?,
        left.edge_vertices
            .len()
            .checked_add(right.edge_vertices.len())?,
        left.face_surfaces
            .len()
            .checked_add(right.face_surfaces.len())?,
        left.face_senses
            .len()
            .checked_add(right.face_senses.len())?,
        left.edge_curves
            .len()
            .checked_add(right.edge_curves.len())?,
        left.coedge_pcurves
            .len()
            .checked_add(right.coedge_pcurves.len())?,
        left.vertex_points
            .len()
            .checked_add(right.vertex_points.len())?,
        left.point_positions
            .len()
            .checked_add(right.point_positions.len())?,
        left.surface_radii
            .len()
            .checked_add(right.surface_radii.len())?,
        left.surface_cylinders
            .len()
            .checked_add(right.surface_cylinders.len())?,
        left.surface_planes
            .len()
            .checked_add(right.surface_planes.len())?,
        left.surface_axes
            .len()
            .checked_add(right.surface_axes.len())?,
        left.curve_axes.len().checked_add(right.curve_axes.len())?,
        left.edge_samples
            .len()
            .checked_add(right.edge_samples.len())?,
        left.face_samples
            .len()
            .checked_add(right.face_samples.len())?,
    ];
    lens.into_iter().try_fold(0usize, usize::checked_add)
}

fn gallop_partition_point<T>(slice: &[T], mut pred: impl FnMut(&T) -> bool) -> usize {
    if slice.is_empty() || !pred(&slice[0]) {
        return 0;
    }
    let mut lo = 0usize;
    let mut step = 1usize;
    while let Some(hi) = lo.checked_add(step).filter(|&hi| hi < slice.len()) {
        if !pred(&slice[hi]) {
            return lo + 1 + slice[lo + 1..hi].partition_point(pred);
        }
        lo = hi;
        step = step.checked_mul(2).unwrap_or(slice.len());
    }
    lo + 1 + slice[lo + 1..].partition_point(pred)
}

fn next_match_pos<T>(
    rows: &[T],
    start: usize,
    remaining_slots: &[i64],
    key: impl Fn(&T) -> i64,
) -> Option<usize> {
    let mut cursor = start;
    for &slot in remaining_slots {
        if cursor >= rows.len() {
            return None;
        }
        let pos = cursor + gallop_partition_point(&rows[cursor..], |row| key(row) < slot);
        if pos < rows.len() && key(&rows[pos]) == slot {
            return Some(pos + 1);
        }
        cursor = pos;
    }
    None
}

fn sorted_rows_equal<T: PartialEq>(
    left: &[T],
    right: &[T],
    slots: &[i64],
    key: impl Fn(&T) -> i64,
    work: &WorkBudget,
) -> bool {
    let mut l_cursor = 0usize;
    let mut r_cursor = 0usize;
    for (slot_idx, &slot) in slots.iter().enumerate() {
        let ls = l_cursor + gallop_partition_point(&left[l_cursor..], |row| key(row) < slot);
        let le = ls + gallop_partition_point(&left[ls..], |row| key(row) == slot);
        let rs = r_cursor + gallop_partition_point(&right[r_cursor..], |row| key(row) < slot);
        let re = rs + gallop_partition_point(&right[rs..], |row| key(row) == slot);
        let l_slice = &left[ls..le];
        let r_slice = &right[rs..re];
        if l_slice.len() != r_slice.len() || l_slice != r_slice {
            let common = l_slice
                .iter()
                .zip(r_slice)
                .position(|(a, b)| a != b)
                .unwrap_or_else(|| l_slice.len().min(r_slice.len()));
            let l_used = if common < l_slice.len() {
                ls + common + 1
            } else {
                next_match_pos(left, le, &slots[slot_idx + 1..], &key).unwrap_or(left.len())
            };
            let r_used = if common < r_slice.len() {
                rs + common + 1
            } else {
                next_match_pos(right, re, &slots[slot_idx + 1..], &key).unwrap_or(right.len())
            };
            // discarded-value: caller checked work.remaining() > max_row_charges, and false ends same_body.
            let _ = work.charge_by(l_used + r_used);
            return false;
        }
        l_cursor = le;
        r_cursor = re;
    }
    work.charge_by(left.len() + right.len())
}

/// Two states of a history, with the closure indexes of their topologies.
struct StatePair<'s> {
    before: &'s AsmDeltaState,
    after: &'s AsmDeltaState,
    archive: &'s FastMap<i64, TailRecord>,
    /// The slots of both topologies.
    cost: Option<usize>,
    left: &'s AsmHistoricalTopology,
    right: &'s AsmHistoricalTopology,
    left_closures: BodyClosures<'s>,
    right_closures: BodyClosures<'s>,
    max_row_charges: Option<usize>,
    field_sorted: [Option<bool>; 22],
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
        max_row_charges,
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
    let can_probe = max_row_charges.is_some_and(|total| work.remaining() > total);
    macro_rules! rows {
        ($idx:expr, $field:ident, $key:ident) => {{
            let equal = if can_probe {
                let sorted = *pair.field_sorted[$idx].get_or_insert_with(|| {
                    left.$field.is_sorted_by_key(|row| row.$key)
                        && right.$field.is_sorted_by_key(|row| row.$key)
                });
                if sorted {
                    sorted_rows_equal(
                        &left.$field,
                        &right.$field,
                        &left_slots,
                        |row| row.$key,
                        work,
                    )
                } else {
                    !left
                        .$field
                        .iter()
                        .filter(|row| {
                            work.charge_by(1) && left_slots.binary_search(&row.$key).is_ok()
                        })
                        .ne(right.$field.iter().filter(|row| {
                            work.charge_by(1) && right_slots.binary_search(&row.$key).is_ok()
                        }))
                }
            } else {
                !left
                    .$field
                    .iter()
                    .filter(|row| work.charge_by(1) && left_slots.binary_search(&row.$key).is_ok())
                    .ne(right.$field.iter().filter(|row| {
                        work.charge_by(1) && right_slots.binary_search(&row.$key).is_ok()
                    }))
            };
            if !equal {
                return false;
            }
        }};
    }
    rows!(0, body_regions, owner_ref);
    rows!(1, region_shells, owner_ref);
    rows!(2, shell_faces, owner_ref);
    rows!(3, shell_wire_edges, owner_ref);
    rows!(4, shell_free_vertices, owner_ref);
    rows!(5, face_loops, owner_ref);
    rows!(6, loop_coedges, owner_ref);
    rows!(7, coedge_topology, coedge);
    rows!(8, edge_vertices, edge);
    rows!(9, face_surfaces, entity);
    rows!(10, face_senses, face);
    rows!(11, edge_curves, entity);
    rows!(12, coedge_pcurves, entity);
    rows!(13, vertex_points, entity);
    rows!(14, point_positions, point);
    rows!(15, surface_radii, surface);
    rows!(16, surface_cylinders, surface);
    rows!(17, surface_planes, surface);
    rows!(18, surface_axes, surface);
    rows!(19, curve_axes, curve);
    rows!(20, edge_samples, edge);
    rows!(21, face_samples, face);
    let lookup = |versions: Option<StateRevisions<'_>>, topology: &AsmHistoricalTopology| {
        left_slots
            .iter()
            .map(|slot| {
                work.charge_by(1);
                versions
                    .filter(|_| topology.has_slot(*slot))
                    .and_then(|versions| versions.get(*slot).copied())
            })
            .collect::<Vec<_>>()
    };
    let older = lookup(revisions.at(before, work), left);
    let newer = lookup(revisions.after(before, after, work), right);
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
    let crate::history_records::AsmHistoricalTopologyDelta {
        bodies,
        regions,
        shells,
        faces,
        loops,
        coedges,
        edges,
        vertices,
        points,
        surfaces,
        curves,
        pcurves,
    } = &transition.topology;
    let empty = crate::history_records::AsmHistoricalEntityDelta::default();
    if !bodies.inserted.is_empty()
        || !bodies.deleted.is_empty()
        || [
            regions, shells, faces, loops, coedges, edges, vertices, points, surfaces, curves,
            pcurves,
        ]
        .into_iter()
        .any(|delta| delta != &empty)
    {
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
    let lookup = |versions: StateRevisions<'_>, slots: &[i64]| {
        slots
            .iter()
            .map(|slot| {
                versions
                    .get(*slot)
                    .and_then(|revision| cached.get(revision))
            })
            .collect::<Vec<_>>()
    };
    let Some((old_updated, old_deleted)) = revisions
        .at(before, work)
        .map(|old| (lookup(old, &records.updated), lookup(old, &records.deleted)))
    else {
        return false;
    };
    let Some((new_updated, new_inserted)) = revisions.after(before, after, work).map(|new| {
        (
            lookup(new, &records.updated),
            lookup(new, &records.inserted),
        )
    }) else {
        return false;
    };
    let updated = (bodies.updated.len() > 8).then(|| {
        bodies
            .updated
            .iter()
            .copied()
            .collect::<std::collections::HashSet<_>>()
    });
    for ((slot, left), right) in records.updated.iter().zip(old_updated).zip(new_updated) {
        let (Some(left), Some(right)) = (left, right) else {
            return false;
        };
        if updated
            .as_ref()
            .map_or_else(|| bodies.updated.contains(slot), |set| set.contains(slot))
        {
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
/// oldest first.
///
/// A request pays for a replay that holds one state at a time: from the state
/// last asked for, or from the oldest state when the request is for an older
/// one. `charged` counts the states that this replay has paid for. What the
/// maps hold changes no charge.
struct Revisions<'h> {
    nodes: FastMap<i64, Option<i64>>,
    history: &'h AsmHistory,
    ranks: FastMap<*const AsmDeltaState, usize>,
    order: Vec<usize>,
    /// The work to replay the state of each rank, `None` without a transition.
    costs: Vec<Option<usize>>,
    charged: usize,
    /// The states that `versions` holds.
    applied: usize,
    versions: FastMap<i64, i64>,
    ahead: Option<RevisionChanges>,
}

/// The revision of each slot that the states of rank `first..end` change,
/// `None` for a slot they delete.
struct RevisionChanges {
    first: usize,
    end: usize,
    slots: FastMap<i64, Option<i64>>,
}

/// The record revision of each slot after one state.
#[derive(Clone, Copy)]
struct StateRevisions<'r> {
    versions: &'r FastMap<i64, i64>,
    ahead: Option<&'r FastMap<i64, Option<i64>>>,
}

impl<'r> StateRevisions<'r> {
    fn get(self, slot: i64) -> Option<&'r i64> {
        match self.ahead.and_then(|ahead| ahead.get(&slot)) {
            Some(changed) => changed.as_ref(),
            None => self.versions.get(&slot),
        }
    }
}

impl<'h> Revisions<'h> {
    fn new(history: &'h AsmHistory) -> Self {
        let mut nodes = FastMap::default();
        for state in history.states() {
            nodes
                .entry(state.node_index)
                .and_modify(|entry| *entry = None)
                .or_insert(Some(state.state_id));
        }
        let order = history.states_oldest_first().unwrap_or_default();
        let ranks = order
            .iter()
            .enumerate()
            .filter_map(|(rank, &index)| {
                Some((std::ptr::from_ref(history.states().get(index)?), rank))
            })
            .collect();
        let costs = order
            .iter()
            .map(|&index| {
                let delta = history.states().get(index)?.transition.as_ref()?;
                Some(work_units(
                    delta.records.deleted.len() + delta.record_revisions.len(),
                ))
            })
            .collect();
        Self {
            history,
            ranks,
            order,
            costs,
            charged: 0,
            applied: 0,
            versions: FastMap::default(),
            ahead: None,
            nodes,
        }
    }

    fn transition(&self, rank: usize) -> Option<&'h AsmHistoricalTransition> {
        let index = *self.order.get(rank)?;
        self.history.states().get(index)?.transition.as_ref()
    }

    /// Pays for a request for the state of rank `rank`. `None` when a state up
    /// to it has no transition or `work` runs out; the states before that one
    /// stay paid.
    fn charge(&mut self, rank: usize, work: &WorkBudget) -> Option<()> {
        if self.charged > rank + 1 {
            self.charged = 0;
        }
        while self.charged <= rank {
            let cost = (*self.costs.get(self.charged)?)?;
            if !work.charge_by(cost) {
                return None;
            }
            self.charged += 1;
        }
        Some(())
    }

    /// Brings `versions` to the state of rank `rank`, which is paid for.
    fn replay(&mut self, rank: usize) -> Option<()> {
        if self.applied > rank + 1 {
            self.applied = 0;
            self.versions.clear();
        }
        while self.applied <= rank {
            if let Some(ahead) = self
                .ahead
                .take_if(|ahead| ahead.first == self.applied && ahead.end <= rank + 1)
            {
                for (slot, revision) in ahead.slots {
                    match revision {
                        Some(revision) => self.versions.insert(slot, revision),
                        None => self.versions.remove(&slot),
                    };
                }
                self.applied = ahead.end;
                continue;
            }
            let delta = self.transition(self.applied)?;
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
        Some(())
    }

    /// The revisions after `state`. `None` when `state` is not in the chain,
    /// a state up to it has no transition, or `work` runs out.
    fn at(&mut self, state: &AsmDeltaState, work: &WorkBudget) -> Option<StateRevisions<'_>> {
        let rank = *self.ranks.get(&std::ptr::from_ref(state))?;
        self.charge(rank, work)?;
        self.replay(rank)?;
        Some(StateRevisions {
            versions: &self.versions,
            ahead: None,
        })
    }

    /// The revisions after `state`, held as the changes since `before`, so
    /// that a later request for `before` replays nothing. The result and the
    /// charges are those of [`Self::at`] for `state`.
    fn after(
        &mut self,
        before: &AsmDeltaState,
        state: &AsmDeltaState,
        work: &WorkBudget,
    ) -> Option<StateRevisions<'_>> {
        let rank = *self.ranks.get(&std::ptr::from_ref(state))?;
        let Some(before) = self
            .ranks
            .get(&std::ptr::from_ref(before))
            .copied()
            .filter(|before| *before < rank)
        else {
            return self.at(state, work);
        };
        self.charge(rank, work)?;
        self.replay(before)?;
        let (first, end) = (before + 1, rank + 1);
        if !self
            .ahead
            .as_ref()
            .is_some_and(|ahead| ahead.first == first && ahead.end == end)
        {
            let mut slots = FastMap::default();
            for rank in first..end {
                let delta = self.transition(rank)?;
                slots.extend(delta.records.deleted.iter().map(|slot| (*slot, None)));
                slots.extend(
                    delta
                        .record_revisions
                        .iter()
                        .map(|row| (row.entity_ref, Some(row.record_ref))),
                );
            }
            self.ahead = Some(RevisionChanges { first, end, slots });
        }
        Some(StateRevisions {
            versions: &self.versions,
            ahead: self.ahead.as_ref().map(|ahead| &ahead.slots),
        })
    }
}

pub(crate) fn losses(found: &BodyHistoryTails, definitions: &[ProductDefinition]) -> Vec<LossNote> {
    let mut losses = Vec::new();
    for (body, feature) in &found.unread {
        losses.push(F3dLossCode::FeatureBodyHistoryUnread.note(format!(
            "No single decoded history holds body {body}; changes after feature {feature} are not checked."
        )));
    }
    let mut owners = HashMap::new();
    if !found.tails.is_empty() {
        for (index, definition) in definitions.iter().enumerate() {
            for body in &definition.bodies {
                let owner = owners.entry(body).or_insert(Some(index));
                if *owner != Some(index) {
                    *owner = None;
                }
            }
        }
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
        let ownership = match owners.get(&tail.body) {
            Some(Some(index)) => {
                format!(
                    " Product definition {} holds the body.",
                    definitions[*index].id
                )
            }
            first => {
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
