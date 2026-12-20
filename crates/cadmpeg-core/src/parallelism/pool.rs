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
use std::panic::AssertUnwindSafe;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;

#[cfg(not(target_arch = "wasm32"))]
use rayon_core::{ThreadPool, ThreadPoolBuilder};

use super::parallelism;
#[cfg(not(target_arch = "wasm32"))]
use super::WORKER_STACK_BYTES;

#[cfg(not(target_arch = "wasm32"))]
type Panic = Box<dyn Any + Send>;

/// How long a worker of the process's pool waits for a copy before it runs
/// idle cleanups and exits if excess.
const IDLE_EXIT: Duration = Duration::from_millis(50);

/// Additional time warm core workers wait before exiting after idle cleanup.
#[cfg(not(target_arch = "wasm32"))]
const WARM_CORE_EXTRA_IDLE: Duration = Duration::from_millis(150);

/// Maximum workers kept warm through the second idle stage.
#[cfg(not(target_arch = "wasm32"))]
const WARM_CORE_WORKERS: usize = 4;

#[cfg(not(target_arch = "wasm32"))]
struct ManagedPool {
    rayon: ThreadPool,
    size: usize,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct Inner {
    pool: Option<Arc<ManagedPool>>,
    active: usize,
    generation: u64,
    watchdog_running: bool,
    closed: bool,
}

#[cfg(not(target_arch = "wasm32"))]
struct Shared {
    inner: Mutex<Inner>,
    notify: Condvar,
    live: Arc<AtomicUsize>,
    idle_exit: Duration,
}

/// A set of up to `threads` worker threads.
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

impl WorkerPool {
    /// The process's pool: up to [`parallelism`] workers, and none where
    /// [`parallelism`] is 1 or the target has no threads.
    pub(crate) fn global() -> &'static WorkerPool {
        static POOL: OnceLock<WorkerPool> = OnceLock::new();
        POOL.get_or_init(|| {
            let threads = match parallelism() {
                _ if cfg!(target_arch = "wasm32") => 0,
                1 => 0,
                threads => threads,
            };
            WorkerPool::new(threads, IDLE_EXIT)
        })
    }

    /// A pool of up to `threads` workers, none of them started, whose
    /// workers end after `idle_exit` with no copy.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn new(threads: usize, idle_exit: Duration) -> Self {
        Self {
            shared: Arc::new(Shared {
                inner: Mutex::default(),
                notify: Condvar::new(),
                live: Arc::new(AtomicUsize::new(0)),
                idle_exit,
            }),
            threads,
        }
    }

    /// On `wasm32`, the pool runs every call inline on the calling thread.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn new(_threads: usize, _idle_exit: Duration) -> Self {
        Self { threads: 0 }
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) fn live_workers(&self) -> usize {
        self.shared.live.load(Ordering::Acquire)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn acquire_pool(&self) -> Option<Arc<ManagedPool>> {
        let mut inner = lock(&self.shared.inner);
        if inner.closed {
            return None;
        }
        inner.active += 1;
        bump_generation(&mut inner.generation);
        if let Some(pool) = &inner.pool {
            return Some(Arc::clone(pool));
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
            inner.active -= 1;
            return None;
        };
        let managed = Arc::new(ManagedPool {
            rayon,
            size: self.threads,
        });
        inner.pool = Some(Arc::clone(&managed));
        Some(managed)
    }

    /// Runs `caller` on the calling thread while up to `helpers` workers
    /// each run `task` once, and returns what `caller` returned once every
    /// run of `task` that started has returned. Copies of `task` that no
    /// worker took before `caller` returned do not run. A panic in a run of
    /// `task` resumes on the calling thread after that.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn join<F: Fn() + Sync, R>(
        &self,
        helpers: usize,
        task: &F,
        caller: impl FnOnce() -> R,
    ) -> R {
        let helpers = helpers.min(self.threads);
        if helpers == 0 {
            return caller();
        }
        let Some(pool) = self.acquire_pool() else {
            return caller();
        };
        let active = ActiveGuard(&self.shared);
        let done = AtomicBool::new(false);
        let helper_panic: Mutex<Option<Panic>> = Mutex::new(None);
        let result = pool.rayon.in_place_scope(|scope| {
            for _ in 0..helpers {
                scope.spawn(|_| {
                    if done.load(Ordering::Acquire) {
                        return;
                    }
                    let outcome = std::panic::catch_unwind(AssertUnwindSafe(task));
                    if let Err(panic) = outcome {
                        lock(&helper_panic).get_or_insert(panic);
                    }
                });
            }
            let _mark_done = MarkDone(&done);
            caller()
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

    /// Runs `caller` inline on `wasm32`, where no worker threads exist.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn join<F: Fn() + Sync, R>(
        &self,
        _helpers: usize,
        _task: &F,
        caller: impl FnOnce() -> R,
    ) -> R {
        let _threads = self.threads;
        caller()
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
struct ActiveGuard<'a>(&'a Arc<Shared>);

#[cfg(not(target_arch = "wasm32"))]
impl Drop for ActiveGuard<'_> {
    fn drop(&mut self) {
        let spawn_watchdog = {
            let mut inner = lock(&self.0.inner);
            inner.active -= 1;
            bump_generation(&mut inner.generation);
            if inner.active == 0 && !inner.closed && inner.pool.is_some() {
                if inner.watchdog_running {
                    self.0.notify.notify_all();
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
            let pool = inner.pool.take();
            self.shared.notify.notify_all();
            pool
        };
        drop(dropped);
    }
}

/// Waits for the pool to remain idle across its two stages: stage 1 runs
/// registered idle cleanups and drops pools larger than [`WARM_CORE_WORKERS`];
/// stage 2 drops the remaining warm pool so all threads exit.
#[cfg(not(target_arch = "wasm32"))]
fn watch_idle(shared: &Shared) {
    let mut inner = lock(&shared.inner);
    let mut cleaned = false;
    let mut deadline: Option<Instant> = None;
    loop {
        if inner.closed || inner.pool.is_none() {
            inner.watchdog_running = false;
            return;
        }
        if inner.active > 0 {
            cleaned = false;
            deadline = None;
            inner = shared
                .notify
                .wait(inner)
                .unwrap_or_else(PoisonError::into_inner);
            continue;
        }
        let wait_for = if cleaned {
            shared
                .idle_exit
                .checked_mul(3)
                .unwrap_or(shared.idle_exit)
                .min(WARM_CORE_EXTRA_IDLE)
        } else {
            shared.idle_exit
        };
        let target = *deadline.get_or_insert_with(|| Instant::now() + wait_for);
        let observed_gen = inner.generation;
        if let Some(remaining) = target.checked_duration_since(Instant::now()) {
            let (guard, waited) = shared
                .notify
                .wait_timeout(inner, remaining)
                .unwrap_or_else(PoisonError::into_inner);
            inner = guard;
            if inner.closed || inner.pool.is_none() {
                inner.watchdog_running = false;
                return;
            }
            if inner.active > 0 || inner.generation != observed_gen {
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
            drop(inner);
            drop(dropped);
            return;
        }
        let oversized = inner
            .pool
            .as_ref()
            .is_some_and(|pool| pool.size > WARM_CORE_WORKERS);
        if oversized {
            let dropped = inner.pool.take();
            inner.watchdog_running = false;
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
        if inner.active == 0 && inner.generation == observed_gen {
            cleaned = true;
        }
    }
}

#[cfg(test)]
mod tests;
