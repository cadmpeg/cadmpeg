// SPDX-License-Identifier: Apache-2.0

use crate::native::features::feature_sketch_named_point_block_uses;
use crate::native::features::feature_sketch_references;
use crate::native::features::offset_store_named_points;
use crate::test_support::test_prt::composed_history_container;

#[test]
fn named_point_admits_fixture() {
    let container = composed_history_container();
    let admitted = offset_store_named_points(&container).expect("admitted named point route");
    assert!(!admitted.is_empty());
    assert!(admitted[0].data_blocks.len() >= 2);
}

#[test]
fn named_point_block_use_admits_fixture() {
    let container = composed_history_container();
    let references = feature_sketch_references(&container).expect("named point references");
    let points = offset_store_named_points(&container).expect("named point blocks");
    assert!(!feature_sketch_named_point_block_uses(&references, &points)
        .expect("admitted block use")
        .is_empty());
}
