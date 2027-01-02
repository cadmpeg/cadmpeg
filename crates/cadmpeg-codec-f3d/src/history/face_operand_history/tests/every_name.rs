// SPDX-License-Identifier: Apache-2.0
//! A face pick whose recipe binds the face and a face of a copied body.

use super::deleted_group::{bind_member, bind_operation, named_by_references, operation_scope};
use super::prior_feature::without_face;
use crate::loss::F3dLossCode;
use crate::test_support::history::{
    face_name_tag, face_operand_21, recipe_operand_reference, standard_prefix_operand,
    tetrahedron_topology, two_tetrahedra_topology,
};
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCone, AsmHistoricalCylinder, AsmHistoricalPlane,
    AsmHistoricalTopology,
};
use cadmpeg_f3d_native::records::feature::direct_face::{
    DesignMoveOperation, DesignOffsetFacesOperation, DesignShellOperation,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossKind;
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};

/// The recipe of face 100, whose prefix operands name each face by two Design
/// references, and two bodies. The faces 100 to 103 carry both references, and
/// the faces 104 to 107 of the second body carry `copied` of them.
fn named_twice(copied: impl Fn(i64) -> Vec<i64>) -> (DesignFaceOperand, AsmHistoricalTopology) {
    let mut topology = two_tetrahedra_topology();
    let token = |face: i64| format!("face{face}");
    let own = (0..4).map(|face| face_name_tag(100 + face, &token(face), &[face, 20 + face]));
    let copies = (0..4).map(|face| face_name_tag(104 + face, &token(face), &copied(face)));
    topology.persistent_subentity_tags = own.chain(copies).collect();
    let mut operand = standard_prefix_operand();
    operand.recipe_references = operand
        .recipe_references
        .into_iter()
        .flat_map(|reference| {
            let mut second = reference.clone();
            second.design_reference += 20;
            [reference, second]
        })
        .collect();
    (operand, topology)
}

fn every_name() -> LossKind {
    F3dLossCode::FeatureExtrudeFaceRecipeEveryNameAssumed.kind()
}

/// The operations whose picks the recipe reading of their own kind binds.
const FACE_OPERATIONS: [DesignFeatureKind; 3] = [
    DesignFeatureKind::MoveFace,
    DesignFeatureKind::OffsetFaces,
    DesignFeatureKind::Shell,
];

#[test]
fn a_face_pick_of_any_operation_takes_the_face_with_every_name() {
    for kind in [DesignFeatureKind::Thicken]
        .into_iter()
        .chain(FACE_OPERATIONS)
    {
        let bind = |copied: fn(i64) -> Vec<i64>| {
            let (operand, topology) = named_twice(copied);
            let states = (topology.clone(), topology);
            bind_operation(kind.clone(), operand, states, &[])
        };
        assert_eq!(
            bind(|face| vec![face]),
            (vec![100], vec![every_name()]),
            "{kind:?}"
        );
        let (_, losses) = bind(|face| vec![face, 20 + face]);
        assert!(!losses.contains(&every_name()), "{kind:?}");
    }
}

#[test]
fn a_surface_deletion_takes_the_face_with_every_name_where_it_deletes_it() {
    // The one deleted face is the face of the one member.
    let counted = F3dLossCode::FeatureDeleteFaceTransitionFacesAssumed.kind();
    for (deleted, expected) in [
        (100, (vec![100], vec![every_name()])),
        (102, (vec![102], vec![counted])),
    ] {
        let (operand, topology) = named_twice(|face| vec![face]);
        let states = (topology.clone(), without_face(&topology, deleted));
        let kind = DesignFeatureKind::SurfaceDeleteFace;
        assert_eq!(
            bind_operation(kind, operand, states, &[]),
            expected,
            "{deleted}"
        );
    }
}

#[test]
fn a_face_operation_takes_no_face_with_every_name_that_it_leaves_unchanged() {
    for kind in FACE_OPERATIONS {
        let (operand, topology) = named_twice(|face| vec![face]);
        let states = (topology.clone(), topology);
        assert_eq!(
            bind_operation(kind.clone(), operand, states, &[104]),
            (vec![], vec![]),
            "{kind:?}"
        );
    }
}

/// `topology` with a plane for each of `planes`: its face, its normal and the
/// height of its origin on the normal, in millimetres. The surface of a face
/// has the slot of the face plus `base`.
fn with_planes(
    mut topology: AsmHistoricalTopology,
    base: i64,
    planes: &[(i64, Vector3, f64)],
) -> AsmHistoricalTopology {
    for &(face, normal, height) in planes {
        let surface = base + face;
        topology.surfaces.push(surface);
        topology.face_surfaces.push(AsmHistoricalCarrierBinding {
            entity: face,
            carrier: surface,
        });
        topology.surface_planes.push(AsmHistoricalPlane {
            surface,
            origin: Point3::new(0.0, 0.0, 0.0) + normal.scale(height),
            normal,
        });
    }
    topology
}

/// A move along z, an offset and a shell, each of 2 mm.
fn sized_scopes() -> [DesignParameterScope; 3] {
    FACE_OPERATIONS.map(|kind| {
        let mut scope = operation_scope(kind);
        match scope.payload_mut() {
            DesignScopePayloadMut::MoveFace(stored) => {
                let mut transform = <[[f64; 4]; 4]>::from(SketchPlacementMatrix::IDENTITY);
                transform[2][3] = 0.2;
                *stored = Some(DesignMoveOperation {
                    transform: transform.try_into().unwrap(),
                    ..DesignMoveOperation::default()
                });
            }
            DesignScopePayloadMut::OffsetFaces(stored) => {
                *stored = Some(DesignOffsetFacesOperation {
                    distance: FiniteReal::new(0.2).unwrap(),
                    distance_record_index: 300,
                    distance_offset: 0,
                });
            }
            DesignScopePayloadMut::Shell(stored) => {
                *stored = Some(DesignShellOperation {
                    thickness: Some(PositiveReal::new(0.2).unwrap()),
                    thickness_record_index: 300,
                    thickness_offset: Some(0),
                    outward: false,
                    outward_offset: 0,
                    tangent_chain: false,
                    rounded_corners: None,
                    outside: None,
                    group_record_index: None,
                    auxiliary_references: Vec::new(),
                });
            }
            _ => panic!("face operation scope"),
        }
        scope
    })
}

#[test]
fn a_member_stays_open_where_the_transitions_state_the_faces_of_its_group() {
    let [x, z] = [(1.0, 0.0), (0.0, 1.0)].map(|(x, z)| Vector3::new(x, 0.0, z));
    let result = |[wall, low, high]: [f64; 3]| {
        vec![(100, x, 0.0), (101, x, wall), (104, z, low), (105, z, high)]
    };
    // Two faces are moved, or left without a wall, and then one or three.
    let moved = [[9.0, 2.0, 7.0], [9.0, 2.0, 5.0]];
    let shelled = [[2.0, 0.0, 5.0], [9.0, 0.0, 5.0]];
    for (scope, [stated, open]) in sized_scopes().iter().zip([moved, moved, shelled]) {
        let bind = |heights| {
            let (operand, topology) = named_twice(|face| vec![face]);
            let input = [(100, x, 0.0), (104, z, 0.0), (105, z, 5.0)];
            let previous = with_planes(topology.clone(), 300, &input);
            let states = (previous, with_planes(topology, 400, &result(heights)));
            bind_member(scope, &[21, 22], operand, states, &[100, 104, 105])
        };
        let kind = scope.kind();
        assert_eq!(bind(stated), (vec![], vec![]), "{kind:?}");
        assert_eq!(bind(open), (vec![100], vec![every_name()]), "{kind:?}");
    }
}

/// `topology` with a cone for each of `cones`, its face and the height of its
/// apex, and with a cylinder for face 107, all along z.
fn with_cones(
    mut topology: AsmHistoricalTopology,
    base: i64,
    cones: &[(i64, f64)],
    cylinder: bool,
) -> AsmHistoricalTopology {
    let axis = Vector3::new(0.0, 0.0, 1.0);
    let mut bind = |face: i64| {
        topology.surfaces.push(base + face);
        topology.face_surfaces.push(AsmHistoricalCarrierBinding {
            entity: face,
            carrier: base + face,
        });
        base + face
    };
    for &(face, height) in cones {
        let surface = bind(face);
        topology.surface_cones.push(AsmHistoricalCone {
            surface,
            apex: Point3::new(3.0, 0.0, height),
            axis,
            half_angle: 0.5,
        });
    }
    if cylinder {
        let surface = bind(107);
        topology.surface_cylinders.push(AsmHistoricalCylinder {
            surface,
            origin: Point3::new(3.0, 0.0, 0.0),
            axis,
            radius: 1.5,
        });
    }
    topology
}

#[test]
fn a_member_stays_open_where_no_selection_of_its_group_has_its_face() {
    let [x, z] = [(1.0, 0.0), (0.0, 1.0)].map(|(x, z)| Vector3::new(x, 0.0, z));
    let [scope, _, _] = sized_scopes();
    let bind = |cones: &[i64], cylinder: bool| {
        let (operand, topology) = named_twice(|face| vec![face]);
        let state = |base: i64, lift: f64| {
            let planes = [(100, x, 0.0), (104, z, lift)];
            let cones = cones.iter().map(|&face| (face, lift)).collect::<Vec<_>>();
            with_cones(
                with_planes(topology.clone(), base, &planes),
                base,
                &cones,
                cylinder,
            )
        };
        let states = (state(300, 0.0), state(400, 2.0));
        bind_member(&scope, &[21, 22], operand, states, &[100, 104, 106, 107])
    };
    assert_eq!(bind(&[106], true), (vec![], vec![]));
    assert_eq!(bind(&[106, 107], false), (vec![100], vec![every_name()]));
}

#[test]
fn a_member_takes_the_face_of_an_earlier_feature_that_the_motion_shows() {
    let [x, z] = [(1.0, 0.0), (0.0, 1.0)].map(|(x, z)| Vector3::new(x, 0.0, z));
    let prior_feature = F3dLossCode::FeatureFaceRecipePriorFeatureAssumed.kind();
    // The recipe names face 100. The operation has a second member and states a
    // motion of 2; the face rises by the first height.
    for (scope, moves) in sized_scopes().iter().zip([true, true, false]) {
        let bind = |heights: [f64; 2]| {
            let (operand, topology) = named_by_references(tetrahedron_topology(), [-5; 4]);
            let state = |base, [own, other]: [f64; 2]| {
                with_planes(topology.clone(), base, &[(100, z, own), (101, x, other)])
            };
            let states = (state(300, [0.0, 0.0]), state(400, heights));
            bind_member(scope, &[21, 22], operand, states, &[100, 101])
        };
        let kind = scope.kind();
        let shown = if moves {
            (vec![100], vec![prior_feature.clone()])
        } else {
            (vec![], vec![])
        };
        assert_eq!(bind([2.0, 0.0]), shown, "{kind:?}");
        assert_eq!(bind([3.0, 0.0]), (vec![], vec![]), "{kind:?}");
    }
}

#[test]
fn the_sole_member_of_an_offset_takes_the_face_that_the_offset_consumes() {
    let [x, z] = [(1.0, 0.0), (0.0, 1.0)].map(|(x, z)| Vector3::new(x, 0.0, z));
    let [_, scope, _] = sized_scopes();
    let bind = |members: &[u32], wall: f64| {
        // The recipe names no face.
        let (mut operand, topology) = named_by_references(tetrahedron_topology(), [-5; 4]);
        operand.recipe_references.clear();
        let previous = with_planes(topology.clone(), 300, &[(100, z, 0.0), (101, x, 0.0)]);
        let result = with_planes(without_face(&topology, 100), 300, &[(101, x, wall)]);
        bind_member(&scope, members, operand, (previous, result), &[101])
    };
    let consumed = F3dLossCode::FeatureOffsetFacesConsumedFaceAssumed.kind();
    assert_eq!(bind(&[21], 0.0), (vec![100], vec![consumed]));
    assert_eq!(bind(&[21], 1.0), (vec![], vec![]));
    assert_eq!(bind(&[21, 22], 0.0), (vec![], vec![]));
}

/// The step deletes the faces 100 to 102. The two names of the first operand
/// share the reference 30 with each of these faces.
#[test]
fn a_surface_deletion_takes_the_deleted_face_that_each_name_of_its_first_operand_gives() {
    let bind = |own: &[i64], next: &[i64]| {
        let mut topology = two_tetrahedra_topology();
        topology.persistent_subentity_tags = (100..103)
            .map(|face| {
                let mut references = vec![30];
                references.extend(own.contains(&face).then_some(40));
                references.extend(next.contains(&face).then_some(50));
                face_name_tag(face, "2", &references)
            })
            .collect();
        let mut operand = face_operand_21(1, &[0, 0]);
        operand.recipe_kind = ConstructionRecipeKind::Face;
        operand.recipe_references = vec![
            recipe_operand_reference(0, "2", 30, &[100, 101, 102]),
            recipe_operand_reference(0, "2", 40, own),
            recipe_operand_reference(0, "2", 50, next),
        ];
        let result = [100, 101, 102]
            .into_iter()
            .fold(topology.clone(), |state, face| without_face(&state, face));
        let scope = operation_scope(DesignFeatureKind::SurfaceDeleteFace);
        bind_member(&scope, &[21, 22, 23], operand, (topology, result), &[])
    };
    let first = F3dLossCode::FeatureSurfaceDeleteFaceFirstOperandAssumed.kind();
    assert_eq!(bind(&[100], &[100, 101]), (vec![100], vec![first]));
    assert_eq!(bind(&[100], &[101]), (vec![], vec![]));
}
