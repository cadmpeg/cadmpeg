// SPDX-License-Identifier: Apache-2.0
use super::*;

#[test]
fn connectivity_budget_refuses_work_before_curve_lookup() {
    let count = 1_001;
    let entities = (0..count)
        .map(|index| SketchEntityId::mint(format!("synthetic:model:entity#curve-{index}")).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        order_path(&entities, &[]).unwrap_err().cause,
        Cause::PathBudget
    );
}
