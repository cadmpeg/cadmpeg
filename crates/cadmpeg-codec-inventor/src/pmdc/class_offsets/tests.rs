// SPDX-License-Identifier: Apache-2.0
use super::{layout_type_ids, retained_ranges, stores_class_offsets, type_id};

const EXTENT: &str = "297d6392d1113cb9000831bd0663dc09";
const FEATURE: &str = "914d8790d011f8d10008cabc0663dc09";

fn strip(payload: &[u8], ranges: &[(usize, usize)]) -> Vec<u8> {
    ranges
        .iter()
        .flat_map(|&(start, end)| payload[start..end].iter().copied())
        .collect()
}

/// A version-15 enumeration record: 22-byte content header, `type_value:i16`,
/// and `value:u16`.
fn enumeration_v15() -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&0x0123_u16.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&0x0002_0200_u32.to_le_bytes());
    bytes.extend_from_slice(&0x8000_0003_u32.to_le_bytes());
    bytes.extend_from_slice(&0x55_u32.to_le_bytes());
    bytes.extend_from_slice(&11_i16.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes
}

/// The same record with its class-offset words at 6, 18, 30, 34, 38, and 46.
fn enumeration_marked() -> Vec<u8> {
    let plain = enumeration_v15();
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&plain[0..6]);
    bytes.extend_from_slice(&6_u32.to_le_bytes());
    bytes.extend_from_slice(&plain[6..14]);
    bytes.extend_from_slice(&18_u32.to_le_bytes());
    bytes.extend_from_slice(&plain[14..22]);
    for word in [30_u32, 34, 38] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes.extend_from_slice(&plain[22..26]);
    bytes.extend_from_slice(&46_u32.to_le_bytes());
    bytes
}

#[test]
fn the_layout_table_identifiers_round_trip() {
    let ids = layout_type_ids();
    assert!(ids.iter().any(|id| id == EXTENT));
    assert!(ids.iter().any(|id| id == FEATURE));
    for id in &ids {
        assert_eq!(id.len(), 32);
        assert!(id.bytes().all(|digit| digit.is_ascii_hexdigit()));
    }
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), ids.len());
}

#[test]
fn only_segment_majors_10_and_13_store_class_offsets() {
    assert!(stores_class_offsets(10));
    assert!(stores_class_offsets(13));
    for version in [9, 11, 12, 14, 15, 16, 31] {
        assert!(!stores_class_offsets(version));
    }
}

#[test]
fn removing_the_words_yields_the_version_15_enumeration() {
    let marked = enumeration_marked();
    assert_eq!(marked.len(), 50);
    for version in [10, 13] {
        let ranges = retained_ranges(type_id(EXTENT), version, &marked).expect("layout");
        assert_eq!(strip(&marked, &ranges), enumeration_v15());
    }
}

#[test]
fn a_position_without_its_own_offset_keeps_the_stored_bytes() {
    let mut marked = enumeration_marked();
    marked[30..34].copy_from_slice(&31_u32.to_le_bytes());
    assert!(retained_ranges(type_id(EXTENT), 13, &marked).is_none());
}

#[test]
fn other_versions_and_unlisted_types_keep_the_stored_bytes() {
    let marked = enumeration_marked();
    assert!(retained_ranges(type_id(EXTENT), 16, &marked).is_none());
    assert!(retained_ranges(type_id(EXTENT), 15, &marked).is_none());
    assert!(retained_ranges(type_id("00000000000000000000000000000000"), 13, &marked).is_none());
}

#[test]
fn a_feature_record_drops_the_word_before_its_final_value() {
    // Version-15 feature body: state, outline value, a two-reference type-2
    // list, and the final u32.
    let mut body = Vec::new();
    body.extend_from_slice(&40_i32.to_le_bytes());
    body.extend_from_slice(&0_u32.to_le_bytes());
    body.extend_from_slice(&2_u16.to_le_bytes());
    body.extend_from_slice(&0x3000_u16.to_le_bytes());
    body.extend_from_slice(&2_u32.to_le_bytes());
    body.extend_from_slice(&2_u32.to_le_bytes());
    body.extend_from_slice(&0_u32.to_le_bytes());
    body.extend_from_slice(&0x8000_0010_u32.to_le_bytes());
    body.extend_from_slice(&0x8000_0011_u32.to_le_bytes());
    let header = &enumeration_v15()[..22];
    let mut plain = header.to_vec();
    plain.extend_from_slice(&body);
    plain.extend_from_slice(&0_u32.to_le_bytes());

    let mut marked = Vec::new();
    marked.extend_from_slice(&header[0..6]);
    marked.extend_from_slice(&6_u32.to_le_bytes());
    marked.extend_from_slice(&header[6..14]);
    marked.extend_from_slice(&18_u32.to_le_bytes());
    marked.extend_from_slice(&header[14..22]);
    marked.extend_from_slice(&30_u32.to_le_bytes());
    marked.extend_from_slice(&body[0..4]);
    marked.extend_from_slice(&38_u32.to_le_bytes());
    marked.extend_from_slice(&42_u32.to_le_bytes());
    marked.extend_from_slice(&body[4..]);
    let word = u32::try_from(marked.len()).expect("small");
    marked.extend_from_slice(&word.to_le_bytes());
    marked.extend_from_slice(&0_u32.to_le_bytes());

    let ranges = retained_ranges(type_id(FEATURE), 10, &marked).expect("layout");
    assert_eq!(strip(&marked, &ranges), plain);
}
