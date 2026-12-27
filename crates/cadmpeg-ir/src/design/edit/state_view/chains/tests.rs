// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeSet;
use std::fmt::Debug;

use cadmpeg_core::decode::ResourceLimits;

use super::{StateBodies, StateChains, MAX_HELD_STATES};
use crate::design::edit::state_view::StateResolutionError;
use crate::design::evaluation::{
    Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use crate::design::refs::{Evaluated, Position, RecordRef};
use crate::ids::{BodyId, ProductDefinitionId};
use crate::topology::{Body, BodyKind};

fn id<T>(kind: &str, key: usize) -> T
where
    T: TryFrom<String>,
    T::Error: Debug,
{
    T::try_from(format!("test:chains:{kind}#{key}")).unwrap()
}

fn state(key: usize, base: StateBase) -> Evaluation {
    let mut delta = StateDelta::default();
    delta.records.bodies.push(Body {
        unstated: None,
        id: id("body", key),
        kind: BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: None,
    });
    if let Some(before) = key.checked_sub(1) {
        delta.removed.push(RecordRef::Body(id("body", before)));
    }
    Evaluation {
        id: id("evaluation", key),
        scope: id("definition", 0),
        configuration: None,
        of: Evaluated::State(Position::Start(id("container", key + 1))),
        status: EvaluationStatus::Current,
        content: Some(StateContent { base, delta }),
        native_ref: None,
    }
}

fn chain(len: usize) -> (ProductDefinitionId, Position, [BodyId; 1], Vec<Evaluation>) {
    let at = Position::Start(id("container", 0));
    let evaluations = (0..len)
        .map(|key| {
            state(
                key,
                match key.checked_sub(1) {
                    Some(base) => StateBase::Evaluation(id("evaluation", base)),
                    None => StateBase::Current(at.clone()),
                },
            )
        })
        .collect();
    (id("definition", 0), at, [id("body", 1000)], evaluations)
}

#[test]
fn state_bodies_follow_the_chain_in_both_directions() {
    let len = MAX_HELD_STATES + 6;
    let (scope, at, current, evaluations) = chain(len);
    let limits = ResourceLimits::default();
    let expected = |key: usize| {
        BTreeSet::from([
            id::<BodyId>("body", key).as_str().to_owned(),
            current[0].as_str().to_owned(),
        ])
    };
    let new = || StateBodies::new(&evaluations, [(&scope, &at, &current)]);
    let held = |bodies: &mut StateBodies<'_>, key: usize| {
        bodies
            .at(key, &limits)
            .unwrap()
            .iter()
            .map(|body| (*body).to_owned())
            .collect::<BTreeSet<_>>()
    };
    let mut bodies = new();
    for key in 0..len {
        assert_eq!(held(&mut bodies, key), expected(key));
    }
    assert_eq!(held(&mut bodies, 0), expected(0));
    let mut bodies = new();
    for key in (0..len).rev() {
        assert_eq!(held(&mut bodies, key), expected(key));
    }
}

#[test]
fn a_chain_gives_its_root_and_its_deltas_in_order() {
    let (scope, at, _, evaluations) = chain(3);
    let mut chains = StateChains::new(&evaluations, [(&scope, &at, 'c')]);
    let limits = ResourceLimits::default();
    let found = chains.chain(2, &limits).unwrap();
    assert_eq!(found.root, Some('c'));
    let added = found
        .deltas()
        .map(|delta| delta.records.bodies[0].id.clone())
        .collect::<Vec<_>>();
    assert_eq!(added, [id("body", 0), id("body", 1), id("body", 2)]);

    let other = Position::Start(id("container", 99));
    let mut elsewhere = StateChains::new(&evaluations, [(&scope, &other, 'c')]);
    assert!(matches!(
        elsewhere.chain(2, &limits),
        Err(StateResolutionError::MissingCurrentState { .. })
    ));
}

#[test]
fn a_state_that_leads_to_a_cycle_counts_the_cycle_in_its_depth() {
    let link = |base: usize| StateBase::Evaluation(id("evaluation", base));
    let evaluations = [state(0, link(1)), state(1, link(0)), state(2, link(1))];
    let mut chains = StateChains::<()>::new(&evaluations, []);
    let mut limits = ResourceLimits::default();
    let mut cycle = |index: usize, limit: u64| {
        limits.max_state_chain_depth = limit;
        chains.chain(index, &limits).unwrap_err()
    };
    assert_eq!(
        cycle(2, 3),
        StateResolutionError::Cycle(id("evaluation", 1))
    );
    assert_eq!(
        cycle(2, 2),
        StateResolutionError::ChainDepthExceeded { limit: 2 }
    );
    assert_eq!(
        cycle(0, 2),
        StateResolutionError::Cycle(id("evaluation", 0))
    );
}

#[test]
fn bottom_up_orders_bases_first_uses_first_id_wins_and_caps_depth() {
    let dup = id::<crate::design::ids::EvaluationId>("evaluation", 10);
    let mut first = state(10, StateBase::Empty);
    first.id = dup.clone();
    let mut second = state(11, StateBase::Empty);
    second.id = dup.clone();
    let child = state(12, StateBase::Evaluation(dup));
    let cyc_a = state(20, StateBase::Evaluation(id("evaluation", 21)));
    let cyc_b = state(21, StateBase::Evaluation(id("evaluation", 20)));
    let evaluations = [first, second, child, cyc_a, cyc_b];

    let mut chains = StateChains::<()>::new(&evaluations, []);
    let limits = ResourceLimits::default();
    let order = chains.bottom_up([2, 3, 4], &limits);
    assert_eq!(order, [(0, None, None), (2, Some(0), None)]);

    let tight = ResourceLimits {
        max_state_chain_depth: 1,
        ..ResourceLimits::default()
    };
    let mut chains = StateChains::<()>::new(&evaluations, []);
    assert!(chains.bottom_up([2], &tight).is_empty());
}
