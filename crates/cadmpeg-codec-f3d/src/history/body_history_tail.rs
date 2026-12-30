// SPDX-License-Identifier: Apache-2.0
//! The body changes after the last feature that states a result.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use cadmpeg_core::decode::{work_units, WorkBudget};
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::report::loss::LossNote;

use super::body_closures::{BodyClosures, ClosureUndo, TopologyForwardMaps, WalkedClosures};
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

fn div_ceil_checked(value: usize, divisor: usize) -> Option<usize> {
    if value == 0 {
        return (divisor != 0).then_some(0);
    }
    value.checked_sub(1)?.checked_div(divisor)?.checked_add(1)
}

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

fn charge_tracked(work: &WorkBudget, amount: usize, failed: Option<&AtomicUsize>) -> bool {
    let was_exhausted = work.exhausted();
    if work.charge_by(amount) {
        true
    } else {
        if !was_exhausted {
            if let Some(failed) = failed {
                failed.fetch_max(amount, Ordering::Relaxed);
            }
        }
        false
    }
}

fn charge_slots(
    topology: &AsmHistoricalTopology,
    work: &WorkBudget,
    failed: Option<&AtomicUsize>,
) -> bool {
    let Some(slots) = topology_slots(topology) else {
        work.exhaust();
        return false;
    };
    charge_tracked(work, work_units(slots), failed)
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
    fn empty(history: &'h AsmHistory, unique_history: bool) -> Self {
        Self {
            history,
            order: Vec::new(),
            unique_history,
            rank_of: FastMap::default(),
            ambiguous_prefix: Vec::new(),
            uncached_prefix: Vec::new(),
            non_chain_prefix: Vec::new(),
            work_prefix: Vec::new(),
            stop_ranks: Vec::new(),
            body_touched: FastMap::default(),
            body_placements: FastMap::default(),
        }
    }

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

        let mut ambiguous_prefix = Vec::<usize>::new();
        let mut uncached_prefix = Vec::<usize>::new();
        let mut non_chain_prefix = Vec::<usize>::new();
        let mut work_prefix = Vec::<usize>::new();
        if let Some(cap) = len.checked_add(1_usize) {
            ambiguous_prefix.reserve(cap);
            uncached_prefix.reserve(cap);
            non_chain_prefix.reserve(cap);
            work_prefix.reserve(cap);
        }
        ambiguous_prefix.push(0_usize);
        uncached_prefix.push(0_usize);
        non_chain_prefix.push(0_usize);
        work_prefix.push(0_usize);

        let mut stop_ranks = Vec::new();
        let mut body_touched: FastMap<i64, Vec<(usize, u8)>> = FastMap::default();

        for (rank, &state_index) in order.iter().enumerate() {
            let state = &states[state_index];
            let is_ambiguous = rank_of.get(&state.state_id).copied().flatten().is_none();
            let Some(next_ambiguous) =
                ambiguous_prefix[rank].checked_add(usize::from(is_ambiguous))
            else {
                return Self::empty(history, unique_history);
            };
            ambiguous_prefix.push(next_ambiguous);

            let is_non_chain = rank.checked_sub(1).is_none_or(|prev_rank| {
                state
                    .transition
                    .as_ref()
                    .and_then(|tr| tr.previous_state_id)
                    != Some(states[order[prev_rank]].state_id)
            });
            let Some(next_non_chain) =
                non_chain_prefix[rank].checked_add(usize::from(is_non_chain))
            else {
                return Self::empty(history, unique_history);
            };
            non_chain_prefix.push(next_non_chain);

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
                let Some(next_uncached) = uncached_prefix[rank].checked_add(1) else {
                    return Self::empty(history, unique_history);
                };
                uncached_prefix.push(next_uncached);
                work_prefix.push(work_prefix[rank]);
                continue;
            };
            uncached_prefix.push(uncached_prefix[rank]);
            let Some(next_work) = work_prefix[rank].checked_add(2) else {
                return Self::empty(history, unique_history);
            };
            work_prefix.push(next_work);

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
        if self.order.is_empty() {
            return None;
        }
        if !self.unique_history || current.state_id == previous {
            return Some(true);
        }
        let Some(prev_rank) = self.rank_of.get(&previous).copied().flatten() else {
            return Some(true);
        };
        let Some(curr_rank) = self.rank_of.get(&current.state_id).copied().flatten() else {
            return Some(true);
        };
        let prev_after = prev_rank.checked_add(1)?;
        let curr_after = curr_rank.checked_add(1)?;
        if curr_rank <= prev_rank
            || !std::ptr::eq(
                std::ptr::from_ref(&self.history.states()[self.order[curr_rank]]),
                current,
            )
            || self.ambiguous_prefix[curr_after] != self.ambiguous_prefix[prev_after]
        {
            return Some(true);
        }
        let lo = prev_after;
        if self.uncached_prefix[curr_after] != self.uncached_prefix[lo] {
            return None;
        }
        let interval_len = curr_rank.checked_sub(prev_rank)?;
        if !work.charge_by(interval_len) {
            return Some(true);
        }
        if let Some((hit_rank, hit_cost)) = self.earliest_hit(lo, curr_rank, body) {
            let extra = self.work_prefix[hit_rank]
                .checked_sub(self.work_prefix[lo])?
                .checked_add(usize::from(hit_cost))?;
            if !work.charge_by(extra) {
                return Some(true);
            }
            return Some(true);
        }
        let extra = self.work_prefix[curr_after].checked_sub(self.work_prefix[lo])?;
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
        if placed.last().map(|&(r, _, _)| r) != len.checked_sub(1) {
            return GapLookup::Fallback;
        }
        if placed.len() < 2 {
            return GapLookup::Clear;
        }
        for pair in placed.windows(2) {
            let Some(lo) = pair[0].0.checked_add(1) else {
                return GapLookup::Fallback;
            };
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
            let Some(lo) = r_a.checked_add(1) else {
                return GapLookup::Fallback;
            };
            if lo >= r_b {
                continue;
            }
            let Some(hi) = r_b.checked_sub(1) else {
                continue;
            };
            if let Some((hit_rank, hit_cost)) = self.earliest_hit(lo, hi, slot) {
                let cost = hit_rank
                    .checked_sub(lo)
                    .and_then(|d| d.checked_add(1))
                    .and_then(|d| {
                        d.checked_add(self.work_prefix[hit_rank].checked_sub(self.work_prefix[lo])?)
                    })
                    .and_then(|d| d.checked_add(usize::from(hit_cost)));
                if cost.is_some_and(|cost| work.charge_if_affordable(cost)) {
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
                        let Some(next_rank) = rank.checked_add(1) else {
                            return GapLookup::Fallback;
                        };
                        let Some(diff) =
                            self.work_prefix[next_rank].checked_sub(self.work_prefix[rank])
                        else {
                            return GapLookup::Fallback;
                        };
                        diff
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
            let cost = r_b.checked_sub(lo).and_then(|d| {
                d.checked_add(self.work_prefix[r_b].checked_sub(self.work_prefix[lo])?)
            });
            if cost.is_some_and(|cost| work.charge_if_affordable(cost)) {
                continue;
            }
            for rank in lo..r_b {
                let Some(next_rank) = rank.checked_add(1) else {
                    return GapLookup::Fallback;
                };
                let Some(rank_work) =
                    self.work_prefix[next_rank].checked_sub(self.work_prefix[rank])
                else {
                    return GapLookup::Fallback;
                };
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
            let total_weight: Option<usize> = groups.iter().try_fold(0_usize, |acc, (h, g)| {
                acc.checked_add(group_weight(*h, g.len())?)
            });
            let mut heavy_split = 0_usize;
            while heavy_split < groups.len() {
                let (h_idx, ref g_jobs) = groups[heavy_split];
                let w = group_weight(h_idx, g_jobs.len());
                let is_straggler = histories[h_idx].states().len() >= 16
                    && match (w.and_then(|w| w.checked_mul(workers)), total_weight) {
                        (Some(scaled), Some(total)) => scaled > total,
                        (None, _) => true,
                        (Some(_), None) => false,
                    };
                if is_straggler {
                    let Some(next) = heavy_split.checked_add(1) else {
                        break;
                    };
                    heavy_split = next;
                } else {
                    break;
                }
            }
            let (heavy_groups, balanced_groups) = groups.split_at(heavy_split);
            let mut solo_end = 0_usize;
            if heavy_groups.len() >= 2 {
                let mut rest_heavy: Option<usize> =
                    heavy_groups.iter().try_fold(0_usize, |acc, (h, g)| {
                        acc.checked_add(group_weight(*h, g.len())?)
                    });
                while solo_end
                    .checked_add(1)
                    .is_some_and(|next| next < heavy_groups.len())
                {
                    let (h_idx, ref g_jobs) = heavy_groups[solo_end];
                    let w = group_weight(h_idx, g_jobs.len());
                    rest_heavy = match (rest_heavy, w) {
                        (Some(total), Some(weight)) => total.checked_sub(weight),
                        _ => None,
                    };
                    let dominates = match (w, rest_heavy) {
                        (Some(weight), Some(rest)) => weight > rest,
                        (None, _) => true,
                        (Some(_), None) => false,
                    };
                    if dominates {
                        let Some(next) = solo_end.checked_add(1) else {
                            break;
                        };
                        solo_end = next;
                    } else {
                        break;
                    }
                }
            }
            let (solo_groups, concurrent_heavy) = heavy_groups.split_at(solo_end);
            let mut results = Vec::with_capacity(groups.len());
            let mut ok = true;
            let any_impossible = AtomicBool::new(false);
            for (idx, &(history_index, ref group_jobs)) in solo_groups.iter().enumerate() {
                let mut impossible = false;
                let Some(group_tails) = eval_group_with_precompute(
                    changes,
                    histories,
                    &unique_histories,
                    (history_index, group_jobs),
                    (&pool, limit, workers),
                    Some((&mut impossible, idx == 0)),
                ) else {
                    ok = false;
                    if impossible {
                        any_impossible.store(true, Ordering::Relaxed);
                    }
                    break;
                };
                results.push(group_tails);
            }
            if ok && concurrent_heavy.len() >= 2 {
                let inner_workers = workers
                    .checked_div(concurrent_heavy.len())
                    .map_or(1, |w| w.max(1));
                let heavy_results = Schedule::at_once(workers).map(concurrent_heavy.len(), |g| {
                    let (history_index, group_jobs) = &concurrent_heavy[g];
                    let mut impossible = false;
                    let res = eval_group_with_precompute(
                        changes,
                        histories,
                        &unique_histories,
                        (*history_index, group_jobs),
                        (&pool, limit, inner_workers),
                        Some((&mut impossible, false)),
                    );
                    if impossible {
                        any_impossible.store(true, Ordering::Relaxed);
                    }
                    res
                });
                for result in heavy_results {
                    let Some(group_tails) = result else {
                        ok = false;
                        break;
                    };
                    results.push(group_tails);
                }
            } else if ok {
                for &(history_index, ref group_jobs) in concurrent_heavy {
                    let mut impossible = false;
                    let Some(group_tails) = eval_group_with_precompute(
                        changes,
                        histories,
                        &unique_histories,
                        (history_index, group_jobs),
                        (&pool, limit, workers),
                        Some((&mut impossible, solo_groups.is_empty())),
                    ) else {
                        ok = false;
                        if impossible {
                            any_impossible.store(true, Ordering::Relaxed);
                        }
                        break;
                    };
                    results.push(group_tails);
                }
            }
            if ok && !balanced_groups.is_empty() {
                let balanced_results = Schedule::at_once(workers).map(balanced_groups.len(), |g| {
                    let (history_index, group_jobs) = &balanced_groups[g];
                    let mut impossible = false;
                    let res = eval_group_with_precompute(
                        changes,
                        histories,
                        &unique_histories,
                        (*history_index, group_jobs),
                        (&pool, limit, 1),
                        Some((&mut impossible, false)),
                    );
                    if impossible {
                        any_impossible.store(true, Ordering::Relaxed);
                    }
                    res
                });
                for result in balanced_results {
                    let Some(group_tails) = result else {
                        ok = false;
                        break;
                    };
                    results.push(group_tails);
                }
            }
            if ok
                && limit
                    .checked_sub(pool.remaining())
                    .is_some_and(|used| work.charge_by(used))
            {
                return finish(results, unread);
            }
            if !ok && any_impossible.load(Ordering::Relaxed) {
                let tails = collect_group(changes, histories, &unique_histories, &jobs, work);
                return BodyHistoryTails { tails, unread };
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
                None,
            ) else {
                ok = false;
                break;
            };
            results.push(group_tails);
        }
        if ok
            && limit
                .checked_sub(serial_pool.remaining())
                .is_some_and(|used| work.charge_by(used))
        {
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
    impossible_on_limit: Option<(&mut bool, bool)>,
) -> Option<Vec<(usize, BodyHistoryTail)>> {
    let history = &histories[history_index];
    let unique_history = unique_histories[history_index];
    let mut touch_cache = precompute_touch_cache(
        changes,
        history_index,
        history,
        group_jobs,
        (pool, limit, workers),
        impossible_on_limit,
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
                let chunk_count = group_jobs
                    .len()
                    .checked_div(4)
                    .map_or(1, |limit| workers.min(limit).max(1));
                let chunk_len = div_ceil_checked(group_jobs.len(), chunk_count)?;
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
                            (&mut store, &mut revisions, Some(&inverted), None),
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
                    (&mut store, &mut revisions, Some(&inverted), None),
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
                    let state = history.state_by_id(placement.state_id)?;
                    win.position_of(state)
                })
                .map(|pos| {
                    if pos.checked_add(1) == Some(history.states().len()) {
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
    let mut cached_closures = WalkedClosures::default();
    let mut store = if window.is_some() {
        TouchStore::Window {
            cache: &mut touch_cache,
            window: &mut window,
            closures: Some(&mut cached_closures),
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
            (&mut store, &mut revisions, None, None),
        ) {
            group_tails.push((job_index, tail));
        }
    }
    drop(window);
    (!local.exhausted()).then_some(group_tails)
}

struct SharedRevisionLog {
    base: std::sync::Arc<FastMap<i64, i64>>,
    diff_log: Vec<(i64, Option<i64>)>,
    chunk_bounds: Vec<(usize, usize)>,
    max_first_rank: usize,
}

fn is_attribute_delta(
    delta: &cadmpeg_f3d_native::history_records::AsmHistoricalTopologyDelta,
) -> bool {
    let empty = cadmpeg_f3d_native::history_records::AsmHistoricalEntityDelta::default();
    delta.bodies.inserted.is_empty()
        && delta.bodies.deleted.is_empty()
        && [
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
        ]
        .into_iter()
        .all(|family| family == &empty)
}

fn compute_rev_prefix(history: &AsmHistory, order: &[usize]) -> Vec<usize> {
    let state_slice = history.states();
    let mut prefix: Vec<usize> = Vec::new();
    if let Some(cap) = order.len().checked_add(1) {
        prefix.reserve(cap);
    }
    prefix.push(0_usize);
    for &ord in order {
        let Some(delta) = state_slice[ord].transition.as_ref() else {
            break;
        };
        let Some(total_len) = delta
            .records
            .deleted
            .len()
            .checked_add(delta.record_revisions.len())
        else {
            break;
        };
        let debit = work_units(total_len);
        let Some(prev) = prefix.last().copied() else {
            break;
        };
        let Some(next) = prev.checked_add(debit) else {
            break;
        };
        prefix.push(next);
    }
    prefix
}

fn compute_pass1_min_work(
    history: &AsmHistory,
    order: &[usize],
    transitions: &[(usize, usize, usize)],
) -> Option<usize> {
    let Some(&(last_pos, _, _)) = transitions.last() else {
        return Some(0);
    };
    let state_slice = history.states();
    let limit_len = last_pos.checked_add(1)?;
    let mut rev_prefix = Vec::new();
    if let Some(cap) = limit_len.checked_add(1) {
        rev_prefix.reserve(cap);
    }
    rev_prefix.push(0_usize);
    let mut rev_open = true;
    let mut slots_at = Vec::with_capacity(limit_len);
    let mut cur_slots: Option<usize> = Some(0);
    for (rank, &ord) in order.iter().take(limit_len).enumerate() {
        let state = &state_slice[ord];
        let Some(delta) = state.transition.as_ref() else {
            rev_open = false;
            cur_slots = None;
            slots_at.push(None);
            continue;
        };
        if rev_open {
            match delta
                .records
                .deleted
                .len()
                .checked_add(delta.record_revisions.len())
                .map(work_units)
                .and_then(|debit| {
                    rev_prefix
                        .last()
                        .copied()
                        .and_then(|p| p.checked_add(debit))
                }) {
                Some(next) => rev_prefix.push(next),
                None => rev_open = false,
            }
        }
        let expected_prev = rank
            .checked_sub(1)
            .map(|prev_rank| state_slice[order[prev_rank]].state_id);
        if delta.previous_state_id != expected_prev {
            cur_slots = None;
        }
        cur_slots = cur_slots.and_then(|slots| {
            let families = [
                &delta.topology.bodies,
                &delta.topology.regions,
                &delta.topology.shells,
                &delta.topology.faces,
                &delta.topology.loops,
                &delta.topology.coedges,
                &delta.topology.edges,
                &delta.topology.vertices,
                &delta.topology.points,
                &delta.topology.surfaces,
                &delta.topology.curves,
                &delta.topology.pcurves,
            ];
            let (inserted, deleted) =
                families
                    .iter()
                    .try_fold((0usize, 0usize), |(ins, del), fam| {
                        Some((
                            ins.checked_add(fam.inserted.len())?,
                            del.checked_add(fam.deleted.len())?,
                        ))
                    })?;
            slots.checked_sub(deleted)?.checked_add(inserted)
        });
        slots_at.push(cur_slots);
    }
    let has_tail_records = history.tail_records().is_some();
    let mut min_work: Option<usize> = Some(0);
    let mut max_attr_before_rank: Option<usize> = None;
    for &(pos, state_index, before_index) in transitions {
        let Some(before_rank) = pos.checked_sub(1) else {
            continue;
        };
        if order.get(before_rank) != Some(&before_index) {
            continue;
        }
        let Some(transition) = state_slice[state_index].transition.as_ref() else {
            continue;
        };
        if is_attribute_delta(&transition.topology) {
            if has_tail_records
                && before_rank
                    .checked_add(1)
                    .is_some_and(|next| next < rev_prefix.len())
            {
                max_attr_before_rank =
                    Some(max_attr_before_rank.map_or(before_rank, |r| r.max(before_rank)));
            }
            continue;
        }
        let (Some(left_slots), Some(right_slots)) = (
            slots_at.get(before_rank).copied().flatten(),
            slots_at.get(pos).copied().flatten(),
        ) else {
            continue;
        };
        let families = [
            &transition.topology.bodies,
            &transition.topology.regions,
            &transition.topology.shells,
            &transition.topology.faces,
            &transition.topology.loops,
            &transition.topology.coedges,
            &transition.topology.edges,
            &transition.topology.vertices,
            &transition.topology.points,
            &transition.topology.surfaces,
            &transition.topology.curves,
            &transition.topology.pcurves,
        ];
        let has_deleted = families.iter().any(|f| !f.deleted.is_empty());
        let has_gained = families
            .iter()
            .any(|f| !f.inserted.is_empty() || !f.updated.is_empty());
        if has_deleted {
            min_work = min_work.and_then(|acc| acc.checked_add(work_units(left_slots)));
        }
        if has_gained {
            min_work = min_work.and_then(|acc| acc.checked_add(work_units(right_slots)));
        }
    }
    if let Some(attr_rank) = max_attr_before_rank {
        if let Some(&rev_cost) = attr_rank
            .checked_add(1)
            .and_then(|next| rev_prefix.get(next))
        {
            min_work = min_work.and_then(|acc| acc.checked_add(rev_cost));
        }
    }
    min_work
}

fn precompute_touch_cache<'h>(
    changes: &[Change<'_>],
    history_index: usize,
    history: &'h AsmHistory,
    group_jobs: &[(usize, &BodyId, &Change<'_>)],
    (pool, limit, workers): (
        &std::sync::Arc<cadmpeg_core::decode::AtomicWorkPool>,
        usize,
        usize,
    ),
    impossible_on_limit: Option<(&mut bool, bool)>,
) -> Option<TouchCache> {
    let Some(order) = history.states_oldest_first() else {
        return Some(FastMap::default());
    };
    let len = order.len();
    if len < 8 || workers == 0 {
        return Some(FastMap::default());
    }
    let state_slice = history.states();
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
        if history.links().repeats(placement.state_id) {
            continue;
        }
        let Some(&cur_rank) = rank_of.get(&placement.state_id) else {
            continue;
        };
        if let Some(next_rank) = cur_rank.checked_add(1) {
            if next_rank == len {
                if let Some(placed_ranks) = placed_by_body.get_mut(body) {
                    placed_ranks.sort_unstable();
                    placed_ranks.dedup();
                    for pair in placed_ranks.windows(2) {
                        if let Some(start) = pair[0].checked_add(1) {
                            if start < pair[1] {
                                for flag in &mut needed[start..pair[1]] {
                                    *flag = true;
                                }
                            }
                        }
                    }
                }
            } else {
                for flag in &mut needed[next_rank..len] {
                    *flag = true;
                }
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
        let Some(before_index) = history.links().state(prev_id) else {
            continue;
        };
        transitions.push((pos, state_index, before_index));
    }
    if transitions.len() < 2 {
        return Some(FastMap::default());
    }
    let min_work = compute_pass1_min_work(history, &order, &transitions);
    if min_work.is_none_or(|min_work| min_work > limit) {
        if let Some((impossible, _)) = impossible_on_limit {
            *impossible = true;
        }
        return None;
    }
    let chunk_len_opt = super::binding_histories::checkpoint_chunk_len(
        history.states().len(),
        transitions.len(),
        (workers, 2),
    );
    let mut shared_revs: Option<SharedRevisionLog> = None;
    let mut prefix_revs_charge = 0usize;
    let mut prefix_rev_prefix: Vec<usize> = Vec::new();
    if let Some(chunk_len) = chunk_len_opt {
        let ranges: Vec<std::ops::Range<usize>> = (0..transitions.len())
            .step_by(chunk_len)
            .map(|start| {
                let end = start
                    .checked_add(chunk_len)
                    .map_or(transitions.len(), |end| end.min(transitions.len()));
                start..end
            })
            .collect();
        let actual_chunks = ranges.len();
        let mut chunk_before_ranks: Vec<usize> = Vec::with_capacity(actual_chunks);
        let mut ascending_chain = true;
        for range in &ranges {
            let (first_pos, _, first_before) = transitions[range.start];
            let Some(first_before_rank) = first_pos.checked_sub(1) else {
                ascending_chain = false;
                break;
            };
            if order.get(first_before_rank) != Some(&first_before) {
                ascending_chain = false;
                break;
            }
            if chunk_before_ranks
                .last()
                .is_some_and(|&prev| first_before_rank <= prev)
            {
                ascending_chain = false;
                break;
            }
            for &(pos, _, b_idx) in &transitions[range.clone()] {
                if pos
                    .checked_sub(1)
                    .is_none_or(|r| order.get(r) != Some(&b_idx))
                {
                    ascending_chain = false;
                    break;
                }
            }
            if !ascending_chain {
                break;
            }
            chunk_before_ranks.push(first_before_rank);
        }
        if ascending_chain && chunk_before_ranks.len() == actual_chunks {
            let prefix_budget = WorkBudget::drawing_from(pool, limit);
            let first_rank = chunk_before_ranks[0];
            let &max_first_rank = chunk_before_ranks.last()?;
            if let Some(cap) = max_first_rank.checked_add(2) {
                prefix_rev_prefix.reserve(cap);
            }
            prefix_rev_prefix.push(0);
            let mut base_versions = FastMap::default();
            let mut ok = true;
            for &ord in &order[..=first_rank] {
                let Some(delta) = state_slice[ord].transition.as_ref() else {
                    ok = false;
                    break;
                };
                let Some(total_len) = delta
                    .records
                    .deleted
                    .len()
                    .checked_add(delta.record_revisions.len())
                else {
                    ok = false;
                    break;
                };
                let debit = work_units(total_len);
                if !prefix_budget.charge_by(debit) {
                    ok = false;
                    break;
                }
                prefix_revs_charge = prefix_revs_charge.checked_add(debit)?;
                prefix_rev_prefix.push(prefix_revs_charge);
                for slot in &delta.records.deleted {
                    base_versions.remove(slot);
                }
                base_versions.extend(
                    delta
                        .record_revisions
                        .iter()
                        .map(|row| (row.entity_ref, row.record_ref)),
                );
            }
            let mut diff_log: Vec<(i64, Option<i64>)> = Vec::new();
            let mut chunk_bounds: Vec<(usize, usize)> = Vec::with_capacity(actual_chunks);
            if ok {
                chunk_bounds.push((first_rank, 0));
                let mut cur_rank = first_rank;
                for &target_rank in &chunk_before_ranks[1..] {
                    let Some(step_start) = cur_rank.checked_add(1) else {
                        ok = false;
                        break;
                    };
                    for &ord in &order[step_start..=target_rank] {
                        let Some(delta) = state_slice[ord].transition.as_ref() else {
                            ok = false;
                            break;
                        };
                        let Some(total_len) = delta
                            .records
                            .deleted
                            .len()
                            .checked_add(delta.record_revisions.len())
                        else {
                            ok = false;
                            break;
                        };
                        let debit = work_units(total_len);
                        if !prefix_budget.charge_by(debit) {
                            ok = false;
                            break;
                        }
                        prefix_revs_charge = prefix_revs_charge.checked_add(debit)?;
                        prefix_rev_prefix.push(prefix_revs_charge);
                        for &slot in &delta.records.deleted {
                            diff_log.push((slot, None));
                        }
                        for row in &delta.record_revisions {
                            diff_log.push((row.entity_ref, Some(row.record_ref)));
                        }
                    }
                    if !ok {
                        break;
                    }
                    cur_rank = target_rank;
                    chunk_bounds.push((target_rank, diff_log.len()));
                }
            }
            if !ok {
                return None;
            }
            shared_revs = Some(SharedRevisionLog {
                base: std::sync::Arc::new(base_versions),
                diff_log,
                chunk_bounds,
                max_first_rank,
            });
        }
    }
    let has_shared_revs = shared_revs.is_some();
    let max_first_rank = shared_revs.as_ref().map_or(0, |s| s.max_first_rank);
    let failed_debit = AtomicUsize::new(0);
    let max_rev_rank = AtomicUsize::new(0);
    let any_rev_used = AtomicBool::new(false);
    let run_chunk = |chunk_idx: usize,
                     chunk: &[(usize, usize, usize)],
                     local: &WorkBudget|
     -> Option<Vec<(usize, bool, CachedStateTouch)>> {
        let mut revisions: Option<Revisions<'h>> = shared_revs.as_ref().and_then(|shared| {
            let (rank, diff_end) = shared.chunk_bounds[chunk_idx];
            Some(Revisions::from_shared(
                history,
                std::sync::Arc::clone(&shared.base),
                &shared.diff_log[..diff_end],
                rank.checked_add(1)?,
                shared.max_first_rank,
            ))
        });
        let mut prev_topo: Option<(usize, AsmHistoricalTopology)> = None;
        let mut closures = WalkedClosures::default();
        let mut entries: Vec<(usize, bool, CachedStateTouch)> = Vec::new();
        for &(pos, state_index, before_index) in chunk {
            let before = &state_slice[before_index];
            let state = &state_slice[state_index];
            let Some(transition) = state.transition.as_ref() else {
                continue;
            };
            let revs = revisions.get_or_insert_with(|| Revisions::new(history));
            let attr = attribute_only(before, state, local, revs, Some(&failed_debit));
            if let Some(max_r) = revs.max_rev_rank {
                any_rev_used.store(true, Ordering::Relaxed);
                max_rev_rank.fetch_max(max_r, Ordering::Relaxed);
            }
            if attr {
                for deleted in [false, true] {
                    entries.push((state_index, deleted, CachedStateTouch::NoChange));
                }
                continue;
            }
            if local.exhausted() {
                return None;
            }
            let left_opt = match prev_topo.take() {
                Some((prev_pos, mut topo))
                    if prev_pos < pos
                        && pos
                            .checked_sub(1)
                            .is_some_and(|prev| order.get(prev) == Some(&before_index)) =>
                {
                    let mut ok = true;
                    if let Some(start_step) = prev_pos.checked_add(1) {
                        for step_pos in start_step..pos {
                            let Some(step_prev_rank) = step_pos.checked_sub(1) else {
                                ok = false;
                                break;
                            };
                            let step_prev = order[step_prev_rank];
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
                        }
                    } else {
                        ok = false;
                    }
                    if ok {
                        Some(topo)
                    } else {
                        history.topology(before).map(|arc| (*arc).clone())
                    }
                }
                _ => history.topology(before).map(|arc| (*arc).clone()),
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
            let mut field_sorted = [None; 22];
            closures.hold(before_index, &left_topo);
            let deleted_bodies = if lost.is_empty() {
                None
            } else {
                if !charge_slots(&left_topo, local, Some(&failed_debit)) {
                    return None;
                }
                closures
                    .bodies_touching(before_index, &left_topo, &[&lost])
                    .and_then(|touched| touched.into_iter().next())
            };
            let undo =
                closures.pass_with_undo(Some(before_index), state_index, transition, &right_topo);
            let inserted_bodies = if gained.is_empty() {
                None
            } else {
                if !charge_slots(&right_topo, local, Some(&failed_debit)) {
                    return None;
                }
                closures
                    .bodies_touching(state_index, &right_topo, &[&gained])
                    .and_then(|touched| touched.into_iter().next())
            };
            let mut memo: FastMap<i64, bool> = FastMap::default();
            let forward = undo
                .as_ref()
                .and_then(|_| closures.held_forward(state_index));
            for (deleted, changed, bodies_opt) in [
                (true, &lost, deleted_bodies),
                (false, &gained, inserted_bodies),
            ] {
                let touch = eval_touch_bodies(changed, bodies_opt, local, |bodies| {
                    if let (Some(forward), Some(undo)) = (forward, undo.as_ref()) {
                        changed_bodies_with_cached_closures(
                            (history, before, state),
                            (&left_topo, &right_topo),
                            (forward, undo, &mut field_sorted),
                            bodies,
                            &mut memo,
                            (local, Some(&failed_debit)),
                            revs,
                        )
                    } else {
                        changed_bodies_tracked(
                            history,
                            (before, state),
                            (&left_topo, &right_topo),
                            bodies,
                            local,
                            Some(&failed_debit),
                            revs,
                        )
                    }
                })?;
                entries.push((state_index, deleted, touch));
            }
            if let Some(max_r) = revs.max_rev_rank {
                any_rev_used.store(true, Ordering::Relaxed);
                max_rev_rank.fetch_max(max_r, Ordering::Relaxed);
            }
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
            let chunk_idx = match chunk_len_opt {
                Some(cl) => range.start.checked_div(cl)?,
                None => 0,
            };
            let local = WorkBudget::drawing_from(pool, limit);
            run_chunk(chunk_idx, &transitions[range], &local)
        },
    );
    drop(shared_revs);
    if !chunk_results.iter().all(Option::is_some) {
        if let Some((impossible, use_pool_rem)) = impossible_on_limit {
            if use_pool_rem && (has_shared_revs || chunk_len_opt.is_none()) {
                let fail = failed_debit.load(Ordering::Relaxed);
                let unused_rev_tail = if !has_shared_revs {
                    Some(0)
                } else if !any_rev_used.load(Ordering::Relaxed) {
                    Some(prefix_revs_charge)
                } else {
                    let reached = max_rev_rank.load(Ordering::Relaxed).min(max_first_rank);
                    let used_in_prefix = reached
                        .checked_add(1)
                        .and_then(|next| prefix_rev_prefix.get(next).copied())
                        .unwrap_or(prefix_revs_charge);
                    prefix_revs_charge.checked_sub(used_in_prefix)
                };
                if let Some(bound) =
                    unused_rev_tail.and_then(|tail| pool.remaining().checked_add(tail))
                {
                    if fail > bound {
                        *impossible = true;
                    }
                }
            }
        }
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
type ClosureSlot = WalkedClosures;

enum TouchStore<'a, 'h> {
    Local(&'a mut TouchCache),
    Layered {
        shared: &'a TouchCache,
        local: &'a mut TouchCache,
    },
    Window {
        cache: &'a mut TouchCache,
        window: &'a mut Option<SlidingTopologies<'h>>,
        closures: Option<&'a mut ClosureSlot>,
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
                closures.as_deref_mut(),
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
    closures
        .bodies_touching(std::ptr::from_ref(state).addr(), topology, &[changed])
        .and_then(|touched| touched.into_iter().next())
}

#[derive(Clone)]
struct SpecSide {
    touch: CachedStateTouch,
    work_no_rev: usize,
    touched_revs: bool,
}

struct SpecTransition {
    before_rank: usize,
    attr_only: Option<usize>,
    attr_fail_work: usize,
    attr_touched_revs: bool,
    sides: [Option<SpecSide>; 2],
}

struct SpecState<'h> {
    history_index: usize,
    history: &'h AsmHistory,
    order: Vec<usize>,
    ranks: FastMap<*const AsmDeltaState, usize>,
    rev_prefix: Vec<usize>,
    rev_base: Option<(usize, std::sync::Arc<FastMap<i64, i64>>)>,
    cache: FastMap<usize, SpecTransition>,
    workers: usize,
}

type SpecRevSnapshot = (std::sync::Arc<FastMap<i64, i64>>, Vec<(i64, Option<i64>)>);

impl<'h> SpecState<'h> {
    fn new(history_index: usize, history: &'h AsmHistory, workers: usize) -> Option<Self> {
        let order = history.states_oldest_first()?;
        if order.len() < 2 || workers <= 1 {
            return None;
        }
        let state_slice = history.states();
        let mut ranks = FastMap::with_capacity_and_hasher(
            order.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for (rank, &idx) in order.iter().enumerate() {
            ranks.insert(std::ptr::from_ref(&state_slice[idx]), rank);
        }
        let rev_prefix = compute_rev_prefix(history, &order);
        Some(Self {
            history_index,
            history,
            order,
            ranks,
            rev_prefix,
            rev_base: None,
            cache: FastMap::default(),
            workers,
        })
    }

    fn rev_cost_to(&self, cur_applied: usize, before_rank: usize) -> Option<usize> {
        let next_rank = before_rank.checked_add(1)?;
        if next_rank >= self.rev_prefix.len() {
            return None;
        }
        let start = if cur_applied > next_rank {
            0
        } else {
            cur_applied
        };
        if start > before_rank {
            return Some(0);
        }
        self.rev_prefix[next_rank].checked_sub(self.rev_prefix[start])
    }

    fn build_rev_snapshot(&mut self, min_rank: usize, max_rank: usize) -> Option<SpecRevSnapshot> {
        if self.history.tail_records().is_none()
            || max_rank.checked_add(1)? >= self.rev_prefix.len()
        {
            return None;
        }
        let state_slice = self.history.states();
        let apply_range = |base: &mut FastMap<i64, i64>, range: std::ops::RangeInclusive<usize>| {
            for &ord in &self.order[range] {
                let delta = state_slice[ord].transition.as_ref()?;
                for slot in &delta.records.deleted {
                    base.remove(slot);
                }
                base.extend(
                    delta
                        .record_revisions
                        .iter()
                        .map(|row| (row.entity_ref, row.record_ref)),
                );
            }
            Some(())
        };
        let base_arc = match self.rev_base.take() {
            Some((applied, arc)) if applied == min_rank => arc,
            Some((applied, arc)) if applied < min_rank => {
                let mut base = std::sync::Arc::try_unwrap(arc).unwrap_or_else(|a| (*a).clone());
                let start_rank = applied.checked_add(1)?;
                apply_range(&mut base, start_rank..=min_rank)?;
                std::sync::Arc::new(base)
            }
            _ => {
                let mut base = FastMap::default();
                apply_range(&mut base, 0..=min_rank)?;
                std::sync::Arc::new(base)
            }
        };
        let mut diff_log = Vec::new();
        if max_rank > min_rank {
            let start_diff = min_rank.checked_add(1)?;
            for &ord in &self.order[start_diff..=max_rank] {
                let delta = state_slice[ord].transition.as_ref()?;
                for &slot in &delta.records.deleted {
                    diff_log.push((slot, None));
                }
                for row in &delta.record_revisions {
                    diff_log.push((row.entity_ref, Some(row.record_ref)));
                }
            }
        }
        self.rev_base = Some((min_rank, std::sync::Arc::clone(&base_arc)));
        Some((base_arc, diff_log))
    }

    fn prefetch(
        &mut self,
        touch_cache: &TouchCache,
        candidates: &[(&'h AsmDeltaState, &'h AsmDeltaState)],
        probe_limit: usize,
    ) {
        if probe_limit == 0 || self.workers <= 1 {
            return;
        }
        let spec_workers = self.workers;
        let window_cap = spec_workers.checked_mul(4).map_or(64, |n| n.clamp(16, 64));
        let mut seen: FastSet<usize> = FastSet::default();
        let mut items: Vec<(usize, usize, &'h AsmDeltaState, &'h AsmDeltaState)> = Vec::new();
        for &(before, state) in candidates {
            if items.len() >= window_cap {
                break;
            }
            let Some(transition) = state.transition.as_ref() else {
                continue;
            };
            if transition.geometry_unchanged {
                continue;
            }
            let ptr = std::ptr::from_ref(state).addr();
            if touch_cache.contains_key(&(ptr, false)) && touch_cache.contains_key(&(ptr, true)) {
                continue;
            }
            if self.cache.contains_key(&ptr) || !seen.insert(ptr) {
                continue;
            }
            let (Some(&before_rank), Some(&after_rank)) = (
                self.ranks.get(&std::ptr::from_ref(before)),
                self.ranks.get(&std::ptr::from_ref(state)),
            ) else {
                continue;
            };
            if Some(after_rank) != before_rank.checked_add(1) {
                continue;
            }
            items.push((before_rank, after_rank, before, state));
        }
        if items.len() < 2 {
            return;
        }
        items.sort_unstable_by_key(|&(before_rank, _, _, _)| before_rank);
        let min_rank = items[0].0;
        let Some(&(max_rank, _, _, _)) = items.last() else {
            return;
        };
        let rev_snapshot = self.build_rev_snapshot(min_rank, max_rank);
        let state_slice = self.history.states();
        let chunk_count = spec_workers.min(items.len()).max(1);
        let Some(chunk_len) = div_ceil_checked(items.len(), chunk_count) else {
            return;
        };
        let chunks: Vec<&[(usize, usize, &'h AsmDeltaState, &'h AsmDeltaState)]> =
            items.chunks(chunk_len).collect();
        let chunk_diff_ends: Option<Vec<usize>> = rev_snapshot.as_ref().and_then(|_| {
            let mut ends = Vec::with_capacity(chunks.len());
            let mut cur = min_rank;
            let mut pos = 0_usize;
            for chunk in &chunks {
                let first_before = chunk[0].0;
                while cur < first_before {
                    cur = cur.checked_add(1)?;
                    if let Some(delta) = state_slice[self.order[cur]].transition.as_ref() {
                        let count = delta
                            .records
                            .deleted
                            .len()
                            .checked_add(delta.record_revisions.len())?;
                        pos = pos.checked_add(count)?;
                    }
                }
                ends.push(pos);
            }
            Some(ends)
        });
        let spec_pool = std::sync::Arc::new(cadmpeg_core::decode::AtomicWorkPool::new(
            probe_limit,
            spec_workers,
        ));
        let history = self.history;
        let order = &self.order;
        let results: Vec<Vec<(usize, SpecTransition)>> =
            Schedule::at_once(spec_workers).map(chunks.len(), |chunk_idx| {
                let chunk = chunks[chunk_idx];
                let mut out = Vec::with_capacity(chunk.len());
                let chunk_probe = WorkBudget::drawing_from(&spec_pool, probe_limit);
                let need_revs = history.tail_records().is_some();
                if need_revs && rev_snapshot.is_none() {
                    return out;
                }
                let mut chunk_revs: Option<Revisions<'h>> = rev_snapshot
                    .as_ref()
                    .zip(chunk_diff_ends.as_ref())
                    .and_then(|((base, diff_log), ends)| {
                        let first_before = chunk[0].0;
                        Some(Revisions::from_shared(
                            history,
                            std::sync::Arc::clone(base),
                            &diff_log[..ends[chunk_idx]],
                            first_before.checked_add(1)?,
                            usize::MAX,
                        ))
                    });
                let mut prev_topo: Option<(usize, AsmHistoricalTopology)> = None;
                let mut closures = WalkedClosures::default();
                for &(before_rank, after_rank, before, state) in chunk {
                    if chunk_probe.exhausted() {
                        break;
                    }
                    let Some(transition) = state.transition.as_ref() else {
                        continue;
                    };
                    if let Some(revs) = chunk_revs.as_mut() {
                        revs.touched = false;
                    }
                    let before_attr = chunk_probe.consumed();
                    let attr_is_only = {
                        let revs = chunk_revs.get_or_insert_with(|| Revisions::new(history));
                        attribute_only(before, state, &chunk_probe, revs, None)
                    };
                    if chunk_probe.exhausted() {
                        break;
                    }
                    let Some(attr_work) = chunk_probe.consumed().checked_sub(before_attr) else {
                        break;
                    };
                    let attr_touched_revs = chunk_revs.as_ref().is_some_and(|r| r.touched);
                    if attr_is_only {
                        out.push((
                            std::ptr::from_ref(state).addr(),
                            SpecTransition {
                                before_rank,
                                attr_only: Some(attr_work),
                                attr_fail_work: 0,
                                attr_touched_revs,
                                sides: [None, None],
                            },
                        ));
                        continue;
                    }
                    let left_opt = match prev_topo.take() {
                        Some((prev_rank, mut topo)) if prev_rank <= before_rank => {
                            let mut ok = true;
                            if let Some(start_step) = prev_rank.checked_add(1) {
                                for step_rank in start_step..=before_rank {
                                    let Some(step_prev_rank) = step_rank.checked_sub(1) else {
                                        ok = false;
                                        break;
                                    };
                                    let step_prev = order[step_prev_rank];
                                    let step_curr = order[step_rank];
                                    let Some(step_tr) = state_slice[step_curr].transition.as_ref()
                                    else {
                                        ok = false;
                                        break;
                                    };
                                    if step_tr.previous_state_id
                                        != Some(state_slice[step_prev].state_id)
                                        || step_tr
                                            .apply_topology_without_envelopes(&mut topo)
                                            .is_err()
                                    {
                                        ok = false;
                                        break;
                                    }
                                    closures.pass(
                                        Some(std::ptr::from_ref(&state_slice[step_prev]).addr()),
                                        std::ptr::from_ref(&state_slice[step_curr]).addr(),
                                        step_tr,
                                        &topo,
                                    );
                                }
                            } else {
                                ok = false;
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
                    let before_ptr = std::ptr::from_ref(before).addr();
                    let state_ptr = std::ptr::from_ref(state).addr();
                    let [lost, gained] = [true, false].map(|deleted| {
                        super::body_closures::changed_topology_family_refs(
                            &transition.topology,
                            deleted,
                        )
                    });
                    let (deleted_bodies, undo, inserted_bodies) =
                        if lost.is_empty() && gained.is_empty() {
                            closures.pass(Some(before_ptr), state_ptr, transition, &right_topo);
                            (None, None, None)
                        } else {
                            closures.hold(before_ptr, &left_topo);
                            let del_bodies = if lost.is_empty() {
                                None
                            } else {
                                closures
                                    .bodies_touching(before_ptr, &left_topo, &[&lost])
                                    .and_then(|touched| touched.into_iter().next())
                            };
                            let undo = closures.pass_with_undo(
                                Some(before_ptr),
                                state_ptr,
                                transition,
                                &right_topo,
                            );
                            let ins_bodies = if gained.is_empty() {
                                None
                            } else {
                                closures
                                    .bodies_touching(state_ptr, &right_topo, &[&gained])
                                    .and_then(|touched| touched.into_iter().next())
                            };
                            (del_bodies, undo, ins_bodies)
                        };
                    let mut field_sorted = [None; 22];
                    let forward = undo.as_ref().and_then(|_| closures.held_forward(state_ptr));
                    let mut sides: [Option<SpecSide>; 2] = [None, None];
                    for (deleted, changed, holder_topo, bodies_opt) in [
                        (false, &gained, &right_topo, inserted_bodies),
                        (true, &lost, &left_topo, deleted_bodies),
                    ] {
                        if chunk_probe.exhausted() {
                            break;
                        }
                        if let Some(revs) = chunk_revs.as_mut() {
                            revs.touched = false;
                        }
                        let before_side = chunk_probe.consumed();
                        let touch = if changed.is_empty() {
                            Some(CachedStateTouch::NoChange)
                        } else if !charge_slots(holder_topo, &chunk_probe, None) {
                            None
                        } else {
                            eval_touch_bodies(changed, bodies_opt, &chunk_probe, |bodies| {
                                let revs =
                                    chunk_revs.get_or_insert_with(|| Revisions::new(history));
                                if let (Some(forward), Some(undo)) = (forward, undo.as_ref()) {
                                    let mut memo: FastMap<i64, bool> = FastMap::default();
                                    changed_bodies_with_cached_closures(
                                        (history, before, state),
                                        (&left_topo, &right_topo),
                                        (forward, undo, &mut field_sorted),
                                        bodies,
                                        &mut memo,
                                        (&chunk_probe, None),
                                        revs,
                                    )
                                } else {
                                    changed_bodies(
                                        history,
                                        (before, state),
                                        (&left_topo, &right_topo),
                                        bodies,
                                        &chunk_probe,
                                        revs,
                                    )
                                }
                            })
                        };
                        if chunk_probe.exhausted() {
                            break;
                        }
                        if let Some(touch) = touch {
                            let Some(work_no_rev) = chunk_probe.consumed().checked_sub(before_side)
                            else {
                                break;
                            };
                            sides[usize::from(deleted)] = Some(SpecSide {
                                touch,
                                work_no_rev,
                                touched_revs: chunk_revs.as_ref().is_some_and(|r| r.touched),
                            });
                        }
                    }
                    prev_topo = Some((after_rank, right_topo));
                    out.push((
                        state_ptr,
                        SpecTransition {
                            before_rank,
                            attr_only: None,
                            attr_fail_work: attr_work,
                            attr_touched_revs,
                            sides,
                        },
                    ));
                }
                out
            });
        drop(rev_snapshot);
        for chunk_out in results {
            for (ptr, entry) in chunk_out {
                self.cache.insert(ptr, entry);
            }
        }
    }
}

fn collect_group(
    changes: &[Change<'_>],
    histories: &[AsmHistory],
    unique_histories: &[bool],
    jobs: &[(usize, &BodyId, &Change<'_>)],
    work: &WorkBudget,
) -> Vec<BodyHistoryTail> {
    let workers = cadmpeg_core::parallelism();
    let mut tails = Vec::new();
    let mut revision_maps = FastMap::default();
    let mut touch_cache = FastMap::default();
    let mut cached_closures = WalkedClosures::default();
    let mut active: Option<(usize, Option<SlidingTopologies<'_>>)> = None;
    let mut active_spec: Option<SpecState<'_>> = None;
    for &(history_index, body, change) in jobs {
        let history = &histories[history_index];
        let unique_history = unique_histories[history_index];
        let (_, window) = match active.as_mut() {
            Some(entry) if entry.0 == history_index => entry,
            _ => {
                cached_closures = WalkedClosures::default();
                active.insert((history_index, SlidingTopologies::new(history)))
            }
        };
        if workers > 1
            && active_spec
                .as_ref()
                .is_none_or(|spec| spec.history_index != history_index)
        {
            active_spec = SpecState::new(history_index, history, workers);
        }
        let mut touch_store = if window.is_some() {
            TouchStore::Window {
                cache: &mut touch_cache,
                window,
                closures: Some(&mut cached_closures),
            }
        } else {
            TouchStore::Local(&mut touch_cache)
        };
        let mut revisions = revision_maps.remove(&history_index);
        if let Some(tail) = eval_job(
            changes,
            unique_history,
            (history_index, history, body, change),
            work,
            (&mut touch_store, &mut revisions, None, active_spec.as_mut()),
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
    (touch_store, revisions, inverted, spec_state): (
        &mut TouchStore<'_, 'h>,
        &mut Option<Revisions<'h>>,
        Option<&InvertedTouchIndex<'_, 'h>>,
        Option<&mut SpecState<'h>>,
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
    if history.links().repeats(current) {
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
                        spec_state,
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
            changed_after_with_store_spec(
                history,
                unique_history,
                (current, head),
                slot,
                work,
                (touch_store, revisions, spec_state),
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
    spec_state: Option<&'a mut SpecState<'h>>,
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
        mut spec_state,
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
    let order = history.states_oldest_first()?;
    let mut upcoming: Vec<(&'h AsmDeltaState, &'h AsmDeltaState)> = Vec::new();
    let mut upcoming_ranks: Vec<usize> = Vec::new();
    if unique_history && spec_state.is_some() {
        let last_placed_rank = order.iter().rposition(|&index| {
            history
                .states()
                .get(index)
                .is_some_and(|state| placed.contains_key(&state.state_id))
        });
        let mut in_gap = false;
        let mut prev_state: Option<&'h AsmDeltaState> = None;
        if let Some(last_rank) = last_placed_rank {
            for (rank, &index) in order[..=last_rank].iter().enumerate() {
                let Some(state) = history.states().get(index) else {
                    break;
                };
                if placed.contains_key(&state.state_id) {
                    in_gap = true;
                    prev_state = Some(state);
                    continue;
                }
                if in_gap {
                    if let (Some(before), Some(tr)) = (prev_state, state.transition.as_ref()) {
                        if tr.previous_state_id == Some(before.state_id) && !tr.geometry_unchanged {
                            upcoming.push((before, state));
                            upcoming_ranks.push(rank);
                        }
                    }
                }
                prev_state = Some(state);
            }
        }
    }
    let mut upcoming_cursor = 0_usize;
    let mut anchor = None;
    let mut pending = None;
    for (rank, index) in order.into_iter().enumerate() {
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
        while upcoming_cursor < upcoming_ranks.len() && upcoming_ranks[upcoming_cursor] < rank {
            upcoming_cursor = upcoming_cursor
                .checked_add(1)
                .unwrap_or(upcoming_ranks.len());
        }
        let changed = inverted
            .and_then(|index| index.changed_after(previous, state, slot, work))
            .unwrap_or_else(|| {
                if unique_history {
                    if let Some(spec) = spec_state.as_deref_mut() {
                        let state_ptr = std::ptr::from_ref(state).addr();
                        if upcoming_ranks.get(upcoming_cursor) == Some(&rank)
                            && touch_store.get_cached(state, false).is_none()
                            && !spec.cache.contains_key(&state_ptr)
                            && work.remaining() > 0
                        {
                            let cache_ref: &TouchCache = match touch_store {
                                TouchStore::Local(cache) | TouchStore::Window { cache, .. } => {
                                    cache
                                }
                                TouchStore::Layered { local, .. } => local,
                            };
                            spec.prefetch(
                                cache_ref,
                                &upcoming[upcoming_cursor..],
                                work.remaining(),
                            );
                        }
                    }
                }
                changed_after_with_store_spec(
                    history,
                    unique_history,
                    (previous, state),
                    slot,
                    work,
                    (touch_store, revisions, spec_state.as_deref_mut()),
                )
            });
        if changed {
            pending = Some((*start, state.state_id, feature.clone()));
        }
    }
    None
}

#[derive(Clone)]
enum CachedStateTouch {
    NoChange,
    Touched(Option<Vec<i64>>),
}

#[cfg(test)]
fn changed_after_with_store<'h>(
    history: &'h AsmHistory,
    unique_history: bool,
    (previous, current): (i64, &AsmDeltaState),
    body: i64,
    work: &WorkBudget,
    (touch_store, revisions): (&mut TouchStore<'_, 'h>, &mut Option<Revisions<'h>>),
) -> bool {
    changed_after_with_store_spec(
        history,
        unique_history,
        (previous, current),
        body,
        work,
        (touch_store, revisions, None),
    )
}

fn changed_after_with_store_spec<'h>(
    history: &'h AsmHistory,
    unique_history: bool,
    (previous, current): (i64, &AsmDeltaState),
    body: i64,
    work: &WorkBudget,
    (touch_store, revisions, mut spec_state): (
        &mut TouchStore<'_, 'h>,
        &mut Option<Revisions<'h>>,
        Option<&mut SpecState<'h>>,
    ),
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
    if spec_state.is_some() && interval.len() >= 2 {
        let mut steps: Vec<(&'h AsmDeltaState, &'h AsmDeltaState)> =
            Vec::with_capacity(interval.len());
        let mut before = interval.previous;
        for state in interval.states().rev() {
            steps.push((std::mem::replace(&mut before, state), state));
        }
        for (idx, &step) in steps.iter().enumerate() {
            if let Some(spec) = spec_state.as_deref_mut() {
                let ptr = std::ptr::from_ref(step.1).addr();
                if touch_store.get_cached(step.1, false).is_none()
                    && !spec.cache.contains_key(&ptr)
                    && work.remaining() > 0
                {
                    let cache_ref: &TouchCache = match touch_store {
                        TouchStore::Local(cache) | TouchStore::Window { cache, .. } => cache,
                        TouchStore::Layered { local, .. } => local,
                    };
                    spec.prefetch(cache_ref, &steps[idx..], work.remaining());
                }
            }
            if touches(
                history,
                step,
                body,
                work,
                touch_store,
                revisions,
                spec_state.as_deref_mut(),
            )
            .unwrap_or(true)
            {
                return true;
            }
        }
        return false;
    }
    let mut before = interval.previous;
    for state in interval.states().rev() {
        let step = (std::mem::replace(&mut before, state), state);
        if touches(
            history,
            step,
            body,
            work,
            touch_store,
            revisions,
            spec_state.as_deref_mut(),
        )
        .unwrap_or(true)
        {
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
    mut spec_state: Option<&mut SpecState<'h>>,
) -> Option<bool> {
    let transition = state.transition.as_ref()?;
    if transition.geometry_unchanged {
        return Some(false);
    }
    let state_ptr = std::ptr::from_ref(state).addr();
    let mut evict_spec = false;
    if touch_store.get_cached(state, false).is_none() {
        let mut handled_attr = false;
        if let Some(spec_ctx) = spec_state.as_deref() {
            if let Some(spec) = spec_ctx.cache.get(&state_ptr) {
                let cur_applied = revisions.as_ref().map_or(0, |r| r.applied);
                let rev_cost_opt = if spec.attr_touched_revs {
                    spec_ctx.rev_cost_to(cur_applied, spec.before_rank)
                } else {
                    Some(0)
                };
                if let Some(rev_cost) = rev_cost_opt {
                    if let Some(attr_work) = spec.attr_only {
                        if rev_cost
                            .checked_add(attr_work)
                            .is_some_and(|total| total <= work.remaining())
                        {
                            if spec.attr_touched_revs {
                                let revs = revisions.get_or_insert_with(|| Revisions::new(history));
                                revs.ensure_at(before, work, None)?;
                            }
                            if !work.charge_by(attr_work) {
                                return None;
                            }
                            for deleted in [false, true] {
                                touch_store.insert_cached(
                                    state,
                                    deleted,
                                    CachedStateTouch::NoChange,
                                );
                            }
                            handled_attr = true;
                            evict_spec = true;
                        }
                    } else if rev_cost
                        .checked_add(spec.attr_fail_work)
                        .is_some_and(|total| total <= work.remaining())
                    {
                        if spec.attr_touched_revs {
                            let revs = revisions.get_or_insert_with(|| Revisions::new(history));
                            revs.ensure_at(before, work, None)?;
                        }
                        if !work.charge_by(spec.attr_fail_work) {
                            return None;
                        }
                        handled_attr = true;
                    }
                }
            }
        }
        if evict_spec {
            if let Some(spec_ctx) = spec_state.as_deref_mut() {
                spec_ctx.cache.remove(&state_ptr);
            }
        }
        if !handled_attr {
            let revisions = revisions.get_or_insert_with(|| Revisions::new(history));
            if attribute_only(before, state, work, revisions, None) {
                for deleted in [false, true] {
                    touch_store.insert_cached(state, deleted, CachedStateTouch::NoChange);
                }
                if let Some(spec_ctx) = spec_state.as_deref_mut() {
                    spec_ctx.cache.remove(&state_ptr);
                }
            }
        }
    }
    for deleted in [false, true] {
        if !work.charge_by(1) {
            return None;
        }
        if touch_store.get_cached(state, deleted).is_none() {
            let mut hit = false;
            let mut taken_side: Option<(SpecSide, bool)> = None;
            if let Some(spec_ctx) = spec_state.as_deref_mut() {
                let before_info = spec_ctx.cache.get(&state_ptr).and_then(|spec| {
                    let side = spec.sides[usize::from(deleted)].as_ref()?;
                    Some((spec.before_rank, side.touched_revs, side.work_no_rev))
                });
                if let Some((before_rank, touched_revs, work_no_rev)) = before_info {
                    let cur_applied = revisions.as_ref().map_or(0, |r| r.applied);
                    let rev_cost_opt = if touched_revs {
                        spec_ctx.rev_cost_to(cur_applied, before_rank)
                    } else {
                        Some(0)
                    };
                    if let Some(rev_cost) = rev_cost_opt {
                        if rev_cost
                            .checked_add(work_no_rev)
                            .is_some_and(|total| total <= work.remaining())
                        {
                            if let Some(spec) = spec_ctx.cache.get_mut(&state_ptr) {
                                if let Some(side) = spec.sides[usize::from(deleted)].take() {
                                    let empty = spec.sides[0].is_none() && spec.sides[1].is_none();
                                    taken_side = Some((side, empty));
                                }
                            }
                        }
                    }
                }
            }
            if let Some((side, empty)) = taken_side {
                if empty {
                    if let Some(spec_ctx) = spec_state.as_deref_mut() {
                        spec_ctx.cache.remove(&state_ptr);
                    }
                }
                if side.touched_revs {
                    let revs = revisions.get_or_insert_with(|| Revisions::new(history));
                    revs.ensure_at(before, work, None)?;
                }
                if !work.charge_by(side.work_no_rev) {
                    return None;
                }
                touch_store.insert_cached(state, deleted, side.touch);
                hit = true;
            }
            if !hit {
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
        }
        if touch_store.get_cached(state, false).is_some()
            && touch_store.get_cached(state, true).is_some()
        {
            if let Some(spec_ctx) = spec_state.as_deref_mut() {
                spec_ctx.cache.remove(&state_ptr);
            }
        }
        if let CachedStateTouch::Touched(bodies) = touch_store.get_cached(state, deleted)? {
            if bodies.as_ref()?.binary_search(&body).is_ok() {
                return Some(true);
            }
        }
    }
    Some(false)
}

fn eval_touch_bodies(
    changed: &[i64],
    holder_bodies: Option<Vec<i64>>,
    work: &WorkBudget,
    filter: impl FnOnce(Vec<i64>) -> Vec<i64>,
) -> Option<CachedStateTouch> {
    if changed.is_empty() {
        return Some(CachedStateTouch::NoChange);
    }
    let bodies = holder_bodies.map(filter);
    (!work.exhausted()).then_some(CachedStateTouch::Touched(bodies))
}

fn step_touch_with_pair<'h>(
    history: &'h AsmHistory,
    (before, after, transition): (&AsmDeltaState, &AsmDeltaState, &AsmHistoricalTransition),
    (left, right): (
        Option<&AsmHistoricalTopology>,
        Option<&AsmHistoricalTopology>,
    ),
    deleted: bool,
    work: &WorkBudget,
    closures: Option<&mut ClosureSlot>,
    revisions: &mut Option<Revisions<'h>>,
) -> Option<CachedStateTouch> {
    let changed = super::body_closures::changed_topology_family_refs(&transition.topology, deleted);
    if changed.is_empty() {
        return Some(CachedStateTouch::NoChange);
    }
    let holder = if deleted { left } else { right }?;
    if !charge_slots(holder, work, None) {
        return None;
    }
    let before_ptr = std::ptr::from_ref(before).addr();
    let after_ptr = std::ptr::from_ref(after).addr();
    let holder_bodies = closures
        .and_then(|slot| {
            if deleted {
                if slot.held(before_ptr).is_none() && slot.held(after_ptr).is_some() {
                    return None;
                }
                bodies_touching_with_slot(slot, before, holder, &changed)
            } else {
                if slot.held(after_ptr).is_none() && slot.held(before_ptr).is_some() {
                    slot.pass(Some(before_ptr), after_ptr, transition, holder);
                }
                bodies_touching_with_slot(slot, after, holder, &changed)
            }
        })
        .or_else(|| {
            super::body_closures::bodies_touching(holder, &[&changed])
                .and_then(|touched| touched.into_iter().next())
        });
    eval_touch_bodies(&changed, holder_bodies, work, |bodies| {
        match (left, right) {
            (Some(left), Some(right)) => changed_bodies(
                history,
                (before, after),
                (left, right),
                bodies,
                work,
                revisions.get_or_insert_with(|| Revisions::new(history)),
            ),
            _ => bodies,
        }
    })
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
    let (window_pair, closures) = touch_store.pair_and_closures(before, after);
    let shared;
    let (left, right) = match window_pair {
        Some(pair) => pair,
        None => {
            shared = [before, after].map(|state| history.topology(state));
            (shared[0].as_deref(), shared[1].as_deref())
        }
    };
    step_touch_with_pair(
        history,
        (before, after, transition),
        (left, right),
        deleted,
        work,
        closures,
        revisions,
    )
}

fn filter_changed_bodies(
    history: &AsmHistory,
    (left, right): (&AsmHistoricalTopology, &AsmHistoricalTopology),
    bodies: Vec<i64>,
    work: &WorkBudget,
    failed: Option<&AtomicUsize>,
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
    if !charge_tracked(work, work_units(slots), failed) {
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
    (cache, undo, field_sorted): (&TopologyForwardMaps, &ClosureUndo, &mut [Option<bool>; 22]),
    bodies: Vec<i64>,
    memo: &mut FastMap<i64, bool>,
    (work, failed): (&WorkBudget, Option<&AtomicUsize>),
    revisions: &mut Revisions<'_>,
) -> Vec<i64> {
    let Some(archive) = history.tail_records() else {
        return bodies;
    };
    filter_changed_bodies(history, (left, right), bodies, work, failed, |body| {
        if let Some(&unchanged) = memo.get(&body) {
            return unchanged;
        }
        let unchanged = same_body_cached(
            (before, after, archive, left, right),
            (cache, undo, field_sorted),
            body,
            work,
            failed,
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
    (cache, undo, field_sorted): (&TopologyForwardMaps, &ClosureUndo, &mut [Option<bool>; 22]),
    body: i64,
    work: &WorkBudget,
    failed: Option<&AtomicUsize>,
    revisions: &mut Revisions<'_>,
) -> bool {
    let closure = |topology: &AsmHistoricalTopology, u: Option<&ClosureUndo>| {
        let (slots, raw_walk_count) =
            cache.body_closure_with_undo_and_walk_count(u, topology, body)?;
        if !charge_tracked(work, work_units(raw_walk_count), failed) {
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
        failed,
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
    changed_bodies_tracked(
        history,
        (before, after),
        (left, right),
        bodies,
        work,
        None,
        revisions,
    )
}

fn changed_bodies_tracked(
    history: &AsmHistory,
    (before, after): (&AsmDeltaState, &AsmDeltaState),
    (left, right): (&AsmHistoricalTopology, &AsmHistoricalTopology),
    bodies: Vec<i64>,
    work: &WorkBudget,
    failed: Option<&AtomicUsize>,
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
    filter_changed_bodies(history, (left, right), bodies, work, failed, |body| {
        same_body(&mut pair, body, work, failed, revisions)
    })
}

fn count_rows_for_slots<T>(
    rows: &cadmpeg_f3d_native::history_records::SharedVec<T>,
    slots: &[i64],
    key: impl Fn(&T) -> i64,
    stop_before: Option<i64>,
) -> usize {
    let mut si = 0usize;
    let mut count = 0usize;
    let mut pages = rows.pages().iter();
    let Some(mut cur_page) = pages.next() else {
        return 0;
    };
    let mut ri = 0usize;
    while si < slots.len() {
        let slot = slots[si];
        if stop_before.is_some_and(|stop| slot >= stop) {
            break;
        }
        while cur_page.last().is_some_and(|last| key(last) < slot) {
            let Some(next_page) = pages.next() else {
                return count;
            };
            cur_page = next_page;
            ri = 0;
        }
        while ri < cur_page.len() && key(&cur_page[ri]) < slot {
            let Some(next) = ri.checked_add(1) else {
                return count;
            };
            ri = next;
        }
        while ri < cur_page.len() && key(&cur_page[ri]) == slot {
            let Some(next_count) = count.checked_add(1) else {
                return count;
            };
            count = next_count;
            let Some(next_ri) = ri.checked_add(1) else {
                return count;
            };
            ri = next_ri;
            if ri == cur_page.len() {
                let Some(next_page) = pages.next() else {
                    return count;
                };
                cur_page = next_page;
                ri = 0;
            }
        }
        let Some(next_si) = si.checked_add(1) else {
            return count;
        };
        si = next_si;
    }
    count
}

fn key_run<T>(
    rows: &cadmpeg_f3d_native::history_records::SharedVec<T>,
    slot: i64,
    key: impl Fn(&T) -> i64,
) -> Option<(usize, usize)> {
    let pages = rows.pages();
    let prefix = rows.page_prefix();
    if pages.is_empty() {
        return Some((0, 0));
    }
    let p = gallop_partition_point(pages, |page| {
        page.last().is_some_and(|last| key(last) < slot)
    });
    if p >= pages.len() {
        return Some((rows.len(), rows.len()));
    }
    let ls_off = gallop_partition_point(&pages[p], |row| key(row) < slot);
    let ls = prefix[p].checked_add(ls_off)?;
    let mut ep = p;
    let mut eoff = ls_off;
    while ep < pages.len() {
        let page = &pages[ep];
        let step = gallop_partition_point(&page[eoff..], |row| key(row) == slot);
        eoff = eoff.checked_add(step)?;
        if eoff < page.len() {
            break;
        }
        ep = ep.checked_add(1)?;
        eoff = 0;
    }
    let le = if ep < pages.len() {
        prefix[ep].checked_add(eoff)?
    } else {
        rows.len()
    };
    Some((ls, le))
}

fn delta_sorted_rows_equal<T: Eq>(
    left: &cadmpeg_f3d_native::history_records::SharedVec<T>,
    right: &cadmpeg_f3d_native::history_records::SharedVec<T>,
    delta: &cadmpeg_f3d_native::history_records::AsmHistoricalRowDelta<T>,
    slots: &[i64],
    key: impl Fn(&T) -> i64,
    work: &WorkBudget,
    failed: Option<&AtomicUsize>,
) -> Option<bool> {
    if delta.is_empty() {
        if left.len() != right.len() {
            return None;
        }
        let charge = count_rows_for_slots(left, slots, &key, None);
        return Some(charge_tracked(work, charge, failed));
    }
    let delta_total = delta.set.len().checked_add(delta.removed.len())?;
    if delta_total >= slots.len().checked_div(2)? {
        return None;
    }
    let mut changed_keys: Vec<i64> = Vec::with_capacity(delta_total);
    changed_keys.extend(delta.removed.iter().copied());
    changed_keys.extend(delta.set.iter().map(&key));
    changed_keys.sort_unstable();
    changed_keys.dedup();
    let mut first_diff: Option<(i64, Option<usize>)> = None;
    let mut slot_lo = 0usize;
    for ck in changed_keys {
        if slot_lo >= slots.len() {
            break;
        }
        let off = gallop_partition_point(&slots[slot_lo..], |&s| s < ck);
        slot_lo = slot_lo.checked_add(off)?;
        if slot_lo >= slots.len() || slots[slot_lo] != ck {
            continue;
        }
        let (ls, le) = key_run(left, ck, &key)?;
        let (rs, re) = key_run(right, ck, &key)?;
        let left_len = le.checked_sub(ls)?;
        let right_len = re.checked_sub(rs)?;
        if left_len != right_len {
            first_diff = Some((ck, None));
            break;
        }
        if !(ls..le).zip(rs..re).all(|(li, ri)| left[li] == right[ri]) {
            first_diff = Some((ck, Some(left_len)));
            break;
        }
        slot_lo = slot_lo.checked_add(1)?;
    }
    let base_charge = count_rows_for_slots(left, slots, &key, first_diff.map(|(k, _)| k));
    let Some(total_charge) = base_charge.checked_add(first_diff.and_then(|(_, e)| e).unwrap_or(0))
    else {
        work.exhaust();
        return Some(false);
    };
    if !charge_tracked(work, total_charge, failed) {
        return Some(false);
    }
    Some(first_diff.is_none())
}

fn sorted_rows_equal<T: PartialEq>(
    left: &cadmpeg_f3d_native::history_records::SharedVec<T>,
    right: &cadmpeg_f3d_native::history_records::SharedVec<T>,
    slots: &[i64],
    key: impl Fn(&T) -> i64,
    work: &WorkBudget,
    failed: Option<&AtomicUsize>,
) -> bool {
    let range = |rows: &cadmpeg_f3d_native::history_records::SharedVec<T>,
                 start_page: &mut usize,
                 start_off: &mut usize,
                 slot: i64|
     -> Option<(usize, usize)> {
        let pages = rows.pages();
        let prefix = rows.page_prefix();
        if *start_page >= pages.len() {
            return Some((rows.len(), rows.len()));
        }
        let mut p = *start_page;
        let mut off = *start_off;
        if pages[p].last().is_some_and(|last| key(last) < slot) {
            p = p.checked_add(1)?;
            off = 0;
            if p >= pages.len() {
                *start_page = pages.len();
                *start_off = 0;
                return Some((rows.len(), rows.len()));
            }
            let delta = gallop_partition_point(&pages[p..], |page| {
                page.last().is_some_and(|last| key(last) < slot)
            });
            p = p.checked_add(delta)?;
            if p >= pages.len() {
                *start_page = pages.len();
                *start_off = 0;
                return Some((rows.len(), rows.len()));
            }
        }
        let ls_off = off.checked_add(gallop_partition_point(&pages[p][off..], |row| {
            key(row) < slot
        }))?;
        let ls = prefix[p].checked_add(ls_off)?;
        let mut ep = p;
        let mut eoff = ls_off;
        while ep < pages.len() {
            let page = &pages[ep];
            let step = gallop_partition_point(&page[eoff..], |row| key(row) == slot);
            eoff = eoff.checked_add(step)?;
            if eoff < page.len() {
                break;
            }
            ep = ep.checked_add(1)?;
            eoff = 0;
        }
        let le = if ep < pages.len() {
            prefix[ep].checked_add(eoff)?
        } else {
            rows.len()
        };
        *start_page = ep;
        *start_off = eoff;
        Some((ls, le))
    };
    let (mut lp, mut lo) = (0usize, 0usize);
    let (mut rp, mut ro) = (0usize, 0usize);
    for &slot in slots {
        let Some((ls, le)) = range(left, &mut lp, &mut lo, slot) else {
            return false;
        };
        let Some((rs, re)) = range(right, &mut rp, &mut ro, slot) else {
            return false;
        };
        let (Some(left_len), Some(right_len)) = (le.checked_sub(ls), re.checked_sub(rs)) else {
            return false;
        };
        if left_len != right_len || !charge_tracked(work, left_len, failed) {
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
    failed: Option<&AtomicUsize>,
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
        if !charge_tracked(work, work_units(slots.len()), failed) {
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
        failed,
        revisions,
    )
}

#[inline]
fn advance_slot_cursor(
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
    while let Some(next) = i.checked_add(step).filter(|&next| next < len) {
        if family[next] >= target {
            let Some(mut lo) = i.checked_add(1) else {
                return false;
            };
            let mut hi = next;
            while lo < hi {
                let Some(diff) = hi.checked_sub(lo) else {
                    return false;
                };
                let Some(half) = diff.checked_div(2) else {
                    return false;
                };
                let Some(mid) = lo.checked_add(half) else {
                    return false;
                };
                if family[mid] < target {
                    let Some(next_lo) = mid.checked_add(1) else {
                        return false;
                    };
                    lo = next_lo;
                } else {
                    hi = mid;
                }
            }
            *cursor = lo;
            return family[lo] == target;
        }
        i = next;
        let Some(next_step) = step.checked_shl(1) else {
            break;
        };
        step = next_step;
    }
    let Some(mut lo) = i.checked_add(1) else {
        return false;
    };
    let mut hi = len;
    while lo < hi {
        let Some(diff) = hi.checked_sub(lo) else {
            return false;
        };
        let Some(half) = diff.checked_div(2) else {
            return false;
        };
        let Some(mid) = lo.checked_add(half) else {
            return false;
        };
        if family[mid] < target {
            let Some(next_lo) = mid.checked_add(1) else {
                return false;
            };
            lo = next_lo;
        } else {
            hi = mid;
        }
    }
    *cursor = lo;
    lo < len && family[lo] == target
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
    failed: Option<&AtomicUsize>,
    revisions: &mut Revisions<'_>,
) -> bool {
    if left_slots != right_slots {
        return false;
    }
    let step = after
        .transition
        .as_ref()
        .filter(|tr| tr.previous_state_id == Some(before.state_id));
    macro_rules! rows_eq {
        ($idx:expr, $field:ident, $key:ident) => {{
            let sorted = *field_sorted[$idx].get_or_insert_with(|| {
                left.$field.is_sorted_by_key(|row| row.$key)
                    && right.$field.is_sorted_by_key(|row| row.$key)
            });
            let equal = if sorted {
                match step.and_then(|tr| {
                    delta_sorted_rows_equal(
                        &left.$field,
                        &right.$field,
                        &tr.rows.$field,
                        left_slots,
                        |row| row.$key,
                        work,
                        failed,
                    )
                }) {
                    Some(eq) => eq,
                    None => sorted_rows_equal(
                        &left.$field,
                        &right.$field,
                        left_slots,
                        |row| row.$key,
                        work,
                        failed,
                    ),
                }
            } else {
                !left
                    .$field
                    .iter()
                    .filter(|row| {
                        charge_tracked(work, 1, failed)
                            && left_slots.binary_search(&row.$key).is_ok()
                    })
                    .ne(right.$field.iter().filter(|row| {
                        charge_tracked(work, 1, failed)
                            && right_slots.binary_search(&row.$key).is_ok()
                    }))
            };
            if !equal {
                return false;
            }
        }};
    }
    macro_rules! rows_partial {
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
                    failed,
                )
            } else {
                !left
                    .$field
                    .iter()
                    .filter(|row| {
                        charge_tracked(work, 1, failed)
                            && left_slots.binary_search(&row.$key).is_ok()
                    })
                    .ne(right.$field.iter().filter(|row| {
                        charge_tracked(work, 1, failed)
                            && right_slots.binary_search(&row.$key).is_ok()
                    }))
            };
            if !equal {
                return false;
            }
        }};
    }
    rows_eq!(0, body_regions, owner_ref);
    rows_eq!(1, region_shells, owner_ref);
    rows_eq!(2, shell_faces, owner_ref);
    rows_eq!(3, shell_wire_edges, owner_ref);
    rows_eq!(4, shell_free_vertices, owner_ref);
    rows_eq!(5, face_loops, owner_ref);
    rows_eq!(6, loop_coedges, owner_ref);
    rows_eq!(7, coedge_topology, coedge);
    rows_eq!(8, edge_vertices, edge);
    rows_eq!(9, face_surfaces, entity);
    rows_eq!(10, face_senses, face);
    rows_eq!(11, edge_curves, entity);
    rows_eq!(12, coedge_pcurves, entity);
    rows_eq!(13, vertex_points, entity);
    rows_partial!(14, point_positions, point);
    rows_partial!(15, surface_radii, surface);
    rows_partial!(16, surface_cylinders, surface);
    rows_partial!(17, surface_planes, surface);
    rows_partial!(18, surface_axes, surface);
    rows_partial!(19, curve_axes, curve);
    rows_partial!(20, edge_samples, edge);
    rows_partial!(21, face_samples, face);
    let Some([older, newer]) = revisions.pair_tracked(before, after, work, failed) else {
        return false;
    };
    if !charge_tracked(work, left_slots.len(), failed)
        || !charge_tracked(work, left_slots.len(), failed)
    {
        return false;
    }
    let left_families = left.families();
    let right_families = right.families();
    let slots_sorted = left_slots.windows(2).all(|w| w[0] <= w[1]);
    let all_sorted = slots_sorted
        && left_families.iter().all(|f| f.in_key_order())
        && right_families.iter().all(|f| f.in_key_order());
    let step_sorted = slots_sorted
        && newer.step.is_some_and(|s| {
            s.record_revisions
                .windows(2)
                .all(|w| w[0].entity_ref < w[1].entity_ref)
                && s.records.deleted.windows(2).all(|w| w[0] < w[1])
        });
    let mut left_cursors = [0_usize; 12];
    let mut right_cursors = [0_usize; 12];
    let mut rev_i = 0usize;
    let mut del_i = 0usize;
    let step_deleted_any = newer.step.is_some_and(|s| {
        let d = &s.topology;
        [
            &d.bodies,
            &d.regions,
            &d.shells,
            &d.faces,
            &d.loops,
            &d.coedges,
            &d.edges,
            &d.vertices,
            &d.points,
            &d.surfaces,
            &d.curves,
            &d.pcurves,
        ]
        .iter()
        .any(|f| !f.deleted.is_empty())
    });
    for &slot in left_slots {
        let has_left = if all_sorted {
            let mut found = false;
            for (family, cursor) in left_families.iter().zip(&mut left_cursors) {
                if advance_slot_cursor(family, cursor, slot) {
                    found = true;
                    break;
                }
            }
            found
        } else {
            left.has_slot(slot)
        };
        let step_override = if let Some(s) = newer.step {
            if step_sorted {
                while rev_i < s.record_revisions.len()
                    && s.record_revisions[rev_i].entity_ref < slot
                {
                    let Some(next) = rev_i.checked_add(1) else {
                        break;
                    };
                    rev_i = next;
                }
                while del_i < s.records.deleted.len() && s.records.deleted[del_i] < slot {
                    let Some(next) = del_i.checked_add(1) else {
                        break;
                    };
                    del_i = next;
                }
                if rev_i < s.record_revisions.len() && s.record_revisions[rev_i].entity_ref == slot
                {
                    Some(Some(s.record_revisions[rev_i].record_ref))
                } else if del_i < s.records.deleted.len() && s.records.deleted[del_i] == slot {
                    Some(None)
                } else {
                    None
                }
            } else if let Ok(at) = s
                .record_revisions
                .binary_search_by_key(&slot, |row| row.entity_ref)
            {
                Some(Some(s.record_revisions[at].record_ref))
            } else if s.records.deleted.binary_search(&slot).is_ok() {
                Some(None)
            } else {
                None
            }
        } else {
            None
        };
        if step_override.is_none() && !step_deleted_any {
            if !has_left {
                return false;
            }
            let Some(rev) = older.get(slot) else {
                return false;
            };
            let Some(rec) = archive.get(&rev) else {
                return false;
            };
            let Some(cost) = rec.tokens.checked_add(rec.tokens) else {
                work.exhaust();
                return false;
            };
            if !charge_tracked(work, work_units(cost), failed) || !rec.same_content(rec) {
                return false;
            }
            continue;
        }
        let has_right = if all_sorted {
            let mut found = false;
            for (family, cursor) in right_families.iter().zip(&mut right_cursors) {
                if advance_slot_cursor(family, cursor, slot) {
                    found = true;
                    break;
                }
            }
            found
        } else {
            right.has_slot(slot)
        };
        if !has_left || !has_right {
            return false;
        }
        let Some(old_rev) = older.get(slot) else {
            return false;
        };
        let Some(new_rev) = step_override.unwrap_or(Some(old_rev)) else {
            return false;
        };
        if old_rev == new_rev {
            let Some(rec) = archive.get(&old_rev) else {
                return false;
            };
            let Some(cost) = rec.tokens.checked_add(rec.tokens) else {
                work.exhaust();
                return false;
            };
            if !charge_tracked(work, work_units(cost), failed) || !rec.same_content(rec) {
                return false;
            }
        } else {
            let (Some(before_rec), Some(after_rec)) =
                (archive.get(&old_rev), archive.get(&new_rev))
            else {
                return false;
            };
            let Some(cost) = before_rec.tokens.checked_add(after_rec.tokens) else {
                work.exhaust();
                return false;
            };
            if !charge_tracked(work, work_units(cost), failed)
                || !before_rec.same_content(after_rec)
            {
                return false;
            }
        }
    }
    true
}

fn attribute_only(
    before: &cadmpeg_f3d_native::history_records::AsmDeltaState,
    after: &cadmpeg_f3d_native::history_records::AsmDeltaState,
    work: &WorkBudget,
    revisions: &mut Revisions<'_>,
    failed: Option<&AtomicUsize>,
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
    let Some(record_count) = records
        .updated
        .len()
        .checked_add(records.inserted.len())
        .and_then(|n| n.checked_add(records.deleted.len()))
    else {
        return false;
    };
    if !charge_tracked(work, work_units(record_count), failed) {
        return false;
    }
    let Some([old, new]) = revisions.pair_tracked(before, after, work, failed) else {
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
    base: Option<std::sync::Arc<FastMap<i64, i64>>>,
    overlay: FastMap<i64, Option<i64>>,
    charged_through: Option<usize>,
    max_rev_rank: Option<usize>,
    touched: bool,
}

#[derive(Clone, Copy)]
struct StateRevisions<'r> {
    base: Option<&'r FastMap<i64, i64>>,
    overlay: &'r FastMap<i64, Option<i64>>,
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
        if let Some(base) = self.base {
            if let Some(&over) = self.overlay.get(&slot) {
                return over;
            }
            return base.get(&slot).copied();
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
            base: None,
            overlay: FastMap::default(),
            charged_through: None,
            max_rev_rank: None,
            touched: false,
        }
    }

    fn from_shared(
        history: &'h AsmHistory,
        base: std::sync::Arc<FastMap<i64, i64>>,
        diff_prefix: &[(i64, Option<i64>)],
        applied: usize,
        charged_through: usize,
    ) -> Self {
        let order = history.states_oldest_first().unwrap_or_default();
        let ranks = order
            .iter()
            .enumerate()
            .filter_map(|(rank, &index)| {
                Some((std::ptr::from_ref(history.states().get(index)?), rank))
            })
            .collect();
        let mut overlay = FastMap::default();
        for &(slot, val) in diff_prefix {
            overlay.insert(slot, val);
        }
        Self {
            history,
            ranks,
            order,
            applied,
            versions: FastMap::default(),
            base: Some(base),
            overlay,
            charged_through: Some(charged_through),
            max_rev_rank: None,
            touched: false,
        }
    }

    fn ensure_at(
        &mut self,
        state: &AsmDeltaState,
        work: &WorkBudget,
        failed: Option<&AtomicUsize>,
    ) -> Option<bool> {
        let rank = *self.ranks.get(&std::ptr::from_ref(state))?;
        self.max_rev_rank = Some(self.max_rev_rank.map_or(rank, |prev| prev.max(rank)));
        if rank.checked_add(1).is_some_and(|next| self.applied > next) {
            self.applied = 0;
            self.versions.clear();
            self.base = None;
            self.overlay.clear();
            self.charged_through = None;
        }
        while self.applied <= rank {
            let index = *self.order.get(self.applied)?;
            let delta = self.history.states().get(index)?.transition.as_ref()?;
            let already_charged = self
                .charged_through
                .is_some_and(|limit| self.applied <= limit);
            if !already_charged {
                let debit = work_units(
                    delta
                        .records
                        .deleted
                        .len()
                        .checked_add(delta.record_revisions.len())?,
                );
                if !charge_tracked(work, debit, failed) {
                    return None;
                }
            }
            if self.base.is_some() {
                for &slot in &delta.records.deleted {
                    self.overlay.insert(slot, None);
                }
                for row in &delta.record_revisions {
                    self.overlay.insert(row.entity_ref, Some(row.record_ref));
                }
            } else {
                for slot in &delta.records.deleted {
                    self.versions.remove(slot);
                }
                self.versions.extend(
                    delta
                        .record_revisions
                        .iter()
                        .map(|row| (row.entity_ref, row.record_ref)),
                );
            }
            self.applied = self.applied.checked_add(1)?;
        }
        Some(true)
    }

    #[cfg(test)]
    fn at(&mut self, state: &AsmDeltaState, work: &WorkBudget) -> Option<&FastMap<i64, i64>> {
        self.ensure_at(state, work, None)?;
        Some(&self.versions)
    }

    #[cfg(test)]
    fn pair<'r>(
        &'r mut self,
        before: &AsmDeltaState,
        after: &'r AsmDeltaState,
        work: &WorkBudget,
    ) -> Option<[StateRevisions<'r>; 2]> {
        self.pair_tracked(before, after, work, None)
    }

    fn pair_tracked<'r>(
        &'r mut self,
        before: &AsmDeltaState,
        after: &'r AsmDeltaState,
        work: &WorkBudget,
        failed: Option<&AtomicUsize>,
    ) -> Option<[StateRevisions<'r>; 2]> {
        let step = after
            .transition
            .as_ref()
            .filter(|step| step.previous_state_id == Some(before.state_id))?;
        self.touched = true;
        self.ensure_at(before, work, failed)?;
        let base = self.base.as_deref();
        let overlay = &self.overlay;
        let versions = &self.versions;
        Some([None, Some(step)].map(|step| StateRevisions {
            base,
            overlay,
            versions,
            step,
        }))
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
        let mut walked = WalkedClosures::default();
        let mut previous: Option<(usize, AsmHistoricalTopology)> = None;
        let mut complete = Vec::new();
        for &index in &order {
            let state = &history.states()[index];
            let topology = (*history.topology(state).unwrap()).clone();
            if let Some((before, before_topology)) = &previous {
                let transition = state.transition.as_ref().unwrap();
                let undo = walked.pass_with_undo(Some(*before), index, transition, &topology);
                if let Some((undo, forward)) = undo.as_ref().zip(walked.held_forward(index)) {
                    for body in [101, 901, 9999] {
                        assert_eq!(
                            forward.body_closure_with_undo(Some(undo), before_topology, body),
                            fresh_closure(before_topology, body)
                        );
                    }
                }
            }
            walked.hold(index, &topology);
            complete.push(walked.held_forward(index).is_some());
            match walked.held_forward(index) {
                Some(forward) => {
                    for body in [101, 901, 9999] {
                        assert_eq!(
                            forward.body_closure_with_undo(None, &topology, body),
                            fresh_closure(&topology, body)
                        );
                    }
                }
                None => assert_eq!(fresh_closure(&topology, 901), None),
            }
            previous = Some((index, topology));
        }
        assert_eq!(complete, [true, true, false]);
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

        let mut walked = WalkedClosures::default();
        walked.hold(0, &topology);
        let closure = walked
            .held_forward(0)
            .unwrap()
            .body_closure_with_undo(None, &topology, 101);
        assert_eq!(closure, fresh_closure(&topology, 101));
        let closure = closure.unwrap();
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
                        let expected = changed_after_with_store_spec(
                            &history,
                            true,
                            (prev, curr),
                            body_slot,
                            &w_ref,
                            (&mut ref_store, &mut ref_revs, None),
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
                        spec_state: None,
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
        let heavy_jobs: Vec<(usize, &BodyId, &Change<'_>)> = changes
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                (c.placement.is_some_and(|p| p.history == 0)).then_some((i, &c.bodies[0], c))
            })
            .collect();
        let pool = std::sync::Arc::new(cadmpeg_core::decode::AtomicWorkPool::new(1 << 20, 4));
        let cache =
            precompute_touch_cache(&changes, 0, heavy, &heavy_jobs, (&pool, 1 << 20, 4), None)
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
        let mut walked = WalkedClosures::default();
        walked.hold(1, &left);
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
        let undo = walked
            .pass_with_undo(Some(1), 0, &transition, &right)
            .unwrap();
        let forward = walked.held_forward(0).unwrap();
        let budget_cached = WorkBudget::new(1000);
        let cached = changed_bodies_with_cached_closures(
            (&history, before_s, after_s),
            (&left, &right),
            (forward, &undo, &mut [None; 22]),
            vec![10],
            &mut FastMap::default(),
            (&budget_cached, None),
            &mut Revisions::new(&history),
        );
        assert_eq!(uncached, cached);
        assert_eq!(budget_uncached.remaining(), budget_cached.remaining());
    }
}
