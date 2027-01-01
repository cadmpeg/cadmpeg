// SPDX-License-Identifier: Apache-2.0
//! What each typed walk takes from a record.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use super::*;
use crate::declared_measures::DeclaredTarget;
use crate::design::construction::{kinds, Construction, ConstructionInput};
use crate::design::dimension::Dimension;
use crate::design::expr::Expression;
use crate::design::ids::ProcessParameterId;
use crate::design::ops::body::{TransformStep, Transformation};
use crate::design::refs::{EntityRef, Evaluated};
use crate::design::selection::Ordered;
use crate::design::selection::{Members, Picks, Selection, UnresolvedPick, UnresolvedPickReason};
use crate::design::selection::{OccurrencePath, PathStep, StepRef};
use crate::ids::{BodyId, OccurrenceId};
use crate::process::Choice;
use crate::references::InstanceTarget;
use crate::scalar::FinitePoint3;
use crate::test_support::changes::{
    after, configuration, feature, id, measure, neutral, parameter_id,
};
use crate::test_support::design_root::generated;

fn body_id(key: u32) -> BodyId {
    id("body", key)
}

fn pinned(at: Position, pick: Picked) -> Selection<crate::design::selection::Ordered> {
    Selection::one(Anchor::Pinned(at), pick)
}

fn set(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|id| (*id).to_owned()).collect()
}

#[test]
fn reads_hold_positions_anchors_and_model_measures() {
    let pick = Picked::new(PickTarget::Feature(feature(1)));
    let selections = vec![
        pinned(after(2), pick.clone()),
        Selection::one(Anchor::Input, pick.clone()),
        Selection::one(Anchor::Current, pick),
    ];
    let found = record_reads(&selections);
    assert_eq!(
        found.states,
        [
            StateRead::At(after(2)),
            StateRead::Input,
            StateRead::Current
        ]
    );
    assert!(found.mentions.contains(feature(1).as_str()));
    assert!(found.state_mentions.contains(after(2).id()));
    assert!(!found.mentions.contains(after(2).id()));

    let mut model = measure(after(1), 1.0);
    model.of = MeasureTarget::Model;
    let expression: Expression = neutral("@0", &[], &[model]);
    assert_eq!(record_reads(&expression).states, [StateRead::Current]);
}

#[test]
fn positions_move_and_selections_re_anchor() {
    let from = [after(2)];
    let pick = Picked::new(PickTarget::Component);
    let mut moved = pinned(after(2), pick.clone());
    assert!(retarget(&mut moved, &from, &after(1)).unwrap());
    assert_eq!(moved.at, Anchor::Pinned(after(1)));
    assert!(!retarget(&mut moved, &from, &after(1)).unwrap());

    let mut anchored = pinned(after(2), pick);
    assert!(re_anchor(&mut anchored, &from).unwrap());
    assert_eq!(anchored.at, Anchor::Current);

    let mut positions = BTreeSet::from([after(2), after(3)]);
    assert!(retarget(&mut positions, &from, &after(1)).unwrap());
    assert_eq!(positions, BTreeSet::from([after(1), after(3)]));
}

#[test]
fn a_deleted_record_clears_resolutions_and_candidates() {
    let gone = set(&[body_id(1).as_str()]);
    let resolved = Picked {
        resolved: Some(vec![EntityRef::Body(body_id(1))]),
        resolution: Some(PickResolution::Alias),
        ..Picked::new(PickTarget::Component)
    };
    let unresolved = Picked {
        resolution: Some(PickResolution::Unresolved(UnresolvedPick {
            candidates: Some(vec![EntityRef::Body(body_id(1))]),
            ..UnresolvedPick::new(UnresolvedPickReason::MultipleCandidates)
        })),
        ..Picked::new(PickTarget::Feature(feature(2)))
    };
    let mut selection = Selection::<Ordered>::new(
        Anchor::Current,
        Picks::Named(Members::new(vec![resolved, unresolved]).unwrap()),
    );
    assert!(clear_resolved(&mut selection, &gone).unwrap());
    let Picks::Named(picks) = &selection.picks else {
        panic!("named")
    };
    let [first, second] = picks.as_slice() else {
        panic!("two picks")
    };
    assert_eq!((&first.resolved, &first.resolution), (&None, &None));
    assert_eq!(
        second.resolution,
        Some(PickResolution::Unresolved(UnresolvedPick::new(
            UnresolvedPickReason::MultipleCandidates
        )))
    );
    assert!(!clear_resolved(&mut selection, &gone).unwrap());
}

#[test]
fn a_bound_parameter_clears_the_composed_transform() {
    let mut transformation = Transformation {
        steps: vec![TransformStep::Translate {
            direction: Construction::new(Vec::new(), None),
            distance: Some(Dimension::Parameter(parameter_id(1))),
        }],
        resolved: Some(crate::transform::Transform::identity()),
        ..Transformation::new()
    };
    let mut unbound = transformation.clone();
    assert!(clear_transformations(&mut transformation, &set(&[parameter_id(1).as_str()])).unwrap());
    assert_eq!(transformation.resolved, None);
    assert!(!clear_transformations(&mut unbound, &set(&[parameter_id(2).as_str()])).unwrap());
    assert!(unbound.resolved.is_some());
}

#[test]
fn only_a_cached_construction_value_moves_with_the_configuration() {
    let point = |x| FinitePoint3::new(crate::math::Point3::new(x, 0.0, 0.0)).unwrap();
    let mut cached: Construction<kinds::Point> =
        Construction::new(vec![ConstructionInput::new()], Some(point(1.0)));
    cached.resolved_in.insert(configuration(2), point(2.0));
    let mut stated: Construction<kinds::Point> = Construction::new(Vec::new(), Some(point(3.0)));
    assert!(exchange_constructions(&mut cached, &configuration(1), &configuration(2)).unwrap());
    assert_eq!(cached.resolved, Some(point(2.0)));
    assert_eq!(
        cached.resolved_in,
        BTreeMap::from([(configuration(1), point(1.0))])
    );
    assert!(!exchange_constructions(&mut stated, &configuration(1), &configuration(2)).unwrap());
    assert_eq!(stated.resolved, Some(point(3.0)));
}

#[test]
fn a_stale_measure_loses_its_cache() {
    let held = |second: Measure| neutral("@0 + @1", &[], &[measure(after(1), 1.0), second]);
    let mut expression = held(measure(after(2), 2.0));
    assert!(clear_measures(&mut expression, &mut |reads| {
        reads.states == [StateRead::At(after(2))]
    })
    .unwrap());
    let mut cleared = measure(after(2), 2.0);
    cleared.cached = None;
    assert_eq!(expression, held(cleared));
}

#[test]
fn a_dirty_parameter_clears_the_choice_read_from_it() {
    let parameter: ProcessParameterId = id("process-parameter", 1);
    let mut choice = Choice {
        value: Some(7u32),
        parameters: BTreeSet::from([parameter.clone()]),
        ..Choice::new()
    };
    assert!(!clear_choices(&mut choice, &set(&[parameter_id(1).as_str()])).unwrap());
    assert!(clear_choices(&mut choice, &set(&[parameter.as_str()])).unwrap());
    assert_eq!(choice.value, None);
}

#[test]
fn targets_name_their_entities_and_state() {
    let state = StateRef::new(Evaluated::State(after(1)));
    let held = InstanceTarget {
        entity: body_id(1),
        path: None,
        state: Some(state.clone()),
    };
    let current = DeclaredTarget::Bodies {
        bodies: vec![body_id(2), body_id(3)],
    };
    let found: Vec<_> = targets(&(held.clone(), current, DeclaredTarget::State(state.clone())))
        .into_iter()
        .map(|target| (target.ids, target.state))
        .collect();
    let text = |key| body_id(key).as_str().to_owned();
    assert_eq!(
        found,
        [
            (vec![text(1)], Some(state.clone())),
            (vec![text(2), text(3)], None),
            (Vec::new(), Some(state.clone())),
        ]
    );
    let lost = set(&[body_id(1).as_str()]);
    let target = &targets(&held)[0];
    assert!(target.deleted(&lost, &HashSet::from([state])));
    assert!(!target.deleted(&lost, &HashSet::new()));
}

#[test]
fn a_lost_entity_is_not_a_use_inside_a_state_a_target_or_a_witness() {
    let lost = set(&[body_id(1).as_str()]);
    let none = BTreeSet::new();
    let mut target = InstanceTarget {
        entity: body_id(1),
        path: None,
        state: None,
    };
    assert!(names_deleted(&target, &none, &lost));
    target.state = Some(StateRef::new(Evaluated::State(after(1))));
    assert!(!names_deleted(&target, &none, &lost));
    assert!(names_deleted(&target, &lost, &none));

    let entity = Picked::new(PickTarget::Entity(generated(1)));
    let producer = set(&ids_of(&mut generated(1))
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>());
    assert!(!producer.is_empty());
    assert!(!names_deleted(&entity, &producer, &none));
    let sketch = Picked::new(PickTarget::Feature(feature(1)));
    assert!(names_deleted(&sketch, &none, &set(&[feature(1).as_str()])));
}

#[test]
fn a_deleted_occurrence_of_a_target_path_is_a_use() {
    let occurrence: OccurrenceId = id("occurrence", 1);
    let target = InstanceTarget {
        entity: body_id(1),
        path: Some(OccurrencePath(vec![PathStep {
            occurrence: StepRef::Occurrence(occurrence.clone()),
            configuration: None,
        }])),
        state: None,
    };
    let path_only = set(&[occurrence.as_str()]);
    assert!(names_deleted(&target, &path_only, &BTreeSet::new()));
    assert!(names_deleted(&target, &BTreeSet::new(), &path_only));
}
