// SPDX-License-Identifier: Apache-2.0
//! Datum face candidates whose slot two BREP blobs hold.

use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::ops::datum::DatumElement;

use super::*;

const FIRST: &str = "f3d:brep/a.smbh/brep:entity#7";
const SECOND: &str = "f3d:brep/b.smbh/brep:entity#7";
const UNQUALIFIED: &str = "f3d:brep:entity#7";

/// The faces that a datum plane with the candidate faces `candidates` and no
/// bound history resolves in a state that holds face 7 of both blobs.
fn resolved(candidates: &[&str]) -> Option<Vec<EntityRef>> {
    bound(&[candidates], &[FIRST, SECOND]).0
}

/// The faces that a datum plane without a bound history resolves in a state
/// that holds the faces `held`, and the messages of
/// `feature.datum-element-unresolved`. Each entry of `operands` gives the
/// candidate faces of one face operand, and all operands have one record.
fn bound(operands: &[&[&str]], held: &[&str]) -> (Option<Vec<EntityRef>>, Vec<String>) {
    bound_with_past(operands, &[], held)
}

/// `bound`, where each operand also has the candidate faces `past` of bodies
/// outside the current model.
fn bound_with_past(
    operands: &[&[&str]],
    past: &[&str],
    held: &[&str],
) -> (Option<Vec<EntityRef>>, Vec<String>) {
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
        faces: held.iter().map(|face| bare_face(face)).collect(),
        ..Topology::default()
    };
    let (mut ir, definition) = base_ir(vec![base, datum], Some((&base_id, topology)));
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    for candidates in operands {
        let mut operand = face_operand(101, 0, Vec::new());
        operand.recipe_program = vec![0, -1];
        let faces = |ids: &[&str]| {
            ids.iter()
                .map(|face| FaceId::mint((*face).to_owned()).unwrap())
                .collect::<Vec<_>>()
        };
        operand.candidate_faces = faces(candidates);
        operand.past_candidate_faces = faces(past);
        records.design_face_operands.push(operand);
    }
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
    let unresolved = losses
        .into_iter()
        .filter(|loss| loss.code == F3dLossCode::FeatureDatumElementUnresolved.kind())
        .map(|loss| loss.message)
        .collect();
    (members.as_slice()[0].resolved.clone(), unresolved)
}

#[test]
fn a_datum_candidate_binds_in_the_blob_that_it_names() {
    let face = |id: &str| Some(vec![EntityRef::Face(FaceId::mint(id).unwrap())]);
    assert_eq!(resolved(&[FIRST]), face(FIRST));
    assert_eq!(resolved(&[SECOND]), face(SECOND));
    // Two blobs, or a face without a blob, leave the slot ambiguous.
    assert_eq!(resolved(&[FIRST, SECOND]), None);
    assert_eq!(resolved(&[UNQUALIFIED]), None);
}

#[test]
fn datum_operands_with_one_record_that_name_two_blobs_stay_unresolved() {
    let face = Some(vec![EntityRef::Face(FaceId::mint(FIRST).unwrap())]);
    let held = [FIRST, SECOND];
    assert_eq!(bound(&[&[FIRST], &[FIRST]], &held), (face, Vec::new()));
    let differing: [[&[&str]; 2]; 4] = [
        [&[FIRST], &[SECOND]],
        [&[SECOND], &[FIRST]],
        [&[UNQUALIFIED], &[FIRST]],
        [&[FIRST], &[UNQUALIFIED]],
    ];
    for operands in differing {
        let (resolved, unresolved) = bound(&operands, &held);
        assert_eq!(resolved, None, "{operands:?}");
        assert_eq!(unresolved.len(), 1, "{operands:?}");
    }
}

#[test]
fn the_reason_of_an_unresolved_datum_counts_the_faces_of_its_blob() {
    let (resolved, unresolved) = bound(&[&[FIRST]], &[SECOND]);
    assert_eq!(resolved, None);
    let [message] = unresolved.as_slice() else {
        panic!("one loss: {unresolved:?}")
    };
    assert!(
        message.contains("face slot 7 matches 0 faces of the input state"),
        "{message}"
    );
}

#[test]
fn the_input_state_decides_between_the_current_and_the_past_face_of_a_datum() {
    const COPY: &str = "f3d:brep/c.smbh/brep:entity#9";
    let face = |id: &str| Some(vec![EntityRef::Face(FaceId::mint(id).unwrap())]);
    let pick = |held: &[&str]| bound_with_past(&[&[COPY]], &[FIRST], held);
    // Slot 7 of the other blob is no candidate.
    assert_eq!(pick(&[FIRST, SECOND]), (face(FIRST), Vec::new()));
    assert_eq!(pick(&[COPY, SECOND]), (face(COPY), Vec::new()));
    for held in [&[FIRST, COPY][..], &[SECOND]] {
        let (resolved, unresolved) = pick(held);
        assert_eq!(resolved, None, "{held:?}");
        assert_eq!(unresolved.len(), 1, "{held:?}");
    }
}
