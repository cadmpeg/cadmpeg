// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::serde_erase::json;

use super::exact_legacy_mirror_scope_count;
use super::{compact_feature_reference, mirror_combine};
use crate::records::decal::DesignRecordHeader;
use crate::records::feature::mirror::MIRROR_SETTINGS_TYPE;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::identity::Located;
use crate::test_support::lp_utf16;

fn indexed_header(bytes: &mut Vec<u8>, class_tag: [u8; 3], record_index: u32) -> usize {
    let start = bytes.len();
    crate::test_support::indexed_header(bytes, class_tag, record_index);
    start
}

fn compact_reference_fixture() -> (Vec<u8>, DesignRecordHeader, usize, u32) {
    let record_index = 40;
    let reference = 17_u32;
    let mut bytes = Vec::new();
    let start = indexed_header(&mut bytes, *b"320", record_index);
    bytes.extend_from_slice(&[0; 10]);
    bytes.push(1);
    bytes.extend_from_slice(&(record_index + 3).to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    lp_utf16(&mut bytes, "dfa12ed5-41e3-47c2-947d-286843e235df");
    lp_utf16(&mut bytes, "15afb570-2968-417f-8485-96c81b2d332f");
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    indexed_header(&mut bytes, *b"259", record_index);
    indexed_header(&mut bytes, *b"306", record_index + 1);
    indexed_header(&mut bytes, *b"291", record_index + 2);
    let identity = indexed_header(&mut bytes, *b"428", record_index + 3);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&reference.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    indexed_header(&mut bytes, *b"457", record_index + 4);
    let header = DesignRecordHeader {
        id: String::new(),
        record_index,
        class_tag: crate::records::references::DesignClassTag::try_from("320".to_owned()).unwrap(),
        byte_offset: u64_from_index(start),
    };

    (bytes, header, identity, reference)
}

#[test]
fn compact_mirror_reference_uses_the_identity_record_lane() {
    let (mut bytes, header, identity, reference) = compact_reference_fixture();
    assert_eq!(
        compact_feature_reference(&bytes, &header),
        Some((reference, u64_from_index(identity + 21)))
    );
    bytes[identity + 20] = 1;
    assert_eq!(compact_feature_reference(&bytes, &header), None);
}

#[test]
fn class_441_mirror_scope_decodes_the_inline_count_owner() {
    let scope_record_index: u32 = 65;
    let count_record_index: u32 = 80;
    let mut bytes = vec![0; 99];
    bytes[0..4].copy_from_slice(&3_u32.to_le_bytes());
    bytes[4..7].copy_from_slice(b"426");
    bytes[7..11].copy_from_slice(&count_record_index.to_le_bytes());
    bytes[19] = 1;
    bytes[20..24].copy_from_slice(&1_u32.to_le_bytes());
    bytes[24] = 1;
    bytes[25..29].copy_from_slice(&scope_record_index.to_le_bytes());
    bytes[35..39].copy_from_slice(&0_u32.to_le_bytes());
    bytes[40..44].copy_from_slice(&2_u32.to_le_bytes());
    bytes[44] = 1;
    bytes[45..49].copy_from_slice(&(count_record_index + 2).to_le_bytes());
    bytes[55..59].copy_from_slice(&1_u32.to_le_bytes());
    bytes[63] = 1;
    bytes[64..68].copy_from_slice(&scope_record_index.to_le_bytes());
    bytes[76] = 1;
    bytes[77..81].copy_from_slice(&(count_record_index + 1).to_le_bytes());
    bytes[88] = 1;
    bytes[89..93].copy_from_slice(&scope_record_index.to_le_bytes());
    indexed_header(&mut bytes, *b"267", count_record_index);

    let mut scope = DesignParameterScope::empty(
        "scope",
        crate::records::feature::scope::DesignFeatureKind::Mirror,
        scope_record_index,
    );
    scope.class_tag =
        crate::records::references::DesignClassTag::try_from("441".to_owned()).unwrap();
    scope.paired_class_tag =
        crate::records::references::DesignClassTag::try_from("267".to_owned()).unwrap();
    scope
        .try_edit(|draft| {
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(vec![
                1,
                2,
                3,
                count_record_index,
            ]);
            draft.layout_fixture_frame();
        })
        .unwrap();
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);

    assert_eq!(
        exact_legacy_mirror_scope_count(&bytes, &records, &scope),
        Some((count_record_index, 40))
    );
}

#[test]
fn mirror_unique_match_preserves_zero_one_and_many() {
    assert!(matches!(
        super::unique_match(std::iter::empty::<u32>()),
        super::UniqueMatch::Zero
    ));
    assert!(matches!(
        super::unique_match([7].into_iter()),
        super::UniqueMatch::One(7)
    ));
    assert!(matches!(
        super::unique_match([7, 8].into_iter()),
        super::UniqueMatch::Many
    ));
}

#[test]
fn a_mirror_without_a_body_or_face_group_takes_its_ordinal_one_role_0x10_group_as_seed() {
    let group = |record_index: u32, ordinal: u32, role: u64, members: &[u32]| {
        json::from_value::<crate::records::topology::construction::DesignConstructionOperandGroup>(
            cadmpeg_core::json!({
                "id": format!("f3d:Design/BulkStream.dat:group#{record_index}"),
                "scope_record_index": 10, "scope_reference_ordinal": ordinal,
                "record_index": record_index, "byte_offset": 0, "class_tag": "282",
                "members": members, "member_offsets": vec![0; members.len()],
                "frame": {"member_count_offset": 0, "opaque_index": 1,
                    "opaque_index_offset": 18, "opaque_scalar": 0.0,
                    "opaque_scalar_offset": 22, "variant": false},
                "role": role, "role_offset": 0,
                "paired_class_tag": "261", "paired_byte_offset": 0
            }),
        )
        .expect("construction group")
    };
    let faces = 0x4_u64 << 32;
    let selection_run = 0x10_u64 << 32;
    let seed =
        |groups: &[crate::records::topology::construction::DesignConstructionOperandGroup]| {
            match super::mirror_seed_group(
                &crate::records::feature::scope::DesignFeatureKind::Mirror,
                &groups.iter().collect::<Vec<_>>(),
            ) {
                super::UniqueMatch::Zero => None,
                super::UniqueMatch::One(group) => Some(group.record_index),
                super::UniqueMatch::Many => Some(u32::MAX),
            }
        };
    assert_eq!(seed(&[group(20, 1, selection_run, &[21])]), Some(20));
    assert_eq!(
        seed(&[group(30, 0, faces, &[]), group(20, 1, selection_run, &[21])]),
        Some(20)
    );
    assert_eq!(
        seed(&[
            group(30, 0, faces, &[31]),
            group(20, 1, selection_run, &[21])
        ]),
        Some(30)
    );
    assert_eq!(seed(&[group(20, 0, selection_run, &[21])]), None);
}

const SETTINGS_RECORD: u32 = 45;
const STITCH_OWNER: u32 = 46;
const PLANE_GROUP: u32 = 30;

fn marked(bytes: &mut Vec<u8>, record: u32) {
    bytes.push(1);
    bytes.extend_from_slice(&record.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
}

/// A Mirror scope prefix in its expanded or compact form and its settings
/// record.
fn mirror_with_settings(expanded: bool, combine: u8, plane_group: u32) -> (Vec<u8>, usize) {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"300", 10);
    bytes.extend_from_slice(&[0; 9]);
    if expanded {
        bytes.extend_from_slice(&1_u32.to_le_bytes());
    }
    bytes.push(0);
    marked(&mut bytes, SETTINGS_RECORD);
    bytes.extend_from_slice(&[0; 8]);
    let settings = indexed_header(&mut bytes, *b"301", SETTINGS_RECORD);
    bytes.extend_from_slice(&[0; 10]);
    bytes.push(combine);
    marked(&mut bytes, STITCH_OWNER);
    marked(&mut bytes, plane_group);
    bytes.extend_from_slice(&[0; 8]);
    (bytes, settings)
}

fn combine(bytes: &[u8], settings_type: (&str, u32)) -> Option<Located<bool>> {
    let construction = json::from_value(cadmpeg_core::json!({
        "count": 2, "count_record_index": 47, "count_offset": 0,
        "stitch_tolerance": 0.001, "stitch_tolerance_record_index": STITCH_OWNER,
        "stitch_tolerance_offset": 0,
        "seed_group_record_index": 20, "plane_group_record_index": PLANE_GROUP
    }))
    .unwrap();
    let scope = DesignParameterScope::empty(
        "scope",
        crate::records::feature::scope::DesignScopePayload::Mirror(Some(construction)),
        10,
    );
    let records = crate::design::test_support::indexed_record_offsets_for_test(bytes);
    let types = crate::design::decode::meta::StreamTypes::from_iter([(
        u64::from(SETTINGS_RECORD),
        settings_type,
    )]);
    mirror_combine(bytes, &records, &scope, &types)
}

#[test]
fn the_settings_record_of_a_mirror_states_its_combine_setting() {
    for expanded in [false, true] {
        for flag in [0, 1] {
            let (bytes, settings) = mirror_with_settings(expanded, flag, PLANE_GROUP);
            assert_eq!(
                combine(&bytes, MIRROR_SETTINGS_TYPE),
                Some(Located {
                    value: flag == 1,
                    offset: u64_from_index(settings + 21),
                })
            );
        }
    }
}

#[test]
fn a_settings_record_that_disagrees_with_its_mirror_states_no_combine_setting() {
    let (bytes, _) = mirror_with_settings(false, 1, PLANE_GROUP);
    assert_eq!(combine(&bytes, (MIRROR_SETTINGS_TYPE.0, 0)), None);
    let (bytes, _) = mirror_with_settings(false, 1, PLANE_GROUP + 1);
    assert_eq!(combine(&bytes, MIRROR_SETTINGS_TYPE), None);
    let (bytes, _) = mirror_with_settings(false, 2, PLANE_GROUP);
    assert_eq!(combine(&bytes, MIRROR_SETTINGS_TYPE), None);
}

/// A plane selection whose identity record holds no identity, and the frame
/// record that its reference names.
fn selection_with_frame(marker: u8, second_axis: [f64; 3]) -> (Vec<u8>, DesignRecordHeader, usize) {
    const FRAME: u32 = 90;
    let (mut bytes, header, ..) = compact_reference_fixture();
    let paired = bytes.windows(7).position(|at| at == b"\x03\0\0\x00259");
    bytes.truncate(paired.unwrap());
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    marked(&mut bytes, FRAME);
    bytes.extend_from_slice(&[0; 8]);
    indexed_header(&mut bytes, *b"259", header.record_index);
    let frame = indexed_header(&mut bytes, *b"260", FRAME);
    bytes.extend_from_slice(&[0; 11]);
    for vector in [[1.5, -2.0, 0.25], [0.0, 1.0, 0.0], second_axis] {
        for value in vector {
            bytes.extend_from_slice(&f64::to_le_bytes(value));
        }
    }
    bytes.push(marker);
    marked(&mut bytes, FRAME + 1);
    indexed_header(&mut bytes, *b"261", FRAME + 1);
    (bytes, header, frame)
}

#[test]
fn a_plane_selection_names_the_record_of_its_frame() {
    use crate::design::decode::operands::entity_selections::selection_plane_frame;
    use crate::records::feature::mirror::PLANE_FRAME_TYPE;
    use cadmpeg_ir::math::{Point3, Vector3};
    let read = |(bytes, header, _): &(Vec<u8>, DesignRecordHeader, usize), version: u32| {
        let records = crate::design::test_support::indexed_record_offsets_for_test(bytes);
        let types = crate::design::decode::meta::StreamTypes::from_iter([(
            90,
            (PLANE_FRAME_TYPE.0, version),
        )]);
        selection_plane_frame(bytes, &records, header, &types)
    };
    let stored = selection_with_frame(1, [0.0, 0.0, 1.0]);
    let frame = read(&stored, PLANE_FRAME_TYPE.1).expect("plane frame");
    assert_eq!(frame.record_index, 90);
    assert_eq!(frame.origin_offset, u64_from_index(stored.2 + 22));
    assert_eq!(frame.origin.get(), Point3::new(1.5, -2.0, 0.25));
    assert_eq!(
        frame.normal().map(Vector3::from),
        Some(Vector3::new(1.0, 0.0, 0.0))
    );
    assert_eq!(read(&stored, PLANE_FRAME_TYPE.1 + 1), None);
    let axes = selection_with_frame(1, [0.0, 0.6, 0.8]);
    assert_eq!(read(&axes, PLANE_FRAME_TYPE.1), None);
    let marker = selection_with_frame(0, [0.0, 0.0, 1.0]);
    assert_eq!(read(&marker, PLANE_FRAME_TYPE.1), None);
}
