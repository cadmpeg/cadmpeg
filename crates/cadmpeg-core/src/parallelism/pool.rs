// SPDX-License-Identifier: Apache-2.0
//! Worker threads that run the helper part of each parallel call and stay
//! for the calls that follow, so that a call seldom starts a thread.
//!
//! A call offers copies of one task to the pool and runs its own part on
//! the calling thread. Idle workers take copies while the call runs, and
//! the call starts workers, up to the pool's size, for the copies that no
//! idle worker can take. When the calling thread's part returns, the call
//! withdraws the copies that no worker took and waits only for those that
//! started. A call therefore never waits for a copy that no thread runs,
//! and a call made on a worker thread cannot wait for itself.
//!
//! A worker that finds no copy for the pool's idle period ends, so that
//! between busy phases no thread holds memory that the allocator frees
//! only while its thread allocates.

use std::any::Any;
use std::collections::VecDeque;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use super::{parallelism, WORKER_STACK_BYTES};

type Panic = Box<dyn Any + Send>;

/// The task of one call: the address of a closure and the function that
/// calls a closure of its type.
struct Task {
    data: *const (),
    run: unsafe fn(*const ()),
}

// SAFETY: `data` addresses a closure that is `Sync`, and `WorkerPool::join` keeps
// it alive until no thread can call it.
unsafe impl Send for Task {}
// SAFETY: as for `Send`; `Task` itself has no interior mutability.
unsafe impl Sync for Task {}

/// Calls the closure at `data`.
///
/// # Safety
///
/// `data` addresses a live `F`.
unsafe fn run_task<F: Fn() + Sync>(data: *const ()) {
    // SAFETY: the caller guarantees that `data` addresses a live `F`.
    let task = unsafe { &*data.cast::<F>() };
    task();
}

/// One call's task and the copies of it that run.
struct Call {
    task: Task,
    ever_taken: AtomicBool,
    in_queue: AtomicBool,
    progress: Mutex<Progress>,
    finished: Condvar,
}

#[derive(Default)]
struct Progress {
    running: usize,
    caller_waiting: bool,
    panic: Option<Panic>,
}

/// A call with copies that no worker has taken.
struct Offer {
    call: Arc<Call>,
    copies: usize,
}

/// How long a worker of the process's pool waits for a copy before it runs
/// idle cleanups and exits if excess.
const IDLE_EXIT: Duration = Duration::from_millis(50);

/// Additional time warm core workers wait before exiting after idle cleanup.
const WARM_CORE_EXTRA_IDLE: Duration = Duration::from_millis(150);

/// Maximum workers kept warm through the second idle stage.
const WARM_CORE_WORKERS: usize = 4;

/// Bounded spin iterations checking for incoming work before sleeping.
const IDLE_SPIN_ITERS: usize = 64;

#[derive(Default)]
struct Queue {
    offers: VecDeque<Offer>,
    closed: bool,
    /// Workers started and not ended.
    live: usize,
    /// Workers that wait for a copy.
    idle: usize,
    /// Wakeups sent to idle workers that have not yet resumed.
    notified: usize,
}

struct Shared {
    queue: Mutex<Queue>,
    available: Condvar,
    pending_copies: AtomicUsize,
    /// How long a worker waits for a copy before stage-1 idle cleanup.
    idle_exit: Duration,
}

/// A set of up to `threads` worker threads.
pub(crate) struct WorkerPool {
    shared: Arc<Shared>,
    threads: usize,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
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
    pub(crate) fn new(threads: usize, idle_exit: Duration) -> Self {
        Self {
            shared: Arc::new(Shared {
                queue: Mutex::default(),
                available: Condvar::new(),
                pending_copies: AtomicUsize::new(0),
                idle_exit,
            }),
            threads,
        }
    }

    /// Starts `count` workers; fewer where the system refuses one.
    fn start(&self, count: usize) {
        let refused = (0..count)
            .filter(|_| {
                let shared = Arc::clone(&self.shared);
                std::thread::Builder::new()
                    .name("cadmpeg-worker".to_owned())
                    .stack_size(WORKER_STACK_BYTES)
                    .spawn(move || serve(&shared))
                    .is_err()
            })
            .count();
        if refused > 0 {
            lock(&self.shared.queue).live -= refused;
        }
    }

    /// Runs `caller` on the calling thread while up to `helpers` workers
    /// each run `task` once, and returns what `caller` returned once every
    /// run of `task` that started has returned. Copies of `task` that no
    /// worker took before `caller` returned do not run. A panic in a run of
    /// `task` resumes on the calling thread after that.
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
        let call = Arc::new(Call {
            task: Task {
                data: std::ptr::from_ref(task).cast(),
                run: run_task::<F>,
            },
            ever_taken: AtomicBool::new(false),
            in_queue: AtomicBool::new(true),
            progress: Mutex::default(),
            finished: Condvar::new(),
        });
        let (started, wake, wake_all) = {
            let mut queue = lock(&self.shared.queue);
            queue.offers.push_back(Offer {
                call: Arc::clone(&call),
                copies: helpers,
            });
            self.shared
                .pending_copies
                .fetch_add(helpers, Ordering::Release);
            let pending: usize = queue.offers.iter().map(|offer| offer.copies).sum();
            let started = pending
                .checked_sub(queue.idle)
                .map_or(0, |short| short.min(self.threads - queue.live));
            queue.live += started;
            let wake = queue
                .idle
                .checked_sub(queue.notified)
                .map_or(0, |avail| helpers.min(avail));
            if let Some(next) = queue.notified.checked_add(wake) {
                queue.notified = next;
            }
            let wake_all = wake >= queue.idle && wake > 1;
            (started, wake, wake_all)
        };
        self.start(started);
        if wake_all {
            self.shared.available.notify_all();
        } else if wake == 1 {
            self.shared.available.notify_one();
        } else {
            for _ in 0..wake {
                self.shared.available.notify_one();
            }
        }
        let offered = Offered {
            shared: &self.shared,
            call: &call,
        };
        let result = caller();
        drop(offered);
        let panic = if call.ever_taken.load(Ordering::Acquire) {
            lock(&call.progress).panic.take()
        } else {
            None
        };
        if let Some(panic) = panic {
            std::panic::resume_unwind(panic);
        }
        result
    }
}

impl Drop for WorkerPool {
    fn drop(&mut self) {
        lock(&self.shared.queue).closed = true;
        self.shared.available.notify_all();
    }
}

/// A call whose copies the queue may still hold. Dropping it, also while
/// the calling thread unwinds, withdraws them and waits for the runs that
/// started, so no run outlives the task it borrows.
struct Offered<'a> {
    shared: &'a Shared,
    call: &'a Arc<Call>,
}

impl Drop for Offered<'_> {
    fn drop(&mut self) {
        if self.call.in_queue.load(Ordering::Acquire) {
            let mut queue = lock(&self.shared.queue);
            if let Some(pos) = queue
                .offers
                .iter()
                .position(|offer| Arc::ptr_eq(&offer.call, self.call))
            {
                if let Some(removed) = queue.offers.remove(pos) {
                    self.shared
                        .pending_copies
                        .fetch_sub(removed.copies, Ordering::Release);
                }
            }
            self.call.in_queue.store(false, Ordering::Release);
        }
        if !self.call.ever_taken.load(Ordering::Acquire) {
            return;
        }
        let mut progress = lock(&self.call.progress);
        if progress.running > 0 {
            progress.caller_waiting = true;
            while progress.running > 0 {
                progress = self
                    .call
                    .finished
                    .wait(progress)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        }
    }
}

/// The loop of one worker: take a copy of the oldest offered call, run it,
/// and report its end, until the pool closes or no copy comes for the
/// pool's idle period.
fn serve(shared: &Shared) {
    loop {
        let call = {
            let mut queue = lock(&shared.queue);
            let mut cleaned = false;
            loop {
                if let Some(offer) = queue.offers.front_mut() {
                    offer.copies -= 1;
                    shared.pending_copies.fetch_sub(1, Ordering::Release);
                    let call = Arc::clone(&offer.call);
                    call.ever_taken.store(true, Ordering::Release);
                    lock(&call.progress).running += 1;
                    if offer.copies == 0 {
                        queue.offers.pop_front();
                        call.in_queue.store(false, Ordering::Release);
                    }
                    break call;
                }
                if queue.closed {
                    queue.live -= 1;
                    return;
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
                queue.idle += 1;
                let (guard, waited) = shared
                    .available
                    .wait_timeout(queue, wait_for)
                    .unwrap_or_else(PoisonError::into_inner);
                queue = guard;
                queue.idle -= 1;
                if queue.notified > 0 {
                    queue.notified -= 1;
                }
                if !queue.offers.is_empty() {
                    continue;
                }
                if queue.closed {
                    queue.live -= 1;
                    return;
                }
                if waited.timed_out() {
                    if cleaned {
                        queue.live -= 1;
                        return;
                    }
                    drop(queue);
                    super::run_worker_idle_cleanups();
                    queue = lock(&shared.queue);
                    if !queue.offers.is_empty() {
                        continue;
                    }
                    if queue.closed || queue.live > WARM_CORE_WORKERS {
                        queue.live -= 1;
                        return;
                    }
                    cleaned = true;
                }
            }
        };
        // SAFETY: this run counts in `running`, which the calling thread
        // waits to see at zero before the task it borrows goes out of scope.
        let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| unsafe {
            (call.task.run)(call.task.data);
        }));
        let mut progress = lock(&call.progress);
        progress.running -= 1;
        if let Err(panic) = outcome {
            progress.panic.get_or_insert(panic);
        }
        let notify = progress.running == 0 && progress.caller_waiting;
        drop(progress);
        if notify {
            call.finished.notify_one();
        }
        for _ in 0..IDLE_SPIN_ITERS {
            if shared.pending_copies.load(Ordering::Acquire) > 0 {
                break;
            }
            std::hint::spin_loop();
        }
    }
}

#[cfg(test)]
mod tests;
