// SPDX-License-Identifier: Apache-2.0
//! History and dependency queries over the editor's design fixtures.

use super::*;
use crate::design::ids::{ContainerId, EvaluationId};
use crate::design::ops::sketch::{
    EntityDefinition, Operand, PlanarCurve, Sketch, SketchConstraint, SketchEntity, SketchPlane,
    SketchRelation, SketchSolve,
};
use crate::design::program::{ParameterProgram, ProgramBody, Statement};
use crate::design::spreadsheet::{CellAddress, Spreadsheet, SpreadsheetCell};
use crate::queries::history::query::{DependencyEdge, DependencyImpact, HistoryEntry};
use crate::queries::history::DependencyEdgeKind::*;
use crate::queries::history::DependencyNode;
use crate::scalar::FinitePoint2;

fn f(key: u32) -> DependencyNode {
    DependencyNode::Feature(feature(key))
}

fn p(key: u32) -> DependencyNode {
    DependencyNode::Parameter(parameter_id(key))
}

fn container(key: u32) -> ContainerId {
    id("container", key)
}

fn member(key: u32) -> Member {
    Member::Feature(feature(key))
}

fn edge(to: DependencyNode, kind: crate::queries::history::DependencyEdgeKind) -> DependencyEdge {
    DependencyEdge { to, kind }
}

#[test]
fn expression_chain_reaches_the_feature_and_its_states() {
    let document = timeline();
    let index = document.design_dependencies().unwrap();
    let mut expected = DependencyImpact {
        features: BTreeSet::from([feature(2)]),
        parameters: BTreeSet::from([parameter_id(1), parameter_id(2)]),
        evaluations: BTreeSet::from([id("evaluation", 2), id("evaluation", 3)]),
        current_states: vec![(definition(), after(3))],
        ..DependencyImpact::new()
    };
    assert_eq!(index.dependents([p(1), p(1)]), expected);
    expected.current_states.clear();
    assert_eq!(index.upstream([f(2)]), expected);
    assert_eq!(index.direct_edges(&p(2)), [edge(p(1), ExpressionRef)]);
    assert_eq!(index.direct_edges(&f(2)), [edge(p(2), FeatureRef)]);
    assert!(index.direct_edges(&p(1)).is_empty());
}

fn measured(key: u32, at: Anchor) -> DesignParameter {
    let measure = Measure::new(
        MeasureKind::Length,
        MeasureTarget::Selection(Selection::new(at, Picks::Unread)),
    );
    length(key, neutral("@0", &[], &[measure]), None)
}

#[test]
fn pinned_input_and_current_reads_follow_different_history_prefixes() {
    let mut document = timeline();
    document.design.parameters.extend([
        measured(3, Anchor::Pinned(after(1))),
        DesignParameter {
            owner: Some(ParameterOwner::Feature(feature(3))),
            ..measured(4, Anchor::Input)
        },
        measured(5, Anchor::Current),
        length(
            6,
            neutral(
                "@0",
                &[],
                &[Measure::new(MeasureKind::Volume, MeasureTarget::Model)],
            ),
            None,
        ),
    ]);
    let index = document.design_dependencies().unwrap();
    for (key, last) in [(3, 1), (4, 2), (5, 3), (6, 3)] {
        assert_eq!(
            index.direct_edges(&p(key)),
            (1..=last)
                .map(|target| edge(f(target), StateRead))
                .collect::<Vec<_>>()
        );
        let upstream = index.upstream([p(key)]);
        assert_eq!(upstream.features, (1..=last).map(feature).collect());
        assert_eq!(upstream.parameters.contains(&parameter_id(1)), last >= 2);
        assert_eq!(
            upstream.current_states.contains(&(definition(), after(3))),
            last == 3
        );
        assert_eq!(
            upstream.evaluations.contains(&id("evaluation", 2)),
            last >= 2
        );
        for seed in 1..=3 {
            assert_eq!(
                index
                    .dependents([f(seed)])
                    .parameters
                    .contains(&parameter_id(key)),
                seed <= last
            );
        }
    }
}

#[test]
fn a_model_wide_measure_loses_its_cache_with_the_current_geometry() {
    let mut document = timeline();
    let uncached = Measure::new(MeasureKind::Volume, MeasureTarget::Model);
    let cached = Measure {
        cached: Some(crate::test_support::changes::real(2.0)),
        ..uncached.clone()
    };
    document
        .design
        .parameters
        .push(length(6, neutral("@0", &[], &[cached]), None));

    document
        .set_feature_definition(&feature(2), unresolved(2).definition)
        .unwrap();

    let parameter = document
        .design
        .parameters
        .iter()
        .find(|parameter| parameter.id == parameter_id(6))
        .unwrap();
    assert_eq!(
        parameter.definition,
        length(6, neutral("@0", &[], &[uncached]), None).definition
    );
}

/// A state in the inner of two containers holds the members before it, the
/// members before each container above, and those that a rollback leaves.
#[test]
fn a_state_holds_the_features_before_it_in_each_container_around_it() {
    let ordered = |key: u32, members: Vec<Member>, rollback| Container::Ordered {
        name: None,
        id: container(key),
        kind: OrderedKind::Body,
        members,
        folders: Vec::new(),
        rollback,
        placement: None,
    };
    let nested = |key: u32| Member::Container(container(key));
    let mut document = timeline();
    document.design.containers = vec![
        ordered(
            1,
            vec![member(1), nested(3), member(2), nested(2), member(6)],
            Some(Rollback::Before(member(6))),
        ),
        ordered(2, vec![member(3), nested(4), member(7)], None),
        ordered(
            3,
            vec![member(4), member(5)],
            Some(Rollback::Before(member(5))),
        ),
        Container::Unordered {
            id: container(4),
            name: None,
            kind: UnorderedKind::Group,
            members: BTreeSet::from([member(8), member(9)]),
        },
    ];
    let index = document.design_dependencies().unwrap();
    let start = |key: u32| Position::Start(container(key));
    let after_container = |key: u32| Position::After(nested(key));
    for (at, held) in [
        (start(1), &[][..]),
        (after(1), &[1]),
        (after(5), &[1, 4, 5]),
        (after_container(3), &[1, 4]),
        (start(2), &[1, 2, 4]),
        (after(3), &[1, 2, 3, 4]),
        (after(8), &[1, 2, 3, 4, 8]),
        (after(7), &[1, 2, 3, 4, 7, 8, 9]),
        (after_container(2), &[1, 2, 3, 4, 7, 8, 9]),
        (after_container(1), &[1, 2, 3, 4, 7, 8, 9]),
    ] {
        let expected = held.iter().copied().map(feature).collect::<BTreeSet<_>>();
        assert_eq!(index.features_at(&at), Some(expected), "{at:?}");
    }
    assert_eq!(index.features_at(&after(10)), None);
    document.design.containers[2] = Container::Unstated {
        id: container(3),
        members: BTreeSet::from([member(4), member(5)]),
    };
    let index = document.design_dependencies().unwrap();
    assert_eq!(index.features_at(&after(1)), Some([feature(1)].into()));
    assert_eq!(index.features_at(&after(2)), None);
    assert_eq!(index.features_at(&after(4)), None);
}

#[test]
fn state_reads_keep_peers_and_prior_features_but_exclude_the_reader() {
    for (mut document, at) in [
        (grouped(), Anchor::Current),
        (timeline(), Anchor::Current),
        (timeline(), Anchor::Pinned(after(3))),
    ] {
        document.design.features[2] = operation(
            3,
            FeatureOperation::Native {
                kind: crate::codec_name!("test:op"),
                marker: None,
                geometry: None,
                native_options: NativeOptions::from([(
                    crate::codec_name!("test:inputs"),
                    NativeOption::OrderedSelection(Selection::new(at, Picks::Unread)),
                )]),
                source_settings: NativeOptions::new(),
            },
        );
        let index = document.design_dependencies().unwrap();
        assert_eq!(
            index.direct_edges(&f(3)),
            [edge(f(1), StateRead), edge(f(2), StateRead)]
        );
    }
}

#[test]
fn a_state_read_and_an_explicit_pick_of_the_same_feature_have_distinct_edges() {
    let mut document = timeline();
    let pick = Picked::new(PickTarget::Feature(feature(2)));
    let selection = NativeOption::OrderedSelection(Selection::new(
        Anchor::Pinned(after(2)),
        Picks::Named(Members::new(vec![pick]).unwrap()),
    ));
    let mut record = bound(3, 1);
    let FeatureOperation::Native { native_options, .. } = &mut record.definition.operation else {
        panic!("unexpected branch")
    };
    native_options.insert(
        crate::codec_name!("test:inputs"),
        NativeOption::List(vec![selection.clone(), selection]),
    );
    document.design.features[2] = record;
    let index = document.design_dependencies().unwrap();
    assert_eq!(
        index.direct_edges(&f(3)),
        [
            edge(f(1), StateRead),
            edge(f(2), FeatureRef),
            edge(f(2), StateRead),
            edge(p(1), FeatureRef),
        ]
    );
    assert_eq!(
        index.dependents([f(1)]).features,
        BTreeSet::from([feature(1), feature(3)])
    );
    assert!(index.upstream([f(3)]).parameters.contains(&parameter_id(2)));
}

#[test]
fn overrides_keep_their_source_even_when_the_base_reads_the_same_parameter() {
    let mut document = timeline();
    document
        .design
        .parameters
        .extend((3..=5).map(|key| length(key, neutral("1[mm]", &[], &[]), None)));
    with_base(&mut document);
    let overrides = &mut document.design.configurations[0].overrides;
    overrides.parameters.insert(
        parameter_id(2),
        length_override("$0", &[reference(1)], 10.0),
    );
    overrides.features.insert(
        feature(2),
        FeatureStateOverride {
            definition: Some(bound(2, 3).definition),
            ..FeatureStateOverride::new()
        },
    );
    document.design.arrangements.push(arrangement(
        1,
        BTreeMap::from([(parameter_id(2), length_override("$0", &[reference(4)], 1.0))]),
    ));
    document.design.scopes[0].occurrences.insert(
        id("occurrence", 1),
        OccurrenceDesign {
            parameters: BTreeMap::from([(
                parameter_id(2),
                length_override("$0", &[reference(5)], 1.0),
            )]),
            ..OccurrenceDesign::new()
        },
    );
    let index = document.design_dependencies().unwrap();
    assert_eq!(
        index.direct_edges(&p(2)),
        [
            edge(p(1), ExpressionRef),
            edge(p(1), OverrideRef),
            edge(p(4), OverrideRef),
            edge(p(5), OverrideRef),
        ]
    );
    assert_eq!(
        index.direct_edges(&f(2)),
        [edge(p(2), FeatureRef), edge(p(3), OverrideRef),]
    );
    assert_eq!(
        index.upstream([f(2)]).parameters,
        (1..=5).map(parameter_id).collect()
    );
    for seed in 1..=5 {
        assert_eq!(
            index.dependents([p(seed)]).features,
            BTreeSet::from([feature(2)])
        );
    }
}

#[test]
fn assigned_parameter_reads_its_program() {
    let mut document = timeline();
    let program = ParameterProgram::new(
        id("parameter-program", 1),
        definition(),
        ProgramBody::Neutral(vec![Statement::Assign {
            target: reference(2),
            value: Neutral(parse("$0 + @0", &[reference(1)], &[measure(after(1), 2.0)]).unwrap()),
        }]),
    );
    document.design.parameters[1].definition = ParameterDefinition::Assigned(program.id.clone());
    document.design.programs.push(program);
    let index = document.design_dependencies().unwrap();
    assert_eq!(
        index.direct_edges(&p(2)),
        [edge(f(1), StateRead), edge(p(1), ProgramRef),]
    );
    assert!(index.dependents([p(1)]).features.contains(&feature(2)));
    assert!(index.upstream([f(2)]).features.contains(&feature(1)));
}

#[test]
fn sketch_records_and_sheet_cells_contribute_reads_to_their_owners() {
    let mut document = timeline();
    document
        .design
        .parameters
        .push(length(3, neutral("1[mm]", &[], &[]), None));
    document.design.spreadsheets[0] = Spreadsheet::new(
        id("spreadsheet", 1),
        vec![SpreadsheetCell {
            address: CellAddress::new(1, 1).unwrap(),
            parameter: parameter_id(2),
        }],
        vec![],
        vec![],
        vec![],
        None,
    )
    .unwrap();
    document.design.features[1] = operation(2, FeatureOperation::Sketch(id("sketch", 1)));
    let options = |key| {
        NativeOptions::from([(
            crate::codec_name!("test:distance"),
            NativeOption::Length(Dimension::Parameter(parameter_id(key))),
        )])
    };
    document.design.sketches.push(Sketch {
        native_options: options(1),
        ..Sketch::new(
            id("sketch", 1),
            feature(2),
            SketchPlane::Block,
            SketchSolve::new(EvaluationStatus::Current),
        )
    });
    document.design.sketch_entities.push(SketchEntity {
        native_options: options(2),
        ..SketchEntity::new(
            id("sketch-entity", 1),
            id("sketch", 1),
            EntityDefinition::Free(PlanarCurve::Point(FinitePoint2::from_coordinates(
                real(0.0),
                real(0.0),
            ))),
        )
    });
    document.design.sketch_constraints.push(SketchConstraint {
        native_options: options(3),
        ..SketchConstraint::new(
            id("sketch-constraint", 1),
            id("sketch", 1),
            SketchRelation::Fixed {
                of: Operand::Entity(id("sketch-entity", 1)),
            },
        )
    });
    for target in [
        PickTarget::Sketch(id("sketch", 1)),
        PickTarget::SketchEntity(id("sketch-entity", 1)),
    ] {
        let pick = Picked::new(target);
        document.design.features[2] = operation(
            3,
            FeatureOperation::Native {
                kind: crate::codec_name!("test:op"),
                marker: None,
                geometry: None,
                native_options: NativeOptions::from([(
                    crate::codec_name!("test:profile"),
                    NativeOption::OrderedSelection(Selection::new(
                        Anchor::Pinned(Position::Start(container(1))),
                        Picks::Named(Members::new(vec![pick]).unwrap()),
                    )),
                )]),
                source_settings: NativeOptions::new(),
            },
        );
        let index = document.design_dependencies().unwrap();
        assert_eq!(index.direct_edges(&f(1)), [edge(p(2), FeatureRef)]);
        assert_eq!(
            index.direct_edges(&f(2)),
            (1..=3)
                .map(|key| edge(p(key), FeatureRef))
                .collect::<Vec<_>>()
        );
        assert_eq!(index.direct_edges(&f(3)), [edge(f(2), FeatureRef)]);
        assert_eq!(
            index.dependents([p(3)]).features,
            BTreeSet::from([feature(2), feature(3)])
        );
    }
}

fn delta(key: u32, of: Evaluated, base: StateBase) -> Evaluation {
    evaluation(
        key,
        of,
        None,
        Some(StateContent {
            base,
            delta: StateDelta::default(),
        }),
    )
}

#[test]
fn delta_bases_propagate_in_each_direction_without_changing_editor_staleness() {
    let mut document = grouped();
    document.design.evaluations.extend([
        delta(
            2,
            Evaluated::Tool(feature(3)),
            StateBase::Evaluation(id("evaluation", 4)),
        ),
        delta(
            4,
            Evaluated::State(after(3)),
            StateBase::Evaluation(id("evaluation", 5)),
        ),
        delta(6, Evaluated::Tool(feature(2)), StateBase::Empty),
        delta(7, Evaluated::State(after(2)), StateBase::Empty),
        delta(8, Evaluated::Tool(feature(1)), StateBase::Current(after(1))),
    ]);
    let mut wrong_scope = delta(9, Evaluated::Tool(feature(1)), StateBase::Current(after(2)));
    wrong_scope.scope = id("product-definition", 2);
    document.design.evaluations.push(wrong_scope);
    let index = document.design_dependencies().unwrap();
    let downstream = index.dependents([f(2)]);
    assert_eq!(downstream.features, BTreeSet::from([feature(2)]));
    assert_eq!(downstream.current_states, [(definition(), after(2))]);
    assert_eq!(
        downstream.evaluations,
        [2, 4, 5, 6, 7].map(|key| id("evaluation", key)).into()
    );
    let of = |key: u32| {
        let wanted: EvaluationId = id("evaluation", key);
        document
            .design
            .evaluations
            .iter()
            .find(|evaluation| evaluation.id == wanted)
            .map(|evaluation| evaluation.of.clone())
            .unwrap()
    };
    assert!(!index.invalidates(&downstream.features, &of(5)));
    assert!(index.invalidates(&downstream.features, &of(6)));
    assert!(index.invalidates(&downstream.features, &of(7)));
    let upstream = index.upstream([f(3)]);
    assert_eq!(upstream.features, BTreeSet::from([feature(3)]));
    assert_eq!(
        upstream.evaluations,
        [2, 4, 5].map(|key| id("evaluation", key)).into()
    );
    assert_eq!(
        upstream.current_states,
        [(definition(), after(2)), (definition(), after(3))]
    );
    document
        .set_feature_definition(&feature(2), unresolved(2).definition)
        .unwrap();
    assert_eq!(status(&document, 5), EvaluationStatus::Current);
    assert_eq!(status(&document, 7), EvaluationStatus::Stale);
}

#[test]
fn current_states_are_sorted_unique_and_local_to_the_readers_scope() {
    let mut document = grouped();
    let scope = &mut document.design.scopes[0];
    scope.current.reverse();
    scope.current.push(scope.current[0].clone());
    let mut other = scope.clone();
    other.definition = id("product-definition", 2);
    other.roots = vec![container(2)];
    other.current.truncate(1);
    other.current[0].at = after(4);
    document.design.scopes.push(other);
    document.design.containers.push(Container::Unstated {
        id: container(2),
        members: BTreeSet::from([member(4)]),
    });
    document.design.features.push(unresolved(4));
    document
        .design
        .parameters
        .push(measured(1, Anchor::Current));
    let index = document.design_dependencies().unwrap();
    let expected: Vec<_> = (1..=3).map(|key| (definition(), after(key))).collect();
    assert_eq!(index.upstream([p(1)]).current_states, expected);
    assert_eq!(
        index.dependents([f(3), f(2), f(1)]).current_states,
        expected
    );
    assert!(index.dependents([f(4)]).parameters.is_empty());
    assert_eq!(
        index.upstream([p(1)]).features,
        (1..=3).map(feature).collect()
    );
}

fn ordered(key: u32, members: Vec<Member>, rollback: Option<Rollback>) -> Container {
    Container::Ordered {
        id: container(key),
        name: None,
        kind: OrderedKind::Timeline,
        members,
        folders: Vec::new(),
        rollback,
        placement: None,
    }
}

#[test]
fn pinned_container_reads_reach_the_rollback_state_and_its_delta_base() {
    let pinned = Position::After(Member::Container(container(1)));
    let start = Position::Start(container(1));
    for (members, rollback, at) in [
        (
            vec![member(1)],
            Some(Rollback::Before(member(1))),
            start.clone(),
        ),
        (vec![], Some(Rollback::End), start),
        (vec![member(1)], None, pinned.clone()),
    ] {
        let mut document = timeline();
        let other = if members.is_empty() { 1 } else { 2 };
        document.design.containers = vec![
            ordered(1, members, rollback),
            ordered(2, (other..=3).map(member).collect(), Some(Rollback::End)),
        ];
        document.design.scopes[0].roots.push(container(2));
        document.design.scopes[0].current[0].at = at.clone();
        document
            .design
            .parameters
            .push(measured(3, Anchor::Pinned(pinned.clone())));
        document.design.evaluations.push(delta(
            4,
            Evaluated::State(at.clone()),
            StateBase::Evaluation(id("evaluation", 2)),
        ));
        let upstream = document.design_dependencies().unwrap().upstream([p(3)]);
        assert_eq!(upstream.current_states, [(definition(), at)]);
        assert_eq!(
            upstream.evaluations,
            BTreeSet::from([id("evaluation", 2), id("evaluation", 4)])
        );
    }
}

#[test]
fn named_outside_holds_references_and_the_states_of_other_scopes() {
    let mut document = timeline();
    document.design.features.push(unresolved(4));
    document
        .design
        .containers
        .push(ordered(2, vec![member(4)], None));
    let mut other = document.design.scopes[0].clone();
    other.definition = id("product-definition", 2);
    other.roots = vec![container(2)];
    other.current.clear();
    document.design.scopes.push(other);
    document.design.features[2].driven_by =
        Some(crate::design::feature::Driver::Feature(feature(2)));
    let mut outside = |at| {
        document.design.parameters[1] = length(
            2,
            neutral("$0 + @0", &[reference(1)], &[measure(at, 1.0)]),
            None,
        );
        document.design_dependencies().unwrap()
    };
    let none = BTreeSet::new();
    let index = outside(after(3));
    assert_eq!(
        index.named_outside(&[feature(3)], &none),
        DependencyImpact {
            features: BTreeSet::from([feature(2)]),
            parameters: BTreeSet::from([parameter_id(1), parameter_id(2)]),
            ..DependencyImpact::default()
        }
    );
    assert_eq!(
        index.named_outside(&[feature(3)], &BTreeSet::from([feature(2)])),
        DependencyImpact {
            features: BTreeSet::from([feature(2)]),
            ..DependencyImpact::default()
        }
    );
    assert_eq!(
        outside(after(4))
            .named_outside(&[feature(2)], &none)
            .features,
        BTreeSet::from([feature(4)])
    );
}

#[test]
fn nested_timelines_follow_scope_root_and_member_order_and_inherit_rollbacks() {
    let mut document = timeline();
    let nested = |key| Member::Container(container(key));
    document.design.features = (1..=10).rev().map(unresolved).collect();
    document.design.containers = vec![
        ordered(
            2,
            vec![member(3), member(2)],
            Some(Rollback::Before(member(2))),
        ),
        Container::Unordered {
            id: container(3),
            kind: UnorderedKind::Group,
            name: None,
            members: BTreeSet::from([member(5), member(4)]),
        },
        ordered(
            1,
            vec![member(1), nested(2), nested(3), member(6)],
            Some(Rollback::Before(nested(3))),
        ),
        ordered(
            4,
            vec![member(7), member(8)],
            Some(Rollback::Before(member(7))),
        ),
        ordered(5, vec![member(9)], None),
        Container::Unstated {
            id: container(6),
            members: BTreeSet::from([member(10)]),
        },
    ];
    document.design.scopes[0].roots = vec![container(1), container(5), container(4)];
    let mut other = document.design.scopes[0].clone();
    other.definition = id("product-definition", 2);
    other.roots = vec![container(6)];
    document.design.scopes.push(other.clone());
    let index = document.design_dependencies().unwrap();
    let entry = |key, parent, ordinal, rolled_back| HistoryEntry {
        container: container(parent),
        ordinal,
        feature: feature(key),
        rolled_back,
    };
    let expected = vec![
        entry(1, 1, 0, false),
        entry(3, 2, 0, false),
        entry(2, 2, 1, true),
        entry(4, 3, 0, true),
        entry(5, 3, 1, true),
        entry(6, 1, 3, true),
        entry(9, 5, 0, false),
        entry(7, 4, 0, true),
        entry(8, 4, 1, true),
    ];
    assert_eq!(index.scope_timeline(&definition()), expected);
    assert_eq!(
        index.scope_timeline(&other.definition),
        [entry(10, 6, 0, false)]
    );
    for key in [1, 5, 9] {
        assert_eq!(index.scope_of(&feature(key)), Some(&definition()));
    }
    assert_eq!(index.scope_of(&feature(10)), Some(&other.definition));
    assert_eq!(index.scope_of(&feature(11)), None);
    assert!(index
        .scope_timeline(&id("product-definition", 3))
        .is_empty());
}

#[test]
fn input_and_pinned_reads_at_the_start_of_a_nested_container_include_earlier_outer_features() {
    let mut document = timeline();
    let start = Position::Start(container(2));
    document.design.containers = vec![
        ordered(
            1,
            vec![member(1), Member::Container(container(2)), member(3)],
            Some(Rollback::End),
        ),
        ordered(2, vec![member(2)], None),
    ];
    document.design.parameters.extend([
        DesignParameter {
            owner: Some(ParameterOwner::Feature(feature(2))),
            ..measured(3, Anchor::Input)
        },
        measured(4, Anchor::Pinned(start.clone())),
        measured(
            5,
            Anchor::Pinned(Position::After(Member::Container(container(2)))),
        ),
    ]);
    document
        .design
        .evaluations
        .push(evaluation(4, Evaluated::State(start), None, None));
    let index = document.design_dependencies().unwrap();
    for key in 3..=4 {
        assert_eq!(index.direct_edges(&p(key)), [edge(f(1), StateRead)]);
        assert_eq!(
            index.upstream([p(key)]).evaluations,
            BTreeSet::from([id("evaluation", 4)])
        );
    }
    assert_eq!(
        index.direct_edges(&p(5)),
        [edge(f(1), StateRead), edge(f(2), StateRead)]
    );
    assert_eq!(
        index.dependents([f(1)]).parameters,
        (3..=5).map(parameter_id).collect()
    );
    assert_eq!(
        index.dependents([f(2)]).parameters,
        BTreeSet::from([parameter_id(5)])
    );
}

#[test]
fn flat_rollback_keeps_input_dependencies_in_direct_edges_and_dependents() {
    let mut document = timeline();
    document.design.containers = vec![ordered(
        1,
        vec![member(1), member(2), member(3)],
        Some(Rollback::Before(member(2))),
    )];
    document.design.parameters.push(DesignParameter {
        owner: Some(ParameterOwner::Feature(feature(3))),
        ..measured(9, Anchor::Input)
    });
    let index = document.design_dependencies().unwrap();
    assert!(
        index.direct_edges(&p(9)).contains(&edge(f(2), StateRead)),
        "Input(f3) must keep dependency on f2 behind root rollback bar"
    );
    assert!(
        index
            .dependents([f(2)])
            .parameters
            .contains(&parameter_id(9)),
        "dependents(f2) must agree with direct_edges for Input(f3)"
    );
    let history = crate::queries::history::History::new(&document.design);
    assert_eq!(
        history.features_from(&member(1)),
        vec![feature(1), feature(2), feature(3)],
        "features_from must walk past rollback bars"
    );
    // An evaluation of After(f3) behind the rollback bar must go stale when f3 changes.
    assert!(
        index.invalidates(&BTreeSet::from([feature(3)]), &Evaluated::State(after(3))),
        "editing f3 behind the rollback bar must invalidate State(After(f3))"
    );
}

#[test]
fn empty_design_and_unknown_seeds_preserve_only_the_seeds() {
    let index = CadIr::empty().design_dependencies().unwrap();
    assert_eq!(index.dependents([]), DependencyImpact::default());
    assert_eq!(index.upstream([]), DependencyImpact::default());
    assert!(index.scope_timeline(&definition()).is_empty());
    assert!(index.direct_edges(&f(1)).is_empty());
    let expected = DependencyImpact {
        features: BTreeSet::from([feature(1)]),
        parameters: BTreeSet::from([parameter_id(1)]),
        ..DependencyImpact::default()
    };
    assert_eq!(index.dependents([f(1), p(1)]), expected);
    assert_eq!(index.upstream([p(1), f(1)]), expected);
}

#[test]
fn reference_state_and_delta_cycles_terminate() {
    let mut document = timeline();
    document.design.parameters[0] = length(
        1,
        neutral("$0 + @0", &[reference(2)], &[measure(after(2), 1.0)]),
        None,
    );
    document.design.evaluations = vec![
        delta(
            1,
            Evaluated::State(after(2)),
            StateBase::Evaluation(id("evaluation", 2)),
        ),
        delta(
            2,
            Evaluated::Tool(feature(3)),
            StateBase::Evaluation(id("evaluation", 1)),
        ),
    ];
    let index = document.design_dependencies().unwrap();
    let expected = DependencyImpact {
        features: BTreeSet::from([feature(1), feature(2)]),
        parameters: BTreeSet::from([parameter_id(1), parameter_id(2)]),
        evaluations: BTreeSet::from([id("evaluation", 1), id("evaluation", 2)]),
        ..DependencyImpact::new()
    };
    assert_eq!(index.upstream([p(1)]), expected);
    assert_eq!(
        index.dependents([f(1)]),
        DependencyImpact {
            current_states: vec![(definition(), after(3))],
            ..expected
        }
    );
}

#[test]
fn the_first_of_two_evaluations_of_one_id_states_what_it_reads() {
    let mut document = timeline();
    document.design.evaluations = vec![
        delta(1, Evaluated::State(after(2)), StateBase::Empty),
        delta(1, Evaluated::Tool(feature(3)), StateBase::Empty),
    ];
    let index = document.design_dependencies().unwrap();
    assert!(index.dependents([f(3)]).evaluations.is_empty());
    assert_eq!(
        index.dependents([f(2)]).evaluations,
        BTreeSet::from([id("evaluation", 1)])
    );
}

#[test]
fn a_removal_refuses_two_current_states_at_one_position() {
    let mut document = grouped();
    let scope = &mut document.design.scopes[0];
    scope.current.push(scope.current[2].clone());
    assert!(matches!(
        document.remove_member(&member(3)),
        Err(EditError::Malformed(_))
    ));
}
