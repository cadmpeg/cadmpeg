// SPDX-License-Identifier: Apache-2.0

use crate::history_records::{AsmDeltaState, AsmHistoricalTopology, AsmHistory};
use crate::test_support::history::{delta_state, history};

/// A chain of states with these ids, newest first.
fn chain(ids: &[i64]) -> AsmHistory {
    let count = i64::try_from(ids.len()).unwrap();
    let states = (0..count)
        .rev()
        .zip(ids)
        .map(|(node_index, &state_id)| {
            (
                AsmDeltaState {
                    next_ref: (node_index > 0).then(|| node_index - 1),
                    node_index,
                    ..delta_state(format!("state-{node_index}"), "history", state_id)
                },
                Some(AsmHistoricalTopology::default()),
                Vec::new(),
            )
        })
        .collect();
    history("history".into(), 0, None, false, states)
}

fn interval(history: &AsmHistory, state: usize, previous: i64) -> Option<Vec<i64>> {
    history
        .interval(&history.states()[state], previous)
        .map(|interval| interval.states().map(|state| state.state_id).collect())
}

#[test]
fn an_interval_holds_the_states_after_the_preceding_state() {
    let history = chain(&[40, 30, 20, 10]);
    assert_eq!(interval(&history, 0, 20), Some(vec![40, 30]));
    assert_eq!(interval(&history, 1, 10), Some(vec![30, 20]));
    assert_eq!(interval(&history, 1, 30), Some(Vec::new()));
    let held = history.interval(&history.states()[0], 20).unwrap();
    assert_eq!(held.previous.state_id, 20);
    assert_eq!(
        held.transitions()
            .map(|transition| transition.previous_state_id)
            .collect::<Vec<_>>(),
        [Some(30), Some(20)]
    );
}

#[test]
fn an_interval_needs_a_chain_that_leads_to_the_preceding_state() {
    let mut history = chain(&[40, 30, 20, 10]);
    assert_eq!(interval(&history, 2, 40), None);
    assert_eq!(interval(&history, 0, 99), None);
    assert!(history.interval(&history.clone().states()[0], 20).is_none());
    history.states_mut()[3].transition = None;
    assert_eq!(interval(&history, 0, 20), None);
}

#[test]
fn only_a_repeated_id_of_the_interval_refuses_it() {
    let history = chain(&[50, 40, 30, 40, 20]);
    assert_eq!(interval(&history, 0, 30), None);
    assert_eq!(interval(&history, 1, 30), None);
    assert_eq!(interval(&history, 2, 40), None);
    assert_eq!(
        interval(&chain(&[50, 40, 30, 20, 20]), 0, 30),
        Some(vec![50, 40])
    );
}
