// SPDX-License-Identifier: Apache-2.0
//! Body boxes of resolved design states.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::evaluation::{
    CurrentState, Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::ids::{ContainerId, EvaluationId};
use cadmpeg_ir::design::refs::{Evaluated, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::scalar::{PositiveAngle, PositiveLength};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use super::tori::elbow;
use crate::report::BodyBox;
use crate::select::Selection;
use crate::test_support::builders::{
    assert_measured, assert_tight_box, cuboid, measure, merged, renamed,
};
use crate::value::Reading;
use crate::{body_boxes, state_body_boxes, state_document};

fn position(key: &str) -> Position {
    Position::Start(ContainerId::mint(format!("test:design:container#{key}")).expect("id"))
}

fn evaluation(key: &str) -> EvaluationId {
    EvaluationId::mint(format!("test:design:evaluation#{key}")).expect("id")
}

fn shift(x: f64) -> Transform {
    Transform::affine([
        [1.0, 0.0, 0.0, x],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .expect("finite translation")
}

/// `current` as the current model of one scope, and the evaluation
/// `earlier` whose stored state is `state`, a delta from the current state.
fn history(mut current: CadIr, state: &Topology) -> CadIr {
    let definition = ProductDefinitionId::mint("test:design:definition#0".to_owned()).expect("id");
    let bodies: Vec<_> = current
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect();
    let mut product = ProductDefinition::new(definition.clone(), Storage::Embedded);
    product.bodies.clone_from(&bodies);
    current.model.product_definitions.push(product);
    current.design.scopes.push(DesignScope {
        definition: definition.clone(),
        roots: Vec::new(),
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: vec![CurrentState {
            at: position("last"),
            bodies,
            poses: BTreeMap::new(),
            status: EvaluationStatus::Current,
            native_ref: None,
        }],
        unproduced: BTreeSet::new(),
        unstated: None,
    });
    let delta = StateDelta::between_topologies(state, &current.geometry);
    current.design.evaluations.push(Evaluation {
        id: evaluation("earlier"),
        scope: definition,
        configuration: None,
        of: Evaluated::State(position("earlier")),
        status: EvaluationStatus::Current,
        content: Some(StateContent {
            base: StateBase::Current(position("last")),
            delta,
        }),
        native_ref: None,
    });
    current
}

/// The records of the evaluation `earlier` of `ir`.
fn earlier(ir: &CadIr) -> Topology {
    ir.evaluation_resolver()
        .resolve(&evaluation("earlier"), &ResourceLimits::default())
        .expect("the state resolves")
        .into_records()
}

fn assert_same_boxes(left: &[BodyBox], right: &[BodyBox]) {
    let values = |boxes: &[BodyBox]| -> Vec<_> {
        boxes
            .iter()
            .map(|one| {
                (
                    one.body().clone(),
                    json::to_value(one.bbox()).expect("a box serializes"),
                    one.vertex_box()
                        .as_ref()
                        .map(|value| json::to_value(value).expect("a box serializes")),
                )
            })
            .collect()
    };
    assert_eq!(values(left), values(right));
}

/// The block that a later feature lengthens from `z = 3` to `z = 5`, and the
/// block that another later feature adds.
fn lengthened_and_added() -> (CadIr, CadIr) {
    let short = cuboid([0.0; 3], [1.0, 2.0, 3.0]);
    let long = cuboid([0.0; 3], [1.0, 2.0, 5.0]);
    let added = renamed(
        &cuboid([10.0, 0.0, 0.0], [14.0, 1.0, 1.0]),
        "test:model:",
        "test:added:",
    );
    (short, merged(&long, &added))
}

#[test]
fn a_state_equal_to_the_current_model_has_the_boxes_of_the_current_model() {
    let (_, mut current) = lengthened_and_added();
    current.tolerances.linear = PositiveLength::new(0.02).expect("positive");
    current.tolerances.angular = PositiveAngle::new(0.03).expect("positive");
    let state = current.geometry.clone();
    let ir = history(current, &state);

    let records = earlier(&ir);
    assert_eq!(records, ir.geometry);
    let document = state_document(&ir, records.clone());
    assert_eq!(document.tolerances, ir.tolerances);
    let expected = body_boxes(&ir).expect("the box pass completes");
    assert_eq!(expected.len(), 2);
    let boxes = state_body_boxes(&ir, records).expect("the box pass completes");
    assert_same_boxes(&boxes, &expected);
}

#[test]
fn a_state_before_later_features_has_its_own_boxes_and_volumes() {
    let (short, current) = lengthened_and_added();
    let ir = history(current, &short.geometry);
    let records = earlier(&ir);

    let boxes = state_body_boxes(&ir, records.clone()).expect("the box pass completes");
    let [body] = boxes.as_slice() else {
        panic!("the state holds one body and not the added one");
    };
    assert_eq!(body.body(), short.geometry.bodies[0].id.as_str());
    assert_tight_box(body.bbox(), [0.0; 3], [1.0, 2.0, 3.0], 3.0);

    let report = measure(&state_document(&ir, records), &Selection::default());
    let [row] = report.bodies().as_slice() else {
        panic!("one body row");
    };
    assert_measured(row.volume().as_ref().expect("volume"), 6.0, 6.0);

    let now = body_boxes(&ir).expect("the box pass completes");
    let lengthened = now
        .iter()
        .find(|one| one.body() == body.body())
        .expect("the current model holds the body");
    assert_eq!(now.len(), 2);
    assert_tight_box(lengthened.bbox(), [0.0; 3], [1.0, 2.0, 5.0], 5.0);
}

/// The state holds the block under a transform that moves it 7 mm along `x`,
/// and a pose that moves an occurrence 100 mm along `x`.
#[test]
fn a_state_box_has_the_body_transform_and_no_pose() {
    let (mut moved, current) = lengthened_and_added();
    moved.geometry.bodies[0].transform = Some(shift(7.0));
    let mut ir = history(current, &moved.geometry);
    let path = OccurrencePath(vec![PathStep {
        occurrence: StepRef::Occurrence(
            OccurrenceId::mint("test:design:occurrence#0".to_owned()).expect("id"),
        ),
        configuration: None,
    }]);
    ir.design.evaluations[0]
        .content
        .as_mut()
        .expect("stored content")
        .delta
        .poses
        .insert(path.clone(), Some(shift(100.0)));

    let state = ir
        .evaluation_resolver()
        .resolve(&evaluation("earlier"), &ResourceLimits::default())
        .expect("the state resolves");
    assert_eq!(state.poses().get(&path), Some(&shift(100.0)));
    let boxes = state_body_boxes(&ir, state.into_records()).expect("the box pass completes");
    let [body] = boxes.as_slice() else {
        panic!("one body box");
    };
    assert_tight_box(body.bbox(), [7.0, 0.0, 0.0], [8.0, 2.0, 3.0], 8.0);
}

/// No witness confirms the declared orientation of the elbow's face, in the
/// state as in the current model.
#[test]
fn a_state_box_on_an_unconfirmed_orientation_says_so() {
    let bend = elbow([0.0, 0.0]);
    let (_, current) = lengthened_and_added();
    let ir = history(current, &bend.geometry);
    let boxes = state_body_boxes(&ir, earlier(&ir)).expect("the box pass completes");
    let [body] = boxes.as_slice() else {
        panic!("one body box");
    };
    let measured = body.bbox().measured().expect("a box");
    assert_eq!(measured.reading(), Some(Reading::Declared));
    let [candidate] = measured.candidates() else {
        panic!("one candidate");
    };
    assert_eq!(candidate.reading(), Reading::Complement);
    assert_same_boxes(&boxes, &body_boxes(&bend).expect("the box pass completes"));
}
