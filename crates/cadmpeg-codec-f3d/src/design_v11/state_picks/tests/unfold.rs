// SPDX-License-Identifier: Apache-2.0
//! The face picks of an Unfold.

use super::loft_sections::cube_topology_with_slots;
use super::*;
use crate::history::scope_histories::ScopeHistories;

#[test]
fn an_unfold_marks_the_fields_of_its_stationary_face_and_its_bends() {
    let base = feature(
        "f3d:model:feature#base",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let scope = scope_at(DesignFeatureKind::Unfold, SCOPE);
    let unfold = feature(
        "f3d:model:feature#unfold",
        Some(&scope.id),
        json::from_value(cadmpeg_core::json!({
            "kind": "sheet_metal",
            "value": {
                "kind": {"kind": "unfold", "value": {
                    "fixed": {
                        "at": {"kind": "input"},
                        "picks": {"kind": "named", "value": [native(101)]}
                    },
                    "bends": {
                        "kind": "selected",
                        "at": {"kind": "input"},
                        "picks": {"kind": "named", "value": [native(102)]}
                    }
                }},
                "native_options": {},
                "source_settings": {}
            }
        }))
        .unwrap(),
    );
    let base_id = base.id.clone();
    let (mut ir, definition) = base_ir(
        vec![base, unfold],
        Some((&base_id, cube_topology_with_slots())),
    );
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    records.design_face_operands = vec![
        face_operand(101, 0, vec![11]),
        face_operand(102, 1, vec![12]),
    ];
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
    for (field, slot) in [("fixed", 11), ("bends", 12)] {
        let field = format!("value.kind.value.{field}.picks.value.0.resolved");
        assert!(marks.iter().any(|mark| mark.field == field), "{marks:?}");
        let pointer = format!("/{}/0/value", field.replace('.', "/"));
        let face = operation.pointer(&pointer).expect("a resolved face");
        assert_eq!(face, &format!("f3d:brep:entity#{slot}"));
    }
}
