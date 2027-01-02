// SPDX-License-Identifier: Apache-2.0
//! The number of worker threads one decode, measurement or digest may use,
//! and a schedule that runs independent items on them in item order. The
//! worker threads stay between calls while calls keep coming.

use std::cell::Cell;
use std::convert::Infallible;
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

pub(crate) mod pool;

use pool::WorkerPool;

/// Names the environment variable that caps the worker threads of one call.
/// A test runner that already runs a test per core sets it to 1.
pub const THREADS_ENV: &str = "CADMPEG_THREADS";

thread_local! {
    static SERIAL: Cell<bool> = const { Cell::new(false) };
}

struct RestoreSerial(bool);

impl Drop for RestoreSerial {
    fn drop(&mut self) {
        SERIAL.set(self.0);
    }
}

/// Runs `work` on the calling thread with a [`parallelism`] of 1. While it
/// runs, [`join_pool`], a [`Schedule`] and [`stream`] start no worker
/// for the calling thread, also with a worker count from before the call. The
/// limit does not reach a thread that `work` starts itself. The output is the
/// same as without the limit. A caller that makes many short calls, such as one
/// measurement for each stored state of a design, saves the memory that
/// worker threads keep between calls.
pub fn serially<R>(work: impl FnOnce() -> R) -> R {
    let _restore = RestoreSerial(SERIAL.replace(true));
    work()
}

/// Returns the worker threads one call may use: 1 inside [`serially`], else
/// `CADMPEG_THREADS` when it holds a positive integer, else the available
/// parallelism. Every value gives the same output; 1 takes each site's
/// serial path.
#[must_use]
pub fn parallelism() -> usize {
    if SERIAL.get() {
        1
    } else {
        process_parallelism()
    }
}

fn process_parallelism() -> usize {
    static THREADS: OnceLock<usize> = OnceLock::new();
    *THREADS.get_or_init(|| {
        std::env::var(THREADS_ENV)
            .ok()
            .and_then(|value| value.parse::<NonZeroUsize>().ok())
            .or_else(|| std::thread::available_parallelism().ok())
            .map_or(1, NonZeroUsize::get)
    })
}

/// Runs `caller` on the calling thread while up to `helpers` workers of the
/// process's pool each run `task` once, returning what `caller` returned once
/// every started run of `task` has returned.
///
/// Inside [`serially`], `caller` runs without workers.
pub fn join_pool<F: Fn() + Sync, R>(helpers: usize, task: &F, caller: impl FnOnce() -> R) -> R {
    let helpers = if SERIAL.get() { 0 } else { helpers };
    WorkerPool::global().join(helpers, task, caller)
}

/// Identifies the pool task that runs on this thread, 0 outside the pool.
///
/// A worker that waits for its helpers can run a task of another call, which
/// has its own number. A thread-local value that a task sets applies only
/// while this number is the one it was set under.
#[must_use]
pub fn current_task() -> u64 {
    pool::current_task()
}

/// Runs `task` under a new [`current_task`] number, as each helper copy of
/// [`join_pool`] runs.
///
/// A target without a pool keeps the number 0.
pub fn run_as_own_task<R>(task: impl FnOnce() -> R) -> R {
    pool::run_as_own_task(task)
}

/// Returns the number of idle helper permits currently available in the
/// process's worker pool, and 0 inside [`serially`].
#[must_use]
pub fn available_helpers() -> usize {
    if SERIAL.get() {
        0
    } else {
        WorkerPool::global().free_workers()
    }
}

/// Workers taken from a shared count of busy ones, given back on drop.
pub struct WorkerLease<'a> {
    busy: &'a AtomicUsize,
    count: usize,
}

impl<'a> WorkerLease<'a> {
    /// Takes `share` workers, which gets the number of `busy` ones.
    #[must_use]
    pub fn take(busy: &'a AtomicUsize, share: impl Fn(usize) -> usize) -> Self {
        let mut active = busy.load(Ordering::Relaxed);
        loop {
            let count = share(active);
            match busy.compare_exchange_weak(
                active,
                active + count,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Self { busy, count },
                Err(actual) => active = actual,
            }
        }
    }

    /// Workers in this lease. With none, the caller works alone.
    #[must_use]
    pub const fn count(&self) -> usize {
        self.count
    }
}

/// Bounds the total weight of work items executing concurrently.
///
/// When no item is running, one item heavier than the limit is still admitted
/// so progress never stalls. Later items wait until running weight plus the
/// new weight fits within the limit.
pub struct Inflight {
    limit: u64,
    running: Mutex<(u64, usize)>,
    released: Condvar,
}

/// Guard holding one admitted item's weight in an [`Inflight`] gate until dropped.
pub struct Admitted<'a> {
    inflight: &'a Inflight,
    weight: u64,
}

impl Inflight {
    /// Creates an in-flight weight gate bounded by `limit`.
    #[must_use]
    pub fn new(limit: u64) -> Self {
        Self {
            limit,
            running: Mutex::new((0, 0)),
            released: Condvar::new(),
        }
    }

    /// Waits until `weight` can run within the limit, or returns `None` if
    /// `gone` becomes true first.
    pub fn admit(&self, weight: u64, gone: impl Fn() -> bool) -> Option<Admitted<'_>> {
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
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
        let mut running = self
            .inflight
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        running.0 -= self.weight;
        running.1 -= 1;
        drop(running);
        self.inflight.released.notify_all();
    }
}

impl Drop for WorkerLease<'_> {
    fn drop(&mut self) {
        self.busy.fetch_sub(self.count, Ordering::Relaxed);
    }
}

type IdleCleanups = Mutex<Vec<fn()>>;

static WORKER_IDLE_CLEANUPS: OnceLock<IdleCleanups> = OnceLock::new();

/// Registers a cleanup hook called on each worker thread when it becomes idle.
/// Duplicate function pointers are registered once.
pub fn register_worker_idle_cleanup(hook: fn()) {
    let hooks = WORKER_IDLE_CLEANUPS.get_or_init(|| Mutex::new(Vec::new()));
    let mut guard = hooks.lock().unwrap_or_else(PoisonError::into_inner);
    if !guard
        .iter()
        .any(|&existing| std::ptr::fn_addr_eq(existing, hook))
    {
        guard.push(hook);
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn run_worker_idle_cleanups() {
    let Some(hooks) = WORKER_IDLE_CLEANUPS.get() else {
        return;
    };
    let hooks: Vec<fn()> = hooks.lock().unwrap_or_else(PoisonError::into_inner).clone();
    for hook in hooks {
        hook();
    }
}

const SERIAL_SPAN: Duration = Duration::from_millis(5);

/// How the items of one call are divided between the calling thread and worker
/// threads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Schedule {
    /// Time items run on the calling thread before workers start.
    pub serial_span: Duration,
    /// Most threads that run the items of one call, the calling thread
    /// included.
    pub workers: usize,
}

impl Default for Schedule {
    fn default() -> Self {
        Self {
            serial_span: SERIAL_SPAN,
            workers: parallelism(),
        }
    }
}

/// The results of one [`Schedule::ordered`] call: those of the first items,
/// which ran on the calling thread, then those of the rest, which ran on
/// worker threads. Each part is in item order.
#[derive(Debug)]
pub struct Ordered<R, P> {
    /// Results of `serial`, for the items before `parallel`'s.
    pub serial: Vec<R>,
    /// Results of `parallel`, for the remaining items.
    pub parallel: Vec<P>,
}

impl Schedule {
    /// A schedule of up to `workers` threads that start with the first item,
    /// for a caller that already knows that the work is worth them.
    #[must_use]
    pub fn at_once(workers: usize) -> Self {
        Self {
            serial_span: Duration::ZERO,
            workers,
        }
    }

    /// This schedule where `worth_workers` holds, else the calling thread
    /// alone.
    #[must_use]
    pub fn when(self, worth_workers: bool) -> Self {
        if worth_workers {
            self
        } else {
            Self { workers: 1, ..self }
        }
    }

    /// Whether every item runs on the calling thread: with fewer than two
    /// workers, and inside [`serially`]. Such a schedule reads no clock, so it
    /// runs where the target has none.
    #[must_use]
    pub fn runs_serially(self) -> bool {
        self.workers < 2 || SERIAL.get()
    }

    pub(crate) fn run_first<I, R, E>(
        self,
        items: &mut impl ExactSizeIterator<Item = I>,
        mut run: impl FnMut(I) -> Result<R, E>,
    ) -> Result<Vec<R>, E> {
        let mut done = Vec::new();
        // discarded-value: fallible pre-allocation hint; pushes stay bounded by items.len()
        let _ = done.try_reserve_exact(items.len());
        if self.runs_serially() {
            for item in items {
                done.push(run(item)?);
            }
            return Ok(done);
        }
        let started = Instant::now();
        while started.elapsed() < self.serial_span {
            let Some(item) = items.next() else {
                break;
            };
            done.push(run(item)?);
        }
        Ok(done)
    }

    /// Runs `run` of each item below `count` once and returns the results in
    /// item order. The items after the serial span run on the calling thread
    /// and on up to `workers - 1` idle threads of the process's worker pool.
    pub fn map<R: Send>(self, count: usize, run: impl Fn(usize) -> R + Sync) -> Vec<R> {
        let Ordered {
            serial: mut done,
            parallel,
        } = self.ordered(count, &run, || Some(()), |(), at| run(at));
        if done.is_empty() {
            return parallel;
        }
        done.extend(parallel);
        done
    }

    /// [`Self::map`] of the items themselves, each given to `run` by value.
    pub fn map_owned<I: Send, R: Send>(self, items: Vec<I>, run: impl Fn(I) -> R + Sync) -> Vec<R> {
        let mut items = items.into_iter();
        let Ok(mut done) = self.run_first(&mut items, |item| Ok::<_, Infallible>(run(item)));
        let count = items.len();
        if count < 2 {
            done.extend(items.map(run));
            return done;
        }
        let items = Mutex::new(items.enumerate());
        let claim = || items.lock().unwrap_or_else(PoisonError::into_inner).next();
        done.extend(run_claimed(self.workers, count, claim, run));
        done
    }

    /// The results of `run` for each of `items`, in item order, for many short
    /// items: a worker claims `chunk` items at a time, and the serial span is
    /// read once for each chunk.
    pub fn map_chunks<'i, I: Sync, R: Send>(
        self,
        items: &'i [I],
        chunk: usize,
        run: impl Fn(&'i I) -> R + Sync,
    ) -> std::iter::Flatten<std::vec::IntoIter<Vec<R>>> {
        let chunks = items.chunks(chunk).collect::<Vec<_>>();
        self.map(chunks.len(), |at| chunks[at].iter().map(&run).collect())
            .into_iter()
            .flatten()
    }

    /// [`Self::map`] with one step for the calling thread before workers start
    /// and another for the items that follow.
    ///
    /// Items run through `serial` on the calling thread for the serial span.
    /// When more than one worker would remain, `start` then runs on the
    /// calling thread; given `Some(shared)`, the remaining items run through
    /// `parallel` with `shared` on the calling thread and on up to
    /// `workers - 1` idle threads of the process's worker pool, and given
    /// `None`, through `serial` on the calling thread.
    pub fn ordered<S: Sync, R, P: Send>(
        self,
        count: usize,
        mut serial: impl FnMut(usize) -> R,
        start: impl FnOnce() -> Option<S>,
        parallel: impl Fn(&S, usize) -> P + Sync,
    ) -> Ordered<R, P> {
        let mut items = 0..count;
        let Ok(mut done) = self.run_first(&mut items, |at| Ok::<_, Infallible>(serial(at)));
        let first = items.start;
        let workers = self.workers.min(items.len());
        let Some(shared) = (workers > 1).then(start).flatten() else {
            done.extend(items.map(serial));
            return Ordered {
                serial: done,
                parallel: Vec::new(),
            };
        };
        let next = AtomicUsize::new(first);
        let claim = || {
            let at = next.fetch_add(1, Ordering::Relaxed);
            (at < count).then(|| (at - first, at))
        };
        Ordered {
            serial: done,
            parallel: run_claimed(workers, count - first, claim, |at| parallel(&shared, at)),
        }
    }
}

fn run_claimed<I, R: Send>(
    workers: usize,
    count: usize,
    claim: impl Fn() -> Option<(usize, I)> + Sync,
    run: impl Fn(I) -> R + Sync,
) -> Vec<R> {
    let ran = Mutex::new(Vec::new());
    let work = || {
        let mut local = Vec::new();
        while let Some((at, item)) = claim() {
            local.push((at, run(item)));
        }
        ran.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .append(&mut local);
    };
    WorkerPool::global().join(workers.min(count) - 1, &work, work);
    let mut slots: Vec<Option<R>> = std::iter::repeat_with(|| None).take(count).collect();
    for (at, result) in ran.into_inner().unwrap_or_else(PoisonError::into_inner) {
        slots[at] = Some(result);
    }
    slots.into_iter().flatten().collect()
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) const WORKER_STACK_BYTES: usize = 8 << 20;

/// Bounds on the results [`stream`] holds before its consumer takes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    /// Most items produced or in production past the one the consumer takes
    /// next.
    pub items: usize,
    /// Most weight of the results waiting for the consumer. A worker claims
    /// no further item while the waiting results weigh this much.
    pub weight: usize,
}

struct StopStream<'a, T> {
    state: &'a Mutex<StreamState<T>>,
    claimable: &'a Condvar,
}

impl<T> Drop for StopStream<'_, T> {
    fn drop(&mut self) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .stop = true;
        self.claimable.notify_all();
    }
}

struct StreamState<T> {
    next_claim: usize,
    next_consume: usize,
    waiting: std::collections::BTreeMap<usize, std::thread::Result<(T, usize)>>,
    weight: usize,
    stop: bool,
    blocked: usize,
    consumer_waits: bool,
}

/// Cuts items with `weights` into runs of at most `max_items` items that weigh
/// at most `max_weight`. An item that weighs more is a run of its own.
#[must_use]
pub fn weighted_runs(
    weights: impl IntoIterator<Item = usize>,
    max_items: usize,
    max_weight: usize,
) -> Vec<std::ops::Range<usize>> {
    let mut runs = Vec::new();
    let (mut run, mut held) = (0..0, 0usize);
    for weight in weights {
        let sum = held.checked_add(weight).filter(|sum| *sum <= max_weight);
        if !run.is_empty() && (run.len() >= max_items || sum.is_none()) {
            let next = run.end;
            runs.push(std::mem::replace(&mut run, next..next));
            held = weight;
        } else {
            held = sum.unwrap_or(weight);
        }
        run.end += 1;
    }
    if !run.is_empty() {
        runs.push(run);
    }
    runs
}

/// Runs `produce` for each item below `count` on up to `workers` threads
/// and passes each result to `consume` on the calling thread, in item order.
///
/// Workers claim items in order and stay within `window` of the item the
/// consumer takes next, so the results held at once are bounded by `window`
/// and not by `count`. `weigh` states the weight of one result. Where no
/// worker has claimed the item the consumer takes next, the calling thread
/// produces it. A `consume` that returns `false` stops the stream: no item
/// past it is produced or consumed. A panic in `produce` resumes on the
/// calling thread when the consumer reaches its item. Inside [`serially`],
/// the calling thread produces every item.
pub fn stream<T: Send>(
    count: usize,
    workers: usize,
    window: Window,
    produce: impl Fn(usize) -> T + Sync,
    weigh: impl Fn(&T) -> usize + Sync,
    mut consume: impl FnMut(usize, T) -> bool,
) {
    let workers = workers.min(count);
    if workers <= 1 || SERIAL.get() {
        for at in 0..count {
            if !consume(at, produce(at)) {
                return;
            }
        }
        return;
    }
    let ahead = window.items.max(1);
    let state = Mutex::new(StreamState {
        next_claim: 0,
        next_consume: 0,
        waiting: std::collections::BTreeMap::new(),
        weight: 0,
        stop: false,
        blocked: 0,
        consumer_waits: false,
    });
    let claimable = Condvar::new();
    let produced = Condvar::new();
    let lock = || state.lock().unwrap_or_else(PoisonError::into_inner);
    let produce_at = |at| {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let value = produce(at);
            let weight = weigh(&value);
            (value, weight)
        }))
    };
    let claims = |guard: &StreamState<T>| {
        let at = guard.next_claim;
        at < guard.next_consume + ahead
            && (guard.weight < window.weight || at == guard.next_consume)
    };
    let work = || loop {
        let at = {
            let mut guard = lock();
            loop {
                if guard.stop || guard.next_claim >= count {
                    return;
                }
                if claims(&guard) {
                    let at = guard.next_claim;
                    guard.next_claim += 1;
                    if guard.blocked > 0 && guard.next_claim < count && claims(&guard) {
                        claimable.notify_one();
                    }
                    break at;
                }
                guard.blocked += 1;
                guard = claimable
                    .wait(guard)
                    .unwrap_or_else(PoisonError::into_inner);
                guard.blocked -= 1;
            }
        };
        let result = produce_at(at);
        let mut guard = lock();
        if let Ok((_, weight)) = &result {
            guard.weight += *weight;
        }
        guard.waiting.insert(at, result);
        if guard.consumer_waits && at == guard.next_consume {
            produced.notify_one();
        }
    };
    WorkerPool::global().join(workers, &work, || {
        let _stop = StopStream {
            state: &state,
            claimable: &claimable,
        };
        for at in 0..count {
            let result = {
                let mut guard = lock();
                loop {
                    if let Some(result) = guard.waiting.remove(&at) {
                        if let Ok((_, weight)) = &result {
                            guard.weight -= *weight;
                        }
                        guard.next_consume = at + 1;
                        if guard.blocked > 0 {
                            claimable.notify_one();
                        }
                        break result;
                    }
                    if guard.next_claim == at {
                        guard.next_claim += 1;
                        guard.next_consume = at + 1;
                        if guard.blocked > 0 {
                            claimable.notify_one();
                        }
                        drop(guard);
                        break produce_at(at);
                    }
                    guard.consumer_waits = true;
                    guard = produced.wait(guard).unwrap_or_else(PoisonError::into_inner);
                    guard.consumer_waits = false;
                }
            };
            match result {
                Ok((value, _)) => {
                    if !consume(at, value) {
                        break;
                    }
                }
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serial_work_starts_no_worker_and_ends_with_its_call() {
        let outside = parallelism();
        let runs = AtomicUsize::new(0);
        let task = || {
            runs.fetch_add(1, Ordering::Relaxed);
        };
        serially(|| {
            assert_eq!(parallelism(), 1);
            assert_eq!(available_helpers(), 0);
            assert!(Schedule::default().runs_serially());
            serially(|| assert_eq!(parallelism(), 1));
            assert_eq!(parallelism(), 1);
            join_pool(4, &task, || std::thread::sleep(Duration::from_millis(20)));
            let elsewhere = std::thread::scope(|scope| scope.spawn(parallelism).join());
            assert_eq!(elsewhere.expect("the thread ends"), outside);
        });
        assert_eq!(runs.load(Ordering::Relaxed), 0);
        assert_eq!(parallelism(), outside);
        let panicked = std::panic::catch_unwind(|| serially(|| panic!("ends the serial work")));
        assert!(panicked.is_err());
        assert_eq!(parallelism(), outside);
    }

    #[test]
    fn a_worker_count_from_before_serial_work_starts_no_worker_in_it() {
        let schedule = Schedule {
            serial_span: Duration::ZERO,
            workers: 4,
        };
        assert!(!schedule.runs_serially());
        let caller = std::thread::current().id();
        serially(|| {
            assert!(schedule.runs_serially());
            let ordered = schedule.ordered(
                8,
                |at| at,
                || -> Option<()> { panic!("no workers") },
                |(), at| at,
            );
            assert_eq!(ordered.serial, (0..8).collect::<Vec<_>>());
            assert!(ordered.parallel.is_empty());
            let mut next = 0;
            stream(
                64,
                schedule.workers,
                Window {
                    items: 8,
                    weight: usize::MAX,
                },
                |at| {
                    assert_eq!(std::thread::current().id(), caller);
                    at
                },
                |_| 1,
                |at, value| {
                    assert_eq!((at, value), (next, next));
                    next += 1;
                    true
                },
            );
            assert_eq!(next, 64);
        });
        assert!(!schedule.runs_serially());
    }

    #[test]
    fn every_schedule_maps_each_item_once_in_item_order() {
        let expected = (0..1000).map(|at| at * 3).collect::<Vec<_>>();
        let items = (0..1000).collect::<Vec<usize>>();
        let runs = AtomicUsize::new(0);
        let triple = |at: usize| {
            runs.fetch_add(1, Ordering::Relaxed);
            at * 3
        };
        for schedule in [
            Schedule::default(),
            Schedule::at_once(1),
            Schedule::at_once(4),
            Schedule {
                serial_span: Duration::from_micros(20),
                workers: 4,
            },
        ] {
            assert_eq!(schedule.map(1000, triple), expected);
            assert_eq!(schedule.map_owned(items.clone(), triple), expected);
            for chunk in [1, 7, 999, 1000, 4096] {
                let mapped = schedule.map_chunks(&items, chunk, |at| triple(*at));
                assert_eq!(mapped.collect::<Vec<_>>(), expected);
            }
            assert_eq!(runs.swap(0, Ordering::Relaxed), 7000);
            assert_eq!(serially(|| schedule.map(1000, triple)), expected);
            assert_eq!(runs.swap(0, Ordering::Relaxed), 1000);
            assert!(schedule.map(0, triple).is_empty());
            assert!(schedule.when(false).runs_serially());
            assert_eq!(schedule.when(true), schedule);
        }
    }

    #[test]
    fn owned_items_give_each_worker_its_own_part_to_write() {
        let mut values = vec![0; 100];
        let parts = values.chunks_mut(7).enumerate().collect::<Vec<_>>();
        let written = Schedule::at_once(4).map_owned(parts, |(at, part)| {
            part.fill(at);
            part.len()
        });
        assert_eq!(written.iter().sum::<usize>(), 100);
        assert_eq!(values, (0..100).map(|at| at / 7).collect::<Vec<_>>());
    }

    #[test]
    #[should_panic(expected = "item 5")]
    fn a_panic_of_a_mapped_item_reaches_the_caller() {
        Schedule::at_once(4).map(64, |at| assert!(at != 5, "item {at}"));
    }

    #[test]
    fn one_worker_or_a_refused_start_runs_every_item_on_the_calling_thread() {
        let one = Schedule {
            serial_span: Duration::ZERO,
            workers: 1,
        };
        let ordered = one.ordered(
            8,
            |at| at,
            || -> Option<()> { panic!("no workers") },
            |(), at| at,
        );
        assert_eq!(ordered.serial, (0..8).collect::<Vec<_>>());
        let refused = Schedule {
            serial_span: Duration::ZERO,
            workers: 4,
        };
        let ordered = refused.ordered(8, |at| at, || None::<()>, |(), at| at);
        assert_eq!(ordered.serial, (0..8).collect::<Vec<_>>());
        assert!(ordered.parallel.is_empty());
    }

    #[test]
    fn a_stream_consumes_every_result_in_item_order_within_its_window() {
        use std::sync::atomic::AtomicUsize;
        let produced = AtomicUsize::new(0);
        let mut seen = Vec::new();
        let mut held_most = 0;
        stream(
            200,
            4,
            Window {
                items: 6,
                weight: usize::MAX,
            },
            |at| {
                produced.fetch_add(1, Ordering::SeqCst);
                at * 3
            },
            |_| 1,
            |at, value| {
                held_most = held_most.max(produced.load(Ordering::SeqCst) - (at + 1));
                seen.push(value);
                true
            },
        );
        assert_eq!(seen, (0..200).map(|at| at * 3).collect::<Vec<_>>());
        assert!(held_most <= 6, "{held_most} items were produced ahead");
    }

    #[test]
    fn a_stream_held_back_by_weight_consumes_every_result_in_order() {
        for workers in [2, 3, 8, 16] {
            let mut seen = Vec::new();
            stream(
                2000,
                workers,
                Window {
                    items: 5,
                    weight: 4,
                },
                |at| {
                    if at % 7 == 0 {
                        std::thread::yield_now();
                    }
                    at
                },
                |at| 1 + at % 3,
                |at, value| {
                    assert_eq!(at, value);
                    seen.push(value);
                    true
                },
            );
            assert_eq!(seen, (0..2000).collect::<Vec<_>>(), "{workers} workers");
        }
    }

    #[test]
    fn a_consumer_that_declines_stops_the_stream() {
        let mut seen = Vec::new();
        stream(
            1000,
            8,
            Window {
                items: 16,
                weight: 4,
            },
            |at| at,
            |_| 1,
            |at, value| {
                seen.push(value);
                at < 9
            },
        );
        assert_eq!(seen, (0..10).collect::<Vec<_>>());
    }

    #[test]
    #[should_panic(expected = "item 5")]
    fn a_panic_in_production_reaches_the_caller() {
        stream(
            64,
            4,
            Window {
                items: 8,
                weight: usize::MAX,
            },
            |at| assert!(at != 5, "item {at}"),
            |()| 0,
            |_, ()| true,
        );
    }

    #[test]
    fn a_lease_counts_as_busy_until_it_ends() {
        let busy = AtomicUsize::new(1);
        let first = WorkerLease::take(&busy, |active| 4 - active);
        assert_eq!((first.count(), busy.load(Ordering::Relaxed)), (3, 4));
        let second = WorkerLease::take(&busy, |active| 4 - active);
        assert_eq!((second.count(), busy.load(Ordering::Relaxed)), (0, 4));
        drop(first);
        assert_eq!(busy.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn a_run_ends_at_either_limit_and_a_heavier_item_stands_alone() {
        assert_eq!(weighted_runs([], 2, 10), []);
        assert_eq!(weighted_runs([1, 1, 1], 2, 10), [0..2, 2..3]);
        assert_eq!(
            weighted_runs([6, 4, 1, 50, 0], 9, 10),
            [0..2, 2..3, 3..4, 4..5]
        );
    }

    #[test]
    fn inflight_admits_single_oversized_item_and_cancels_when_gone() {
        let gate = Inflight::new(10);
        let heavy = gate.admit(25, || false).expect("first oversized item runs");
        assert!(gate.admit(1, || true).is_none());
        drop(heavy);
        let small = gate.admit(6, || false).expect("small item runs after drop");
        let second = gate.admit(4, || false).expect("fits remaining budget");
        assert!(gate.admit(1, || true).is_none());
        drop((small, second));
    }
}
