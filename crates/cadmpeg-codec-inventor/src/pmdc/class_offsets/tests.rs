// SPDX-License-Identifier: Apache-2.0
use super::{layout_type_ids, retained_ranges, type_id};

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
    let rows = layout_type_ids();
    assert!(rows.iter().any(|(id, _)| id == EXTENT));
    assert!(rows.iter().any(|(id, _)| id == FEATURE));
    for (id, _) in &rows {
        assert_eq!(id.len(), 32);
        assert!(id.bytes().all(|digit| digit.is_ascii_hexdigit()));
    }
    // One row at most for each type and segment major version.
    let mut pairs = rows
        .iter()
        .flat_map(|(id, versions)| versions.iter().map(move |version| (id.clone(), *version)))
        .collect::<Vec<_>>();
    let count = pairs.len();
    pairs.sort();
    pairs.dedup();
    assert_eq!(pairs.len(), count);
}

#[test]
fn a_position_without_its_own_offset_keeps_the_stored_bytes() {
    let mut marked = enumeration_marked();
    marked[30..34].copy_from_slice(&31_u32.to_le_bytes());
    assert!(retained_ranges(type_id(EXTENT), 13, &marked).is_none());
}

/// Inserts a class-offset word at each of `positions`, given in the marked
/// record, into `plain`.
fn mark(plain: &[u8], positions: &[usize]) -> Vec<u8> {
    let mut marked = Vec::new();
    let mut source = plain.iter().copied();
    for &position in positions {
        while marked.len() < position {
            marked.push(source.next().expect("plain byte before a word"));
        }
        marked.extend_from_slice(&u32::try_from(position).expect("small").to_le_bytes());
    }
    marked.extend(source);
    marked
}

/// A segment-major-10 planar sketch with its class-offset words: the count
/// value is a u16.
#[test]
fn a_segment_major_10_sketch_without_its_words_stores_a_u16_count_value() {
    let mut plain = enumeration_v15()[..22].to_vec();
    plain.extend_from_slice(&0_i32.to_le_bytes());
    plain.extend_from_slice(&12_u16.to_le_bytes());
    plain.extend_from_slice(&8_u16.to_le_bytes());
    plain.extend_from_slice(&0x3000_u16.to_le_bytes());
    plain.extend_from_slice(&2_u32.to_le_bytes());
    plain.extend_from_slice(&0_u32.to_le_bytes());
    for value in [0x8000_0042_u32, 0x8000_0043, 0x8000_0015, 0x8000_0017, 0, 7] {
        plain.extend_from_slice(&value.to_le_bytes());
    }
    let before_transform = plain.len() - 16 + 4 * 6;
    let marked = mark(&plain, &[6, 18, 30, 38, 42, 46, before_transform]);
    let ranges =
        retained_ranges(type_id("114d8790d011f8d10008cabc0663dc09"), 10, &marked).expect("layout");
    let stripped = strip(&marked, &ranges);
    assert_eq!(stripped, plain);
    crate::test_support::test_fixtures::parse(&stripped, |_, view| {
        let sketch = crate::sketch::parse_sketch(view, 10).expect("segment-major-10 sketch");
        assert_eq!(sketch.count_value, 12);
        assert_eq!(sketch.entities.references().len(), 2);
        assert_eq!(sketch.transform.index(), 0x15);
        assert_eq!(sketch.direction.index(), 0x17);
        assert!(sketch.auxiliary.is_none());
        // The version-13 layout reads a u32 count value and does not find the
        // entity-array marker.
        assert!(crate::sketch::parse_sketch(view, 13).is_err());
    });
}

#[test]
fn a_record_issue_of_a_class_offset_version_is_removed_and_counted() {
    use crate::rse::{RecordFrameState, RegistryJoin, SegmentBulkState, SegmentKind};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};

    // A profile selection with four bytes after its value byte.
    let payload = [0_u8; 31];
    for (version, removed) in [(13, 1), (16, 0)] {
        let bytes = crate::test_support::test_fixtures::primary_envelope_fixture();
        let arena = DecodeArena::new();
        let (ctx, source) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                .expect("envelope view");
        let mut container =
            crate::container::InventorContainer::open(&ctx, source).expect("framed envelope");
        let segment = &mut container.rse.segments[0];
        segment.kind = SegmentKind::PmDc;
        segment.registry = Some(RegistryJoin {
            version_major: version,
        });
        let SegmentBulkState::Framed(bulk) = &mut segment.bulk else {
            panic!("framed bulk fixture");
        };
        let RecordFrameState::Framed(table) = &mut bulk.records else {
            panic!("framed record fixture");
        };
        table.records[0].type_id = type_id("3b2477a4d1118f96000826bd0663dc09");
        table.records[0].payload = View::over_retained(&payload);
        let mut inventory = crate::test_support::features(&ctx, &container.rse).expect("inventory");
        assert_eq!(inventory.issues.len(), 1, "version {version}");
        assert_eq!(
            super::take_derived_issues(&container.rse, &mut inventory.issues),
            removed,
            "version {version}"
        );
        assert_eq!(inventory.issues.len(), 1 - removed, "version {version}");
    }
}
