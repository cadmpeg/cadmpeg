// SPDX-License-Identifier: Apache-2.0
//! Independent work that needs no decode session, run on worker threads.

use cadmpeg_core::parallelism::Schedule;

/// `run` of each of `items`, in item order, on the default [`Schedule`].
pub(crate) fn ordered<T: Sync, R: Send>(items: &[T], run: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let ordered = Schedule::default().ordered(
        items.len(),
        |index| run(&items[index]),
        || Some(()),
        |(), index| run(&items[index]),
    );
    let mut results = ordered.serial;
    results.extend(ordered.parallel);
    results
}

/// Items of one block of [`ordered_fine`].
const BLOCK: usize = 256;

/// [`ordered`] for many short items: each block of [`BLOCK`] items is one
/// unit of the schedule, so the schedule reads its clock once per block.
pub(crate) fn ordered_fine<T: Sync, R: Send>(items: &[T], run: impl Fn(&T) -> R + Sync) -> Vec<R> {
    if items.len() <= BLOCK {
        return items.iter().map(run).collect();
    }
    let blocks = items.chunks(BLOCK).collect::<Vec<_>>();
    ordered(&blocks, |block| block.iter().map(&run).collect::<Vec<_>>())
        .into_iter()
        .flatten()
        .collect()
}
