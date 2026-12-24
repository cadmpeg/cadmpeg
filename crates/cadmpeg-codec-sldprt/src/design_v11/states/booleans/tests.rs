// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_core::{json, serde_erase::json};

use cadmpeg_ir::design::evaluation::{
    Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::options::{Boolean, BooleanOp};
use cadmpeg_ir::design::refs::{Evaluated, Member, Position, RecordRef};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::topology::Unstated;

use super::super::super::ops::UNREAD_BOOLEAN;
use super::{settle, Settled};

fn id(name: &str) -> FeatureId {
    FeatureId::mint(format!("sldprt:model:feature#{name}")).unwrap()
}

fn body(name: &str) -> BodyId {
    BodyId::mint(format!("sldprt:brep:body#{name}")).unwrap()
}

fn after(name: &str) -> Position {
    Position::After(Member::Feature(id(name)))
}

/// A revolve that states no Boolean.
fn revolve(name: &str) -> Feature {
    json::from_value(json!({
        "id": format!("sldprt:model:feature#{name}"),
        "definition": {"operation": {"kind": "revolve", "value": {
            "profile": {"at": {"kind": "input"}, "picks": {"kind": "unread"}},
            "output": {"body": {"kind": "solid"}},
            "native_options": {},
            "source_settings": {},
        }}},
        "unstated": "members",
    }))
    .unwrap()
}

/// The state after the feature `of`: the state `base` without `removed`.
fn state(of: &str, base: StateBase, removed: Vec<RecordRef>) -> Evaluation {
    Evaluation {
        id: evaluation(of),
        scope: super::super::super::root_definition(),
        configuration: None,
        of: Evaluated::State(after(of)),
        status: EvaluationStatus::Current,
        content: Some(StateContent {
            base,
            delta: StateDelta {
                removed,
                ..StateDelta::default()
            },
        }),
        native_ref: None,
    }
}

fn evaluation(of: &str) -> cadmpeg_ir::design::ids::EvaluationId {
    cadmpeg_ir::design::ids::EvaluationId::mint(format!("sldprt:model:evaluation#{of}")).unwrap()
}

/// The Boolean of the revolve `Second`, and whether it stays unread, where the current state after
/// `Third` holds `current`, and the states after `Second` and `First` drop those bodies.
fn second(current: &[BodyId], second: Vec<RecordRef>, first: Vec<RecordRef>) -> Option<Boolean> {
    let mut features = vec![revolve("First"), revolve("Second"), revolve("Third")];
    let states = [
        state("Second", StateBase::Current(after("Third")), second),
        state("First", StateBase::Evaluation(evaluation("Second")), first),
    ];
    let other = (id("Third"), "the axis of a revolve");
    let mut unread = vec![(id("Second"), UNREAD_BOOLEAN), other.clone()];
    settle(
        &mut features,
        &Settled {
            scope: &super::super::super::root_definition(),
            evaluations: states.iter().collect(),
            configuration: None,
            current: (&after("Third"), current),
        },
        &ResourceLimits::default(),
        &mut unread,
        |_| true,
    );
    let boolean = features[1]
        .definition
        .operation
        .solid_output_mut()
        .unwrap()
        .boolean
        .clone();
    let settled = boolean.is_some();
    assert!(unread.contains(&other));
    assert_eq!(unread.len(), if settled { 1 } else { 2 });
    assert_eq!(features[1].unstated.is_none(), settled);
    assert_eq!(features[2].unstated, Some(Unstated::Members));
    boolean
}

#[test]
fn a_feature_whose_state_holds_one_more_body_makes_a_new_body() {
    let bodies = [body("a"), body("b")];
    let made = second(&bodies, Vec::new(), vec![RecordRef::Body(body("b"))]);
    assert_eq!(made, Some(Boolean::NewBody));
}

#[test]
fn a_feature_whose_state_holds_no_more_bodies_joins() {
    let joins = |boolean| {
        matches!(
            boolean,
            Some(Boolean::Apply {
                op: BooleanOp::Join,
                ..
            })
        )
    };
    assert!(joins(second(&[body("a")], Vec::new(), Vec::new())));
}

#[test]
fn a_feature_without_a_state_before_it_stays_unread() {
    let mut features = vec![revolve("First"), revolve("Second")];
    let mut unread = vec![(id("Second"), UNREAD_BOOLEAN)];
    let bodies = [body("a")];
    let at = after("Second");
    let scope = super::super::super::root_definition();
    let states = Settled {
        scope: &scope,
        evaluations: Vec::new(),
        configuration: None,
        current: (&at, &bodies),
    };
    settle(
        &mut features,
        &states,
        &ResourceLimits::default(),
        &mut unread,
        |_| true,
    );
    assert_eq!(unread.len(), 1);
    // A feature that does not add material is not settled either.
    let first = state("First", StateBase::Current(at.clone()), Vec::new());
    let states = Settled {
        evaluations: vec![&first],
        ..states
    };
    settle(
        &mut features,
        &states,
        &ResourceLimits::default(),
        &mut unread,
        |_| false,
    );
    assert_eq!(unread.len(), 1);
    settle(
        &mut features,
        &states,
        &ResourceLimits::default(),
        &mut unread,
        |_| true,
    );
    assert!(unread.is_empty());
}

#[test]
fn a_feature_that_adds_a_body_and_changes_another_stays_unread() {
    let mut features = vec![revolve("First"), revolve("Second")];
    let mut unread = vec![(id("Second"), UNREAD_BOOLEAN)];
    let bodies = [body("a"), body("b")];
    let at = after("Second");
    let mut first = state(
        "First",
        StateBase::Current(at.clone()),
        vec![RecordRef::Body(body("b"))],
    );
    let changed = json::from_value(json!({
        "id": "sldprt:brep:body#a", "kind": "solid"
    }))
    .unwrap();
    first
        .content
        .as_mut()
        .unwrap()
        .delta
        .records
        .bodies
        .push(changed);
    settle(
        &mut features,
        &Settled {
            scope: &super::super::super::root_definition(),
            evaluations: vec![&first],
            configuration: None,
            current: (&at, &bodies),
        },
        &ResourceLimits::default(),
        &mut unread,
        |_| true,
    );
    assert_eq!(unread.len(), 1);
}
