// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use super::{design_bodies, DesignBody, Record};
use crate::test_support::{body_record, part_owner_bodies};

fn design(creator: u32, features: &[u32]) -> DesignBody {
    DesignBody {
        creator,
        features: features.iter().copied().collect(),
    }
}

fn records(bytes: &[u8]) -> Option<Vec<DesignBody>> {
    super::records(bytes).map(design_bodies)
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

/// A record of a live section: a name in place of the creator.
fn live_section_record(body: u32, style: u32, name: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0_u8, 0x80, 2, 0x84];
    bytes.extend(0x24_u32.to_le_bytes());
    bytes.extend(body.to_le_bytes());
    bytes.extend(style.to_le_bytes());
    bytes.push(2);
    bytes.extend(u32::try_from(name.len()).unwrap().to_le_bytes());
    bytes.extend(name);
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(10_u32.to_le_bytes());
    bytes.extend(1_u32.to_le_bytes());
    bytes
}

#[test]
fn a_synchronous_owner_states_its_design_body_beside_a_live_section() {
    let mut bytes = part_owner_bodies(
        1,
        &[
            body_record(1, 0x0c, 10, &[10, 12], ""),
            live_section_record(105, 0x8000_0003, b"LIVE_SECTION"),
        ],
    );
    let at = bytes.len() - 4;
    bytes[at..].copy_from_slice(&31_u32.to_le_bytes());
    assert_eq!(
        super::records(&bytes),
        Some(vec![
            Record {
                kind: 1,
                body_id: 1,
                style: 0,
                creator: Some(10),
                features: [10, 12].into(),
            },
            Record {
                kind: 2,
                body_id: 105,
                style: 0x8000_0003,
                creator: None,
                features: [10].into(),
            },
        ])
    );
    assert_eq!(records(&bytes), Some(vec![design(10, &[10, 12])]));
}

#[test]
fn a_record_with_an_unknown_header_does_not_read() {
    let mut bytes = part_owner_bodies(1, &[body_record(1, 0x0c, 10, &[10], "")]);
    let at = bytes.len() - 4;
    bytes.splice(at..at, [0_u8; 16]);
    let count_at = 59 + 1 + 16 + 399;
    bytes[count_at..count_at + 4].copy_from_slice(&2_u32.to_le_bytes());
    assert_eq!(super::records(&bytes), None);
}

#[test]
fn reads_nonzero_body_style_from_record_tail() {
    let mut rec = body_record(1, 0x0c, 10, &[10], "");
    // Override body_id (tail+0 = 7) and style (tail+4 = 0x8000_0027) after 8-byte record head.
    rec[8..12].copy_from_slice(&7u32.to_le_bytes());
    rec[12..16].copy_from_slice(&0x8000_0027u32.to_le_bytes());
    let bytes = part_owner_bodies(1, &[rec]);
    let parsed = super::records(&bytes).unwrap();
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].body_id, 7);
    assert_eq!(parsed[0].style, 0x8000_0027);
}
