// SPDX-License-Identifier: Apache-2.0

use crate::rse::{references_count_stored_records, RecordReferenceTargets};

#[test]
fn compact_references_select_stored_records_in_order() {
    let token = cadmpeg_ir::identity_key!("graphics").clone();
    let mut targets = RecordReferenceTargets::default();
    assert_eq!(targets.resolve(token.as_str(), 3), Some(2));
    targets.count_segment(token.as_str(), [0, 3, 7]);
    assert_eq!(targets.resolve(token.as_str(), 0), None);
    assert_eq!(targets.resolve(token.as_str(), 1), Some(0));
    assert_eq!(targets.resolve(token.as_str(), 2), Some(3));
    assert_eq!(targets.resolve(token.as_str(), 3), Some(7));
    assert_eq!(targets.resolve(token.as_str(), 4), None);
    let other = cadmpeg_ir::identity_key!("other").clone();
    assert_eq!(targets.resolve(other.as_str(), 4), Some(3));
    assert!(references_count_stored_records(10));
    assert!(references_count_stored_records(13));
    assert!(!references_count_stored_records(16));
}
