// SPDX-License-Identifier: Apache-2.0
//! Regression tests for `RemoveBody` whole-body reference-tail anchoring.

use super::tail_bodies::{history, pair, with_states, CREATOR, HISTORY};
use super::*;
use crate::design::decode::body_reference_tails::TailBodyNodes;
use crate::design_v11::body::tests::{picks, Document};
use crate::records::feature::combine::DesignCombineBodyNode;
use crate::records::topology::extrude_selection::DesignOperandRole;

#[test]
fn a_tailless_scope_whose_entering_state_lost_the_creators_body_stays_native() {
    let creator = with_states(scope_at(DesignFeatureKind::Split, CREATOR), 1, 0);
    let consumer = scope_at(DesignFeatureKind::RemoveBody, SCOPE);
    let mut document = Document::new([consumer.clone(), creator.clone()]).groups([group(
        0,
        100,
        &[21],
        DesignOperandRole::BODIES_A,
    )]);
    document.body_tails = vec![TailBodyNodes {
        tail_id: format!("{STREAM}:design-body-reference-tail#21"),
        tail_record_index: 21,
        nodes: vec![DesignCombineBodyNode {
            record_index: 31,
            body_entity_suffix: 7,
            creating_scope_record_index: CREATOR,
        }],
    }];
    document.records.design_body_bindings = vec![pair(0, 7, Some("f3d:brep:entity#6"), false)];
    let operation = document.stated().operation;
    let creator_id = crate::record_ids::neutral_feature_id(&creator);
    let mid_id = FeatureId::mint("f3d:model:feature#mid").unwrap();
    let consumer_id = crate::record_ids::neutral_feature_id(&consumer);

    let body_with_id = |id: &str| {
        let mut body = cadmpeg_ir::examples::unit_cube()
            .unwrap()
            .geometry
            .bodies
            .remove(0);
        body.id = BodyId::mint(id).unwrap();
        body
    };
    let mut after_creator = Topology::default();
    after_creator.bodies.push(body_with_id("f3d:brep:entity#5"));
    after_creator.bodies.push(body_with_id("f3d:brep:entity#6"));
    let mut after_mid = Topology::default();
    after_mid.bodies.push(body_with_id("f3d:brep:entity#5"));

    let features = vec![
        feature(
            creator_id.as_str(),
            Some(&creator.id),
            FeatureOperation::unresolved(OperationFamily::Extrude),
        ),
        feature(
            mid_id.as_str(),
            None,
            FeatureOperation::unresolved(OperationFamily::Combine),
        ),
        feature(consumer_id.as_str(), Some(&consumer.id), operation),
    ];
    let (mut ir, scope_def) = base_ir(features, Some((&creator_id, after_creator)));
    ir.design.evaluations.push(Evaluation {
        id: EvaluationId::mint("f3d:eval:evaluation#after-mid").unwrap(),
        scope: scope_def.clone(),
        configuration: None,
        of: Evaluated::State(Position::After(Member::Feature(mid_id))),
        status: EvaluationStatus::Current,
        content: Some(StateContent {
            base: StateBase::Empty,
            delta: StateDelta {
                records: after_mid,
                ..StateDelta::default()
            },
        }),
        native_ref: None,
    });

    let mut records = document.records;
    records.histories.push(history(&[5], &[5, 6]));
    let scope_histories = HashMap::from([(creator.id.clone(), HISTORY.to_owned())]);
    let mut marks = Vec::new();
    let mut losses = Vec::new();
    resolve(
        &mut ir,
        &records,
        &scope_def,
        &Inputs {
            scope_histories: &scope_histories,
            body_tails: &document.body_tails,
            bound_move_faces: &BTreeSet::new(),
        },
        &mut marks,
        &mut losses,
    )
    .unwrap();
    let FeatureOperation::DeleteBodies(delete) =
        &ir.design.features.last().unwrap().definition.operation
    else {
        panic!("expected DeleteBodies");
    };
    assert_eq!(delete.bodies.at, Anchor::Input);
    assert_eq!(picks(&delete.bodies)[0].resolved, None);
    assert!(losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureBodyTailUnbound.kind()));
    assert!(
        unstored::pick_errors(&ir).is_empty(),
        "{:?}",
        unstored::pick_errors(&ir)
    );
}

#[test]
fn an_unstored_tail_scope_does_not_pin_a_later_creator() {
    let creator = with_states(scope_at(DesignFeatureKind::Split, CREATOR), 1, 0);
    let consumer = scope_at(DesignFeatureKind::RemoveBody, SCOPE);
    let mut document = Document::new([consumer.clone(), creator.clone()]).groups([group(
        0,
        100,
        &[21],
        DesignOperandRole::BODIES_A,
    )]);
    document.body_tails = vec![TailBodyNodes {
        tail_id: format!("{STREAM}:design-body-reference-tail#21"),
        tail_record_index: 21,
        nodes: vec![DesignCombineBodyNode {
            record_index: 31,
            body_entity_suffix: 7,
            creating_scope_record_index: CREATOR,
        }],
    }];
    document.records.design_body_bindings = vec![pair(0, 7, Some("f3d:brep:entity#6"), false)];
    let operation = document.stated().operation;
    let creator_id = crate::record_ids::neutral_feature_id(&creator);
    let consumer_id = crate::record_ids::neutral_feature_id(&consumer);

    let mut after_creator = Topology::default();
    let mut body = cadmpeg_ir::examples::unit_cube()
        .unwrap()
        .geometry
        .bodies
        .remove(0);
    body.id = BodyId::mint("f3d:brep:entity#6").unwrap();
    after_creator.bodies.push(body);

    // Place consumer BEFORE creator in the ordered timeline.
    let features = vec![
        feature(consumer_id.as_str(), Some(&consumer.id), operation),
        feature(
            creator_id.as_str(),
            Some(&creator.id),
            FeatureOperation::unresolved(OperationFamily::Extrude),
        ),
    ];
    let (mut ir, scope_def) = base_ir(features, Some((&creator_id, after_creator)));
    let mut records = document.records;
    records.histories.push(history(&[], &[6]));
    let scope_histories = HashMap::from([(creator.id.clone(), HISTORY.to_owned())]);
    let mut marks = Vec::new();
    let mut losses = Vec::new();
    resolve(
        &mut ir,
        &records,
        &scope_def,
        &Inputs {
            scope_histories: &scope_histories,
            body_tails: &document.body_tails,
            bound_move_faces: &BTreeSet::new(),
        },
        &mut marks,
        &mut losses,
    )
    .unwrap();
    let FeatureOperation::DeleteBodies(delete) = &ir.design.features[0].definition.operation else {
        panic!("expected DeleteBodies");
    };
    assert_eq!(delete.bodies.at, Anchor::Input);
    assert_eq!(picks(&delete.bodies)[0].resolved, None);
    assert!(
        unstored::pick_errors(&ir).is_empty(),
        "{:?}",
        unstored::pick_errors(&ir)
    );
}
