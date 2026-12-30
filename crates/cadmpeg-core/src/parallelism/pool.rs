// SPDX-License-Identifier: Apache-2.0
//! Worker threads that run the helper part of each parallel call and stay
//! for the calls that follow, so that a call seldom starts a thread.
//!
//! A call offers copies of one task to the pool and runs its own part on
//! the calling thread. Idle workers take copies while the call runs. When
//! the calling thread's part returns, unstarted copies exit immediately and
//! the call waits only for those that started.
//!
//! Workers that remain idle for the pool's idle period run registered idle
//! cleanups and exit, so that between busy phases no thread holds memory
//! that the allocator frees only while its thread allocates.

use std::sync::OnceLock;
use std::time::Duration;

#[cfg(not(target_arch = "wasm32"))]
use std::any::Any;
#[cfg(not(target_arch = "wasm32"))]
use std::cell::{Cell, RefCell};
#[cfg(not(target_arch = "wasm32"))]
use std::panic::AssertUnwindSafe;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;

#[cfg(not(target_arch = "wasm32"))]
use rayon_core::{ThreadPool, ThreadPoolBuilder};

use super::process_parallelism;
#[cfg(not(target_arch = "wasm32"))]
use super::WORKER_STACK_BYTES;

#[cfg(not(target_arch = "wasm32"))]
type Panic = Box<dyn Any + Send>;

const IDLE_CLEANUP: Duration = Duration::from_millis(250);
const IDLE_EXIT: Duration = Duration::from_secs(5);

#[cfg(not(target_arch = "wasm32"))]
struct ManagedPool {
    rayon: ThreadPool,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct Inner {
    pool: Option<Arc<ManagedPool>>,
    generation: u64,
    idle_since: Option<Instant>,
    watchdog_running: bool,
    watchdog_waiting: bool,
    closed: bool,
}

#[cfg(not(target_arch = "wasm32"))]
struct Shared {
    inner: Mutex<Inner>,
    notify: Condvar,
    live: Arc<AtomicUsize>,
    active: AtomicUsize,
    free_workers: AtomicUsize,
    idle_cleanup: Duration,
    idle_exit: Duration,
}

#[cfg(not(target_arch = "wasm32"))]
static NEXT_CALL: AtomicU64 = AtomicU64::new(0);

#[cfg(not(target_arch = "wasm32"))]
thread_local! {
    static ACTIVE_CALLS: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
    static CURRENT_TASK: Cell<u64> = const { Cell::new(0) };
}

#[cfg(not(target_arch = "wasm32"))]
static NEXT_TASK: AtomicU64 = AtomicU64::new(1);

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn current_task() -> u64 {
    CURRENT_TASK.get()
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn current_task() -> u64 {
    0
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn run_as_own_task<R>(task: impl FnOnce() -> R) -> R {
    struct Restore(u64);
    impl Drop for Restore {
        fn drop(&mut self) {
            CURRENT_TASK.set(self.0);
        }
    }
    let _restore = Restore(CURRENT_TASK.replace(NEXT_TASK.fetch_add(1, Ordering::Relaxed)));
    task()
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn run_as_own_task<R>(task: impl FnOnce() -> R) -> R {
    task()
}

#[cfg(not(target_arch = "wasm32"))]
struct Entered(usize);

#[cfg(not(target_arch = "wasm32"))]
impl Entered {
    fn new(calls: &[u64]) -> Self {
        ACTIVE_CALLS.with_borrow_mut(|active| {
            let len = active.len();
            active.extend_from_slice(calls);
            Self(len)
        })
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for Entered {
    fn drop(&mut self) {
        ACTIVE_CALLS.with_borrow_mut(|active| active.truncate(self.0));
    }
}

pub(crate) struct WorkerPool {
    #[cfg(not(target_arch = "wasm32"))]
    shared: Arc<Shared>,
    threads: usize,
}

#[cfg(not(target_arch = "wasm32"))]
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(not(target_arch = "wasm32"))]
fn bump_generation(generation: &mut u64) {
    *generation = if *generation == u64::MAX {
        1
    } else {
        *generation + 1
    };
}

#[cfg(not(target_arch = "wasm32"))]
fn reserve_helpers(free: &AtomicUsize, want: usize) -> usize {
    let mut avail = free.load(Ordering::Acquire);
    loop {
        let take = want.min(avail);
        if take == 0 {
            return 0;
        }
        match free.compare_exchange_weak(avail, avail - take, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return take,
            Err(actual) => avail = actual,
        }
    }
}

impl WorkerPool {
    pub(crate) fn global() -> &'static WorkerPool {
        static POOL: OnceLock<WorkerPool> = OnceLock::new();
        POOL.get_or_init(|| {
            let threads = match process_parallelism() {
                _ if cfg!(target_arch = "wasm32") => 0,
                1 => 0,
                threads => threads,
            };
            WorkerPool::with_idle_timings(threads, IDLE_CLEANUP, IDLE_EXIT)
        })
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) fn new(threads: usize, idle_exit: Duration) -> Self {
        let idle_cleanup = idle_exit.checked_div(2).unwrap_or(idle_exit);
        Self::with_idle_timings(threads, idle_cleanup, idle_exit)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn with_idle_timings(
        threads: usize,
        idle_cleanup: Duration,
        idle_exit: Duration,
    ) -> Self {
        let idle_cleanup = idle_cleanup.min(idle_exit);
        Self {
            shared: Arc::new(Shared {
                inner: Mutex::default(),
                notify: Condvar::new(),
                live: Arc::new(AtomicUsize::new(0)),
                active: AtomicUsize::new(0),
                free_workers: AtomicUsize::new(threads),
                idle_cleanup,
                idle_exit,
            }),
            threads,
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn new(_threads: usize, _idle_exit: Duration) -> Self {
        Self { threads: 0 }
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn with_idle_timings(
        _threads: usize,
        _idle_cleanup: Duration,
        _idle_exit: Duration,
    ) -> Self {
        Self { threads: 0 }
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) fn live_workers(&self) -> usize {
        self.shared.live.load(Ordering::Acquire)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn free_workers(&self) -> usize {
        self.shared.free_workers.load(Ordering::Acquire)
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn free_workers(&self) -> usize {
        0
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn acquire_pool(&self) -> Option<Arc<ManagedPool>> {
        let mut inner = lock(&self.shared.inner);
        if inner.closed {
            return None;
        }
        if let Some(pool) = &inner.pool {
            let pool = Arc::clone(pool);
            self.shared.active.fetch_add(1, Ordering::AcqRel);
            inner.idle_since = None;
            bump_generation(&mut inner.generation);
            return Some(pool);
        }
        let start_live = Arc::clone(&self.shared.live);
        let exit_live = Arc::clone(&self.shared.live);
        let Ok(rayon) = ThreadPoolBuilder::new()
            .num_threads(self.threads)
            .stack_size(WORKER_STACK_BYTES)
            .thread_name(|_| "cadmpeg-worker".to_owned())
            .start_handler(move |_| {
                start_live.fetch_add(1, Ordering::Release);
            })
            .exit_handler(move |_| {
                super::run_worker_idle_cleanups();
                exit_live.fetch_sub(1, Ordering::Release);
            })
            .build()
        else {
            return None;
        };
        let managed = Arc::new(ManagedPool { rayon });
        self.shared.active.fetch_add(1, Ordering::AcqRel);
        inner.idle_since = None;
        bump_generation(&mut inner.generation);
        inner.pool = Some(Arc::clone(&managed));
        Some(managed)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn join<R>(
        &self,
        helpers: usize,
        task: &(dyn Fn() + Sync),
        caller: impl FnOnce() -> R,
    ) -> R {
        let helpers = helpers.min(self.threads);
        if helpers == 0 {
            return caller();
        }
        let granted = reserve_helpers(&self.shared.free_workers, helpers);
        if granted == 0 {
            return caller();
        }
        let mut permits = ReleasePermits {
            free: &self.shared.free_workers,
            remaining: granted,
        };
        let Some(pool) = self.acquire_pool() else {
            drop(permits);
            return caller();
        };
        let active = ActiveGuard(&self.shared);
        let call = NEXT_CALL.fetch_add(1, Ordering::Relaxed);
        let mut calls = ACTIVE_CALLS.with_borrow(Clone::clone);
        calls.push(call);
        let calls_ref = calls.as_slice();
        let done = AtomicBool::new(false);
        let helper_panic: Mutex<Option<Panic>> = Mutex::new(None);
        let done_ref = &done;
        let helper_panic_ref = &helper_panic;
        let result = pool.rayon.in_place_scope(|scope| {
            spawn_helpers(
                scope,
                &mut permits,
                granted,
                done_ref,
                (calls_ref, task),
                helper_panic_ref,
            );
            let _mark_done = MarkDone(&done);
            let _entered = Entered::new(&[call]);
            caller()
        });
        drop(permits);
        drop(active);
        let panic = helper_panic
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(panic) = panic {
            std::panic::resume_unwind(panic);
        }
        result
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn join<R>(
        &self,
        _helpers: usize,
        _task: &(dyn Fn() + Sync),
        caller: impl FnOnce() -> R,
    ) -> R {
        let _threads = self.threads;
        caller()
    }

    /// Runs `consumer` on the calling thread while allowing it to spawn
    /// persistent helper tasks running `task` on demand. Each helper holds
    /// one permit until it returns, releasing it immediately when idle so
    /// nested forks can reuse the worker thread. `on_exit` runs on every
    /// spawned helper exit path, including reentrancy skip and unwind.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn stream<R>(
        &self,
        max_helpers: usize,
        task: &(dyn Fn(ReleasePermitGuard<'_>) + Sync),
        on_exit: &(dyn Fn() + Sync),
        consumer: impl FnOnce(&dyn Fn(usize) -> usize) -> R,
    ) -> R {
        struct ExitGuard<'a> {
            permit: Option<ReleasePermit<'a>>,
            on_exit: &'a (dyn Fn() + Sync),
        }
        impl Drop for ExitGuard<'_> {
            fn drop(&mut self) {
                drop(self.permit.take());
                (self.on_exit)();
            }
        }
        let max_helpers = max_helpers.min(self.threads);
        if max_helpers == 0 {
            return consumer(&|_| 0);
        }
        let Some(pool) = self.acquire_pool() else {
            return consumer(&|_| 0);
        };
        let active = ActiveGuard(&self.shared);
        let call = NEXT_CALL.fetch_add(1, Ordering::Relaxed);
        let mut calls = ACTIVE_CALLS.with_borrow(Clone::clone);
        calls.push(call);
        let calls_ref = calls.as_slice();
        let helper_panic: Mutex<Option<Panic>> = Mutex::new(None);
        let helper_panic_ref = &helper_panic;
        let free = &self.shared.free_workers;
        let result = pool.rayon.in_place_scope(|scope| {
            let spawn_more = |want: usize| -> usize {
                let want = want.min(max_helpers);
                if want == 0 {
                    return 0;
                }
                let granted = reserve_helpers(free, want);
                if granted == 0 {
                    return 0;
                }
                let mut permits = ReleasePermits {
                    free,
                    remaining: granted,
                };
                for _ in 0..granted {
                    let permit = permits.take_one();
                    scope.spawn(move |_| {
                        let mut exit = ExitGuard {
                            permit: Some(permit),
                            on_exit,
                        };
                        let reentered = calls_ref.last().is_some_and(|call| {
                            ACTIVE_CALLS.with_borrow(|active| active.contains(call))
                        });
                        if reentered {
                            return;
                        }
                        let _entered = Entered::new(calls_ref);
                        let permit = exit.permit.take();
                        let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
                            run_as_own_task(|| task(ReleasePermitGuard(permit)));
                        }));
                        if let Err(panic) = outcome {
                            lock(helper_panic_ref).get_or_insert(panic);
                        }
                    });
                }
                granted
            };
            let _entered = Entered::new(&[call]);
            consumer(&spawn_more)
        });
        drop(active);
        let panic = helper_panic
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(panic) = panic {
            std::panic::resume_unwind(panic);
        }
        result
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn stream<R>(
        &self,
        _max_helpers: usize,
        _task: &(dyn Fn(ReleasePermitGuard<'_>) + Sync),
        _on_exit: &(dyn Fn() + Sync),
        consumer: impl FnOnce(&dyn Fn(usize) -> usize) -> R,
    ) -> R {
        let _threads = self.threads;
        consumer(&|_| 0)
    }
}

/// Drops a worker pool permit as soon as a stream helper stops claiming work.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct ReleasePermitGuard<'a>(Option<ReleasePermit<'a>>);

#[cfg(not(target_arch = "wasm32"))]
impl ReleasePermitGuard<'_> {
    pub(crate) fn release(&mut self) {
        drop(self.0.take());
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) struct ReleasePermitGuard<'a>(std::marker::PhantomData<&'a ()>);

#[cfg(target_arch = "wasm32")]
impl ReleasePermitGuard<'_> {
    pub(crate) fn release(&mut self) {}
}

#[cfg(not(target_arch = "wasm32"))]
fn spawn_helpers<'scope, 'p: 'scope>(
    scope: &rayon_core::Scope<'scope>,
    permits: &mut ReleasePermits<'p>,
    granted: usize,
    done_ref: &'scope AtomicBool,
    (calls, task): (&'scope [u64], &'scope (dyn Fn() + Sync)),
    helper_panic_ref: &'scope Mutex<Option<Panic>>,
) {
    for _ in 0..granted {
        let permit = permits.take_one();
        scope.spawn(move |_| {
            let _permit = permit;
            if done_ref.load(Ordering::Acquire) {
                return;
            }
            let reentered = calls
                .last()
                .is_some_and(|call| ACTIVE_CALLS.with_borrow(|active| active.contains(call)));
            if reentered {
                return;
            }
            let _entered = Entered::new(calls);
            let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| run_as_own_task(task)));
            if let Err(panic) = outcome {
                lock(helper_panic_ref).get_or_insert(panic);
            }
        });
    }
}

#[cfg(not(target_arch = "wasm32"))]
struct MarkDone<'a>(&'a AtomicBool);

#[cfg(not(target_arch = "wasm32"))]
impl Drop for MarkDone<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

#[cfg(not(target_arch = "wasm32"))]
struct ReleasePermit<'a>(&'a AtomicUsize);

#[cfg(not(target_arch = "wasm32"))]
impl Drop for ReleasePermit<'_> {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::Release);
    }
}

#[cfg(not(target_arch = "wasm32"))]
struct ReleasePermits<'a> {
    free: &'a AtomicUsize,
    remaining: usize,
}

#[cfg(not(target_arch = "wasm32"))]
impl<'a> ReleasePermits<'a> {
    fn take_one(&mut self) -> ReleasePermit<'a> {
        self.remaining -= 1;
        ReleasePermit(self.free)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for ReleasePermits<'_> {
    fn drop(&mut self) {
        if self.remaining > 0 {
            self.free.fetch_add(self.remaining, Ordering::Release);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
struct ActiveGuard<'a>(&'a Arc<Shared>);

#[cfg(not(target_arch = "wasm32"))]
impl Drop for ActiveGuard<'_> {
    fn drop(&mut self) {
        let prev = self.0.active.fetch_sub(1, Ordering::AcqRel);
        if prev > 1 {
            return;
        }
        let spawn_watchdog = {
            let mut inner = lock(&self.0.inner);
            if self.0.active.load(Ordering::Acquire) != 0 {
                return;
            }
            inner.idle_since = Some(Instant::now());
            bump_generation(&mut inner.generation);
            if !inner.closed && inner.pool.is_some() {
                if inner.watchdog_running {
                    if inner.watchdog_waiting {
                        inner.watchdog_waiting = false;
                        self.0.notify.notify_all();
                    }
                    false
                } else {
                    inner.watchdog_running = true;
                    true
                }
            } else {
                false
            }
        };
        if spawn_watchdog {
            let shared = Arc::clone(self.0);
            if std::thread::Builder::new()
                .name("cadmpeg-pool-idle".to_owned())
                .spawn(move || watch_idle(&shared))
                .is_err()
            {
                lock(&self.0.inner).watchdog_running = false;
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for WorkerPool {
    fn drop(&mut self) {
        let dropped = {
            let mut inner = lock(&self.shared.inner);
            inner.closed = true;
            inner.watchdog_waiting = false;
            let pool = inner.pool.take();
            self.shared.notify.notify_all();
            pool
        };
        drop(dropped);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn watch_idle(shared: &Shared) {
    let mut inner = lock(&shared.inner);
    let mut cleaned = false;
    let mut deadline: Option<Instant> = None;
    loop {
        if inner.closed || inner.pool.is_none() {
            inner.watchdog_running = false;
            inner.watchdog_waiting = false;
            return;
        }
        if shared.active.load(Ordering::Acquire) > 0 {
            cleaned = false;
            deadline = None;
            inner.watchdog_waiting = true;
            inner = shared
                .notify
                .wait(inner)
                .unwrap_or_else(PoisonError::into_inner);
            inner.watchdog_waiting = false;
            continue;
        }
        let wait_for = if cleaned {
            shared
                .idle_exit
                .checked_sub(shared.idle_cleanup)
                .unwrap_or(Duration::ZERO)
        } else {
            shared.idle_cleanup
        };
        let target = *deadline.get_or_insert_with(|| {
            let since = inner.idle_since.unwrap_or_else(Instant::now);
            since + wait_for
        });
        let observed_gen = inner.generation;
        if let Some(remaining) = target.checked_duration_since(Instant::now()) {
            let (guard, waited) = shared
                .notify
                .wait_timeout(inner, remaining)
                .unwrap_or_else(PoisonError::into_inner);
            inner = guard;
            if inner.closed || inner.pool.is_none() {
                inner.watchdog_running = false;
                inner.watchdog_waiting = false;
                return;
            }
            if shared.active.load(Ordering::Acquire) > 0 || inner.generation != observed_gen {
                cleaned = false;
                deadline = None;
                continue;
            }
            if !waited.timed_out() && Instant::now() < target {
                continue;
            }
        }
        deadline = None;
        if cleaned {
            let dropped = inner.pool.take();
            inner.watchdog_running = false;
            inner.watchdog_waiting = false;
            drop(inner);
            drop(dropped);
            return;
        }
        let warm_pool = inner.pool.clone();
        drop(inner);
        if let Some(pool) = warm_pool {
            pool.rayon.broadcast(|_| super::run_worker_idle_cleanups());
        }
        inner = lock(&shared.inner);
        if shared.active.load(Ordering::Acquire) == 0 && inner.generation == observed_gen {
            cleaned = true;
            inner.idle_since = Some(Instant::now());
        }
    }
}

#[cfg(test)]
mod tests;
