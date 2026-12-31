// SPDX-License-Identifier: Apache-2.0
//! The reason of a Sweep path or guide pick that keeps its native identity.

use crate::design::scope_histories::ScopeHistories;
use cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand;

use super::*;

const PLAIN: [i32; 17] = [-1, -1, 2, 0, -1, 1, -1, 1, -1, 2, 0, -1, 1, -1, 0, 0, -1];
const COUNTED: [i32; 17] = [0, -1, 2, 1, -1, 2, -1, 1, -1, 2, 1, -1, 2, -1, 0, 0, -1];

fn edge_operand(program: &[i32], lanes: &[&[&str]]) -> DesignEdgeOperand {
    let contexts = lanes
        .iter()
        .enumerate()
        .map(|(ordinal, faces)| {
            cadmpeg_core::json!({
                "reference_ordinal": ordinal,
                "result_faces": [],
                "result_shared_edge_slots": [],
                "preceding_faces": faces,
                "shared_edge_slots": [],
                "changed_shared_edge_slots": []
            })
        })
        .collect::<Vec<_>>();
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
        "recipe_program": program,
        "recipe_reference_contexts": contexts,
        "next_record_index": 205,
        "next_byte_offset": 160
    }))
    .unwrap();
    operand.recipe_structure =
        crate::design::decode::operands::recipe_structure::edge_recipe_structure(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            program,
        )
        .unwrap();
    operand
}

fn path_losses(operand: Option<DesignEdgeOperand>, guide: bool) -> Vec<String> {
    let prior = feature(
        "f3d:model:feature#prior",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let scope = scope_at(DesignFeatureKind::Sweep, SCOPE);
    let pick = cadmpeg_core::json!({
        "at": {"kind": "input"},
        "picks": {"kind": "named", "value": [{
            "target": {"kind": "native", "value": {}},
            "native": {"codec": "f3d", "value": {"kind": "integers", "value": [201]}}
        }]}
    });
    let unread = cadmpeg_core::json!({"at": {"kind": "input"}, "picks": {"kind": "unread"}});
    let (path, guides) = if guide {
        (unread, vec![cadmpeg_core::json!({"path": pick})])
    } else {
        (pick, Vec::new())
    };
    let sweep = feature(
        "f3d:model:feature#sweep",
        Some(&scope.id),
        json::from_value(cadmpeg_core::json!({
            "kind": "sweep",
            "value": {
                "section": {"kind": "generated", "shape": {"kind": "circle", "value": {}}},
                "path": path,
                "controls": {}, "guides": guides, "limits": {},
                "output": {}, "native_options": {}, "source_settings": {}
            }
        }))
        .unwrap(),
    );
    let mut topology = Topology::default();
    topology.edges.push(bare_edge("f3d:brep:entity#20"));
    let prior_id = prior.id.clone();
    let (mut ir, definition) = base_ir(vec![prior, sweep], Some((&prior_id, topology)));
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    records.design_edge_operands.extend(operand);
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
        &mut Vec::new(),
        &mut losses,
    )
    .unwrap();
    losses
        .into_iter()
        .filter(|loss| loss.code == F3dLossCode::FeatureSweepPathUnresolved.kind())
        .map(|loss| loss.message)
        .collect()
}

#[test]
fn an_unread_path_or_guide_names_the_reason_of_its_edge_recipe() {
    const FACE: &[&str] = &["f3d:brep:entity#2"];
    let cases = [
        (
            Some(edge_operand(&PLAIN, &[FACE, &[]])),
            "operands [1] of its edge recipe name no face of the state before the feature",
        ),
        (
            Some(edge_operand(&COUNTED, &[&[], &[], FACE])),
            "operands [1] of its edge recipe name no face of the state before the feature",
        ),
        (
            Some(edge_operand(&COUNTED, &[&[], FACE, FACE])),
            "its edge recipe binds no single edge of the state before the feature",
        ),
        (
            Some(edge_operand(&[7], &[FACE, FACE])),
            "the decoder reads no endpoint clauses from the program of its edge recipe",
        ),
        (
            None,
            "its native record has no decoded operand-slot binding",
        ),
    ];
    for (operand, reason) in cases {
        for (guide, role) in [(false, "path"), (true, "guide")] {
            let losses = path_losses(operand.clone(), guide);
            let [message] = losses.as_slice() else {
                panic!("one loss per pick: {losses:?}");
            };
            assert!(
                message.contains(&format!(
                    "its {role} pick 201 keeps its native identity: {reason}"
                )),
                "{message}"
            );
        }
    }
}

#[test]
fn sweep_path_keeps_its_native_seed_when_the_input_edge_resolves() {
    let prior = feature(
        "f3d:model:feature#prior",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let scope = scope_at(DesignFeatureKind::Sweep, SCOPE);
    let sweep = feature(
        "f3d:model:feature#sweep",
        Some(&scope.id),
        json::from_value(cadmpeg_core::json!({
            "kind": "sweep",
            "value": {
                "section": {"kind": "generated", "shape": {"kind": "circle", "value": {}}},
                "path": {
                    "at": {"kind": "input"},
                    "picks": {"kind": "named", "value": [{
                        "target": {"kind": "native", "value": {}},
                        "native": {"codec": "f3d", "value": {"kind": "integers", "value": [201]}}
                    }]}
                },
                "controls": {}, "guides": [], "limits": {},
                "output": {}, "native_options": {}, "source_settings": {}
            }
        }))
        .unwrap(),
    );
    let edge = bare_edge("f3d:brep:entity#20");
    let mut topology = Topology::default();
    topology.edges.push(edge);
    let prior_id = prior.id.clone();
    let (mut ir, definition) = base_ir(vec![prior, sweep], Some((&prior_id, topology)));
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    let mut path = group(0, 200, &[201], DesignOperandRole::ROLE_0X5);
    path.selected = Some(DesignGroupSelection {
        entity: DesignGroupEntity::Edge,
        state_id: 1,
        slots: vec![20],
        member_slots: vec![Some(20)],
        inferred: false,
        member_evidence: Vec::new(),
    });
    records.design_construction_operand_groups.push(path);
    resolve(
        &mut ir,
        &records,
        &definition,
        &Inputs {
            scope_histories: &ScopeHistories::default(),
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        },
        &mut Vec::new(),
        &mut Vec::new(),
    )
    .unwrap();
    let FeatureOperation::Sweep(sweep) = &ir.design.features[1].definition.operation else {
        panic!("expected sweep");
    };
    let Picks::Named(picks) = &sweep.path.picks else {
        panic!("expected named path");
    };
    let [pick] = picks.as_slice() else {
        panic!("expected one path seed");
    };
    assert!(matches!(
        pick.target,
        cadmpeg_ir::design::selection::PickTarget::Native { .. }
    ));
    assert!(pick.native.is_some());
    assert_eq!(
        pick.resolved,
        Some(vec![EntityRef::Edge(
            EdgeId::mint("f3d:brep:entity#20").unwrap()
        )])
    );
}
