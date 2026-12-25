// SPDX-License-Identifier: Apache-2.0

use super::parse_construction_operand_group;
use crate::design::decode::operands::construction_groups::RecordFrame;

use crate::records::decal::DesignRecordHeader;

use crate::records::feature::extrude::DesignExtrudeExtent;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::extrude::DesignExtrudePrologue;
use crate::records::feature::extrude::DesignExtrudeStart;
use crate::records::feature::scope::DesignParameterScope;

use crate::records::topology::extrude_selection::DesignExtrudeFaceRole;
use crate::records::topology::extrude_selection::DesignExtrudeOperandRole;
use crate::records::topology::extrude_selection::DesignOperandRole;

#[test]
fn class_296_two_sided_to_faces_role_0x12_is_a_face_group_only_in_its_exact_scope() {
    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:scope#296536",
        crate::records::feature::scope::DesignFeatureKind::Extrude,
        296_536,
    );
    scope
        .try_edit(|draft| {
            draft.byte_offset = 1000;
            draft.reference_count_offset = draft.byte_offset + 9;
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.layout_fixture_frame();
        })
        .unwrap();
    scope.class_tag =
        crate::records::references::DesignClassTag::try_from("296".to_owned()).unwrap();
    scope.paired_class_tag =
        crate::records::references::DesignClassTag::try_from("261".to_owned()).unwrap();
    scope
        .try_edit(|draft| {
            draft.frame_length = 536;
            draft.reference_count_offset = 1291;
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(
                (0..13).map(|index| 296_500 + index).collect(),
            );
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    if let crate::records::feature::scope::DesignScopePayloadMut::Extrude(slot) =
        scope.payload_mut()
    {
        slot.get_or_insert_with(Default::default).extrude_prologue =
            Some(DesignExtrudePrologue::LegacyShifted {
                operation_prefix_marker_offset: None,
                operation: DesignExtrudeOperation::Join,
                operation_offset: 1026,
                direction_face_extend_values: [2, 2],
                side_extent_discriminators: [2, 0],
                side_extent_discriminator_offsets: [1115, 1287],
                extent: Some(DesignExtrudeExtent::TwoSidedToFaces),
                distance_tail: None,
                direction_face_extend_offsets: [1030, 1034],
                direction_reversed: false,
                direction_reversed_offset: 1038,
                solid_operation: true,
                solid_operation_offset: 1039,
                start: DesignExtrudeStart::ProfilePlane,
                start_offset: 1040,
            });
    }

    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"323");
    bytes.extend_from_slice(&296_501_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 2]);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&0x0000_0012_0000_0000u64.to_le_bytes());
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&91u32.to_le_bytes());
    bytes.extend_from_slice(&0.125f64.to_le_bytes());
    bytes.extend_from_slice(&91u32.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&296_503_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&[1, 1, 0]);
    bytes.push(1);
    bytes.extend_from_slice(&296_502_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.push(0);
    bytes.push(1);
    bytes.extend_from_slice(&scope.record_index.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"261");
    bytes.extend_from_slice(&296_501_u32.to_le_bytes());

    let header = DesignRecordHeader {
        id: "f3d:Design/BulkStream.dat:group#296501".into(),
        byte_offset: 0,
        class_tag: crate::records::references::DesignClassTag::try_from("323".to_owned()).unwrap(),
        record_index: 296_501,
    };
    let mut group =
        parse_construction_operand_group(&bytes, &scope, 0, &RecordFrame::from(&header))
            .complete()
            .expect("class-296 two-sided-to-faces construction group");
    assert_eq!(group.extrude_role(), None);
    crate::design::decode::operands::extrude_roles::assign_extrude_face_roles(
        &scope,
        std::slice::from_mut(&mut group),
        None,
    );
    assert_eq!(
        group.extrude_role(),
        Some(DesignExtrudeOperandRole::Faces(
            DesignExtrudeFaceRole::Termination
        ))
    );

    let mut wrong_length = scope.clone();
    wrong_length
        .try_edit(|draft| {
            draft.frame_length = 537;
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.layout_fixture_tail();
        })
        .unwrap();
    let group =
        parse_construction_operand_group(&bytes, &wrong_length, 0, &RecordFrame::from(&header))
            .complete()
            .expect("construction group with otherwise valid frame");
    assert_eq!(group.extrude_role(), None);

    let mut wrong_extent = scope;
    let Some(DesignExtrudePrologue::LegacyShifted { extent, .. }) =
        wrong_extent.extrude_prologue_mut()
    else {
        panic!("synthetic class-296 two-sided-to-faces prologue");
    };
    *extent = Some(DesignExtrudeExtent::SymmetricDistance);
    let group =
        parse_construction_operand_group(&bytes, &wrong_extent, 0, &RecordFrame::from(&header))
            .complete()
            .expect("construction group with otherwise valid frame");
    assert_eq!(group.extrude_role(), None);
}

/// A face group at reference 1 of an Extrude from a face. The record at
/// reference 0 is a group that does not close where `unclosed`. Groups with
/// the roles `others` follow.
fn face_role_behind_reference_zero(
    (operation, others): (DesignExtrudeOperation, &[DesignOperandRole]),
    extent: DesignExtrudeExtent,
    unclosed: bool,
) -> Option<DesignExtrudeOperandRole> {
    use crate::records::topology::construction::{
        DesignConstructionOperandGroup, DesignConstructionOperandGroupDraft,
        DesignConstructionOperandGroupFrame, DesignConstructionOperandRole,
    };

    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:scope#10",
        crate::records::feature::scope::DesignFeatureKind::Extrude,
        10,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(vec![
                90, 100, 101, 102, 103, 104, 105,
            ]);
            draft.layout_fixture_frame();
        })
        .unwrap();
    if let crate::records::feature::scope::DesignScopePayloadMut::Extrude(slot) =
        scope.payload_mut()
    {
        slot.get_or_insert_with(Default::default).extrude_prologue =
            Some(DesignExtrudePrologue::ReferenceAware {
                reference: None,
                operation,
                operation_offset: 1028,
                direction_face_extend_values: [1, 2],
                side_extent_discriminators: [2, 0],
                side_extent_discriminator_offsets: [1077, 1090],
                first_side_target_ordinal: None,
                distance_tail: None,
                opaque_distance_word: None,
                extent,
                direction_face_extend_offsets: [1032, 1036],
                direction_reversed: false,
                direction_reversed_offset: 1040,
                solid_operation: true,
                solid_operation_offset: 1041,
                start: DesignExtrudeStart::FromFace,
                start_offset: 1042,
            });
    }
    if unclosed {
        scope.unclosed_construction_operand_groups = vec![90];
    }
    let mut groups = std::iter::once(&DesignOperandRole::FACES)
        .chain(others)
        .zip((1..).step_by(2))
        .map(|(role, ordinal)| {
            let record = 99 + ordinal;
            DesignConstructionOperandGroup::try_from(DesignConstructionOperandGroupDraft {
                id: format!("f3d:Design/BulkStream.dat:design-construction-operand-group#{record}"),
                scope_record_index: 10,
                scope_reference_ordinal: ordinal,
                record_index: record,
                byte_offset: 0,
                class_tag: "262".to_owned().try_into().unwrap(),
                members: vec![crate::records::identity::Located {
                    value: record + 1,
                    offset: 0,
                }],
                lost_edge_references: Vec::new(),
                frame: DesignConstructionOperandGroupFrame::try_from(
                    crate::test_support::operand_group_frame(0, 18),
                )
                .unwrap(),
                operand_role: DesignConstructionOperandRole::Other(*role),
                role_offset: 0,
                paired_class_tag: "258".to_owned().try_into().unwrap(),
                paired_byte_offset: 0,
            })
            .unwrap()
        })
        .collect::<Vec<_>>();
    crate::design::decode::operands::extrude_roles::assign_extrude_face_roles(
        &scope,
        &mut groups,
        None,
    );
    groups[0].extrude_role()
}

#[test]
fn a_face_group_does_not_take_the_place_of_an_unclosed_start_group() {
    use DesignExtrudeFaceRole::{Start, Termination};
    use DesignExtrudeOperation::{Cut, NewBody};
    const PROFILE: DesignOperandRole = DesignOperandRole::PROFILE;
    const BODIES: DesignOperandRole = DesignOperandRole::BODIES_A;
    let to_face = DesignExtrudeExtent::OneSidedToFace;
    for (stored, extent, unclosed, role) in [
        ((Cut, &[PROFILE, BODIES][..]), to_face, true, Termination),
        ((NewBody, &[PROFILE][..]), to_face, true, Termination),
        ((Cut, &[PROFILE, BODIES][..]), to_face, false, Start),
        (
            (Cut, &[PROFILE, BODIES][..]),
            DesignExtrudeExtent::OneSidedDistance,
            true,
            Start,
        ),
        // The group that does not close can be the body or the profile group.
        ((Cut, &[PROFILE][..]), to_face, true, Start),
        ((Cut, &[BODIES][..]), to_face, true, Start),
    ] {
        assert_eq!(
            face_role_behind_reference_zero(stored, extent, unclosed),
            Some(DesignExtrudeOperandRole::Faces(role)),
            "{stored:?} {extent:?} {unclosed}"
        );
    }
}
