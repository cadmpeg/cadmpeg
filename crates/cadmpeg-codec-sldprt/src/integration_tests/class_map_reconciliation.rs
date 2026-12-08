// SPDX-License-Identifier: Apache-2.0
use crate::test_support::nist::ftc_08;

#[test]
fn unreconciled_class_map_reports_the_counters_instead_of_skipping_the_walk() {
    let losses: Vec<_> = ftc_08()
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "feature.input-class-map-unreconciled")
        .collect();
    assert!(!losses.is_empty());
    assert!(losses
        .iter()
        .all(|loss| loss.message.contains("map counter") && loss.message.contains("states")));
}
