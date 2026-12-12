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
