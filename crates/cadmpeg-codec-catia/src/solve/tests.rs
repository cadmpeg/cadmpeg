// SPDX-License-Identifier: Apache-2.0
//! Shared fixtures for the solver test trees.

use std::{collections::HashSet, sync::Arc};

mod coordinate_closure;

pub(super) fn repeated_domain(domain: HashSet<usize>, count: usize) -> Vec<Arc<HashSet<usize>>> {
    let domain = Arc::new(domain);
    vec![domain; count]
}

#[test]
fn charge_steps_debits_each_affordable_step_from_every_counter() {
    use cadmpeg_core::decode::WorkBudget;

    let parent = WorkBudget::new(100);
    let slice = parent.charging_slice(10);
    assert!(super::charge_steps(&slice, 2, 3));
    assert_eq!((slice.remaining(), parent.remaining()), (4, 94));
    assert!(!super::charge_steps(&slice, 2, 3));
    assert!(slice.exhausted());
    assert_eq!(parent.remaining(), 91);
}
