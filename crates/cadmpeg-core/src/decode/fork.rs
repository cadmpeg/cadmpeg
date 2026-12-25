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

/// Most of the pool that one fork holds in reserve per dimension.
const CHUNK: u64 = 1 << 20;

/// The allowance every fork of one fan-out, and of the fan-outs nested in
/// it, draws from: per pooled dimension, what the session had left when the
/// outermost fan-out started, less what the forks have drawn.
#[derive(Debug)]
pub(super) struct Pool {
    remaining: [AtomicU64; 3],
    workers: u64,
}

/// The pooled dimensions, in the order of [`Pool::remaining`].
pub(super) const POOLED: [ResourceDimension; 3] = [
    ResourceDimension::DecompressedBytes,
    ResourceDimension::RetainedBytes,
    ResourceDimension::Entities,
];

/// One fan-out: its pool and the first item that cannot commit.
#[derive(Debug)]
struct FanOut {
    pool: Arc<Pool>,
    end: AtomicUsize,
}

/// The pool account of one forked context.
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
    /// Takes `amount` of `dimension` from this fork's reserve, refilling the
    /// reserve from the pool. Returns false, and abandons the fork and every
    /// later item of its fan-out, when the pool cannot give it or a smaller
    /// item already could not commit. Input bytes are never drawn: they
    /// raise the session's proportional allowances, which a fork cannot do.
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

    /// Marks this fork and every later item of its fan-out as unable to
    /// commit, and returns false.
    pub(super) fn abandon(&self) -> bool {
        self.abandoned.set(true);
        self.fan_out.end.fetch_min(self.item, Ordering::Relaxed);
        false
    }

    /// Whether this fork cannot commit.
    pub(super) fn abandoned(&self) -> bool {
        self.abandoned.get()
    }

    /// Returns to the pool what this fork drew for charges that no context
    /// keeps, per pooled dimension.
    pub(super) fn refund(&self, amounts: [u64; 3]) {
        for (amount, remaining) in amounts.into_iter().zip(&self.fan_out.pool.remaining) {
            if amount > 0 {
                remaining.fetch_add(amount, Ordering::Relaxed);
            }
        }
    }

    /// The refusal that fuses an abandoned fork. The fork's operations are
    /// never committed, so the session never reports it.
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

    /// Whether the session this fork copies has a companion file source.
    pub(super) fn companions(&self) -> bool {
        self.companions
    }

    /// Whether the session this fork copies has a spool.
    pub(super) fn spool(&self) -> bool {
        self.spool
    }

    /// Returns the unspent reserve to the pool.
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
            let cost = forked.value.0;
            let fits = !work.exhausted() && cost <= work.remaining();
            (fits && self.commit_fork(&forked) && work.charge_by(cost)).then_some(forked.value.1)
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

    /// Runs the fan-out of [`Self::fork_each_with`] and `beside` on `pool`.
    ///
    /// `fork` is type-erased here so the nested worker closures below do not
    /// carry the caller's capture tree into `Sync` trait-solver recursion.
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
        // Runs the next item of `order` that can still commit, and returns
        // false when `order` has no item left.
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
            // Every task takes a heavy item while fewer than `heavy_slots`
            // run, and a normal item otherwise. A task ends once neither
            // tier has an item it may take, which leaves its thread to the
            // forks nested in the heavy items.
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

/// When the second tier of a [`ForkSchedule`] starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeavyOrder {
    /// Once every item of the first tier has run.
    AfterNormal,
    /// At once, beside the first tier.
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

/// The weight of the items of one fan-out that run, and its bound.
struct Inflight {
    limit: u64,
    running: Mutex<(u64, usize)>,
    released: Condvar,
}

/// One running item's share of an [`Inflight`] bound, given back on drop,
/// also when the item unwinds.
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

    /// Waits until an item of `weight` fits beside the running items, or
    /// none runs. `None` where `gone` holds first: the item no longer runs.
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

/// What every fork of one fan-out starts from.
struct Origin {
    checkpoint: DecodeCheckpoint,
    companions: bool,
    spool: bool,
}

impl Origin {
    /// Runs `task` as item `item` of `fan_out` on a fork of its own.
    /// `None` where the task returned `None` or the fork was refused; every
    /// later item of the fan-out then stops.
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
            Some(value) if !trace.refused() && !account.abandoned.get() => {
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
