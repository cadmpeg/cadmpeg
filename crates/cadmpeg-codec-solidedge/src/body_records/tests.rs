// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use super::{design_bodies, DesignBody, OwnedBody, Record};
use crate::test_support::body_records::part_copy_body_record;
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
                copied: false,
                body_id: 1,
                style: 0,
                creator: Some(10),
                features: [10, 12].into(),
                name: None,
                ordinal: 1,
            },
            Record {
                kind: 2,
                copied: false,
                body_id: 105,
                style: 0x8000_0003,
                creator: None,
                features: [10].into(),
                name: None,
                ordinal: 1,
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

fn words(bytes: &mut Vec<u8>, values: &[u32]) {
    for value in values {
        bytes.extend(value.to_le_bytes());
    }
}

/// A record of design body 1 with ordinal 4 whose features 20 and 21 absorbed
/// the bodies `listed`, in the groups `groups`. `origin` is the tail byte and
/// the identifier after it.
fn absorbing_record(
    marker: u8,
    origin: (u8, u32),
    listed: &[u32],
    groups: &[(u32, &[u32])],
) -> Vec<u8> {
    let mut bytes = vec![1, 0, 1, marker];
    words(&mut bytes, &[0x40c, 1, 0]);
    bytes.push(origin.0);
    words(&mut bytes, &[origin.1]);
    words(&mut bytes, &[u32::try_from(listed.len()).unwrap()]);
    words(&mut bytes, listed);
    words(&mut bytes, &[3, 10, 20, 21, 4]);
    words(&mut bytes, &[u32::try_from(groups.len()).unwrap()]);
    for (feature, bodies) in groups {
        words(
            &mut bytes,
            &[*feature, u32::try_from(bodies.len()).unwrap()],
        );
        words(&mut bytes, bodies);
    }
    bytes
}

const GROUPS: [(u32, &[u32]); 2] = [(20, &[5]), (21, &[7, 6])];

#[test]
fn a_record_that_lists_absorbed_bodies_reads_with_the_record_after_it() {
    for (marker, origin, creator) in [(0x86, (1, 10), Some(10)), (0x96, (7, 9), None)] {
        let bytes = part_owner_bodies(
            1,
            &[
                absorbing_record(marker, origin, &[5, 6, 7], &GROUPS),
                body_record(1, 0x0c, 11, &[11], ""),
            ],
        );
        let read = super::records(&bytes).unwrap();
        assert_eq!(read.len(), 2);
        assert_eq!(read[0].creator, creator);
        assert_eq!(read[0].features, [10, 20, 21].into());
        assert_eq!(read[0].ordinal, 4);
        assert_eq!(read[1].creator, Some(11));
    }
}

#[test]
fn absorbed_bodies_that_the_groups_do_not_repeat_leave_the_owner_unread() {
    for (listed, groups) in [
        (&[5, 6][..], &GROUPS[..]),
        (&[5, 6, 7, 8], &GROUPS),
        (&[5, 6, 7], &GROUPS[..1]),
    ] {
        let bytes = part_owner_bodies(1, &[absorbing_record(0x86, (1, 10), listed, groups)]);
        assert_eq!(super::records(&bytes), None);
    }
}

#[test]
fn a_record_with_an_unknown_marker_bit_or_origin_does_not_read() {
    for (marker, origin) in [(0xa6, 1), (0x82, 1), (0x86, 3)] {
        let bytes = part_owner_bodies(
            1,
            &[absorbing_record(marker, (origin, 10), &[5, 6, 7], &GROUPS)],
        );
        assert_eq!(super::records(&bytes), None);
    }
}

#[test]
fn a_record_with_an_identifier_function_reads_its_ordinal_after_the_function() {
    let mut record = vec![0, 0, 2, 0x9c];
    words(&mut record, &[0x0c, 30, 0]);
    record.push(2);
    words(&mut record, &[4]);
    record.extend(b"12+1");
    words(&mut record, &[1, 10, 11]);
    record.extend(b"BodyIdFixup");
    words(&mut record, &[6]);
    let read = super::records(&part_owner_bodies(1, &[record])).unwrap();
    assert_eq!(read[0].body_id, 30);
    assert_eq!(read[0].features, [10].into());
    assert_eq!(read[0].ordinal, 6);
}

#[test]
fn a_named_record_keeps_its_name_and_ordinal() {
    let mut record = body_record(1, 0x0d, 10, &[10], "Bracket");
    let at = record.len() - 4;
    record[at..].copy_from_slice(&3_u32.to_le_bytes());
    let read = super::records(&part_owner_bodies(1, &[record])).unwrap();
    assert_eq!(read[0].name.as_deref(), Some("Bracket"));
    assert_eq!(read[0].ordinal, 3);
}

#[test]
fn an_owner_whose_bodies_state_no_creator_is_no_second_design_owner() {
    let absorbing = absorbing_record(0x96, (7, 9), &[5, 6, 7], &GROUPS);
    assert_eq!(
        records(&part_owner_bodies(1, &[absorbing])),
        Some(Vec::new())
    );
}

#[test]
fn a_record_states_its_own_name_or_the_default_name_with_its_ordinal() {
    let owned = |kind, name: Option<&str>| OwnedBody {
        kind,
        style: 0,
        name: name.map(str::to_owned),
        ordinal: 12,
    };
    assert!(owned(1, None).states_name("Design Body_12"));
    assert!(owned(2, None).states_name("Curve Body_12"));
    assert!(owned(1, Some("Bracket")).states_name("Bracket"));
    for name in [
        "Design Body_1",
        "Design Body_+12",
        "Curve Body_12",
        "Bracket",
    ] {
        assert!(!owned(1, None).states_name(name));
    }
    assert!(!owned(1, Some("Bracket")).states_name("Design Body_12"));
}

#[test]
fn a_part_copy_text_creator_must_name_a_listed_decimal_identifier() {
    for (text, features, creator) in [
        ("10+1", vec![10, 11], Some(10)),
        ("10+2", vec![10], Some(10)),
        ("10+1", vec![11], None),
        ("12+1", vec![10], None),
        ("10", vec![10], None),
        ("+10+1", vec![10], None),
        ("10++1", vec![10], None),
        ("10+", vec![10], None),
        ("10+-1", vec![10], None),
        (" 10+1", vec![10], None),
        ("4294967296+1", vec![10], None),
        ("10+4294967296", vec![10], None),
    ] {
        let read = super::records(&part_owner_bodies(
            1,
            &[
                part_copy_body_record(30, text, &features),
                body_record(1, 0x0c, 20, &[20], ""),
            ],
        ))
        .unwrap();
        assert_eq!(read[0].creator, creator, "{text}");
        assert_eq!(read[0].body_id, 30);
        assert_eq!(read[0].features, features.into_iter().collect());
        assert!(read[0].copied);
        assert_eq!(read[0].ordinal, 1);
        assert_eq!(read[1].creator, Some(20));
    }
}

#[test]
fn a_part_copy_text_creator_keeps_names_and_long_forms() {
    let mut record = part_copy_body_record(30, "10+1", &[10]);
    record[4..8].copy_from_slice(&0x8000_000d_u32.to_le_bytes());
    record.splice(8..8, [0_u8; 8]);
    record.truncate(record.len() - 4);
    words(&mut record, &[4]);
    for unit in "Copy".encode_utf16() {
        record.extend(unit.to_le_bytes());
    }
    words(&mut record, &[3]);
    let read = super::records(&part_owner_bodies(
        1,
        &[record, body_record(1, 0x0c, 20, &[20], "")],
    ))
    .unwrap();
    assert_eq!(read[0].creator, Some(10));
    assert_eq!(read[0].name.as_deref(), Some("Copy"));
    assert_eq!(read[0].ordinal, 3);
    assert_eq!(read[1].creator, Some(20));
}

#[test]
fn a_numeric_part_copy_creator_uses_the_existing_record_fields() {
    let mut record = body_record(1, 0x0c, 10, &[10, 11], "");
    record[3] = 0x9c;
    let at = record.len() - 4;
    record.splice(at..at, [6_u32.to_le_bytes().as_slice(), b"Source"].concat());
    let read = super::records(&part_owner_bodies(1, &[record])).unwrap();
    assert_eq!(read[0].creator, Some(10));
    assert_eq!(read[0].features, [10, 11].into());
    assert_eq!(read[0].body_id, 1);
    assert_eq!(read[0].ordinal, 1);
}

#[test]
fn a_part_copy_record_with_truncated_text_or_lists_does_not_read() {
    let record = part_copy_body_record(30, "10+1", &[10]);
    for end in 0..record.len() {
        assert_eq!(
            super::records(&part_owner_bodies(1, &[record[..end].to_vec()])),
            None
        );
    }
    let mut record = record;
    let creator_count = 8 + crate::layout::part_owner_body_tail::FEATURE;
    record[creator_count..creator_count + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(super::records(&part_owner_bodies(1, &[record])), None);
}

#[test]
fn a_text_creator_in_a_construction_record_stays_unstated() {
    let mut record = part_copy_body_record(30, "10+1", &[10]);
    record[2] = 2;
    let read = super::records(&part_owner_bodies(1, &[record])).unwrap();
    assert_eq!(read[0].creator, None);
    assert_eq!(read[0].features, [10].into());
}
