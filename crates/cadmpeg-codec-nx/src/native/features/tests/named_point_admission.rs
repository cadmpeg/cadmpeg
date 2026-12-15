// SPDX-License-Identifier: Apache-2.0

use crate::native::features::feature_sketch_named_point_block_uses;
use crate::native::features::feature_sketch_references;
use crate::native::features::offset_store_named_points;

#[test]
fn named_point_admits_fixture() {
    let container = {
        crate::container::scan_bytes(crate::test_support::test_prt::composed_feature_history_prt())
    }
    .expect("composed feature-history container");
    let admitted = offset_store_named_points(&container).expect("admitted named point route");
    assert!(!admitted.is_empty());
    assert!(admitted[0].data_blocks.len() >= 2);
}

#[test]
fn named_point_block_use_admits_fixture() {
    let container = {
        crate::container::scan_bytes(crate::test_support::test_prt::composed_feature_history_prt())
    }
    .expect("composed feature-history container");
    let references = feature_sketch_references(&container).expect("named point references");
    let points = offset_store_named_points(&container).expect("named point blocks");
    assert!(!feature_sketch_named_point_block_uses(&references, &points)
        .expect("admitted block use")
        .is_empty());
}
