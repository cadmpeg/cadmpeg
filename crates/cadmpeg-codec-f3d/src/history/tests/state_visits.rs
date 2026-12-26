// SPDX-License-Identifier: Apache-2.0
//! Oldest-first state visits and their grouping.

use cadmpeg_asm::kernel_header::RefWidth;

use crate::history::binding_histories::visit_state_groups_oldest_first;
use crate::test_support::history_stream::DesignScale;
use cadmpeg_f3d_native::history_records::AsmHistory;

const SCALE: DesignScale = DesignScale {
    states: 3,
    bodies: 3,
    faces_per_body: 1,
    updates_per_state: 2,
};

fn decoded_histories() -> Vec<AsmHistory> {
    crate::test_support::with_decode_context(|ctx| {
        ["BREP.first.smbh", "BREP.second.smbh"]
            .into_iter()
            .map(|stream| {
                crate::history::decode(
                    ctx,
                    &SCALE.history_smbh(),
                    stream,
                    RefWidth::Eight,
                    &mut { u64::MAX },
                    &cadmpeg_core::decode::WorkBudget::new(
                        crate::history::binding::MAX_HISTORY_BINDING_WORK,
                    ),
                )
                .unwrap()
                .unwrap()
            })
            .collect()
    })
}

fn newest_first_jobs(histories: &[AsmHistory]) -> Vec<(usize, usize, (usize, usize))> {
    let mut jobs = Vec::new();
    for (history_index, history) in histories.iter().enumerate().rev() {
        for state_index in history.states_oldest_first().unwrap().into_iter().rev() {
            for _ in 0..2 {
                jobs.push((history_index, state_index, (history_index, state_index)));
            }
        }
    }
    jobs
}

#[test]
fn visits_walk_each_history_oldest_first_and_group_jobs() {
    let histories = decoded_histories();
    let jobs = newest_first_jobs(&histories);
    let mut visited = Vec::new();
    visit_state_groups_oldest_first(
        &histories,
        jobs,
        |histories, history_index, state_index, group| {
            let history = &histories[history_index];
            assert!(history.topology(&history.states()[state_index]).is_some());
            assert_eq!(group, vec![(history_index, state_index); 2]);
            visited.push((history_index, state_index));
        },
    );
    let expected = histories
        .iter()
        .enumerate()
        .flat_map(|(history_index, history)| {
            history
                .states_oldest_first()
                .unwrap()
                .into_iter()
                .map(move |state_index| (history_index, state_index))
        })
        .collect::<Vec<_>>();
    assert_eq!(expected.len(), 2 * SCALE.states);
    assert_eq!(visited, expected);
}
