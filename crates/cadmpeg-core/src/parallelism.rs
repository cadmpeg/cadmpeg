// SPDX-License-Identifier: Apache-2.0
//! The number of worker threads one decode, measurement or digest may use,
//! and a schedule that runs independent items on them in item order.

use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Names the environment variable that caps the worker threads of one call.
/// A test runner that already runs a test per core sets it to 1.
pub const THREADS_ENV: &str = "CADMPEG_THREADS";

/// Returns the worker threads one call may use: `CADMPEG_THREADS` when it
/// holds a positive integer, else the available parallelism. Every value
/// gives the same output; 1 takes each site's serial path.
#[must_use]
pub fn parallelism() -> usize {
    static THREADS: OnceLock<usize> = OnceLock::new();
    *THREADS.get_or_init(|| {
        std::env::var(THREADS_ENV)
            .ok()
            .and_then(|value| value.parse::<NonZeroUsize>().ok())
            .or_else(|| std::thread::available_parallelism().ok())
            .map_or(1, NonZeroUsize::get)
    })
}

/// Time the items of one [`Schedule::ordered`] call run on the calling thread
/// before the rest start worker threads, so that a short call starts none.
const SERIAL_SPAN: Duration = Duration::from_millis(5);

/// How [`Schedule::ordered`] divides the items of one call between the
/// calling thread and worker threads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Schedule {
    /// Time items run on the calling thread before workers start.
    pub serial_span: Duration,
    /// Most worker threads one call starts.
    pub workers: usize,
}

impl Default for Schedule {
    /// A 5 ms serial span and [`parallelism`] workers.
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
    /// Whether every item runs on the calling thread. Such a schedule reads
    /// no clock, so it runs where the target has none.
    #[must_use]
    pub fn runs_serially(self) -> bool {
        self.workers < 2
    }

    /// Runs each item below `count` once and returns the results in item
    /// order.
    ///
    /// Items run through `serial` on the calling thread for the serial span.
    /// When more than one worker would remain, `start` then runs on the
    /// calling thread; given `Some(shared)`, the remaining items run through
    /// `parallel` on worker threads with `shared`, and given `None`, through
    /// `serial` on the calling thread.
    pub fn ordered<S: Sync, R, P: Send>(
        self,
        count: usize,
        mut serial: impl FnMut(usize) -> R,
        start: impl FnOnce() -> Option<S>,
        parallel: impl Fn(&S, usize) -> P + Sync,
    ) -> Ordered<R, P> {
        if self.runs_serially() {
            return Ordered {
                serial: (0..count).map(serial).collect(),
                parallel: Vec::new(),
            };
        }
        let started = Instant::now();
        let mut done = Vec::with_capacity(count);
        while done.len() < count && started.elapsed() < self.serial_span {
            done.push(serial(done.len()));
        }
        let first = done.len();
        let workers = self.workers.min(count - first);
        let Some(shared) = (workers > 1).then(start).flatten() else {
            done.extend((first..count).map(serial));
            return Ordered {
                serial: done,
                parallel: Vec::new(),
            };
        };
        let next = AtomicUsize::new(first);
        let mut slots: Vec<Option<P>> = std::iter::repeat_with(|| None)
            .take(count - first)
            .collect();
        std::thread::scope(|scope| {
            let handles: Vec<_> = (0..workers)
                .map(|_| {
                    scope.spawn(|| {
                        let mut ran = Vec::new();
                        loop {
                            let at = next.fetch_add(1, Ordering::Relaxed);
                            if at >= count {
                                break ran;
                            }
                            ran.push((at, parallel(&shared, at)));
                        }
                    })
                })
                .collect();
            for handle in handles {
                match handle.join() {
                    Ok(ran) => {
                        for (at, result) in ran {
                            slots[at - first] = Some(result);
                        }
                    }
                    Err(panic) => std::panic::resume_unwind(panic),
                }
            }
        });
        Ordered {
            serial: done,
            parallel: slots.into_iter().flatten().collect(),
        }
    }
}

/// The stack of a worker thread: that of a main thread, so that a worker
/// runs what the calling thread runs.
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

struct StreamState<T> {
    next_claim: usize,
    next_consume: usize,
    waiting: std::collections::BTreeMap<usize, std::thread::Result<(T, usize)>>,
    weight: usize,
    stop: bool,
}

/// Runs `produce` for each item below `count` on up to `workers` threads and
/// passes each result to `consume` on the calling thread, in item order.
///
/// Workers claim items in order and stay within `window` of the item the
/// consumer takes next, so the results held at once are bounded by `window`
/// and not by `count`. `weigh` states the weight of one result. A `consume`
/// that returns `false` stops the stream: no item past it is produced or
/// consumed. A panic in `produce` resumes on the calling thread when the
/// consumer reaches its item.
pub fn stream<T: Send>(
    count: usize,
    workers: usize,
    window: Window,
    produce: impl Fn(usize) -> T + Sync,
    weigh: impl Fn(&T) -> usize + Sync,
    mut consume: impl FnMut(usize, T) -> bool,
) {
    use std::sync::{Condvar, Mutex, PoisonError};

    let serially = |consume: &mut dyn FnMut(usize, T) -> bool| {
        for at in 0..count {
            if !consume(at, produce(at)) {
                return;
            }
        }
    };
    let workers = workers.min(count);
    if workers <= 1 {
        serially(&mut consume);
        return;
    }
    let ahead = window.items.max(1);
    let state = Mutex::new(StreamState {
        next_claim: 0,
        next_consume: 0,
        waiting: std::collections::BTreeMap::new(),
        weight: 0,
        stop: false,
    });
    let claimable = Condvar::new();
    let produced = Condvar::new();
    let lock = || state.lock().unwrap_or_else(PoisonError::into_inner);
    let work = || loop {
        let at = {
            let mut guard = lock();
            loop {
                if guard.stop || guard.next_claim >= count {
                    return;
                }
                let at = guard.next_claim;
                let near = at < guard.next_consume + ahead;
                let light = guard.weight < window.weight || at == guard.next_consume;
                if near && light {
                    guard.next_claim += 1;
                    break at;
                }
                guard = claimable
                    .wait(guard)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let value = produce(at);
            let weight = weigh(&value);
            (value, weight)
        }));
        let mut guard = lock();
        if let Ok((_, weight)) = &result {
            guard.weight += *weight;
        }
        guard.waiting.insert(at, result);
        produced.notify_one();
    };
    std::thread::scope(|scope| {
        let spawned = (0..workers)
            .filter(|_| {
                std::thread::Builder::new()
                    .stack_size(WORKER_STACK_BYTES)
                    .spawn_scoped(scope, work)
                    .is_ok()
            })
            .count();
        if spawned == 0 {
            serially(&mut consume);
            return;
        }
        for at in 0..count {
            let result = {
                let mut guard = lock();
                loop {
                    if let Some(result) = guard.waiting.remove(&at) {
                        if let Ok((_, weight)) = &result {
                            guard.weight -= *weight;
                        }
                        guard.next_consume = at + 1;
                        claimable.notify_all();
                        break result;
                    }
                    guard = produced.wait(guard).unwrap_or_else(PoisonError::into_inner);
                }
            };
            let keep = match result {
                Ok((value, _)) => {
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| consume(at, value)))
                }
                Err(panic) => Err(panic),
            };
            match keep {
                Ok(true) => {}
                Ok(false) => break,
                Err(panic) => {
                    lock().stop = true;
                    claimable.notify_all();
                    std::panic::resume_unwind(panic);
                }
            }
        }
        lock().stop = true;
        claimable.notify_all();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workers_run_the_items_after_the_serial_span_in_order() {
        let schedule = Schedule {
            serial_span: Duration::ZERO,
            workers: 4,
        };
        let mut starts = 0;
        let ordered = schedule.ordered(
            64,
            |at| at,
            || {
                starts += 1;
                Some(std::thread::current().id())
            },
            |caller, at| (at, std::thread::current().id() != *caller),
        );
        assert!(ordered.serial.is_empty());
        assert_eq!(starts, 1);
        let indices: Vec<usize> = ordered.parallel.iter().map(|(at, _)| *at).collect();
        assert_eq!(indices, (0..64).collect::<Vec<_>>());
        assert!(ordered.parallel.iter().all(|(_, on_worker)| *on_worker));
    }

    #[test]
    fn only_a_schedule_of_fewer_than_two_workers_runs_serially() {
        let with = |workers| Schedule {
            serial_span: SERIAL_SPAN,
            workers,
        };
        assert!(with(0).runs_serially());
        assert!(with(1).runs_serially());
        assert!(!with(2).runs_serially());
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
}
