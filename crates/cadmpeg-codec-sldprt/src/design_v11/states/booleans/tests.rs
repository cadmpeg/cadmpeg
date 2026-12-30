// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_core::{json, serde_erase::json};

use cadmpeg_ir::design::evaluation::{
    Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::options::{Boolean, BooleanOp};
use cadmpeg_ir::design::refs::{Evaluated, Member, Position, RecordRef};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::topology::{Body, BodyKind, Face, Unstated};

use super::super::super::ops::UNREAD_BOOLEAN;
use super::{separate_joins, settle, sole_makers, Settled};
use std::collections::{HashMap, HashSet};

fn id(name: &str) -> FeatureId {
    FeatureId::mint(format!("sldprt:model:feature#{name}")).unwrap()
}

fn body(name: &str) -> BodyId {
    BodyId::mint(format!("sldprt:brep:body#{name}")).unwrap()
}

fn after(name: &str) -> Position {
    Position::After(Member::Feature(id(name)))
}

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

fn state(of: &str, base: StateBase, removed: Vec<RecordRef>) -> Evaluation {
    Evaluation {
        content: Some(StateContent {
            base,
            delta: StateDelta {
                removed,
                ..StateDelta::default()
            },
        }),
        ..Evaluation::new(
            evaluation(of),
            super::super::super::root_definition(),
            Evaluated::State(after(of)),
            EvaluationStatus::Current,
        )
    }
}

fn evaluation(of: &str) -> cadmpeg_ir::design::ids::EvaluationId {
    cadmpeg_ir::design::ids::EvaluationId::mint(format!("sldprt:model:evaluation#{of}")).unwrap()
}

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
            current_status: EvaluationStatus::Current,
            faces: &[],
            alone: HashSet::new(),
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
        current_status: EvaluationStatus::Current,
        faces: &[],
        alone: HashSet::new(),
    };
    settle(
        &mut features,
        &states,
        &ResourceLimits::default(),
        &mut unread,
        |_| true,
    );
    assert_eq!(unread.len(), 1);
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
            current_status: EvaluationStatus::Current,
            faces: &[],
            alone: HashSet::new(),
        },
        &ResourceLimits::default(),
        &mut unread,
        |_| true,
    );
    assert_eq!(unread.len(), 1);
}

fn restated_face(second_loop: &str) -> bool {
    let face = |surface: &str, own: &str| -> Face {
        json::from_value(json!({
            "id": "sldprt:brep:face#1",
            "shell": "sldprt:brep:shell#1",
            "surface": format!("sldprt:brep:surface#{surface}"),
            "sense": "forward",
            "loops": {"kind": "unspecified", "loops": [format!("sldprt:brep:loop#{own}")]},
        }))
        .unwrap()
    };
    let mut features = vec![revolve("First"), revolve("Second")];
    let mut unread = vec![(id("Second"), UNREAD_BOOLEAN)];
    let bodies = [body("a"), body("b")];
    let at = after("Second");
    let mut first = state(
        "First",
        StateBase::Current(at.clone()),
        vec![RecordRef::Body(body("b"))],
    );
    let records = &mut first.content.as_mut().unwrap().delta.records;
    records.faces.push(face("before", second_loop));
    settle(
        &mut features,
        &Settled {
            scope: &super::super::super::root_definition(),
            evaluations: vec![&first],
            configuration: None,
            current: (&at, &bodies),
            current_status: EvaluationStatus::Current,
            faces: &[face("now", "1")],
            alone: HashSet::new(),
        },
        &ResourceLimits::default(),
        &mut unread,
        |_| true,
    );
    let output = features[1].definition.operation.solid_output().unwrap();
    assert_eq!(unread.is_empty(), output.boolean == Some(Boolean::NewBody));
    unread.is_empty()
}

#[test]
fn a_face_with_another_carrier_and_the_same_loops_is_no_change_of_its_body() {
    assert!(restated_face("1"));
    assert!(!restated_face("2"));
}

#[test]
fn a_feature_that_made_every_face_of_a_body_made_the_body() {
    let geometry = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    let (first, second) = (id("First"), id("Second"));
    let mut makers = HashMap::new();
    for face in &geometry.faces {
        makers.insert(&face.id, &second);
    }
    let current = [geometry.bodies[0].id.clone()];
    let alone = sole_makers(&geometry, &current, &makers);
    assert_eq!(alone, HashSet::from([second.clone()]));
    assert!(sole_makers(&geometry, &[body("other")], &makers).is_empty());
    let mut features = vec![revolve("First"), revolve("Second")];
    let mut unread = vec![(id("Second"), UNREAD_BOOLEAN)];
    settle(
        &mut features,
        &Settled {
            scope: &super::super::super::root_definition(),
            evaluations: Vec::new(),
            configuration: None,
            current: (&after("Second"), &[]),
            current_status: EvaluationStatus::Current,
            faces: &[],
            alone,
        },
        &ResourceLimits::default(),
        &mut unread,
        |_| true,
    );
    assert!(unread.is_empty());
    let boolean = &features[1]
        .definition
        .operation
        .solid_output()
        .unwrap()
        .boolean;
    assert_eq!(*boolean, Some(Boolean::NewBody));

    makers.insert(&geometry.faces[0].id, &first);
    assert!(sole_makers(&geometry, &current, &makers).is_empty());
    makers.remove(&geometry.faces[0].id);
    assert!(sole_makers(&geometry, &current, &makers).is_empty());
}

#[test]
fn the_stored_states_come_before_the_maker_of_every_face() {
    let mut features = vec![revolve("First"), revolve("Second")];
    let mut unread = vec![(id("Second"), UNREAD_BOOLEAN)];
    let bodies = [body("a")];
    let at = after("Second");
    let first = state("First", StateBase::Current(at.clone()), Vec::new());
    settle(
        &mut features,
        &Settled {
            scope: &super::super::super::root_definition(),
            evaluations: vec![&first],
            configuration: None,
            current: (&at, &bodies),
            current_status: EvaluationStatus::Current,
            faces: &[],
            alone: HashSet::from([id("Second")]),
        },
        &ResourceLimits::default(),
        &mut unread,
        |_| true,
    );
    let output = features[1].definition.operation.solid_output().unwrap();
    assert!(matches!(
        output.boolean,
        Some(Boolean::Apply {
            op: BooleanOp::Join,
            ..
        })
    ));
}

#[test]
fn a_curve_before_a_feature_leaves_the_state_before_the_curve() {
    let mut curve = revolve("Curve");
    curve.definition = json::from_value(json!({"operation": {"kind": "curve", "value": {
        "definition": {"kind": "constructed", "value": {"inputs": [], "after": [], "resolved_in": {}}},
        "native_options": {},
        "source_settings": {},
    }}}))
    .unwrap();
    let mut features = vec![revolve("First"), curve, revolve("Second")];
    let mut unread = vec![(id("Second"), UNREAD_BOOLEAN)];
    let at = after("Second");
    let first = state(
        "First",
        StateBase::Current(at.clone()),
        vec![RecordRef::Body(body("b"))],
    );
    settle(
        &mut features,
        &Settled {
            scope: &super::super::super::root_definition(),
            evaluations: vec![&first],
            configuration: None,
            current: (&at, &[body("a"), body("b")]),
            current_status: EvaluationStatus::Current,
            faces: &[],
            alone: HashSet::new(),
        },
        &ResourceLimits::default(),
        &mut unread,
        |_| true,
    );
    assert!(unread.is_empty());
    let boolean = &features[2]
        .definition
        .operation
        .solid_output()
        .unwrap()
        .boolean;
    assert_eq!(*boolean, Some(Boolean::NewBody));
}

/// A thicken and an extrusion can ask for a merge where the state before them holds only sheets.
#[test]
fn a_feature_joins_only_a_stored_solid() {
    let thicken = |name: &str| {
        json::from_value::<Feature>(json!({
            "id": format!("sldprt:model:feature#{name}"),
            "definition": {"operation": {"kind": "thicken", "value": {
                "faces": {"at": {"kind": "input"}, "picks": {"kind": "unread"}},
                "boolean": {"kind": "apply", "op": {"kind": "join"}},
                "native_options": {},
                "source_settings": {},
            }}},
        }))
        .unwrap()
    };
    let joined = |name: &str| {
        let mut feature = revolve(name);
        let output = feature.definition.operation.solid_output_mut().unwrap();
        output.boolean = Some(Boolean::Apply {
            op: BooleanOp::Join,
            targets: None,
        });
        feature
    };
    let separate = |second: Feature, kind: Option<BodyKind>| {
        let mut features = vec![revolve("First"), second];
        let at = after("Second");
        let bodies = [body("a")];
        let scope = super::super::super::root_definition();
        let first = state("First", StateBase::Current(at.clone()), Vec::new());
        let states = Settled {
            scope: &scope,
            evaluations: kind.iter().map(|_| &first).collect(),
            configuration: None,
            current: (&at, &bodies),
            current_status: EvaluationStatus::Current,
            faces: &[],
            alone: HashSet::new(),
        };
        let stored = Body {
            id: body("a"),
            kind: kind.unwrap_or_default(),
            ..json::from_value(json!({"id": "sldprt:brep:body#a", "kind": "solid"})).unwrap()
        };
        let limits = ResourceLimits::default();
        let separate = separate_joins(&mut features, &states, &limits, &[stored]);
        let boolean = match &features[1].definition.operation {
            FeatureOperation::Thicken(thicken) => &thicken.boolean,
            operation => &operation.solid_output().unwrap().boolean,
        };
        let own = *boolean == Some(Boolean::NewBody);
        let separate = separate.into_iter().map(|(feature, _)| feature);
        assert_eq!(own, separate.eq([id("Second")]));
        own
    };
    for second in [thicken("Second"), joined("Second")] {
        assert!(separate(second.clone(), Some(BodyKind::Sheet)));
        assert!(!separate(second.clone(), Some(BodyKind::Solid)));
        // No stored state tells what stands before the feature.
        assert!(!separate(second, None));
    }
}

#[test]
fn a_current_evaluation_on_a_stale_base_is_not_used_for_boolean() {
    let scope = super::super::super::root_definition();
    let at = after("First");
    let bodies = [body("a")];
    let mut stale_base = state("First", StateBase::Current(at.clone()), Vec::new());
    stale_base.status = EvaluationStatus::Stale;
    let leaf = state(
        "Second",
        StateBase::Evaluation(stale_base.id.clone()),
        Vec::new(),
    );
    let states = Settled {
        scope: &scope,
        evaluations: vec![&stale_base, &leaf],
        configuration: None,
        current: (&at, &bodies),
        current_status: EvaluationStatus::Current,
        faces: &[],
        alone: HashSet::new(),
    };
    let limits = ResourceLimits::default();
    assert!(!super::states_after(&states, &limits).contains_key(&id("Second")));
}

#[test]
fn a_current_evaluation_on_a_stale_root_is_not_used_for_boolean() {
    let scope = super::super::super::root_definition();
    let at = after("First");
    let bodies = [body("a")];
    let leaf = state("Second", StateBase::Current(at.clone()), Vec::new());
    let states = Settled {
        scope: &scope,
        evaluations: vec![&leaf],
        configuration: None,
        current: (&at, &bodies),
        current_status: EvaluationStatus::Stale,
        faces: &[],
        alone: HashSet::new(),
    };
    let limits = ResourceLimits::default();
    assert!(!super::states_after(&states, &limits).contains_key(&id("Second")));
}

#[test]
fn a_stale_root_current_state_gives_no_bodies_to_states_after() {
    let scope = super::super::super::root_definition();
    let at = after("First");
    let bodies = [body("a")];
    let states = Settled {
        scope: &scope,
        evaluations: Vec::new(),
        configuration: None,
        current: (&at, &bodies),
        current_status: EvaluationStatus::Stale,
        faces: &[],
        alone: HashSet::new(),
    };
    let limits = ResourceLimits::default();
    assert!(super::states_after(&states, &limits).is_empty());
}
