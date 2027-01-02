// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_core::nonblank_literal;
use cadmpeg_ir::design::evaluation::{
    Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::options::Boolean;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::document::CadIr;
use cadmpeg_test_support::design::{cube_with_sketches, feature_id, push_extrusion};

use super::{Boundary, Effect, Step, Stored, Timeline};

const KEYS: [&str; 5] = ["Rectangle", "Extrude1", "Arcs", "Extrude2", "Extrude3"];

/// A cube whose five features store the state after each key in `states`, and
/// whose current geometry is the result of none.
fn document(states: &[(&str, EvaluationStatus)]) -> CadIr {
    let mut ir = document_with_current(states);
    ir.design.scopes[0].current.clear();
    ir
}

fn document_with_current(states: &[(&str, EvaluationStatus)]) -> CadIr {
    let mut ir = cube_with_sketches(10.0, 10.0);
    for key in ["Extrude1", "Extrude2", "Extrude3"] {
        push_extrusion(&mut ir, key, "Rectangle", Boolean::NewBody, 5.0);
    }
    let scope = ir.design.scopes[0].definition.clone();
    let records = ir.geometry.clone();
    for (key, status) in states {
        let at = Position::After(Member::Feature(feature_id(key)));
        ir.design.evaluations.push(Evaluation {
            content: Some(StateContent {
                base: StateBase::Empty,
                delta: StateDelta {
                    records: records.clone(),
                    ..Default::default()
                },
            }),
            ..Evaluation::new(
                format!("synthetic:test:evaluation#{key}")
                    .try_into()
                    .expect("an id"),
                scope.clone(),
                Evaluated::State(at),
                *status,
            )
        });
    }
    ir
}

fn ids() -> [FeatureId; 5] {
    KEYS.map(feature_id)
}

fn timeline<'a>(ir: &'a CadIr, ids: &'a [FeatureId; 5], effects: [Effect; 5]) -> Timeline<'a> {
    let steps = ids
        .iter()
        .zip(effects)
        .map(|(feature, effect)| Step { feature, effect })
        .collect();
    Timeline::new(ir, &ir.design.scopes[0].definition, None, steps)
}

const PLAIN: [Effect; 5] = [
    Effect::Keeps,
    Effect::Builds,
    Effect::Keeps,
    Effect::Builds,
    Effect::Builds,
];

fn ends(timeline: &Timeline<'_>, refused: usize) -> Vec<usize> {
    timeline
        .boundaries(refused, &ResourceLimits::default())
        .map(|found| found.expect("states within the limits").0.end())
        .collect()
}

#[test]
fn the_smallest_boundary_with_a_stored_state_comes_first() {
    let current = EvaluationStatus::Current;
    let ir = document(&[("Extrude1", current), ("Extrude2", current)]);
    let ids = ids();
    let timeline = timeline(&ir, &ids, PLAIN);
    assert_eq!(ends(&timeline, 1), [2, 4]);
    assert_eq!(
        ends(&timeline, 3),
        [4],
        "a boundary holds the refused feature"
    );
    assert!(
        ends(&timeline, 4).is_empty(),
        "nothing is stored after the last feature"
    );
}

#[test]
fn a_place_is_a_position_only_where_geometry_is_on_record() {
    let places = |ir: &CadIr| {
        let ids = ids();
        timeline(ir, &ids, PLAIN)
            .positions(1)
            .map(|boundary| boundary.end())
            .collect::<Vec<_>>()
    };
    assert!(places(&document(&[])).is_empty());
    assert!(places(&document(&[("Extrude1", EvaluationStatus::Stale)])).is_empty());
    assert_eq!(
        places(&document(&[("Extrude1", EvaluationStatus::Current)])),
        [2]
    );
    assert_eq!(places(&document_with_current(&[])), [5]);
}

#[test]
fn a_boundary_states_what_it_freezes_and_what_stays_live() {
    let ir = document(&[("Extrude2", EvaluationStatus::Current)]);
    let ids = ids();
    let timeline = timeline(&ir, &ids, PLAIN);
    let limits = ResourceLimits::default();
    let (boundary, stored) = timeline
        .boundaries(1, &limits)
        .next()
        .expect("a boundary")
        .expect("a state");
    assert_eq!(boundary.trigger(), &ids[1]);
    assert_eq!(
        boundary.frozen(),
        [ids[1].clone(), ids[3].clone()],
        "a sketch makes no body"
    );
    assert_eq!(boundary.downstream, [ids[4].clone()]);
    assert!(matches!(stored, Stored::State(_)));
    assert_eq!(stored.topology().bodies.len(), ir.geometry.bodies.len());
    let cut = boundary.written_as(vec![nonblank_literal!("Import1")]);
    assert_eq!(cut.frozen().len(), 2);
}

#[test]
fn the_current_geometry_is_the_last_boundary() {
    let ir = document_with_current(&[("Extrude1", EvaluationStatus::Current)]);
    let ids = ids();
    let timeline = timeline(&ir, &ids, PLAIN);
    let limits = ResourceLimits::default();
    let found = timeline
        .boundaries(1, &limits)
        .map(|found| found.expect("states within the limits"))
        .map(|(boundary, stored)| (boundary.end(), matches!(stored, Stored::Current(_))))
        .collect::<Vec<_>>();
    assert_eq!(found, [(2, false), (5, true)]);
}

#[test]
fn a_stale_or_failed_state_stands_for_nothing() {
    for status in [EvaluationStatus::Stale, EvaluationStatus::Failed] {
        let ir = document(&[("Extrude1", status)]);
        let ids = ids();
        assert!(ends(&timeline(&ir, &ids, PLAIN), 1).is_empty());
    }
}

#[test]
fn a_feature_that_keeps_the_bodies_keeps_their_state() {
    let ir = document(&[("Arcs", EvaluationStatus::Current)]);
    let ids = ids();
    assert_eq!(ends(&timeline(&ir, &ids, PLAIN), 1), [2, 3]);
}

#[test]
fn no_boundary_stands_behind_the_timeline_marker() {
    let current = EvaluationStatus::Current;
    let ir = document(&[("Extrude1", current), ("Extrude2", current)]);
    let ids = ids();
    let mut effects = PLAIN;
    effects[3] = Effect::RolledBack;
    effects[4] = Effect::RolledBack;
    let timeline = timeline(&ir, &ids, effects);
    assert_eq!(ends(&timeline, 1), [2]);
    assert!(ends(&timeline, 3).is_empty());
    let end = timeline.at_end(None).expect("a boundary");
    assert_eq!((end.end(), end.frozen()), (3, &[ids[1].clone()][..]));
}

#[test]
fn a_boundary_at_the_end_leaves_out_what_the_file_states() {
    let ir = document(&[]);
    let ids = ids();
    let mut effects = PLAIN;
    effects[1] = Effect::Stated;
    let end = timeline(&ir, &ids, effects)
        .at_end(Some(4))
        .expect("a boundary");
    assert_eq!(end.trigger(), &ids[4]);
    assert_eq!(end.frozen(), [ids[3].clone(), ids[4].clone()]);
    assert!(end.downstream.is_empty());
    assert_eq!(
        timeline(&ir, &ids, [Effect::Keeps; 5]).at_end(Some(0)),
        None
    );
}

#[test]
fn a_boundary_around_one_feature_freezes_it_alone() {
    let id = feature_id("Extrude1");
    let boundary = Boundary::around(&id, vec![id.clone()]);
    assert_eq!(
        (boundary.trigger(), boundary.frozen()),
        (&id, &[id.clone()][..])
    );
}
