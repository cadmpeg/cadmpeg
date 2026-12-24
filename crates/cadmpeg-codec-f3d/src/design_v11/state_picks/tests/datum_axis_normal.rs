// SPDX-License-Identifier: Apache-2.0
//! Planar faces that a datum axis names and its stored direction is, or is
//! not, normal to.

use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::{Point3, Vector3};

use super::*;

/// The normal of a planar face, or no plane.
type Normal = Option<[f64; 3]>;

const AXIS: Normal = Some([0.6, 0.0, -0.8]);
const REVERSED: Normal = Some([-0.6, 0.0, 0.8]);
const SLANTED: Normal = Some([0.8, 0.0, 0.6]);

fn face_id(slot: usize) -> String {
    format!("f3d:brep:entity#{slot}")
}

/// The faces that the one input of a datum axis along `AXIS` resolves, and the
/// messages of `feature.datum-element-unresolved`. The input has `relation` and
/// names one face of the entering state for each of `normals`, as a referenced
/// candidate where `candidates` is set and else as a resolved slot.
fn resolved(
    relation: &str,
    candidates: bool,
    normals: &[Normal],
) -> (Option<Vec<EntityRef>>, Vec<String>) {
    let base = feature(
        "f3d:model:feature#base",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let scope = scope_at(DesignFeatureKind::WorkAxis, SCOPE);
    let operation = json::from_value(cadmpeg_core::json!({
        "kind": "datum", "value": {
            "element": {"kind": "axis", "value": {
                "inputs": [{
                    "role": {"subject": "whole", "relation": {"kind": relation}},
                    "reference": {"kind": "picks", "value": {
                        "at": {"kind": "input"}, "picks": {"kind": "named", "value": [{
                            "target": {"kind": "native", "value": {}},
                            "native": {"codec": "f3d", "value": {"kind": "integers", "value": [101]}}
                        }]}
                    }}
                }],
                "after": [],
                "resolved": {
                    "origin": {"x": 1.0, "y": 2.0, "z": 3.0},
                    "direction": {"x": 0.6, "y": 0.0, "z": -0.8}
                },
                "resolved_in": {}
            }}, "native_options": {}, "source_settings": {}
        }
    }))
    .unwrap();
    let datum = feature("f3d:model:feature#datum", Some(&scope.id), operation);
    let base_id = base.id.clone();
    let mut topology = Topology::default();
    for (slot, normal) in (7..).zip(normals) {
        let surface = SurfaceId::mint(format!("f3d:brep:surface#{slot}")).unwrap();
        let geometry = match *normal {
            Some([x, y, z]) => SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(1.0, 2.0, 3.0),
                    Vector3::new(x, y, z),
                    Vector3::new(0.0, 1.0, 0.0),
                )
                .unwrap(),
            ),
            None => SolvedSurfaceGeometry::Unknown { record: None },
        };
        topology.surfaces.push(Surface {
            id: surface.clone(),
            geometry: SurfaceGeometry::Solved(geometry),
            source_object: None,
        });
        let mut face = bare_face(&face_id(slot));
        face.surface = surface;
        topology.faces.push(face);
    }
    let (mut ir, definition) = base_ir(vec![base, datum], Some((&base_id, topology)));
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    let slots = (7..).take(normals.len()).collect::<Vec<i64>>();
    let mut operand = face_operand(101, 0, if candidates { Vec::new() } else { slots });
    if candidates {
        operand.recipe_program = vec![0, -1];
        operand.candidate_faces = (7..)
            .take(normals.len())
            .map(|slot| FaceId::mint(face_id(slot)).unwrap())
            .collect();
    }
    records.design_face_operands.push(operand);
    let mut losses = Vec::new();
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
    let FeatureOperation::Datum(datum) = &ir.design.features[1].definition.operation else {
        panic!("expected datum")
    };
    let DatumElement::Axis(axis) = &datum.element else {
        panic!("expected axis")
    };
    let Some(InputReference::Picks(selection)) = &axis.inputs[0].reference else {
        panic!("expected picks")
    };
    let Picks::Named(members) = &selection.picks else {
        panic!("expected named picks")
    };
    let unresolved = losses
        .into_iter()
        .filter(|loss| loss.code == F3dLossCode::FeatureDatumElementUnresolved.kind())
        .map(|loss| loss.message)
        .collect();
    (members.as_slice()[0].resolved.clone(), unresolved)
}

#[test]
fn a_perpendicular_axis_names_no_planar_face_that_its_direction_is_not_normal_to() {
    let face = |slot| Some(vec![EntityRef::Face(FaceId::mint(face_id(slot)).unwrap())]);
    for candidates in [false, true] {
        for normal in [AXIS, REVERSED, None] {
            assert_eq!(
                resolved("perpendicular", candidates, &[normal]),
                (face(7), Vec::new()),
                "{normal:?}"
            );
        }
        let (found, unresolved) = resolved("perpendicular", candidates, &[SLANTED]);
        assert_eq!(found, None);
        let [message] = unresolved.as_slice() else {
            panic!("one loss: {unresolved:?}")
        };
        assert!(
            message.contains("face slot 7 is a planar face that the stored direction of the axis is not normal to"),
            "{message}"
        );
        // Only the perpendicular relation compares the two directions.
        assert_eq!(
            resolved("coincident", candidates, &[SLANTED]),
            (face(7), Vec::new())
        );
    }
}

#[test]
fn the_direction_of_a_perpendicular_axis_decides_between_its_candidates() {
    let face = Some(vec![EntityRef::Face(FaceId::mint(face_id(8)).unwrap())]);
    assert_eq!(
        resolved("perpendicular", true, &[SLANTED, AXIS]),
        (face, Vec::new())
    );
    let (found, unresolved) = resolved("perpendicular", true, &[REVERSED, AXIS]);
    assert_eq!(found, None);
    assert_eq!(unresolved.len(), 1);
}
