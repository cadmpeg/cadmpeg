// SPDX-License-Identifier: Apache-2.0
//! Regression tests for `RemoveBody` whole-body reference-tail anchoring.

use super::tail_bodies::{
    delete_bodies, held_topology, history, pair, resolve_removal, scope_feature, tail_document,
    with_states, CREATOR, HISTORY,
};
use super::*;
use crate::design_v11::body::tests::picks;

#[test]
fn a_tailless_scope_whose_entering_state_lost_the_creators_body_stays_native() {
    let creator = with_states(scope_at(DesignFeatureKind::Split, CREATOR), 1, 0);
    let consumer = scope_at(DesignFeatureKind::RemoveBody, SCOPE);
    let mut document = tail_document(&consumer, &creator, &[(31, 7)]);
    document.records.design_body_bindings = vec![pair(0, 7, Some("f3d:brep:entity#6"), false)];
    let operation = document.stated().operation;
    let creator_id = crate::record_ids::neutral_feature_id(&creator);
    let mid_id = FeatureId::mint("f3d:model:feature#mid").unwrap();

    let after_creator = held_topology(&["f3d:brep:entity#5", "f3d:brep:entity#6"]);
    let after_mid = held_topology(&["f3d:brep:entity#5"]);

    let features = vec![
        scope_feature(
            &creator,
            FeatureOperation::unresolved(OperationFamily::Extrude),
        ),
        feature(
            mid_id.as_str(),
            None,
            FeatureOperation::unresolved(OperationFamily::Combine),
        ),
        scope_feature(&consumer, operation),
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
    let (_, losses) = resolve_removal(
        &mut ir,
        &records,
        &scope_def,
        &document.body_tails,
        &scope_histories,
        &BTreeMap::new(),
    );
    let bodies = delete_bodies(ir.design.features.last().unwrap());
    assert_eq!(bodies.at, Anchor::Input);
    assert_eq!(picks(bodies)[0].resolved, None);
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
    let mut document = tail_document(&consumer, &creator, &[(31, 7)]);
    document.records.design_body_bindings = vec![pair(0, 7, Some("f3d:brep:entity#6"), false)];
    let operation = document.stated().operation;
    let creator_id = crate::record_ids::neutral_feature_id(&creator);

    let after_creator = held_topology(&["f3d:brep:entity#6"]);

    // Place consumer BEFORE creator in the ordered timeline.
    let features = vec![
        scope_feature(&consumer, operation),
        scope_feature(
            &creator,
            FeatureOperation::unresolved(OperationFamily::Extrude),
        ),
    ];
    let (mut ir, scope_def) = base_ir(features, Some((&creator_id, after_creator)));
    let mut records = document.records;
    records.histories.push(history(&[], &[6]));
    let scope_histories = HashMap::from([(creator.id.clone(), HISTORY.to_owned())]);
    let (_, _) = resolve_removal(
        &mut ir,
        &records,
        &scope_def,
        &document.body_tails,
        &scope_histories,
        &BTreeMap::new(),
    );
    let bodies = delete_bodies(&ir.design.features[0]);
    assert_eq!(bodies.at, Anchor::Input);
    assert_eq!(picks(bodies)[0].resolved, None);
    assert!(
        unstored::pick_errors(&ir).is_empty(),
        "{:?}",
        unstored::pick_errors(&ir)
    );
}
