// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::selection::Picked;
use cadmpeg_ir::report::loss::LossNote;

fn bind(slots: Vec<i64>) -> (Picked, Vec<LossNote>) {
    bind_faces(slots, false)
}

fn bind_faces(slots: Vec<i64>, candidates: bool) -> (Picked, Vec<LossNote>) {
    bind_faces_in_states(slots, candidates, false)
}

fn bind_faces_in_states(
    slots: Vec<i64>,
    candidates: bool,
    extra_state: bool,
) -> (Picked, Vec<LossNote>) {
    let base = feature(
        "f3d:model:feature#base",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let scope = scope_at(DesignFeatureKind::WorkPlane, SCOPE);
    let operation = json::from_value(cadmpeg_core::json!({
        "kind": "datum", "value": {
            "element": {"kind": "plane", "value": {
                "inputs": [{"reference": {"kind": "picks", "value": {
                    "at": {"kind": "input"}, "picks": {"kind": "named", "value": [{
                        "target": {"kind": "native", "value": {}},
                        "native": {"codec": "f3d", "value": {"kind": "integers", "value": [101]}}
                    }]}
                }}}], "after": [], "resolved_in": {}
            }}, "native_options": {}, "source_settings": {}
        }
    }))
    .unwrap();
    let datum = feature("f3d:model:feature#datum", Some(&scope.id), operation);
    let base_id = base.id.clone();
    let topology = Topology {
        faces: vec![
            bare_face("f3d:brep:entity#7"),
            bare_face("f3d:brep:entity#8"),
        ],
        ..Topology::default()
    };
    let (mut ir, definition) = base_ir(vec![base, datum], Some((&base_id, topology)));
    if extra_state {
        let mut evaluation = ir.design.evaluations[0].clone();
        evaluation.id = EvaluationId::mint("f3d:eval:evaluation#alternate").unwrap();
        evaluation
            .content
            .as_mut()
            .unwrap()
            .delta
            .records
            .faces
            .push(bare_face("f3d:brep:entity#99"));
        ir.design.evaluations.push(evaluation);
    }
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    let mut operand = face_operand(
        101,
        0,
        if candidates {
            Vec::new()
        } else {
            slots.clone()
        },
    );
    if candidates {
        operand.recipe_program = vec![0, -1];
        operand.candidate_faces = slots
            .into_iter()
            .map(|slot| FaceId::mint(format!("f3d:brep:entity#{slot}")).unwrap())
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
    let DatumElement::Plane(plane) = &datum.element else {
        panic!("expected plane")
    };
    let Some(InputReference::Picks(selection)) = &plane.inputs[0].reference else {
        panic!("expected picks")
    };
    let Picks::Named(members) = &selection.picks else {
        panic!("expected named picks")
    };
    (members.as_slice()[0].clone(), losses)
}

#[test]
fn datum_recipe_binds_one_face_of_the_entering_state_with_an_assumption() {
    let (pick, losses) = bind(vec![7]);
    assert_eq!(
        pick.resolved,
        Some(vec![EntityRef::Face(
            FaceId::mint("f3d:brep:entity#7").unwrap()
        )])
    );
    assert!(losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureDatumRecipeAssumed.kind()));
}

#[test]
fn datum_recipe_with_several_faces_stays_native_with_a_reason() {
    let (pick, losses) = bind(vec![7, 8]);
    assert!(pick.resolved.is_none());
    assert!(losses.iter().any(|loss| loss.code
        == F3dLossCode::FeatureDatumElementUnresolved.kind()
        && loss.message.contains("multiple")));
}

#[test]
fn datum_record_with_one_face_and_one_edge_stays_ambiguous() {
    let records = Records::default();
    let mut slots = super::super::OperandSlots::new(&records, &HashMap::new(), &mut Vec::new());
    let key = (STREAM, SCOPE, 101);
    slots.faces.insert(key, Some((vec![7], false)));
    slots.edges.insert(key, Some((vec![8], false)));
    assert!(slots.resolve_datum(key).is_none());
}

#[test]
fn datum_referenced_candidate_binds_only_in_the_entering_state() {
    let (pick, losses) = bind_faces(vec![7], true);
    assert_eq!(
        pick.resolved,
        Some(vec![EntityRef::Face(
            FaceId::mint("f3d:brep:entity#7").unwrap()
        )])
    );
    assert!(losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureDatumReferencedFaceAssumed.kind()));
    let (missing, _) = bind_faces(vec![99], true);
    assert!(missing.resolved.is_none());
}

#[test]
fn several_referenced_datum_candidates_stay_native() {
    let (pick, losses) = bind_faces(vec![7, 8], true);
    assert!(pick.resolved.is_none());
    assert!(losses.iter().any(|loss| loss.code
        == F3dLossCode::FeatureDatumElementUnresolved.kind()
        && loss.message.contains("multiple")));
}

#[test]
fn datum_candidates_are_filtered_by_the_entering_state() {
    let (pick, losses) = bind_faces(vec![7, 99], true);
    assert_eq!(
        pick.resolved,
        Some(vec![EntityRef::Face(
            FaceId::mint("f3d:brep:entity#7").unwrap()
        )])
    );
    assert!(losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureDatumReferencedFaceAssumed.kind()));
}

#[test]
fn datum_edge_recipe_slot_is_a_single_entity_kind() {
    let records = Records::default();
    let mut slots = super::super::OperandSlots::new(&records, &HashMap::new(), &mut Vec::new());
    let key = (STREAM, SCOPE, 101);
    slots.edges.insert(key, Some((vec![8], false)));
    let Some((super::super::EntityKind::Edge, found, false)) = slots.resolve_datum(key) else {
        panic!("expected one edge slot");
    };
    assert_eq!(found, vec![8]);
}

#[test]
fn a_candidate_present_in_only_one_entering_state_does_not_disambiguate_another() {
    let (pick, _) = bind_faces_in_states(vec![7, 99], true, true);
    assert!(pick.resolved.is_none());
}
