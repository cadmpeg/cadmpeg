// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::geometry::{
    analytic::PlaneSurface, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{ShellId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{Face, FaceLoops, Sense};

/// A face of the input state: its slot, a point, and its normal, or no plane.
type StoredFace = (i64, Option<([f64; 3], [f64; 3])>);

const X: [f64; 3] = [1.0, 0.0, 0.0];
const Y: [f64; 3] = [0.0, 1.0, 0.0];
const Z: [f64; 3] = [0.0, 0.0, 1.0];

/// Whether the roles of a plane with one input of `relation` over two picks
/// stay unchecked, and how many of the picks keep their native identity. The
/// picks select the slots `first` and `second` of the state that holds
/// `faces`; the solved plane holds `origin` with the normal `normal`.
fn unchecked(
    relation: &str,
    faces: &[StoredFace],
    picks: (&[i64], &[i64]),
    solved: ([f64; 3], [f64; 3]),
) -> (bool, usize) {
    let losses = losses(relation, faces, picks, solved, false, 1);
    let kept = count(&losses, F3dLossCode::WorkPlaneInputRolesUnchecked);
    assert!((1..=2).contains(&kept), "the loss of another plane stays");
    (
        kept == 2,
        count(&losses, F3dLossCode::FeatureDatumElementUnresolved),
    )
}

fn count(losses: &[LossNote], code: F3dLossCode) -> usize {
    let kind = code.kind();
    losses.iter().filter(|loss| loss.code == kind).count()
}

/// The losses of `copies` equal planes, each with the unchecked roles before
/// the walk, and of one other plane. With `candidates`, the recipes of the
/// picks select no face and refer to the faces of the slots.
fn losses(
    relation: &str,
    faces: &[StoredFace],
    (first, second): (&[i64], &[i64]),
    (origin, normal): ([f64; 3], [f64; 3]),
    candidates: bool,
    copies: usize,
) -> Vec<LossNote> {
    let base = feature(
        "f3d:model:feature#base",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let scope = scope_at(DesignFeatureKind::WorkPlane, SCOPE);
    let axis = if normal[2].abs() < 0.5 { Z } else { X };
    let pick = |record: i64| {
        cadmpeg_core::json!({
            "target": {"kind": "native", "value": {}},
            "native": {"codec": "f3d", "value": {"kind": "integers", "value": [record]}}
        })
    };
    let point = |[x, y, z]: [f64; 3]| cadmpeg_core::json!({"x": x, "y": y, "z": z});
    let operation: FeatureOperation = json::from_value(cadmpeg_core::json!({
        "kind": "datum", "value": {
            "element": {"kind": "plane", "value": {
                "inputs": [{
                    "role": {"subject": "whole", "relation": {"kind": relation}},
                    "reference": {"kind": "picks", "value": {
                        "at": {"kind": "input"},
                        "picks": {"kind": "named", "value": [pick(101), pick(102)]}
                    }}
                }],
                "after": [],
                "resolved": {
                    "origin": point(origin), "normal": point(normal), "x_axis": point(axis)
                },
                "resolved_in": {}
            }}, "native_options": {}, "source_settings": {}
        }
    }))
    .unwrap();
    let planes = (0..copies)
        .map(|copy| {
            let id = format!("f3d:model:feature#datum-{copy}");
            feature(&id, Some(&scope.id), operation.clone())
        })
        .collect::<Vec<_>>();
    let base_id = base.id.clone();
    let vector = |[x, y, z]: [f64; 3]| Vector3::new(x, y, z);
    let topology = Topology {
        surfaces: faces
            .iter()
            .map(|(slot, plane)| Surface {
                id: SurfaceId::mint(format!("f3d:brep:surface#{slot}")).unwrap(),
                geometry: SurfaceGeometry::Solved(match plane {
                    Some(([x, y, z], normal)) => SolvedSurfaceGeometry::Plane(
                        PlaneSurface::try_new(
                            Point3::new(*x, *y, *z),
                            vector(*normal),
                            vector(if normal[2].abs() < 0.5 { Z } else { X }),
                        )
                        .unwrap(),
                    ),
                    None => SolvedSurfaceGeometry::Unknown { record: None },
                }),
                source_object: None,
            })
            .collect(),
        faces: faces
            .iter()
            .map(|(slot, _)| Face {
                id: FaceId::mint(format!("f3d:brep:entity#{slot}")).unwrap(),
                shell: ShellId::mint("f3d:brep:shell#1").unwrap(),
                surface: SurfaceId::mint(format!("f3d:brep:surface#{slot}")).unwrap(),
                sense: Sense::Forward,
                loops: FaceLoops::Unspecified { loops: Vec::new() },
                name: None,
                color: None,
                tolerance: None,
            })
            .collect(),
        ..Topology::default()
    };
    let roles = F3dLossCode::WorkPlaneInputRolesUnchecked;
    let mut losses = planes
        .iter()
        .map(|plane| plane.id.as_str())
        .chain(["f3d:model:feature#datum"])
        .map(|id| {
            roles.note(format!(
                "feature {id}: the plane states the roles of its inputs"
            ))
        })
        .collect::<Vec<_>>();
    let features = std::iter::once(base).chain(planes).collect();
    let (mut ir, definition) = base_ir(features, Some((&base_id, topology)));
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    for (record, ordinal, slots) in [(101, 0, first), (102, 1, second)] {
        let selected = if candidates {
            Vec::new()
        } else {
            slots.to_vec()
        };
        let mut operand = face_operand(record, ordinal, selected);
        if candidates {
            operand.recipe_program = vec![0, -1];
            operand.candidate_faces = slots
                .iter()
                .map(|slot| FaceId::mint(format!("f3d:brep:entity#{slot}")).unwrap())
                .collect();
        }
        records.design_face_operands.push(operand);
    }
    resolve(
        &mut ir,
        &records,
        &definition,
        &Inputs {
            scope_histories: &HashMap::new(),
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        },
        &mut Vec::new(),
        &mut losses,
    )
    .unwrap();
    losses
}

#[test]
fn a_plane_midway_between_its_two_faces_has_checked_roles() {
    let half = 0.5_f64.sqrt();
    for (label, faces, solved) in [
        (
            "parallel faces",
            [
                (7, Some(([0.0, 3.0, 1.0], X))),
                (8, Some(([10.0, -2.0, 4.0], X))),
            ],
            ([5.0, 9.0, 9.0], X),
        ),
        (
            "opposite normals",
            [
                (7, Some(([0.0, 0.0, 0.0], X))),
                (8, Some(([10.0, 0.0, 0.0], [-1.0, 0.0, 0.0]))),
            ],
            ([5.0, 0.0, 0.0], [-1.0, 0.0, 0.0]),
        ),
        (
            "faces that meet at a right angle",
            [
                (7, Some(([0.0, 0.0, 0.0], X))),
                (8, Some(([0.0, 0.0, 0.0], Y))),
            ],
            ([0.0, 0.0, 6.0], [half, -half, 0.0]),
        ),
    ] {
        assert_eq!(
            unchecked("midway", &faces, (&[7], &[8]), solved),
            (false, 0),
            "{label}"
        );
    }
}

#[test]
fn a_pick_of_several_faces_in_one_plane_checks_the_roles_and_stays_native() {
    let faces = [
        (7, Some(([0.0, 0.0, 0.0], X))),
        (8, Some(([0.0, 50.0, 0.0], [-1.0, 0.0, 0.0]))),
        (9, Some(([10.0, 0.0, 0.0], X))),
        (10, Some(([10.0, 0.0, 70.0], X))),
    ];
    assert_eq!(
        unchecked("midway", &faces, (&[7, 8], &[9, 10]), ([5.0, 0.0, 0.0], X)),
        (false, 2)
    );
}

#[test]
fn referenced_candidates_prove_the_roles_with_an_assumption() {
    let absent = 99;
    let faces = [
        (7, Some(([0.0, 0.0, 0.0], X))),
        (8, Some(([0.0, 50.0, 0.0], [-1.0, 0.0, 0.0]))),
        (9, Some(([10.0, 0.0, 0.0], X))),
        (10, Some(([10.0, 0.0, 70.0], X))),
    ];
    let proven = |first: &[i64], second: &[i64], at: f64| {
        let losses = losses(
            "midway",
            &faces,
            (first, second),
            ([at, 0.0, 0.0], X),
            true,
            1,
        );
        (
            count(&losses, F3dLossCode::WorkPlaneInputRolesUnchecked) == 1,
            count(&losses, F3dLossCode::FeatureDatumReferencedFaceAssumed),
        )
    };
    assert_eq!(proven(&[7, 8, absent], &[9, 10], 5.0), (true, 1));
    assert_eq!(proven(&[7, 8, absent], &[9, 10], 5.1), (false, 0));
}

#[test]
fn each_of_many_planes_loses_its_unchecked_roles() {
    const PLANES: usize = 40;
    let faces = [
        (7, Some(([0.0, 0.0, 0.0], X))),
        (8, Some(([10.0, 0.0, 0.0], X))),
    ];
    for (at, kept) in [(5.0, 1), (5.1, PLANES + 1)] {
        let losses = losses(
            "midway",
            &faces,
            (&[7], &[8]),
            ([at, 0.0, 0.0], X),
            false,
            PLANES,
        );
        assert_eq!(
            count(&losses, F3dLossCode::WorkPlaneInputRolesUnchecked),
            kept
        );
    }
}

#[test]
fn a_record_with_another_operand_or_conflicting_faces_has_no_sole_faces() {
    use super::super::{BodyRecipeSlots, OperandSlots};
    let records = Records::default();
    let key = (STREAM, SCOPE, 101);
    let read = |edit: &dyn Fn(&mut OperandSlots<'_>)| {
        let mut slots = OperandSlots::new(&records, &HashMap::new(), &mut Vec::new());
        slots.faces.insert(key, Some((vec![7], false)));
        slots.datum_face_candidates.insert(key, Some(vec![8]));
        edit(&mut slots);
        slots.sole_faces(key)
    };
    let recipe = |body, face| Some(BodyRecipeSlots { body, face });
    assert_eq!(read(&|_| {}), Some((vec![7], false)));
    assert_eq!(
        read(&|slots| {
            slots.faces.remove(&key);
        }),
        Some((vec![8], true))
    );
    assert_eq!(
        read(&|slots| {
            slots.faces.remove(&key);
            slots.bodies.insert(key, recipe(None, Some(9)));
        }),
        Some((vec![9], false))
    );
    let refused: [&dyn Fn(&mut OperandSlots<'_>); 7] = [
        &|slots| {
            slots.edges.insert(key, Some((vec![1], false)));
        },
        &|slots| {
            slots.edges.insert(key, None);
        },
        &|slots| {
            slots.vertices.insert(key, Some((vec![1], false)));
        },
        &|slots| {
            slots.bodies.insert(key, recipe(Some(1), None));
        },
        &|slots| {
            slots.bodies.insert(key, None);
        },
        &|slots| {
            slots.faces.insert(key, None);
            slots.bodies.insert(key, recipe(None, Some(9)));
        },
        &|slots| {
            slots.faces.remove(&key);
            slots.datum_face_candidates.insert(key, None);
        },
    ];
    for (ordinal, edit) in refused.into_iter().enumerate() {
        assert_eq!(read(edit), None, "{ordinal}");
    }
}

#[test]
fn a_plane_that_its_two_picks_do_not_prove_keeps_unchecked_roles() {
    let first = (7, Some(([0.0, 0.0, 0.0], X)));
    let second = (8, Some(([10.0, 0.0, 0.0], X)));
    let middle = ([5.0, 0.0, 0.0], X);
    let pair: (&[i64], &[i64]) = (&[7], &[8]);
    for (label, relation, faces, picks, solved) in [
        (
            "another relation",
            "coincident",
            vec![first, second],
            pair,
            middle,
        ),
        (
            "beside the middle",
            "midway",
            vec![first, second],
            pair,
            ([5.1, 0.0, 0.0], X),
        ),
        (
            "across the faces",
            "midway",
            vec![first, second],
            pair,
            ([5.0, 0.0, 0.0], Y),
        ),
        (
            "two faces of one plane",
            "midway",
            vec![first, (8, Some(([0.0, 9.0, 0.0], X)))],
            pair,
            ([0.0, 0.0, 0.0], X),
        ),
        (
            "a face without a plane",
            "midway",
            vec![first, (8, None)],
            pair,
            middle,
        ),
        (
            "a pick of two planes",
            "midway",
            vec![first, second, (9, Some(([11.0, 0.0, 0.0], X)))],
            (&[7], &[8, 9]),
            middle,
        ),
        (
            "a selected face that the input state does not hold",
            "midway",
            vec![first, second],
            (&[7, 99], &[8]),
            middle,
        ),
        (
            "a pick of no live face",
            "midway",
            vec![first, second],
            (&[7], &[99]),
            middle,
        ),
    ] {
        assert!(unchecked(relation, &faces, picks, solved).0, "{label}");
    }
}
