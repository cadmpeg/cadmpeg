// SPDX-License-Identifier: Apache-2.0
//! Unit tests of attempts taken in order from forks.

use super::super::{attempt_in_order, attempt_in_order_conflict_aware, BlendGrids};
use crate::xt::carrier::blend::BlendSurfaceFrameCache;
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

#[test]
fn conflict_aware_attempts_match_serial_grids_cache_and_trace_state() {
    let surfaces: Vec<SurfaceId> = (0..4)
        .map(|idx| {
            SurfaceId::mint(format!("test:model:entity#synthetic:blend-{idx}"))
                .expect("identity grammar")
        })
        .collect();
    let tasks: Vec<Option<usize>> = (0..96)
        .map(|idx| if idx % 5 == 0 { None } else { Some(idx % 4) })
        .collect();

    let run = |workers: usize| {
        crate::test_support::with_decode_context(|ctx| {
            let budget = WorkBudget::new(TASKS);
            let cache = std::cell::RefCell::new(BlendSurfaceFrameCache::default());
            let mut grids = BlendGrids::new();
            let mut outcomes = Vec::new();
            let mut taken = 0usize;
            let ((), trace) = ctx.record_trace(|| {
                attempt_in_order_conflict_aware(
                    (ctx, workers),
                    &tasks,
                    &mut grids,
                    || cache.borrow().frozen(),
                    (
                        |task| [task.map(|idx| &surfaces[idx]), None],
                        |grids, surface| {
                            grids.contains_key(surface) || cache.borrow().has_surface_warm(surface)
                        },
                    ),
                    |fork_ctx, frozen, batch_grids, task| {
                        let mut fork_cache = BlendSurfaceFrameCache::fork(frozen);
                        let warm = task.is_some_and(|idx| {
                            let s = &surfaces[idx];
                            let hit = batch_grids.contains_key(s)
                                || fork_cache.settled_section_start(s).is_some();
                            if !hit {
                                fork_cache.settle_section_start(
                                    s,
                                    crate::xt::carrier::blend::SettledRailOrder::Read(idx),
                                );
                            }
                            hit
                        });
                        fork_ctx.charge_entities(1, "speculate").ok()?;
                        Some((warm, fork_cache))
                    },
                    |grids, task, fork| {
                        if !budget.charge() {
                            return Ok(ControlFlow::Break(()));
                        }
                        let expected_warm = task.is_some_and(|idx| {
                            let s = &surfaces[idx];
                            grids.contains_key(s) || cache.borrow().has_surface_warm(s)
                        });
                        let admitted = fork.filter(|fork| {
                            let (_, fork_cache) = &fork.value;
                            cache.borrow().admits(fork_cache)
                                && task.is_none_or(|idx| {
                                    let s = &surfaces[idx];
                                    grids.contains_key(s) == expected_warm
                                })
                                && ctx.commit_fork(fork)
                        });
                        let warm = match admitted {
                            Some(fork) => {
                                taken += 1;
                                let (warm, fork_cache) = fork.value;
                                cache.borrow_mut().absorb(fork_cache);
                                warm
                            }
                            None => {
                                ctx.charge_entities(1, "serial")?;
                                if let Some(idx) = *task {
                                    let s = &surfaces[idx];
                                    if !expected_warm {
                                        cache.borrow_mut().settle_section_start(
                                            s,
                                            crate::xt::carrier::blend::SettledRailOrder::Read(idx),
                                        );
                                    }
                                }
                                expected_warm
                            }
                        };
                        if let Some(idx) = *task {
                            grids.entry(surfaces[idx].clone()).or_insert(None);
                        }
                        outcomes.push((*task, warm));
                        Ok(ControlFlow::Continue(()))
                    },
                )
                .expect("conflict-aware attempt succeeds");
            });
            (outcomes, grids, taken, format!("{trace:?}"))
        })
    };

    let (serial_outcomes, serial_grids, serial_taken, serial_state) = run(1);
    assert_eq!(serial_taken, 0);
    let (par_outcomes, par_grids, par_taken, par_state) = run(4);
    assert_eq!(par_outcomes, serial_outcomes);
    assert_eq!(par_grids, serial_grids);
    assert_eq!(par_state, serial_state);
    assert!(
        par_taken > 60,
        "expected mostly admitted forks, got {par_taken}"
    );
}
