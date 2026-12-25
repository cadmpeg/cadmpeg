// SPDX-License-Identifier: Apache-2.0
//! The body changes after the last feature that states a result.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::decode::{work_units, WorkBudget};
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::report::loss::LossNote;

use super::body_closures::{BodyClosures, WalkedClosures};
use crate::history_records::chain::{gallop_partition_point, SlidingTopologies};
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
    topology
        .families()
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
            Schedule::at_once(workers).map(groups.len(), |g| {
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
    let chunk_count = workers.min(12).min(transitions.len() / 2).max(1);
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
        let results =
            Schedule::at_once(cadmpeg_core::parallelism()).map(chunks.len(), |chunk_idx| {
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
                let mut closures = WalkedClosures::default();
                let mut cached_left: Option<(usize, CachedBodyClosures)> = None;
                let mut entries: Vec<(usize, bool, CachedStateTouch)> = Vec::new();
                for &(pos, state_index, before_index) in chunks[chunk_idx] {
                    let before = &state_slice[before_index];
                    let state = &state_slice[state_index];
                    let Some(transition) = state.transition.as_ref() else {
                        continue;
                    };
                    let revs = revisions.get_or_insert_with(|| Revisions::new(history));
                    if attribute_only(before, state, &local, revs) {
                        for deleted in [false, true] {
                            entries.push((state_index, deleted, CachedStateTouch::NoChange));
                        }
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
                                if step_tr.previous_state_id
                                    != Some(state_slice[step_prev].state_id)
                                    || step_tr.apply_topology_without_envelopes(&mut topo).is_err()
                                {
                                    ok = false;
                                    break;
                                }
                                closures.pass(Some(step_prev), step_curr, step_tr, &topo);
                                if let Some((at, ref mut c)) = cached_left {
                                    if at == step_prev {
                                        c.advance(step_tr);
                                        cached_left = Some((step_curr, std::mem::take(c)));
                                    } else {
                                        cached_left = None;
                                    }
                                }
                            }
                            if ok {
                                Some(topo)
                            } else {
                                cached_left = None;
                                history.topology(before).map(|arc| (*arc).clone())
                            }
                        }
                        _ => {
                            cached_left = None;
                            history.topology(before).map(|arc| (*arc).clone())
                        }
                    };
                    let Some(mut left_topo) = left_opt else {
                        continue;
                    };
                    let [lost, gained] = [true, false].map(|deleted| {
                        super::body_closures::changed_topology_family_refs(
                            &transition.topology,
                            deleted,
                        )
                    });
                    if lost.is_empty() && gained.is_empty() {
                        entries.push((state_index, false, CachedStateTouch::NoChange));
                        entries.push((state_index, true, CachedStateTouch::NoChange));
                        if transition
                            .apply_topology_without_envelopes(&mut left_topo)
                            .is_ok()
                        {
                            closures.pass(Some(before_index), state_index, transition, &left_topo);
                            if let Some((at, ref mut c)) = cached_left {
                                if at == before_index {
                                    c.advance(transition);
                                    cached_left = Some((state_index, std::mem::take(c)));
                                } else {
                                    cached_left = None;
                                }
                            }
                            prev_topo = Some((pos, left_topo));
                        }
                        continue;
                    }
                    let mut right_topo = left_topo.clone();
                    if transition
                        .apply_topology_without_envelopes(&mut right_topo)
                        .is_err()
                    {
                        continue;
                    }
                    let mut cache = match cached_left.take() {
                        Some((at, c)) if at == before_index => c,
                        _ => CachedBodyClosures::from_topology(&left_topo),
                    };
                    let mut field_sorted = [None; 22];
                    let deleted_bodies = if lost.is_empty() {
                        None
                    } else {
                        let Some(slots) = topology_slots(&left_topo) else {
                            local.exhaust();
                            return None;
                        };
                        if !local.charge_by(work_units(slots)) {
                            return None;
                        }
                        closures
                            .bodies_touching(before_index, &left_topo, &[&lost])
                            .and_then(|touched| touched.into_iter().next())
                    };
                    closures.pass(Some(before_index), state_index, transition, &right_topo);
                    let inserted_bodies = if gained.is_empty() {
                        None
                    } else {
                        let Some(slots) = topology_slots(&right_topo) else {
                            local.exhaust();
                            return None;
                        };
                        if !local.charge_by(work_units(slots)) {
                            return None;
                        }
                        closures
                            .bodies_touching(state_index, &right_topo, &[&gained])
                            .and_then(|touched| touched.into_iter().next())
                    };
                    let mut memo: FastMap<i64, bool> = FastMap::default();
                    let undo = cache.advance_with_undo(transition);
                    for (deleted, changed, bodies_opt) in [
                        (true, &lost, deleted_bodies),
                        (false, &gained, inserted_bodies),
                    ] {
                        let touch = if changed.is_empty() {
                            CachedStateTouch::NoChange
                        } else {
                            let bodies = bodies_opt.map(|bodies| {
                                changed_bodies_with_cached_closures(
                                    (history, before, state),
                                    (&left_topo, &right_topo),
                                    (&cache, &undo, &mut field_sorted),
                                    bodies,
                                    &mut memo,
                                    &local,
                                    revs,
                                )
                            });
                            if local.exhausted() {
                                return None;
                            }
                            CachedStateTouch::Touched(bodies)
                        };
                        entries.push((state_index, deleted, touch));
                    }
                    drop(undo);
                    cached_left = Some((state_index, cache));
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
        if !work.charge_by(1) {
            return true;
        }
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
        if touch_store.get_cached(state, false).is_none() {
            let revs = revisions.get_or_insert_with(|| Revisions::new(history));
            if attribute_only(before, state, work, revs) {
                for deleted in [false, true] {
                    touch_store.insert_cached(state, deleted, CachedStateTouch::NoChange);
                }
            }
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

/// Forward closure maps incrementally maintained across transitions so
/// body-change checks avoid rebuilding two fresh [`BodyClosures`] indexes on
/// every changed step. Falls back to fresh [`BodyClosures`] whenever an index
/// misses a required relation or carrier.
#[derive(Default)]
struct ClosureUndo {
    body_regions: FastMap<i64, Option<Vec<i64>>>,
    region_shells: FastMap<i64, Option<Vec<i64>>>,
    shell_faces: FastMap<i64, Option<Vec<i64>>>,
    shell_wire_edges: FastMap<i64, Option<Vec<i64>>>,
    shell_free_vertices: FastMap<i64, Option<Vec<i64>>>,
    face_loops: FastMap<i64, Option<Vec<i64>>>,
    loop_coedges: FastMap<i64, Option<Vec<i64>>>,
    coedges: FastMap<i64, Option<i64>>,
    edges: FastMap<i64, Option<[i64; 2]>>,
    face_surfaces: FastMap<i64, Option<i64>>,
    edge_curves: FastMap<i64, Option<i64>>,
    coedge_pcurves: FastMap<i64, Option<i64>>,
    vertex_points: FastMap<i64, Option<i64>>,
}

fn get_with_undo<'a, V>(
    current: &'a FastMap<i64, V>,
    undo: &'a FastMap<i64, Option<V>>,
    key: i64,
) -> Option<&'a V> {
    if let Some(old) = undo.get(&key) {
        old.as_ref()
    } else {
        current.get(&key)
    }
}

#[derive(Default)]
struct CachedBodyClosures {
    body_regions: FastMap<i64, Vec<i64>>,
    region_shells: FastMap<i64, Vec<i64>>,
    shell_faces: FastMap<i64, Vec<i64>>,
    shell_wire_edges: FastMap<i64, Vec<i64>>,
    shell_free_vertices: FastMap<i64, Vec<i64>>,
    face_loops: FastMap<i64, Vec<i64>>,
    loop_coedges: FastMap<i64, Vec<i64>>,
    coedges: FastMap<i64, i64>,
    edges: FastMap<i64, [i64; 2]>,
    face_surfaces: FastMap<i64, i64>,
    edge_curves: FastMap<i64, i64>,
    coedge_pcurves: FastMap<i64, i64>,
    vertex_points: FastMap<i64, i64>,
}

impl CachedBodyClosures {
    fn from_topology(topology: &AsmHistoricalTopology) -> Self {
        let mut out = Self::default();
        let seed_rel = |rows: &crate::history_records::SharedVec<
            crate::history_records::AsmHistoricalRelation,
        >,
                        map: &mut FastMap<i64, Vec<i64>>| {
            map.reserve(rows.len());
            for row in rows {
                map.insert(row.owner_ref, row.member_refs.clone());
            }
        };
        seed_rel(&topology.body_regions, &mut out.body_regions);
        seed_rel(&topology.region_shells, &mut out.region_shells);
        seed_rel(&topology.shell_faces, &mut out.shell_faces);
        seed_rel(&topology.shell_wire_edges, &mut out.shell_wire_edges);
        seed_rel(&topology.shell_free_vertices, &mut out.shell_free_vertices);
        seed_rel(&topology.face_loops, &mut out.face_loops);
        seed_rel(&topology.loop_coedges, &mut out.loop_coedges);
        out.coedges.reserve(topology.coedge_topology.len());
        for row in &topology.coedge_topology {
            out.coedges.entry(row.coedge).or_insert(row.edge);
        }
        out.edges.reserve(topology.edge_vertices.len());
        for row in &topology.edge_vertices {
            out.edges
                .entry(row.edge)
                .or_insert([row.start_vertex, row.end_vertex]);
        }
        out.face_surfaces.reserve(topology.face_surfaces.len());
        for row in &topology.face_surfaces {
            out.face_surfaces.entry(row.entity).or_insert(row.carrier);
        }
        out.edge_curves.reserve(topology.edge_curves.len());
        for row in &topology.edge_curves {
            if let Some(carrier) = row.carrier {
                out.edge_curves.entry(row.entity).or_insert(carrier);
            }
        }
        out.coedge_pcurves.reserve(topology.coedge_pcurves.len());
        for row in &topology.coedge_pcurves {
            if let Some(carrier) = row.carrier {
                out.coedge_pcurves.entry(row.entity).or_insert(carrier);
            }
        }
        out.vertex_points.reserve(topology.vertex_points.len());
        for row in &topology.vertex_points {
            out.vertex_points.entry(row.entity).or_insert(row.carrier);
        }
        out
    }

    fn apply_rel_undo(
        map: &mut FastMap<i64, Vec<i64>>,
        undo: &mut FastMap<i64, Option<Vec<i64>>>,
        delta: &crate::history_records::AsmHistoricalRowDelta<
            crate::history_records::AsmHistoricalRelation,
        >,
    ) {
        for &removed in &delta.removed {
            let old = map.remove(&removed);
            undo.entry(removed).or_insert(old);
        }
        for row in &delta.set {
            let old = map.insert(row.owner_ref, row.member_refs.clone());
            undo.entry(row.owner_ref).or_insert(old);
        }
    }

    fn apply_map_undo<V>(
        map: &mut FastMap<i64, V>,
        undo: &mut FastMap<i64, Option<V>>,
        removed: &[i64],
        set: impl IntoIterator<Item = (i64, V)>,
    ) {
        for &key in removed {
            let old = map.remove(&key);
            undo.entry(key).or_insert(old);
        }
        for (key, value) in set {
            let old = map.insert(key, value);
            undo.entry(key).or_insert(old);
        }
    }

    fn apply_optional_map_undo(
        map: &mut FastMap<i64, i64>,
        undo: &mut FastMap<i64, Option<i64>>,
        removed: &[i64],
        set: impl IntoIterator<Item = (i64, Option<i64>)>,
    ) {
        for &key in removed {
            let old = map.remove(&key);
            undo.entry(key).or_insert(old);
        }
        for (key, value) in set {
            let old = match value {
                Some(carrier) => map.insert(key, carrier),
                None => map.remove(&key),
            };
            undo.entry(key).or_insert(old);
        }
    }

    fn advance_with_undo(&mut self, transition: &AsmHistoricalTransition) -> ClosureUndo {
        let mut undo = ClosureUndo::default();
        let rows = &transition.rows;
        Self::apply_rel_undo(
            &mut self.body_regions,
            &mut undo.body_regions,
            &rows.body_regions,
        );
        Self::apply_rel_undo(
            &mut self.region_shells,
            &mut undo.region_shells,
            &rows.region_shells,
        );
        Self::apply_rel_undo(
            &mut self.shell_faces,
            &mut undo.shell_faces,
            &rows.shell_faces,
        );
        Self::apply_rel_undo(
            &mut self.shell_wire_edges,
            &mut undo.shell_wire_edges,
            &rows.shell_wire_edges,
        );
        Self::apply_rel_undo(
            &mut self.shell_free_vertices,
            &mut undo.shell_free_vertices,
            &rows.shell_free_vertices,
        );
        Self::apply_rel_undo(&mut self.face_loops, &mut undo.face_loops, &rows.face_loops);
        Self::apply_rel_undo(
            &mut self.loop_coedges,
            &mut undo.loop_coedges,
            &rows.loop_coedges,
        );
        Self::apply_map_undo(
            &mut self.coedges,
            &mut undo.coedges,
            &rows.coedge_topology.removed,
            rows.coedge_topology.set.iter().map(|r| (r.coedge, r.edge)),
        );
        Self::apply_map_undo(
            &mut self.edges,
            &mut undo.edges,
            &rows.edge_vertices.removed,
            rows.edge_vertices
                .set
                .iter()
                .map(|r| (r.edge, [r.start_vertex, r.end_vertex])),
        );
        Self::apply_map_undo(
            &mut self.face_surfaces,
            &mut undo.face_surfaces,
            &rows.face_surfaces.removed,
            rows.face_surfaces.set.iter().map(|r| (r.entity, r.carrier)),
        );
        Self::apply_optional_map_undo(
            &mut self.edge_curves,
            &mut undo.edge_curves,
            &rows.edge_curves.removed,
            rows.edge_curves.set.iter().map(|r| (r.entity, r.carrier)),
        );
        Self::apply_optional_map_undo(
            &mut self.coedge_pcurves,
            &mut undo.coedge_pcurves,
            &rows.coedge_pcurves.removed,
            rows.coedge_pcurves
                .set
                .iter()
                .map(|r| (r.entity, r.carrier)),
        );
        Self::apply_map_undo(
            &mut self.vertex_points,
            &mut undo.vertex_points,
            &rows.vertex_points.removed,
            rows.vertex_points.set.iter().map(|r| (r.entity, r.carrier)),
        );
        undo
    }

    fn apply_rel(
        map: &mut FastMap<i64, Vec<i64>>,
        delta: &crate::history_records::AsmHistoricalRowDelta<
            crate::history_records::AsmHistoricalRelation,
        >,
    ) {
        for &removed in &delta.removed {
            map.remove(&removed);
        }
        for row in &delta.set {
            map.insert(row.owner_ref, row.member_refs.clone());
        }
    }

    fn advance(&mut self, transition: &AsmHistoricalTransition) {
        let rows = &transition.rows;
        Self::apply_rel(&mut self.body_regions, &rows.body_regions);
        Self::apply_rel(&mut self.region_shells, &rows.region_shells);
        Self::apply_rel(&mut self.shell_faces, &rows.shell_faces);
        Self::apply_rel(&mut self.shell_wire_edges, &rows.shell_wire_edges);
        Self::apply_rel(&mut self.shell_free_vertices, &rows.shell_free_vertices);
        Self::apply_rel(&mut self.face_loops, &rows.face_loops);
        Self::apply_rel(&mut self.loop_coedges, &rows.loop_coedges);
        for &removed in &rows.coedge_topology.removed {
            self.coedges.remove(&removed);
        }
        for row in &rows.coedge_topology.set {
            self.coedges.insert(row.coedge, row.edge);
        }
        for &removed in &rows.edge_vertices.removed {
            self.edges.remove(&removed);
        }
        for row in &rows.edge_vertices.set {
            self.edges
                .insert(row.edge, [row.start_vertex, row.end_vertex]);
        }
        for &removed in &rows.face_surfaces.removed {
            self.face_surfaces.remove(&removed);
        }
        for row in &rows.face_surfaces.set {
            self.face_surfaces.insert(row.entity, row.carrier);
        }
        for &removed in &rows.edge_curves.removed {
            self.edge_curves.remove(&removed);
        }
        for row in &rows.edge_curves.set {
            match row.carrier {
                Some(carrier) => {
                    self.edge_curves.insert(row.entity, carrier);
                }
                None => {
                    self.edge_curves.remove(&row.entity);
                }
            }
        }
        for &removed in &rows.coedge_pcurves.removed {
            self.coedge_pcurves.remove(&removed);
        }
        for row in &rows.coedge_pcurves.set {
            match row.carrier {
                Some(carrier) => {
                    self.coedge_pcurves.insert(row.entity, carrier);
                }
                None => {
                    self.coedge_pcurves.remove(&row.entity);
                }
            }
        }
        for &removed in &rows.vertex_points.removed {
            self.vertex_points.remove(&removed);
        }
        for row in &rows.vertex_points.set {
            self.vertex_points.insert(row.entity, row.carrier);
        }
    }

    fn body_closure_with_undo(
        &self,
        undo: Option<&ClosureUndo>,
        topology: &AsmHistoricalTopology,
        body: i64,
    ) -> Option<Vec<i64>> {
        let mut slots = Vec::new();
        if !topology.bodies.contains(&body) {
            return Some(slots);
        }
        let rel = |map: &'static str, key: i64| -> Option<&[i64]> {
            let v = match (map, undo) {
                ("br", Some(u)) => get_with_undo(&self.body_regions, &u.body_regions, key),
                ("rs", Some(u)) => get_with_undo(&self.region_shells, &u.region_shells, key),
                ("sf", Some(u)) => get_with_undo(&self.shell_faces, &u.shell_faces, key),
                ("swe", Some(u)) => get_with_undo(&self.shell_wire_edges, &u.shell_wire_edges, key),
                ("sfv", Some(u)) => {
                    get_with_undo(&self.shell_free_vertices, &u.shell_free_vertices, key)
                }
                ("fl", Some(u)) => get_with_undo(&self.face_loops, &u.face_loops, key),
                ("lc", Some(u)) => get_with_undo(&self.loop_coedges, &u.loop_coedges, key),
                ("br", None) => self.body_regions.get(&key),
                ("rs", None) => self.region_shells.get(&key),
                ("sf", None) => self.shell_faces.get(&key),
                ("swe", None) => self.shell_wire_edges.get(&key),
                ("sfv", None) => self.shell_free_vertices.get(&key),
                ("fl", None) => self.face_loops.get(&key),
                _ => self.loop_coedges.get(&key),
            };
            v.map(Vec::as_slice)
        };
        let coedge = |k| {
            undo.map_or_else(
                || self.coedges.get(&k),
                |u| get_with_undo(&self.coedges, &u.coedges, k),
            )
            .copied()
        };
        let edge = |k| {
            undo.map_or_else(
                || self.edges.get(&k),
                |u| get_with_undo(&self.edges, &u.edges, k),
            )
            .copied()
        };
        let face_surface = |k| {
            undo.map_or_else(
                || self.face_surfaces.get(&k),
                |u| get_with_undo(&self.face_surfaces, &u.face_surfaces, k),
            )
            .copied()
        };
        let edge_curve = |k| {
            undo.map_or_else(
                || self.edge_curves.get(&k),
                |u| get_with_undo(&self.edge_curves, &u.edge_curves, k),
            )
            .copied()
        };
        let coedge_pcurve = |k| {
            undo.map_or_else(
                || self.coedge_pcurves.get(&k),
                |u| get_with_undo(&self.coedge_pcurves, &u.coedge_pcurves, k),
            )
            .copied()
        };
        let vertex_point = |k| {
            undo.map_or_else(
                || self.vertex_points.get(&k),
                |u| get_with_undo(&self.vertex_points, &u.vertex_points, k),
            )
            .copied()
        };
        slots.push(body);
        for &region in rel("br", body)? {
            slots.push(region);
            for &shell in rel("rs", region)? {
                slots.push(shell);
                let mut shell_edges = Vec::new();
                let mut shell_vertices = Vec::new();
                for &e in rel("swe", shell)? {
                    edge(e)?;
                    shell_edges.push(e);
                }
                for &v in rel("sfv", shell)? {
                    vertex_point(v)?;
                    shell_vertices.push(v);
                }
                for &face in rel("sf", shell)? {
                    slots.push(face);
                    slots.push(face_surface(face)?);
                    for &loop_ in rel("fl", face)? {
                        slots.push(loop_);
                        for &c in rel("lc", loop_)? {
                            slots.push(c);
                            let e = coedge(c)?;
                            edge(e)?;
                            shell_edges.push(e);
                            if let Some(pcurve) = coedge_pcurve(c) {
                                slots.push(pcurve);
                            }
                        }
                    }
                }
                shell_edges.sort_unstable();
                shell_edges.dedup();
                for e in shell_edges {
                    slots.push(e);
                    let [start, end] = edge(e)?;
                    if vertex_point(start).is_none() || vertex_point(end).is_none() {
                        return None;
                    }
                    shell_vertices.push(start);
                    shell_vertices.push(end);
                    if let Some(curve) = edge_curve(e) {
                        slots.push(curve);
                    }
                }
                shell_vertices.sort_unstable();
                shell_vertices.dedup();
                for v in shell_vertices {
                    slots.push(v);
                    slots.push(vertex_point(v)?);
                }
            }
        }
        slots.sort_unstable();
        slots.dedup();
        Some(slots)
    }

    #[cfg(test)]
    fn body_closure(&self, topology: &AsmHistoricalTopology, body: i64) -> Option<Vec<i64>> {
        self.body_closure_with_undo(None, topology, body)
    }
}

fn changed_bodies_with_cached_closures(
    (history, before, after): (&AsmHistory, &AsmDeltaState, &AsmDeltaState),
    (left, right): (&AsmHistoricalTopology, &AsmHistoricalTopology),
    (cache, undo, field_sorted): (&CachedBodyClosures, &ClosureUndo, &mut [Option<bool>; 22]),
    bodies: Vec<i64>,
    memo: &mut FastMap<i64, bool>,
    work: &WorkBudget,
    revisions: &mut Revisions<'_>,
) -> Vec<i64> {
    if bodies.is_empty() {
        return bodies;
    }
    let Some(archive) = history.tail_records() else {
        return bodies;
    };
    let Some(slots) = topology_slots(left)
        .and_then(|left| topology_slots(right).and_then(|right| left.checked_add(right)))
    else {
        work.exhaust();
        return bodies;
    };
    if !work.charge_by(work_units(slots)) {
        return bodies;
    }
    bodies
        .into_iter()
        .filter(|&body| {
            if let Some(&unchanged) = memo.get(&body) {
                return !unchanged;
            }
            let unchanged = same_body_cached(
                (before, after, archive, left, right),
                (cache, undo, field_sorted),
                body,
                work,
                revisions,
            );
            memo.insert(body, unchanged);
            !unchanged
        })
        .collect()
}

fn same_body_cached(
    (before, after, archive, left, right): (
        &AsmDeltaState,
        &AsmDeltaState,
        &FastMap<i64, TailRecord>,
        &AsmHistoricalTopology,
        &AsmHistoricalTopology,
    ),
    (cache, undo, field_sorted): (&CachedBodyClosures, &ClosureUndo, &mut [Option<bool>; 22]),
    body: i64,
    work: &WorkBudget,
    revisions: &mut Revisions<'_>,
) -> bool {
    let closure = |topology: &AsmHistoricalTopology, u: Option<&ClosureUndo>| {
        let slots = cache.body_closure_with_undo(u, topology, body)?;
        if !work.charge_by(work_units(slots.len())) {
            return None;
        }
        Some(slots)
    };
    let (Some(left_slots), Some(right_slots)) = (closure(left, Some(undo)), closure(right, None))
    else {
        return false;
    };
    same_body_slots(
        (before, after, archive, left, right),
        (&left_slots, &right_slots),
        field_sorted,
        work,
        revisions,
    )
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
    let Some(slots) = topology_slots(left)
        .and_then(|left| topology_slots(right).and_then(|right| left.checked_add(right)))
    else {
        work.exhaust();
        return bodies;
    };
    if !work.charge_by(work_units(slots)) {
        return bodies;
    }
    let mut pair = StatePair {
        before,
        after,
        archive,
        left,
        right,
        left_closures: BodyClosures::new(left),
        right_closures: BodyClosures::new(right),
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

/// Whether two tables sorted by `key` hold equal rows for each of `slots`,
/// which are sorted. False where `work` runs out.
fn sorted_rows_equal<T: PartialEq>(
    left: &crate::history_records::SharedVec<T>,
    right: &crate::history_records::SharedVec<T>,
    slots: &[i64],
    key: impl Fn(&T) -> i64,
    work: &WorkBudget,
) -> bool {
    let range = |rows: &crate::history_records::SharedVec<T>,
                 start_page: &mut usize,
                 start_off: &mut usize,
                 slot: i64|
     -> (usize, usize) {
        let pages = rows.pages();
        let prefix = rows.page_prefix();
        if *start_page >= pages.len() {
            return (rows.len(), rows.len());
        }
        let mut p = *start_page;
        let mut off = *start_off;
        if key(&pages[p][pages[p].len() - 1]) < slot {
            p += 1;
            off = 0;
            if p >= pages.len() {
                *start_page = pages.len();
                *start_off = 0;
                return (rows.len(), rows.len());
            }
            p += gallop_partition_point(&pages[p..], |page| key(&page[page.len() - 1]) < slot);
            if p >= pages.len() {
                *start_page = pages.len();
                *start_off = 0;
                return (rows.len(), rows.len());
            }
        }
        let ls_off = off + gallop_partition_point(&pages[p][off..], |row| key(row) < slot);
        let ls = prefix[p] + ls_off;
        let mut ep = p;
        let mut eoff = ls_off;
        while ep < pages.len() {
            let page = &pages[ep];
            let step = gallop_partition_point(&page[eoff..], |row| key(row) == slot);
            eoff += step;
            if eoff < page.len() {
                break;
            }
            ep += 1;
            eoff = 0;
        }
        let le = if ep < pages.len() {
            prefix[ep] + eoff
        } else {
            rows.len()
        };
        *start_page = ep;
        *start_off = eoff;
        (ls, le)
    };
    let (mut lp, mut lo) = (0usize, 0usize);
    let (mut rp, mut ro) = (0usize, 0usize);
    for &slot in slots {
        let (ls, le) = range(left, &mut lp, &mut lo, slot);
        let (rs, re) = range(right, &mut rp, &mut ro, slot);
        if le - ls != re - rs || !work.charge_by(le - ls) {
            return false;
        }
        if !(ls..le).zip(rs..re).all(|(li, ri)| left[li] == right[ri]) {
            return false;
        }
    }
    true
}

/// Two states of a history, with the closure indexes of their topologies.
struct StatePair<'s> {
    before: &'s AsmDeltaState,
    after: &'s AsmDeltaState,
    archive: &'s FastMap<i64, TailRecord>,
    left: &'s AsmHistoricalTopology,
    right: &'s AsmHistoricalTopology,
    left_closures: BodyClosures<'s>,
    right_closures: BodyClosures<'s>,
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
        left,
        right,
        ..
    } = *pair;
    let closure = |topology: &AsmHistoricalTopology, closures: &mut BodyClosures<'_>| {
        let mut slots = Vec::new();
        let bodies = if topology.bodies.contains(&body) {
            crate::history_records::PagedSlots::from(vec![body])
        } else {
            crate::history_records::PagedSlots::default()
        };
        let walked = closures.walk(&bodies, |_, slot| slots.push(slot));
        if !work.charge_by(work_units(slots.len())) {
            return None;
        }
        walked?;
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
    same_body_slots(
        (before, after, archive, left, right),
        (&left_slots, &right_slots),
        &mut pair.field_sorted,
        work,
        revisions,
    )
}

fn same_body_slots(
    (before, after, archive, left, right): (
        &AsmDeltaState,
        &AsmDeltaState,
        &FastMap<i64, TailRecord>,
        &AsmHistoricalTopology,
        &AsmHistoricalTopology,
    ),
    (left_slots, right_slots): (&[i64], &[i64]),
    field_sorted: &mut [Option<bool>; 22],
    work: &WorkBudget,
    revisions: &mut Revisions<'_>,
) -> bool {
    if left_slots != right_slots {
        return false;
    }
    macro_rules! rows {
        ($idx:expr, $field:ident, $key:ident) => {{
            let sorted = *field_sorted[$idx].get_or_insert_with(|| {
                left.$field.is_sorted_by_key(|row| row.$key)
                    && right.$field.is_sorted_by_key(|row| row.$key)
            });
            let equal = if sorted {
                sorted_rows_equal(
                    &left.$field,
                    &right.$field,
                    left_slots,
                    |row| row.$key,
                    work,
                )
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
    let Some([older, newer]) = revisions.pair(before, after, work) else {
        return false;
    };
    let lookup = |versions: StateRevisions<'_>, topology: &AsmHistoricalTopology| {
        left_slots
            .iter()
            .map(|slot| {
                work.charge_by(1);
                topology
                    .has_slot(*slot)
                    .then(|| versions.get(*slot))
                    .flatten()
            })
            .collect::<Vec<_>>()
    };
    let older = lookup(older, left);
    let newer = lookup(newer, right);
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
    let Some([old, new]) = revisions.pair(before, after, work) else {
        return false;
    };
    let lookup = |versions: StateRevisions<'_>, slots: &[i64]| {
        slots
            .iter()
            .map(|slot| {
                versions
                    .get(*slot)
                    .and_then(|revision| cached.get(&revision))
            })
            .collect::<Vec<_>>()
    };
    let old_updated = lookup(old, &records.updated);
    let old_deleted = lookup(old, &records.deleted);
    let new_updated = lookup(new, &records.updated);
    let new_inserted = lookup(new, &records.inserted);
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
/// oldest first. A request for a state older than the last one replays from
/// the oldest state.
struct Revisions<'h> {
    nodes: FastMap<i64, Option<i64>>,
    history: &'h AsmHistory,
    ranks: FastMap<*const AsmDeltaState, usize>,
    order: Vec<usize>,
    applied: usize,
    versions: FastMap<i64, i64>,
}

/// The record revision of each slot after one state: the revisions after an
/// earlier state, and the transition from that state to this one.
#[derive(Clone, Copy)]
struct StateRevisions<'r> {
    versions: &'r FastMap<i64, i64>,
    step: Option<&'r AsmHistoricalTransition>,
}

impl StateRevisions<'_> {
    fn get(self, slot: i64) -> Option<i64> {
        if let Some(step) = self.step {
            let revisions = &step.record_revisions;
            if let Ok(at) = revisions.binary_search_by_key(&slot, |row| row.entity_ref) {
                return Some(revisions[at].record_ref);
            }
            if step.records.deleted.binary_search(&slot).is_ok() {
                return None;
            }
        }
        self.versions.get(&slot).copied()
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
        Self {
            history,
            ranks,
            order,
            applied: 0,
            versions: FastMap::default(),
            nodes,
        }
    }

    /// The revisions after `state`. `None` when `state` is not in the chain,
    /// a state up to it has no transition, or `work` runs out.
    fn at(&mut self, state: &AsmDeltaState, work: &WorkBudget) -> Option<&FastMap<i64, i64>> {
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

    /// The revisions after `before` and after `after`, the next state. `None`
    /// when `after` does not follow `before`, and where [`Self::at`] gives none.
    fn pair<'r>(
        &'r mut self,
        before: &AsmDeltaState,
        after: &'r AsmDeltaState,
        work: &WorkBudget,
    ) -> Option<[StateRevisions<'r>; 2]> {
        let step = after
            .transition
            .as_ref()
            .filter(|step| step.previous_state_id == Some(before.state_id))?;
        let versions = self.at(before, work)?;
        Some([None, Some(step)].map(|step| StateRevisions { versions, step }))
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

#[cfg(test)]
mod cached_closure_tests {
    use super::*;
    use crate::history_records::{
        AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalEdge,
        AsmHistoricalOptionalCarrierBinding, AsmHistoricalRelation,
    };

    fn fresh_closure(topology: &AsmHistoricalTopology, body: i64) -> Option<Vec<i64>> {
        let mut slots = Vec::new();
        let bodies = if topology.bodies.contains(&body) {
            crate::history_records::PagedSlots::from(vec![body])
        } else {
            crate::history_records::PagedSlots::default()
        };
        let mut closures = BodyClosures::new(topology);
        closures.walk(&bodies, |_, slot| slots.push(slot))?;
        slots.sort_unstable();
        slots.dedup();
        Some(slots)
    }

    #[test]
    fn cached_body_closures_match_fresh_body_closures_across_transitions() {
        let t0 = AsmHistoricalTopology {
            bodies: vec![101].into(),
            regions: vec![102].into(),
            shells: vec![103].into(),
            faces: vec![104].into(),
            loops: vec![105].into(),
            coedges: vec![106].into(),
            edges: vec![107].into(),
            vertices: vec![108].into(),
            surfaces: vec![109].into(),
            points: vec![110].into(),
            curves: vec![700].into(),
            pcurves: vec![800].into(),
            body_regions: vec![AsmHistoricalRelation {
                owner_ref: 101,
                member_refs: vec![102],
            }]
            .into(),
            region_shells: vec![AsmHistoricalRelation {
                owner_ref: 102,
                member_refs: vec![103],
            }]
            .into(),
            shell_faces: vec![AsmHistoricalRelation {
                owner_ref: 103,
                member_refs: vec![104],
            }]
            .into(),
            shell_wire_edges: vec![AsmHistoricalRelation {
                owner_ref: 103,
                member_refs: vec![],
            }]
            .into(),
            shell_free_vertices: vec![AsmHistoricalRelation {
                owner_ref: 103,
                member_refs: vec![],
            }]
            .into(),
            face_loops: vec![AsmHistoricalRelation {
                owner_ref: 104,
                member_refs: vec![105],
            }]
            .into(),
            loop_coedges: vec![AsmHistoricalRelation {
                owner_ref: 105,
                member_refs: vec![106],
            }]
            .into(),
            coedge_topology: vec![AsmHistoricalCoedge {
                coedge: 106,
                owner_loop: 105,
                edge: 107,
                next: 106,
                previous: 106,
                radial_next: 106,
            }]
            .into(),
            edge_vertices: vec![AsmHistoricalEdge {
                edge: 107,
                start_vertex: 108,
                end_vertex: 108,
            }]
            .into(),
            face_surfaces: vec![AsmHistoricalCarrierBinding {
                entity: 104,
                carrier: 109,
            }]
            .into(),
            edge_curves: vec![AsmHistoricalOptionalCarrierBinding {
                entity: 107,
                carrier: Some(700),
            }]
            .into(),
            coedge_pcurves: vec![AsmHistoricalOptionalCarrierBinding {
                entity: 106,
                carrier: Some(800),
            }]
            .into(),
            vertex_points: vec![AsmHistoricalCarrierBinding {
                entity: 108,
                carrier: 110,
            }]
            .into(),
            ..Default::default()
        };

        let mut t1 = t0.clone();
        t1.bodies.push(901);
        t1.regions.push(902);
        t1.shells.push(903);
        t1.faces.push(904);
        t1.loops.push(905);
        t1.coedges.push(906);
        t1.edges.push(907);
        t1.vertices.push(908);
        t1.surfaces.push(909);
        t1.points.push(910);
        t1.body_regions.push(AsmHistoricalRelation {
            owner_ref: 901,
            member_refs: vec![902],
        });
        t1.region_shells.push(AsmHistoricalRelation {
            owner_ref: 902,
            member_refs: vec![903],
        });
        t1.shell_faces.push(AsmHistoricalRelation {
            owner_ref: 903,
            member_refs: vec![904],
        });
        t1.shell_wire_edges.push(AsmHistoricalRelation {
            owner_ref: 903,
            member_refs: vec![],
        });
        t1.shell_free_vertices.push(AsmHistoricalRelation {
            owner_ref: 903,
            member_refs: vec![],
        });
        t1.face_loops.push(AsmHistoricalRelation {
            owner_ref: 904,
            member_refs: vec![905],
        });
        t1.loop_coedges.push(AsmHistoricalRelation {
            owner_ref: 905,
            member_refs: vec![906],
        });
        t1.coedge_topology.push(AsmHistoricalCoedge {
            coedge: 906,
            owner_loop: 905,
            edge: 907,
            next: 906,
            previous: 906,
            radial_next: 906,
        });
        t1.edge_vertices.push(AsmHistoricalEdge {
            edge: 907,
            start_vertex: 908,
            end_vertex: 908,
        });
        t1.face_surfaces.push(AsmHistoricalCarrierBinding {
            entity: 904,
            carrier: 909,
        });
        t1.vertex_points.push(AsmHistoricalCarrierBinding {
            entity: 908,
            carrier: 910,
        });

        let mut t2 = t1.clone();
        t2.face_surfaces.retain(|row| row.entity != 904);

        let mut head = crate::test_support::history::linked_state(3, Some(2));
        head.1 = Some(t2);
        let mut mid = crate::test_support::history::linked_state(2, Some(1));
        mid.1 = Some(t1);
        let mut oldest = crate::test_support::history::linked_state(1, None);
        oldest.1 = Some(t0);
        let history = crate::test_support::history::history(
            "f3d:history".into(),
            0,
            None,
            false,
            vec![head, mid, oldest],
        );

        let order = history.states_oldest_first().unwrap();
        let first_topo = history.topology(&history.states()[order[0]]).unwrap();
        let mut cached = CachedBodyClosures::from_topology(&first_topo);
        for (pos, &idx) in order.iter().enumerate() {
            let state = &history.states()[idx];
            let topo = history.topology(state).unwrap();
            if pos > 0 {
                cached.advance(state.transition.as_ref().unwrap());
            }
            for body in [101, 901, 9999] {
                assert_eq!(cached.body_closure(&topo, body), fresh_closure(&topo, body));
            }
        }
    }
}
