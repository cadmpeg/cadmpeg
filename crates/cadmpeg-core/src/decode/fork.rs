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

use std::cell::Cell;
use std::cmp::Reverse;
use std::convert::Infallible;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use crate::parallelism::pool::WorkerPool;
use crate::parallelism::Schedule;

use super::budget::{AtomicWorkPool, WorkBudget};
use super::error::{LimitScope, ResourceDimension, ResourceFailure, ResourceLimit};
use super::transaction::{DecodeCheckpoint, DecodeTrace};
use super::{DecodeArena, DecodeContext};

const CHUNK: u64 = 1 << 20;

#[derive(Debug)]
pub(super) struct Pool {
    remaining: [AtomicU64; 3],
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
        let held = self.reserved[slot].get();
        if let Some(left) = held.checked_sub(amount) {
            self.reserved[slot].set(left);
            return true;
        }
        let need = amount - held;
        let pool = &self.fan_out.pool;
        let remaining = &pool.remaining[slot];
        let mut current = remaining.load(Ordering::Relaxed);
        loop {
            let Some(spare) = current.checked_sub(need) else {
                return self.abandon();
            };
            let extra = (spare / (2 * pool.workers)).min(CHUNK);
            match remaining.compare_exchange_weak(
                current,
                spare - extra,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => {
                    self.reserved[slot].set(extra);
                    return true;
                }
                Err(actual) => current = actual,
            }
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
            if amount > 0 {
                remaining.fetch_add(amount, Ordering::Relaxed);
            }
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
        for (held, remaining) in self.reserved.iter().zip(&self.fan_out.pool.remaining) {
            let held = held.take();
            if held > 0 {
                remaining.fetch_add(held, Ordering::Relaxed);
            }
        }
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
        let workers = options
            .workers
            .min(items.len() + usize::from(beside.is_some()));
        if workers < 2 || self.resource_refusal().is_some() {
            return (Vec::new(), None);
        }
        let pool = match &self.budget.fork {
            Some(account) => Arc::clone(&account.fan_out.pool),
            None => Arc::new(Pool {
                remaining: self.budget.headroom().map(AtomicU64::new),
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
            let tasks = heavy_slots + normal.len().min(workers - heavy_slots);
            workers_pool.join(tasks - usize::from(beside.is_none()), &run, || {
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
                let helpers = normal.len().min(workers - usize::from(beside.is_none()));
                workers_pool.join(helpers, &run, || {
                    let beside = beside.and_then(|task| origin.run(&fan_out(1), 0, task));
                    run();
                    beside
                })
            };
            if !heavy.is_empty() {
                let next = AtomicUsize::new(0);
                let run = || work(heavy, &next, None);
                workers_pool.join(heavy_slots - 1, &run, run);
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

/// Partition `items` into contiguous index ranges (waves), each holding at
/// least one item and otherwise at most `max_items` items and at most
/// `max_weight` summed weight.
///
/// An item whose own weight exceeds `max_weight` forms a single-item wave;
/// `max_items == 0` is clamped to `1`.
pub fn wave_ranges<'a, I>(
    items: &'a [I],
    max_items: usize,
    max_weight: u64,
    weigh: impl Fn(&I) -> u64 + 'a,
) -> impl Iterator<Item = std::ops::Range<usize>> + 'a {
    let max_items = max_items.max(1);
    let mut start = 0;
    std::iter::from_fn(move || {
        if start >= items.len() {
            return None;
        }
        let mut end = start + 1;
        let mut weight = weigh(&items[start]);
        while end < items.len() && end - start < max_items {
            let Some(sum) = weight.checked_add(weigh(&items[end])) else {
                break;
            };
            if sum > max_weight {
                break;
            }
            weight = sum;
            end += 1;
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
}

impl From<ForkOptions> for ForkSchedule {
    fn from(options: ForkOptions) -> Self {
        Self {
            options,
            heavy_weight: None,
            heavy_order: HeavyOrder::AfterNormal,
            max_heavy_concurrent: 2,
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Inflight {
    limit: u64,
    running: Mutex<(u64, usize)>,
    released: Condvar,
}

struct Admitted<'a> {
    inflight: &'a Inflight,
    weight: u64,
}

impl Inflight {
    fn new(limit: u64) -> Self {
        Self {
            limit,
            running: Mutex::new((0, 0)),
            released: Condvar::new(),
        }
    }

    fn admit(&self, weight: u64, gone: impl Fn() -> bool) -> Option<Admitted<'_>> {
        let mut running = lock(&self.running);
        loop {
            if gone() {
                return None;
            }
            let (held, count) = *running;
            let total = match count {
                0 => Some(weight),
                _ => held
                    .checked_add(weight)
                    .filter(|total| *total <= self.limit),
            };
            if let Some(total) = total {
                *running = (total, count + 1);
                return Some(Admitted {
                    inflight: self,
                    weight,
                });
            }
            running = self
                .released
                .wait(running)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

impl Drop for Admitted<'_> {
    fn drop(&mut self) {
        let mut running = lock(&self.inflight.running);
        running.0 -= self.weight;
        running.1 -= 1;
        drop(running);
        self.inflight.released.notify_all();
    }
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
