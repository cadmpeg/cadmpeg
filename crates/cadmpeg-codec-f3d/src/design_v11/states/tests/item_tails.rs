// SPDX-License-Identifier: Apache-2.0
//! The history states that the records of items without a parameter scope
//! give to the walk.

use super::*;

const TWO: [Stored; 2] = [
    Stored {
        name: "BREP.x",
        states: &[1, 2],
    },
    Stored {
        name: "BREP.y",
        states: &[2, 3],
    },
];

fn item(version: u32, associated: bool) -> ItemTail {
    ItemTail {
        version,
        associated,
    }
}

/// The tail of an item that stores `state` and the no-result flag.
fn tail(item: Option<ItemTail>, state: Option<i64>, no_result: bool) -> Tail<'static> {
    let mut tail = rolled_back(1, 1)[&(STREAM, 1)];
    tail.state = state;
    tail.item = item;
    if let Some(flags) = &mut tail.flags {
        flags.no_result = no_result;
    }
    tail
}

#[test]
fn an_item_record_gives_a_tail_where_its_state_can_be_placed() {
    let histories = histories(&TWO);
    let given = |tail: &Tail<'static>, role, refused| {
        usable(Some(tail), role, &histories, refused).is_some()
    };
    let own = Some(item(4, false));
    for role in [Role::Geometry, Role::Assembly, Role::Existence] {
        assert!(given(&tail(own, Some(1), false), role, false));
        assert!(given(&tail(own, Some(2), false), role, false));
        assert!(!given(&tail(own, Some(2), false), role, true));
        assert!(!given(&tail(own, Some(1), true), role, false));
        assert!(!given(&tail(own, Some(7), false), role, false));
    }
    assert!(given(&tail(own, None, false), Role::Existence, false));
    assert!(!given(&tail(own, None, false), Role::Assembly, false));
    assert!(!given(&tail(own, None, false), Role::Geometry, false));
    for (state, no_result) in [(None, false), (Some(1), true), (Some(7), false)] {
        assert!(given(&tail(None, state, no_result), Role::Geometry, true));
    }
    assert!(usable(None, Role::Existence, &histories, false).is_none());
}

#[test]
fn a_state_of_an_item_record_that_the_walk_does_not_place_is_refused() {
    let design = design(&["a", "component"], "component", Vec::new());
    let (mut entries, _) = walk(&design, vec![Kind::Tailless, Kind::Tailless], &TWO);
    entries[1].kind = Kind::Ambiguous {
        state: 2,
        stored: vec![0, 1],
        previous: None,
        contested: None,
    };
    assert_eq!(unplaced_items(&entries).count(), 0);
    entries[1].item = Some(item(4, false));
    assert_eq!(unplaced_items(&entries).collect::<Vec<_>>(), [1]);
    entries[1].kind = bound(1, 2, None);
    assert_eq!(unplaced_items(&entries).count(), 0);
}

#[test]
fn an_assumed_state_of_an_item_record_charges_a_loss() {
    let design = design(&["a", "b"], "b", Vec::new());
    let messages = |item: ItemTail| {
        let (mut entries, _) = walk(
            &design,
            vec![bound(0, 1, None), bound(0, 2, Some(1))],
            &TWO[..1],
        );
        entries[0].item = Some(item);
        let losses = item_states_assumed(&design.scope.definition, &entries);
        assert!(losses
            .iter()
            .all(|loss| loss.code == F3dLossCode::HistoryStateInferred.kind()));
        losses
            .into_iter()
            .map(|loss| loss.message)
            .collect::<Vec<_>>()
    };
    assert!(messages(item(4, false)).is_empty());
    let [layout] = <[String; 1]>::try_from(messages(item(3, false))).unwrap();
    assert!(layout.contains("of version 3, is assumed"), "{layout}");
    assert!(!layout.contains("the one scope"), "{layout}");
    let [owner] = <[String; 1]>::try_from(messages(item(4, true))).unwrap();
    assert!(
        owner.contains("the one scope with a history state"),
        "{owner}"
    );
    assert!(!owner.contains("version"), "{owner}");
    let [both] = <[String; 1]>::try_from(messages(item(1, true))).unwrap();
    assert!(
        both.contains("of version 1, is assumed") && both.contains("the one scope"),
        "{both}"
    );
}
