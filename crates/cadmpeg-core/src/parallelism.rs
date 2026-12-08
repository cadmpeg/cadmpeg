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
}
