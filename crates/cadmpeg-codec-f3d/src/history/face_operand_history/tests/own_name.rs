// SPDX-License-Identifier: Apache-2.0
use super::super::OwnNameFace;
use super::prior_feature::{deletion_case, transition_case};
use crate::loss::F3dLossCode;
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandRole,
};
use crate::records::topology::extrude_selection::{
    DesignExtrudeFaceEncoding, DesignExtrudeFaceRole,
};
use crate::records::topology::face::DesignFaceOperand;
use crate::test_support::history::changed_boundary_operand;

pub(super) fn limit_group(usage: DesignExtrudeFaceRole) -> DesignConstructionOperandGroup {
    let mut group = super::group(0x10_0000_0000, 21, 10);
    group.operand_role = DesignConstructionOperandRole::ExtrudeFaces {
        encoding: DesignExtrudeFaceEncoding::Faces,
        usage,
    };
    group
}

/// Give `operand` the recipe of a changed boundary, whose first prefix operand
/// names face 100, and the one unreferenced candidate `candidate`.
pub(super) fn change_boundary(operand: &mut DesignFaceOperand, candidate: i64) {
    *operand = changed_boundary_operand();
    operand.candidate_faces = vec![crate::ids::brep_face_id(candidate)];
    operand.unreferenced_candidate_faces = operand.candidate_faces.clone();
}

#[test]
fn an_extrude_limit_takes_the_named_face_instead_of_another_candidate() {
    for usage in [
        DesignExtrudeFaceRole::Start,
        DesignExtrudeFaceRole::Termination,
    ] {
        for linked in [true, false] {
            let (operand, losses) = transition_case(
                DesignFeatureKind::Extrude,
                &limit_group(usage),
                102,
                (true, linked),
                |operand| change_boundary(operand, 103),
            );
            assert_eq!(operand.resolved_face_slots, [100]);
            assert_eq!(
                losses,
                [F3dLossCode::FeatureFaceRecipeOwnNameAssumed.kind()]
            );
        }
    }
}

#[test]
fn an_extrude_limit_whose_candidate_is_the_named_face_charges_nothing() {
    let (operand, losses) = transition_case(
        DesignFeatureKind::Extrude,
        &limit_group(DesignExtrudeFaceRole::Start),
        102,
        (true, true),
        |operand| change_boundary(operand, 100),
    );
    assert_eq!(operand.resolved_face_slots, [100]);
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn a_delete_face_takes_the_named_face_that_the_operation_deletes() {
    let case = |deleted| {
        deletion_case(
            DesignFeatureKind::DeleteFace,
            deleted,
            true,
            true,
            |operand| change_boundary(operand, 103),
        )
    };
    let (operand, losses) = case(100);
    assert_eq!(operand.resolved_face_slots, [100]);
    assert_eq!(
        losses,
        [F3dLossCode::FeatureFaceRecipeOwnNameAssumed.kind()]
    );
    let (operand, losses) = case(101);
    assert!(operand.resolved_face_slots.is_empty());
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn a_named_face_is_charged_only_where_its_operand_still_selects_it() {
    let mut operand = changed_boundary_operand();
    let mut held = vec![OwnNameFace {
        operand: operand.id.clone(),
        face: 100,
    }];
    let mut charges = |selected: &[i64]| {
        operand.resolved_face_slots = selected.to_vec();
        OwnNameFace::charge(&held, std::slice::from_ref(&operand)).len()
    };
    assert_eq!(charges(&[100]), 1);
    assert_eq!(charges(&[101]), 0);
    assert_eq!(charges(&[]), 0);
    operand.resolved_face_slots = vec![100];
    OwnNameFace::settle(&mut held, &operand.id);
    assert!(OwnNameFace::charge(&held, std::slice::from_ref(&operand)).is_empty());
}
