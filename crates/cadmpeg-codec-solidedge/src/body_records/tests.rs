// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use super::{records, DesignBody};
use crate::test_support::{body_record, part_owner_bodies};

fn design(creator: u32, features: &[u32]) -> DesignBody {
    DesignBody {
        creator,
        features: features.iter().copied().collect(),
    }
}

#[test]
fn both_record_forms_state_the_creator_and_the_listed_features() {
    for form in [0x0c, 0x8000_000c] {
        let bytes = part_owner_bodies(2, &[body_record(1, form, 10, &[10, 12], "")]);
        assert_eq!(records(&bytes), Some(vec![design(10, &[10, 12])]));
    }
}

#[test]
fn a_named_record_reads_after_a_long_entry_table() {
    let bytes = part_owner_bodies(
        18,
        &[
            body_record(1, 0x8000_000d, 10, &[10], "Body_A"),
            body_record(2, 0x8000_000c, 20, &[20], ""),
            body_record(1, 0x8000_000d, 30, &[30, 31], "Body_B"),
        ],
    );
    assert_eq!(
        records(&bytes),
        Some(vec![design(10, &[10]), design(30, &[30, 31])])
    );
}

#[test]
fn records_that_do_not_end_at_the_end_value_do_not_read() {
    let mut bytes = part_owner_bodies(1, &[body_record(1, 0x0c, 10, &[10], "")]);
    let at = bytes.len() - 4;
    bytes[at] = 0;
    assert_eq!(records(&bytes), None);
    bytes.truncate(at - 3);
    assert_eq!(records(&bytes), None);
}

#[test]
fn reads_nonzero_body_style_from_record_tail() {
    let mut rec = body_record(1, 0x0c, 10, &[10], "");
    // Override body_id (tail+0 = 7) and style (tail+4 = 0x8000_0027) after 8-byte record head.
    rec[8..12].copy_from_slice(&7u32.to_le_bytes());
    rec[12..16].copy_from_slice(&0x8000_0027u32.to_le_bytes());
    let bytes = part_owner_bodies(1, &[rec]);
    let parsed = super::parse_records(&bytes).unwrap();
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].body_id, 7);
    assert_eq!(parsed[0].style, 0x8000_0027);
}
