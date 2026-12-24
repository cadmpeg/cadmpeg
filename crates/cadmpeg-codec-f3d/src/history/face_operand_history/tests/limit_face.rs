// SPDX-License-Identifier: Apache-2.0
//! The own face of an Extrude limit recipe whose nodes bind a face of another
//! body.

use super::own_name::limit_group;
use crate::history::binding_histories::BindingHistories;
use crate::history::face_operand_history::bind_face_operand_history_candidates;
use crate::history_records::{
    AsmEntityVersion, AsmHistoricalCarrierBinding, AsmHistoricalPlane, AsmHistoricalTopology,
};
use crate::loss::F3dLossCode;
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::topology::extrude_selection::DesignExtrudeFaceRole;
use crate::records::topology::face::DesignFaceOperand;
use crate::test_support::history::{
    face_name_tag, standard_prefix_operand, two_tetrahedra_topology,
};
use cadmpeg_ir::math::{Point3, Vector3};
use std::collections::HashMap;

/// Two equal bodies of faces 100 to 103 and 104 to 107. A face of the first
/// body carries the names of Design references `n` and 9, and its copy in the
/// second body carries the name of `n`. The recipe names face 100 in full, and
/// its nodes bind a unique complete boundary on the copy, face 104, alone.
fn copied_body() -> (DesignFaceOperand, AsmHistoricalTopology) {
    let mut topology = two_tetrahedra_topology();
    let names = (0..4).map(|face| face_name_tag(100 + face, "copied", &[face, 9]));
    let copies = (0..4).map(|face| face_name_tag(104 + face, "copied", &[face]));
    topology.persistent_subentity_tags = names.chain(copies).collect();
    let mut operand = standard_prefix_operand();
    operand.recipe_references = operand
        .recipe_references
        .into_iter()
        .flat_map(|mut reference| {
            reference.token = "copied".into();
            let mut second = reference.clone();
            second.design_reference = 9;
            [reference, second]
        })
        .collect();
    (operand, topology)
}

/// The faces and the loss codes of a limit of `usage` in an Extrude that gives
/// each face of `updated` another record. Each face of `planes` lies in a plane
/// at its height.
fn bind(
    usage: DesignExtrudeFaceRole,
    planes: &[(i64, f64)],
    updated: &[i64],
) -> (Vec<i64>, Vec<cadmpeg_ir::report::loss::LossKind>) {
    let (operand, mut topology) = copied_body();
    for &(face, z) in planes {
        let surface = face + 1000;
        topology.surfaces.push(surface);
        topology.face_surfaces.push(AsmHistoricalCarrierBinding {
            entity: face,
            carrier: surface,
        });
        topology.surface_planes.push(AsmHistoricalPlane {
            surface,
            origin: Point3::new(0.0, 0.0, z),
            normal: Vector3::new(0.0, 0.0, 1.0),
        });
    }
    let state = |state_id, link| {
        let mut state = crate::test_support::history::linked_state(state_id, link);
        state.1 = Some(topology.clone());
        state.2 = updated
            .iter()
            .map(|&entity_ref| AsmEntityVersion {
                entity_ref,
                record_ref: state_id,
            })
            .collect();
        state
    };
    let history = crate::test_support::history::history(
        "history".into(),
        0,
        None,
        false,
        vec![state(2, Some(1)), state(1, None)],
    );
    let scope = crate::test_support::history::history_scope(
        "f3d:test:scope#10",
        DesignFeatureKind::Extrude,
        10,
        Some(2),
        Some(1),
    );
    let group = limit_group(usage);
    let mut operands = [operand];
    let losses = crate::test_support::with_decode_context(|ctx| {
        bind_face_operand_history_candidates(
            ctx,
            &mut operands,
            std::slice::from_ref(&scope),
            std::slice::from_ref(&group),
            &[],
            BindingHistories::Shared(std::slice::from_ref(&history)),
            &HashMap::from([(scope.id.clone(), history.id.clone())]),
        )
    })
    .unwrap();
    let [operand] = operands;
    (
        operand.resolved_face_slots,
        losses.into_iter().map(|loss| loss.code).collect(),
    )
}

/// The planes and the updated faces of [`bind`].
type Case<'a> = (&'a [(i64, f64)], &'a [i64]);

const USAGES: [DesignExtrudeFaceRole; 2] = [
    DesignExtrudeFaceRole::Start,
    DesignExtrudeFaceRole::Termination,
];

#[test]
fn a_limit_takes_its_own_face_in_place_of_a_bound_copy() {
    let own_name = F3dLossCode::FeatureFaceRecipeOwnNameAssumed.kind();
    let cases: [Case<'_>; 4] = [
        (&[], &[106]),
        // The Extrude changes both faces.
        (&[], &[100, 104]),
        // The cap 106 lies in the plane of both faces, then of the own one.
        (&[(100, 5.0), (104, 5.0), (106, 5.0)], &[106]),
        (&[(100, 5.0), (104, 0.0), (106, 5.0)], &[106]),
    ];
    for usage in USAGES {
        for (planes, updated) in cases {
            assert_eq!(
                bind(usage, planes, updated),
                (vec![100], vec![own_name.clone()]),
                "{usage:?} {planes:?} {updated:?}"
            );
        }
    }
}

#[test]
fn a_limit_keeps_the_bound_face_that_the_state_change_shows() {
    let cases: [Case<'_>; 3] = [
        (&[], &[104]),
        // Both faces lie in one plane.
        (&[(100, 5.0), (104, 5.0)], &[104]),
        (&[(100, 0.0), (104, 5.0), (106, 5.0)], &[106]),
    ];
    for usage in USAGES {
        for (planes, updated) in cases {
            assert_eq!(
                bind(usage, planes, updated),
                (vec![104], vec![]),
                "{usage:?} {planes:?} {updated:?}"
            );
        }
    }
}
