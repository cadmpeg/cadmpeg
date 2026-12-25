// SPDX-License-Identifier: Apache-2.0

use super::{
    face_at, group, names, noted_with, picks, records, referring, scope, state, unextended,
    Document,
};
use crate::loss::F3dLossCode;
use crate::records::feature::direct_face::{DesignShellOperation, DesignShellOutsideWall};
use crate::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
use crate::records::identity::ReferenceRun;
use crate::records::topology::construction::{DesignGroupEntity, DesignGroupSelection};
use crate::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::OffsetJoin;
use cadmpeg_ir::design::options::{Thickness, WallSide};
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::geometry::{analytic::PlaneSurface, InlineSurface};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{Length, PositiveLength};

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
        tangent_chain: false,
        rounded_corners: None,
        outside: None,
        group_record_index: None,
        auxiliary_references: Vec::new(),
    });
    shell_scope
        .try_edit(|draft| {
            draft.history_state_id = Some(2);
            draft.previous_history_state_id = Some(1);
            draft.reference_members = ReferenceRun::unlocated(vec![20, 100, 101]);
            draft.layout_fixture_frame();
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
        assert_eq!(
            unextended(&shell.removed)[0]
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
        tangent_chain: false,
        rounded_corners: None,
        outside: None,
        group_record_index: None,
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
    for tangent_chain in [true, false] {
        let mut document = body_shell().groups([
            group(1, 102, &[103], DesignOperandRole::ROLE_0X10),
            group(2, 104, &[105], DesignOperandRole::ROLE_0X10),
        ]);
        let DesignScopePayloadMut::Shell(Some(stored)) =
            document.records.design_parameter_scopes[0].payload_mut()
        else {
            panic!("shell scope")
        };
        stored.tangent_chain = tangent_chain;
        let stated = document.stated();
        let FeatureOperation::Shell(shell) = stated.operation else {
            panic!("expected a shell")
        };
        assert!(
            matches!(shell.removed.picks, Picks::Unread),
            "{tangent_chain}"
        );
        let omitted = F3dLossCode::FeatureDesignOperandOmitted.kind();
        assert!(stated.losses.iter().any(
            |loss| loss.code == omitted && loss.message.contains("the removed faces (DR-3805)")
        ));
    }
}

/// A body shell with an inside and an outside wall, whose reference table holds
/// `records`.
fn two_wall_body_shell(records: &[u32]) -> Document {
    let mut document = body_shell();
    let scope = &mut document.records.design_parameter_scopes[0];
    let DesignScopePayloadMut::Shell(Some(stored)) = scope.payload_mut() else {
        panic!("shell scope")
    };
    stored.tangent_chain = true;
    stored.outside = Some(DesignShellOutsideWall {
        thickness: cadmpeg_ir::scalar::PositiveReal::new(0.1).unwrap(),
        thickness_record_index: 301,
        thickness_offset: 0,
    });
    *scope = referring(scope.clone(), records);
    document
}

#[test]
fn a_shell_whose_table_holds_its_groups_and_walls_charges_no_assumption() {
    let stated = two_wall_body_shell(&[100, 101, 300, 301]).stated();
    assert!(stated.complete(), "{:?}", stated.losses);
    assert!(!stated.noted(F3dLossCode::FeatureShellTableMembersAssumed));
    let FeatureOperation::Shell(shell) = stated.operation else {
        panic!("expected a shell")
    };
    assert!(picks(&shell.removed).is_empty());
}

#[test]
fn a_shell_names_the_table_references_outside_its_groups_and_walls() {
    let stated = two_wall_body_shell(&[100, 101, 102, 300, 301]).stated();
    assert!(noted_with(
        &stated,
        F3dLossCode::FeatureShellTableMembersAssumed,
        "{102}"
    ));
    let FeatureOperation::Shell(shell) = stated.operation else {
        panic!("expected a shell")
    };
    assert!(matches!(shell.removed.picks, Picks::Named(_)));
    assert!(picks(&shell.removed).is_empty());
}

/// `document` with the group `named` in the frame of its shell and with the
/// groups `unclosed` that do not close.
fn framed(mut document: Document, named: Option<u32>, unclosed: &[u32]) -> Document {
    let scope = &mut document.records.design_parameter_scopes[0];
    scope.unclosed_construction_operand_groups = unclosed.to_vec();
    let DesignScopePayloadMut::Shell(Some(stored)) = scope.payload_mut() else {
        panic!("shell scope")
    };
    stored.group_record_index = named;
    document
}

#[test]
fn a_shell_whose_frame_names_an_unclosed_group_leaves_its_removed_faces_unread() {
    for named in [Some(102), None] {
        for document in [
            body_shell(),
            two_wall_body_shell(&[102, 100, 101, 300, 301]),
        ] {
            let stated = framed(document, named, &[102]).stated();
            assert!(noted_with(
                &stated,
                F3dLossCode::FeatureDesignOperandOmitted,
                "the removed faces, because the construction group that can hold them does not close"
            ));
            let FeatureOperation::Shell(shell) = stated.operation else {
                panic!("expected a shell")
            };
            assert_eq!(picks(shell.bodies.as_ref().unwrap()).len(), 1);
            assert!(matches!(shell.removed.picks, Picks::Unread));
        }
    }
}

#[test]
fn a_shell_whose_frame_names_its_body_group_stays_closed_beside_an_unclosed_group() {
    let one_wall = {
        let mut document = body_shell();
        let scope = &mut document.records.design_parameter_scopes[0];
        *scope = referring(scope.clone(), &[100, 101, 102, 300]);
        document
    };
    for document in [one_wall, two_wall_body_shell(&[100, 101, 102, 300, 301])] {
        let stated = framed(document, Some(100), &[102]).stated();
        assert!(stated.noted(F3dLossCode::FeatureShellTableMembersAssumed));
        assert!(!noted_with(
            &stated,
            F3dLossCode::FeatureDesignOperandOmitted,
            "the removed faces"
        ));
        let FeatureOperation::Shell(shell) = stated.operation else {
            panic!("expected a shell")
        };
        assert!(matches!(shell.removed.picks, Picks::Named(_)));
        assert!(picks(&shell.removed).is_empty());
    }
}

#[test]
fn a_shell_keeps_the_removed_faces_that_it_reads_beside_an_unclosed_group() {
    let mut document = two_wall_body_shell(&[100, 101, 102, 103, 104, 300, 301]).groups([group(
        2,
        102,
        &[103],
        DesignOperandRole::ROLE_0X10,
    )]);
    document.records.design_parameter_scopes[0].unclosed_construction_operand_groups = vec![104];
    let stated = document.stated();
    assert!(noted_with(
        &stated,
        F3dLossCode::FeatureShellTableMembersAssumed,
        "{104}"
    ));
    let FeatureOperation::Shell(shell) = stated.operation else {
        panic!("expected a shell")
    };
    let Picks::Rule {
        resolved: Some(removed),
        ..
    } = &shell.removed.picks
    else {
        panic!("expected the stored set")
    };
    assert_eq!(removed.as_slice().len(), 1);
}

#[test]
fn shell_states_its_bodies_its_open_faces_and_the_side_of_its_wall() {
    let mut scope = scope(DesignFeatureKind::Shell);
    let DesignScopePayloadMut::Shell(slot) = scope.payload_mut() else {
        panic!("shell scope")
    };
    *slot = Some(DesignShellOperation {
        thickness: cadmpeg_ir::scalar::PositiveReal::new(0.2).unwrap(),
        thickness_record_index: 300,
        thickness_offset: 0,
        outward: true,
        outward_offset: 0,
        tangent_chain: false,
        rounded_corners: None,
        outside: None,
        group_record_index: None,
        auxiliary_references: Vec::new(),
    });
    let document =
        Document::new([scope]).groups([group(0, 100, &[101], DesignOperandRole::BODIES_A)]);
    let shell = |document: &Document| {
        let stated = document.stated();
        assert!(stated.complete());
        let FeatureOperation::Shell(shell) = stated.operation else {
            panic!("expected a shell")
        };
        shell
    };
    let chained = |document: &mut Document| {
        let DesignScopePayloadMut::Shell(Some(stored)) =
            document.records.design_parameter_scopes[0].payload_mut()
        else {
            panic!("shell scope")
        };
        stored.tangent_chain = true;
    };
    assert!(document
        .stated()
        .noted(F3dLossCode::FeatureShellTableMembersAssumed));
    let closed = shell(&document);
    assert_eq!(names(closed.bodies.as_ref().unwrap()), [101]);
    assert!(picks(&closed.removed).is_empty());
    assert_eq!(
        closed.thickness,
        Some(Thickness::OneSide {
            value: PositiveLength::new(2.0).map(Dimension::Literal),
            side: Some(WallSide::Outside),
        })
    );
    let mut document = document.groups([group(1, 102, &[103, 104], DesignOperandRole::ROLE_0X10)]);
    assert_eq!(records(unextended(&shell(&document).removed)), [103, 104]);
    assert!(document
        .stated()
        .noted(F3dLossCode::FeatureShellGroupRolesAssumed));
    // The source does not store which of the faces of a chain are its seeds.
    chained(&mut document);
    let Picks::Rule {
        terms,
        resolved: Some(resolved),
        ..
    } = shell(&document).removed.picks
    else {
        panic!("expected the stored set")
    };
    assert!(terms.is_empty());
    assert_eq!(resolved.as_slice().len(), 2);
}

/// A shell that stores an inside wall of 0.25 cm and an outside wall of
/// 0.5 cm states both offsets, in millimetres, and sharp corners.
#[test]
fn unequal_decoded_wall_slots_project_without_a_symmetric_thickness() {
    let mut scope = scope(DesignFeatureKind::Shell);
    let DesignScopePayloadMut::Shell(slot) = scope.payload_mut() else {
        panic!("shell scope")
    };
    *slot = Some(DesignShellOperation {
        thickness: cadmpeg_ir::scalar::PositiveReal::new(0.25).unwrap(),
        thickness_record_index: 93,
        thickness_offset: 0,
        outward: false,
        outward_offset: 0,
        tangent_chain: false,
        rounded_corners: Some(false),
        outside: Some(DesignShellOutsideWall {
            thickness: cadmpeg_ir::scalar::PositiveReal::new(0.5).unwrap(),
            thickness_record_index: 94,
            thickness_offset: 0,
        }),
        group_record_index: None,
        auxiliary_references: Vec::new(),
    });
    let stated = Document::new([scope])
        .groups([group(0, 100, &[101], DesignOperandRole::ROLE_0X10)])
        .stated();
    assert!(stated.complete());
    let FeatureOperation::Shell(shell) = stated.operation else {
        panic!("expected a shell")
    };
    let Picks::Rule { terms, .. } = &shell.removed.picks else {
        panic!("expected the stored faces")
    };
    let [term] = terms.as_slice() else {
        panic!("expected one term")
    };
    assert_eq!(term.seeds.as_slice().len(), 1);
    assert_eq!(
        term.propagation,
        Some(cadmpeg_ir::design::selection::Propagation::Off)
    );
    assert_eq!(
        shell.thickness,
        Some(Thickness::Offsets {
            outside: Length::new(5.0).map(Dimension::Literal),
            inside: Length::new(2.5).map(Dimension::Literal),
        })
    );
    assert_eq!(shell.join, Some(OffsetJoin::Sharp));
}
