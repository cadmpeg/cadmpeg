// SPDX-License-Identifier: Apache-2.0
use super::*;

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
