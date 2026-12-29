// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::history_records::test_support::{history, linked_state};

/// A history of `states`, each a state id with the id of its previous state.
fn stored(ordinal: u64, states: &[(i64, Option<i64>)]) -> AsmHistory {
    let states = states
        .iter()
        .map(|&(id, previous)| linked_state(id, previous))
        .collect();
    history(format!("history#{ordinal}"), ordinal, None, false, states)
}

fn previous(histories: &[AsmHistory], id: i64) -> Option<i64> {
    let agreed = agreed_previous(histories.iter().map(AsmHistory::links), id);
    assert_eq!(StateLookup::new(histories).previous(None, id), agreed);
    agreed
}

#[test]
fn a_previous_state_is_the_one_that_every_holder_names() {
    let first = stored(0, &[(7, Some(6)), (6, None)]);
    let same = stored(1, &[(7, Some(6)), (6, None)]);
    let other = stored(2, &[(7, Some(5)), (5, None)]);
    let without = stored(3, &[(9, Some(8)), (8, None)]);

    assert_eq!(previous(&[first.clone(), without.clone()], 7), Some(6));
    assert_eq!(previous(&[first.clone(), same], 7), Some(6));
    assert_eq!(previous(&[first, other], 7), None);
    assert_eq!(previous(&[without], 7), None);
}

#[test]
fn a_state_held_twice_by_one_history_has_no_previous_state() {
    let mut twice = stored(0, &[(7, Some(6)), (6, None), (4, None)]);
    twice.states_mut()[2].state_id = 7;
    let once = stored(1, &[(7, Some(6)), (6, None)]);

    assert!(twice.links().holds(7) && twice.links().repeats(7));
    assert!(twice.state_by_id(7).is_none());
    for histories in [[twice.clone(), once.clone()], [once, twice]] {
        assert_eq!(previous(&histories, 7), None);
    }
}
