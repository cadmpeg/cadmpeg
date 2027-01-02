// SPDX-License-Identifier: Apache-2.0
//! The named faces of a `Draft` member, and a fallback face that no name gives.

use super::deleted_group::named_by_references;
use super::own_name::change_boundary;
use super::prior_feature::{transition_between, transition_case};
use crate::loss::F3dLossCode;
use crate::test_support::history::{
    standard_prefix_operand, tetrahedron_topology, two_tetrahedra_topology,
};
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalPlane, AsmHistoricalTopology,
};
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossKind;

/// `topology` with each face on a plane at `height`, whose normal is tilted for
/// the faces `tilted`.
fn on_planes(
    mut topology: AsmHistoricalTopology,
    height: f64,
    tilted: &[i64],
) -> AsmHistoricalTopology {
    let faces = topology.faces.iter().copied().collect::<Vec<_>>();
    for face in faces {
        let surface = face + 800;
        topology.face_surfaces.push(AsmHistoricalCarrierBinding {
            entity: face,
            carrier: surface,
        });
        let normal = if tilted.contains(&face) {
            Vector3::new(0.0, 0.6, 0.8)
        } else {
            Vector3::new(0.0, 0.0, 1.0)
        };
        topology.surface_planes.push(AsmHistoricalPlane {
            surface,
            origin: Point3::new(0.0, 0.0, height),
            normal,
        });
    }
    topology
}

/// The faces and the loss codes of a `Draft` member whose recipe has the Design
/// references `references`, where the operation tilts the faces `tilted` and
/// moves every other face.
fn drafted(
    topology: AsmHistoricalTopology,
    references: [i64; 4],
    tilted: &[i64],
) -> (Vec<i64>, Vec<LossKind>) {
    let (mut named, topology) = named_by_references(topology, references);
    named.recipe_prefix_bytes = standard_prefix_operand().recipe_prefix_bytes;
    let states = (
        on_planes(topology.clone(), 0.0, &[]),
        on_planes(topology, 1.0, tilted),
    );
    let (operand, losses) = transition_between(
        DesignFeatureKind::Draft,
        &super::group(0x10_0000_0000, 21, 10),
        states,
        (true, true),
        |operand| *operand = named,
    );
    (operand.resolved_face_slots, losses)
}

/// f3d.md: the neutral plane holds the line about which each drafted plane
/// turns. The face 100 turns about the line `y = 0`, `z = 1`.
#[test]
fn an_anchor_member_without_names_takes_the_face_that_holds_the_fixed_lines() {
    let on = |normals: [(f64, Vector3); 4]| {
        let mut topology = tetrahedron_topology();
        for (face, (height, normal)) in (100..).zip(normals) {
            topology.face_surfaces.push(AsmHistoricalCarrierBinding {
                entity: face,
                carrier: face + 800,
            });
            topology.surface_planes.push(AsmHistoricalPlane {
                surface: face + 800,
                origin: Point3::new(0.0, 0.0, height),
                normal,
            });
        }
        topology
    };
    let (up, side) = (Vector3::new(0.0, 0.0, 1.0), Vector3::new(0.0, 1.0, 0.0));
    let others = [(1.0, up), (5.0, up), (7.0, up)];
    let state = |turned| on([(1.0, turned), others[0], others[1], others[2]]);
    let states = || (state(side), state(Vector3::new(0.0, 0.8, 0.6)));
    let selected = |role, members: u32| {
        let (operand, losses) = transition_between(
            DesignFeatureKind::Draft,
            &super::group(role, members, 10),
            states(),
            (true, true),
            |operand| {
                operand.recipe_references.clear();
                operand.candidate_faces.clear();
                operand.unreferenced_candidate_faces.clear();
            },
        );
        (operand.resolved_face_slots, losses)
    };
    let anchor = 0x21_0000_0000;
    let assumed = F3dLossCode::DraftNeutralAnchorAssumed.kind();
    assert_eq!(selected(anchor, 21), (vec![101], vec![assumed]));
    assert_eq!(selected(0x10_0000_0000, 21), (vec![], vec![]));
    assert_eq!(selected(anchor, 22), (vec![], vec![]));
}

#[test]
fn a_draft_member_takes_the_named_face_whose_plane_turns() {
    let own_name = vec![F3dLossCode::FeatureFaceRecipeOwnNameAssumed.kind()];
    // The faces 100 and 104 of two bodies carry the same names.
    let case = |tilted: &[i64]| drafted(two_tetrahedra_topology(), [0, 1, 2, 3], tilted);
    assert_eq!(case(&[100]), (vec![100], own_name.clone()));
    assert_eq!(case(&[104, 101]), (vec![104], own_name));
    assert_eq!(case(&[100, 104]), (vec![], vec![]));
    assert_eq!(case(&[]), (vec![], vec![]), "a moved plane does not turn");
}

#[test]
fn a_draft_member_named_by_an_earlier_feature_takes_the_face_whose_plane_turns() {
    let case = |tilted: &[i64]| drafted(tetrahedron_topology(), [-5; 4], tilted);
    assert_eq!(
        case(&[100, 101]),
        (
            vec![100],
            vec![F3dLossCode::FeatureFaceRecipePriorFeatureAssumed.kind()]
        )
    );
    assert_eq!(case(&[101]), (vec![], vec![]));
}

/// The recipe of [`change_boundary`] with the candidate face 103, which no
/// name of the recipe gives.
fn leave_unnamed(operand: &mut DesignFaceOperand) {
    change_boundary(operand, 103);
    for reference in &mut operand.recipe_references[2..] {
        reference.token = "gone".into();
        reference.design_reference = 9;
        reference.candidate_faces.clear();
    }
}

#[test]
fn a_fallback_face_that_no_name_of_the_recipe_gives_is_withdrawn() {
    let contradicted = vec![F3dLossCode::FeatureFaceOperandFallbackContradicted.kind()];
    for (kind, role) in [
        (DesignFeatureKind::Draft, 0x10_0000_0000),
        (DesignFeatureKind::Extrude, 0x41_0000_0000),
    ] {
        let case = |edit: fn(&mut DesignFaceOperand)| {
            let group = super::group(role, 21, 10);
            let (operand, losses) = transition_case(kind.clone(), &group, 102, (true, true), edit);
            (operand.resolved_face_slots, losses)
        };
        assert_eq!(case(leave_unnamed), (vec![], contradicted.clone()));
        // The names of the own face give no face of the preceding state.
        let unread = case(|operand| {
            leave_unnamed(operand);
            operand.recipe_references[0].token = "gone".into();
            operand.recipe_references[0].design_reference = 9;
        });
        assert_eq!(unread, (vec![103], vec![]));
    }
}
