// SPDX-License-Identifier: Apache-2.0
//! Reserved-work-budget parallel frontier scheduler shared by measurement
//! passes and ring-order checks.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::sync::{Condvar, Mutex, PoisonError};

use cadmpeg_core::decode::{DecodeContext, DecodeTrace};

use crate::budget::PassAllowance;

const REJOIN_LIMIT: usize = 8;

pub(super) struct FrontierOutcome<T> {
    pub(super) value: T,
    pub(super) actual_work: usize,
    pub(super) trace: Option<DecodeTrace>,
}

pub(super) enum FrontierMode<'a> {
    WeightedHeap { weights: &'a [u64] },
    ContiguousBatches { max_batch: usize },
}

enum NextWork {
    Single(usize),
    Batch {
        start: usize,
        end: usize,
        reserve: usize,
    },
}

struct State<'a, T> {
    mode: FrontierMode<'a>,
    next: usize,
    spent: usize,
    uncompleted: usize,
    active: usize,
    peak_active: usize,
    rejoin: bool,
    aborted: bool,
    heap: BinaryHeap<(u64, Reverse<usize>)>,
    results: Vec<Option<FrontierOutcome<T>>>,
}

impl<T> State<'_, T> {
    fn advance(&mut self, total: usize, item_limit: usize, spare: usize) {
        let FrontierMode::WeightedHeap { weights } = self.mode else {
            return;
        };
        while !self.aborted && self.next < total {
            let Some(next_uncompleted) = self.uncompleted.checked_add(1) else {
                break;
            };
            let Some(reserved) = next_uncompleted.checked_mul(item_limit) else {
                break;
            };
            let Some(needed) = self.spent.checked_add(reserved) else {
                break;
            };
            if needed > spare {
                break;
            }
            let idx = self.next;
            self.next = idx + 1;
            self.uncompleted = next_uncompleted;
            self.heap.push((weights[idx], Reverse(idx)));
        }
    }

    fn take(
        &mut self,
        total: usize,
        item_limit: usize,
        spare: usize,
        workers: usize,
    ) -> Option<NextWork> {
        match self.mode {
            FrontierMode::WeightedHeap { .. } => {
                let (_, Reverse(idx)) = self.heap.pop()?;
                Some(NextWork::Single(idx))
            }
            FrontierMode::ContiguousBatches { max_batch } => {
                if self.next >= total {
                    return None;
                }
                let avail_slots = spare
                    .checked_sub(self.spent)
                    .map_or(0, |rem| rem / item_limit);
                if avail_slots == 0 {
                    return None;
                }
                let remaining = total - self.next;
                let target_batch = (avail_slots / workers).clamp(1, max_batch);
                let batch = target_batch.min(avail_slots).min(remaining);
                let reserve = batch.checked_mul(item_limit)?;
                let next_spent = self.spent.checked_add(reserve)?;
                let start = self.next;
                let end = start + batch;
                self.next = end;
                self.spent = next_spent;
                self.uncompleted += batch;
                Some(NextWork::Batch {
                    start,
                    end,
                    reserve,
                })
            }
        }
    }

    fn has_pending(&self, item_limit: usize, spare: usize) -> bool {
        match self.mode {
            FrontierMode::WeightedHeap { .. } => !self.heap.is_empty(),
            FrontierMode::ContiguousBatches { .. } => {
                self.next < self.results.len()
                    && spare
                        .checked_sub(self.spent)
                        .is_some_and(|rem| rem >= item_limit)
            }
        }
    }
}

pub(super) struct FrontierRun<'a, 'ctx> {
    pub(super) ctx: Option<&'a DecodeContext<'ctx>>,
    pub(super) pass: &'a PassAllowance,
    pub(super) total: usize,
    pub(super) item_limit: usize,
    pub(super) spare: usize,
    pub(super) workers: usize,
    pub(super) min_enqueued: usize,
    pub(super) mode: FrontierMode<'a>,
}

/// Run items across `join_pool` while keeping reserved worst-case work within
/// `spare`, refunding unused work on completion, and committing the longest
/// valid prefix in input order. Returns the committed values and prefix length.
pub(super) fn run_frontier<T: Send>(
    run: FrontierRun<'_, '_>,
    worker: impl Fn(usize, usize) -> Option<Vec<FrontierOutcome<T>>> + Sync,
) -> (Vec<T>, usize) {
    let FrontierRun {
        ctx,
        pass,
        total,
        item_limit,
        spare,
        workers,
        min_enqueued,
        mode,
    } = run;
    if total == 0 || item_limit == 0 || spare < item_limit || workers <= 1 {
        return (Vec::new(), 0);
    }
    let is_weighted = matches!(mode, FrontierMode::WeightedHeap { .. });
    let mut initial = State {
        mode,
        next: 0,
        spent: 0,
        uncompleted: 0,
        active: 0,
        peak_active: 0,
        rejoin: false,
        aborted: false,
        heap: BinaryHeap::new(),
        results: std::iter::repeat_with(|| None).take(total).collect(),
    };
    initial.advance(total, item_limit, spare);
    if is_weighted && initial.next < min_enqueued {
        return (Vec::new(), 0);
    }
    let worker_count = workers.min(total).max(1);
    let helpers = worker_count - 1;
    let frontier = Mutex::new(initial);
    let cvar = Condvar::new();
    let mut rejoins = 0_usize;
    loop {
        let loop_body = || loop {
            let work = {
                let mut state = frontier.lock().unwrap_or_else(PoisonError::into_inner);
                loop {
                    if state.aborted || state.rejoin {
                        cvar.notify_all();
                        return;
                    }
                    if let Some(work) = state.take(total, item_limit, spare, worker_count) {
                        state.active += 1;
                        state.peak_active = state.peak_active.max(state.active);
                        break work;
                    }
                    if state.active == 0 || state.next == total {
                        cvar.notify_all();
                        return;
                    }
                    state = cvar.wait(state).unwrap_or_else(PoisonError::into_inner);
                }
            };
            let (start, end, reserve) = match work {
                NextWork::Single(idx) => (idx, idx + 1, 0),
                NextWork::Batch {
                    start,
                    end,
                    reserve,
                } => (start, end, reserve),
            };
            let outcome = worker(start, end);
            let mut state = frontier.lock().unwrap_or_else(PoisonError::into_inner);
            state.active -= 1;
            state.uncompleted -= end - start;
            match outcome {
                Some(entries) if entries.len() == end - start => {
                    let mut batch_used = 0_usize;
                    let mut overflow = false;
                    for (offset, entry) in entries.into_iter().enumerate() {
                        match batch_used.checked_add(entry.actual_work) {
                            Some(sum) => batch_used = sum,
                            None => overflow = true,
                        }
                        state.results[start + offset] = Some(entry);
                    }
                    if overflow {
                        state.aborted = true;
                    } else if is_weighted {
                        match state.spent.checked_add(batch_used) {
                            Some(next_spent) => {
                                state.spent = next_spent;
                                state.advance(total, item_limit, spare);
                            }
                            None => state.aborted = true,
                        }
                    } else if let Some(refund) = reserve.checked_sub(batch_used) {
                        if let Some(next_spent) = state.spent.checked_sub(refund) {
                            state.spent = next_spent;
                        }
                    }
                }
                _ => state.aborted = true,
            }
            if !state.aborted
                && !state.rejoin
                && rejoins < REJOIN_LIMIT
                && state.peak_active < helpers + 1
                && state.has_pending(item_limit, spare)
                && cadmpeg_core::parallelism::available_helpers() > 0
            {
                state.rejoin = true;
            }
            cvar.notify_all();
        };
        cadmpeg_core::parallelism::join_pool(helpers, &loop_body, loop_body);
        let mut state = frontier.lock().unwrap_or_else(PoisonError::into_inner);
        if !state.rejoin
            || state.aborted
            || !state.has_pending(item_limit, spare)
            || rejoins >= REJOIN_LIMIT
        {
            break;
        }
        state.rejoin = false;
        state.peak_active = 0;
        rejoins += 1;
    }
    let state = frontier
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    let limit = state.next;
    let mut out = Vec::with_capacity(limit);
    let mut total_used = 0_usize;
    for slot in state.results.into_iter().take(limit) {
        let Some(entry) = slot else {
            break;
        };
        if !is_weighted {
            let Some(next_used) = total_used.checked_add(entry.actual_work) else {
                break;
            };
            if next_used > spare {
                break;
            }
            total_used = next_used;
        }
        if let (Some(ctx), Some(trace)) = (ctx, entry.trace.as_ref()) {
            if !ctx.accept_trace(trace) {
                break;
            }
        }
        if is_weighted {
            // discarded-value: frontier invariant keeps at least one item slice.
            let _ = pass.charge_committed(entry.actual_work);
        }
        out.push(entry.value);
    }
    if !is_weighted && total_used > 0 {
        // discarded-value: frontier reservations kept total_used <= spare < pass.remaining().
        let _ = pass.charge_committed(total_used);
    }
    let committed = out.len();
    (out, committed)
}
