// SPDX-License-Identifier: Apache-2.0
//! Independent item measurements on worker threads.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Items below this count run on the calling thread.
const MIN_PARALLEL_ITEMS: usize = 16;

/// `run` of every item on up to [`cadmpeg_core::parallelism`] scoped
/// threads, in item order. `None` when there are too few items or workers
/// to share, or when a call returns `None`; the other workers then stop
/// taking items.
pub(crate) fn in_parallel<'i, I: Sync, T: Send>(
    items: &'i [I],
    run: impl Fn(&'i I) -> Option<T> + Sync,
) -> Option<Vec<T>> {
    let workers = cadmpeg_core::parallelism().min(items.len());
    if workers < 2 || items.len() < MIN_PARALLEL_ITEMS {
        return None;
    }
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let (next, stop, run) = (&next, &stop, &run);
    let measured = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(move || {
                    let mut measured = Vec::new();
                    loop {
                        if stop.load(Ordering::Relaxed) {
                            return None;
                        }
                        let position = next.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = items.get(position) else {
                            return Some(measured);
                        };
                        let Some(value) = run(item) else {
                            stop.store(true, Ordering::Relaxed);
                            return None;
                        };
                        measured.push((position, value));
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().ok().flatten())
            .collect::<Option<Vec<_>>>()
    })?;
    let mut in_order: Vec<Option<T>> = items.iter().map(|_| None).collect();
    for (position, value) in measured.into_iter().flatten() {
        in_order[position] = Some(value);
    }
    in_order.into_iter().collect()
}
