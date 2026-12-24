// SPDX-License-Identifier: Apache-2.0
//! Datum face candidates whose slot two BREP blobs hold.

use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::ops::datum::DatumElement;

use super::*;

const FIRST: &str = "f3d:brep/a.smbh/brep:entity#7";
const SECOND: &str = "f3d:brep/b.smbh/brep:entity#7";

/// The faces that a datum plane with the candidate faces `candidates` and no
/// bound history resolves in a state that holds face 7 of both blobs.
fn resolved(candidates: &[&str]) -> Option<Vec<EntityRef>> {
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
        faces: vec![bare_face(FIRST), bare_face(SECOND)],
        ..Topology::default()
    };
    let (mut ir, definition) = base_ir(vec![base, datum], Some((&base_id, topology)));
    let mut operand = face_operand(101, 0, Vec::new());
    operand.recipe_program = vec![0, -1];
    operand.candidate_faces = candidates
        .iter()
        .map(|face| FaceId::mint((*face).to_owned()).unwrap())
        .collect();
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    records.design_face_operands.push(operand);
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
        &mut Vec::new(),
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
    members.as_slice()[0].resolved.clone()
}

#[test]
fn a_datum_candidate_binds_in_the_blob_that_it_names() {
    let face = |id: &str| Some(vec![EntityRef::Face(FaceId::mint(id).unwrap())]);
    assert_eq!(resolved(&[FIRST]), face(FIRST));
    assert_eq!(resolved(&[SECOND]), face(SECOND));
    // Two blobs, or a face without a blob, leave the slot ambiguous.
    assert_eq!(resolved(&[FIRST, SECOND]), None);
    assert_eq!(resolved(&["f3d:brep:entity#7"]), None);
}
