// SPDX-License-Identifier: Apache-2.0
//! The records by which a feature consumes another, seen in the component that
//! the consumed feature takes.

use super::*;
use crate::history_records::{AsmDeltaState, AsmEntityVersion, AsmHistoricalTopology};
use crate::records::feature::combine::{
    DesignCombineBodyNode, DesignCombineBodySelection, DesignCombineDestination, DesignCombineForm,
    DesignCombineOperation, DesignCombineTools,
};
use crate::records::feature::scope::DesignScopePayloadMut;
use crate::records::topology::body_recipe::{
    DesignBodyRecipeOperand, DesignBodyRecipeOperandDraft, DesignBodyRecipeReference,
    DesignOperandOwner,
};
const STREAM: &str = "f3d:Design/BulkStream.dat";
const ASSET: &str = "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";
const CONTEXT: &str = "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e";
impl Document {
    /// Give the feature `scope` an operand that names the body `slot`.
    fn take_body(&mut self, scope: u32, slot: i64) {
        let owner = DesignOperandOwner::Group {
            group_record_index: scope + 3999,
            group_member_ordinal: 0,
        };
        self.operand(scope, owner, Some(slot));
    }

    /// Give the feature `scope` an operand that resolves to the body `slot`,
    /// and whose recipe names the body 3 of the input state.
    fn operand(&mut self, scope: u32, owner: DesignOperandOwner, slot: Option<i64>) {
        let record_index = scope + 4000;
        let operand = DesignBodyRecipeOperand::try_new(DesignBodyRecipeOperandDraft {
            id: format!("{STREAM}:body-recipe#{record_index}"),
            scope_record_index: scope,
            owner,
            record_index,
            byte_offset: 0,
            class_tag: "316".to_owned().try_into().unwrap(),
            asset_id: ASSET.to_owned().try_into().unwrap(),
            asset_id_offset: 56,
            context_id: CONTEXT.to_owned().try_into().unwrap(),
            context_id_offset: 132,
            selector_tail: None,
            references: vec![DesignBodyRecipeReference {
                design_reference: 301,
                design_reference_offset: 25,
                form: 33,
                form_offset: 33,
                candidate_faces: Vec::new(),
                preceding_candidate_faces: Vec::new(),
                preceding_body_slots: vec![3],
            }],
            nested_record_index: u64::from(record_index + 3),
            nested_record_index_offset: 38,
            recipe_id: format!("{STREAM}:recipe#{record_index}"),
            resolved_face_slot: None,
            resolved_body_state_id: slot.map(|_| 7),
            resolved_body_slot: slot,
            resolved_body_face_slots: Vec::new(),
            next_record_index: record_index + 4,
            next_byte_offset: 300,
        });
        self.native
            .design_body_recipe_operands
            .push(operand.unwrap());
    }

    /// Add a history of `states`, the newest first, each with the bodies that
    /// it holds and their versions.
    fn record(&mut self, name: &str, states: &[(i64, &[(i64, i64)])]) {
        let rows = states.iter().map(|&(state_id, bodies)| {
            let state = AsmDeltaState {
                id: format!("f3d:history:asm-delta-state#{state_id}"),
                parent: "history".into(),
                byte_offset: 0,
                state_id,
                version_flag: 1,
                state_flag: 0,
                previous_ref: None,
                next_ref: None,
                node_index: state_id,
                partner_ref: None,
                owner_ref: 0,
                bulletin_boards: Vec::new(),
                records: Vec::new(),
                transition: None,
            };
            let topology = AsmHistoricalTopology {
                bodies: bodies.iter().map(|&(body, _)| body).collect(),
                ..AsmHistoricalTopology::default()
            };
            let versions = bodies
                .iter()
                .map(|&(entity_ref, record_ref)| AsmEntityVersion {
                    entity_ref,
                    record_ref,
                })
                .collect();
            (state, Some(topology), versions)
        });
        let id = format!("f3d:Breps.BlobParts/BREP.{name}.smbh:asm-history#1");
        let history = crate::test_support::history::history(id, 0, None, false, rows.collect());
        self.native.asm_histories.push(history);
    }
}
#[test]
fn a_feature_moves_those_that_produce_its_body() {
    for (kind, inserted, updated) in [
        (DesignFeatureKind::Mirror, 1, 1),
        (DesignFeatureKind::RemoveBody, 1, 1),
        (DesignFeatureKind::Combine, 0, 1),
        (DesignFeatureKind::Fillet, 0, 0),
    ] {
        let mut document = Document::new([
            (15, DesignFeatureKind::Chamfer),
            (17, DesignFeatureKind::Chamfer),
            (20, kind.clone()),
        ]);
        history(&mut document, 15, 8, 2);
        history(&mut document, 17, 9, 2);
        history(&mut document, 20, 11, 10);
        document.record(
            "a",
            &[
                (11, &[]),
                (10, &[(3, 5)]),
                (9, &[(3, 5)]),
                (8, &[(3, 4)]),
                (2, &[]),
            ],
        );
        document.take_body(20, 3);
        document.result(20, 1);
        assert_eq!(document.owner(15), Some(inserted), "{kind:?}");
        assert_eq!(document.owner(17), Some(updated), "{kind:?}");
    }
}
/// Make `scope` a Combine of one tool.
fn combine(document: &mut Document, scope: u32, form: DesignCombineForm, creator: Option<u32>) {
    let node = |creating_scope_record_index| DesignCombineBodyNode {
        record_index: 901,
        body_entity_suffix: 900,
        creating_scope_record_index,
    };
    if let DesignScopePayloadMut::Combine(slot) = document.scope(scope).payload_mut() {
        slot.operation = Some(DesignCombineOperation {
            form,
            operation: crate::records::feature::combine::BooleanKind::Join,
            operation_offset: 0,
            keep_tools: false,
            keep_tools_offset: 0,
            destination: DesignCombineDestination::default(),
            target_record_index: 11,
            target_body_node: None,
            tools: DesignCombineTools {
                first: DesignCombineBodySelection {
                    record_index: scope + 4000,
                    external_identity: None,
                    legacy_external_identity: None,
                    body_node: creator.map(node),
                },
                additional: Vec::new(),
            },
            created_body_nodes: Vec::new(),
            consumed_body_nodes: Vec::new(),
        });
    }
}
/// A Chamfer 15 that makes the body 3, a Chamfer 17 that changes it, and a
/// feature 20 of `kind` after a state that does not change it.
fn changed_body(kind: DesignFeatureKind, result: &[(i64, i64)], input: &[(i64, i64)]) -> Document {
    let mut document = Document::new([
        (15, DesignFeatureKind::Chamfer),
        (17, DesignFeatureKind::Chamfer),
        (20, kind),
    ]);
    history(&mut document, 15, 8, 2);
    history(&mut document, 17, 9, 2);
    history(&mut document, 20, 11, 10);
    document.record(
        "a",
        &[
            (11, result),
            (10, input),
            (9, input),
            (8, &[(3, 4), (4, 6)]),
            (2, &[(4, 6)]),
        ],
    );
    document.result(20, 1);
    document
}
#[test]
fn the_one_body_that_a_feature_changes_moves_the_feature_before_it() {
    for (kind, owner) in [
        (DesignFeatureKind::Move, 1),
        (DesignFeatureKind::Combine, 1),
        (DesignFeatureKind::Fillet, 0),
    ] {
        let mut document = changed_body(kind.clone(), &[(3, 7), (4, 6)], &[(3, 5), (4, 6)]);
        combine(&mut document, 20, DesignCombineForm::Standard, None);
        assert_eq!(document.owner(17), Some(owner), "{kind:?}");
    }
}
/// A sketch 15 that the extrusion 20 consumes, and the extrusion 25. The
/// stored-frame group holds the bodies of both extrusions.
fn sketch_of_an_unbound_component() -> (Document, SketchId, ProductDefinitionId) {
    let mut document = Document::new([
        (15, DesignFeatureKind::Sketch),
        (20, DesignFeatureKind::Extrude),
        (25, DesignFeatureKind::Extrude),
    ]);
    document.native.design_component_naming_spaces.truncate(1);
    let group = ProductDefinitionId::mint(
        "f3d:Design/BulkStream.dat:product-definition#stored-frame".to_owned(),
    )
    .unwrap();
    document.definitions[1].id = group.clone();
    let sketch = document.place(15, 7);
    document.extrude(20, &sketch);
    document.result(20, 1);
    document.result(25, 1);
    (document, sketch, group)
}
/// A feature that names the component definition record of a stored-frame group
/// takes the group without an output body, and not with one outside the group.
/// The sketch that it shares with a feature of the group takes the group in both
/// cases, and keeps the owner of a collection that lists it.
#[test]
fn the_features_of_one_unbound_component_share_its_stored_frame_group() {
    for (foreign, listed) in [(false, false), (true, false), (false, true)] {
        let (mut document, sketch, group) = sketch_of_an_unbound_component();
        document.extrude(25, &sketch);
        document.scope(25).output_bodies.clear();
        if foreign {
            let body = body("foreign");
            document.definitions[0].bodies.push(body.clone());
            document.scope(25).output_bodies.push(body);
        }
        let part = document.definitions[0].id.clone();
        if listed {
            document.listed.insert(sketch, part.clone());
        }
        for record in [15, 20, 25] {
            let id = document.scope(record).id.clone();
            document.components.insert(id, StoredOwner::Unbound(31));
        }
        let (owned, losses) = document.read();
        let case = format!("{foreign} {listed}");
        let owner = |record: u32| document.feature(&owned, record).owner.as_ref();
        assert_eq!(owner(20), Some(&group), "{case}");
        assert_eq!(owner(25), (!foreign).then_some(&group), "{case}");
        assert_eq!(
            owner(15),
            Some(if listed { &part } else { &group }),
            "{case}"
        );
        let unresolved = F3dLossCode::ScopeOwnerUnresolved.kind();
        assert_eq!(
            crate::test_support::loss_codes(&losses),
            [unresolved.clone(), unresolved.clone(), unresolved],
            "{case}"
        );
    }
}
