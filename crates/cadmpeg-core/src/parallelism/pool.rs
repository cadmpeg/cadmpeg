// SPDX-License-Identifier: Apache-2.0
//! Worker threads that start once per process and run the helper part of
//! each parallel call, so that a call starts no thread of its own.
//!
//! A call offers copies of one task to the pool and runs its own part on
//! the calling thread. Idle workers take copies while the call runs. When
//! the calling thread's part returns, the call withdraws the copies that no
//! worker took and waits only for those that started. A call therefore
//! never waits for a copy that no thread runs, and a call made on a worker
//! thread cannot wait for itself.

use std::any::Any;
use std::collections::VecDeque;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};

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
    progress: Mutex<Progress>,
    finished: Condvar,
}

#[derive(Default)]
struct Progress {
    running: usize,
    panic: Option<Panic>,
}

/// A call with copies that no worker has taken.
struct Offer {
    call: Arc<Call>,
    copies: usize,
}

#[derive(Default)]
struct Queue {
    offers: VecDeque<Offer>,
    closed: bool,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    available: Condvar,
}

/// A set of worker threads.
pub(crate) struct WorkerPool {
    shared: Arc<Shared>,
    threads: usize,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl WorkerPool {
    /// The process's pool: [`parallelism`] workers, started by the first
    /// call that asks for a helper. It has no worker where
    /// [`parallelism`] is 1 or the target has no threads.
    pub(crate) fn global() -> &'static WorkerPool {
        static POOL: OnceLock<WorkerPool> = OnceLock::new();
        POOL.get_or_init(|| {
            let threads = match parallelism() {
                _ if cfg!(target_arch = "wasm32") => 0,
                1 => 0,
                threads => threads,
            };
            WorkerPool::new(threads)
        })
    }

    /// Starts up to `threads` workers; fewer where the system refuses one.
    pub(crate) fn new(threads: usize) -> Self {
        let shared = Arc::new(Shared::default());
        let threads = (0..threads)
            .filter(|index| {
                let shared = Arc::clone(&shared);
                std::thread::Builder::new()
                    .name(format!("cadmpeg-worker-{index}"))
                    .stack_size(WORKER_STACK_BYTES)
                    .spawn(move || serve(&shared))
                    .is_ok()
            })
            .count();
        Self { shared, threads }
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
            progress: Mutex::default(),
            finished: Condvar::new(),
        });
        lock(&self.shared.queue).offers.push_back(Offer {
            call: Arc::clone(&call),
            copies: helpers,
        });
        for _ in 0..helpers {
            self.shared.available.notify_one();
        }
        let offered = Offered {
            shared: &self.shared,
            call: &call,
        };
        let result = caller();
        drop(offered);
        let panic = lock(&call.progress).panic.take();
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
        lock(&self.shared.queue)
            .offers
            .retain(|offer| !Arc::ptr_eq(&offer.call, self.call));
        let mut progress = lock(&self.call.progress);
        while progress.running > 0 {
            progress = self
                .call
                .finished
                .wait(progress)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// The loop of one worker: take a copy of the oldest offered call, run it,
/// and report its end, until the pool closes.
fn serve(shared: &Shared) {
    loop {
        let call = {
            let mut queue = lock(&shared.queue);
            loop {
                if let Some(offer) = queue.offers.front_mut() {
                    offer.copies -= 1;
                    let call = Arc::clone(&offer.call);
                    if offer.copies == 0 {
                        queue.offers.pop_front();
                    }
                    lock(&call.progress).running += 1;
                    break call;
                }
                if queue.closed {
                    return;
                }
                queue = shared
                    .available
                    .wait(queue)
                    .unwrap_or_else(PoisonError::into_inner);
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
        drop(progress);
        call.finished.notify_all();
    }
}

#[cfg(test)]
mod tests;
