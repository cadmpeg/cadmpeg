// SPDX-License-Identifier: Apache-2.0

use crate::rse::RecordReferenceTargets;

#[test]
fn record_targets_count_stored_records_only_through_major_fifteen() {
    let majors = [("old", 15_u8), ("current", 16), ("empty", 15)]
        .into_iter()
        .collect::<std::collections::HashMap<_, _>>();
    let records = ["old", "current", "unjoined"]
        .into_iter()
        .flat_map(|token| [0_u32, 3, 7].map(|ordinal| (token, ordinal)));
    let targets = RecordReferenceTargets::from_records(records, &majors);
    assert_eq!(targets.resolve("old", 2), Some(3));
    assert_eq!(targets.resolve("old", 4), None);
    // Major 16 and later, and a segment without a registry major, keep the
    // block-ordinal rule: index `n` selects ordinal `n - 1`.
    assert_eq!(targets.resolve("current", 2), Some(1));
    assert_eq!(targets.resolve("current", 0x8000_0009), Some(8));
    assert_eq!(targets.resolve("unjoined", 2), Some(1));
    // A stored-position segment without stored records selects nothing.
    assert_eq!(targets.resolve("empty", 1), None);
    assert_eq!(targets.resolve("current", 0), None);
}
