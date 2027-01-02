// SPDX-License-Identifier: Apache-2.0
//! Datum inputs whose faces the solved datum selects.

use super::*;
use crate::design::scope_histories::ScopeHistories;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, InputReference, PlaneValue,
};
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
use cadmpeg_ir::geometry::{InlineSurface, SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::Sense;

fn plane(slot: i64, origin: [f64; 3], normal: [f64; 3]) -> (i64, SolvedSurfaceGeometry) {
    let x_axis = if normal[0] == 0.0 {
        Vector3::new(1.0, 0.0, 0.0)
    } else {
        Vector3::new(0.0, 1.0, 0.0)
    };
    let origin = Point3::new(origin[0], origin[1], origin[2]);
    let normal = Vector3::new(normal[0], normal[1], normal[2]);
    let surface = PlaneSurface::try_new(origin, normal, x_axis).unwrap();
    (slot, SolvedSurfaceGeometry::Plane(surface))
}

fn cylinder(slot: i64, origin: [f64; 3]) -> (i64, SolvedSurfaceGeometry) {
    let surface = CylinderSurface::try_new(
        Point3::new(origin[0], origin[1], origin[2]),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        2.0,
    )
    .unwrap();
    (slot, SolvedSurfaceGeometry::Cylinder(surface))
}

fn input(relation: &str, records: &[u32], value: serde_json::Value) -> serde_json::Value {
    let picks: Vec<_> = records
        .iter()
        .map(|record| {
            cadmpeg_core::json!({
                "target": {"kind": "native", "value": {}},
                "native": {"codec": "f3d", "value": {"kind": "integers", "value": [record]}}
            })
        })
        .collect();
    let mut input = cadmpeg_core::json!({
        "role": {"subject": "whole", "relation": {"kind": relation}},
        "reference": {"kind": "picks", "value": {
            "at": {"kind": "input"}, "picks": {"kind": "named", "value": picks}
        }}
    });
    if !value.is_null() {
        input["value"] = value;
    }
    input
}

fn settle(
    element: &str,
    resolved: &serde_json::Value,
    input: &serde_json::Value,
    faces: Vec<(i64, SolvedSurfaceGeometry)>,
    recipes: &[&[i64]],
) -> (Vec<Option<i64>>, Vec<LossNote>) {
    settle_with(element, resolved, input, faces, recipes, Vec::new())
}

/// [`settle`] with the losses `losses` of the earlier projection.
fn settle_with(
    element: &str,
    resolved: &serde_json::Value,
    input: &serde_json::Value,
    faces: Vec<(i64, SolvedSurfaceGeometry)>,
    recipes: &[&[i64]],
    losses: Vec<LossNote>,
) -> (Vec<Option<i64>>, Vec<LossNote>) {
    let inputs = cadmpeg_core::json!([input]);
    settle_states(
        element,
        resolved,
        &inputs,
        [faces, Vec::new()],
        recipes,
        losses,
    )
}

fn topology_of(faces: Vec<(i64, SolvedSurfaceGeometry)>) -> Topology {
    let mut topology = Topology::default();
    for (slot, geometry) in faces {
        let mut face = bare_face(&format!("f3d:brep:entity#{slot}"));
        let surface = SurfaceId::mint(format!("f3d:brep:surface#{slot}")).unwrap();
        face.surface = surface.clone();
        face.sense = Sense::Forward;
        topology.faces.push(face);
        topology
            .surfaces
            .push(Surface::new(surface, SurfaceGeometry::Solved(geometry)));
    }
    topology
}

/// The first of `inputs` with the faces of the entering state and those that
/// a state after the datum states again.
fn settle_states(
    element: &str,
    resolved: &serde_json::Value,
    inputs: &serde_json::Value,
    [faces, later]: [Vec<(i64, SolvedSurfaceGeometry)>; 2],
    recipes: &[&[i64]],
    losses: Vec<LossNote>,
) -> (Vec<Option<i64>>, Vec<LossNote>) {
    let scope = scope_at(DesignFeatureKind::WorkPlane, SCOPE);
    let operation = cadmpeg_core::json!({
        "kind": "datum", "value": {
            "element": {"kind": element, "value": {
                "inputs": inputs, "after": [], "resolved_in": {}, "resolved": resolved
            }}, "native_options": {}, "source_settings": {}
        }
    });
    let (slots, losses, _) = settle_scope(scope, operation, [faces, later], recipes, losses);
    (slots, losses)
}

/// [`settle_states`] for the datum `operation` of `scope`, and the datum after
/// it.
fn settle_scope(
    scope: DesignParameterScope,
    operation: serde_json::Value,
    [faces, later]: [Vec<(i64, SolvedSurfaceGeometry)>; 2],
    recipes: &[&[i64]],
    mut losses: Vec<LossNote>,
) -> (Vec<Option<i64>>, Vec<LossNote>, DatumElement) {
    let base = feature(
        "f3d:model:feature#base",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let operation = json::from_value(operation).unwrap();
    let datum = feature("f3d:model:feature#datum", Some(&scope.id), operation);
    let base_id = base.id.clone();
    let datum_id = datum.id.clone();
    let (mut ir, definition) = base_ir(vec![base, datum], Some((&base_id, topology_of(faces))));
    if !later.is_empty() {
        let mut evaluation = ir.design.evaluations[0].clone();
        evaluation.id = EvaluationId::mint("f3d:eval:evaluation#after-2").unwrap();
        evaluation.of = Evaluated::State(Position::After(Member::Feature(datum_id)));
        evaluation.content.as_mut().unwrap().delta.records = topology_of(later);
        ir.design.evaluations.push(evaluation);
    }
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    for (record, slots) in (101..).zip(recipes) {
        let mut operand = face_operand(record, record - 101, Vec::new());
        operand.recipe_program = vec![0, -1];
        operand.candidate_faces = slots
            .iter()
            .map(|slot| FaceId::mint(format!("f3d:brep:entity#{slot}")).unwrap())
            .collect();
        records.design_face_operands.push(operand);
    }
    let mut marks = Vec::new();
    resolve(
        &mut ir,
        &records,
        &definition,
        &Inputs {
            scope_histories: &ScopeHistories::default(),
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        },
        &mut marks,
        &mut losses,
    )
    .unwrap();
    let FeatureOperation::Datum(datum) = &ir.design.features[1].definition.operation else {
        panic!("expected a datum")
    };
    let inputs: &[ConstructionInput] = match &datum.element {
        DatumElement::Plane(plane) => &plane.inputs,
        DatumElement::Axis(axis) => &axis.inputs,
        _ => panic!("expected a plane or an axis"),
    };
    let Some(InputReference::Picks(selection)) = &inputs[0].reference else {
        panic!("expected picks")
    };
    let Picks::Named(members) = &selection.picks else {
        panic!("expected named picks")
    };
    let slots = members
        .as_slice()
        .iter()
        .map(|pick| {
            let [EntityRef::Face(face)] = pick.resolved.as_deref()? else {
                panic!("expected one face")
            };
            face.as_str().rsplit_once('#')?.1.parse().ok()
        })
        .collect();
    if losses.is_empty() {
        assert!(marks
            .iter()
            .all(|mark| mark.exactness == Exactness::Derived));
        assert_eq!(marks.len(), members.as_slice().len());
    }
    (slots, losses, datum.element.clone())
}

fn plane_x(x: f64) -> serde_json::Value {
    cadmpeg_core::json!({
        "origin": {"x": x, "y": 1.0, "z": 2.0},
        "normal": {"x": 1.0, "y": 0.0, "z": 0.0},
        "x_axis": {"x": 0.0, "y": 1.0, "z": 0.0}
    })
}

fn axis_z(x: f64, z: f64) -> serde_json::Value {
    cadmpeg_core::json!({
        "origin": {"x": x, "y": 0.0, "z": z},
        "direction": {"x": 0.0, "y": 0.0, "z": 1.0}
    })
}

#[track_caller]
fn assert_code(losses: &[LossNote], code: F3dLossCode) {
    assert!(
        losses.iter().any(|loss| loss.code == code.kind()),
        "{losses:?}"
    );
}

#[test]
fn a_midplane_selects_the_one_pair_of_faces_that_it_lies_midway_between() {
    let midway = || input("midway", &[101, 102], serde_json::Value::Null);
    let faces = || {
        vec![
            plane(1, [2.0, 0.0, 0.0], [-1.0, 0.0, 0.0]),
            plane(2, [8.0, 5.0, 0.0], [1.0, 0.0, 0.0]),
            plane(3, [9.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
            plane(4, [0.0, 0.0, 7.0], [0.0, 0.0, 1.0]),
        ]
    };
    let one: &[&[i64]] = &[&[1], &[2]];
    let several: &[&[i64]] = &[&[1, 4], &[3, 2, 99]];
    for recipes in [one, several] {
        let (slots, losses) = settle("plane", &plane_x(5.0), &midway(), faces(), recipes);
        assert_eq!(slots, [Some(1), Some(2)]);
        assert!(losses.is_empty(), "{losses:?}");
    }

    let (slots, losses) = settle("plane", &plane_x(6.0), &midway(), faces(), one);
    assert_eq!(slots, [Some(1), Some(2)]);
    assert_code(&losses, F3dLossCode::FeatureDatumReferencedFaceAssumed);

    let mut twice = faces();
    twice.push(plane(5, [8.0, -5.0, 0.0], [1.0, 0.0, 0.0]));
    let (slots, losses) = settle("plane", &plane_x(5.0), &midway(), twice, &[&[1], &[2, 5]]);
    assert_eq!(slots, [Some(1), None]);
    assert_code(&losses, F3dLossCode::FeatureDatumElementUnresolved);
}

#[test]
fn only_a_midplane_between_its_two_faces_withdraws_its_unchecked_roles() {
    let earlier = [
        (F3dLossCode::WorkPlaneInputRolesUnchecked, "datum"),
        (F3dLossCode::WorkPlaneInputRolesUnchecked, "other"),
        (F3dLossCode::WorkPlaneOffsetParentInferred, "datum"),
        (F3dLossCode::WorkPlaneEdgeListAssumed, "datum"),
    ]
    .map(|(code, feature)| {
        let id = format!("f3d:model:feature#{feature}");
        code.note(format!("feature {id}: assumed")).about(&id)
    });
    let faces = || {
        vec![
            plane(1, [2.0, 0.0, 0.0], [-1.0, 0.0, 0.0]),
            plane(2, [8.0, 5.0, 0.0], [1.0, 0.0, 0.0]),
            plane(3, [5.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
            plane(4, [5.0, 9.0, 0.0], [-1.0, 0.0, 0.0]),
            plane(5, [8.0, -5.0, 0.0], [1.0, 0.0, 0.0]),
        ]
    };
    let angle = cadmpeg_core::json!({"kind": "angle", "value": {"kind": "literal", "value": 0.0}});
    let none = serde_json::Value::Null;
    for (relation, value, x, recipes, withdrawn) in [
        ("midway", &none, 5.0, [&[1][..], &[2]], true),
        ("midway", &none, 5.0, [&[1, 3], &[2, 99]], true),
        ("midway", &none, 6.0, [&[1], &[2]], false),
        ("midway", &none, 5.0, [&[3], &[4]], false),
        ("midway", &none, 5.0, [&[1], &[2, 5]], false),
        ("angle", &angle, 5.0, [&[1], &[2]], false),
    ] {
        let records: &[u32] = if relation == "angle" {
            &[101]
        } else {
            &[101, 102]
        };
        let (_, losses) = settle_with(
            "plane",
            &plane_x(x),
            &input(relation, records, value.clone()),
            faces(),
            &recipes,
            earlier.to_vec(),
        );
        let left = losses
            .into_iter()
            .filter(|loss| earlier.contains(loss))
            .collect::<Vec<_>>();
        assert_eq!(
            left,
            earlier[usize::from(withdrawn)..],
            "{relation} {x} {recipes:?}"
        );
    }
}

#[test]
fn an_angle_plane_selects_the_face_that_it_meets_at_its_angle() {
    let angle = |value: f64| {
        input(
            "angle",
            &[101],
            cadmpeg_core::json!({"kind": "angle", "value": {"kind": "literal", "value": value}}),
        )
    };
    let faces = || {
        vec![
            plane(1, [0.0, 0.0, 7.0], [0.0, 0.0, 1.0]),
            plane(2, [3.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        ]
    };
    let quarter = std::f64::consts::FRAC_PI_2;
    let (slots, losses) = settle("plane", &plane_x(5.0), &angle(quarter), faces(), &[&[1, 2]]);
    assert_eq!(slots, [Some(1)]);
    assert!(losses.is_empty(), "{losses:?}");

    let (slots, losses) = settle("plane", &plane_x(5.0), &angle(1.0), faces(), &[&[1]]);
    assert_eq!(slots, [Some(1)]);
    assert_code(&losses, F3dLossCode::FeatureDatumReferencedFaceAssumed);
}

#[test]
fn a_normal_axis_selects_the_plane_face_that_holds_its_origin() {
    let normal = || input("perpendicular", &[101], serde_json::Value::Null);
    let faces = || {
        vec![
            plane(1, [9.0, 9.0, 7.0], [0.0, 0.0, -1.0]),
            plane(2, [0.0, 0.0, 3.0], [0.0, 0.0, 1.0]),
        ]
    };
    let (slots, losses) = settle("axis", &axis_z(1.0, 7.0), &normal(), faces(), &[&[1, 2]]);
    assert_eq!(slots, [Some(1)]);
    assert!(losses.is_empty(), "{losses:?}");

    let (slots, losses) = settle("axis", &axis_z(1.0, 5.0), &normal(), faces(), &[&[1]]);
    assert_eq!(slots, [Some(1)]);
    assert_code(&losses, F3dLossCode::FeatureDatumReferencedFaceAssumed);

    // The axis runs in the plane of the one referenced face.
    let turned = vec![plane(1, [1.0, 0.0, 0.0], [1.0, 0.0, 0.0])];
    let (slots, losses) = settle("axis", &axis_z(1.0, 7.0), &normal(), turned, &[&[1]]);
    assert_eq!(slots, [None]);
    assert_code(&losses, F3dLossCode::FeatureDatumElementUnresolved);
}

#[test]
fn an_axis_normal_to_a_face_at_a_point_refuses_a_face_with_another_normal() {
    let inputs = cadmpeg_core::json!([
        input("perpendicular", &[101], serde_json::Value::Null),
        {"role": {"subject": "whole", "relation": {"kind": "coincident"}}}
    ]);
    for (normal, slot) in [([1.0, 0.0, 0.0], None), ([0.0, 0.0, 1.0], Some(1))] {
        let faces = vec![plane(1, [1.0, 0.0, 0.0], normal)];
        let (slots, losses) = settle_states(
            "axis",
            &axis_z(1.0, 7.0),
            &inputs,
            [faces, Vec::new()],
            &[&[1]],
            Vec::new(),
        );
        assert_eq!(slots, [slot]);
        let code = match slot {
            Some(_) => F3dLossCode::FeatureDatumReferencedFaceAssumed,
            None => F3dLossCode::FeatureDatumElementUnresolved,
        };
        assert_code(&losses, code);
    }
}

#[test]
fn a_normal_axis_keeps_a_face_that_another_state_holds_turned() {
    let inputs = cadmpeg_core::json!([input("perpendicular", &[101], serde_json::Value::Null)]);
    let (slots, losses) = settle_states(
        "axis",
        &axis_z(1.0, 7.0),
        &inputs,
        [
            vec![plane(1, [0.0, 0.0, 7.0], [0.0, 0.0, 1.0])],
            vec![plane(1, [0.0, 0.0, 7.0], [1.0, 0.0, 0.0])],
        ],
        &[&[1]],
        Vec::new(),
    );
    assert_eq!(slots, [Some(1)]);
    assert_code(&losses, F3dLossCode::FeatureDatumReferencedFaceAssumed);
}

#[test]
fn an_axis_of_a_face_selects_the_cylinder_about_it() {
    let axis_of = || input("axis_of", &[101], serde_json::Value::Null);
    let faces = || {
        vec![
            cylinder(1, [4.0, 0.0, 0.0]),
            cylinder(2, [6.0, 0.0, 0.0]),
            plane(3, [4.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        ]
    };
    let (slots, losses) = settle(
        "axis",
        &axis_z(4.0, 9.0),
        &axis_of(),
        faces(),
        &[&[1, 2, 3]],
    );
    assert_eq!(slots, [Some(1)]);
    assert!(losses.is_empty(), "{losses:?}");

    let (slots, losses) = settle("axis", &axis_z(5.0, 9.0), &axis_of(), faces(), &[&[1]]);
    assert_eq!(slots, [Some(1)]);
    assert_code(&losses, F3dLossCode::FeatureDatumReferencedFaceAssumed);
}

/// f3d.md: the inputs of a `WorkPlane` are in the component of its placement
/// matrix, and the plane entity is in the component of the `WorkPlane`.
#[test]
fn a_plane_finds_the_faces_of_another_component_and_keeps_its_own_frame() {
    let frame = |x: f64| {
        SketchPlacementMatrix::try_from([
            [0.0, 0.0, 1.0, x],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
        .unwrap()
    };
    let place = |input: serde_json::Value, recipes: &[&[i64]], losses| {
        let mut scope = scope_at(DesignFeatureKind::WorkPlane, SCOPE);
        scope.with_work_plane_transform(frame(0.5));
        scope
            .work_plane_frame_mut()
            .unwrap()
            .work_plane_component_transform = Some(frame(0.7));
        let operation = cadmpeg_core::json!({
            "kind": "datum", "value": {
                "element": {"kind": "plane", "value": {
                    "inputs": [input], "after": [], "resolved_in": {}, "resolved": plane_x(7.0)
                }}, "native_options": {}, "source_settings": {}
            }
        });
        let faces = vec![
            plane(1, [2.0, 0.0, 0.0], [-1.0, 0.0, 0.0]),
            plane(2, [8.0, 5.0, 0.0], [1.0, 0.0, 0.0]),
        ];
        let settled = settle_scope(scope, operation, [faces, Vec::new()], recipes, losses);
        let (slots, losses, DatumElement::Plane(plane)) = settled else {
            panic!("expected a plane")
        };
        let own: PlaneValue = json::from_value(plane_x(7.0)).unwrap();
        assert_eq!(plane.resolved, Some(own));
        (slots, losses, plane)
    };

    let contexts = |plane: &Construction<kinds::Plane>| {
        let Some(InputReference::Picks(selection)) = &plane.inputs[0].reference else {
            panic!("expected picks")
        };
        let Picks::Named(members) = &selection.picks else {
            panic!("expected named picks")
        };
        let picks = members.as_slice().iter();
        picks.map(|pick| pick.context.is_some()).collect::<Vec<_>>()
    };
    let elsewhere = cadmpeg_core::json!({"kind": "occurrence", "value": []});

    let mut midway = input("midway", &[101, 102], serde_json::Value::Null);
    for placed in [false, true] {
        if placed {
            for pick in 0..2 {
                midway["reference"]["value"]["picks"]["value"][pick]["context"] = elsewhere.clone();
            }
        }
        let (slots, losses, plane) = place(midway.clone(), &[&[1], &[2]], Vec::new());
        assert_eq!(slots, [Some(1), Some(2)]);
        assert!(losses.is_empty(), "{losses:?}");
        assert_eq!(contexts(&plane), [placed; 2]);
        let (slots, losses, plane) = place(midway.clone(), &[&[1], &[99]], Vec::new());
        assert_eq!(slots, [Some(1), None]);
        assert_code(&losses, F3dLossCode::FeatureDatumElementUnresolved);
        assert_eq!(contexts(&plane), [placed; 2]);
    }

    // The parent lies 2 mm behind the plane, and no face lies there. Its pick
    // then states the parent in the component of the plane.
    let along = cadmpeg_core::json!({"kind": "length", "value": {
        "kind": "parameter", "value": "f3d:model:parameter#d1"
    }});
    let mut offset = input("offset", &[101], along);
    offset["reference"]["value"]["picks"]["value"][0]["witness"] = cadmpeg_core::json!({
        "curves": [], "surface": {
            "kind": "plane",
            "origin": {"x": 3.0, "y": 0.0, "z": 0.0},
            "normal": {"x": 1.0, "y": 0.0, "z": 0.0},
            "u_axis": {"x": 0.0, "y": 1.0, "z": 0.0}
        }
    });
    offset["reference"]["value"]["picks"]["value"][0]["context"] = elsewhere;
    let inferred = F3dLossCode::WorkPlaneOffsetParentInferred
        .note("assumed")
        .about("f3d:model:feature#datum");
    let (slots, losses, plane) = place(offset, &[&[1]], vec![inferred]);
    assert_eq!(slots, [None]);
    assert_code(&losses, F3dLossCode::WorkPlaneOffsetParentInferred);
    assert_eq!(contexts(&plane), [false]);
    let Some(InputReference::Picks(selection)) = &plane.inputs[0].reference else {
        panic!("expected picks")
    };
    let Picks::Named(members) = &selection.picks else {
        panic!("expected named picks")
    };
    let witness = members.as_slice()[0].witness.as_ref().unwrap();
    let Some(InlineSurface::Plane(parent)) = &witness.surface else {
        panic!("expected a plane")
    };
    assert!((parent.origin().get().x - 5.0).abs() < 1.0e-12);
}
