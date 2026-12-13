// SPDX-License-Identifier: Apache-2.0
//! Unit tests of attempts taken in order from forks.

use super::super::{attempt_in_order, BlendGrids};
use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::ids::SurfaceId;
use std::ops::ControlFlow;

/// Tasks attempted in each test.
const TASKS: usize = 200;
/// Consecutive tasks that share one grid.
const GROUP: usize = 3;

fn grid(task: usize) -> SurfaceId {
    SurfaceId::mint(format!("test:model:entity#synthetic:grid-{}", task / GROUP))
        .expect("identity grammar")
}

/// Attempt tasks `0..TASKS` on `workers` threads while `budget` pays one
/// unit for each task. Each task finds whether the grid of its group is
/// built and builds it when it is not. Returns each task with what it
/// found, in the order the tasks were taken, and the number of forks taken.
fn attempt(workers: usize, budget: usize) -> (Vec<(usize, bool)>, usize) {
    crate::test_support::with_decode_context(|ctx| {
        let tasks: Vec<usize> = (0..TASKS).collect();
        let budget = WorkBudget::new(budget);
        let mut outcomes = Vec::new();
        let mut taken = 0;
        attempt_in_order(
            (ctx, workers),
            &tasks,
            &mut BlendGrids::new(),
            || Some(()),
            |_, (), grids, &task| Some(grids.contains_key(&grid(task))),
            |grids, &task, fork| {
                if !budget.charge() {
                    return Ok(ControlFlow::Break(()));
                }
                let built = grids.contains_key(&grid(task));
                let found = match fork.filter(|fork| fork.value == built && ctx.commit_fork(fork)) {
                    Some(fork) => {
                        taken += 1;
                        fork.value
                    }
                    None => built,
                };
                if !found {
                    grids.insert(grid(task), None);
                }
                outcomes.push((task, found));
                Ok(ControlFlow::Continue(()))
            },
        )
        .expect("the attempts do not fail");
        (outcomes, taken)
    })
}

#[test]
fn ordered_attempts_give_the_outcomes_of_attempting_every_task_in_order() {
    let in_order: Vec<_> = (0..TASKS).map(|task| (task, task % GROUP != 0)).collect();
    let (outcomes, taken) = attempt(1, TASKS);
    assert_eq!(outcomes, in_order);
    assert_eq!(taken, 0);
    for workers in [2, 4] {
        let (outcomes, taken) = attempt(workers, TASKS);
        assert_eq!(outcomes, in_order, "{workers} workers");
        assert!(taken > 0, "{workers} workers take forks");
        assert!(taken < TASKS, "{workers} workers attempt some tasks again");
    }
}

#[test]
fn ordered_attempts_stop_where_the_budget_stops_attempts_in_order() {
    let stop = 50;
    let in_order: Vec<_> = (0..stop).map(|task| (task, task % GROUP != 0)).collect();
    for workers in [1, 4] {
        assert_eq!(attempt(workers, stop).0, in_order, "{workers} workers");
    }
}
