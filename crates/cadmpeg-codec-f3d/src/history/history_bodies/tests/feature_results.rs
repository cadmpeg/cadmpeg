// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::history_records::{AsmDeltaState, AsmEntityVersion, AsmHistoricalTopology};
use crate::records::feature::scope::DesignFeatureKind;

const HISTORY: &str = "f3d:asm-history#1";

fn scope(name: &str, current: i64, previous: i64) -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        &format!("f3d:Design/BulkStream.dat:design-parameter-scope#{name}"),
        DesignFeatureKind::Extrude,
        1,
    );
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(current);
            draft.previous_history_state_id = Some(previous);
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

fn extrude(name: &str, scope: &DesignParameterScope, outputs: &[i64]) -> Feature {
    let mut feature = feature(name);
    feature.native_ref = Some(scope.id.clone());
    feature
        .evaluation
        .set_definition(FeatureDefinition::Operation(FeatureOperation::Native {
            kind: "Extrude".into(),
            parameters: BTreeMap::new(),
        }));
    feature.evaluation.set_outputs(
        outputs
            .iter()
            .map(|slot| cadmpeg_ir::ids::BodyId::mint(format!("f3d:brep:entity#{slot}")).unwrap())
            .collect::<Vec<_>>()
            .try_into()
            .unwrap(),
    );
    feature
}

/// A chain of four states: the root state 1, state 2 that inserts body
/// slots 7 and 8, and states 3 and 4 that each revise slot 7.
fn chain() -> AsmHistory {
    let state = |state_id: i64, node_index, revision: Option<i64>| {
        let bodies = if revision.is_some() {
            vec![7, 8]
        } else {
            Vec::new()
        };
        let versions = revision.map_or_else(Vec::new, |revision| {
            vec![
                AsmEntityVersion {
                    entity_ref: 7,
                    record_ref: revision,
                },
                AsmEntityVersion {
                    entity_ref: 8,
                    record_ref: 50,
                },
            ]
        });
        (
            AsmDeltaState {
                id: format!("f3d:asm-delta-state#{state_id}"),
                parent: HISTORY.into(),
                byte_offset: 0,
                state_id,
                version_flag: 1,
                state_flag: 0,
                previous_ref: None,
                next_ref: None,
                node_index,
                partner_ref: None,
                owner_ref: 0,
                bulletin_boards: Vec::new(),
                records: Vec::new(),
                transition: None,
            },
            Some(AsmHistoricalTopology {
                bodies,
                ..AsmHistoricalTopology::default()
            }),
            versions,
        )
    };
    crate::test_support::history::history(
        HISTORY.into(),
        0,
        None,
        false,
        vec![
            state(4, 0, Some(12)),
            state(3, 2, Some(11)),
            state(2, 3, Some(10)),
            state(1, 1, None),
        ],
    )
}

struct Fixture {
    features: Vec<Feature>,
    scopes: Vec<DesignParameterScope>,
    histories: Vec<AsmHistory>,
    bindings: HashMap<String, String>,
}

/// Extrude A commits state 3 with output slots 7 and 8. Extrude B, when
/// present, commits state 4 with output slot 7.
fn fixture(with_consumer: bool) -> Fixture {
    let mut scopes = vec![scope("a", 3, 2)];
    let mut features = vec![extrude("a", &scopes[0], &[7, 8])];
    if with_consumer {
        scopes.push(scope("b", 4, 3));
        features.push(extrude("b", &scopes[1], &[7]));
    }
    let bindings = scopes
        .iter()
        .map(|scope| (scope.id.clone(), HISTORY.to_owned()))
        .collect();
    Fixture {
        features,
        scopes,
        histories: vec![chain()],
        bindings,
    }
}

impl Fixture {
    fn inputs(&self) -> Inputs<'_> {
        Inputs {
            features: &self.features,
            scopes: &self.scopes,
            histories: &self.histories,
            bindings: &self.bindings,
            primary_brep: None,
            groups: &[],
            operands: &[],
            recipes: &[],
        }
    }
}

#[test]
fn a_result_that_a_later_feature_revises_names_that_feature_as_its_consumer() {
    let fixture = fixture(true);
    let mut earlier = BTreeMap::new();
    let mut losses = Vec::new();
    let results = feature_result_wants(fixture.inputs(), &mut earlier, &mut losses);
    assert!(losses.is_empty(), "{losses:?}");
    // Slot 8 is unchanged at state 3, and no state after state 4 revises
    // slot 7, so neither is requested.
    let [want] = results.get(&0).map(Vec::as_slice).unwrap_or_default() else {
        panic!("one request: {}", results.len())
    };
    assert_eq!((want.state, want.slot), (3, 7));
    assert_eq!(want.producer.map(|f| &f.id), Some(&fixture.features[0].id));
    assert_eq!(want.consumer.map(|f| &f.id), Some(&fixture.features[1].id));
    assert!(!want.capture_current && !want.consumed && want.identity.is_none());
}

#[test]
fn a_later_change_that_no_feature_commits_leaves_the_consumer_unresolved() {
    let fixture = fixture(false);
    let mut earlier = BTreeMap::new();
    let mut losses = Vec::new();
    let results = feature_result_wants(fixture.inputs(), &mut earlier, &mut losses);
    let [want] = results.get(&0).map(Vec::as_slice).unwrap_or_default() else {
        panic!("one request")
    };
    assert_eq!((want.state, want.slot), (3, 7));
    assert!(want.consumer.is_none());
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert_eq!(
        loss.code,
        F3dLossCode::FeatureHistoryBodyConsumerUnresolved.kind()
    );
}

#[test]
fn an_earlier_request_for_the_same_slot_and_state_takes_the_result_as_its_producer() {
    let fixture = fixture(true);
    let split = feature("split");
    let mut earlier = BTreeMap::from([(
        0,
        vec![Want {
            origin: &split,
            producer: None,
            consumer: Some(&split),
            state: 3,
            slot: 7,
            identity: None,
            capture_current: false,
            consumed: false,
        }],
    )]);
    let mut losses = Vec::new();
    let results = feature_result_wants(fixture.inputs(), &mut earlier, &mut losses);
    assert!(results.is_empty());
    let [want] = earlier[&0].as_slice() else {
        panic!("one earlier request")
    };
    assert_eq!(want.producer.map(|f| &f.id), Some(&fixture.features[0].id));
    assert_eq!(want.consumer.map(|f| &f.id), Some(&split.id));
}

#[test]
fn a_state_that_two_features_commit_requests_no_result() {
    let mut fixture = fixture(true);
    let twin = scope("twin", 3, 2);
    fixture.features.push(extrude("twin", &twin, &[7]));
    fixture.bindings.insert(twin.id.clone(), HISTORY.to_owned());
    fixture.scopes.push(twin);
    let mut earlier = BTreeMap::new();
    let mut losses = Vec::new();
    let results = feature_result_wants(fixture.inputs(), &mut earlier, &mut losses);
    assert!(results.is_empty());
    assert!(losses.is_empty(), "{losses:?}");
}
