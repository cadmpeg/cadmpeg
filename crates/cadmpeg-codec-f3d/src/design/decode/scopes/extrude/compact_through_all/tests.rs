// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudeOperation, DesignExtrudeStart,
};

fn synthetic_frame() -> (Vec<u8>, Vec<u32>) {
    let references: Vec<u32> = (101..110).collect();
    let mut bytes = vec![0; frame::LEN];
    for (offset, value) in [
        (layout::PREFIX_CONSTANT, 1u32),
        (layout::OPERATION, 2),
        (layout::DIRECTION, 2),
        (layout::FIRST_SIDE_EXTENT, 4),
        (layout::SECOND_SIDE_EXTENT, 4),
        (frame::REFERENCE_COUNT, 9),
    ] {
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    bytes[layout::GEOMETRY_KIND] = 1;
    bytes[layout::PROFILE_NORMAL..layout::PROFILE_NORMAL + 8]
        .copy_from_slice(&1.0f64.to_le_bytes());
    for (offset, ordinal) in [
        (layout::TRAILING_REFERENCE, 8),
        (layout::SECOND_BODY_GROUP_REFERENCE, 5),
        (layout::FIRST_TAPER_REFERENCE, 4),
        (layout::SECOND_TAPER_REFERENCE, 7),
    ] {
        bytes[offset] = 1;
        bytes[offset + 1..offset + 5].copy_from_slice(&references[ordinal].to_le_bytes());
    }
    (bytes, references)
}

fn parse(bytes: &[u8], references: &[u32]) -> Option<DesignExtrudePrologue> {
    super::super::exact_extrude_prologue(
        bytes,
        0,
        frame::LEN,
        "323",
        "263",
        frame::REFERENCE_COUNT,
        references,
    )
}

#[test]
fn compact_through_all_admits_the_absent_body_slot() {
    let (bytes, references) = synthetic_frame();
    let prologue = parse(&bytes, &references).unwrap();
    assert_eq!(
        prologue.extent(),
        Some(DesignExtrudeExtent::TwoSidedThroughAll)
    );
    assert_eq!(prologue.operation(), DesignExtrudeOperation::Cut);
    assert_eq!(prologue.side_extent_discriminators(), Some([4, 4]));
    assert!(matches!(
        prologue,
        DesignExtrudePrologue::LegacyShifted {
            direction_face_extend_values: [2, 0],
            ..
        }
    ));
    assert_eq!(prologue.start(), DesignExtrudeStart::ProfilePlane);
    assert!(!prologue.direction_reversed());
    assert!(prologue.solid_operation());
}

#[test]
fn compact_through_all_rejects_other_fields_and_reference_bindings() {
    let (bytes, references) = synthetic_frame();
    for offset in [
        layout::PREFIX_CONSTANT,
        layout::OPERATION,
        layout::DIRECTION,
        layout::FACE_EXTEND,
        layout::DIRECTION_REVERSED,
        layout::GEOMETRY_KIND,
        layout::START_SUPPORT,
        layout::ZERO_RUN_9,
        layout::ZERO_RUN_3,
        layout::NORMAL_PADDING,
        layout::ABSENT_SLOTS,
        layout::ABSENT_FIRST_BODY_GROUP,
        layout::FIRST_SIDE_EXTENT,
        layout::SECOND_SIDE_EXTENT,
        layout::EXTENT_SEPARATOR,
        layout::SECOND_TAPER_PADDING,
        layout::FIRST_TAPER_REFERENCE + 1,
        layout::SECOND_TAPER_REFERENCE + 1,
    ] {
        let mut changed = bytes.clone();
        changed[offset] ^= 1;
        assert!(parse(&changed, &references).is_none(), "field {offset}");
    }
    for normal in [0.0f64, f64::NAN] {
        let mut changed = bytes.clone();
        changed[layout::PROFILE_NORMAL..layout::PROFILE_NORMAL + 8]
            .copy_from_slice(&normal.to_le_bytes());
        assert!(parse(&changed, &references).is_none());
    }
    assert!(!matches_frame(473, 262, 9));
    assert!(!matches_frame(474, 261, 9));
    assert!(!matches_frame(474, 262, 8));
}

#[test]
fn compact_through_all_frame_keeps_the_distance_admission_route() {
    let (mut bytes, references) = synthetic_frame();
    bytes[layout::DIRECTION..layout::DIRECTION + 4].copy_from_slice(&1u32.to_le_bytes());
    bytes[layout::FIRST_SIDE_EXTENT..layout::FIRST_SIDE_EXTENT + 4]
        .copy_from_slice(&1u32.to_le_bytes());
    assert_eq!(
        parse(&bytes, &references).unwrap().extent(),
        Some(DesignExtrudeExtent::OneSidedDistance)
    );
}

#[test]
fn compact_through_all_decodes_and_validates_localized_scope_names() {
    let (prefix, references) = synthetic_frame();
    let reference_table_at = frame::REFERENCE_COUNT + 4;
    let reference_table_len = references.len() * 11;
    let kind_at = reference_table_at + reference_table_len + 4;
    let english_tail_at = kind_at + 4 + 14;
    let tail_len = frame::LEN - english_tail_at;

    for (kind_name, type_guid) in [
        ("Extrusion", Some("DD405BC2-D673-44F0-8833-5CB2A1C186C7")),
        ("Extrudieren", Some("DD405BC2-D673-44F0-8833-5CB2A1C186C7")),
    ] {
        let mut localized = prefix[..reference_table_at].to_vec();
        localized[..4].copy_from_slice(&3u32.to_le_bytes());
        localized[4..7].copy_from_slice(b"323");
        localized[7..11].copy_from_slice(&100u32.to_le_bytes());
        for value in &references {
            localized.push(1);
            localized.extend_from_slice(&value.to_le_bytes());
            localized.extend_from_slice(&[0; 6]);
        }
        localized.extend_from_slice(&1u32.to_le_bytes());
        crate::test_support::lp_utf16(&mut localized, kind_name);
        localized.extend_from_slice(&1u32.to_le_bytes());
        localized.resize(localized.len() + tail_len - 4, 0);
        crate::test_support::indexed_header(&mut localized, *b"263", 100);

        let records = crate::design::test_support::indexed_record_offsets_for_test(&localized);
        let class = "323".to_owned().try_into().unwrap();
        let scope =
            crate::design::decode::scopes::parameter_scope::parse_parameter_scope_with_type_guid(
                &localized, &records, 100, &class, 0, type_guid,
            )
            .unwrap()
            .unwrap();
        assert_eq!(scope.source_kind.as_deref(), Some(kind_name));
        assert_eq!(
            scope.canonical_name_frame_length(),
            Some(u64_from_index(frame::LEN))
        );
        let prologue = scope.extrude_prologue().expect(kind_name);
        assert_eq!(
            prologue.extent(),
            Some(DesignExtrudeExtent::TwoSidedThroughAll)
        );
        assert!(matches_scope(&scope), "{kind_name}");
        assert!(valid_prologue(&scope, prologue), "{kind_name}");
    }
}
