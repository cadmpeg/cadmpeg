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
fn only_segment_majors_10_through_13_store_class_offsets() {
    assert!(stores_class_offsets(10));
    assert!(stores_class_offsets(11));
    assert!(stores_class_offsets(12));
    assert!(stores_class_offsets(13));
    for version in [9, 14, 15, 16, 31] {
        assert!(!stores_class_offsets(version));
    }
}

#[test]
fn removing_the_words_yields_the_version_15_enumeration() {
    let marked = enumeration_marked();
    assert_eq!(marked.len(), 50);
    for version in [10, 12, 13] {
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

#[test]
fn a_parameter_record_drops_the_word_after_its_name() {
    let mut plain = enumeration_v15()[..22].to_vec();
    plain.extend_from_slice(&3_u32.to_le_bytes());
    for unit in "abc".encode_utf16() {
        plain.extend_from_slice(&unit.to_le_bytes());
    }
    plain.extend_from_slice(&0x8000_0007_u32.to_le_bytes());
    plain.extend_from_slice(&0x8000_0008_u32.to_le_bytes());
    plain.extend_from_slice(&1.25_f64.to_le_bytes());
    plain.extend_from_slice(&1.25_f64.to_le_bytes());
    plain.extend_from_slice(&0_u16.to_le_bytes());
    plain.extend_from_slice(&(-1_i16).to_le_bytes());
    // The name ends 32 bytes before the end of the marked record.
    let after_name = 22 + 4 + 6 + 20;
    let marked = mark(&plain, &[6, 18, 30, 34, 38, after_name]);
    assert_eq!(marked.len() - after_name, 32);
    for version in [10, 12, 13] {
        let ranges = retained_ranges(
            type_id("264d8790d011f8d10008cabc0663dc09"),
            version,
            &marked,
        )
        .expect("layout");
        assert_eq!(strip(&marked, &ranges), plain);
    }
}

#[test]
fn expressions_drop_a_word_after_the_unit_and_after_each_operand() {
    let mut plain = Vec::new();
    plain.extend_from_slice(&0_u32.to_le_bytes());
    plain.extend_from_slice(&0x0055_u16.to_le_bytes());
    for value in [0x0173_u32, 0x0174, 0x0175] {
        plain.extend_from_slice(&value.to_le_bytes());
    }
    let marked = mark(&plain, &[6, 14, 22, 30]);
    let ranges = retained_ranges(type_id("097aa7f8d2118f09c0005a9a2378d04f"), 10, &marked)
        .expect("binary layout");
    assert_eq!(strip(&marked, &ranges), plain);
    assert!(retained_ranges(type_id("097aa7f8d2118f09c0005a9a2378d04f"), 13, &marked).is_none());

    let mut literal = plain[..10].to_vec();
    literal.extend_from_slice(&2.0_f64.to_le_bytes());
    literal.extend_from_slice(&0_u16.to_le_bytes());
    let marked = mark(&literal, &[6, 14]);
    for version in [10, 12, 13] {
        let ranges = retained_ranges(
            type_id("047aa7f8d2118f09c0005a9a2378d04f"),
            version,
            &marked,
        )
        .expect("literal layout");
        assert_eq!(strip(&marked, &ranges), literal);
    }
}

#[test]
fn a_direction_drops_the_word_before_its_vector() {
    let mut plain = enumeration_v15()[..22].to_vec();
    plain.extend_from_slice(&0_u32.to_le_bytes());
    plain.extend_from_slice(&0.0_f64.to_le_bytes());
    for value in [0.0_f64, 0.0, 1.0] {
        plain.extend_from_slice(&value.to_le_bytes());
    }
    let marked = mark(&plain, &[6, 18, 30, 34, 38, 46, 58]);
    assert_eq!(marked.len() - 58, 28);
    let ranges =
        retained_ranges(type_id("40df52ced011d0d20008ccbc0663dc09"), 13, &marked).expect("layout");
    assert_eq!(strip(&marked, &ranges), plain);
}

/// A version-15 planar sketch: content header, `state`, `count_value`, a
/// type-8 array of `members`, transform and direction references, and two
/// u32 values.
fn sketch_v15(members: &[u32]) -> Vec<u8> {
    let mut plain = enumeration_v15()[..22].to_vec();
    plain.extend_from_slice(&2_i32.to_le_bytes());
    plain.extend_from_slice(&7_u32.to_le_bytes());
    plain.extend_from_slice(&8_u16.to_le_bytes());
    plain.extend_from_slice(&0x3000_u16.to_le_bytes());
    plain.extend_from_slice(&u32::try_from(members.len()).expect("small").to_le_bytes());
    plain.extend_from_slice(&0_u32.to_le_bytes());
    for member in members {
        plain.extend_from_slice(&member.to_le_bytes());
    }
    for value in [0x8000_0021_u32, 0x8000_0022, 0, 0x1234] {
        plain.extend_from_slice(&value.to_le_bytes());
    }
    plain
}

#[test]
fn a_planar_sketch_drops_the_word_before_its_transform() {
    for members in [
        &[0x8000_0010_u32][..],
        &[0x8000_0010, 0x8000_0011, 0x8000_0012],
    ] {
        let plain = sketch_v15(members);
        let before_transform = plain.len() - 16 + 4 * 6;
        let marked = mark(&plain, &[6, 18, 30, 38, 42, 46, before_transform]);
        assert_eq!(marked.len() - before_transform, 20);
        for version in [10, 12, 13] {
            let ranges = retained_ranges(
                type_id("114d8790d011f8d10008cabc0663dc09"),
                version,
                &marked,
            )
            .expect("layout");
            assert_eq!(strip(&marked, &ranges), plain);
        }
    }
}

#[test]
fn a_line_drops_the_word_before_its_carrier() {
    // Planar-entity prefix and a two-member type-2 endpoint list.
    let mut plain = enumeration_v15()[..22].to_vec();
    plain.extend_from_slice(&0_u32.to_le_bytes());
    plain.extend_from_slice(&0x8000_0016_u32.to_le_bytes());
    plain.extend_from_slice(&2_u16.to_le_bytes());
    plain.extend_from_slice(&0x3000_u16.to_le_bytes());
    for value in [2_u32, 2, 0, 0x8000_001f, 0x8000_0020] {
        plain.extend_from_slice(&value.to_le_bytes());
    }
    let carrier = plain.len() + 7 * 4;
    for value in [0.0_f64, 0.0, 1.0, 0.0] {
        plain.extend_from_slice(&value.to_le_bytes());
    }
    let marked = mark(&plain, &[6, 18, 30, 34, 38, 46, 54, carrier]);
    assert_eq!(marked.len() - carrier, 36);
    let ranges =
        retained_ranges(type_id("3adf52ced011d0d20008ccbc0663dc09"), 10, &marked).expect("layout");
    assert_eq!(strip(&marked, &ranges), plain);
}

#[test]
fn a_profile_selection_drops_the_word_before_its_value() {
    let mut plain = enumeration_v15()[..22].to_vec();
    plain.extend_from_slice(&0x8000_00e3_u32.to_le_bytes());
    plain.push(0);
    let marked = mark(&plain, &[6, 18, 30, 34, 42, 47]);
    assert_eq!(marked.len(), 51);
    for version in [10, 12, 13] {
        let ranges = retained_ranges(
            type_id("3b2477a4d1118f96000826bd0663dc09"),
            version,
            &marked,
        )
        .expect("layout");
        assert_eq!(strip(&marked, &ranges), plain);
    }
}

#[test]
fn the_model_root_words_differ_between_versions_10_and_13() {
    // A segment-major-10 model root without its words: header, identifier,
    // empty name, empty member list, 11 values, four identifiers, five values,
    // segment name, scale, and terminal value.
    let mut plain = Vec::new();
    plain.extend_from_slice(&0_u32.to_le_bytes());
    plain.extend_from_slice(&2_u16.to_le_bytes());
    plain.extend_from_slice(&0x8000_0002_u32.to_le_bytes());
    plain.extend_from_slice(&0x40_u32.to_le_bytes());
    plain.extend_from_slice(&[0x11; 16]);
    plain.extend_from_slice(&0_u32.to_le_bytes());
    plain.extend_from_slice(&2_u16.to_le_bytes());
    plain.extend_from_slice(&0x3000_u16.to_le_bytes());
    plain.extend_from_slice(&0_u32.to_le_bytes());
    for _ in 0..11 {
        plain.extend_from_slice(&0_u32.to_le_bytes());
    }
    plain.extend_from_slice(&[0x21; 64]);
    for _ in 0..5 {
        plain.extend_from_slice(&0_u32.to_le_bytes());
    }
    let segment = "Seg".encode_utf16().collect::<Vec<_>>();
    plain.extend_from_slice(&3_u32.to_le_bytes());
    for unit in segment {
        plain.extend_from_slice(&unit.to_le_bytes());
    }
    plain.extend_from_slice(&1.0_f64.to_le_bytes());
    plain.extend_from_slice(&0_u32.to_le_bytes());
    let len = plain.len() + 6 * 4;
    let marked = mark(&plain, &[6, 18, len - 170, len - 162, len - 142, len - 50]);
    assert_eq!(marked.len(), len);
    let model_root = type_id("164d8790d011f8d10008cabc0663dc09");
    let ranges = retained_ranges(model_root, 10, &marked).expect("version-10 layout");
    assert_eq!(strip(&marked, &ranges), plain);
    assert!(retained_ranges(model_root, 13, &marked).is_none());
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
fn constraint_records_drop_their_words_and_keep_the_version_15_length() {
    // Header, `state`, group reference, parameter reference, and two
    // operand references of a coincident constraint.
    let mut plain = enumeration_v15()[..22].to_vec();
    for value in [u32::MAX, 0x8000_0005, 0, 0x8000_0007, 0x8000_0008] {
        plain.extend_from_slice(&value.to_le_bytes());
    }
    let marked = mark(&plain, &[6, 18, 30, 38, 46, 50]);
    assert_eq!(marked.len(), 66);
    for version in [10, 12, 13] {
        let ranges = retained_ranges(
            type_id("944d8790d011f8d10008cabc0663dc09"),
            version,
            &marked,
        )
        .expect("layout");
        assert_eq!(strip(&marked, &ranges), plain);
    }
    // A distance dimension adds a value, two references, and six f64 values;
    // one more word follows the second f64 value.
    let mut distance = plain[..34].to_vec();
    for value in [1_u32, 0x8000_0007, 0x8000_0008] {
        distance.extend_from_slice(&value.to_le_bytes());
    }
    for value in [0.5_f64, 1.5, 2.5, 3.5, 4.5, 5.5] {
        distance.extend_from_slice(&value.to_le_bytes());
    }
    let marked = mark(&distance, &[6, 18, 30, 38, 46, 50, 86]);
    assert_eq!(marked.len() - 86, 36);
    let ranges =
        retained_ranges(type_id("58850511d211e39560000cb38932edb0"), 13, &marked).expect("layout");
    assert_eq!(strip(&marked, &ranges), distance);
    // A fix constraint has a layout in segment major version 10 only.
    let mut fix = plain[..34].to_vec();
    fix.extend_from_slice(&0x8000_0007_u32.to_le_bytes());
    let marked = mark(&fix, &[6, 18, 30, 38, 46, 50]);
    let fix_type = type_id("b07b170fd11196e680006fb1e13554c7");
    assert!(retained_ranges(fix_type, 10, &marked).is_some());
    assert!(retained_ranges(fix_type, 13, &marked).is_none());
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
        let mut inventory = crate::feature::inventory(&ctx, &container.rse).expect("inventory");
        assert_eq!(inventory.issues.len(), 1, "version {version}");
        assert_eq!(
            super::take_derived_issues(&container.rse, &mut inventory.issues),
            removed,
            "version {version}"
        );
        assert_eq!(inventory.issues.len(), 1 - removed, "version {version}");
    }
}

#[test]
fn segment_major_10_dimensionless_and_unitless_base_units_drop_their_words() {
    // Base unit: header value, header id, magnitude, and factor.
    let mut plain = Vec::new();
    plain.extend_from_slice(&0_u32.to_le_bytes());
    plain.extend_from_slice(&0x0123_u16.to_le_bytes());
    plain.extend_from_slice(&1.0_f64.to_le_bytes());
    plain.extend_from_slice(&1.0_f64.to_le_bytes());
    let dimensionless = type_id("23009d5fd2118e09c0005a9a2378d04f");
    let marked = mark(&plain, &[6, 10, 30, 34]);
    assert_eq!(marked.len(), 38);
    let ranges = retained_ranges(dimensionless, 10, &marked).expect("dimensionless layout");
    assert_eq!(strip(&marked, &ranges), plain);
    assert!(retained_ranges(dimensionless, 13, &marked).is_none());

    let unitless = type_id("22009d5fd2118e09c0005a9a2378d04f");
    let marked = mark(&plain, &[6, 10, 30]);
    assert_eq!(marked.len(), 34);
    let ranges = retained_ranges(unitless, 10, &marked).expect("unitless layout");
    assert_eq!(strip(&marked, &ranges), plain);
    assert!(retained_ranges(unitless, 13, &marked).is_none());
}

#[test]
fn a_segment_major_10_split_boolean_drops_the_words_around_its_value() {
    let mut plain = enumeration_v15()[..22].to_vec();
    plain.push(1);
    let marked = mark(&plain, &[6, 18, 30, 34, 38, 43]);
    assert_eq!(marked.len(), 47);
    let split_boolean = type_id("9f8f2a40d21120e66000aaabc8433cb0");
    let ranges = retained_ranges(split_boolean, 10, &marked).expect("layout");
    assert_eq!(strip(&marked, &ranges), plain);
    assert!(retained_ranges(split_boolean, 13, &marked).is_none());
}

#[test]
fn a_fillet_edge_set_and_a_feature_dimension_drop_their_words_in_both_versions() {
    // Segment major version 10 stores three references, version 13 four.
    for (version, count) in [(10, 3), (13, 4)] {
        let mut plain = enumeration_v15()[..22].to_vec();
        for reference in 0..count {
            plain.extend_from_slice(&(0x8000_0040_u32 + reference).to_le_bytes());
        }
        let marked = mark(&plain, &[6, 18, 30, 34, 38]);
        let ranges = retained_ranges(
            type_id("1641d6aad211db2c00083eab1b14dc09"),
            version,
            &marked,
        )
        .expect("edge-set layout");
        assert_eq!(strip(&marked, &ranges), plain);
    }
    // Feature dimension: header value, header id, an empty type-2 list, the
    // annotation bytes, and the parameter reference.
    let mut plain = Vec::new();
    plain.extend_from_slice(&0_u32.to_le_bytes());
    plain.extend_from_slice(&0x0025_u16.to_le_bytes());
    plain.extend_from_slice(&0x3000_0002_u32.to_le_bytes());
    plain.extend_from_slice(&0_u32.to_le_bytes());
    plain.extend_from_slice(&[0, 0, 0, 0, 0]);
    plain.extend_from_slice(&0x8000_0043_u32.to_le_bytes());
    let marked = mark(&plain, &[6]);
    for version in [10, 12, 13] {
        let ranges = retained_ranges(
            type_id("b1377779d2116794a00049803603c8c9"),
            version,
            &marked,
        )
        .expect("dimension layout");
        assert_eq!(strip(&marked, &ranges), plain);
    }
}

#[test]
fn a_segment_major_12_model_root_drops_its_own_trailing_words() {
    const MODEL_ROOT: &str = "164d8790d011f8d10008cabc0663dc09";
    // A plain record of 200 bytes takes six words, so the marked record is
    // 224 bytes and the trailing words sit 170, 162, 142, and 54 bytes
    // before its end.
    let plain = vec![0xAA_u8; 200];
    let marked_len = plain.len() + 6 * 4;
    let mut positions = vec![6, 18];
    for distance in [170, 162, 142, 54] {
        positions.push(marked_len - distance);
    }
    positions.sort_unstable();
    let marked = mark(&plain, &positions);
    assert_eq!(marked.len(), marked_len);
    let ranges = retained_ranges(type_id(MODEL_ROOT), 12, &marked).expect("version-12 layout");
    assert_eq!(strip(&marked, &ranges), plain);
    // The version-10 and version-13 distances select other positions, whose
    // bytes are not words.
    assert!(retained_ranges(type_id(MODEL_ROOT), 10, &marked).is_none());
    assert!(retained_ranges(type_id(MODEL_ROOT), 13, &marked).is_none());
}
