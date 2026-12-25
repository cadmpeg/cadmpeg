//! The items whose linked scopes store history states.

use std::collections::HashMap;

use super::super::{linking_items, part_items};
use super::*;

const STORED: [Stored; 2] = [
    Stored {
        name: "BREP.x",
        states: &[1, 2, 3, 4],
    },
    Stored {
        name: "BREP.y",
        states: &[7, 8],
    },
];

/// The entries of the timeline `a`, `b`, `c`, whose item `b` has the state
/// `own` and the linked scopes `scopes`.
fn entries(design: &Design, own: Kind, scopes: Vec<(u64, Kind)>) -> Vec<Entry<'_>> {
    let (entries, _) = walk(
        design,
        vec![bound(0, 1, None), own, bound(0, 4, Some(3))],
        &STORED,
    );
    let [a, b, c] = <[_; 3]>::try_from(entries).expect("three items");
    [a].into_iter().chain(parts(b, scopes)).chain([c]).collect()
}

fn scopes() -> Vec<(u64, Kind)> {
    vec![
        (102, bound(1, 8, Some(7))),
        (101, bound(0, 3, Some(2))),
        (100, bound(0, 2, Some(1))),
    ]
}

#[test]
fn an_item_without_a_state_stands_after_the_states_of_its_linked_scopes() {
    let design = design(&["a", "b", "c"], "c", Vec::new());
    let entries = entries(&design, Kind::NoState, scopes());
    assert_eq!(
        entries[1..5]
            .iter()
            .map(|entry| (
                entry.record,
                entry.state_of == StateOf::Scope,
                entry.kind.clone()
            ))
            .collect::<Vec<_>>(),
        [
            (100, true, bound(0, 2, Some(1))),
            (101, true, bound(0, 3, Some(2))),
            (102, true, bound(1, 8, Some(7))),
            (11, false, bound(1, 8, Some(8))),
        ]
    );
    let Plan {
        planned,
        gaps,
        stop,
    } = plan_of(&entries, &STORED);
    assert_eq!(stop, None);
    assert!(gaps.is_empty(), "{gaps:#?}");
    assert_eq!(
        planned
            .iter()
            .map(|planned| (entries[planned.entry].feature, planned.targets.clone()))
            .collect::<Vec<_>>(),
        [
            (&feature_id("b"), vec![Some(3), Some(8)]),
            (&feature_id("a"), vec![Some(1), Some(7)]),
        ]
    );
}

#[test]
fn an_item_with_a_state_stands_in_its_own_history_at_the_last_state_of_its_scopes() {
    let design = design(&["a", "b", "c"], "c", Vec::new());
    let mut linked = scopes();
    let own = linked.pop().expect("a scope").1;
    let entries = entries(&design, own, linked);
    assert_eq!(entries.len(), 6);
    assert_eq!(entries[1].kind, bound(0, 2, Some(1)));
    assert_eq!(entries[4].kind, bound(0, 3, Some(3)));
    assert_eq!(entries[4].record, 11);
    let Plan { planned, stop, .. } = plan_of(&entries, &STORED);
    assert_eq!(stop, None);
    assert_eq!(planned[0].targets, [Some(3), Some(8)]);
    assert_eq!(planned[1].targets, [Some(1), Some(7)]);
}

#[test]
fn an_item_without_linked_states_leaves_a_gap_and_its_own_entry() {
    let design = design(&["a", "b", "c"], "c", Vec::new());
    let entries = entries(&design, bound(0, 2, Some(1)), Vec::new());
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[1].kind, bound(0, 2, Some(1)));
    assert_eq!(plan_of(&entries, &STORED).gaps.len(), 1);
}

#[test]
fn a_linked_scope_gives_its_state_where_each_of_them_lies_in_one_history() {
    const LINKED: &[u32] = &[11, 12, 100, 101];
    let design = design(&["a", "b", "c"], "c", Vec::new());
    let tail = |state, previous, linked| Tail {
        state,
        previous,
        flags: None,
        history: None,
        linked,
    };
    let entry = |kind| {
        let (mut entries, _) = walk(&design, vec![kind, Kind::NoState, Kind::NoState], &STORED);
        let mut entry = entries.swap_remove(1);
        entry.kind = Kind::NoState;
        entry
    };
    let histories = histories(&STORED);
    let items = design
        .scope
        .items
        .values()
        .map(|(stream, record)| (stream.as_str(), *record))
        .collect();
    let states_of = |own: Kind, changed: Tail<'static>| {
        let tails = Tails::from([
            ((STREAM, 11), tail(None, None, LINKED)),
            // The scope 12 is an item of the timeline of its own.
            ((STREAM, 12), tail(Some(4), Some(3), &[])),
            ((STREAM, 100), tail(Some(3), Some(2), &[])),
            ((STREAM, 101), changed),
        ]);
        let mut entry = entry(bound(0, 1, None));
        entry.kind = own;
        linked(&tails, &entry, &items, &HashMap::new(), &histories).unwrap_or_default()
    };
    let states = |changed| states_of(Kind::NoState, changed);
    let first = (100, bound(0, 3, Some(2)));
    assert_eq!(
        states(tail(Some(8), Some(7), &[])),
        [first.clone(), (101, bound(1, 8, Some(7)))]
    );
    // A scope without a state, or that changes none, has no part.
    assert_eq!(states(tail(None, None, &[])), std::slice::from_ref(&first));
    assert_eq!(states(tail(Some(8), Some(8), &[])), [first]);
    // No history stores the state 9.
    assert!(states(tail(Some(9), Some(8), &[])).is_empty());
    // The step of the item from the state 1 to the state 3 holds the step of
    // the scope 100, as that of a hole holds the step of its thread.
    assert_eq!(
        states_of(bound(0, 3, Some(1)), tail(Some(8), Some(7), &[])),
        [(101, bound(1, 8, Some(7)))]
    );
}

#[test]
fn a_part_belongs_to_the_linked_item_that_changes_its_history() {
    // The hole 11 with the thread 100 in one history, and the linked hole 12
    // with the thread 101 in the other one.
    const LINKED: &[u32] = &[11, 100, 12, 101];
    const STATES: [Stored; 2] = [
        Stored {
            name: "BREP.x",
            states: &[1, 2, 3],
        },
        Stored {
            name: "BREP.y",
            states: &[6, 7, 8],
        },
    ];
    let design = design(&["a", "b", "c"], "c", Vec::new());
    let tail = |previous, state, linked| Tail {
        state: Some(state),
        previous: Some(previous),
        flags: None,
        history: None,
        linked,
    };
    let tails = Tails::from([
        ((STREAM, 11), tail(1, 2, LINKED)),
        ((STREAM, 100), tail(2, 3, &[])),
        ((STREAM, 12), tail(6, 7, &[])),
        ((STREAM, 101), tail(7, 8, &[])),
    ]);
    let items = design
        .scope
        .items
        .values()
        .map(|(stream, record)| (stream.as_str(), *record))
        .collect();
    let linking = linking_items(&tails, &items);
    assert_eq!(linking, HashMap::from([((STREAM, 12), 11)]));
    let (entries, _) = walk(
        &design,
        vec![Kind::NoState, bound(0, 2, Some(1)), bound(1, 7, Some(6))],
        &STATES,
    );
    let histories = histories(&STATES);
    let parts_of = |at: usize| linked(&tails, &entries[at], &items, &linking, &histories).unwrap();
    assert_eq!(parts_of(1), [(100, bound(0, 3, Some(2)))]);
    assert_eq!(parts_of(2), [(101, bound(1, 8, Some(7)))]);
}

#[test]
fn the_parts_of_an_item_and_of_its_linked_item_in_one_history_follow_the_state_order() {
    // The item 11, its part 100, the linked item 12, and the part 101 change
    // one history in this order.
    const LINKED: &[u32] = &[11, 12, 101, 100];
    const STATES: [Stored; 1] = [Stored {
        name: "BREP.x",
        states: &[1, 2, 3, 4, 5, 6],
    }];
    let design = design(&["a", "b", "c", "d"], "d", Vec::new());
    let tail = |previous, state, linked| Tail {
        state: Some(state),
        previous: Some(previous),
        flags: None,
        history: None,
        linked,
    };
    let items = design
        .scope
        .items
        .values()
        .map(|(stream, record)| (stream.as_str(), *record))
        .collect();
    let histories = histories(&STATES);
    // The part 101 follows the linked item 12, or lies in its step.
    for previous in [3, 4] {
        let tails = Tails::from([
            ((STREAM, 11), tail(1, 2, LINKED)),
            ((STREAM, 100), tail(2, 3, &[])),
            ((STREAM, 12), tail(3, 4, &[])),
            ((STREAM, 101), tail(previous, 5, &[])),
        ]);
        let linking = linking_items(&tails, &items);
        assert_eq!(
            part_items(&tails, &items, &linking, &histories),
            HashMap::from([((STREAM, 100), 11), ((STREAM, 101), 12)])
        );
    }
    let tails = Tails::from([
        ((STREAM, 11), tail(1, 2, LINKED)),
        ((STREAM, 100), tail(2, 3, &[])),
        ((STREAM, 12), tail(3, 4, &[])),
        ((STREAM, 101), tail(4, 5, &[])),
    ]);
    let linking = linking_items(&tails, &items);
    let (entries, _) = walk(
        &design,
        vec![
            bound(0, 1, None),
            bound(0, 2, Some(1)),
            bound(0, 4, Some(3)),
            bound(0, 6, Some(5)),
        ],
        &STATES,
    );
    let entries = entries
        .into_iter()
        .flat_map(|entry| {
            let found = linked(&tails, &entry, &items, &linking, &histories).unwrap();
            parts(entry, found)
        })
        .collect::<Vec<_>>();
    let Plan {
        planned,
        gaps,
        stop,
    } = plan_of(&entries, &STATES);
    assert_eq!(stop, None);
    assert!(gaps.is_empty(), "{gaps:#?}");
    assert_eq!(
        planned
            .iter()
            .map(|planned| (entries[planned.entry].feature, planned.targets.clone()))
            .collect::<Vec<_>>(),
        [
            (&feature_id("c"), vec![Some(5)]),
            (&feature_id("b"), vec![Some(3)]),
            (&feature_id("a"), vec![Some(1)]),
        ]
    );
}

#[test]
fn a_part_before_each_item_that_changes_its_history_belongs_to_the_first_of_them() {
    // The item 11 changes another history than the linked items 12 and 13.
    const LINKED: &[u32] = &[11, 13, 12, 100, 101];
    let design = design(&["a", "b", "c", "d"], "d", Vec::new());
    let tail = |previous, state, linked| Tail {
        state: Some(state),
        previous: Some(previous),
        flags: None,
        history: None,
        linked,
    };
    let histories = histories(&[
        Stored {
            name: "BREP.x",
            states: &[1, 2],
        },
        Stored {
            name: "BREP.y",
            states: &[5, 6, 7, 8, 9],
        },
    ]);
    let tails = Tails::from([
        ((STREAM, 11), tail(1, 2, LINKED)),
        ((STREAM, 100), tail(5, 6, &[])),
        ((STREAM, 12), tail(6, 7, &[])),
        ((STREAM, 101), tail(7, 8, &[])),
        ((STREAM, 13), tail(8, 9, &[])),
    ]);
    let items = design
        .scope
        .items
        .values()
        .map(|(stream, record)| (stream.as_str(), *record))
        .collect();
    let linking = linking_items(&tails, &items);
    assert_eq!(
        part_items(&tails, &items, &linking, &histories),
        HashMap::from([((STREAM, 100), 12), ((STREAM, 101), 12)])
    );
}

#[test]
fn states_after_the_last_item_that_keep_its_geometry_take_no_tail_loss() {
    let design = design(&["a", "remove"], "remove", Vec::new());
    let stored = [Stored {
        name: "BREP.x",
        states: &[1, 2, 3],
    }];
    let (entries, _) = walk(&design, vec![bound(0, 1, None), Kind::NoState], &stored);
    let histories = histories(&stored);
    let losses = |same: bool| {
        tails_assumed(
            &design.scope.definition,
            &entries,
            &histories,
            |_| true,
            |history, state| {
                assert_eq!((history, state), (0, 1));
                Ok(same)
            },
        )
        .expect("the tails")
    };
    assert!(losses(true).is_empty());
    let [loss] = losses(false).try_into().expect("one loss");
    assert_eq!(loss.code, F3dLossCode::HistoryStateTailAssumed.kind());
}
