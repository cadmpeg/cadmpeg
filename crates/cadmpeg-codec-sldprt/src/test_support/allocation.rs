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

#[cfg(test)]
mod tests {
    #[test]
    fn allocation_counter_distinguishes_heap_copy_from_stack_value() {
        let (value, copied) = super::count_allocations(|| "copied value".to_owned());
        assert_eq!(value, "copied value");
        assert!(copied > 0);
        let (value, stack_only) = super::count_allocations(|| 42_u32);
        assert_eq!(value, 42);
        assert_eq!(stack_only, 0);
    }
}
