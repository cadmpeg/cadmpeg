// SPDX-License-Identifier: Apache-2.0

use super::{
    companion, mirror, mirror_owner, owner, DesignPrimaryFrame, View, PRESENTATION, TYPE_GUID,
};
use cadmpeg_f3d_native::records::entity_header::{
    BaseTypeGuid, SegmentTypeData, DESIGN_MODULE_FUSION,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::identity::{Located, ReferenceRun};
use cadmpeg_f3d_native::records::references::DesignClassTag;
use std::collections::HashSet;

fn source_frame() -> Vec<u8> {
    let mut bytes = vec![0; 562];
    for at in [19, 24, 39, 54, 59, 74, 85] {
        bytes[at] = 1;
    }
    bytes[20..24].copy_from_slice(&2u32.to_le_bytes());
    bytes[70..74].copy_from_slice(&1u32.to_le_bytes());
    for (at, value) in [(25, 31u64), (40, 41), (60, 51), (75, 61), (86, 41)] {
        bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
    bytes
}

#[test]
fn source_pair_preserves_wide_body_references_and_checks_location_arithmetic() {
    let mut bytes = source_frame();
    bytes[75..83].copy_from_slice(&u64::MAX.to_le_bytes());
    assert_eq!(
        super::derived_base_source(&bytes, 0)
            .unwrap()
            .source_body
            .value,
        u64::MAX
    );
    assert!(super::derived_base_source(&bytes, usize::MAX).is_none());
    let mut source = super::derived_base_source(&bytes, 1000).unwrap();
    source.source_body.offset += 1;
    assert!(!source.frame_holds(1000, 1444));
}

#[test]
fn a_zero_body_marker_takes_the_place_of_the_body_run() {
    let mut bytes = vec![0; 80];
    bytes[7] = 60;
    bytes[20] = 1;
    assert!(super::states_no_body(&bytes));
    for (at, value) in [(12, 1), (19, 1), (20, 2), (22, 1)] {
        let mut other = bytes.clone();
        other[at] = value;
        assert!(!super::states_no_body(&other), "{at}");
    }
    assert!(!super::states_no_body(&bytes[..24]));
    assert!(!super::states_no_body(&source_frame()));
}

#[test]
fn a_frame_without_a_body_names_its_owner_after_the_zero_count() {
    const START: usize = 7;
    const OWNER_MARKER: usize = START + 25;
    // The reference near the frame end names the record after the scope.
    let mut bytes = vec![0; START + 323];
    bytes[START + 20] = 1;
    for (at, record) in [(OWNER_MARKER, 40_u64), (START + 311, 61)] {
        bytes[at] = 1;
        bytes[at + 1..at + 9].copy_from_slice(&record.to_le_bytes());
    }
    let read = |bytes: &[u8]| {
        let frame = View::over_retained(bytes)
            .child(START, bytes.len())
            .unwrap();
        assert!(super::states_no_body(frame.window()));
        super::bodiless_owner(frame)
    };
    assert_eq!(
        read(&bytes),
        Some(Located {
            value: 40,
            offset: 33
        })
    );
    // No marker, a typed reference, no record, and an index above `u32`.
    for (at, value) in [(0, 0), (9, 36), (1, 0), (5, 1)] {
        let mut other = bytes.clone();
        other[OWNER_MARKER + at] = value;
        assert_eq!(read(&other), None, "{at}");
    }
    assert_eq!(read(&bytes[..OWNER_MARKER + 10]), None);
}

fn mixed_frame(bodies: &[(u64, bool)], typed_owner: bool) -> Vec<u8> {
    let mut bytes = vec![0; 19];
    bytes.push(1);
    let count = u32::try_from(bodies.len()).unwrap();
    bytes.extend_from_slice(&count.to_le_bytes());
    let reference = |bytes: &mut Vec<u8>, target: u64, typed: bool| {
        bytes.push(1);
        bytes.extend_from_slice(&target.to_le_bytes());
        if typed {
            bytes.extend_from_slice(&36_u32.to_le_bytes());
            bytes.extend_from_slice(super::MIRROR_COMPONENT.as_bytes());
        }
        bytes.extend_from_slice(&[0; 2]);
    };
    for (body, typed) in bodies {
        reference(&mut bytes, *body, *typed);
        bytes.extend_from_slice(&[0; 4]);
    }
    bytes.extend_from_slice(&[1, 0, 0, 0, 0]);
    reference(&mut bytes, 51, typed_owner);
    bytes
}

#[test]
fn a_body_run_reads_plain_and_typed_references_together() {
    let bodies = [(31, false), (32, true), (41, true), (42, false)];
    let run = super::derived_base_run(&mixed_frame(&bodies, false), 1000).unwrap();
    let located = |value, offset| Located { value, offset };
    assert_eq!(run.results, [located(41, 1095), located(42, 1150)]);
    assert_eq!(run.owner, located(51, 1170));
    let mut moved = run;
    moved.results[0].offset -= 40;
    assert!(!moved.frame_holds(1000, 1171));
}

#[test]
fn mirror_derived_base_owner_requires_registered_reciprocal_references() {
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#6",
        DesignFeatureKind::native("Derived Base Feature"),
        6,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(3);
            draft.previous_history_state_id = Some(2);
            draft.paired_byte_offset = 634;
            draft.frame_length = 634;
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();

    let type_row = |guid: &str, version| SegmentTypeData {
        byte_offset: 0,
        type_guid: guid.to_owned().try_into().unwrap(),
        type_guid_offset: 0,
        base_type_guid: BaseTypeGuid::Absent,
        version,
        version_offset: 0,
        module: DESIGN_MODULE_FUSION.into(),
        entities: ReferenceRun::unlocated(Vec::new()),
    };
    let scope_type = type_row(TYPE_GUID, 10);
    let companion_type = type_row(PRESENTATION, 1);
    let tag = DesignClassTag::try_from("256".to_owned()).unwrap();
    let frames = [
        DesignPrimaryFrame {
            entity_id: 6,
            class_tag: tag.clone(),
            start: 0,
            member_end: 634,
            end: 664,
            design_type: &scope_type,
        },
        DesignPrimaryFrame {
            entity_id: 7,
            class_tag: tag,
            start: 664,
            member_end: 779,
            end: 779,
            design_type: &companion_type,
        },
    ];
    let mut bytes = [0; 779];
    bytes[20..24].copy_from_slice(&2_u32.to_le_bytes());
    let mut body_rows = Vec::new();
    for target in [9, 10] {
        crate::test_support::push_marked_reference(&mut body_rows, target);
        body_rows.extend_from_slice(&[0; 4]);
    }
    bytes[24..54].copy_from_slice(&body_rows);
    let reference = |bytes: &mut [u8], at: usize, index: u64| {
        bytes[at] = 1;
        bytes[at + 1..at + 9].copy_from_slice(&index.to_le_bytes());
    };
    for (at, index) in [
        (owner::MARKER, 4),
        (mirror::COMPANION_REFERENCE, 7),
        (664 + companion::OWNER_REFERENCE, 4),
        (664 + companion::SCOPE_REFERENCE, 6),
        (664 + companion::REPEATED_SCOPE_REFERENCE, 6),
    ] {
        reference(&mut bytes, at, index);
    }
    let owners = HashSet::from([4]);
    let read = |bytes: &[u8], frames: &[DesignPrimaryFrame<'_>], owners: &HashSet<u64>| {
        mirror_owner(View::over_retained(bytes), &scope, frames, owners)
    };
    let binding = read(&bytes, &frames, &owners).unwrap();
    assert_eq!(binding.record_index.value, 4);
    assert_eq!(binding.record_index.offset, 60);
    assert_eq!(binding.repeat_offset, 695);
    let result = binding.result_body.unwrap();
    assert_eq!(result.value, 10);
    assert_eq!(result.offset, 40);
    let mut bound_scope = scope.clone();
    bound_scope.derived_base_owner = Some(binding);
    let wire = cadmpeg_f3d_native::native::parameter_scope_to_json_value(&bound_scope).unwrap();
    let decoded: DesignParameterScope =
        cadmpeg_f3d_native::native::parameter_scope_from_json_value(wire).unwrap();
    assert_eq!(decoded.derived_base_owner, Some(binding));
    let mut missing_result = bytes;
    missing_result[39] = 0;
    let owner_only = read(&missing_result, &frames, &owners).unwrap();
    assert_eq!(owner_only.record_index, binding.record_index);
    assert_eq!(owner_only.result_body, None);

    let mut wrong_type = frames.clone();
    wrong_type[1].design_type = &scope_type;
    assert!(read(&bytes, &wrong_type, &owners).is_none());
    assert!(read(&bytes, &frames, &HashSet::new()).is_none());
    assert!(read(&bytes[..778], &frames, &owners).is_none());
    for at in [
        owner::MARKER + 9,
        mirror::COMPANION_REFERENCE + 1,
        mirror::CLOSING_ZEROES,
        664 + companion::OWNER_REFERENCE + 1,
        664 + companion::SCOPE_REFERENCE + 1,
        664 + companion::REPEATED_SCOPE_REFERENCE + 1,
    ] {
        let mut malformed = bytes;
        malformed[at] ^= 1;
        assert!(read(&malformed, &frames, &owners).is_none(), "{at}");
    }
}
