// SPDX-License-Identifier: Apache-2.0
//! Independent decode work on worker threads, committed in item order.
//!
//! Each item runs on a forked context: a copy of the session's counters
//! whose charges also draw on one pool shared by every fork of the fan-out,
//! so the forks together cannot use more than the session had left. A fork
//! records its resource operations; the session applies them in item order
//! through the trace replay of [`DecodeContext::accept_trace`]. From the
//! first item whose operations the session does not accept, the items run
//! again on the session itself, so refusals, their operations and every
//! charge are those of running the items in order on the session.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::Cell;
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::convert::Infallible;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use crate::parallelism::pool::WorkerPool;
use crate::parallelism::{Inflight, Schedule};

use super::budget::{AtomicWorkPool, SharedPool, WorkBudget};
use super::transaction::{DecodeCheckpoint, DecodeTrace};
use super::{DecodeArena, DecodeContext};
use crate::error::resource::{LimitScope, ResourceDimension, ResourceFailure, ResourceLimit};

const CHUNK: u64 = 1 << 20;

#[derive(Debug)]
pub(super) struct Pool {
    remaining: [SharedPool; 3],
    workers: u64,
}

pub(super) const POOLED: [ResourceDimension; 3] = [
    ResourceDimension::DecompressedBytes,
    ResourceDimension::RetainedBytes,
    ResourceDimension::Entities,
];

#[derive(Debug)]
struct FanOut {
    pool: Arc<Pool>,
    end: AtomicUsize,
}

#[derive(Debug)]
pub(super) struct ForkAccount {
    fan_out: Arc<FanOut>,
    item: usize,
    reserved: [Cell<u64>; 3],
    abandoned: Cell<bool>,
    companions: bool,
    spool: bool,
}

impl ForkAccount {
    pub(super) fn draw(&self, dimension: ResourceDimension, amount: u64) -> bool {
        let slot = match dimension {
            ResourceDimension::RecursionDepth => return true,
            ResourceDimension::InputBytes => return self.abandon(),
            ResourceDimension::DecompressedBytes => 0,
            ResourceDimension::RetainedBytes => 1,
            ResourceDimension::Entities => 2,
        };
        if self.abandoned.get() || self.fan_out.end.load(Ordering::Relaxed) <= self.item {
            return self.abandon();
        }
        let pool = &self.fan_out.pool;
        if pool.remaining[slot].draw(&self.reserved[slot], amount, pool.workers, CHUNK) {
            true
        } else {
            self.abandon()
        }
    }

    pub(super) fn abandon(&self) -> bool {
        self.abandoned.set(true);
        self.fan_out.end.fetch_min(self.item, Ordering::Relaxed);
        false
    }

    pub(super) fn abandoned(&self) -> bool {
        self.abandoned.get()
    }

    pub(super) fn refund(&self, amounts: [u64; 3]) {
        for (amount, remaining) in amounts.into_iter().zip(&self.fan_out.pool.remaining) {
            remaining.refund(amount);
        }
    }

    pub(super) fn refusal(dimension: ResourceDimension, amount: u64) -> ResourceLimit {
        ResourceLimit {
            scope: LimitScope::Session,
            dimension,
            reason: ResourceFailure::BudgetExceeded,
            limit: 0,
            used: 0,
            additional: amount,
            operation: "fork pool",
        }
    }

    pub(super) fn companions(&self) -> bool {
        self.companions
    }

    pub(super) fn spool(&self) -> bool {
        self.spool
    }

    fn release(&self) {
        self.refund(self.reserved.each_ref().map(Cell::take));
    }
}

impl DecodeContext<'_> {
    /// `run` of each of `items`, in item order, as
    /// `items.iter().map(|item| run(self, item))` gives them, with the
    /// same charges and refusals on `self`, using the default
    /// [`Schedule`].
    pub fn map_ordered<'i, I: Sync, R: Send>(
        &self,
        items: &'i [I],
        run: impl Fn(&DecodeContext<'_>, &'i I) -> R + Sync,
    ) -> Vec<R> {
        self.map_ordered_with(Schedule::default(), items, run)
    }

    /// [`Self::map_ordered`] under `schedule`: items run on this context
    /// for the serial span, the rest on up to `schedule.workers` forks
    /// ([`Self::fork_prefix`]), and the items whose forks do not commit run
    /// again on this context, in order.
    pub fn map_ordered_with<'i, I: Sync, R: Send>(
        &self,
        schedule: Schedule,
        items: &'i [I],
        run: impl Fn(&DecodeContext<'_>, &'i I) -> R + Sync,
    ) -> Vec<R> {
        let Ok(results) = self.try_map_ordered_with(schedule, items, |ctx, item| {
            Ok::<_, Infallible>(run(ctx, item))
        });
        results
    }

    /// [`Self::map_ordered`] of a step that can fail: the results in item
    /// order, or the first error in item order. No charge of an item after the
    /// one that fails reaches `self`.
    pub fn try_map_ordered<'i, I: Sync, R: Send, E>(
        &self,
        items: &'i [I],
        run: impl Fn(&DecodeContext<'_>, &'i I) -> Result<R, E> + Sync,
    ) -> Result<Vec<R>, E> {
        self.try_map_ordered_with(Schedule::default(), items, run)
    }

    /// [`Self::try_map_ordered`] under `schedule`, as
    /// [`Self::map_ordered_with`] runs it. The item that fails on a fork runs
    /// again on this context, which gives its error.
    pub fn try_map_ordered_with<'i, I: Sync, R: Send, E>(
        &self,
        schedule: Schedule,
        items: &'i [I],
        run: impl Fn(&DecodeContext<'_>, &'i I) -> Result<R, E> + Sync,
    ) -> Result<Vec<R>, E> {
        let mut rest = items.iter();
        let mut done = schedule.run_first(&mut rest, |item| run(self, item))?;
        done.extend(
            self.fork_prefix(schedule.workers, rest.as_slice(), |ctx, item| {
                run(ctx, item).ok()
            }),
        );
        for item in &items[done.len()..] {
            done.push(run(self, item)?);
        }
        Ok(done)
    }

    /// [`Self::try_map_ordered`] for many short items: a fork runs `chunk`
    /// items.
    pub fn try_map_chunks<'i, I: Sync, R: Send, E>(
        &self,
        items: &'i [I],
        chunk: usize,
        run: impl Fn(&DecodeContext<'_>, &'i I) -> Result<R, E> + Sync,
    ) -> Result<std::iter::Flatten<std::vec::IntoIter<Vec<R>>>, E> {
        let chunks = items.chunks(chunk).collect::<Vec<_>>();
        let mapped = self.try_map_ordered(&chunks, |ctx, chunk| {
            chunk.iter().map(|item| run(ctx, item)).collect()
        })?;
        Ok(mapped.into_iter().flatten())
    }

    /// Runs `fork` for items on up to `workers` threads, each item on its
    /// own forked context, and commits the forks' resource operations to
    /// this context in item order ([`Self::fork_each`],
    /// [`Self::commit_fork`]). Returns the results of the longest prefix of
    /// `items` whose forks returned `Some` and whose operations this
    /// context accepts; the caller runs the remaining items on this context,
    /// in order.
    pub fn fork_prefix<'i, I: Sync, T: Send>(
        &self,
        workers: usize,
        items: &'i [I],
        fork: impl Fn(&DecodeContext<'_>, &'i I) -> Option<T> + Sync,
    ) -> Vec<T> {
        self.fork_each(workers, items, fork)
            .into_iter()
            .map_while(|forked| self.commit_fork(&forked).then_some(forked.value))
            .collect()
    }

    /// [`Self::fork_prefix`] for items that also spend `work`: a fork spends
    /// a budget of its own, and together the forks draw no more than `work`
    /// has left. The prefix ends before the first item whose budget ran out
    /// or whose work `work` cannot pay; `work` is charged for the prefix.
    pub fn fork_prefix_with_work<'i, I: Sync, T: Send>(
        &self,
        workers: usize,
        items: &'i [I],
        work: &WorkBudget,
        fork: impl Fn(&DecodeContext<'_>, &WorkBudget, &'i I) -> Option<T> + Sync,
    ) -> Vec<T> {
        let limit = work.remaining();
        let pool = Arc::new(AtomicWorkPool::new(limit, workers));
        self.fork_each(workers, items, |ctx, item| {
            let local = WorkBudget::drawing_from(&pool, limit);
            let value = fork(ctx, &local, item)?;
            (!local.exhausted()).then(|| (local.consumed(), value))
        })
        .into_iter()
        .map_while(|forked| {
            if !work.affords(forked.value.0) || !self.commit_fork(&forked) {
                return None;
            }
            // Another thread that empties the pool of `work` meanwhile exhausts
            // `work` here. The item is on the session, so its value stands.
            let (cost, value) = forked.value;
            work.charge_by(cost);
            Some(value)
        })
        .collect()
    }

    /// Runs `fork` for items on up to `workers` threads, each item on its
    /// own forked context, and returns, in item order, the forks of the
    /// longest prefix of `items` whose forks returned `Some` and were not
    /// refused. Nothing is charged to this context until the caller
    /// commits each fork, in order, with [`Self::commit_fork`]; from the
    /// first fork the caller does not commit, it runs the items on this
    /// context. Where the items' results do not depend on the counters
    /// except through their charges and budget observations, the outcome is
    /// that of running every item on this context.
    ///
    /// The forks draw their charges from one pool, what this context has
    /// left, so together they never use more. A fork has no companion file
    /// source and no spool; one that asks for either, where this context
    /// has it, is refused. So is a fork that charges input bytes, and one
    /// that cannot draw a charge from the pool. A fork that allocates an
    /// address space does not commit after an earlier fork allocated one.
    pub fn fork_each<'i, I: Sync, T: Send>(
        &self,
        workers: usize,
        items: &'i [I],
        fork: impl Fn(&DecodeContext<'_>, &'i I) -> Option<T> + Sync,
    ) -> Vec<Forked<T>> {
        let no_task = None::<fn(&DecodeContext<'_>) -> Option<()>>;
        self.fork_each_beside(workers, items, fork, no_task).0
    }

    /// [`Self::fork_each`], with `beside` run meanwhile on the calling
    /// thread, on a fork of its own that draws from the same pool. The
    /// caller commits that fork with [`Self::commit_fork`] at the position
    /// `beside` has among the items. Its fork is `None` where it returned
    /// `None` or was refused, and where no item runs on a fork.
    pub fn fork_each_beside<'i, I: Sync, T: Send, B>(
        &self,
        workers: usize,
        items: &'i [I],
        fork: impl Fn(&DecodeContext<'_>, &'i I) -> Option<T> + Sync,
        beside: Option<impl FnOnce(&DecodeContext<'_>) -> Option<B>>,
    ) -> (Vec<Forked<T>>, Option<Forked<B>>) {
        let options = ForkOptions {
            workers,
            max_inflight_weight: None,
        };
        self.fan_out(WorkerPool::global(), options, items, |_| 0, &fork, beside)
    }

    /// [`Self::fork_each`] under `options`, with `weigh` giving the weight
    /// of each item. Each tier starts items in decreasing weight order,
    /// breaking ties by item order. Forks return in input order across
    /// both tiers. See [`ForkOptions::with_heavy_weight`].
    pub fn fork_each_with<'i, I: Sync, T: Send>(
        &self,
        options: impl Into<ForkSchedule>,
        items: &'i [I],
        weigh: impl Fn(&I) -> u64,
        fork: impl Fn(&DecodeContext<'_>, &'i I) -> Option<T> + Sync,
    ) -> Vec<Forked<T>> {
        let no_task = None::<fn(&DecodeContext<'_>) -> Option<()>>;
        self.fan_out(WorkerPool::global(), options, items, weigh, &fork, no_task)
            .0
    }

    /// [`Self::fork_each_with`], with `beside` run meanwhile on the calling
    /// thread as [`Self::fork_each_beside`] runs it.
    pub fn fork_each_with_beside<'i, I: Sync, T: Send, B>(
        &self,
        options: impl Into<ForkSchedule>,
        items: &'i [I],
        weigh: impl Fn(&I) -> u64,
        fork: impl Fn(&DecodeContext<'_>, &'i I) -> Option<T> + Sync,
        beside: Option<impl FnOnce(&DecodeContext<'_>) -> Option<B>>,
    ) -> (Vec<Forked<T>>, Option<Forked<B>>) {
        self.fan_out(WorkerPool::global(), options, items, weigh, &fork, beside)
    }

    /// Runs `fork` for `items` across a sliding in-flight window using one
    /// shared resource pool and delivers each `Option<Forked<T>>` to
    /// `consume` strictly in item order `0..items.len()` without wave
    /// barriers. Returning `false` from `consume` cancels remaining forks.
    pub fn fork_stream_with<'i, I: Sync, T: Send>(
        &self,
        options: impl Into<ForkSchedule>,
        items: &'i [I],
        weigh: impl Fn(&I) -> u64,
        fork: impl Fn(&DecodeContext<'_>, &'i I) -> Option<T> + Sync,
        consume: impl FnMut(usize, Option<Forked<T>>) -> bool,
    ) {
        self.fork_stream_with_pool(WorkerPool::global(), options, items, weigh, &fork, consume);
    }

    fn fork_stream_with_pool<'i, I: Sync, T: Send>(
        &self,
        workers_pool: &WorkerPool,
        options: impl Into<ForkSchedule>,
        items: &'i [I],
        weigh: impl Fn(&I) -> u64,
        fork: &(dyn Fn(&DecodeContext<'_>, &'i I) -> Option<T> + Sync),
        mut consume: impl FnMut(usize, Option<Forked<T>>) -> bool,
    ) {
        if items.is_empty() {
            return;
        }
        let schedule = options.into();
        let workers = schedule.options.workers.min(items.len());
        if workers < 2 || items.len() <= 1 || self.resource_refusal().is_some() {
            for index in 0..items.len() {
                if !consume(index, None) {
                    break;
                }
            }
            return;
        }
        let pool = match &self.budget.fork {
            Some(account) => Arc::clone(&account.fan_out.pool),
            None => Arc::new(Pool {
                remaining: self.budget.headroom().map(SharedPool::new),
                workers: super::u64_from_index(workers),
            }),
        };
        let items_fan_out = Arc::new(FanOut {
            pool,
            end: AtomicUsize::new(items.len()),
        });
        let mut origin = self.checkpoint();
        origin.state.xml_notes.clear();
        let account = self.budget.fork.as_deref();
        let origin = Origin {
            checkpoint: origin,
            companions: self.companions.is_some() || account.is_some_and(ForkAccount::companions),
            spool: self.spool.is_some() || account.is_some_and(ForkAccount::spool),
        };
        let weights: Vec<u64> = items.iter().map(weigh).collect();
        let mut is_heavy = Vec::with_capacity(items.len());
        let mut unclaimed_heavy = Vec::new();
        let mut unclaimed_normal = Vec::new();
        for (idx, &weight) in weights.iter().enumerate() {
            let heavy = schedule
                .heavy_weight
                .is_some_and(|threshold| weight >= threshold);
            is_heavy.push(heavy);
            if heavy {
                unclaimed_heavy.push(idx);
            } else {
                unclaimed_normal.push(idx);
            }
        }
        let max_inflight_items = schedule
            .max_inflight_items
            .unwrap_or_else(|| workers.checked_mul(2).unwrap_or(workers))
            .max(1);
        let max_normal_weight = schedule.options.max_inflight_weight;
        let max_heavy_weight = schedule.max_heavy_weight;
        let max_heavy_concurrent = schedule.max_heavy_concurrent.max(1).min(workers);
        let max_helpers = workers;

        let weight_fits = |active: u64, add: u64, bound: Option<u64>| -> bool {
            match bound {
                None => active.checked_add(add).is_some(),
                Some(cap) => active.checked_add(add).is_some_and(|sum| sum <= cap),
            }
        };
        let weight_exceeds =
            |w: u64, bound: Option<u64>| -> bool { bound.is_some_and(|cap| w > cap) };
        let within_window = |idx: usize, head: usize| -> bool {
            match head.checked_add(max_inflight_items) {
                Some(window_end) => idx < window_end,
                None => true,
            }
        };

        let live_count = |st: &StreamState<T>| -> usize {
            if st.granted_helpers > st.exited_helpers {
                st.granted_helpers.abs_diff(st.exited_helpers)
            } else {
                0
            }
        };

        let state = Mutex::new(StreamState {
            next_commit: 0,
            active_normal_weight: 0,
            active_heavy_weight: 0,
            running_heavy: 0,
            running_normal: 0,
            granted_helpers: 0,
            exited_helpers: 0,
            unclaimed_heavy,
            unclaimed_normal,
            ready: BTreeMap::new(),
            stopped: false,
            want_refill: false,
        });
        let consumer_cv = Condvar::new();

        let claim_next = |st: &mut StreamState<T>| -> Option<(usize, bool)> {
            loop {
                if st.stopped {
                    return None;
                }
                let head = st.next_commit;
                if head >= items.len() {
                    return None;
                }
                let end = items_fan_out.end.load(Ordering::Relaxed);
                // Always prioritize `head` once no running item in its tier blocks it so
                // buffered lookahead results or oversized items can never deadlock progress.
                let mut head_oversized_heavy = false;
                if let Some(pos) = st.unclaimed_heavy.iter().position(|&idx| idx == head) {
                    if head >= end {
                        st.unclaimed_heavy.remove(pos);
                        st.ready.entry(head).or_insert(None);
                        consumer_cv.notify_one();
                        continue;
                    }
                    let w = weights[head];
                    let fits_cap = st.running_heavy < max_heavy_concurrent
                        && weight_fits(st.active_heavy_weight, w, max_heavy_weight);
                    if fits_cap || st.running_heavy == 0 {
                        if let (Some(next_w), Some(next_r)) = (
                            st.active_heavy_weight.checked_add(w),
                            st.running_heavy.checked_add(1),
                        ) {
                            st.unclaimed_heavy.remove(pos);
                            st.active_heavy_weight = next_w;
                            st.running_heavy = next_r;
                            return Some((head, true));
                        }
                    }
                    if weight_exceeds(w, max_heavy_weight) {
                        head_oversized_heavy = true;
                    }
                }
                let mut head_oversized_normal = false;
                if let Some(pos) = st.unclaimed_normal.iter().position(|&idx| idx == head) {
                    if head >= end {
                        st.unclaimed_normal.remove(pos);
                        st.ready.entry(head).or_insert(None);
                        consumer_cv.notify_one();
                        continue;
                    }
                    let w = weights[head];
                    let fits_cap = weight_fits(st.active_normal_weight, w, max_normal_weight);
                    if fits_cap || st.running_normal == 0 {
                        if let (Some(next_w), Some(next_r)) = (
                            st.active_normal_weight.checked_add(w),
                            st.running_normal.checked_add(1),
                        ) {
                            st.unclaimed_normal.remove(pos);
                            st.active_normal_weight = next_w;
                            st.running_normal = next_r;
                            return Some((head, false));
                        }
                    }
                    if weight_exceeds(w, max_normal_weight) {
                        head_oversized_normal = true;
                    }
                }
                if st.ready.len() >= max_inflight_items {
                    return None;
                }
                // Try heavy lookahead items (heaviest first within the sliding window).
                if !head_oversized_heavy && st.running_heavy < max_heavy_concurrent {
                    let mut best: Option<(usize, u64, usize)> = None;
                    let mut abandon_pos: Option<usize> = None;
                    for (pos, &idx) in st.unclaimed_heavy.iter().enumerate() {
                        if !within_window(idx, head) {
                            break;
                        }
                        if idx >= end {
                            abandon_pos = Some(pos);
                            break;
                        }
                        let w = weights[idx];
                        if weight_fits(st.active_heavy_weight, w, max_heavy_weight)
                            && best.is_none_or(|(_, bw, bi)| w > bw || (w == bw && idx < bi))
                        {
                            best = Some((pos, w, idx));
                        }
                    }
                    if let Some(pos) = abandon_pos {
                        let idx = st.unclaimed_heavy.remove(pos);
                        st.ready.entry(idx).or_insert(None);
                        if idx == head {
                            consumer_cv.notify_one();
                        }
                        continue;
                    }
                    if let Some((pos, w, idx)) = best {
                        if let (Some(next_w), Some(next_r)) = (
                            st.active_heavy_weight.checked_add(w),
                            st.running_heavy.checked_add(1),
                        ) {
                            st.unclaimed_heavy.remove(pos);
                            st.active_heavy_weight = next_w;
                            st.running_heavy = next_r;
                            return Some((idx, true));
                        }
                    }
                }
                // Try normal lookahead items (heaviest first within the sliding window).
                if !head_oversized_normal {
                    let mut best: Option<(usize, u64, usize)> = None;
                    let mut abandon_pos: Option<usize> = None;
                    for (pos, &idx) in st.unclaimed_normal.iter().enumerate() {
                        if !within_window(idx, head) {
                            break;
                        }
                        if idx >= end {
                            abandon_pos = Some(pos);
                            break;
                        }
                        let w = weights[idx];
                        if weight_fits(st.active_normal_weight, w, max_normal_weight)
                            && best.is_none_or(|(_, bw, bi)| w > bw || (w == bw && idx < bi))
                        {
                            best = Some((pos, w, idx));
                        }
                    }
                    if let Some(pos) = abandon_pos {
                        let idx = st.unclaimed_normal.remove(pos);
                        st.ready.entry(idx).or_insert(None);
                        if idx == head {
                            consumer_cv.notify_one();
                        }
                        continue;
                    }
                    if let Some((pos, w, idx)) = best {
                        if let (Some(next_w), Some(next_r)) = (
                            st.active_normal_weight.checked_add(w),
                            st.running_normal.checked_add(1),
                        ) {
                            st.unclaimed_normal.remove(pos);
                            st.active_normal_weight = next_w;
                            st.running_normal = next_r;
                            return Some((idx, false));
                        }
                    }
                }
                return None;
            }
        };

        let claimable_upper_bound = |st: &StreamState<T>| -> usize {
            let head = st.next_commit;
            let mut heavy_in_window = 0_usize;
            for &idx in &st.unclaimed_heavy {
                if !within_window(idx, head) || heavy_in_window >= max_helpers {
                    break;
                }
                if let Some(next) = heavy_in_window.checked_add(1) {
                    heavy_in_window = next;
                }
            }
            let heavy_room = max_heavy_concurrent
                .checked_sub(st.running_heavy)
                .map_or(0, |room| room.min(heavy_in_window));
            let mut normal_in_window = 0_usize;
            for &idx in &st.unclaimed_normal {
                if !within_window(idx, head) || normal_in_window >= max_helpers {
                    break;
                }
                if let Some(next) = normal_in_window.checked_add(1) {
                    normal_in_window = next;
                }
            }
            let Some(running) = st.running_heavy.checked_add(st.running_normal) else {
                return max_helpers;
            };
            running
                .checked_add(heavy_room)
                .and_then(|sum| sum.checked_add(normal_in_window))
                .map_or(max_helpers, |total| total.min(max_helpers))
        };

        let on_helper_exit = || {
            let mut st = lock(&state);
            if let Some(next_exited) = st.exited_helpers.checked_add(1) {
                st.exited_helpers = next_exited;
            }
            if live_count(&st) == 0 || st.want_refill {
                consumer_cv.notify_one();
            }
        };

        let worker_task = |mut permit: crate::parallelism::pool::ReleasePermitGuard<'_>| loop {
            let next = {
                let mut st = lock(&state);
                claim_next(&mut st)
            };
            let Some((idx, heavy)) = next else {
                permit.release();
                return;
            };
            let result = origin.run(&items_fan_out, idx, |ctx| fork(ctx, &items[idx]));
            let mut st = lock(&state);
            if heavy {
                if let Some(next_r) = st.running_heavy.checked_sub(1) {
                    st.running_heavy = next_r;
                }
            } else if let Some(next_r) = st.running_normal.checked_sub(1) {
                st.running_normal = next_r;
            }
            if !st.stopped {
                st.ready.insert(idx, result);
                if idx == st.next_commit || st.ready.contains_key(&st.next_commit) {
                    consumer_cv.notify_one();
                }
            }
        };

        workers_pool.stream(max_helpers, &worker_task, &on_helper_exit, |spawn_more| {
            let _stop = StreamStopOnDrop {
                state: &state,
                end: &items_fan_out.end,
            };
            loop {
                let ready_item = {
                    let mut st = lock(&state);
                    if st.stopped || st.next_commit >= items.len() {
                        break;
                    }
                    let idx = st.next_commit;
                    if let Some(value) = st.ready.remove(&idx) {
                        let w = weights[idx];
                        if is_heavy[idx] {
                            if let Some(rem) = st.active_heavy_weight.checked_sub(w) {
                                st.active_heavy_weight = rem;
                            }
                        } else if let Some(rem) = st.active_normal_weight.checked_sub(w) {
                            st.active_normal_weight = rem;
                        }
                        st.next_commit = idx.checked_add(1).unwrap_or(items.len());
                        st.want_refill = true;
                        Some((idx, value))
                    } else {
                        None
                    }
                };
                if let Some((idx, value)) = ready_item {
                    if !consume(idx, value) {
                        let mut st = lock(&state);
                        st.stopped = true;
                        items_fan_out.end.fetch_min(idx, Ordering::Relaxed);
                        break;
                    }
                    continue;
                }
                let spawn_need = {
                    let mut st = lock(&state);
                    if st.stopped || st.next_commit >= items.len() {
                        break;
                    }
                    if st.ready.contains_key(&st.next_commit) {
                        continue;
                    }
                    let want = claimable_upper_bound(&st);
                    let live = live_count(&st);
                    st.want_refill = false;
                    if want > live {
                        want.abs_diff(live)
                    } else {
                        0
                    }
                };
                if spawn_need > 0 {
                    let spawned = spawn_more(spawn_need);
                    let mut st = lock(&state);
                    if let Some(next_granted) = st.granted_helpers.checked_add(spawned) {
                        st.granted_helpers = next_granted;
                    }
                    if spawned == 0 && live_count(&st) == 0 {
                        let idx = st.next_commit;
                        if idx < items.len() && !st.ready.contains_key(&idx) {
                            if let Some(pos) = st.unclaimed_heavy.iter().position(|&i| i == idx) {
                                st.unclaimed_heavy.remove(pos);
                            } else if let Some(pos) =
                                st.unclaimed_normal.iter().position(|&i| i == idx)
                            {
                                st.unclaimed_normal.remove(pos);
                            }
                            st.next_commit = idx.checked_add(1).unwrap_or(items.len());
                            drop(st);
                            if !consume(idx, None) {
                                let mut st = lock(&state);
                                st.stopped = true;
                                items_fan_out.end.fetch_min(idx, Ordering::Relaxed);
                                break;
                            }
                            continue;
                        }
                    }
                }
                let mut st = lock(&state);
                while !st.stopped
                    && st.next_commit < items.len()
                    && !st.ready.contains_key(&st.next_commit)
                    && live_count(&st) > 0
                {
                    if st.want_refill && claimable_upper_bound(&st) > live_count(&st) {
                        break;
                    }
                    st = consumer_cv.wait(st).unwrap_or_else(PoisonError::into_inner);
                }
            }
        });
    }

    fn fan_out<'i, I: Sync, T: Send, B>(
        &self,
        workers_pool: &WorkerPool,
        options: impl Into<ForkSchedule>,
        items: &'i [I],
        weigh: impl Fn(&I) -> u64,
        fork: &(dyn Fn(&DecodeContext<'_>, &'i I) -> Option<T> + Sync),
        beside: Option<impl FnOnce(&DecodeContext<'_>) -> Option<B>>,
    ) -> (Vec<Forked<T>>, Option<Forked<B>>) {
        let schedule = options.into();
        let options = schedule.options;
        let workers = items
            .len()
            .checked_add(usize::from(beside.is_some()))
            .map_or(options.workers, |total| options.workers.min(total));
        if workers < 2 || self.resource_refusal().is_some() {
            return (Vec::new(), None);
        }
        let pool = match &self.budget.fork {
            Some(account) => Arc::clone(&account.fan_out.pool),
            None => Arc::new(Pool {
                remaining: self.budget.headroom().map(SharedPool::new),
                workers: super::u64_from_index(workers),
            }),
        };
        let fan_out = |end| {
            Arc::new(FanOut {
                pool: Arc::clone(&pool),
                end: AtomicUsize::new(end),
            })
        };
        let mut origin = self.checkpoint();
        origin.state.xml_notes.clear();
        let account = self.budget.fork.as_deref();
        let origin = Origin {
            checkpoint: origin,
            companions: self.companions.is_some() || account.is_some_and(ForkAccount::companions),
            spool: self.spool.is_some() || account.is_some_and(ForkAccount::spool),
        };
        let weights: Vec<u64> = items.iter().map(weigh).collect();
        let mut order: Vec<usize> = (0..items.len()).collect();
        order.sort_by_key(|&item| Reverse(weights[item]));
        let split = schedule.heavy_weight.map_or(0, |threshold| {
            order.partition_point(|&item| weights[item] >= threshold)
        });
        let (heavy, normal) = order.split_at(split);
        let items_fan_out = fan_out(items.len());
        let ran = Mutex::new(Vec::new());
        let run_next = |order: &[usize],
                        next: &AtomicUsize,
                        inflight: Option<&Inflight>,
                        forks: &mut Vec<Forked<T>>| {
            while let Some(&item) = order.get(next.fetch_add(1, Ordering::Relaxed)) {
                let gone = || items_fan_out.end.load(Ordering::Relaxed) <= item;
                if gone() {
                    continue;
                }
                let admitted = match inflight {
                    Some(inflight) => match inflight.admit(weights[item], gone) {
                        Some(admitted) => Some(admitted),
                        None => continue,
                    },
                    None => None,
                };
                forks.extend(origin.run(&items_fan_out, item, |ctx| fork(ctx, &items[item])));
                drop(admitted);
                return true;
            }
            false
        };
        let work = |order: &[usize], next: &AtomicUsize, inflight: Option<&Inflight>| {
            let mut forks = Vec::new();
            while run_next(order, next, inflight, &mut forks) {}
            lock(&ran).append(&mut forks);
        };
        let heavy_slots = schedule
            .max_heavy_concurrent
            .max(1)
            .min(heavy.len())
            .min(workers);
        let beside = if schedule.heavy_order == HeavyOrder::Concurrent && !heavy.is_empty() {
            let next_heavy = AtomicUsize::new(0);
            let running_heavy = AtomicUsize::new(0);
            let next_normal = AtomicUsize::new(0);
            let inflight = options.max_inflight_weight.map(Inflight::new);
            let run = || {
                let mut forks = Vec::new();
                loop {
                    if running_heavy.fetch_add(1, Ordering::Relaxed) < heavy_slots {
                        let ran_heavy = run_next(heavy, &next_heavy, None, &mut forks);
                        running_heavy.fetch_sub(1, Ordering::Relaxed);
                        if ran_heavy {
                            continue;
                        }
                    } else {
                        running_heavy.fetch_sub(1, Ordering::Relaxed);
                    }
                    if !run_next(normal, &next_normal, inflight.as_ref(), &mut forks) {
                        break;
                    }
                }
                lock(&ran).append(&mut forks);
            };
            let tasks = heavy_slots
                .checked_add(normal.len().min(workers.abs_diff(heavy_slots)))
                .unwrap_or(workers);
            workers_pool.join(tasks.abs_diff(usize::from(beside.is_none())), &run, || {
                let beside = beside.and_then(|task| origin.run(&fan_out(1), 0, task));
                run();
                beside
            })
        } else {
            let beside = if normal.is_empty() && beside.is_none() {
                None
            } else {
                let next = AtomicUsize::new(0);
                let inflight = options.max_inflight_weight.map(Inflight::new);
                let run = || work(normal, &next, inflight.as_ref());
                let helpers = normal
                    .len()
                    .min(workers.abs_diff(usize::from(beside.is_none())));
                workers_pool.join(helpers, &run, || {
                    let beside = beside.and_then(|task| origin.run(&fan_out(1), 0, task));
                    run();
                    beside
                })
            };
            if !heavy.is_empty() {
                let next = AtomicUsize::new(0);
                let run = || work(heavy, &next, None);
                workers_pool.join(heavy_slots.abs_diff(1), &run, run);
            }
            beside
        };
        let end = items_fan_out.end.load(Ordering::Relaxed);
        let mut slots: Vec<Option<Forked<T>>> = std::iter::repeat_with(|| None).take(end).collect();
        for forked in ran.into_inner().unwrap_or_else(PoisonError::into_inner) {
            if let Some(slot) = slots.get_mut(forked.item) {
                *slot = Some(forked);
            }
        }
        (slots.into_iter().map_while(|slot| slot).collect(), beside)
    }

    /// Applies the resource operations of one fork of [`Self::fork_each`]
    /// to this context. Returns false, changing nothing, when this context
    /// does not accept them: the caller then runs that item and every later
    /// one on this context.
    pub fn commit_fork<T>(&self, forked: &Forked<T>) -> bool {
        self.accept_fork(&forked.trace)
    }

    /// Commits one fork of [`Self::fork_each`] as [`Self::commit_fork`]
    /// does, and returns its value with the trace this context accepted, so
    /// the caller can replay the same operations elsewhere with
    /// [`Self::accept_trace`]. Returns `None`, changing nothing, when this
    /// context does not accept them; the fork's value is dropped and the
    /// caller runs that item and every later one on this context.
    pub fn commit_fork_with_trace<T>(&self, forked: Forked<T>) -> Option<(T, DecodeTrace)> {
        self.accept_fork(&forked.trace)
            .then_some((forked.value, forked.trace))
    }
}

/// Partition `items` into contiguous ranges, each holding at least one item
/// and otherwise at most `max_items` items and `max_weight` summed weight.
pub fn wave_ranges<'a, I>(
    items: &'a [I],
    max_items: usize,
    max_weight: u64,
    weigh: impl Fn(&I) -> u64 + 'a,
) -> impl Iterator<Item = std::ops::Range<usize>> + 'a {
    let max_items = max_items.max(1);
    let mut start = 0;
    std::iter::from_fn(move || {
        let mut weight = weigh(items.get(start)?);
        let mut end = start.checked_add(1)?;
        while end < items.len() && end.abs_diff(start) < max_items {
            match weight.checked_add(weigh(&items[end])) {
                Some(sum) if sum <= max_weight => {
                    weight = sum;
                    let Some(next) = end.checked_add(1) else {
                        break;
                    };
                    end = next;
                }
                _ => break,
            }
        }
        let range = start..end;
        start = end;
        Some(range)
    })
}

/// How [`DecodeContext::fork_each_with`] runs the items of one fan-out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ForkOptions {
    /// Most items that run at once.
    pub workers: usize,
    /// Most summed weight of the items that run at once, or `None` for no
    /// bound. An item that alone weighs more runs only while no other item
    /// runs.
    pub max_inflight_weight: Option<u64>,
}

impl ForkOptions {
    /// Run items weighing at least `threshold` after the other items. Only
    /// the first tier uses the weight limit. The second limits outer tasks
    /// instead so that idle workers can take nested forks. See
    /// [`ForkSchedule::with_concurrent_heavy`] to run both tiers at once.
    #[must_use]
    pub fn with_heavy_weight(self, threshold: u64) -> ForkSchedule {
        ForkSchedule {
            heavy_weight: Some(threshold),
            ..self.into()
        }
    }
}

/// A weighted fan-out with an optional second tier for nested work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ForkSchedule {
    options: ForkOptions,
    heavy_weight: Option<u64>,
    heavy_order: HeavyOrder,
    /// Most simultaneous second-tier tasks, clamped to at least one
    /// and at most the fan-out's worker count. Defaults to two.
    pub max_heavy_concurrent: usize,
    /// Most items kept in flight (running or buffered awaiting in-order
    /// commit) by [`DecodeContext::fork_stream_with`]. `None` defaults to
    /// `workers * 2`.
    pub max_inflight_items: Option<usize>,
    /// Most summed weight of concurrent heavy items in
    /// [`DecodeContext::fork_stream_with`]. `None` leaves heavy concurrency
    /// bounded only by `max_heavy_concurrent`.
    pub max_heavy_weight: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeavyOrder {
    AfterNormal,
    Concurrent,
}

impl ForkSchedule {
    /// Start the second tier at once: up to
    /// [`Self::max_heavy_concurrent`] tasks take heavy items while the
    /// others take the first tier's items, under its weight limit. A task
    /// ends once neither tier has an item for it, so its thread can take
    /// the forks nested in heavy items that still run.
    #[must_use]
    pub fn with_concurrent_heavy(mut self) -> Self {
        self.heavy_order = HeavyOrder::Concurrent;
        self
    }

    /// Cap the number of simultaneous second-tier tasks.
    #[must_use]
    pub fn with_max_heavy_concurrent(mut self, max: usize) -> Self {
        self.max_heavy_concurrent = max;
        self
    }

    /// Cap the summed weight of simultaneous and buffered heavy items in
    /// [`DecodeContext::fork_stream_with`].
    #[must_use]
    pub fn with_max_heavy_weight(mut self, max_weight: u64) -> Self {
        self.max_heavy_weight = Some(max_weight);
        self
    }

    /// Cap the number of in-flight and buffered items in
    /// [`DecodeContext::fork_stream_with`].
    #[must_use]
    pub fn with_max_inflight_items(mut self, max_items: usize) -> Self {
        self.max_inflight_items = Some(max_items);
        self
    }
}

impl From<ForkOptions> for ForkSchedule {
    fn from(options: ForkOptions) -> Self {
        Self {
            options,
            heavy_weight: None,
            heavy_order: HeavyOrder::AfterNormal,
            max_heavy_concurrent: 2,
            max_inflight_items: None,
            max_heavy_weight: None,
        }
    }
}

struct StreamState<T> {
    next_commit: usize,
    active_normal_weight: u64,
    active_heavy_weight: u64,
    running_heavy: usize,
    running_normal: usize,
    granted_helpers: usize,
    exited_helpers: usize,
    unclaimed_heavy: Vec<usize>,
    unclaimed_normal: Vec<usize>,
    ready: BTreeMap<usize, Option<Forked<T>>>,
    stopped: bool,
    want_refill: bool,
}

struct StreamStopOnDrop<'a, T> {
    state: &'a Mutex<StreamState<T>>,
    end: &'a AtomicUsize,
}

impl<T> Drop for StreamStopOnDrop<'_, T> {
    fn drop(&mut self) {
        let mut st = lock(self.state);
        st.stopped = true;
        self.end.fetch_min(st.next_commit, Ordering::Relaxed);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Origin {
    checkpoint: DecodeCheckpoint,
    companions: bool,
    spool: bool,
}

impl Origin {
    fn run<T>(
        &self,
        fan_out: &Arc<FanOut>,
        item: usize,
        task: impl FnOnce(&DecodeContext<'_>) -> Option<T>,
    ) -> Option<Forked<T>> {
        let account = Rc::new(ForkAccount {
            fan_out: Arc::clone(fan_out),
            item,
            reserved: Default::default(),
            abandoned: Cell::new(false),
            companions: self.companions,
            spool: self.spool,
        });
        let arena = DecodeArena::new();
        let mut ctx = self.checkpoint.resume(&arena);
        ctx.budget.fork = Some(Rc::clone(&account));
        let value = task(&ctx);
        account.release();
        let trace = ctx.take_trace();
        match value {
            Some(value) if !trace.is_refused() && !account.abandoned.get() => {
                Some(Forked { item, value, trace })
            }
            _ => {
                account.abandon();
                None
            }
        }
    }
}

/// The result of one item that [`DecodeContext::fork_each`] ran on a fork,
/// with the fork's resource operations.
#[derive(Debug)]
pub struct Forked<T> {
    item: usize,
    /// What the item returned.
    pub value: T,
    trace: DecodeTrace,
}

impl<T> Forked<T> {
    /// Transforms the forked result while preserving its execution trace.
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Forked<U> {
        Forked {
            item: self.item,
            value: f(self.value),
            trace: self.trace,
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod trace_commit_tests {
    use super::super::{
        DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, DecodeTrace, ResourceLimits,
    };

    fn limited(entities: u64) -> DecodePolicy {
        DecodePolicy {
            limits: ResourceLimits {
                max_entities: entities,
                ..ResourceLimits::default()
            },
        }
    }

    fn observed(ctx: &DecodeContext<'_>) -> String {
        format!(
            "{:?} spaces {}",
            ctx.budget.state(),
            ctx.derived_spaces.get()
        )
    }

    fn charge(ctx: &DecodeContext<'_>, count: u64) -> Option<u64> {
        ctx.charge_entities(count, "item entities").ok()?;
        Some(count * 10)
    }

    #[test]
    fn an_accepted_fork_charges_as_commit_fork_and_returns_its_trace() {
        let policy = limited(100);
        let items = [3_u64, 4];
        let (plain_arena, traced_arena) = (DecodeArena::new(), DecodeArena::new());
        let plain = DecodeContext::new(&plain_arena, &policy, DecodeDepth::Design);
        let traced = DecodeContext::new(&traced_arena, &policy, DecodeDepth::Design);
        let plain_forks = plain.fork_each(2, &items, |ctx, count| charge(ctx, *count));
        let traced_forks = traced.fork_each(2, &items, |ctx, count| charge(ctx, *count));
        assert_eq!((plain_forks.len(), traced_forks.len()), (2, 2));

        let mut traces = Vec::new();
        for (plain_fork, traced_fork) in plain_forks.iter().zip(traced_forks) {
            assert!(plain.commit_fork(plain_fork));
            let (value, trace) = traced
                .commit_fork_with_trace(traced_fork)
                .expect("the session accepts the fork");
            assert_eq!(value, plain_fork.value);
            assert!(!trace.is_refused());
            assert_eq!(observed(&plain), observed(&traced));
            traces.push(trace);
        }
        assert_eq!(traced.budget.state().entities, 7);
        assert_eq!(
            traces
                .iter()
                .map(DecodeTrace::additive_charges)
                .collect::<Vec<_>>(),
            [Some(([0, 0, 3], 0)), Some(([0, 0, 4], 0))]
        );

        let replay_arena = DecodeArena::new();
        let replay = DecodeContext::new(&replay_arena, &policy, DecodeDepth::Design);
        for trace in &traces {
            let copy = trace.clone();
            assert!(replay.accept_trace(&copy));
        }
        assert_eq!(observed(&replay), observed(&traced));
    }

    #[test]
    fn a_rejected_fork_changes_nothing_as_commit_fork_does() {
        let policy = limited(10);
        let items = [3_u64, 1];
        let (plain_arena, traced_arena) = (DecodeArena::new(), DecodeArena::new());
        let plain = DecodeContext::new(&plain_arena, &policy, DecodeDepth::Design);
        let traced = DecodeContext::new(&traced_arena, &policy, DecodeDepth::Design);
        let plain_forks = plain.fork_each(2, &items, |ctx, count| charge(ctx, *count));
        let traced_forks = traced.fork_each(2, &items, |ctx, count| charge(ctx, *count));
        assert_eq!((plain_forks.len(), traced_forks.len()), (2, 2));
        for ctx in [&plain, &traced] {
            ctx.charge_entities(8, "session entities")
                .expect("the session admits the charge");
        }
        let before = observed(&traced);

        let mut traced_forks = traced_forks.into_iter();
        assert!(!plain.commit_fork(&plain_forks[0]));
        assert!(traced
            .commit_fork_with_trace(traced_forks.next().expect("first fork"))
            .is_none());
        assert_eq!(observed(&traced), before);
        assert_eq!(observed(&plain), observed(&traced));
        assert!(traced.resource_refusal().is_none());

        assert!(plain.commit_fork(&plain_forks[1]));
        let (value, trace) = traced
            .commit_fork_with_trace(traced_forks.next().expect("second fork"))
            .expect("the second fork still fits");
        assert_eq!(value, 10);
        assert_eq!(trace.additive_charges(), Some(([0, 0, 1], 0)));
        assert_eq!(observed(&plain), observed(&traced));
        assert_eq!(traced.budget.state().entities, 9);
    }

    #[test]
    fn a_refused_trace_reports_its_refusal_and_is_never_accepted() {
        let policy = limited(2);
        let arena = DecodeArena::new();
        let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
        let (result, clean) = ctx.record_trace(|| ctx.charge_entities(1, "fits"));
        assert!(result.is_ok());
        assert!(!clean.is_refused());
        assert!(!clean.clone().is_refused());

        let checkpoint = ctx.checkpoint();
        let task_arena = DecodeArena::new();
        let task = checkpoint.resume(&task_arena);
        assert!(task.charge_entities(5, "exceeds").is_err());
        let refused = task.take_trace();
        assert!(refused.is_refused());
        let copy = refused.clone();
        assert!(copy.is_refused());
        assert_eq!(copy.additive_charges(), None);
        let before = observed(&ctx);
        assert!(!ctx.accept_trace(&copy));
        assert_eq!(observed(&ctx), before);
    }
}
