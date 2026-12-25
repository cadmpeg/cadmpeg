// SPDX-License-Identifier: Apache-2.0

use super::OutputChain;
use crate::history_records::{AsmDeltaState, AsmHistoricalTopology, AsmHistory};
use crate::test_support::history::delta_state;
use std::collections::HashMap;
/// A chain whose states hold the given body slots, newest first.
fn history_with_bodies(bodies: [&[i64]; 3]) -> AsmHistory {
    let states = [(321, 2, Some(1)), (316, 1, Some(0)), (315, 0, None)]
        .into_iter()
        .zip(bodies)
        .map(|((state_id, node_index, next_ref), bodies)| {
            (
                AsmDeltaState {
                    next_ref,
                    node_index,
                    ..delta_state(
                        format!("f3d:asm-delta-state#{state_id}"),
                        "f3d:asm-history#1",
                        state_id,
                    )
                },
                Some(AsmHistoricalTopology {
                    bodies: bodies.to_vec().into(),
                    ..AsmHistoricalTopology::default()
                }),
                Vec::new(),
            )
        })
        .collect();
    crate::test_support::history::history("f3d:asm-history#1".into(), 0, None, false, states)
}
fn history() -> AsmHistory {
    history_with_bodies([&[]; 3])
}
#[test]
fn output_chain_omits_bodies_that_the_interval_inserts_and_deletes() {
    let outputs = HashMap::from([((0, 321), Some(vec![1, 2, 9])), ((0, 316), Some(vec![9]))]);
    let chain = OutputChain::resolve(
        &[history_with_bodies([&[1, 2], &[1, 9], &[1]])],
        321,
        315,
        None,
    )
    .unwrap();
    assert_eq!(chain.outputs(&outputs), Some(vec![1, 2]));

    // The preceding state holds slot 9: the interval deletes an input body.
    let chain = OutputChain::resolve(
        &[history_with_bodies([&[1, 2], &[1, 9], &[1, 9]])],
        321,
        315,
        None,
    )
    .unwrap();
    assert_eq!(chain.outputs(&outputs), Some(vec![1, 2, 9]));

    // The current state holds slot 9: the interval creates an output body.
    let chain = OutputChain::resolve(
        &[history_with_bodies([&[1, 2, 9], &[1, 9], &[1]])],
        321,
        315,
        None,
    )
    .unwrap();
    assert_eq!(chain.outputs(&outputs), Some(vec![1, 2, 9]));

    // A direct interval has no intermediate state.
    let chain = OutputChain::resolve(
        &[history_with_bodies([&[1, 2], &[1, 9], &[1]])],
        321,
        316,
        None,
    )
    .unwrap();
    assert_eq!(chain.outputs(&outputs), Some(vec![1, 2, 9]));
}
#[test]
fn output_chain_refuses_mutated_links_and_missing_transitions() {
    for mutation in 0..4 {
        let mut history = history();
        let states = history.states_mut();
        match mutation {
            0 => states[0].next_ref = Some(0),
            1 => states[0].transition.as_mut().unwrap().previous_state_id = Some(315),
            2 => states[1].transition = None,
            _ => states[1].next_ref = Some(2),
        }
        assert!(OutputChain::resolve(&[history], 321, 315, None).is_none());
    }
}
