// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json::from_value;

use super::unstated_outputs;
use crate::design::evaluation::{
    CurrentState, Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use crate::design::feature::{Feature, FeatureDefinition, FeatureOperation, StoredOrigin};
use crate::design::ids::{ContainerId, EvaluationId, FeatureId};
use crate::design::names::{NameEntry, NameKind, TopoName};
use crate::design::options::NativeOptions;
use crate::design::refs::{EntityRef, Evaluated, Member, Position};
use crate::design::scope::DesignScope;
use crate::document::Design;
use crate::ids::{BodyId, ProductDefinitionId};

fn body(key: &str) -> BodyId {
    BodyId::mint(format!("test:model:body#{key}")).unwrap()
}

fn feature(key: &str) -> FeatureId {
    FeatureId::mint(format!("test:design:feature#{key}")).unwrap()
}

fn after(key: &str) -> Position {
    Position::After(Member::Feature(feature(key)))
}

#[test]
fn a_name_a_state_and_a_stored_operation_state_a_result() {
    let definition = ProductDefinitionId::mint("test:model:definition#part").unwrap();
    let mut design = Design::default();
    design.features.push(Feature {
        id: feature("stored"),
        name: None,
        suppressed: None,
        definition: FeatureDefinition {
            operation: FeatureOperation::Stored {
                bodies: Some(vec![body("stored")]),
                tessellations: Vec::new(),
                origin: StoredOrigin::Base {},
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            },
            refine: None,
            fuzzy_tolerance: None,
            assembly: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        unstated: None,
        native_ref: None,
    });
    design.names = BTreeMap::from([(
        EntityRef::Body(body("named")),
        NameEntry {
            name: Some(TopoName::Generated {
                kind: NameKind::Body,
                feature: feature("named"),
                role: None,
                generator: None,
                index: None,
            }),
            native: None,
        },
    )])
    .into();
    let mut delta = StateDelta::default();
    delta
        .records
        .bodies
        .push(from_value(json!({"id": body("evaluated"), "kind": "solid"})).unwrap());
    design.evaluations.push(Evaluation {
        id: EvaluationId::mint("test:design:evaluation#1").unwrap(),
        scope: definition.clone(),
        configuration: None,
        of: Evaluated::State(after("evaluated")),
        status: EvaluationStatus::Current,
        content: Some(StateContent {
            base: StateBase::Empty,
            delta,
        }),
        native_ref: None,
    });
    let state = |at, held| CurrentState {
        at,
        bodies: vec![held],
        poses: BTreeMap::new(),
        status: EvaluationStatus::Current,
        native_ref: None,
    };
    let start = Position::Start(ContainerId::mint("test:design:container#timeline").unwrap());
    design.scopes.push(DesignScope {
        definition,
        roots: Vec::new(),
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: vec![
            state(after("current"), body("current")),
            state(start, body("start")),
        ],
        unproduced: BTreeSet::new(),
        unstated: None,
    });

    let keys = ["stored", "named", "evaluated", "current"];
    let expected = keys.map(|key| (body(key), feature(key)));
    assert_eq!(
        design.stated_outputs(),
        expected
            .iter()
            .map(|(body, feature)| (body, feature))
            .collect::<HashSet<_>>()
    );
}

#[test]
fn the_text_of_unstated_outputs_names_each_body() {
    assert_eq!(unstated_outputs(&feature("pad"), []), None);
    assert_eq!(
        unstated_outputs(&feature("pad"), &[body("1"), body("2")]).as_deref(),
        Some(
            "Feature test:design:feature#pad names output bodies test:model:body#1, test:model:body#2 that no design state identifies as its results."
        )
    );
}
