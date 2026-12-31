// SPDX-License-Identifier: Apache-2.0

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Barrier, Mutex};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use super::{current_task, WorkerPool};

const IDLE_WAIT_TIMEOUT: Duration = Duration::from_secs(60);
const IDLE_POLL_INTERVAL: Duration = Duration::from_millis(5);

fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if pred() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(IDLE_POLL_INTERVAL);
    }
}

fn pool(threads: usize) -> WorkerPool {
    WorkerPool::new(threads, Duration::from_secs(60))
}

fn ids(pool: &WorkerPool, helpers: usize, depth: usize, seen: &Mutex<HashSet<ThreadId>>) -> usize {
    let runs = AtomicUsize::new(0);
    let task = || {
        seen.lock().unwrap().insert(std::thread::current().id());
        runs.fetch_add(1, Ordering::SeqCst);
        if depth > 0 {
            ids(pool, helpers, depth - 1, seen);
        }
    };
    pool.join(helpers, &task, task);
    runs.into_inner()
}

#[test]
fn a_pool_of_no_worker_runs_only_the_caller() {
    let pool = pool(0);
    assert_eq!(pool.threads, 0);
    let ran = AtomicUsize::new(0);
    let caller = std::thread::current().id();
    let value = pool.join(
        8,
        &|| {
            ran.fetch_add(1, Ordering::SeqCst);
        },
        || std::thread::current().id(),
    );
    assert_eq!(value, caller);
    assert_eq!(ran.into_inner(), 0);
}

#[test]
fn every_started_copy_returns_before_the_call_returns() {
    let pool = pool(4);
    let barrier = Barrier::new(4);
    let ran = AtomicUsize::new(0);
    let task = || {
        barrier.wait();
        ran.fetch_add(1, Ordering::SeqCst);
    };
    pool.join(3, &task, task);
    assert_eq!(ran.into_inner(), 4);
}

#[test]
fn nested_calls_on_workers_finish_and_reuse_the_workers() {
    let pool = pool(3);
    let seen = Mutex::new(HashSet::new());
    for _ in 0..50 {
        let runs = ids(&pool, 3, 3, &seen);
        assert!(runs >= 1);
    }
    assert!(seen.into_inner().unwrap().len() <= pool.threads + 1);
}

#[test]
fn a_call_that_blocks_every_worker_still_finishes_its_nested_calls() {
    let pool = pool(2);
    let outer = Barrier::new(3);
    let inner_runs = AtomicUsize::new(0);
    let task = || {
        outer.wait();
        let inner = || {
            inner_runs.fetch_add(1, Ordering::SeqCst);
        };
        pool.join(2, &inner, inner);
    };
    pool.join(2, &task, task);
    assert!(inner_runs.into_inner() >= 3);
}

/// Three workers: one waits for its helper, one runs that helper, and one is
/// kept busy outside the permits, so that the copy of the last call can run
/// only on the waiting worker.
#[test]
fn a_task_that_a_waiting_worker_runs_has_its_own_number() {
    let pool = pool(3);
    let release_busy = AtomicBool::new(false);
    let helper_started = AtomicBool::new(false);
    let foreign_done = AtomicBool::new(false);
    let waiting = Mutex::new(None);
    let foreign = Mutex::new(None);
    let restored = AtomicU64::new(0);
    let spin = |flag: &AtomicBool| {
        assert!(wait_until(IDLE_WAIT_TIMEOUT, || flag.load(Ordering::SeqCst)));
    };
    let here = || (std::thread::current().id(), current_task());
    let outer = || {
        *waiting.lock().unwrap() = Some(here());
        let inner = || {
            helper_started.store(true, Ordering::SeqCst);
            spin(&foreign_done);
        };
        pool.join(1, &inner, || spin(&helper_started));
        restored.store(current_task(), Ordering::SeqCst);
    };
    let managed = pool.acquire_pool().expect("the pool starts");
    let kept = super::ActiveGuard(&pool.shared);
    let busy_started = Barrier::new(2);
    let busy = &busy_started;
    std::thread::scope(|threads| {
        let release = &release_busy;
        threads.spawn(|| {
            managed.rayon.install(|| {
                busy.wait();
                spin(release);
            });
        });
        busy.wait();
        pool.join(1, &outer, || {
            spin(&helper_started);
            let copy_ran = AtomicBool::new(false);
            let copy = || {
                *foreign.lock().unwrap() = Some(here());
                copy_ran.store(true, Ordering::SeqCst);
            };
            pool.join(1, &copy, || spin(&copy_ran));
            foreign_done.store(true, Ordering::SeqCst);
        });
        release.store(true, Ordering::SeqCst);
    });
    drop(kept);
    let (waiting_thread, waiting_task) = waiting.into_inner().unwrap().expect("the outer copy ran");
    let (foreign_thread, foreign_task) = foreign.into_inner().unwrap().expect("the last copy ran");
    assert_eq!(waiting_thread, foreign_thread);
    assert_ne!(waiting_task, foreign_task);
    assert_ne!(waiting_task, 0);
    assert_eq!(restored.into_inner(), waiting_task);
    assert_eq!(current_task(), 0);
}

#[test]
fn a_panic_in_a_copy_reaches_the_caller_and_leaves_the_pool_usable() {
    let pool = pool(2);
    let barrier = Barrier::new(2);
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        pool.join(
            1,
            &|| {
                barrier.wait();
                panic!("copy failed");
            },
            || barrier.wait(),
        );
    }));
    let panic = caught.expect_err("the copy's panic reaches the caller");
    assert_eq!(panic.downcast_ref::<&str>(), Some(&"copy failed"));
    let ran = AtomicUsize::new(0);
    let barrier = Barrier::new(3);
    let task = || {
        barrier.wait();
        ran.fetch_add(1, Ordering::SeqCst);
    };
    pool.join(2, &task, task);
    assert_eq!(ran.into_inner(), 3);
}

#[test]
fn a_panic_in_the_caller_waits_for_the_started_copies() {
    let pool = pool(1);
    let barrier = Barrier::new(2);
    let finished = AtomicUsize::new(0);
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        pool.join(
            1,
            &|| {
                barrier.wait();
                std::thread::sleep(std::time::Duration::from_millis(20));
                finished.fetch_add(1, Ordering::SeqCst);
            },
            || {
                barrier.wait();
                panic!("caller failed");
            },
        );
    }));
    assert!(caught.is_err());
    assert_eq!(finished.into_inner(), 1);
}

#[test]
fn schedules_reuse_the_global_workers() {
    let seen = Mutex::new(HashSet::new());
    for _ in 0..200 {
        let ordered = super::super::Schedule {
            serial_span: std::time::Duration::ZERO,
            workers: 8,
        }
        .ordered(
            32,
            |at| at,
            || Some(()),
            |(), at| {
                seen.lock().unwrap().insert(std::thread::current().id());
                at
            },
        );
        assert_eq!(ordered.parallel, (0..32).collect::<Vec<_>>());
    }
    assert!(seen.into_inner().unwrap().len() < 200);
}

#[test]
fn idle_workers_end_and_calls_start_them_again() {
    let pool = WorkerPool::new(2, Duration::from_millis(20));
    let runs = |pool: &WorkerPool| {
        let barrier = Barrier::new(3);
        let ran = AtomicUsize::new(0);
        let task = || {
            barrier.wait();
            ran.fetch_add(1, Ordering::SeqCst);
        };
        pool.join(2, &task, task);
        ran.into_inner()
    };
    assert_eq!(runs(&pool), 3);
    assert!(
        wait_until(IDLE_WAIT_TIMEOUT, || pool.live_workers() == 0),
        "expected idle workers to exit, still live: {}",
        pool.live_workers()
    );
    assert_eq!(runs(&pool), 3);
}

#[test]
fn nested_join_starts_workers_for_all_pending_offers() {
    let pool = pool(3);
    let warmup = Barrier::new(3);
    pool.join(
        2,
        &|| {
            warmup.wait();
        },
        || {
            warmup.wait();
        },
    );
    let arrived = Mutex::new(0usize);
    let ready = std::sync::Condvar::new();
    let rendezvous = || {
        let mut count = arrived.lock().unwrap();
        *count += 1;
        ready.notify_all();
        let (count, _) = ready
            .wait_timeout_while(count, Duration::from_secs(60), |count| *count < 4)
            .unwrap();
        assert_eq!(*count, 4);
    };
    pool.join(1, &rendezvous, || {
        pool.join(2, &rendezvous, rendezvous);
    });
}

#[test]
fn bounded_wakeups_and_saturated_nested_joins_finish_without_hang() {
    let pool = pool(4);
    let warmup = Barrier::new(5);
    pool.join(
        4,
        &|| {
            warmup.wait();
        },
        || {
            warmup.wait();
        },
    );
    let single = Barrier::new(2);
    pool.join(
        1,
        &|| {
            single.wait();
        },
        || {
            single.wait();
        },
    );
    assert_eq!(pool.live_workers(), 4);

    let runs = AtomicUsize::new(0);
    for _ in 0..50 {
        let outer = || {
            let inner = || {
                runs.fetch_add(1, Ordering::Relaxed);
            };
            pool.join(6, &inner, inner);
        };
        pool.join(6, &outer, outer);
    }
    assert!(runs.into_inner() >= 50);
    assert!(pool.live_workers() <= 4);
}

#[test]
fn worker_pool_idle_cleanup_runs_and_warm_core_bounded() {
    static CLEANUPS: AtomicUsize = AtomicUsize::new(0);
    fn bump() {
        CLEANUPS.fetch_add(1, Ordering::Relaxed);
    }
    super::super::register_worker_idle_cleanup(bump);
    super::super::register_worker_idle_cleanup(bump);

    let before = CLEANUPS.load(Ordering::Relaxed);
    let pool = WorkerPool::new(8, Duration::from_millis(20));
    let barrier = Barrier::new(9);
    pool.join(
        8,
        &|| {
            barrier.wait();
        },
        || {
            barrier.wait();
        },
    );
    assert!(
        wait_until(IDLE_WAIT_TIMEOUT, || pool.live_workers()
            <= super::WARM_CORE_WORKERS),
        "expected excess workers to drop to at most {}, still live: {}",
        super::WARM_CORE_WORKERS,
        pool.live_workers()
    );
    assert!(
        wait_until(IDLE_WAIT_TIMEOUT, || pool.live_workers() == 0),
        "expected idle workers to exit, still live: {}",
        pool.live_workers()
    );
    assert!(
        wait_until(IDLE_WAIT_TIMEOUT, || CLEANUPS.load(Ordering::Relaxed)
            >= before + 8),
        "expected idle cleanup to run on exiting workers (before={before}, after={})",
        CLEANUPS.load(Ordering::Relaxed)
    );
}

#[test]
fn spurious_notify_does_not_reset_idle_exit_deadline() {
    let pool = WorkerPool::new(2, Duration::from_millis(50));
    let barrier = Barrier::new(3);
    pool.join(
        2,
        &|| {
            barrier.wait();
        },
        || {
            barrier.wait();
        },
    );
    let deadline = Instant::now() + IDLE_WAIT_TIMEOUT;
    while pool.live_workers() > 0 && Instant::now() < deadline {
        {
            let _inner = super::lock(&pool.shared.inner);
            pool.shared.notify.notify_all();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(pool.live_workers(), 0);
}

#[test]
fn saturated_workers_do_not_block_non_pool_thread_nested_join() {
    let pool = pool(2);
    let gate = (Mutex::new((0usize, false)), std::sync::Condvar::new());

    std::thread::scope(|scope| {
        let task = || {
            let (lock, cvar) = &gate;
            let mut state = lock.lock().unwrap();
            state.0 += 1;
            cvar.notify_all();
            drop(cvar.wait_while(state, |state| !state.1).unwrap());
        };
        pool.join(2, &task, || {
            let (lock, cvar) = &gate;
            let state = lock.lock().unwrap();
            let (state, _) = cvar
                .wait_timeout_while(state, Duration::from_secs(60), |state| state.0 < 2)
                .unwrap();
            assert_eq!(state.0, 2);
            drop(state);
            assert_eq!(pool.free_workers(), 0);

            let start = Instant::now();
            let value = scope
                .spawn(|| {
                    let helper_ran = AtomicUsize::new(0);
                    let got = pool.join(
                        2,
                        &|| {
                            helper_ran.fetch_add(1, Ordering::SeqCst);
                        },
                        || 42usize,
                    );
                    assert_eq!(helper_ran.load(Ordering::SeqCst), 0);
                    got
                })
                .join()
                .unwrap();
            let elapsed = start.elapsed();
            assert_eq!(value, 42);
            assert!(
                elapsed < Duration::from_millis(500),
                "non-pool join blocked behind busy workers for {elapsed:?}"
            );

            let mut state = lock.lock().unwrap();
            state.1 = true;
            cvar.notify_all();
        });
    });
    assert_eq!(pool.free_workers(), 2);
}

#[test]
fn permits_return_after_normal_completion_and_panics() {
    let pool = pool(3);
    assert_eq!(pool.free_workers(), 3);

    let enter = Barrier::new(4);
    let leave = Barrier::new(4);
    let helper_ran = AtomicUsize::new(0);
    let task = || {
        enter.wait();
        assert_eq!(pool.free_workers(), 0);
        let got = pool.join(
            3,
            &|| {
                helper_ran.fetch_add(1, Ordering::SeqCst);
            },
            || 7usize,
        );
        assert_eq!(got, 7);
        leave.wait();
    };
    pool.join(3, &task, task);
    assert_eq!(helper_ran.load(Ordering::SeqCst), 0);
    assert_eq!(pool.free_workers(), 3);

    let barrier = Barrier::new(2);
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        pool.join(
            1,
            &|| {
                barrier.wait();
                panic!("helper boom");
            },
            || barrier.wait(),
        );
    }));
    assert!(caught.is_err());
    assert_eq!(pool.free_workers(), 3);

    let barrier = Barrier::new(3);
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        pool.join(
            2,
            &|| {
                barrier.wait();
                std::thread::sleep(Duration::from_millis(15));
            },
            || {
                barrier.wait();
                panic!("caller boom");
            },
        );
    }));
    assert!(caught.is_err());
    assert_eq!(pool.free_workers(), 3);
}

#[test]
fn active_calls_during_idle_window_keep_pool_alive_without_waking_waiter() {
    let pool = WorkerPool::new(2, Duration::from_millis(120));
    let barrier = Barrier::new(3);
    pool.join(
        2,
        &|| {
            barrier.wait();
        },
        || {
            barrier.wait();
        },
    );
    for _ in 0..5 {
        std::thread::sleep(Duration::from_millis(40));
        let barrier = Barrier::new(3);
        pool.join(
            2,
            &|| {
                barrier.wait();
            },
            || {
                barrier.wait();
            },
        );
        assert_eq!(pool.live_workers(), 2);
        assert_eq!(pool.free_workers(), 2);
    }
    assert!(
        wait_until(IDLE_WAIT_TIMEOUT, || pool.live_workers() == 0),
        "expected idle workers to exit after calls stopped, still live: {}",
        pool.live_workers()
    );
}

#[test]
fn a_pool_first_used_by_serial_work_keeps_the_process_workers() {
    let threads = super::super::serially(|| WorkerPool::global().threads);
    let expected = match super::super::process_parallelism() {
        1 => 0,
        threads => threads,
    };
    assert_eq!(threads, expected);
}
