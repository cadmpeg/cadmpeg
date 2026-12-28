// SPDX-License-Identifier: Apache-2.0
//! The body changes after the last feature that states a result.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{work_units, WorkBudget};
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::report::loss::LossNote;

use super::body_closures::{BodyClosures, WalkedClosures};
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::history_records::chain::{gallop_partition_point, SlidingTopologies};
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::history_records::states::PlacedState;
use cadmpeg_f3d_native::history_records::tail::TailRecord;
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmHistoricalTopology, AsmHistoricalTransition, AsmHistory,
};

// resource-cap: MAX_HISTORY_TAIL_WORK = 4
const MAX_HISTORY_TAIL_WORK: usize = 1 << 21;
// resource-cap: MAX_HISTORY_TAIL_TOTAL_WORK = 4
const MAX_HISTORY_TAIL_TOTAL_WORK: usize = 1 << 28;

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

fn charge_slots(topology: &AsmHistoricalTopology, work: &WorkBudget) -> bool {
    let Some(slots) = topology_slots(topology) else {
        work.exhaust();
        return false;
    };
    work.charge_by(work_units(slots))
}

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

#[derive(Debug, Default)]
pub(crate) struct BodyHistoryTails {
    pub(crate) tails: Vec<BodyHistoryTail>,
    pub(crate) unread: Vec<(BodyId, FeatureId)>,
}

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

fn unique_history_ids(histories: &[AsmHistory]) -> Vec<bool> {
    let unique_ids =
        cadmpeg_core::decode::unique_keys(histories.iter().map(|history| history.id.as_str()));
    histories
        .iter()
        .map(|history| unique_ids.contains(history.id.as_str()))
        .collect()
}

struct InvertedTouchIndex<'a, 'h> {
    history: &'h AsmHistory,
    order: Vec<usize>,
    unique_history: bool,
    rank_of: FastMap<i64, Option<usize>>,
    ambiguous_prefix: Vec<usize>,
    uncached_prefix: Vec<usize>,
    non_chain_prefix: Vec<usize>,
    work_prefix: Vec<usize>,
    stop_ranks: Vec<(usize, u8)>,
    body_touched: FastMap<i64, Vec<(usize, u8)>>,
    body_placements: FastMap<&'a BodyId, Vec<(usize, i64, &'a FeatureId)>>,
}

enum GapLookup {
    Found(i64, i64, FeatureId),
    Clear,
    Fallback,
}

impl<'a, 'h> InvertedTouchIndex<'a, 'h> {
    fn build(
        history: &'h AsmHistory,
        order: Vec<usize>,
        touch_cache: &TouchCache,
        unique_history: bool,
        changes: &'a [Change<'a>],
        history_index: usize,
    ) -> Self {
        let states = history.states();
        let len = order.len();
        let mut rank_of: FastMap<i64, Option<usize>> =
            FastMap::with_capacity_and_hasher(len, std::hash::BuildHasherDefault::default());
        for (rank, &state_index) in order.iter().enumerate() {
            let state_id = states[state_index].state_id;
            cadmpeg_core::decode::insert_unique(&mut rank_of, state_id, rank);
        }

        let mut ambiguous_prefix = Vec::with_capacity(len + 1);
        let mut uncached_prefix = Vec::with_capacity(len + 1);
        let mut non_chain_prefix = Vec::with_capacity(len + 1);
        let mut work_prefix = Vec::with_capacity(len + 1);
        ambiguous_prefix.push(0);
        uncached_prefix.push(0);
        non_chain_prefix.push(0);
        work_prefix.push(0);

        let mut stop_ranks = Vec::new();
        let mut body_touched: FastMap<i64, Vec<(usize, u8)>> = FastMap::default();

        for (rank, &state_index) in order.iter().enumerate() {
            let state = &states[state_index];
            let is_ambiguous = rank_of.get(&state.state_id).copied().flatten().is_none();
            ambiguous_prefix.push(ambiguous_prefix[rank] + usize::from(is_ambiguous));

            let is_non_chain = rank == 0
                || state
                    .transition
                    .as_ref()
                    .and_then(|tr| tr.previous_state_id)
                    != Some(states[order[rank - 1]].state_id);
            non_chain_prefix.push(non_chain_prefix[rank] + usize::from(is_non_chain));

            let Some(transition) = state.transition.as_ref() else {
                stop_ranks.push((rank, 0));
                uncached_prefix.push(uncached_prefix[rank]);
                work_prefix.push(work_prefix[rank]);
                continue;
            };
            if transition.geometry_unchanged {
                uncached_prefix.push(uncached_prefix[rank]);
                work_prefix.push(work_prefix[rank]);
                continue;
            }
            let ptr = std::ptr::from_ref(state).addr();
            let (Some(false_touch), Some(true_touch)) = (
                touch_cache.get(&(ptr, false)),
                touch_cache.get(&(ptr, true)),
            ) else {
                uncached_prefix.push(uncached_prefix[rank] + 1);
                work_prefix.push(work_prefix[rank]);
                continue;
            };
            uncached_prefix.push(uncached_prefix[rank]);
            work_prefix.push(work_prefix[rank] + 2);

            if matches!(false_touch, CachedStateTouch::Touched(None)) {
                stop_ranks.push((rank, 1));
                continue;
            }
            if let CachedStateTouch::Touched(Some(bodies)) = false_touch {
                for &body in bodies {
                    body_touched.entry(body).or_default().push((rank, 1));
                }
            }
            if matches!(true_touch, CachedStateTouch::Touched(None)) {
                stop_ranks.push((rank, 2));
                continue;
            }
            if let CachedStateTouch::Touched(Some(bodies)) = true_touch {
                for &body in bodies {
                    let entry = body_touched.entry(body).or_default();
                    if entry.last().map(|&(r, _)| r) != Some(rank) {
                        entry.push((rank, 2));
                    }
                }
            }
        }

        let mut body_placements: FastMap<&'a BodyId, Vec<(usize, i64, &'a FeatureId)>> =
            FastMap::default();
        if ambiguous_prefix[len] == 0 {
            let mut per_body: FastMap<&'a BodyId, FastMap<i64, (usize, &'a FeatureId)>> =
                FastMap::default();
            for change in changes {
                let Some(placement) = change.placement.filter(|p| p.history == history_index)
                else {
                    continue;
                };
                let Some(rank) = rank_of.get(&placement.state_id).copied().flatten() else {
                    continue;
                };
                for body in change.bodies {
                    per_body
                        .entry(body)
                        .or_default()
                        .insert(placement.state_id, (rank, change.feature));
                }
            }
            for (body, placed_map) in per_body {
                let mut rows: Vec<(usize, i64, &'a FeatureId)> = placed_map
                    .into_iter()
                    .map(|(state_id, (rank, feature))| (rank, state_id, feature))
                    .collect();
                rows.sort_unstable_by_key(|&(rank, _, _)| rank);
                body_placements.insert(body, rows);
            }
        }

        Self {
            history,
            order,
            unique_history,
            rank_of,
            ambiguous_prefix,
            uncached_prefix,
            non_chain_prefix,
            work_prefix,
            stop_ranks,
            body_touched,
            body_placements,
        }
    }

    #[inline]
    fn earliest_hit(&self, lo: usize, hi: usize, body: i64) -> Option<(usize, u8)> {
        let stop_idx = self.stop_ranks.partition_point(|&(r, _)| r < lo);
        let stop_hit = self
            .stop_ranks
            .get(stop_idx)
            .copied()
            .filter(|&(r, _)| r <= hi);
        let body_hit = self.body_touched.get(&body).and_then(|ranks| {
            let idx = ranks.partition_point(|&(r, _)| r < lo);
            ranks.get(idx).copied().filter(|&(r, _)| r <= hi)
        });
        match (stop_hit, body_hit) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) | (None, Some(a)) => Some(a),
            (None, None) => None,
        }
    }

    fn changed_after(
        &self,
        previous: i64,
        current: &AsmDeltaState,
        body: i64,
        work: &WorkBudget,
    ) -> Option<bool> {
        if !self.unique_history || current.state_id == previous {
            return Some(true);
        }
        let Some(prev_rank) = self.rank_of.get(&previous).copied().flatten() else {
            return Some(true);
        };
        let Some(curr_rank) = self.rank_of.get(&current.state_id).copied().flatten() else {
            return Some(true);
        };
        if curr_rank <= prev_rank
            || !std::ptr::eq(
                std::ptr::from_ref(&self.history.states()[self.order[curr_rank]]),
                current,
            )
            || self.ambiguous_prefix[curr_rank + 1] != self.ambiguous_prefix[prev_rank + 1]
        {
            return Some(true);
        }
        let lo = prev_rank + 1;
        if self.uncached_prefix[curr_rank + 1] != self.uncached_prefix[lo] {
            return None;
        }
        let interval_len = curr_rank - prev_rank;
        if !work.charge_by(interval_len) {
            return Some(true);
        }
        if let Some((hit_rank, hit_cost)) = self.earliest_hit(lo, curr_rank, body) {
            let extra = (self.work_prefix[hit_rank] - self.work_prefix[lo]) + usize::from(hit_cost);
            if !work.charge_by(extra) {
                return Some(true);
            }
            return Some(true);
        }
        let extra = self.work_prefix[curr_rank + 1] - self.work_prefix[lo];
        Some(!work.charge_by(extra))
    }

    fn interior_gap(&self, body: &BodyId, slot: i64, work: &WorkBudget) -> GapLookup {
        let len = self.order.len();
        if len == 0 || !self.unique_history || self.ambiguous_prefix[len] != 0 {
            return GapLookup::Fallback;
        }
        let Some(placed) = self.body_placements.get(body) else {
            return GapLookup::Clear;
        };
        if placed.last().map(|&(r, _, _)| r) != Some(len - 1) {
            return GapLookup::Fallback;
        }
        if placed.len() < 2 {
            return GapLookup::Clear;
        }
        for pair in placed.windows(2) {
            let lo = pair[0].0 + 1;
            let end = pair[1].0;
            if lo < end
                && (self.uncached_prefix[end] != self.uncached_prefix[lo]
                    || self.non_chain_prefix[end] != self.non_chain_prefix[lo])
            {
                return GapLookup::Fallback;
            }
        }
        let states = self.history.states();
        for pair in placed.windows(2) {
            let (r_a, start_id, feature) = pair[0];
            let r_b = pair[1].0;
            let lo = r_a + 1;
            if lo >= r_b {
                continue;
            }
            let hi = r_b - 1;
            if let Some((hit_rank, hit_cost)) = self.earliest_hit(lo, hi, slot) {
                let cost = (hit_rank - lo + 1)
                    + (self.work_prefix[hit_rank] - self.work_prefix[lo])
                    + usize::from(hit_cost);
                if cost <= work.remaining() && work.charge_by(cost) {
                    return GapLookup::Found(
                        start_id,
                        states[self.order[hit_rank]].state_id,
                        (*feature).clone(),
                    );
                }
                for rank in lo..=hit_rank {
                    let rank_work = if rank == hit_rank {
                        usize::from(hit_cost)
                    } else {
                        self.work_prefix[rank + 1] - self.work_prefix[rank]
                    };
                    if !work.charge_by(1) || !work.charge_by(rank_work) {
                        return GapLookup::Found(
                            start_id,
                            states[self.order[rank]].state_id,
                            (*feature).clone(),
                        );
                    }
                }
                return GapLookup::Found(
                    start_id,
                    states[self.order[hit_rank]].state_id,
                    (*feature).clone(),
                );
            }
            let cost = (r_b - lo) + (self.work_prefix[r_b] - self.work_prefix[lo]);
            if cost <= work.remaining() && work.charge_by(cost) {
                continue;
            }
            for rank in lo..r_b {
                let rank_work = self.work_prefix[rank + 1] - self.work_prefix[rank];
                if !work.charge_by(1) || !work.charge_by(rank_work) {
                    return GapLookup::Found(
                        start_id,
                        states[self.order[rank]].state_id,
                        (*feature).clone(),
                    );
                }
            }
        }
        GapLookup::Clear
    }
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
        let Some(history_index) =
            super::brep_source::output_history([body], histories, primary_brep)
        else {
            unread.push((body.clone(), change.feature.clone()));
            continue;
        };
        jobs.push((history_index, body, change));
    }
    let unique_histories = unique_history_ids(histories);
    let workers = cadmpeg_core::parallelism();
    if !jobs.is_empty() && !work.exhausted() {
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
        let finish = |results: Vec<Vec<(usize, BodyHistoryTail)>>, unread| {
            let mut indexed = results.into_iter().flatten().collect::<Vec<_>>();
            indexed.sort_unstable_by_key(|(job_index, _)| *job_index);
            let tails = indexed
                .into_iter()
                .map(|(_, tail)| tail)
                .collect::<Vec<_>>();
            BodyHistoryTails { tails, unread }
        };
        if workers > 1 {
            let pool =
                std::sync::Arc::new(cadmpeg_core::decode::AtomicWorkPool::new(limit, workers));
            let group_weight = |history_index: usize, group_len: usize| -> Option<usize> {
                histories[history_index]
                    .states()
                    .len()
                    .checked_mul(group_len)
            };
            let mut remaining_weight: Option<usize> =
                groups.iter().try_fold(0_usize, |acc, (h, g)| {
                    acc.checked_add(group_weight(*h, g.len())?)
                });
            let mut heavy_split = 0_usize;
            while heavy_split < groups.len() {
                let remaining = groups.len() - heavy_split;
                let (h_idx, ref g_jobs) = groups[heavy_split];
                let w = group_weight(h_idx, g_jobs.len());
                let is_straggler = histories[h_idx].states().len() >= 16
                    && match (w.and_then(|w| w.checked_mul(workers)), remaining_weight) {
                        (Some(scaled), Some(total)) => scaled > total,
                        (None, _) => true,
                        (Some(_), None) => false,
                    };
                if remaining < workers || is_straggler {
                    remaining_weight = match (remaining_weight, w) {
                        (Some(total), Some(weight)) => total.checked_sub(weight),
                        _ => None,
                    };
                    heavy_split += 1;
                } else {
                    break;
                }
            }
            let (heavy_groups, balanced_groups) = groups.split_at(heavy_split);
            let mut results = Vec::with_capacity(groups.len());
            let mut ok = true;
            for &(history_index, ref group_jobs) in heavy_groups {
                let Some(group_tails) = eval_group_with_precompute(
                    changes,
                    histories,
                    &unique_histories,
                    (history_index, group_jobs),
                    (&pool, limit, workers),
                ) else {
                    ok = false;
                    break;
                };
                results.push(group_tails);
            }
            if ok && !balanced_groups.is_empty() {
                let balanced_results = Schedule::at_once(workers).map(balanced_groups.len(), |g| {
                    let (history_index, group_jobs) = &balanced_groups[g];
                    eval_group_with_precompute(
                        changes,
                        histories,
                        &unique_histories,
                        (*history_index, group_jobs),
                        (&pool, limit, 1),
                    )
                });
                for result in balanced_results {
                    let Some(group_tails) = result else {
                        ok = false;
                        break;
                    };
                    results.push(group_tails);
                }
            }
            if ok && work.charge_by(limit - pool.remaining()) {
                return finish(results, unread);
            }
        }
        let serial_pool = std::sync::Arc::new(cadmpeg_core::decode::AtomicWorkPool::new(limit, 1));
        let mut results = Vec::with_capacity(groups.len());
        let mut ok = true;
        for &(history_index, ref group_jobs) in &groups {
            let Some(group_tails) = eval_group_with_precompute(
                changes,
                histories,
                &unique_histories,
                (history_index, group_jobs),
                (&serial_pool, limit, 1),
            ) else {
                ok = false;
                break;
            };
            results.push(group_tails);
        }
        if ok && work.charge_by(limit - serial_pool.remaining()) {
            return finish(results, unread);
        }
    }
    let tails = collect_group(changes, histories, &unique_histories, &jobs, work);
    BodyHistoryTails { tails, unread }
}

fn eval_group_with_precompute(
    changes: &[Change<'_>],
    histories: &[AsmHistory],
    unique_histories: &[bool],
    (history_index, group_jobs): (usize, &[(usize, &BodyId, &Change<'_>)]),
    (pool, limit, workers): (
        &std::sync::Arc<cadmpeg_core::decode::AtomicWorkPool>,
        usize,
        usize,
    ),
) -> Option<Vec<(usize, BodyHistoryTail)>> {
    let history = &histories[history_index];
    let unique_history = unique_histories[history_index];
    let states = cadmpeg_f3d_native::history_records::states::history_state_index(history);
    let mut touch_cache = precompute_touch_cache(
        changes,
        history_index,
        history,
        &states,
        group_jobs,
        (pool, limit, workers),
    )?;
    if !touch_cache.is_empty() {
        if let Some(order) = history.states_oldest_first() {
            let inverted = InvertedTouchIndex::build(
                history,
                order,
                &touch_cache,
                unique_history,
                changes,
                history_index,
            );
            if workers > 1 && group_jobs.len() >= 16 {
                let chunk_count = workers.min(group_jobs.len() / 4).max(1);
                let chunk_len = group_jobs.len().div_ceil(chunk_count);
                let chunks: Vec<&[(usize, &BodyId, &Change<'_>)]> =
                    group_jobs.chunks(chunk_len).collect();
                let chunk_results = Schedule::at_once(workers).map(chunks.len(), |c| {
                    let local = WorkBudget::drawing_from(pool, limit);
                    let mut local_cache = FastMap::default();
                    let mut revisions = None;
                    let mut store = TouchStore::Layered {
                        shared: &touch_cache,
                        local: &mut local_cache,
                    };
                    let mut tails = Vec::new();
                    for &(job_index, body, change) in chunks[c] {
                        if let Some(tail) = eval_job(
                            changes,
                            unique_history,
                            (history_index, history, body, change),
                            &local,
                            &states,
                            (&mut store, &mut revisions, Some(&inverted)),
                        ) {
                            tails.push((job_index, tail));
                        }
                    }
                    (!local.exhausted()).then_some(tails)
                });
                if chunk_results.iter().all(Option::is_some) {
                    return Some(chunk_results.into_iter().flatten().flatten().collect());
                }
                return None;
            }
            let local = WorkBudget::drawing_from(pool, limit);
            let mut revisions = None;
            let mut group_tails = Vec::new();
            let mut store = TouchStore::Local(&mut touch_cache);
            for &(job_index, body, change) in group_jobs {
                if let Some(tail) = eval_job(
                    changes,
                    unique_history,
                    (history_index, history, body, change),
                    &local,
                    &states,
                    (&mut store, &mut revisions, Some(&inverted)),
                ) {
                    group_tails.push((job_index, tail));
                }
            }
            return (!local.exhausted()).then_some(group_tails);
        }
    }
    let local = WorkBudget::drawing_from(pool, limit);
    let mut revisions = None;
    let mut group_tails = Vec::new();
    let mut window = touch_cache
        .is_empty()
        .then(|| SlidingTopologies::new(history))
        .flatten();
    let sorted_jobs = window.as_ref().map(|win| {
        let mut ordered = group_jobs.to_vec();
        ordered.sort_by_key(|&(job_index, _, change)| {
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
        ordered
    });
    let jobs_to_run = sorted_jobs.as_deref().unwrap_or(group_jobs);
    let mut cached_closures = None;
    let mut store = if window.is_some() {
        TouchStore::Window {
            cache: &mut touch_cache,
            window: &mut window,
            closures: &mut cached_closures,
        }
    } else {
        TouchStore::Local(&mut touch_cache)
    };
    for &(job_index, body, change) in jobs_to_run {
        if let Some(tail) = eval_job(
            changes,
            unique_history,
            (history_index, history, body, change),
            &local,
            &states,
            (&mut store, &mut revisions, None),
        ) {
            group_tails.push((job_index, tail));
        }
    }
    drop(window);
    (!local.exhausted()).then_some(group_tails)
}

fn precompute_touch_cache<'h>(
    changes: &[Change<'_>],
    history_index: usize,
    history: &'h AsmHistory,
    states: &FastMap<i64, Option<&'h AsmDeltaState>>,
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
    if len < 8 || workers == 0 {
        return Some(FastMap::default());
    }
    let state_slice = history.states();
    let ptr_to_index: FastMap<*const AsmDeltaState, usize> = state_slice
        .iter()
        .enumerate()
        .map(|(i, s)| (std::ptr::from_ref(s), i))
        .collect();
    let mut rank_of: FastMap<i64, usize> =
        FastMap::with_capacity_and_hasher(len, std::hash::BuildHasherDefault::default());
    for (pos, &state_index) in order.iter().enumerate() {
        rank_of.insert(state_slice[state_index].state_id, pos);
    }
    let mut placed_by_body: FastMap<&BodyId, Vec<usize>> = FastMap::default();
    for c in changes {
        let Some(p) = c.placement.filter(|p| p.history == history_index) else {
            continue;
        };
        let Some(&r) = rank_of.get(&p.state_id) else {
            continue;
        };
        for body in c.bodies {
            placed_by_body.entry(body).or_default().push(r);
        }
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
            if let Some(placed_ranks) = placed_by_body.get_mut(body) {
                placed_ranks.sort_unstable();
                placed_ranks.dedup();
                for pair in placed_ranks.windows(2) {
                    for flag in &mut needed[(pair[0] + 1)..pair[1]] {
                        *flag = true;
                    }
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
    let run_chunk = |chunk: &[(usize, usize, usize)],
                     local: &WorkBudget|
     -> Option<Vec<(usize, bool, CachedStateTouch)>> {
        let mut revisions: Option<Revisions<'h>> = None;
        let mut prev_topo: Option<(usize, AsmHistoricalTopology)> = None;
        let mut closures = WalkedClosures::default();
        let mut cached_left: Option<(usize, CachedBodyClosures)> = None;
        let mut entries: Vec<(usize, bool, CachedStateTouch)> = Vec::new();
        for &(pos, state_index, before_index) in chunk {
            let before = &state_slice[before_index];
            let state = &state_slice[state_index];
            let Some(transition) = state.transition.as_ref() else {
                continue;
            };
            let revs = revisions.get_or_insert_with(|| Revisions::new(history));
            if attribute_only(before, state, local, revs) {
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
                        if step_tr.previous_state_id != Some(state_slice[step_prev].state_id)
                            || step_tr.apply_topology_without_envelopes(&mut topo).is_err()
                        {
                            ok = false;
                            break;
                        }
                        closures.pass(Some(step_prev), step_curr, step_tr, &topo);
                        if let Some((at, ref mut c)) = cached_left {
                            if at == step_prev {
                                c.advance_with_undo(step_tr);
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
                super::body_closures::changed_topology_family_refs(&transition.topology, deleted)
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
                            c.advance_with_undo(transition);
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
                if !charge_slots(&left_topo, local) {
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
                if !charge_slots(&right_topo, local) {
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
                            local,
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
    };
    let max_needed_rank = transitions.last().map_or(0, |&(pos, _, _)| pos);
    let chunk_results = super::binding_histories::map_behind_checkpoints(
        history,
        (transitions.len(), max_needed_rank),
        (workers, 2),
        |range| {
            transitions
                .get(range.start)
                .and_then(|&(first_pos, _, _)| first_pos.checked_sub(1))
        },
        |range| {
            let local = WorkBudget::drawing_from(pool, limit);
            run_chunk(&transitions[range], &local)
        },
    );
    if !chunk_results.iter().all(Option::is_some) {
        return None;
    }
    let mut cache = FastMap::with_capacity_and_hasher(
        transitions
            .len()
            .checked_mul(2)
            .unwrap_or(transitions.len()),
        std::hash::BuildHasherDefault::default(),
    );
    for (state_index, deleted, entry) in chunk_results.into_iter().flatten().flatten() {
        cache.insert(
            (
                std::ptr::from_ref(&state_slice[state_index]).addr(),
                deleted,
            ),
            entry,
        );
    }
    Some(cache)
}

type TopologyPair<'a> = (
    Option<&'a AsmHistoricalTopology>,
    Option<&'a AsmHistoricalTopology>,
);
type ClosureSlot = Option<(i64, super::body_closures::EntityBodyCache)>;

enum TouchStore<'a, 'h> {
    Local(&'a mut TouchCache),
    Layered {
        shared: &'a TouchCache,
        local: &'a mut TouchCache,
    },
    Window {
        cache: &'a mut TouchCache,
        window: &'a mut Option<SlidingTopologies<'h>>,
        closures: &'a mut ClosureSlot,
    },
}

impl TouchStore<'_, '_> {
    fn cache_mut(&mut self) -> &mut TouchCache {
        match self {
            TouchStore::Local(cache)
            | TouchStore::Layered { local: cache, .. }
            | TouchStore::Window { cache, .. } => cache,
        }
    }

    fn pair_and_closures(
        &mut self,
        before: &AsmDeltaState,
        after: &AsmDeltaState,
    ) -> (Option<TopologyPair<'_>>, Option<&mut ClosureSlot>) {
        match self {
            TouchStore::Local(_) | TouchStore::Layered { .. } => (None, None),
            TouchStore::Window {
                window, closures, ..
            } => (
                window.as_mut().and_then(|w| w.pair(before, after)),
                Some(closures),
            ),
        }
    }

    fn get_cached(&self, state: &AsmDeltaState, deleted: bool) -> Option<&CachedStateTouch> {
        let key = (std::ptr::from_ref(state).addr(), deleted);
        match self {
            TouchStore::Local(cache) | TouchStore::Window { cache, .. } => cache.get(&key),
            TouchStore::Layered { shared, local } => shared.get(&key).or_else(|| local.get(&key)),
        }
    }

    fn insert_cached(&mut self, state: &AsmDeltaState, deleted: bool, value: CachedStateTouch) {
        self.cache_mut()
            .insert((std::ptr::from_ref(state).addr(), deleted), value);
    }
}

fn bodies_touching_with_slot(
    closures: &mut ClosureSlot,
    state: &AsmDeltaState,
    topology: &AsmHistoricalTopology,
    changed: &[i64],
) -> Option<Vec<i64>> {
    let entry = match closures {
        Some((state_id, cached)) if *state_id == state.state_id => cached,
        slot => {
            *slot = Some((
                state.state_id,
                super::body_closures::EntityBodyCache::from_topology(topology),
            ));
            &slot.as_ref()?.1
        }
    };
    entry
        .bodies_touching(&[changed])
        .and_then(|touched| touched.into_iter().next())
}

fn collect_group(
    changes: &[Change<'_>],
    histories: &[AsmHistory],
    unique_histories: &[bool],
    jobs: &[(usize, &BodyId, &Change<'_>)],
    work: &WorkBudget,
) -> Vec<BodyHistoryTail> {
    let mut tails = Vec::new();
    let mut state_maps = FastMap::default();
    let mut revision_maps = FastMap::default();
    let mut touch_cache = FastMap::default();
    for &(history_index, body, change) in jobs {
        let history = &histories[history_index];
        let unique_history = unique_histories[history_index];
        let states = state_maps.entry(history_index).or_insert_with(|| {
            cadmpeg_f3d_native::history_records::states::history_state_index(history)
        });
        let mut touch_store = TouchStore::Local(&mut touch_cache);
        let mut revisions = revision_maps.remove(&history_index);
        if let Some(tail) = eval_job(
            changes,
            unique_history,
            (history_index, history, body, change),
            work,
            states,
            (&mut touch_store, &mut revisions, None),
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
    unique_history: bool,
    (history_index, history, body, change): (usize, &'h AsmHistory, &BodyId, &Change<'_>),
    work: &WorkBudget,
    states: &FastMap<i64, Option<&AsmDeltaState>>,
    (touch_store, revisions, inverted): (
        &mut TouchStore<'_, 'h>,
        &mut Option<Revisions<'h>>,
        Option<&InvertedTouchIndex<'_, 'h>>,
    ),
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
        if let Some(slot) = super::body_closures::stable_ref(body.as_str()) {
            let gap = match inverted.map(|index| index.interior_gap(body, slot, work)) {
                Some(GapLookup::Found(start, end, previous)) => Some((start, end, previous)),
                Some(GapLookup::Clear) => None,
                Some(GapLookup::Fallback) | None => interior_gap(
                    changes,
                    (history_index, history),
                    (body, slot, work),
                    GapContext {
                        unique_history,
                        touch_store,
                        revisions,
                        inverted,
                    },
                ),
            };
            if let Some((start, end, previous)) = gap {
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
    let changed = inverted
        .and_then(|index| index.changed_after(current, head, slot, work))
        .unwrap_or_else(|| {
            changed_after_with_store(
                history,
                unique_history,
                (current, head),
                slot,
                work,
                (touch_store, revisions),
            )
        });
    if changed {
        return Some(unproved(
            TailStart::Known(current),
            Some(head.state_id),
            work.exhausted(),
        ));
    }
    None
}

type TouchCache = FastMap<(usize, bool), CachedStateTouch>;

struct GapContext<'a, 'b, 'h> {
    unique_history: bool,
    touch_store: &'a mut TouchStore<'b, 'h>,
    revisions: &'a mut Option<Revisions<'h>>,
    inverted: Option<&'a InvertedTouchIndex<'a, 'h>>,
}

fn interior_gap<'h>(
    changes: &[Change<'_>],
    (history_index, history): (usize, &'h AsmHistory),
    (body, slot, work): (&BodyId, i64, &WorkBudget),
    GapContext {
        unique_history,
        touch_store,
        revisions,
        inverted,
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
        let changed = inverted
            .and_then(|index| index.changed_after(previous, state, slot, work))
            .unwrap_or_else(|| {
                changed_after_with_store(
                    history,
                    unique_history,
                    (previous, state),
                    slot,
                    work,
                    (touch_store, revisions),
                )
            });
        if changed {
            pending = Some((*start, state.state_id, feature.clone()));
        }
    }
    None
}

enum CachedStateTouch {
    NoChange,
    Touched(Option<Vec<i64>>),
}

fn changed_after_with_store<'h>(
    history: &'h AsmHistory,
    unique_history: bool,
    (previous, current): (i64, &AsmDeltaState),
    body: i64,
    work: &WorkBudget,
    (touch_store, revisions): (&mut TouchStore<'_, 'h>, &mut Option<Revisions<'h>>),
) -> bool {
    if current.state_id == previous || !unique_history {
        return true;
    }
    let Some(interval) = history.interval(current, previous) else {
        return true;
    };
    if !work.charge_by(interval.len()) {
        return true;
    }
    let mut before = interval.previous;
    for state in interval.states().rev() {
        let step = (std::mem::replace(&mut before, state), state);
        if touches(history, step, body, work, touch_store, revisions).unwrap_or(true) {
            return true;
        }
    }
    false
}

fn touches<'h>(
    history: &'h AsmHistory,
    (before, state): (&AsmDeltaState, &AsmDeltaState),
    body: i64,
    work: &WorkBudget,
    touch_store: &mut TouchStore<'_, 'h>,
    revisions: &mut Option<Revisions<'h>>,
) -> Option<bool> {
    let transition = state.transition.as_ref()?;
    if transition.geometry_unchanged {
        return Some(false);
    }
    if touch_store.get_cached(state, false).is_none() {
        let revisions = revisions.get_or_insert_with(|| Revisions::new(history));
        if attribute_only(before, state, work, revisions) {
            for deleted in [false, true] {
                touch_store.insert_cached(state, deleted, CachedStateTouch::NoChange);
            }
        }
    }
    for deleted in [false, true] {
        if !work.charge_by(1) {
            return None;
        }
        if touch_store.get_cached(state, deleted).is_none() {
            let touch = step_touch(
                history,
                (before, state, transition),
                deleted,
                work,
                touch_store,
                revisions,
            )?;
            touch_store.insert_cached(state, deleted, touch);
        }
        if let CachedStateTouch::Touched(bodies) = touch_store.get_cached(state, deleted)? {
            if bodies.as_ref()?.binary_search(&body).is_ok() {
                return Some(true);
            }
        }
    }
    Some(false)
}

fn step_touch<'h>(
    history: &'h AsmHistory,
    (before, after, transition): (&AsmDeltaState, &AsmDeltaState, &AsmHistoricalTransition),
    deleted: bool,
    work: &WorkBudget,
    touch_store: &mut TouchStore<'_, 'h>,
    revisions: &mut Option<Revisions<'h>>,
) -> Option<CachedStateTouch> {
    let changed = super::body_closures::changed_topology_family_refs(&transition.topology, deleted);
    if changed.is_empty() {
        return Some(CachedStateTouch::NoChange);
    }
    let holder_state = if deleted { before } else { after };
    let (window_pair, closures) = touch_store.pair_and_closures(before, after);
    let shared;
    let (left, right) = match window_pair {
        Some(pair) => pair,
        None => {
            shared = [before, after].map(|state| history.topology(state));
            (shared[0].as_deref(), shared[1].as_deref())
        }
    };
    let holder = if deleted { left } else { right }?;
    if !charge_slots(holder, work) {
        return None;
    }
    let bodies = closures
        .and_then(|slot| bodies_touching_with_slot(slot, holder_state, holder, &changed))
        .or_else(|| {
            super::body_closures::bodies_touching(holder, &[&changed])
                .and_then(|touched| touched.into_iter().next())
        })
        .map(|bodies| match (left, right) {
            (Some(left), Some(right)) => changed_bodies(
                history,
                (before, after),
                (left, right),
                bodies,
                work,
                revisions.get_or_insert_with(|| Revisions::new(history)),
            ),
            _ => bodies,
        });
    (!work.exhausted()).then_some(CachedStateTouch::Touched(bodies))
}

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
        let seed_rel = |rows: &cadmpeg_f3d_native::history_records::SharedVec<
            cadmpeg_f3d_native::history_records::AsmHistoricalRelation,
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
            out.coedges.insert(row.coedge, row.edge);
        }
        out.edges.reserve(topology.edge_vertices.len());
        for row in &topology.edge_vertices {
            out.edges
                .insert(row.edge, [row.start_vertex, row.end_vertex]);
        }
        out.face_surfaces.reserve(topology.face_surfaces.len());
        for row in &topology.face_surfaces {
            out.face_surfaces.insert(row.entity, row.carrier);
        }
        out.edge_curves.reserve(topology.edge_curves.len());
        for row in &topology.edge_curves {
            if let Some(carrier) = row.carrier {
                out.edge_curves.insert(row.entity, carrier);
            } else {
                out.edge_curves.remove(&row.entity);
            }
        }
        out.coedge_pcurves.reserve(topology.coedge_pcurves.len());
        for row in &topology.coedge_pcurves {
            if let Some(carrier) = row.carrier {
                out.coedge_pcurves.insert(row.entity, carrier);
            } else {
                out.coedge_pcurves.remove(&row.entity);
            }
        }
        out.vertex_points.reserve(topology.vertex_points.len());
        for row in &topology.vertex_points {
            out.vertex_points.insert(row.entity, row.carrier);
        }
        out
    }

    fn apply_rel_undo(
        map: &mut FastMap<i64, Vec<i64>>,
        undo: &mut FastMap<i64, Option<Vec<i64>>>,
        delta: &cadmpeg_f3d_native::history_records::AsmHistoricalRowDelta<
            cadmpeg_f3d_native::history_records::AsmHistoricalRelation,
        >,
    ) {
        Self::apply_some_map_undo(
            map,
            undo,
            &delta.removed,
            delta
                .set
                .iter()
                .map(|row| (row.owner_ref, row.member_refs.clone())),
        );
    }

    fn apply_map_undo<V>(
        map: &mut FastMap<i64, V>,
        undo: &mut FastMap<i64, Option<V>>,
        removed: &[i64],
        set: impl IntoIterator<Item = (i64, Option<V>)>,
    ) {
        for &key in removed {
            let old = map.remove(&key);
            undo.entry(key).or_insert(old);
        }
        for (key, value) in set {
            let old = match value {
                Some(value) => map.insert(key, value),
                None => map.remove(&key),
            };
            undo.entry(key).or_insert(old);
        }
    }

    fn apply_some_map_undo<V>(
        map: &mut FastMap<i64, V>,
        undo: &mut FastMap<i64, Option<V>>,
        removed: &[i64],
        set: impl IntoIterator<Item = (i64, V)>,
    ) {
        Self::apply_map_undo(
            map,
            undo,
            removed,
            set.into_iter().map(|(k, v)| (k, Some(v))),
        );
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
        Self::apply_some_map_undo(
            &mut self.coedges,
            &mut undo.coedges,
            &rows.coedge_topology.removed,
            rows.coedge_topology.set.iter().map(|r| (r.coedge, r.edge)),
        );
        Self::apply_some_map_undo(
            &mut self.edges,
            &mut undo.edges,
            &rows.edge_vertices.removed,
            rows.edge_vertices
                .set
                .iter()
                .map(|r| (r.edge, [r.start_vertex, r.end_vertex])),
        );
        Self::apply_some_map_undo(
            &mut self.face_surfaces,
            &mut undo.face_surfaces,
            &rows.face_surfaces.removed,
            rows.face_surfaces.set.iter().map(|r| (r.entity, r.carrier)),
        );
        Self::apply_map_undo(
            &mut self.edge_curves,
            &mut undo.edge_curves,
            &rows.edge_curves.removed,
            rows.edge_curves.set.iter().map(|r| (r.entity, r.carrier)),
        );
        Self::apply_map_undo(
            &mut self.coedge_pcurves,
            &mut undo.coedge_pcurves,
            &rows.coedge_pcurves.removed,
            rows.coedge_pcurves
                .set
                .iter()
                .map(|r| (r.entity, r.carrier)),
        );
        Self::apply_some_map_undo(
            &mut self.vertex_points,
            &mut undo.vertex_points,
            &rows.vertex_points.removed,
            rows.vertex_points.set.iter().map(|r| (r.entity, r.carrier)),
        );
        undo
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

fn filter_changed_bodies(
    history: &AsmHistory,
    (left, right): (&AsmHistoricalTopology, &AsmHistoricalTopology),
    bodies: Vec<i64>,
    work: &WorkBudget,
    mut is_unchanged: impl FnMut(i64) -> bool,
) -> Vec<i64> {
    if bodies.is_empty() || history.tail_records().is_none() {
        return bodies;
    }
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
        .filter(|&body| !is_unchanged(body))
        .collect()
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
    let Some(archive) = history.tail_records() else {
        return bodies;
    };
    filter_changed_bodies(history, (left, right), bodies, work, |body| {
        if let Some(&unchanged) = memo.get(&body) {
            return unchanged;
        }
        let unchanged = same_body_cached(
            (before, after, archive, left, right),
            (cache, undo, field_sorted),
            body,
            work,
            revisions,
        );
        memo.insert(body, unchanged);
        unchanged
    })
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

fn changed_bodies(
    history: &AsmHistory,
    (before, after): (&AsmDeltaState, &AsmDeltaState),
    (left, right): (&AsmHistoricalTopology, &AsmHistoricalTopology),
    bodies: Vec<i64>,
    work: &WorkBudget,
    revisions: &mut Revisions<'_>,
) -> Vec<i64> {
    let Some(archive) = history.tail_records() else {
        return bodies;
    };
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
    filter_changed_bodies(history, (left, right), bodies, work, |body| {
        same_body(&mut pair, body, work, revisions)
    })
}

fn sorted_rows_equal<T: PartialEq>(
    left: &cadmpeg_f3d_native::history_records::SharedVec<T>,
    right: &cadmpeg_f3d_native::history_records::SharedVec<T>,
    slots: &[i64],
    key: impl Fn(&T) -> i64,
    work: &WorkBudget,
) -> bool {
    let range = |rows: &cadmpeg_f3d_native::history_records::SharedVec<T>,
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
            cadmpeg_f3d_native::history_records::PagedSlots::from(vec![body])
        } else {
            cadmpeg_f3d_native::history_records::PagedSlots::default()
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
        #[inline]
        fn advance_cursor(
            family: &cadmpeg_f3d_native::history_records::PagedSlots,
            cursor: &mut usize,
            target: i64,
        ) -> bool {
            let len = family.len();
            let mut i = *cursor;
            if i >= len {
                return false;
            }
            let cur = family[i];
            if cur >= target {
                return cur == target;
            }
            let mut step = 1_usize;
            while i + step < len {
                let next = i + step;
                if family[next] >= target {
                    let mut lo = i + 1;
                    let mut hi = next;
                    while lo < hi {
                        let mid = lo + (hi - lo) / 2;
                        if family[mid] < target {
                            lo = mid + 1;
                        } else {
                            hi = mid;
                        }
                    }
                    *cursor = lo;
                    return family[lo] == target;
                }
                i = next;
                step <<= 1;
            }
            let mut lo = i + 1;
            let mut hi = len;
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                if family[mid] < target {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            *cursor = lo;
            lo < len && family[lo] == target
        }

        let families = topology.families();
        let all_sorted = families.iter().all(|f| f.in_key_order())
            && left_slots.windows(2).all(|w| w[0] <= w[1]);
        if all_sorted {
            let mut cursors = [0_usize; 12];
            left_slots
                .iter()
                .map(|&slot| {
                    work.charge_by(1);
                    let mut found = false;
                    for (family, cursor) in families.iter().zip(&mut cursors) {
                        if advance_cursor(family, cursor, slot) {
                            found = true;
                            break;
                        }
                    }
                    found.then(|| versions.get(slot)).flatten()
                })
                .collect::<Vec<_>>()
        } else {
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
        }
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
    before: &cadmpeg_f3d_native::history_records::AsmDeltaState,
    after: &cadmpeg_f3d_native::history_records::AsmDeltaState,
    work: &WorkBudget,
    revisions: &mut Revisions<'_>,
) -> bool {
    let Some(transition) = &after.transition else {
        return false;
    };
    let cadmpeg_f3d_native::history_records::AsmHistoricalTopologyDelta {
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
    let empty = cadmpeg_f3d_native::history_records::AsmHistoricalEntityDelta::default();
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
    let updated =
        (bodies.updated.len() > 8).then(|| bodies.updated.iter().copied().collect::<FastSet<_>>());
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

struct Revisions<'h> {
    history: &'h AsmHistory,
    ranks: FastMap<*const AsmDeltaState, usize>,
    order: Vec<usize>,
    applied: usize,
    versions: FastMap<i64, i64>,
}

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
        }
    }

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
    let mut owners = FastMap::default();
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
    use cadmpeg_f3d_native::history_records::{
        AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalEdge,
        AsmHistoricalOptionalCarrierBinding, AsmHistoricalRelation,
    };

    fn fresh_closure(topology: &AsmHistoricalTopology, body: i64) -> Option<Vec<i64>> {
        let mut slots = Vec::new();
        let bodies = if topology.bodies.contains(&body) {
            cadmpeg_f3d_native::history_records::PagedSlots::from(vec![body])
        } else {
            cadmpeg_f3d_native::history_records::PagedSlots::default()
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
                cached.advance_with_undo(state.transition.as_ref().unwrap());
            }
            for body in [101, 901, 9999] {
                assert_eq!(cached.body_closure(&topo, body), fresh_closure(&topo, body));
            }
        }
    }

    #[test]
    fn cached_body_closures_uses_last_row_semantics_for_duplicate_keys() {
        let topology = AsmHistoricalTopology {
            bodies: vec![101].into(),
            regions: vec![102].into(),
            shells: vec![103].into(),
            faces: vec![104].into(),
            loops: vec![105].into(),
            coedges: vec![106].into(),
            edges: vec![107].into(),
            vertices: vec![108].into(),
            surfaces: vec![109, 209].into(),
            curves: vec![700].into(),
            pcurves: vec![800].into(),
            points: vec![110, 210].into(),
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
            coedge_topology: vec![
                AsmHistoricalCoedge {
                    coedge: 106,
                    owner_loop: 105,
                    edge: 999,
                    next: 106,
                    previous: 106,
                    radial_next: 106,
                },
                AsmHistoricalCoedge {
                    coedge: 106,
                    owner_loop: 105,
                    edge: 107,
                    next: 106,
                    previous: 106,
                    radial_next: 106,
                },
            ]
            .into(),
            edge_vertices: vec![
                AsmHistoricalEdge {
                    edge: 107,
                    start_vertex: 998,
                    end_vertex: 998,
                },
                AsmHistoricalEdge {
                    edge: 107,
                    start_vertex: 108,
                    end_vertex: 108,
                },
            ]
            .into(),
            face_surfaces: vec![
                AsmHistoricalCarrierBinding {
                    entity: 104,
                    carrier: 109,
                },
                AsmHistoricalCarrierBinding {
                    entity: 104,
                    carrier: 209,
                },
            ]
            .into(),
            edge_curves: vec![
                AsmHistoricalOptionalCarrierBinding {
                    entity: 107,
                    carrier: Some(700),
                },
                AsmHistoricalOptionalCarrierBinding {
                    entity: 107,
                    carrier: None,
                },
            ]
            .into(),
            coedge_pcurves: vec![
                AsmHistoricalOptionalCarrierBinding {
                    entity: 106,
                    carrier: Some(800),
                },
                AsmHistoricalOptionalCarrierBinding {
                    entity: 106,
                    carrier: None,
                },
            ]
            .into(),
            vertex_points: vec![
                AsmHistoricalCarrierBinding {
                    entity: 108,
                    carrier: 110,
                },
                AsmHistoricalCarrierBinding {
                    entity: 108,
                    carrier: 210,
                },
            ]
            .into(),
            ..Default::default()
        };

        let cached = CachedBodyClosures::from_topology(&topology);
        assert_eq!(
            cached.body_closure(&topology, 101),
            fresh_closure(&topology, 101)
        );
        let closure = cached.body_closure(&topology, 101).unwrap();
        assert!(closure.contains(&209));
        assert!(!closure.contains(&109));
        assert!(closure.contains(&210));
        assert!(!closure.contains(&110));
        assert!(!closure.contains(&700));
        assert!(!closure.contains(&800));
    }

    #[test]
    fn inverted_touch_index_matches_linear_walk_and_tight_budgets_1t_eq_16t() {
        use crate::test_support::history::{delta_state, history as build_history};

        // Build a linear chain of 24 states (state_id 1..=24) with 24 bodies (100..124).
        let num_states = 24_i64;
        let num_bodies = 24_i64;
        let history_id = "f3d:BREP.main.smbh:asm-history#0".to_owned();
        let make_topo = |s: i64| -> AsmHistoricalTopology {
            let mut faces = Vec::new();
            let mut face_loops = Vec::new();
            let mut face_surfaces = Vec::new();
            let mut surfaces = Vec::new();
            let mut body_regions = Vec::new();
            let mut region_shells = Vec::new();
            let mut shell_faces = Vec::new();
            let mut shell_wire_edges = Vec::new();
            let mut shell_free_vertices = Vec::new();
            let mut bodies = Vec::new();
            let mut regions = Vec::new();
            let mut shells = Vec::new();
            for b in 0..num_bodies {
                let body_slot = 100 + b;
                let region_slot = 200 + b;
                let shell_slot = 300 + b;
                let face_slot = 400 + b * 2;
                let surf_slot = 500 + b * 2;
                bodies.push(body_slot);
                regions.push(region_slot);
                shells.push(shell_slot);
                faces.push(face_slot);
                surfaces.push(surf_slot);
                body_regions.push(AsmHistoricalRelation {
                    owner_ref: body_slot,
                    member_refs: vec![region_slot],
                });
                region_shells.push(AsmHistoricalRelation {
                    owner_ref: region_slot,
                    member_refs: vec![shell_slot],
                });
                let mut my_faces = vec![face_slot];
                face_loops.push(AsmHistoricalRelation {
                    owner_ref: face_slot,
                    member_refs: Vec::new(),
                });
                face_surfaces.push(AsmHistoricalCarrierBinding {
                    entity: face_slot,
                    carrier: surf_slot,
                });
                if b == (s % num_bodies) && s % 5 != 0 {
                    let extra_face = face_slot + 1;
                    let extra_surf = surf_slot + 1;
                    faces.push(extra_face);
                    surfaces.push(extra_surf);
                    my_faces.push(extra_face);
                    face_loops.push(AsmHistoricalRelation {
                        owner_ref: extra_face,
                        member_refs: Vec::new(),
                    });
                    face_surfaces.push(AsmHistoricalCarrierBinding {
                        entity: extra_face,
                        carrier: extra_surf,
                    });
                }
                shell_faces.push(AsmHistoricalRelation {
                    owner_ref: shell_slot,
                    member_refs: my_faces,
                });
                shell_wire_edges.push(AsmHistoricalRelation {
                    owner_ref: shell_slot,
                    member_refs: Vec::new(),
                });
                shell_free_vertices.push(AsmHistoricalRelation {
                    owner_ref: shell_slot,
                    member_refs: Vec::new(),
                });
            }
            AsmHistoricalTopology {
                bodies: bodies.into(),
                regions: regions.into(),
                shells: shells.into(),
                faces: faces.into(),
                surfaces: surfaces.into(),
                body_regions: body_regions.into(),
                region_shells: region_shells.into(),
                shell_faces: shell_faces.into(),
                shell_wire_edges: shell_wire_edges.into(),
                shell_free_vertices: shell_free_vertices.into(),
                face_loops: face_loops.into(),
                face_surfaces: face_surfaces.into(),
                ..Default::default()
            }
        };

        // Build states newest-first as `test_support::history::history` expects.
        let mut raw_states = Vec::new();
        for rev_idx in 0..usize::try_from(num_states).unwrap() {
            let s = num_states - i64::try_from(rev_idx).unwrap();
            let node_index = s - 1;
            let next_ref = (s > 1).then_some(s - 2);
            let mut st = delta_state(
                format!("f3d:BREP.main.smbh:asm-delta-state#{s}"),
                &history_id,
                s,
            );
            st.node_index = node_index;
            st.next_ref = next_ref;
            raw_states.push((st, Some(make_topo(s)), Vec::new()));
        }
        let history = build_history(history_id, 0, None, false, raw_states);
        let order = history.states_oldest_first().unwrap();
        let state_slice = history.states();

        // Populate synthetic TouchCache covering all active states with mixed NoChange,
        // deleted=false touches, deleted=true touches, and Touched(None) stops.
        let mut cache: TouchCache = FastMap::default();
        for (rank, &idx) in order.iter().enumerate() {
            let st = &state_slice[idx];
            let ptr = std::ptr::from_ref(st).addr();
            if st.transition.as_ref().is_some_and(|t| t.geometry_unchanged) {
                continue;
            }
            let (f_touch, t_touch) = match rank {
                4 => (
                    CachedStateTouch::Touched(Some(vec![101, 105, 110])),
                    CachedStateTouch::NoChange,
                ),
                8 => (
                    CachedStateTouch::NoChange,
                    CachedStateTouch::Touched(Some(vec![102, 105, 112])),
                ),
                13 => (
                    CachedStateTouch::Touched(Some(vec![103])),
                    CachedStateTouch::Touched(None),
                ),
                17 => (CachedStateTouch::Touched(None), CachedStateTouch::NoChange),
                _ => (CachedStateTouch::NoChange, CachedStateTouch::NoChange),
            };
            cache.insert((ptr, false), f_touch);
            cache.insert((ptr, true), t_touch);
        }

        let body_ids: Vec<BodyId> = (100..(100 + num_bodies))
            .map(|slot| BodyId::mint(format!("f3d:brep/main.smbh/brep:entity#{slot}")).unwrap())
            .collect();
        let features: Vec<FeatureId> = (0..4)
            .map(|i| FeatureId::mint(format!("test:model:feature#{i}")).unwrap())
            .collect();
        let mut changes = Vec::new();
        for (idx, body) in body_ids.iter().enumerate() {
            let start_state = i64::try_from((idx % 6) + 1).unwrap();
            changes.push(Change {
                feature: &features[0],
                ordinal: 1,
                bodies: std::slice::from_ref(body),
                placement: Some(PlacedState {
                    history: 0,
                    state_id: start_state,
                }),
            });
            if idx % 2 == 0 {
                changes.push(Change {
                    feature: &features[1],
                    ordinal: 2,
                    bodies: std::slice::from_ref(body),
                    placement: Some(PlacedState {
                        history: 0,
                        state_id: num_states,
                    }),
                });
            }
        }

        let inverted =
            InvertedTouchIndex::build(&history, order.clone(), &cache, true, &changes, 0);

        // Differential check across every (body, start, end, tight_budget) combination!
        for body_slot in [100_i64, 101, 102, 103, 105, 110, 112, 120] {
            for prev in [1_i64, 3, 5, 9, 14] {
                for curr_rank in [6_usize, 11, 14, 18, 23] {
                    let curr = &state_slice[order[curr_rank]];
                    for budget in [0_usize, 1, 2, 5, 10, 15, 30, 100] {
                        let w_fast = WorkBudget::new(budget);
                        let w_ref = WorkBudget::new(budget);
                        let got = inverted
                            .changed_after(prev, curr, body_slot, &w_fast)
                            .unwrap();
                        let mut ref_store = TouchStore::Local(&mut cache);
                        let mut ref_revs = None;
                        let expected = changed_after_with_store(
                            &history,
                            true,
                            (prev, curr),
                            body_slot,
                            &w_ref,
                            (&mut ref_store, &mut ref_revs),
                        );
                        assert_eq!(
                            got, expected,
                            "changed_after mismatch body={body_slot} prev={prev} curr={} budget={budget}",
                            curr.state_id
                        );
                        assert_eq!(w_fast.exhausted(), w_ref.exhausted());
                        assert_eq!(w_fast.remaining(), w_ref.remaining());
                    }
                }
            }
        }

        // Differential check for interior_gap across every body and tight budgets!
        for (idx, body) in body_ids.iter().enumerate() {
            if idx % 2 != 0 {
                continue;
            }
            let slot = 100 + i64::try_from(idx).unwrap();
            for budget in [0_usize, 1, 3, 7, 12, 20, 40, 200] {
                let w_fast = WorkBudget::new(budget);
                let w_ref = WorkBudget::new(budget);
                let got = match inverted.interior_gap(body, slot, &w_fast) {
                    GapLookup::Found(start, end, prev) => Some((start, end, prev)),
                    GapLookup::Clear => None,
                    GapLookup::Fallback => panic!("expected fast path for interior_gap"),
                };
                let mut ref_store = TouchStore::Local(&mut cache);
                let mut ref_revs = None;
                let expected = interior_gap(
                    &changes,
                    (0, &history),
                    (body, slot, &w_ref),
                    GapContext {
                        unique_history: true,
                        touch_store: &mut ref_store,
                        revisions: &mut ref_revs,
                        inverted: None,
                    },
                );
                assert_eq!(
                    got, expected,
                    "interior_gap mismatch body={slot} budget={budget}"
                );
                assert_eq!(w_fast.exhausted(), w_ref.exhausted());
                assert_eq!(w_fast.remaining(), w_ref.remaining());
            }
        }

        // Verify 1T == 16T determinism on collect_with_work with >= 16 group_jobs!
        let histories = vec![history];
        let serial = cadmpeg_core::parallelism::serially(|| {
            collect_with_work(
                &changes,
                &histories,
                Some("main.smbh"),
                &WorkBudget::new(1 << 20),
            )
        });
        let parallel = collect_with_work(
            &changes,
            &histories,
            Some("main.smbh"),
            &WorkBudget::new(1 << 20),
        );
        assert_eq!(format!("{serial:?}"), format!("{parallel:?}"));
    }

    #[test]
    fn precompute_touch_cache_keeps_shared_ranks_and_multi_history_matches_serial() {
        use crate::test_support::history::{delta_state, history as build_history};
        use cadmpeg_f3d_native::history_records::{
            AsmHistoricalCarrierBinding, AsmHistoricalRelation,
        };

        let make_history = |id: &str, num_states: i64, body_base: i64, num_bodies: i64| {
            let make_topo = |s: i64| {
                let mut bodies = Vec::new();
                let mut regions = Vec::new();
                let mut shells = Vec::new();
                let mut faces = Vec::new();
                let mut surfaces = Vec::new();
                let mut body_regions = Vec::new();
                let mut region_shells = Vec::new();
                let mut shell_faces = Vec::new();
                let mut shell_wire_edges = Vec::new();
                let mut shell_free_vertices = Vec::new();
                let mut face_loops = Vec::new();
                let mut face_surfaces = Vec::new();
                for b in 0..num_bodies {
                    let body_slot = body_base + b;
                    let region_slot = body_base * 10 + b;
                    let shell_slot = body_base * 20 + b;
                    let face_slot = body_base * 30 + b * 2;
                    let surf_slot = body_base * 40 + b * 2;
                    bodies.push(body_slot);
                    regions.push(region_slot);
                    shells.push(shell_slot);
                    faces.push(face_slot);
                    surfaces.push(surf_slot);
                    body_regions.push(AsmHistoricalRelation {
                        owner_ref: body_slot,
                        member_refs: vec![region_slot],
                    });
                    region_shells.push(AsmHistoricalRelation {
                        owner_ref: region_slot,
                        member_refs: vec![shell_slot],
                    });
                    let mut my_faces = vec![face_slot];
                    face_loops.push(AsmHistoricalRelation {
                        owner_ref: face_slot,
                        member_refs: Vec::new(),
                    });
                    face_surfaces.push(AsmHistoricalCarrierBinding {
                        entity: face_slot,
                        carrier: surf_slot,
                    });
                    if b == (s % num_bodies) && s % 3 != 0 {
                        let extra_face = face_slot + 1;
                        let extra_surf = surf_slot + 1;
                        faces.push(extra_face);
                        surfaces.push(extra_surf);
                        my_faces.push(extra_face);
                        face_loops.push(AsmHistoricalRelation {
                            owner_ref: extra_face,
                            member_refs: Vec::new(),
                        });
                        face_surfaces.push(AsmHistoricalCarrierBinding {
                            entity: extra_face,
                            carrier: extra_surf,
                        });
                    }
                    shell_faces.push(AsmHistoricalRelation {
                        owner_ref: shell_slot,
                        member_refs: my_faces,
                    });
                    shell_wire_edges.push(AsmHistoricalRelation {
                        owner_ref: shell_slot,
                        member_refs: Vec::new(),
                    });
                    shell_free_vertices.push(AsmHistoricalRelation {
                        owner_ref: shell_slot,
                        member_refs: Vec::new(),
                    });
                }
                AsmHistoricalTopology {
                    bodies: bodies.into(),
                    regions: regions.into(),
                    shells: shells.into(),
                    faces: faces.into(),
                    surfaces: surfaces.into(),
                    body_regions: body_regions.into(),
                    region_shells: region_shells.into(),
                    shell_faces: shell_faces.into(),
                    shell_wire_edges: shell_wire_edges.into(),
                    shell_free_vertices: shell_free_vertices.into(),
                    face_loops: face_loops.into(),
                    face_surfaces: face_surfaces.into(),
                    ..Default::default()
                }
            };
            let mut raw_states = Vec::new();
            for rev_idx in 0..usize::try_from(num_states).unwrap() {
                let s = num_states - i64::try_from(rev_idx).unwrap();
                let node_index = s - 1;
                let next_ref = (s > 1).then_some(s - 2);
                let mut st = delta_state(format!("f3d:BREP.{id}:asm-delta-state#{s}"), id, s);
                st.node_index = node_index;
                st.next_ref = next_ref;
                raw_states.push((st, Some(make_topo(s)), Vec::new()));
            }
            build_history(id.to_owned(), 0, None, false, raw_states)
        };

        // 1 heavy straggler history (24 states, 20 bodies) + 19 small balanced histories (10 states, 3 bodies).
        let mut histories = Vec::new();
        histories.push(make_history("heavy.smbh", 24, 100, 20));
        for h in 1..20_usize {
            histories.push(make_history(
                &format!("small_{h}.smbh"),
                10,
                i64::try_from(1000 + h * 100).unwrap(),
                3,
            ));
        }

        let mut body_ids = Vec::new();
        let mut body_meta = Vec::new();
        for (h_idx, hist) in histories.iter().enumerate() {
            let base = if h_idx == 0 {
                100_i64
            } else {
                i64::try_from(1000 + h_idx * 100).unwrap()
            };
            let count = if h_idx == 0 { 20_i64 } else { 3_i64 };
            let head = hist
                .states_oldest_first()
                .and_then(|o| o.last().copied())
                .map(|idx| hist.states()[idx].state_id)
                .unwrap();
            for offset in 0..count {
                let slot = base + offset;
                body_ids.push(
                    BodyId::mint(format!("f3d:brep/{}/brep:entity#{slot}", hist.id)).unwrap(),
                );
                body_meta.push((h_idx, offset, head));
            }
        }
        let features: Vec<FeatureId> = (0..3)
            .map(|i| FeatureId::mint(format!("test:model:feature#{i}")).unwrap())
            .collect();
        let mut changes = Vec::new();
        for (idx, &(h_idx, offset, head)) in body_meta.iter().enumerate() {
            let body = &body_ids[idx];
            // Body 0 on heavy history starts at state 1 (needs rank 5!).
            // Body 1 on heavy history is placed at states [1, 6, head] (used to wipe rank 5!).
            if h_idx == 0 && offset == 1 {
                for (ord, st) in [(1_u64, 1_i64), (2, 6), (3, head)] {
                    changes.push(Change {
                        feature: &features[usize::try_from(ord - 1).unwrap()],
                        ordinal: ord,
                        bodies: std::slice::from_ref(body),
                        placement: Some(PlacedState {
                            history: h_idx,
                            state_id: st,
                        }),
                    });
                }
            } else {
                let start = if offset % 2 == 0 { 1 } else { 3 };
                changes.push(Change {
                    feature: &features[0],
                    ordinal: 1,
                    bodies: std::slice::from_ref(body),
                    placement: Some(PlacedState {
                        history: h_idx,
                        state_id: start,
                    }),
                });
                if offset % 3 == 0 {
                    changes.push(Change {
                        feature: &features[1],
                        ordinal: 2,
                        bodies: std::slice::from_ref(body),
                        placement: Some(PlacedState {
                            history: h_idx,
                            state_id: head,
                        }),
                    });
                }
            }
        }

        // Verify precompute_touch_cache does NOT clear rank 5 needed by body 0!
        let heavy = &histories[0];
        let heavy_states = cadmpeg_f3d_native::history_records::states::history_state_index(heavy);
        let heavy_jobs: Vec<(usize, &BodyId, &Change<'_>)> = changes
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                (c.placement.is_some_and(|p| p.history == 0)).then_some((i, &c.bodies[0], c))
            })
            .collect();
        let pool = std::sync::Arc::new(cadmpeg_core::decode::AtomicWorkPool::new(1 << 20, 4));
        let cache = precompute_touch_cache(
            &changes,
            0,
            heavy,
            &heavy_states,
            &heavy_jobs,
            (&pool, 1 << 20, 4),
        )
        .expect("precompute_touch_cache");
        let order = heavy.states_oldest_first().unwrap();
        let inverted = InvertedTouchIndex::build(heavy, order.clone(), &cache, true, &changes, 0);
        let head_state = &heavy.states()[*order.last().unwrap()];
        assert!(
            inverted
                .changed_after(1, head_state, 100, &WorkBudget::new(1 << 16))
                .is_some(),
            "shared rank 5 must stay cached so InvertedTouchIndex never falls back"
        );

        // Verify 1T == 16T determinism across straggler + balanced multi-history groups.
        let serial = cadmpeg_core::parallelism::serially(|| {
            collect_with_work(
                &changes,
                &histories,
                Some("heavy.smbh"),
                &WorkBudget::new(1 << 22),
            )
        });
        let parallel = collect_with_work(
            &changes,
            &histories,
            Some("heavy.smbh"),
            &WorkBudget::new(1 << 22),
        );
        assert_eq!(format!("{serial:?}"), format!("{parallel:?}"));
    }

    #[test]
    fn collect_with_work_1t_eq_16t_across_tight_budgets_multi_history_and_one_job_straggler() {
        use crate::test_support::history::{delta_state, history as build_history};
        use cadmpeg_f3d_native::history_records::{
            AsmEntityVersion, AsmHistoricalCarrierBinding, AsmHistoricalRelation,
        };

        let make_history = |name: &str, num_states: i64, body_base: i64, num_bodies: i64| {
            let history_id = format!("f3d:BREP.{name}:asm-history#0");
            // Keep body offset 0 untouched across all states so both fast-path and collect_group
            // must walk the full history; mutate bystander bodies (1..num_bodies) on every state.
            let mutable_bodies = (num_bodies - 1).max(1);
            let make_topo = |s: i64| {
                let mut bodies = Vec::new();
                let mut regions = Vec::new();
                let mut shells = Vec::new();
                let mut faces = Vec::new();
                let mut surfaces = Vec::new();
                let mut body_regions = Vec::new();
                let mut region_shells = Vec::new();
                let mut shell_faces = Vec::new();
                let mut shell_wire_edges = Vec::new();
                let mut shell_free_vertices = Vec::new();
                let mut face_loops = Vec::new();
                let mut face_surfaces = Vec::new();
                let touched_b = if num_bodies > 1 {
                    1 + (s % mutable_bodies)
                } else {
                    0
                };
                for b in 0..num_bodies {
                    let body_slot = body_base + b;
                    let region_slot = body_base * 10 + b;
                    let shell_slot = body_base * 20 + b;
                    let face_slot = body_base * 30 + b * 2;
                    let surf_slot = body_base * 40 + b * 2;
                    bodies.push(body_slot);
                    regions.push(region_slot);
                    shells.push(shell_slot);
                    faces.push(face_slot);
                    surfaces.push(surf_slot);
                    body_regions.push(AsmHistoricalRelation {
                        owner_ref: body_slot,
                        member_refs: vec![region_slot],
                    });
                    region_shells.push(AsmHistoricalRelation {
                        owner_ref: region_slot,
                        member_refs: vec![shell_slot],
                    });
                    let mut my_faces = vec![face_slot];
                    face_loops.push(AsmHistoricalRelation {
                        owner_ref: face_slot,
                        member_refs: Vec::new(),
                    });
                    face_surfaces.push(AsmHistoricalCarrierBinding {
                        entity: face_slot,
                        carrier: surf_slot,
                    });
                    if b == touched_b {
                        let extra_face = face_slot + 1;
                        let extra_surf = surf_slot + 1;
                        faces.push(extra_face);
                        surfaces.push(extra_surf);
                        my_faces.push(extra_face);
                        face_loops.push(AsmHistoricalRelation {
                            owner_ref: extra_face,
                            member_refs: Vec::new(),
                        });
                        face_surfaces.push(AsmHistoricalCarrierBinding {
                            entity: extra_face,
                            carrier: extra_surf,
                        });
                    }
                    shell_faces.push(AsmHistoricalRelation {
                        owner_ref: shell_slot,
                        member_refs: my_faces,
                    });
                    shell_wire_edges.push(AsmHistoricalRelation {
                        owner_ref: shell_slot,
                        member_refs: Vec::new(),
                    });
                    shell_free_vertices.push(AsmHistoricalRelation {
                        owner_ref: shell_slot,
                        member_refs: Vec::new(),
                    });
                }
                AsmHistoricalTopology {
                    bodies: bodies.into(),
                    regions: regions.into(),
                    shells: shells.into(),
                    faces: faces.into(),
                    surfaces: surfaces.into(),
                    body_regions: body_regions.into(),
                    region_shells: region_shells.into(),
                    shell_faces: shell_faces.into(),
                    shell_wire_edges: shell_wire_edges.into(),
                    shell_free_vertices: shell_free_vertices.into(),
                    face_loops: face_loops.into(),
                    face_surfaces: face_surfaces.into(),
                    ..Default::default()
                }
            };
            let mut raw_states = Vec::new();
            for rev_idx in 0..usize::try_from(num_states).unwrap() {
                let s = num_states - i64::try_from(rev_idx).unwrap();
                let node_index = s - 1;
                let next_ref = (s > 1).then_some(s - 2);
                let mut st = delta_state(
                    format!("f3d:BREP.{name}:asm-delta-state#{s}"),
                    &history_id,
                    s,
                );
                st.node_index = node_index;
                st.next_ref = next_ref;
                let versions = (0..num_bodies)
                    .map(|b| AsmEntityVersion {
                        entity_ref: body_base + b,
                        record_ref: if b == 0 { b + 1 } else { s * 1000 + b },
                    })
                    .collect();
                raw_states.push((st, Some(make_topo(s)), versions));
            }
            let mut built = build_history(history_id, 0, None, false, raw_states);
            built.set_tail_records(FastMap::default());
            built
        };

        // 1-job straggler (40 states, 12 bodies in topology, 1 job on untouched body 0)
        // + 1 heavy multi-job history (24 states, 18 jobs >= 16 to exercise TouchStore::Layered)
        // + 16 balanced histories (mix of 1-job >=8 states, 2-job >=8 states, and <8-state Window).
        let mut history_names = Vec::new();
        let mut histories = Vec::new();
        history_names.push("straggler.smbh".to_owned());
        histories.push(make_history("straggler.smbh", 40, 100, 12));
        history_names.push("layered.smbh".to_owned());
        histories.push(make_history("layered.smbh", 24, 200, 18));
        for h in 0..16_usize {
            let name = format!("balanced_{h}.smbh");
            let states = if h < 4 { 5 } else { 10 };
            let bodies = if h % 2 == 0 { 4 } else { 5 };
            histories.push(make_history(
                &name,
                states,
                i64::try_from(1000 + h * 100).unwrap(),
                bodies,
            ));
            history_names.push(name);
        }

        let mut body_ids = Vec::new();
        let mut body_meta = Vec::new();
        for (h_idx, hist) in histories.iter().enumerate() {
            let (base, jobs_for_history) = match h_idx {
                0 => (100_i64, 1_i64),
                1 => (200_i64, 18_i64),
                _ => {
                    let b = h_idx - 2;
                    (
                        i64::try_from(1000 + b * 100).unwrap(),
                        if b % 2 == 0 { 1 } else { 2 },
                    )
                }
            };
            let head = hist
                .states_oldest_first()
                .and_then(|o| o.last().copied())
                .map(|idx| hist.states()[idx].state_id)
                .unwrap();
            for offset in 0..jobs_for_history {
                let slot = base + offset;
                body_ids.push(
                    BodyId::mint(format!(
                        "f3d:brep/{}/brep:entity#{slot}",
                        history_names[h_idx]
                    ))
                    .unwrap(),
                );
                body_meta.push((h_idx, offset, head));
            }
        }
        let features: Vec<FeatureId> = (0..2)
            .map(|i| FeatureId::mint(format!("test:model:feature#{i}")).unwrap())
            .collect();
        let mut changes = Vec::new();
        for (idx, &(h_idx, offset, head)) in body_meta.iter().enumerate() {
            let body = &body_ids[idx];
            // Place at state 1 (so full history interval is walked); for every third layered body,
            // also place at head to exercise interior_gap alongside changed_after.
            changes.push(Change {
                feature: &features[0],
                ordinal: 1,
                bodies: std::slice::from_ref(body),
                placement: Some(PlacedState {
                    history: h_idx,
                    state_id: 1,
                }),
            });
            if h_idx == 1 && offset % 3 == 0 {
                changes.push(Change {
                    feature: &features[1],
                    ordinal: 2,
                    bodies: std::slice::from_ref(body),
                    placement: Some(PlacedState {
                        history: h_idx,
                        state_id: head,
                    }),
                });
            }
        }

        let full = 1 << 22;
        let serial_budget = WorkBudget::new(full);
        let serial_full = cadmpeg_core::parallelism::serially(|| {
            collect_with_work(&changes, &histories, Some("straggler.smbh"), &serial_budget)
        });
        let w_1t_fast = full - serial_budget.remaining();

        let parallel_budget = WorkBudget::new(full);
        let parallel_full = collect_with_work(
            &changes,
            &histories,
            Some("straggler.smbh"),
            &parallel_budget,
        );
        let w_par = full - parallel_budget.remaining();
        assert_eq!(format!("{serial_full:?}"), format!("{parallel_full:?}"));
        assert!(serial_full.unread.is_empty());
        assert!(w_1t_fast > 0);
        assert!(
            w_par >= w_1t_fast,
            "parallel work ({w_par}) must never be below 1T fast work ({w_1t_fast})"
        );

        let mut latest = BTreeMap::<&BodyId, &Change<'_>>::new();
        for change in &changes {
            for body in change.bodies {
                if latest
                    .get(body)
                    .is_none_or(|previous| previous.ordinal < change.ordinal)
                {
                    latest.insert(body, change);
                }
            }
        }
        let jobs: Vec<_> = latest
            .into_iter()
            .filter_map(|(body, change)| {
                let h = crate::history::brep_source::output_history(
                    [body],
                    &histories,
                    Some("straggler.smbh"),
                )?;
                Some((h, body, change))
            })
            .collect();
        let unique = unique_history_ids(&histories);
        let group_budget = WorkBudget::new(full);
        let _ = collect_group(&changes, &histories, &unique, &jobs, &group_budget);
        let w_collect_group = full - group_budget.remaining();
        assert!(
            w_collect_group > w_1t_fast,
            "fixture must separate W_1T_fast ({w_1t_fast}) from W_collect_group ({w_collect_group})"
        );

        let mut budgets = vec![
            0,
            1,
            w_1t_fast / 2,
            w_1t_fast.saturating_sub(1),
            w_1t_fast,
            w_1t_fast + 1,
            w_1t_fast.midpoint(w_par),
            w_par.saturating_sub(1),
            w_par,
            w_1t_fast.midpoint(w_collect_group),
            w_collect_group.saturating_sub(1),
            w_collect_group,
            full,
        ];
        budgets.sort_unstable();
        budgets.dedup();
        for budget in budgets {
            let serial = cadmpeg_core::parallelism::serially(|| {
                collect_with_work(
                    &changes,
                    &histories,
                    Some("straggler.smbh"),
                    &WorkBudget::new(budget),
                )
            });
            let parallel = collect_with_work(
                &changes,
                &histories,
                Some("straggler.smbh"),
                &WorkBudget::new(budget),
            );
            assert_eq!(
                format!("{serial:?}"),
                format!("{parallel:?}"),
                "1T != 16T at budget {budget} (w_1t_fast={w_1t_fast}, w_par={w_par}, w_collect_group={w_collect_group})"
            );
            if budget >= w_1t_fast {
                assert!(
                    serial.tails.iter().all(|tail| !tail.bounded),
                    "expected unbounded 1T fast path at budget {budget} >= {w_1t_fast}"
                );
            }
        }
    }

    #[test]
    fn changed_bodies_and_cached_closures_charge_the_same_work_budget() {
        use crate::test_support::history::{delta_state, history as build_history};
        let topo = |extra_face: bool| {
            let mut faces = vec![20];
            let mut face_loops = vec![AsmHistoricalRelation {
                owner_ref: 20,
                member_refs: Vec::new(),
            }];
            let mut face_surfaces = vec![AsmHistoricalCarrierBinding {
                entity: 20,
                carrier: 30,
            }];
            let mut shell_faces = vec![AsmHistoricalRelation {
                owner_ref: 12,
                member_refs: vec![20],
            }];
            if extra_face {
                faces.push(21);
                face_loops.push(AsmHistoricalRelation {
                    owner_ref: 21,
                    member_refs: Vec::new(),
                });
                face_surfaces.push(AsmHistoricalCarrierBinding {
                    entity: 21,
                    carrier: 31,
                });
                shell_faces[0].member_refs.push(21);
            }
            AsmHistoricalTopology {
                bodies: vec![10].into(),
                regions: vec![11].into(),
                shells: vec![12].into(),
                faces: faces.into(),
                body_regions: vec![AsmHistoricalRelation {
                    owner_ref: 10,
                    member_refs: vec![11],
                }]
                .into(),
                region_shells: vec![AsmHistoricalRelation {
                    owner_ref: 11,
                    member_refs: vec![12],
                }]
                .into(),
                shell_faces: shell_faces.into(),
                shell_wire_edges: vec![AsmHistoricalRelation {
                    owner_ref: 12,
                    member_refs: Vec::new(),
                }]
                .into(),
                shell_free_vertices: vec![AsmHistoricalRelation {
                    owner_ref: 12,
                    member_refs: Vec::new(),
                }]
                .into(),
                face_loops: face_loops.into(),
                face_surfaces: face_surfaces.into(),
                ..AsmHistoricalTopology::default()
            }
        };
        let id = "f3d:BREP.budget.smbh:asm-history#0".to_owned();
        let before = delta_state(format!("{id}:state#1"), &id, 1);
        let mut after = delta_state(format!("{id}:state#2"), &id, 2);
        after.next_ref = Some(1);
        let mut history = build_history(
            id,
            0,
            None,
            false,
            vec![
                (after, Some(topo(true)), Vec::new()),
                (before, Some(topo(false)), Vec::new()),
            ],
        );
        history.set_tail_records(FastMap::default());
        let (after_s, before_s) = (&history.states()[0], &history.states()[1]);
        let (left, right) = (topo(false), topo(true));
        let budget_uncached = WorkBudget::new(1000);
        let uncached = changed_bodies(
            &history,
            (before_s, after_s),
            (&left, &right),
            vec![10],
            &budget_uncached,
            &mut Revisions::new(&history),
        );
        let mut cache = CachedBodyClosures::from_topology(&left);
        let transition = cadmpeg_f3d_native::history_records::AsmHistoricalTransition {
            geometry_unchanged: false,
            previous_state_id: Some(1),
            records: cadmpeg_f3d_native::history_records::AsmHistoricalEntityDelta::default(),
            topology: cadmpeg_f3d_native::history_records::AsmHistoricalTopologyDelta::default(),
            record_revisions: Vec::new(),
            rows: cadmpeg_f3d_native::history_records::AsmHistoricalRowsDelta {
                shell_faces: cadmpeg_f3d_native::history_records::AsmHistoricalRowDelta {
                    removed: Vec::new(),
                    set: vec![AsmHistoricalRelation {
                        owner_ref: 12,
                        member_refs: vec![20, 21],
                    }],
                },
                face_loops: cadmpeg_f3d_native::history_records::AsmHistoricalRowDelta {
                    removed: Vec::new(),
                    set: vec![AsmHistoricalRelation {
                        owner_ref: 21,
                        member_refs: Vec::new(),
                    }],
                },
                face_surfaces: cadmpeg_f3d_native::history_records::AsmHistoricalRowDelta {
                    removed: Vec::new(),
                    set: vec![AsmHistoricalCarrierBinding {
                        entity: 21,
                        carrier: 31,
                    }],
                },
                ..Default::default()
            },
        };
        let undo = cache.advance_with_undo(&transition);
        let budget_cached = WorkBudget::new(1000);
        let cached = changed_bodies_with_cached_closures(
            (&history, before_s, after_s),
            (&left, &right),
            (&cache, &undo, &mut [None; 22]),
            vec![10],
            &mut FastMap::default(),
            &budget_cached,
            &mut Revisions::new(&history),
        );
        assert_eq!(uncached, cached);
        assert_eq!(budget_uncached.remaining(), budget_cached.remaining());
    }
}
