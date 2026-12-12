// SPDX-License-Identifier: Apache-2.0

use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Barrier, Mutex};
use std::thread::ThreadId;

use super::WorkerPool;

/// Runs a call that offers `helpers` copies of a task that runs the same
/// call `depth` levels deeper, records in `seen` each thread that runs a
/// part, and returns the parts of the outermost call that ran.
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
    let pool = WorkerPool::new(0);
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
fn the_global_pool_has_no_worker_where_one_thread_is_allowed() {
    if super::parallelism() == 1 {
        assert_eq!(WorkerPool::global().threads, 0);
    } else {
        assert_eq!(WorkerPool::global().threads, super::parallelism());
    }
}

#[test]
fn every_started_copy_returns_before_the_call_returns() {
    let pool = WorkerPool::new(4);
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
    let pool = WorkerPool::new(3);
    let seen = Mutex::new(HashSet::new());
    for _ in 0..50 {
        let runs = ids(&pool, 3, 3, &seen);
        assert!(runs >= 1);
    }
    assert!(seen.into_inner().unwrap().len() <= pool.threads + 1);
}

#[test]
fn a_call_that_blocks_every_worker_still_finishes_its_nested_calls() {
    let pool = WorkerPool::new(2);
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

#[test]
fn a_panic_in_a_copy_reaches_the_caller_and_leaves_the_pool_usable() {
    let pool = WorkerPool::new(2);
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
    let pool = WorkerPool::new(1);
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

/// Successive schedules run on the global pool's workers and the calling
/// thread, and start no thread of their own.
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
    assert!(seen.into_inner().unwrap().len() <= WorkerPool::global().threads + 1);
}
