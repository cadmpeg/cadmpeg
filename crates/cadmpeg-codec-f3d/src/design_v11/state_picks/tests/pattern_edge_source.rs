// SPDX-License-Identifier: Apache-2.0
//! Cross-body rectangular pattern direction edge resolution tests.

use cadmpeg_ir::design::ops::shared::PatternLayout;
use cadmpeg_ir::design::selection::Members;

use super::*;

#[test]
fn a_pattern_direction_edge_uses_its_resolved_edge_source() {
    use crate::records::topology::edge_identity::DesignEdgeOperand;

    let scope = scope_at(DesignFeatureKind::RPattern, SCOPE);
    let prior = feature(
        "f3d:model:feature#prior",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let pattern = feature(
        "f3d:model:feature#pattern",
        Some(&scope.id),
        json::from_value(cadmpeg_core::json!({
            "kind": "pattern",
            "value": {
                "seeds": {
                    "kind": "bodies",
                    "bodies": {"at": {"kind": "input"}, "picks": {"kind": "unread"}}
                },
                "layout": {
                    "kind": "linear",
                    "value": {
                        "first": {
                            "direction": {
                                "inputs": [{
                                    "reference": {
                                        "kind": "picks",
                                        "value": {
                                            "at": {"kind": "input"},
                                            "picks": {"kind": "named", "value": [{
                                                "target": {"kind": "native", "value": {}},
                                                "native": {"codec": "f3d", "value": {"kind": "integers", "value": [201]}}
                                            }]}
                                        }
                                    }
                                }],
                                "after": [],
                                "resolved_in": {}
                            },
                            "run": {
                                "spacing": {
                                    "kind": "pitch",
                                    "value": {
                                        "count": {"kind": "literal", "value": 2},
                                        "pitch": {"kind": "literal", "value": 10.0}
                                    }
                                },
                                "increments": []
                            }
                        }
                    }
                },
                "instances": {"kind": "implicit", "value": []},
                "native_options": {},
                "source_settings": {}
            }
        }))
        .unwrap(),
    );
    let own_edge = bare_edge("f3d:brep/own.smbh/brep:entity#31");
    let sib_edge = bare_edge("f3d:brep/sib.smbh/brep:entity#31");
    let mut topology = Topology::default();
    topology.edges.push(own_edge);
    topology.edges.push(sib_edge);
    let prior_id = prior.id.clone();
    let (mut ir, definition) = base_ir(vec![prior, pattern], Some((&prior_id, topology)));
    let mut operand: DesignEdgeOperand = json::from_value(cadmpeg_core::json!({
        "id": format!("{STREAM}:design-edge-operand#201"),
        "scope_record_index": SCOPE,
        "scope_reference_ordinal": 0,
        "record_index": 201,
        "byte_offset": 0,
        "class_tag": "350",
        "paired_byte_offset": 16,
        "paired_class_tag": "260",
        "recipe_record_index": 204,
        "recipe_record_byte_offset": 32,
        "recipe_id": format!("{STREAM}:construction-recipe#204"),
        "recipe_prefix_offset": 43,
        "recipe_prefix_bytes": "",
        "recipe_references": [],
        "recipe_program_offset": 0,
        "recipe_program": [],
        "changed_boundary_edge_slots": [],
        "deleted_boundary_edge_slots": [],
        "next_record_index": 205,
        "next_byte_offset": 160,
        "resolved_edge_slot": 31,
        "resolved_edge_source": "sib.smbh"
    }))
    .unwrap();
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope.clone());
    records.design_edge_operands.push(operand.clone());
    let scope_histories = HashMap::from([(
        scope.id.clone(),
        "f3d:asset/Breps.BlobParts/BREP.own.smbh:asm-history#1".to_owned(),
    )]);
    resolve(
        &mut ir,
        &records,
        &definition,
        &Inputs {
            scope_histories: &scope_histories,
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        },
        &mut Vec::new(),
        &mut Vec::new(),
    )
    .unwrap();
    let pick_resolved = |doc: &CadIr| {
        let FeatureOperation::Pattern(pattern) = &doc.design.features[1].definition.operation
        else {
            panic!("expected pattern");
        };
        let PatternLayout::Linear(linear) = &pattern.layout else {
            panic!("expected linear pattern");
        };
        let Some(cadmpeg_ir::design::construction::InputReference::Picks(sel)) =
            &linear.first.direction.inputs[0].reference
        else {
            panic!("expected direction picks");
        };
        let Picks::Named(picks) = &sel.picks else {
            panic!("expected named pick");
        };
        picks.as_slice()[0].resolved.clone()
    };
    assert_eq!(
        pick_resolved(&ir),
        Some(vec![EntityRef::Edge(
            EdgeId::mint("f3d:brep/sib.smbh/brep:entity#31").unwrap()
        )])
    );
    assert!(
        unstored::pick_errors(&ir).is_empty(),
        "{:?}",
        unstored::pick_errors(&ir)
    );

    // When the entering state does not hold the referenced sibling edge, leave it native.
    operand.resolved_edge_source = Some("missing.smbh".to_owned());
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    records.design_edge_operands.push(operand);
    let mut missing_topology = Topology::default();
    missing_topology
        .edges
        .push(bare_edge("f3d:brep/own.smbh/brep:entity#31"));
    let (mut ir, definition) = base_ir(
        vec![
            feature(
                "f3d:model:feature#prior",
                None,
                FeatureOperation::unresolved(OperationFamily::Extrude),
            ),
            ir.design.features[1].clone(),
        ],
        Some((&prior_id, missing_topology)),
    );
    if let FeatureOperation::Pattern(pattern) = &mut ir.design.features[1].definition.operation {
        if let PatternLayout::Linear(linear) = &mut pattern.layout {
            if let Some(cadmpeg_ir::design::construction::InputReference::Picks(sel)) =
                &mut linear.first.direction.inputs[0].reference
            {
                if let Picks::Named(picks) = &mut sel.picks {
                    let mut cleared = picks.as_slice().to_vec();
                    cleared[0].resolved = None;
                    *picks = Members::new(cleared).unwrap();
                }
            }
        }
    }
    resolve(
        &mut ir,
        &records,
        &definition,
        &Inputs {
            scope_histories: &scope_histories,
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        },
        &mut Vec::new(),
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(pick_resolved(&ir), None);
    assert!(
        unstored::pick_errors(&ir).is_empty(),
        "{:?}",
        unstored::pick_errors(&ir)
    );
}
