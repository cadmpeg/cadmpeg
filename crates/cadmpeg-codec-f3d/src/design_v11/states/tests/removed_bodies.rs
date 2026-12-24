// SPDX-License-Identifier: Apache-2.0
//! The states after body removals that store no state id.

use super::*;

/// The outcome of the timeline `names` over the history `BREP.x` with the
/// stored states 1, 2 and 3, whose current state holds the body `kept`. The
/// item at each position of `removers` removes the body of its key, which is
/// `10` plus the position, and each state holds the bodies of its keys.
fn run_removing(names: &[&str], kinds: Vec<Kind>, removers: &[usize]) -> Outcome {
    let last = names[names.len() - 1];
    let design = design(names, last, vec![body("kept", None)]);
    let key = |position: usize| u64::try_from(position).expect("a key") + 10;
    let name = |key: u64| format!("removed{key}");
    let consumed = Consumed {
        placed: removers
            .iter()
            .map(|&position| (key(position), Some(position)))
            .collect(),
        owners: removers
            .iter()
            .map(|&position| {
                let owner = design.scope.definition.clone();
                (key(position), (owner, Rule::Container))
            })
            .collect(),
        ..Consumed::default()
    };
    let mut states = Vec::new();
    for state in (1..=3).rev() {
        for first in (0..=removers.len()).rev() {
            let keys = removers[first..]
                .iter()
                .map(|&position| key(position))
                .collect::<Vec<_>>();
            let mut bodies = vec![body("kept", None)];
            bodies.extend(keys.iter().map(|key| body(&name(*key), None)));
            states.push((
                want(state, &keys),
                Ok(records(Topology {
                    bodies,
                    ..Topology::default()
                })),
            ));
        }
    }
    let head = Topology {
        bodies: vec![body("kept", None)],
        ..Topology::default()
    };
    let mut stored = read(3, head, states);
    stored.read.head_consumed = removers
        .iter()
        .map(|&position| (key(position), body(&name(key(position)), None).id))
        .collect();
    run(
        &design,
        kinds,
        &[Stored {
            name: "BREP.x",
            states: &[1, 2, 3],
        }],
        &[Ok(stored)],
        &[consumed],
        &no_fidelity(),
    )
}

/// The bodies that the evaluation `evaluation` adds to its base.
fn added(evaluation: &Evaluation) -> Vec<&str> {
    let (_, delta) = content(evaluation);
    assert!(delta.removed.is_empty(), "{:#?}", delta.removed);
    delta
        .records
        .bodies
        .iter()
        .map(|body| body.id.as_str())
        .collect()
}

#[test]
fn each_body_removal_between_items_whose_states_meet_holds_the_state_without_its_body() {
    let outcome = run_removing(
        &["a", "remove1", "remove2", "c", "d"],
        vec![
            bound(0, 1, None),
            Kind::NoState,
            Kind::NoState,
            bound(0, 2, Some(1)),
            bound(0, 3, Some(2)),
        ],
        &[1, 2],
    );
    let [c, second, first, a] = evaluations_after(&outcome, ["c", "remove2", "remove1", "a"]);
    assert!(added(c).is_empty());
    assert!(added(second).is_empty());
    assert_eq!(added(first), ["f3d:brep:entity#removed12"]);
    assert_eq!(added(a), ["f3d:brep:entity#removed11"]);
    assert_eq!(first.native_ref, None);
    assert!(outcome.losses.is_empty(), "{:#?}", outcome.losses);
}

/// The one loss of `outcome` that names the state after `item` as unread.
#[track_caller]
fn assert_unread(outcome: &Outcome, item: &str) {
    assert!(outcome
        .evaluations
        .iter()
        .all(|evaluation| evaluation.of != after(item)));
    let named = outcome
        .losses
        .iter()
        .filter(|loss| {
            loss.code == F3dLossCode::HistoryStateUnread.kind()
                && loss.message.contains(feature_id(item).as_str())
        })
        .count();
    assert_eq!(named, 1, "{:#?}", outcome.losses);
}

#[test]
fn a_body_removal_beside_a_state_that_no_item_stores_stays_unread() {
    let outcome = run_removing(
        &["a", "remove1", "remove2", "c"],
        vec![
            bound(0, 1, None),
            Kind::NoState,
            Kind::NoState,
            bound(0, 3, Some(2)),
        ],
        &[1, 2],
    );
    assert_unread(&outcome, "remove1");
    assert_unread(&outcome, "remove2");
}

#[test]
fn a_body_removal_whose_body_no_history_gives_up_stays_unread() {
    let outcome = run_removing(
        &["a", "remove1", "c", "d"],
        vec![
            bound(0, 1, None),
            Kind::NoState,
            bound(0, 2, Some(1)),
            bound(0, 3, Some(2)),
        ],
        &[],
    );
    assert_unread(&outcome, "remove1");
}

#[test]
fn a_body_removal_is_marked_only_where_each_body_that_it_selects_leaves_the_states() {
    let design = design(&["a", "remove", "c"], "c", Vec::new());
    let stored = [Stored {
        name: "BREP.x",
        states: &[1, 2],
    }];
    let consumed = [Consumed {
        placed: BTreeMap::from([(10, Some(1)), (11, Some(2)), (12, None)]),
        ..Consumed::default()
    }];
    for (selected, marked) in [
        (Some(1), true),
        (Some(2), false),
        (Some(0), false),
        (None, false),
    ] {
        let kinds = vec![bound(0, 1, None), Kind::NoState, bound(0, 2, Some(1))];
        let (mut entries, _) = walk(&design, kinds, &stored);
        mark_removals(&mut entries, &[Some(2)], &consumed, |_| selected);
        assert_eq!(entries[1].moves == Moves::Removes, marked, "{selected:?}");
    }
}
