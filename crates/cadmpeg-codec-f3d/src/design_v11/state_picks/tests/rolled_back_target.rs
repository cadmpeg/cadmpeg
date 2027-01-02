// SPDX-License-Identifier: Apache-2.0
//! The target faces of Extrudes behind the rollback marker.

use super::loft_sections::cube_topology_with_slots;
use super::*;
use crate::test_support::history::standard_prefix_operand;
use cadmpeg_f3d_native::ids::brep_face_id;
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopeTailFlags};
use cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind;
use cadmpeg_f3d_native::records::topology::body_recipe::DesignOperandGroup;
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandRole,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::{
    DesignExtrudeFaceEncoding, DesignExtrudeFaceRole,
};

const ASSUMED: F3dLossCode = F3dLossCode::FeatureFaceRecipeOwnNameAssumed;
const UNRESOLVED: F3dLossCode = F3dLossCode::FeatureExtrudeLimitFaceUnresolved;

struct Case {
    scope: DesignParameterScope,
    group: DesignConstructionOperandGroup,
    operand: DesignFaceOperand,
}

/// An Extrude behind the rollback marker. The recipe of its target names the
/// face 10 of the current model, and the faces 11 to 13 around it.
fn behind_the_marker() -> Case {
    let mut scope = scope_at(DesignFeatureKind::Extrude, SCOPE);
    scope.tail_flags = Some(DesignScopeTailFlags {
        suppression: [false; 2],
        unevaluated: false,
        wide_state: None,
        no_result: true,
        rolled_back: true,
        no_result_offset: 20,
        state_offset: 10,
        envelope_offset: None,
    });
    let mut recipe = standard_prefix_operand();
    for (face, reference) in (10_i64..).zip(&mut recipe.recipe_references) {
        reference.candidate_faces = vec![brep_face_id(face)];
    }
    let operand = DesignFaceOperand::try_new(DesignFaceOperandDraft {
        group: Some(DesignOperandGroup {
            group_record_index: 200,
            group_member_ordinal: 0,
        }),
        recipe_prefix_bytes: recipe.recipe_prefix_bytes.to_vec(),
        recipe_references: recipe.recipe_references,
        recipe_kind: ConstructionRecipeKind::BoundedFace,
        recipe_program: recipe.recipe_program,
        recipe_nodes: recipe.recipe_nodes,
        ..face_operand_draft(201, 1)
    })
    .unwrap();
    Case {
        scope,
        group: target_group(DesignExtrudeFaceRole::Termination),
        operand,
    }
}

fn target_group(usage: DesignExtrudeFaceRole) -> DesignConstructionOperandGroup {
    let mut held = group(1, 200, &[201], DesignOperandRole::FACES);
    held.operand_role = DesignConstructionOperandRole::ExtrudeFaces {
        encoding: DesignExtrudeFaceEncoding::Faces,
        usage,
    };
    held
}

impl Case {
    /// The entities of the target pick, and the losses.
    fn resolved(self) -> (serde_json::Value, Vec<LossNote>) {
        let base = feature(
            "f3d:model:feature#base",
            None,
            FeatureOperation::unresolved(OperationFamily::Extrude),
        );
        let extrude = feature(
            "f3d:model:feature#extrude",
            Some(&self.scope.id),
            json::from_value(cadmpeg_core::json!({
                "kind": "extrude",
                "value": {
                    "profile": {"at": {"kind": "input"}, "picks": {"kind": "unread"}},
                    "span": {
                        "kind": "between",
                        "start": {"kind": "at_origin"},
                        "end": {"kind": "to_geometry", "value": {"target": {
                            "at": {"kind": "input"},
                            "picks": {"kind": "named", "value": [{
                                "target": {"kind": "native", "value": {}},
                                "native": {
                                    "codec": "f3d",
                                    "value": {"kind": "integers", "value": [201]}
                                }
                            }]}
                        }}}
                    },
                    "output": {}, "native_options": {}, "source_settings": {}
                }
            }))
            .unwrap(),
        );
        let base_id = base.id.clone();
        let (mut ir, definition) = base_ir(
            vec![base, extrude],
            Some((&base_id, cube_topology_with_slots())),
        );
        let mut records = Records::default();
        records.design_parameter_scopes.push(self.scope);
        records.design_construction_operand_groups.push(self.group);
        records.design_face_operands.push(self.operand);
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
        let operation = json::to_value(&ir.design.features[1].definition.operation).unwrap();
        let target = &operation["value"]["span"]["end"]["value"]["target"];
        (target["picks"]["value"][0]["resolved"].clone(), losses)
    }
}

fn charges(losses: &[LossNote], code: F3dLossCode) -> bool {
    losses.iter().any(|loss| loss.code == code.kind())
}

#[test]
fn a_target_behind_the_marker_is_the_face_of_the_current_model_that_it_names() {
    let (resolved, losses) = behind_the_marker().resolved();
    let face = EntityRef::Face(brep_face_id(10));
    assert_eq!(resolved, json::to_value(vec![face]).unwrap());
    assert!(charges(&losses, ASSUMED) && !charges(&losses, UNRESOLVED));
}

#[test]
fn another_target_without_a_state_stays_a_pick() {
    type Change = fn(&mut Case);
    let changes: [(&str, Change); 6] = [
        ("an Extrude before the marker", |case| {
            case.scope.tail_flags.as_mut().unwrap().rolled_back = false;
        }),
        ("no tail", |case| case.scope.tail_flags = None),
        ("a start face", |case| {
            case.group = target_group(DesignExtrudeFaceRole::Start);
        }),
        ("another group", |case| case.group.record_index = 300),
        ("two faces with one name", |case| {
            let own = &mut case.operand.recipe_references[0];
            own.candidate_faces.push(brep_face_id(14));
        }),
        ("a face that the model lost", |case| {
            let own = &mut case.operand.recipe_references[0];
            own.candidate_faces = vec![brep_face_id(99)];
        }),
    ];
    for (name, change) in changes {
        let mut case = behind_the_marker();
        change(&mut case);
        let (resolved, losses) = case.resolved();
        assert!(resolved.is_null(), "{name}");
        assert!(!charges(&losses, ASSUMED), "{name}");
        assert!(charges(&losses, UNRESOLVED), "{name}");
    }
}
