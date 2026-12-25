// SPDX-License-Identifier: Apache-2.0

use super::deleted_group::named_by_references;
use super::prior_feature::{transition_between, without_face};
use crate::history_records::AsmHistoricalTopology;
use crate::loss::F3dLossCode;
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandRole,
};
use crate::records::topology::extrude_selection::{
    DesignExtrudeFaceEncoding, DesignExtrudeFaceRole,
};
use crate::records::topology::face::DesignFaceOperand;
use crate::test_support::history::{
    changed_boundary_operand, tetrahedron_topology, two_tetrahedra_topology,
};

fn limit_group(usage: DesignExtrudeFaceRole) -> DesignConstructionOperandGroup {
    let mut group = super::group(0x10_0000_0000, 21, 10);
    group.operand_role = DesignConstructionOperandRole::ExtrudeFaces {
        encoding: DesignExtrudeFaceEncoding::Faces,
        usage,
    };
    group
}

pub(super) fn change_boundary(operand: &mut DesignFaceOperand, candidate: i64) {
    *operand = changed_boundary_operand();
    operand.candidate_faces = vec![crate::ids::brep_face_id(candidate)];
    operand.unreferenced_candidate_faces = operand.candidate_faces.clone();
}

/// The faces and the loss codes of an Extrude limit whose recipe has the
/// Design references `references`, beside the one unreferenced candidate
/// `candidate`.
fn limit_by_references(
    usage: DesignExtrudeFaceRole,
    topology: AsmHistoricalTopology,
    references: [i64; 4],
    candidate: i64,
    linked: bool,
) -> (Vec<i64>, Vec<cadmpeg_ir::report::loss::LossKind>) {
    let (named, previous) = named_by_references(topology, references);
    let result = without_face(&previous, 102);
    let (operand, losses) = transition_between(
        DesignFeatureKind::Extrude,
        &limit_group(usage),
        (previous, result),
        (true, linked),
        |operand| {
            *operand = named;
            operand.candidate_faces = vec![crate::ids::brep_face_id(candidate)];
            operand.unreferenced_candidate_faces = operand.candidate_faces.clone();
        },
    );
    (operand.resolved_face_slots, losses)
}

#[test]
fn an_extrude_limit_named_by_earlier_features_takes_no_unnamed_candidate() {
    let prior_feature = F3dLossCode::FeatureFaceRecipePriorFeatureAssumed.kind();
    for usage in [
        DesignExtrudeFaceRole::Start,
        DesignExtrudeFaceRole::Termination,
    ] {
        for references in [[-5; 4], [-5, -6, -5, -7], [-5, 1, 2, 3]] {
            for linked in [true, false] {
                assert_eq!(
                    limit_by_references(usage, tetrahedron_topology(), references, 103, linked),
                    (vec![100], vec![prior_feature.clone()]),
                    "{references:?} {linked}"
                );
            }
            assert_eq!(
                limit_by_references(usage, tetrahedron_topology(), references, 100, true),
                (vec![100], vec![]),
                "{references:?}"
            );
        }
    }
}

#[test]
fn an_extrude_limit_whose_earlier_feature_names_bind_two_faces_keeps_its_candidate() {
    for usage in [
        DesignExtrudeFaceRole::Start,
        DesignExtrudeFaceRole::Termination,
    ] {
        assert_eq!(
            limit_by_references(usage, two_tetrahedra_topology(), [-5; 4], 103, true),
            (vec![103], vec![])
        );
    }
}
