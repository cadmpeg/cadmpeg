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
        nodes: removers
            .iter()
            .map(|&position| (position, key(position), key(position)))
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
        nodes: BTreeSet::from([(1, 10, 20), (1, 11, 21), (2, 11, 21)]),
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
        mark_removals(
            &mut entries,
            &[Some(2)],
            &[],
            &consumed,
            |_| selected,
            never_kept,
        )
        .expect("no ceiling");
        assert_eq!(entries[1].moves == Moves::Removes, marked, "{selected:?}");
    }
}

/// The consumed bodies of one history: the body of the key `10` plus the
/// position leaves the states at the item at each of `positions`.
fn leaving_at(positions: &[usize]) -> Consumed {
    let bodies = positions
        .iter()
        .map(|&position| (position, u64::try_from(position).expect("a key") + 10));
    Consumed {
        placed: bodies
            .clone()
            .map(|(position, key)| (key, Some(position)))
            .collect(),
        nodes: bodies.map(|(position, key)| (position, key, key)).collect(),
        ..Consumed::default()
    }
}

#[test]
fn a_body_in_two_histories_counts_as_one_selected_body() {
    let design = design(&["a", "b", "remove", "c", "d"], "d", Vec::new());
    let stored = [
        Stored {
            name: "BREP.x",
            states: &[1, 2],
        },
        Stored {
            name: "BREP.y",
            states: &[1, 2],
        },
    ];
    let consumed = [10, 11].map(|key| Consumed {
        placed: BTreeMap::from([(key, Some(2))]),
        nodes: BTreeSet::from([(2, key, 20)]),
        ..Consumed::default()
    });
    for (selected, marked) in [(1, true), (2, false)] {
        let kinds = vec![
            bound(0, 1, None),
            bound(1, 1, None),
            Kind::NoState,
            bound(0, 2, Some(1)),
            bound(1, 2, Some(1)),
        ];
        let (mut entries, _) = walk(&design, kinds, &stored);
        mark_removals(
            &mut entries,
            &[Some(2), Some(2)],
            &[],
            &consumed,
            |_| Some(selected),
            never_kept,
        )
        .expect("no ceiling");
        assert_eq!(entries[2].moves == Moves::Removes, marked, "{selected}");
    }
}

/// The positions of the body removals of `names` that keep the states of a
/// history with the states 1 to 5, where the item at each of `removers`
/// removes a body of that history. The item at position `n` deletes bodies of
/// the history `deleted[n]`, and `others` holds the positions of the members
/// with no entry.
fn removals_before_the_first_item(
    names: &[&str],
    kinds: Vec<Kind>,
    removers: &[usize],
    deleted: &[Option<usize>],
    others: &[usize],
) -> Vec<usize> {
    let design = design(names, names[names.len() - 1], Vec::new());
    let stored = [
        Stored {
            name: "BREP.x",
            states: &[1, 2, 3, 4, 5],
        },
        Stored {
            name: "BREP.y",
            states: &[1],
        },
    ];
    let (mut entries, _) = walk_deleting(&design, kinds, deleted, &stored);
    mark_removals(
        &mut entries,
        &[Some(5), Some(1)],
        others,
        &[leaving_at(removers), Consumed::default()],
        |_| Some(1),
        never_kept,
    )
    .expect("no ceiling");
    entries
        .iter()
        .filter(|entry| entry.moves == Moves::Removes)
        .map(|entry| entry.position)
        .collect()
}

#[test]
fn a_body_removal_before_the_first_item_of_a_history_needs_each_state_before_that_item_to_be_read()
{
    let names = ["first", "remove1", "remove2", "c", "d"];
    let kinds = |first: Kind| {
        vec![
            first,
            Kind::NoState,
            Kind::NoState,
            bound(0, 4, Some(3)),
            bound(0, 5, Some(4)),
        ]
    };
    let ambiguous = |stored: Vec<usize>| Kind::Ambiguous {
        state: 9,
        stored,
        previous: None,
        contested: None,
    };
    let run = |first: Kind, deleted: &[Option<usize>], others: &[usize]| {
        removals_before_the_first_item(&names, kinds(first), &[1, 2], deleted, others)
    };
    let none = Vec::<usize>::new();
    assert_eq!(run(Kind::Tailless, &[], &[]), none);
    assert_eq!(run(Kind::Unresolved("unread".to_owned()), &[], &[]), none);
    assert_eq!(run(ambiguous(vec![0]), &[], &[]), none);
    assert_eq!(run(Kind::NoState, &[], &[0]), none);
    // The second removal can hold a state that the first one precedes.
    assert_eq!(run(Kind::NoState, &[], &[]), [2]);
    assert_eq!(run(ambiguous(vec![1]), &[], &[]), [2]);
    // A removal of bodies of another history holds no state of this one.
    assert_eq!(run(Kind::NoState, &[None, None, Some(1)], &[]), [1, 2]);
    // The state of an earlier item of the history settles both.
    assert_eq!(run(bound(0, 3, None), &[], &[0]), [1, 2]);
}

/// A history of a removal whose later states are not compared: the stored
/// state ids settle the place of the removal, or leave it open.
fn never_kept(history: usize, state: i64) -> Result<bool, cadmpeg_core::CodecError> {
    panic!("the states after state {state} of history {history} are compared");
}

/// The states of the history `BREP.x`, which stores `states`, at each of the
/// body removals `remove1` and `remove2` after its last item, whose state is
/// 1, and the state from which each comparison starts. A comparison gives
/// `kept`.
fn after_the_last_item(states: &'static [i64], kept: bool) -> (Vec<Option<i64>>, Vec<i64>) {
    let design = design(&["a", "remove1", "remove2", "place1"], "place1", Vec::new());
    let stored = [Stored {
        name: "BREP.x",
        states,
    }];
    let kinds = vec![
        bound(0, 1, None),
        Kind::NoState,
        Kind::NoState,
        Kind::NoState,
    ];
    let (mut entries, _) = walk(&design, kinds, &stored);
    let compared = std::cell::RefCell::new(Vec::new());
    mark_removals(
        &mut entries,
        &heads(&histories(&stored)),
        &[],
        &[leaving_at(&[1, 2])],
        |_| Some(1),
        |history, state| {
            assert_eq!(history, 0);
            compared.borrow_mut().push(state);
            Ok(kept)
        },
    )
    .expect("no ceiling");
    let plan = plan_of(&entries, &stored);
    let targets = [1, 2]
        .into_iter()
        .filter_map(|entry| plan.planned.iter().find(|planned| planned.entry == entry))
        .map(|planned| planned.targets[0])
        .collect();
    (targets, compared.into_inner())
}

#[test]
fn a_body_removal_after_the_last_item_of_a_history_holds_its_head() {
    let state = vec![Some(1), Some(1)];
    assert_eq!(after_the_last_item(&[1], false), (state, Vec::new()));
}

#[test]
fn a_body_removal_below_the_head_has_a_state_only_where_the_later_states_keep_its_records() {
    let state = vec![Some(1), Some(1)];
    assert_eq!(after_the_last_item(&[1, 2, 3], true), (state, vec![1]));
    assert_eq!(
        after_the_last_item(&[1, 2, 3], false),
        (Vec::new(), vec![1])
    );
}

#[test]
fn a_comparison_that_fails_ends_the_walk() {
    let design = design(&["a", "remove", "place1"], "place1", Vec::new());
    let stored = [Stored {
        name: "BREP.x",
        states: &[1, 2],
    }];
    let kinds = vec![bound(0, 1, None), Kind::NoState, Kind::NoState];
    let (mut entries, _) = walk(&design, kinds, &stored);
    let marked = mark_removals(
        &mut entries,
        &[Some(2)],
        &[],
        &[leaving_at(&[1])],
        |_| Some(1),
        |_, _| Err(cadmpeg_core::CodecError::malformed("unread")),
    );
    assert!(marked.is_err());
    assert_eq!(entries[1].moves, Moves::No);
}

/// The plan of a removal of a body of the history `BREP.x`, whose stored
/// states meet, between the items `b` and `c` of the history `BREP.y`: `b`
/// stores the state `earlier`, and `c` the state 4 and the preceding state
/// `previous`.
fn plan_beside_another_history(earlier: i64, previous: i64) -> Plan {
    let design = design(&["a", "b", "remove", "c", "d"], "d", Vec::new());
    let stored = [
        Stored {
            name: "BREP.x",
            states: &[1, 2],
        },
        Stored {
            name: "BREP.y",
            states: &[1, 2, 3, 4],
        },
    ];
    let kinds = vec![
        bound(0, 1, None),
        bound(1, earlier, None),
        Kind::NoState,
        bound(1, 4, Some(previous)),
        bound(0, 2, Some(1)),
    ];
    let (mut entries, _) = walk(&design, kinds, &stored);
    let consumed = [leaving_at(&[2]), Consumed::default()];
    mark_removals(
        &mut entries,
        &[Some(2), Some(4)],
        &[],
        &consumed,
        |_| Some(1),
        never_kept,
    )
    .expect("no ceiling");
    assert_eq!(entries[2].moves, Moves::Removes);
    plan_of(&entries, &stored)
}

#[test]
fn a_gap_in_another_history_at_a_body_removal_names_the_removal() {
    let plan = plan_beside_another_history(1, 3);
    let removal = plan
        .planned
        .iter()
        .find(|planned| planned.entry == 2)
        .expect("a planned removal");
    assert_eq!(removal.targets, [Some(1), Some(3)]);
    assert_eq!(plan.stop, None);
    let [gap] = plan.gaps.as_slice() else {
        panic!("one gap: {:#?}", plan.gaps);
    };
    assert_eq!(gap.features, [feature_id("remove")]);
}

#[test]
fn a_contradicted_history_at_a_body_removal_leaves_its_state_unstated() {
    let plan = plan_beside_another_history(3, 2);
    assert!(plan.planned.iter().all(|planned| planned.entry != 2));
    let stop = plan.stop.expect("a stopped history");
    assert!(stop.features.contains(&feature_id("remove")), "{stop:#?}");
}

#[test]
fn a_suppressed_body_removal_has_no_state_of_its_own() {
    let design = design(&["a", "remove", "c"], "c", Vec::new());
    let stored = [Stored {
        name: "BREP.x",
        states: &[1, 2],
    }];
    let kinds = vec![bound(0, 1, None), Kind::NoState, bound(0, 2, Some(1))];
    let (mut entries, _) = walk(&design, kinds, &stored);
    entries[1].stateless = true;
    mark_removals(
        &mut entries,
        &[Some(2)],
        &[],
        &[leaving_at(&[1])],
        |_| Some(1),
        never_kept,
    )
    .expect("no ceiling");
    assert_eq!(entries[1].moves, Moves::No);
    let plan = plan_of(&entries, &stored);
    assert_eq!(
        plan.planned,
        [Planned {
            entry: 0,
            targets: vec![Some(1)],
        }]
    );
    assert!(unstated(&design.scope.definition, &entries, &plan.planned).is_none());
}
