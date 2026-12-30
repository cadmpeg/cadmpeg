// SPDX-License-Identifier: Apache-2.0
use std::collections::BTreeSet;

use super::{TimelineProblem, Timelines};
use crate::design::container::{Container, OrderedKind, Rollback, UnorderedKind};
use crate::design::ids::{ContainerId, FeatureId};
use crate::design::refs::Member;
use crate::design::scope::DesignScope;
use crate::document::Design;
use crate::ids::ProductDefinitionId;

fn container(name: &str) -> ContainerId {
    ContainerId::mint(format!("test:model:container#{name}")).unwrap()
}

fn feature(name: &str) -> FeatureId {
    FeatureId::mint(format!("test:model:feature#{name}")).unwrap()
}

fn member(name: &str) -> Member {
    Member::Feature(feature(name))
}

fn nested(name: &str) -> Member {
    Member::Container(container(name))
}

fn ordered(name: &str, members: Vec<Member>, rollback: Option<Rollback>) -> Container {
    Container::Ordered {
        id: container(name),
        name: None,
        kind: OrderedKind::Timeline,
        members,
        folders: Vec::new(),
        rollback,
        placement: None,
    }
}

fn group(name: &str, members: impl IntoIterator<Item = Member>) -> Container {
    Container::Unordered {
        id: container(name),
        name: None,
        kind: UnorderedKind::Group,
        members: BTreeSet::from_iter(members),
    }
}

fn design(containers: Vec<Container>, roots: &[&str]) -> Design {
    let mut scope =
        DesignScope::new(ProductDefinitionId::mint("test:model:product-definition#1").unwrap());
    scope.roots = roots.iter().map(|root| container(root)).collect();
    Design {
        scopes: vec![scope],
        containers,
        ..Design::default()
    }
}

#[test]
fn a_timeline_lists_nested_members_at_the_place_of_their_container() {
    let design = design(
        vec![
            ordered(
                "body",
                vec![member("c"), member("d")],
                Some(Rollback::Before(member("d"))),
            ),
            ordered(
                "timeline",
                vec![member("b"), nested("body"), member("e"), nested("group")],
                Some(Rollback::Before(nested("group"))),
            ),
            group("first", [member("a")]),
            group("group", [member("f")]),
        ],
        &["first", "timeline"],
    );
    let timeline = Timelines::new(&design).of(&design.scopes[0]);
    let listed: Vec<_> = timeline
        .features
        .iter()
        .map(|entry| (entry.feature.clone(), entry.ordinal, entry.rolled_back))
        .collect();
    assert_eq!(
        listed,
        [
            (feature("a"), 0, false),
            (feature("b"), 0, false),
            (feature("c"), 0, false),
            (feature("d"), 1, true),
            (feature("e"), 2, false),
            (feature("f"), 0, true),
        ]
    );
    let around: Vec<_> = timeline
        .around(&timeline.features[2])
        .map(|(container, index)| (container.id().clone(), index))
        .collect();
    assert_eq!(around, [(container("body"), 0), (container("timeline"), 1)]);
    let under = |name| {
        let held = timeline.under(&container(name)).iter();
        held.map(|entry| entry.feature.clone()).collect::<Vec<_>>()
    };
    assert_eq!(under("body"), [feature("c"), feature("d")]);
    assert_eq!(under("timeline"), ["b", "c", "d", "e", "f"].map(feature));
    assert!(under("elsewhere").is_empty());
    assert!(timeline.problems.is_empty());
}

#[test]
fn a_timeline_holds_a_member_once_and_ends_at_a_cycle() {
    let design = design(
        vec![
            ordered(
                "one",
                vec![member("a"), nested("two"), nested("none")],
                None,
            ),
            ordered("two", vec![nested("one"), member("a"), member("b")], None),
        ],
        &["one"],
    );
    let timeline = Timelines::new(&design).of(&design.scopes[0]);
    let listed: Vec<_> = timeline
        .features
        .iter()
        .map(|entry| (entry.feature.clone(), entry.ordinal, entry.rolled_back))
        .collect();
    assert_eq!(listed, [(feature("a"), 0, false), (feature("b"), 2, false)]);
    assert_eq!(
        timeline.problems,
        [
            TimelineProblem::RepeatedContainer(&container("one")),
            TimelineProblem::RepeatedFeature(&feature("a")),
            TimelineProblem::MissingContainer(&container("none")),
        ]
    );
}

#[test]
fn a_timeline_keeps_the_first_container_of_a_repeated_id() {
    let design = design(
        vec![
            ordered("dup", vec![member("first")], None),
            ordered(
                "dup",
                vec![member("second")],
                Some(Rollback::Before(member("second"))),
            ),
        ],
        &["dup"],
    );
    let timeline = Timelines::new(&design).of(&design.scopes[0]);
    let listed: Vec<_> = timeline
        .features
        .iter()
        .map(|entry| (entry.feature.clone(), entry.rolled_back))
        .collect();
    assert_eq!(listed, [(feature("first"), false)]);
}

#[test]
fn history_and_normalize_states_keep_first_container_of_repeated_id() {
    let design = design(
        vec![
            ordered("dup", vec![member("first")], None),
            ordered(
                "dup",
                vec![member("second")],
                Some(Rollback::Before(member("second"))),
            ),
        ],
        &["dup"],
    );
    let history = crate::queries::history::History::new(&design);
    let listed = history.members(container("dup").as_str());
    assert_eq!(
        listed.map(|(_, members)| members.to_vec()),
        Some(vec![member("first")])
    );
    let states = crate::normalize::states::States::new(&design);
    let original = crate::design::refs::Position::After(Member::Container(container("dup")));
    let mut state_ref =
        crate::design::refs::StateRef::new(crate::design::refs::Evaluated::State(original.clone()));
    states.state_ref(&mut state_ref);
    assert_eq!(
        state_ref.of,
        crate::design::refs::Evaluated::State(original)
    );
}
