// SPDX-License-Identifier: Apache-2.0

use super::{
    companion, derived_base_owner, mirror, mirror_owner, owner, DesignPrimaryFrame, View,
    PRESENTATION, TYPE_GUID,
};
use crate::records::entity_header::{BaseTypeGuid, SegmentTypeData, DESIGN_MODULE_FUSION};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::{Located, ReferenceRun};
use crate::records::references::DesignClassTag;
use cadmpeg_core::serde_erase::json;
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
fn source_pair_names_the_source_result_and_timeline_owner() {
    let source = super::derived_base_source(&source_frame(), 1000).unwrap();
    assert_eq!(source.parameter_body.value, 31);
    assert_eq!(source.result_body.value, 41);
    assert_eq!(source.owner_record.value, 51);
    assert_eq!(source.source_body.value, 61);
    assert_eq!(source.source_body.offset, 1075);
    assert_eq!(source.result_repeat_offset, 1086);
    assert!(source.frame_holds(1000, 1444));
    assert!(source.snapshot.is_none());
    assert!(super::derived_base_owner(&source_frame(), 1000).is_none());
}

#[test]
fn source_pair_requires_its_counts_local_references_and_repeated_result() {
    for at in [
        19, 20, 24, 33, 39, 48, 54, 55, 59, 68, 70, 74, 83, 85, 86, 94, 96,
    ] {
        let mut bytes = source_frame();
        bytes[at] ^= 3;
        assert!(super::derived_base_source(&bytes, 0).is_none(), "byte {at}");
    }
    assert!(super::derived_base_source(&source_frame()[..96], 0).is_none());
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

/// A mirror-derived frame with the body run `bodies` and the owner 51.
fn run_frame(bodies: &[u64], typed: bool) -> Vec<u8> {
    let bodies = bodies.iter().map(|body| (*body, typed)).collect::<Vec<_>>();
    mixed_frame(&bodies, typed)
}

/// As [`run_frame`], with the form of each body reference and of the owner
/// reference.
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
fn the_second_half_of_a_body_run_names_the_result_bodies() {
    let located = |value, offset| Located { value, offset };
    for (typed, element) in [(false, 15), (true, 55)] {
        let run = super::derived_base_run(&run_frame(&[31, 41], typed), 1000).unwrap();
        assert_eq!(run.results, [located(41, 1025 + element)]);
        assert_eq!(run.owner, located(51, 1030 + 2 * element));
        let run = super::derived_base_run(&run_frame(&[31, 32, 41, 42], typed), 1000).unwrap();
        assert_eq!(
            run.results,
            [
                located(41, 1025 + 2 * element),
                located(42, 1025 + 3 * element)
            ]
        );
        let owner = 1030 + 4 * element;
        assert_eq!(run.owner, located(51, owner));
        assert!(run.frame_holds(1000, owner + 1));
        assert!(!run.frame_holds(1000, owner));
        assert!(!run.frame_holds(1001, owner + 1));
        let mut moved = run;
        moved.results[1].offset += 1;
        assert!(!moved.frame_holds(1000, owner + 1));
    }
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
fn a_changing_scope_whose_frame_names_a_mirror_item_in_another_form_is_unread() {
    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#6",
        DesignFeatureKind::native("Derived Base Feature"),
        6,
    );
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(3);
            draft.previous_history_state_id = Some(2);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let mut marked = |bytes: &[u8], mirror: u64| {
        super::mark_run(&mut scope, bytes, 0, &HashSet::from([mirror]));
        (scope.derived_base_run.is_some(), scope.component_unread)
    };
    let bytes = run_frame(&[31, 41], false);
    let mut refused = bytes.clone();
    refused[20] = 3;
    assert_eq!(marked(&bytes, 51), (true, false));
    assert_eq!(marked(&refused, 51), (false, true));
    assert_eq!(marked(&refused, 52), (false, false));
}

#[test]
fn a_body_run_with_other_bytes_names_no_result_body() {
    let bytes = run_frame(&[31, 32, 41, 42], false);
    assert!(super::derived_base_run(&bytes, 0).is_some());
    for at in [11, 18, 19, 20, 24, 33, 35, 38, 39, 84, 85, 88, 89, 98] {
        let mut other = bytes.clone();
        other[at] ^= 3;
        assert!(super::derived_base_run(&other, 0).is_none(), "byte {at}");
    }
    assert!(super::derived_base_run(&bytes[..99], 0).is_none());
    assert!(super::derived_base_run(&run_frame(&[], false), 0).is_none());
    assert!(super::derived_base_run(&run_frame(&[31, 41, 42], false), 0).is_none());
}

/// A derived base frame of `len` bytes that names `owner` at offset 59 and
/// again twelve bytes before its end, with a zero last byte.
fn frame(len: usize, owner: u64) -> Vec<u8> {
    let mut frame = vec![0; len];
    for at in [59, len - 12] {
        frame[at] = 1;
        frame[at + 1..at + 9].copy_from_slice(&owner.to_le_bytes());
    }
    frame
}

#[test]
fn a_derived_base_frame_names_its_owner_twice() {
    let owner = derived_base_owner(&frame(405, 8269), 1000).expect("owner");
    assert_eq!(owner.record_index.value, 8269);
    assert_eq!(owner.record_index.offset, 1060);
    assert_eq!(owner.repeat_offset, 1393);
}

/// A derived base frame with the body references `bodies`, that names `owner`
/// after them and again twelve bytes before its end.
fn frame_with_bodies(bodies: &[u32], owner: u64) -> Vec<u8> {
    let mut frame = vec![0; 19];
    frame.push(1);
    frame.extend_from_slice(&u32::try_from(bodies.len()).unwrap().to_le_bytes());
    for body in bodies {
        crate::test_support::push_marked_reference(&mut frame, *body);
        frame.extend_from_slice(&[0; 4]);
    }
    frame.extend_from_slice(&[1, 0, 0, 0, 0]);
    // Two zero bytes end each reference.
    for zeroes in [2 + 200, 2 + 1] {
        frame.push(1);
        frame.extend_from_slice(&owner.to_le_bytes());
        frame.extend(std::iter::repeat_n(0, zeroes));
    }
    frame
}

#[test]
fn a_derived_base_frame_names_its_owner_after_the_references_of_every_body() {
    for (bodies, at) in [
        (&[31, 41][..], 59),
        (&[31, 32, 41, 42], 89),
        (&[31, 32, 33, 41, 42, 43], 119),
    ] {
        let bytes = frame_with_bodies(bodies, 8269);
        assert_eq!(bytes[at], 1);
        let owner = derived_base_owner(&bytes, 1000).expect("owner");
        assert_eq!(owner.record_index.value, 8269);
        assert_eq!(owner.record_index.offset, 1001 + u64::try_from(at).unwrap());
        let end = 1000 + u64::try_from(bytes.len()).unwrap();
        assert_eq!(owner.repeat_offset, end - 12);
        assert!(owner.frame_holds(1000, end));
        let mut between = owner;
        between.record_index.offset += 15;
        assert!(!between.frame_holds(1000, end));
    }
}

#[test]
fn a_derived_base_frame_with_a_malformed_body_run_names_no_owner() {
    let good = frame_with_bodies(&[31, 32, 41, 42], 8269);
    // The marker and the count of the run, the marker, the record and the
    // zeroes of its last reference, and the marker and the zeroes after it.
    for at in [19, 20, 69, 70, 78, 84, 85] {
        let mut bytes = good.clone();
        bytes[at] = if at == 70 { 0 } else { bytes[at] ^ 3 };
        assert_eq!(derived_base_owner(&bytes, 0), None, "byte {at}");
    }
    let odd = frame_with_bodies(&[31, 32, 33], 8269);
    assert_eq!(derived_base_owner(&odd, 0), None);
}

#[test]
fn a_derived_base_owner_needs_two_equal_well_formed_references() {
    let mut differs = frame(405, 8269);
    differs[394] = 2;
    let mut unmarked = frame(405, 8269);
    unmarked[59] = 0;
    unmarked[393] = 0;
    let mut trailing = frame(405, 8269);
    trailing[404] = 1;
    let mut unclosed = frame(405, 8269);
    unclosed[68] = 1;
    unclosed[402] = 1;
    for (frame, reason) in [
        (differs, "the repeated reference names another record"),
        (unmarked, "the references lack their marker"),
        (trailing, "the last byte is not zero"),
        (unclosed, "the references lack their two zero bytes"),
        (
            frame(405, u64::from(u32::MAX) + 1),
            "the owner exceeds a record index",
        ),
        (
            frame(75, 8269)[..70].to_vec(),
            "the repeat overlaps the first reference",
        ),
        (
            frame(405, 8269)[..65].to_vec(),
            "the frame ends inside the first reference",
        ),
    ] {
        assert_eq!(derived_base_owner(&frame, 0), None, "{reason}");
    }
}

#[test]
fn mirror_derived_base_owner_requires_registered_reciprocal_references() {
    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#6",
        DesignFeatureKind::native("Derived Base Feature"),
        6,
    );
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
    let wire = json::to_value(&bound_scope).unwrap();
    let decoded: DesignParameterScope = json::from_value(wire).unwrap();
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
