// SPDX-License-Identifier: Apache-2.0

use super::{face_at, group, picks, scope, state, Document};
use crate::loss::F3dLossCode;
use crate::records::feature::direct_face::{
    DesignShellOperation, DesignShellOutsideWall, DesignShellPrefixFlag, DesignShellWallSlots,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
use crate::records::identity::ReferenceRun;
use crate::records::topology::construction::{DesignGroupEntity, DesignGroupSelection};
use crate::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::{Thickness, WallSide};
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::geometry::{analytic::PlaneSurface, InlineSurface};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;

#[test]
fn shell_removed_face_group_selection_supplies_input_witness_and_sides() {
    let mut shell_scope = scope(DesignFeatureKind::Shell);
    let DesignScopePayloadMut::Shell(slot) = shell_scope.payload_mut() else {
        panic!("shell scope")
    };
    *slot = Some(DesignShellOperation {
        thickness: cadmpeg_ir::scalar::PositiveReal::new(0.2).unwrap(),
        thickness_record_index: 20,
        thickness_offset: 0,
        outward: false,
        outward_offset: 0,
        wall_slots: None,
        prefix_flag: None,
        auxiliary_references: Vec::new(),
    });
    shell_scope
        .try_edit(|draft| {
            draft.history_state_id = Some(2);
            draft.previous_history_state_id = Some(1);
            draft.reference_members = ReferenceRun::unlocated(vec![20, 100, 101]);
            draft.layout_fixture_references();
            draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
            draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
            draft.layout_fixture_tail();
        })
        .unwrap();
    shell_scope.input_states = vec![state(1, vec![face_at(2, 20.0)])];
    let mut removed = group(1, 100, &[101], DesignOperandRole::ROLE_0X10);
    removed.selected = Some(DesignGroupSelection {
        entity: DesignGroupEntity::Face,
        state_id: 1,
        slots: vec![2],
        member_slots: vec![Some(2)],
        inferred: false,
        member_evidence: Vec::new(),
    });

    for (outward, expected_side) in [(false, WallSide::Inside), (true, WallSide::Outside)] {
        let mut scope_variant = shell_scope.clone();
        if let DesignScopePayloadMut::Shell(Some(op)) = scope_variant.payload_mut() {
            op.outward = outward;
        }
        let stated = Document::new([scope_variant])
            .groups([removed.clone()])
            .stated();
        assert!(stated.complete(), "{:?}", stated.losses);
        let FeatureOperation::Shell(shell) = stated.operation else {
            panic!("expected a shell")
        };
        assert_eq!(
            shell.thickness,
            Some(Thickness::OneSide {
                value: PositiveLength::new(2.0).map(Dimension::Literal),
                side: Some(expected_side),
            })
        );
        let Picks::Named(members) = &shell.removed.picks else {
            panic!("expected named picks")
        };
        assert_eq!(
            members.as_slice()[0]
                .witness
                .as_ref()
                .and_then(|witness| witness.surface.as_ref()),
            Some(&InlineSurface::Plane(
                PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 20.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap()
            ))
        );
    }
}

#[test]
fn a_shifted_shell_reports_table_references_outside_its_group() {
    let noted = |shifted: bool, table: &[u32]| {
        let mut shell_scope = scope(DesignFeatureKind::Shell);
        let DesignScopePayloadMut::Shell(slot) = shell_scope.payload_mut() else {
            panic!("shell scope")
        };
        *slot = Some(DesignShellOperation {
            thickness: cadmpeg_ir::scalar::PositiveReal::new(0.25).unwrap(),
            thickness_record_index: 93,
            thickness_offset: 0,
            outward: false,
            outward_offset: 0,
            wall_slots: Some(DesignShellWallSlots {
                tangent_chain: false,
                rounded_corners: false,
                outside: Some(DesignShellOutsideWall {
                    thickness: cadmpeg_ir::scalar::PositiveReal::new(0.5).unwrap(),
                    thickness_record_index: 94,
                    thickness_offset: 0,
                }),
            }),
            prefix_flag: shifted.then_some(DesignShellPrefixFlag {
                value: false,
                offset: 21,
            }),
            auxiliary_references: Vec::new(),
        });
        shell_scope
            .try_edit(|draft| {
                draft.reference_members = ReferenceRun::unlocated(table.to_vec());
                draft.layout_fixture_references();
                draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
                draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
                draft.layout_fixture_tail();
            })
            .unwrap();
        Document::new([shell_scope])
            .groups([group(0, 100, &[101], DesignOperandRole::ROLE_0X10)])
            .stated()
            .noted(F3dLossCode::FeatureShellTableMembersAssumed)
    };
    assert!(!noted(true, &[100, 101, 93, 94]));
    assert!(noted(true, &[100, 95, 93, 94]));
    assert!(!noted(false, &[100, 101, 93, 94]));
}

fn body_shell() -> Document {
    let mut shell_scope = scope(DesignFeatureKind::Shell);
    let DesignScopePayloadMut::Shell(slot) = shell_scope.payload_mut() else {
        panic!("shell scope")
    };
    *slot = Some(DesignShellOperation {
        thickness: cadmpeg_ir::scalar::PositiveReal::new(0.2).unwrap(),
        thickness_record_index: 300,
        thickness_offset: 0,
        outward: false,
        outward_offset: 0,
        wall_slots: None,
        prefix_flag: None,
        auxiliary_references: Vec::new(),
    });
    Document::new([shell_scope]).groups([group(0, 100, &[101], DesignOperandRole::BODIES_A)])
}

#[test]
fn a_shell_of_named_bodies_without_a_removed_face_group_removes_no_face() {
    let stated = body_shell().stated();
    assert!(stated.complete(), "{:?}", stated.losses);
    let FeatureOperation::Shell(shell) = stated.operation else {
        panic!("expected a shell")
    };
    assert!(matches!(shell.removed.picks, Picks::Named(_)));
    assert!(picks(&shell.removed).is_empty());
}

#[test]
fn a_shell_with_several_removed_face_groups_leaves_its_removed_faces_unread() {
    for chain in [None, Some(true), Some(false)] {
        let mut document = body_shell().groups([
            group(1, 102, &[103], DesignOperandRole::ROLE_0X10),
            group(2, 104, &[105], DesignOperandRole::ROLE_0X10),
        ]);
        if let Some(tangent_chain) = chain {
            let DesignScopePayloadMut::Shell(Some(stored)) =
                document.records.design_parameter_scopes[0].payload_mut()
            else {
                panic!("shell scope")
            };
            stored.wall_slots = Some(DesignShellWallSlots {
                tangent_chain,
                rounded_corners: false,
                outside: None,
            });
        }
        let stated = document.stated();
        let FeatureOperation::Shell(shell) = stated.operation else {
            panic!("expected a shell")
        };
        assert!(matches!(shell.removed.picks, Picks::Unread), "{chain:?}");
        let omitted = F3dLossCode::FeatureDesignOperandOmitted.kind();
        assert!(stated.losses.iter().any(
            |loss| loss.code == omitted && loss.message.contains("the removed faces (DR-3805)")
        ));
    }
}
