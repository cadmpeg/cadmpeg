// SPDX-License-Identifier: Apache-2.0
//! The face that gives the body of a conversion to sheet metal.

use super::loft_sections::cube_topology_with_slots;
use super::*;
use crate::history::scope_histories::ScopeHistories;

#[test]
fn a_conversion_resolves_the_face_that_gives_its_body() {
    let base = feature(
        "f3d:model:feature#base",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let scope = scope_at(DesignFeatureKind::ConvertToSheetMetal, SCOPE);
    let convert = feature(
        "f3d:model:feature#convert",
        Some(&scope.id),
        json::from_value(cadmpeg_core::json!({
            "kind": "sheet_metal",
            "value": {
                "kind": {"kind": "convert", "value": {
                    "body": {
                        "at": {"kind": "input"},
                        "picks": {"kind": "rule", "value": {
                            "terms": [{
                                "rule": {"kind": "of", "value": {"kind": "body"}},
                                "seeds": [native(101)]
                            }],
                            "excluded": []
                        }}
                    },
                    "fixed": {
                        "at": {"kind": "input"},
                        "picks": {"kind": "named", "value": [native(101)]}
                    },
                    "from": {"kind": "thin_solid"},
                    "rips": [],
                    "bend": {}
                }},
                "native_options": {},
                "source_settings": {}
            }
        }))
        .unwrap(),
    );
    let base_id = base.id.clone();
    let (mut ir, definition) = base_ir(
        vec![base, convert],
        Some((&base_id, cube_topology_with_slots())),
    );
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    records.design_face_operands = vec![face_operand(101, 0, vec![11])];
    let mut marks = Vec::new();
    let mut losses = Vec::new();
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
    assert!(losses.is_empty(), "{losses:#?}");
    let operation = json::to_value(&ir.design.features[1].definition.operation).unwrap();
    assert_eq!(marks.len(), 2, "{marks:?}");
    for picks in ["body.picks.value.terms.0.seeds", "fixed.picks.value"] {
        let field = format!("value.kind.value.{picks}.0.resolved");
        assert!(marks.iter().any(|mark| mark.field == field), "{marks:?}");
        let pointer = format!("/{}/0/value", field.replace('.', "/"));
        let face = operation.pointer(&pointer).expect("a resolved face");
        assert_eq!(face, "f3d:brep:entity#11");
    }
}
