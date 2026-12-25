// SPDX-License-Identifier: Apache-2.0
//! Per-thread allocation observation for native admission tests.

pub(crate) fn count_allocations<R>(action: impl FnOnce() -> R) -> (R, usize) {
    let mut result = None;
    let info = allocation_counter::measure(|| {
        result = Some(action());
    });
    let count = usize::try_from(info.count_total).expect("allocation count fits usize");
    (result.expect("action ran"), count)
}
