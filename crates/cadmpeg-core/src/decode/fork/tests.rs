// SPDX-License-Identifier: Apache-2.0

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Barrier, Mutex};
use std::time::Duration;

use crate::parallelism::pool::WorkerPool;
use crate::parallelism::Schedule;
use crate::CodecError;

use super::super::{
    Companion, CompanionError, Companions, DecodeArena, DecodeContext, DecodeDepth, DecodePolicy,
    ResourceLimit, ResourceLimits, Rollback, WorkBudget,
};
use super::{ForkOptions, Forked};

#[derive(Debug, Clone, Copy)]
enum Op {
    Entities(u64),
    Retain(u64),
    Expanded(u64),
    Nest(u64),
    Enrich(u64),
    Available,
    Optional(u64, u64),
    Input(u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Outcome {
    Charged(Result<(), String>),
    Enriched(bool, Result<(), String>),
    Available(u64),
    Optional(Result<(), ResourceLimit>),
}

fn charged(result: Result<(), CodecError>) -> Outcome {
    Outcome::Charged(result.map_err(|error| error.to_string()))
}

fn run(ctx: &DecodeContext<'_>, item: &[Op]) -> Vec<Outcome> {
    item.iter()
        .map(|op| match *op {
            Op::Entities(count) => charged(ctx.charge_entities(count, "item entities")),
            Op::Retain(bytes) => charged(ctx.retain_bytes(bytes, "item bytes")),
            Op::Expanded(bytes) => charged(ctx.budget.charge_for(
                super::super::budget::Charge::Expanded,
                bytes,
                "item expansion",
            )),
            Op::Nest(levels) => {
                let mut guards = Vec::new();
                let mut result = Ok(());
                for _ in 0..levels {
                    match ctx.enter_nested("item nesting") {
                        Ok(guard) => guards.push(guard),
                        Err(error) => {
                            result = Err(error.to_string());
                            break;
                        }
                    }
                }
                Outcome::Charged(result)
            }
            Op::Enrich(bytes) => {
                let allowance = ctx.retained_allowance();
                ctx.observe_retained_allowance(allowance, bytes);
                let affords = allowance >= bytes;
                let kept = if affords {
                    ctx.retain_bytes(bytes, "item enrichment")
                        .map_err(|error| error.to_string())
                } else {
                    Ok(())
                };
                Outcome::Enriched(affords, kept)
            }
            Op::Available => Outcome::Available(ctx.retained_bytes_available()),
            Op::Optional(bytes, entities) => {
                Outcome::Optional(ctx.admit_optional(bytes, entities, "item optional"))
            }
            Op::Input(bytes) => charged(ctx.charge_input(bytes, "item input")),
        })
        .collect()
}

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }
}

fn policy(entities: u64, retained: u64, decompressed: u64, depth: u64) -> DecodePolicy {
    DecodePolicy {
        limits: ResourceLimits {
            max_entities: entities,
            max_retained_bytes: retained,
            max_decompressed_bytes_total: decompressed,
            max_recursion_depth: depth,
            ..ResourceLimits::default()
        },
    }
}

type Ending = (Vec<Vec<Outcome>>, String);

fn ending(ctx: &DecodeContext<'_>, results: Vec<Vec<Outcome>>) -> Ending {
    (
        results,
        format!(
            "{:?} spaces {}",
            ctx.budget.state(),
            ctx.derived_spaces.get()
        ),
    )
}

fn in_order(policy: &DecodePolicy, items: &[Vec<Op>]) -> Ending {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, policy, DecodeDepth::Design);
    let results = items.iter().map(|item| run(&ctx, item)).collect();
    ending(&ctx, results)
}

fn forked(policy: &DecodePolicy, items: &[Vec<Op>], workers: usize) -> Ending {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, policy, DecodeDepth::Design);
    let schedule = Schedule {
        serial_span: Duration::ZERO,
        workers,
    };
    let results = ctx.map_ordered_with(schedule, items, |ctx, item| run(ctx, item));
    ending(&ctx, results)
}

fn assert_forks_match_order(policy: &DecodePolicy, items: &[Vec<Op>], case: &str) {
    let expected = in_order(policy, items);
    for workers in 1..=16 {
        assert_eq!(
            forked(policy, items, workers),
            expected,
            "{case}, {workers} workers"
        );
    }
}

#[test]
fn a_refusal_at_every_position_matches_the_items_run_in_order() {
    let items: Vec<Vec<Op>> = (0..24)
        .map(|item| vec![Op::Entities(item % 5 + 1), Op::Retain(3)])
        .collect();
    let charges: Vec<u64> = (0..24).map(|item| item % 5 + 1).collect();
    for at in 0..items.len() {
        let before: u64 = charges[..at].iter().sum();
        let refusing = policy(before + charges[at] - 1, 1 << 20, 1 << 20, 8);
        assert_forks_match_order(&refusing, &items, &format!("entities refused at {at}"));
        let retained = policy(1 << 20, 3 * u64::try_from(at).unwrap() + 2, 1 << 20, 8);
        assert_forks_match_order(&retained, &items, &format!("bytes refused at {at}"));
    }
}

#[test]
fn a_failing_step_ends_the_map_as_the_items_run_in_order_end() {
    let items: Vec<u64> = (0..24).collect();
    let run_to = |failing: u64, limit: u64, workers: usize| {
        let arena = DecodeArena::new();
        let policy = policy(limit, 1 << 20, 1 << 20, 8);
        let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
        let result = ctx.try_map_ordered_with(Schedule::at_once(workers), &items, |ctx, &item| {
            ctx.charge_entities(item + 1, "item entities")
                .map_err(|error| error.to_string())?;
            if item == failing {
                return Err(format!("item {item}"));
            }
            Ok(item)
        });
        (result, format!("{:?}", ctx.budget.state()))
    };
    for failing in 0..=24 {
        for limit in [1 << 20, 100] {
            let expected = run_to(failing, limit, 1);
            assert_eq!(expected.0.is_ok(), failing == 24 && limit > 300);
            for workers in 2..=8 {
                assert_eq!(run_to(failing, limit, workers), expected);
            }
        }
    }
}

#[test]
fn random_items_and_limits_match_the_items_run_in_order() {
    let mut random = Random(0x5eed);
    for case in 0..48 {
        let count = random.below(20) + 1;
        let items: Vec<Vec<Op>> = (0..count)
            .map(|_| {
                (0..=random.below(6))
                    .map(|_| match random.below(16) {
                        0..=3 => Op::Entities(random.below(8)),
                        4..=6 => Op::Retain(random.below(64)),
                        7..=8 => Op::Expanded(random.below(64)),
                        9..=10 => Op::Nest(random.below(5)),
                        11..=12 => Op::Enrich(random.below(64)),
                        13 => Op::Available,
                        14 => Op::Optional(random.below(32), random.below(4)),
                        _ if random.below(8) == 0 => Op::Input(random.below(16)),
                        _ => Op::Entities(1),
                    })
                    .collect()
            })
            .collect();
        let limits = policy(
            random.below(8 * count) + 1,
            random.below(48 * count) + 1,
            random.below(48 * count) + 1,
            random.below(5) + 1,
        );
        assert_forks_match_order(&limits, &items, &format!("case {case}"));
    }
}

#[test]
fn forks_draw_their_charges_from_one_pool() {
    let arena = DecodeArena::new();
    let limits = policy(10, 1 << 20, 1 << 20, 8);
    let ctx = DecodeContext::new(&arena, &limits, DecodeDepth::Design);
    let items: Vec<u64> = (0..16).collect();
    let committed = ctx.fork_prefix(16, &items, |ctx, &item| {
        ctx.charge_entities(item + 1, "item entities").ok()
    });
    assert!(committed.len() <= 4);
    assert_eq!(
        ctx.budget.state().entities,
        (1..=u64::try_from(committed.len()).unwrap()).sum::<u64>()
    );
}

/// Item `n` spends `n + 1` units of a budget of 12, of which a run on one
/// thread pays items 0..=3.
#[test]
fn forks_with_work_charge_the_budget_for_the_prefix_only() {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let items: Vec<usize> = (0..16).collect();
    let run = |ctx: &DecodeContext<'_>, work: &WorkBudget, &item: &usize| {
        ctx.charge_entities(1, "item entity").ok()?;
        work.charge_by(item + 1).then_some(item)
    };
    let work = WorkBudget::new(12);
    let committed = ctx.fork_prefix_with_work(4, &items, &work, run);
    assert!(committed.len() <= 4);
    assert_eq!(committed, items[..committed.len()]);
    assert_eq!(work.consumed(), (1..=committed.len()).sum::<usize>());
    assert!(!work.exhausted());
    let entities = ctx.budget.state().entities;
    assert_eq!(entities, u64::try_from(committed.len()).unwrap());

    let ample = WorkBudget::new(1 << 20);
    let committed = ctx.fork_prefix_with_work(4, &items, &ample, run);
    assert_eq!(committed, items);
    assert_eq!(ample.consumed(), 136);
}

#[test]
fn a_budget_whose_parent_is_exhausted_commits_no_fork() {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let parent = WorkBudget::new(8);
    let work = parent.charging_slice(8);
    parent.exhaust();
    let committed = ctx.fork_prefix_with_work(4, &[1, 2, 3], &work, |ctx, _, &item| {
        ctx.charge_entities(1, "item entity").ok()?;
        Some(item)
    });
    assert_eq!(committed, [0; 0]);
    assert_eq!(ctx.budget.state().entities, 0);
    assert!(!work.exhausted());
}

#[test]
fn a_fork_inside_a_fork_draws_from_the_outer_pool() {
    let limits = policy(64, 1 << 20, 1 << 20, 8);
    let items: Vec<Vec<u64>> = (0..6).map(|outer| (0..outer + 3).collect()).collect();
    let nested = |ctx: &DecodeContext<'_>, inner: &Vec<u64>| {
        let schedule = Schedule {
            serial_span: Duration::ZERO,
            workers: 4,
        };
        ctx.map_ordered_with(schedule, inner, |ctx, &count| {
            ctx.charge_entities(count, "nested entities").is_ok()
        })
    };
    let arena = DecodeArena::new();
    let serial = DecodeContext::new(&arena, &limits, DecodeDepth::Design);
    let expected: Vec<Vec<bool>> = items.iter().map(|item| nested(&serial, item)).collect();
    for workers in 1..=8 {
        let arena = DecodeArena::new();
        let ctx = DecodeContext::new(&arena, &limits, DecodeDepth::Design);
        let schedule = Schedule {
            serial_span: Duration::ZERO,
            workers,
        };
        assert_eq!(ctx.map_ordered_with(schedule, &items, nested), expected);
        assert_eq!(ctx.budget.state(), serial.budget.state());
    }
}

#[derive(Debug)]
struct OneFile;

impl Companions for OneFile {
    fn open(&self, _: Option<&str>, path: &str, _: u64) -> Result<Companion, CompanionError> {
        Ok(Companion {
            id: path.to_owned(),
            bytes: vec![1, 2, 3],
        })
    }
}

#[test]
fn companion_requests_run_on_the_session() {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design)
        .with_companions(&OneFile);
    let items = ["a", "b", "c", "d"];
    let schedule = Schedule {
        serial_span: Duration::ZERO,
        workers: 4,
    };
    let opened = ctx.map_ordered_with(schedule, &items, |ctx, path| {
        match ctx.open_companion(None, path) {
            Ok(super::super::CompanionLoad::Loaded { id, view }) => {
                Some((id, view.space().index()))
            }
            _ => None,
        }
    });
    assert_eq!(
        opened,
        [
            Some(("a".to_owned(), 1)),
            Some(("b".to_owned(), 2)),
            Some(("c".to_owned(), 3)),
            Some(("d".to_owned(), 4))
        ]
    );
}

fn worker_pool(threads: usize) -> WorkerPool {
    WorkerPool::new(threads, Duration::from_secs(60))
}

fn entities(ctx: &DecodeContext<'_>) -> u64 {
    ctx.budget.state().entities
}

fn fan_out<'i, I: Sync, T: Send>(
    ctx: &DecodeContext<'_>,
    pool: &WorkerPool,
    options: impl Into<super::ForkSchedule>,
    items: &'i [I],
    weigh: impl Fn(&I) -> u64,
    fork: impl Fn(&DecodeContext<'_>, &'i I) -> Option<T> + Sync,
) -> Vec<Forked<T>> {
    let no_task = None::<fn(&DecodeContext<'_>) -> Option<()>>;
    ctx.fan_out(pool, options, items, weigh, &fork, no_task).0
}

fn commit_in_order<I, T>(
    ctx: &DecodeContext<'_>,
    forks: Vec<Forked<T>>,
    items: &[I],
    run: impl Fn(&DecodeContext<'_>, &I) -> T,
) -> Vec<T> {
    let mut results: Vec<T> = forks
        .into_iter()
        .map_while(|forked| ctx.commit_fork(&forked).then_some(forked.value))
        .collect();
    while let Some(item) = items.get(results.len()) {
        results.push(run(ctx, item));
    }
    results
}

fn options(workers: usize, max_inflight_weight: Option<u64>) -> ForkOptions {
    ForkOptions {
        workers,
        max_inflight_weight,
    }
}

fn transaction(ctx: &DecodeContext<'_>, entities: u64, keep: bool) -> Result<(), Rollback<String>> {
    let arena = DecodeArena::new();
    ctx.try_transaction(&arena, |local| {
        local
            .charge_entities(entities, "transaction entities")
            .map_err(|error| error.to_string())?;
        if keep {
            Ok(())
        } else {
            Err("rolled back".to_owned())
        }
    })
}

#[test]
fn a_transaction_commits_only_work_that_returns_ok_without_refusal() {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(
        &arena,
        &policy(100, 1 << 20, 1 << 20, 8),
        DecodeDepth::Design,
    );
    assert_eq!(transaction(&ctx, 40, true), Ok(()));
    assert_eq!(entities(&ctx), 40);
    assert_eq!(
        transaction(&ctx, 30, false),
        Err(Rollback::Failed("rolled back".to_owned()))
    );
    assert_eq!(entities(&ctx), 40);
    assert_eq!(transaction(&ctx, 61, true), Err(Rollback::Unfit));
    assert_eq!(entities(&ctx), 40);
    assert_eq!(ctx.resource_refusal(), None);
    assert_eq!(transaction(&ctx, 60, true), Ok(()));
    assert_eq!(entities(&ctx), 100);
}

#[test]
fn a_rolled_back_transaction_on_a_fork_gives_its_draws_back_to_the_pool() {
    let arena = DecodeArena::new();
    let limits = policy(100, 1 << 20, 1 << 20, 8);
    let ctx = DecodeContext::new(&arena, &limits, DecodeDepth::Design);
    let item = |ctx: &DecodeContext<'_>, _: &u8| {
        let tried = transaction(ctx, 60, false);
        (tried, ctx.charge_entities(40, "kept").is_ok())
    };
    let items = [0_u8, 1];
    let forks = fan_out(
        &ctx,
        &worker_pool(0),
        options(2, None),
        &items,
        |_| 0,
        |ctx, item_| Some(item(ctx, item_)),
    );
    assert_eq!(forks.len(), 2);
    let results = commit_in_order(&ctx, forks, &items, item);
    let failed = Err(Rollback::Failed("rolled back".to_owned()));
    assert_eq!(results, [(failed.clone(), true), (failed, true)]);
    assert_eq!(entities(&ctx), 80);
}

#[test]
fn concurrent_transactions_never_hold_more_than_the_session_had_left() {
    let arena = DecodeArena::new();
    let limits = policy(100, 1 << 20, 1 << 20, 8);
    let ctx = DecodeContext::new(&arena, &limits, DecodeDepth::Design);
    let pool = worker_pool(1);
    let barrier = Barrier::new(2);
    let held = AtomicU64::new(0);
    let most = AtomicU64::new(0);
    let items = [0_u8, 1];
    let forks = fan_out(
        &ctx,
        &pool,
        options(2, None),
        &items,
        |_| 0,
        |ctx, _| {
            let arena = DecodeArena::new();
            let result = ctx.try_transaction(&arena, |local| {
                let kept = local.charge_entities(75, "speculative entities").is_ok();
                if kept {
                    most.fetch_max(held.fetch_add(75, Ordering::SeqCst) + 75, Ordering::SeqCst);
                }
                barrier.wait();
                if kept {
                    held.fetch_sub(75, Ordering::SeqCst);
                    Ok(())
                } else {
                    Err(())
                }
            });
            Some(result)
        },
    );
    assert!(forks.len() <= 1);
    let results = commit_in_order(&ctx, forks, &items, |ctx, _| {
        let arena = DecodeArena::new();
        ctx.try_transaction(&arena, |local| {
            local
                .charge_entities(75, "speculative entities")
                .map_err(|_| ())
        })
    });
    assert_eq!(most.into_inner(), 75);
    assert_eq!(results, [Ok(()), Err(Rollback::Unfit)]);
    assert_eq!(entities(&ctx), 75);
    assert_eq!(ctx.resource_refusal(), None);
}

#[test]
fn random_transactions_match_the_items_run_in_order() {
    let mut random = Random(0x7a11);
    for case in 0..48 {
        let count = random.below(16) + 1;
        let items: Vec<(Vec<(u64, bool)>, u64)> = (0..count)
            .map(|_| {
                let tries = (0..=random.below(3))
                    .map(|_| (random.below(12), random.below(3) > 0))
                    .collect();
                (tries, random.below(6))
            })
            .collect();
        let item = |ctx: &DecodeContext<'_>, (tries, kept): &(Vec<(u64, bool)>, u64)| {
            let tried: Vec<_> = tries
                .iter()
                .map(|&(entities, keep)| transaction(ctx, entities, keep))
                .collect();
            (tried, charged(ctx.charge_entities(*kept, "kept entities")))
        };
        let limits = policy(random.below(10 * count) + 1, 1 << 20, 1 << 20, 8);
        let arena = DecodeArena::new();
        let serial = DecodeContext::new(&arena, &limits, DecodeDepth::Design);
        let expected: Vec<_> = items.iter().map(|it| item(&serial, it)).collect();
        for (workers, threads) in [(2, 0), (4, 3), (8, 2)] {
            let arena = DecodeArena::new();
            let ctx = DecodeContext::new(&arena, &limits, DecodeDepth::Design);
            let forks = fan_out(
                &ctx,
                &worker_pool(threads),
                options(workers, None),
                &items,
                |_| 0,
                |ctx, it| Some(item(ctx, it)),
            );
            let results = commit_in_order(&ctx, forks, &items, item);
            assert_eq!(results, expected, "case {case}, {workers} workers");
            assert_eq!(
                ctx.budget.state(),
                serial.budget.state(),
                "case {case}, {workers} workers"
            );
        }
    }
}

#[test]
fn heavier_items_start_first_and_forks_return_in_item_order() {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let weights = [3_u64, 9, 1, 9, 0, 5];
    let started = Mutex::new(Vec::new());
    let forks = fan_out(
        &ctx,
        &worker_pool(0),
        options(4, None),
        &weights,
        |&weight| weight,
        |_, weight| {
            started.lock().unwrap().push(*weight);
            Some(*weight)
        },
    );
    assert_eq!(started.into_inner().unwrap(), [9, 9, 5, 3, 1, 0]);
    let returned: Vec<u64> = forks.iter().map(|forked| forked.value).collect();
    assert_eq!(returned, weights);
}

#[test]
fn the_weight_in_flight_stays_within_its_bound() {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let weights = [5_u64, 5, 5, 5, 12, 3, 3, 3, 3, 8, 1, 1, 4, 4];
    let running = Mutex::new((0_u64, 0_usize));
    let most = Mutex::new((0_u64, 0_usize));
    let alone = AtomicUsize::new(0);
    let forks = fan_out(
        &ctx,
        &worker_pool(4),
        options(4, Some(10)),
        &weights,
        |&weight| weight,
        |_, &weight| {
            {
                let mut now = running.lock().unwrap();
                *now = (now.0 + weight, now.1 + 1);
                if weight > 10 && now.1 == 1 {
                    alone.fetch_add(1, Ordering::SeqCst);
                }
                let mut most = most.lock().unwrap();
                if now.1 > 1 {
                    most.0 = most.0.max(now.0);
                }
                most.1 = most.1.max(now.1);
            }
            std::thread::sleep(Duration::from_millis(5));
            let mut now = running.lock().unwrap();
            *now = (now.0 - weight, now.1 - 1);
            Some(weight)
        },
    );
    assert_eq!(forks.len(), weights.len());
    let (weight, count) = most.into_inner().unwrap();
    assert!(weight <= 10, "{weight} in flight");
    assert!(count <= 4, "{count} items at once");
    assert_eq!(alone.into_inner(), 1);
}

#[test]
fn an_abandoned_fan_out_releases_the_items_that_wait_for_room() {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(
        &arena,
        &policy(100, 1 << 20, 1 << 20, 8),
        DecodeDepth::Design,
    );
    let items = [1000_u64, 1, 1, 1];
    let forks = fan_out(
        &ctx,
        &worker_pool(3),
        options(4, Some(10)),
        &items,
        |_| 10,
        |ctx, &entities| ctx.charge_entities(entities, "item entities").ok(),
    );
    assert!(forks.is_empty());
}

#[test]
fn weighted_fan_outs_match_the_items_run_in_order() {
    let mut random = Random(0xbea7);
    for case in 0..32 {
        let count = random.below(20) + 1;
        let items: Vec<(u64, Vec<Op>)> = (0..count)
            .map(|_| {
                let ops = (0..=random.below(4))
                    .map(|_| match random.below(4) {
                        0 | 1 => Op::Entities(random.below(8)),
                        2 => Op::Retain(random.below(64)),
                        _ => Op::Available,
                    })
                    .collect();
                (random.below(16), ops)
            })
            .collect();
        let limits = policy(
            random.below(8 * count) + 1,
            random.below(48 * count) + 1,
            1 << 20,
            8,
        );
        let ops: Vec<Vec<Op>> = items.iter().map(|(_, ops)| ops.clone()).collect();
        let expected = in_order(&limits, &ops);
        for (workers, bound) in [(2, None), (4, Some(8)), (16, Some(1)), (8, Some(30))] {
            for schedule in [
                options(workers, bound).into(),
                options(workers, bound).with_heavy_weight(8),
            ] {
                let arena = DecodeArena::new();
                let ctx = DecodeContext::new(&arena, &limits, DecodeDepth::Design);
                let forks = ctx.fork_each_with(
                    schedule,
                    &items,
                    |(weight, _)| *weight,
                    |ctx, (_, ops)| Some(run(ctx, ops)),
                );
                let results = commit_in_order(&ctx, forks, &items, |ctx, (_, ops)| run(ctx, ops));
                assert_eq!(
                    ending(&ctx, results),
                    expected,
                    "case {case}, {workers} workers"
                );
            }
        }
    }
}

fn fork_three_nested(
    ctx: &DecodeContext<'_>,
    pool: &WorkerPool,
    visit: impl Fn(&DecodeContext<'_>) -> Option<()> + Sync,
) {
    let inner = fan_out(
        ctx,
        pool,
        options(3, None),
        &[0, 1, 2],
        |_| 0,
        |ctx, _| visit(ctx),
    );
    assert_eq!(inner.len(), 3);
    assert!(inner.iter().all(|fork| ctx.commit_fork(fork)));
}

fn assert_heavy_and_nested_items_commit(
    schedule: super::ForkSchedule,
    visit: impl Fn(&DecodeContext<'_>, &WorkerPool, u64) + Sync,
) {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let pool = worker_pool(3);
    let weights = [10, 1, 11, 2];
    let forks = fan_out(
        &ctx,
        &pool,
        schedule,
        &weights,
        |&weight| weight,
        |ctx, &weight| {
            visit(ctx, &pool, weight);
            Some(weight)
        },
    );
    assert_eq!(forks.iter().map(|f| f.value).collect::<Vec<_>>(), weights);
    assert!(forks.iter().all(|fork| ctx.commit_fork(fork)));
    assert_eq!(entities(&ctx), 3);
}

fn assert_stops_at_the_earliest_uncommitted_item(schedule: super::ForkSchedule) {
    let weights = [10, 1, 11, 2, 10];
    for stop in 0..=weights.len() {
        let arena = DecodeArena::new();
        let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
        let items: Vec<_> = weights.iter().enumerate().collect();
        let forks = fan_out(
            &ctx,
            &worker_pool(2),
            schedule,
            &items,
            |&(_, &w)| w,
            |ctx, &(at, &w)| {
                ctx.charge_entities(w, "item").ok()?;
                (at != stop).then_some(w)
            },
        );
        assert_eq!(forks.len(), stop);
        let values = commit_in_order(&ctx, forks, &items, |ctx, &(_, &w)| {
            ctx.charge_entities(w, "item").unwrap();
            w
        });
        assert_eq!(values, weights);
        assert_eq!(entities(&ctx), weights.iter().sum::<u64>());
    }
}

#[test]
fn heavy_items_leave_workers_for_nested_forks() {
    let arrived = Mutex::new(0);
    let ready = std::sync::Condvar::new();
    let rendezvous = || {
        let mut count = arrived.lock().unwrap();
        *count += 1;
        ready.notify_all();
        let (count, _) = ready
            .wait_timeout_while(count, Duration::from_secs(60), |count| *count < 4)
            .unwrap();
        assert_eq!(*count, 4);
    };
    let done = AtomicUsize::new(0);
    assert_heavy_and_nested_items_commit(
        options(4, Some(2)).with_heavy_weight(10),
        |ctx, pool, weight| {
            if weight < 10 {
                done.fetch_add(1, Ordering::SeqCst);
                return;
            }
            assert_eq!(done.load(Ordering::SeqCst), 2);
            if weight == 10 {
                rendezvous();
                return;
            }
            fork_three_nested(ctx, pool, |ctx| {
                rendezvous();
                ctx.charge_entities(1, "nested entity").ok()
            });
        },
    );
}

#[test]
fn both_tiers_stop_at_the_earliest_uncommitted_item() {
    let mut schedule = options(4, Some(2)).with_heavy_weight(10);
    schedule.max_heavy_concurrent = 0;
    assert_stops_at_the_earliest_uncommitted_item(schedule);
}

#[test]
fn concurrent_heavy_items_run_beside_normal_items_and_nested_forks() {
    let started = Mutex::new((0, 0));
    let changed = std::sync::Condvar::new();
    let meet = |heavy: bool| {
        let mut count = started.lock().unwrap();
        if heavy {
            count.0 += 1;
        } else {
            count.1 += 1;
        }
        changed.notify_all();
        let (count, _) = changed
            .wait_timeout_while(count, Duration::from_secs(60), |count| {
                if heavy {
                    count.1 == 0
                } else {
                    count.0 == 0
                }
            })
            .unwrap();
        assert!(count.0 > 0 && count.1 > 0);
    };
    assert_heavy_and_nested_items_commit(
        options(4, Some(2))
            .with_heavy_weight(10)
            .with_concurrent_heavy(),
        |ctx, pool, weight| {
            meet(weight >= 10);
            if weight == 11 {
                fork_three_nested(ctx, pool, |ctx| {
                    ctx.charge_entities(1, "nested entity").ok()
                });
            }
        },
    );
}

#[test]
fn concurrent_heavy_tiers_stop_at_the_earliest_uncommitted_item() {
    for heavy_concurrent in 0..3 {
        let mut schedule = options(4, Some(2))
            .with_heavy_weight(10)
            .with_concurrent_heavy();
        schedule.max_heavy_concurrent = heavy_concurrent;
        assert_stops_at_the_earliest_uncommitted_item(schedule);
    }
}

#[test]
fn fork_each_with_beside_commits_like_the_serial_order() {
    let weights = [1_u64, 30, 2, 20];
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let (forks, beside) = ctx.fork_each_with_beside(
        options(2, None),
        &weights,
        |&weight| weight,
        |ctx, &weight| ctx.charge_entities(weight, "item").ok().map(|()| weight),
        Some(|ctx: &DecodeContext<'_>| ctx.charge_entities(5, "beside").ok().map(|()| 5)),
    );
    let beside = beside.unwrap();
    assert!(ctx.commit_fork(&beside));
    assert_eq!(beside.value, 5);
    assert_eq!(forks.iter().map(|f| f.value).collect::<Vec<_>>(), weights);
    assert!(forks.iter().all(|fork| ctx.commit_fork(fork)));
    assert_eq!(entities(&ctx), 5 + weights.iter().sum::<u64>());
}

mod parked {
    use std::cell::Cell;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Condvar, Mutex, PoisonError};

    thread_local! {
        pub(super) static OWN: Cell<bool> = const { Cell::new(false) };
    }
    pub(super) static ARRIVED: AtomicUsize = AtomicUsize::new(0);
    static TICKETS: Mutex<usize> = Mutex::new(0);
    static RELEASED: Condvar = Condvar::new();

    pub(super) fn hook() {
        if !OWN.get() || ARRIVED.fetch_add(1, Ordering::SeqCst) >= 3 {
            return;
        }
        let mut tickets = TICKETS.lock().unwrap_or_else(PoisonError::into_inner);
        while *tickets == 0 {
            tickets = RELEASED
                .wait(tickets)
                .unwrap_or_else(PoisonError::into_inner);
        }
        *tickets -= 1;
    }

    pub(super) fn release(count: usize) {
        *TICKETS.lock().unwrap_or_else(PoisonError::into_inner) += count;
        RELEASED.notify_all();
    }
}

#[test]
fn a_nested_wait_does_not_block_on_its_own_admission_window() {
    let pool: &'static WorkerPool =
        Box::leak(Box::new(WorkerPool::new(4, Duration::from_millis(10))));
    crate::parallelism::register_worker_idle_cleanup(parked::hook);
    let started = Barrier::new(5);
    let mark = || {
        parked::OWN.set(true);
        started.wait();
    };
    pool.join(4, &mark, || {
        started.wait();
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while parked::ARRIVED.load(Ordering::SeqCst) < 4 {
        assert!(std::time::Instant::now() < deadline, "workers never idled");
        std::thread::yield_now();
    }

    let (finished, outcome) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let arena = DecodeArena::new();
        let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
        let (entered, inside) = std::sync::mpsc::channel();
        let entered = Mutex::new(entered);
        let items = [0_usize, 1, 2];
        let (forks, _) = ctx.fan_out(
            pool,
            options(3, Some(10)),
            &items,
            |_| 10,
            &|_, &item| {
                if item == 0 {
                    entered.lock().unwrap().send(()).unwrap();
                    let (running, nested) = std::sync::mpsc::channel();
                    let running = Mutex::new(running);
                    let task = || {
                        running.lock().unwrap().send(()).unwrap();
                        std::thread::sleep(Duration::from_millis(500));
                    };
                    pool.join(1, &task, || {
                        parked::release(1);
                        nested.recv().unwrap();
                    });
                }
                Some(item)
            },
            Some(|_: &DecodeContext<'_>| {
                inside.recv().unwrap();
                Some(())
            }),
        );
        finished.send(forks.len()).unwrap();
    });
    let committed = outcome.recv_timeout(Duration::from_secs(60));
    parked::release(2);
    assert_eq!(committed, Ok(3), "the fan-out hung");
}

#[test]
fn single_item_with_beside_runs_both_on_concurrent_forks() {
    let pool = worker_pool(2);
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let arrived = Mutex::new((None::<std::thread::ThreadId>, None::<std::thread::ThreadId>));
    let changed = std::sync::Condvar::new();
    let wait_for_peer = |is_beside: bool| {
        let id = std::thread::current().id();
        let mut guard = arrived.lock().unwrap();
        if is_beside {
            guard.1 = Some(id);
        } else {
            guard.0 = Some(id);
        }
        changed.notify_all();
        let (guard, timeout) = changed
            .wait_timeout_while(guard, Duration::from_secs(60), |pair| {
                pair.0.is_none() || pair.1.is_none()
            })
            .unwrap();
        assert!(!timeout.timed_out(), "item and beside did not overlap");
        assert_ne!(guard.0, guard.1, "item and beside shared a thread");
    };
    let items = [7_u64];
    let (forks, beside) = ctx.fan_out(
        &pool,
        options(2, None),
        &items,
        |_| 0,
        &|local, &weight| {
            assert_eq!(entities(local), 0);
            wait_for_peer(false);
            local.charge_entities(weight, "item").ok().map(|()| weight)
        },
        Some(|local: &DecodeContext<'_>| {
            assert_eq!(entities(local), 0);
            wait_for_peer(true);
            local.charge_entities(5, "beside").ok().map(|()| 5)
        }),
    );
    assert_eq!(entities(&ctx), 0);
    let beside = beside.expect("beside fork");
    assert_eq!(forks.len(), 1);
    assert_eq!(forks[0].value, 7);
    assert_eq!(beside.value, 5);
    assert!(ctx.commit_fork(&forks[0]));
    assert!(ctx.commit_fork(&beside));
    assert_eq!(entities(&ctx), 12);
}

#[test]
fn empty_items_with_beside_stays_serial() {
    let pool = worker_pool(2);
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let items: [u64; 0] = [];
    let ran = std::sync::atomic::AtomicBool::new(false);
    let (forks, beside) = ctx.fan_out(
        &pool,
        options(2, None),
        &items,
        |_| 0,
        &|_, _| Some(()),
        Some(|_: &DecodeContext<'_>| {
            ran.store(true, Ordering::SeqCst);
            Some(1_u64)
        }),
    );
    assert!(forks.is_empty());
    assert!(beside.is_none());
    assert!(!ran.load(Ordering::SeqCst));
}

#[test]
fn wave_ranges_bounds_item_count_weight_and_overflow() {
    use super::wave_ranges;

    let empty: [u64; 0] = [];
    assert!(wave_ranges(&empty, 4, 10, |&w| w).next().is_none());

    let weights = [4_u64, 6, 5, 20, 3, 3, 3, 3];
    assert_eq!(
        wave_ranges(&weights, 3, 10, |&w| w).collect::<Vec<_>>(),
        vec![0..2, 2..3, 3..4, 4..7, 7..8]
    );

    let overflow = [u64::MAX - 1, 5_u64, 1_u64];
    assert_eq!(
        wave_ranges(&overflow, 4, u64::MAX, |&w| w).collect::<Vec<_>>(),
        vec![0..1, 1..3]
    );

    let zero_items = [1_u64, 2, 3];
    assert_eq!(
        wave_ranges(&zero_items, 0, 10, |&w| w).collect::<Vec<_>>(),
        vec![0..1, 1..2, 2..3]
    );
}

#[test]
fn fork_stream_with_shares_one_pool_and_preserves_in_order_parity() {
    let items: Vec<u64> = (1..=20).collect();
    let pool = worker_pool(8);
    let arena_serial = DecodeArena::new();
    let limits = policy(55, 1 << 20, 1 << 20, 8);
    let serial = DecodeContext::new(&arena_serial, &limits, DecodeDepth::Design);
    let expected: Vec<bool> = items
        .iter()
        .map(|&n| serial.charge_entities(n, "item").is_ok())
        .collect();

    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &limits, DecodeDepth::Design);
    let schedule = options(8, Some(100))
        .with_heavy_weight(15)
        .with_concurrent_heavy()
        .with_max_heavy_concurrent(2)
        .with_max_heavy_weight(35)
        .with_max_inflight_items(8);
    let mut seen_order = Vec::new();
    let mut got = Vec::new();
    ctx.fork_stream_with_pool(
        &pool,
        schedule,
        &items,
        |&w| w,
        &|local, &n| local.charge_entities(n, "item").ok().map(|()| n),
        |idx, forked| {
            seen_order.push(idx);
            match forked {
                Some(f) if ctx.commit_fork(&f) => got.push(true),
                _ => got.push(ctx.charge_entities(items[idx], "item").is_ok()),
            }
            true
        },
    );
    assert_eq!(seen_order, (0..items.len()).collect::<Vec<_>>());
    assert_eq!(got, expected);
    assert_eq!(ctx.budget.state(), serial.budget.state());
}

#[test]
fn fork_stream_with_overlaps_heavy_and_normal_items() {
    let pool = worker_pool(4);
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let weights = [40_u64, 1, 2, 3, 4];
    let started = Mutex::new((false, false));
    let cv = std::sync::Condvar::new();
    let schedule = options(4, Some(10))
        .with_heavy_weight(20)
        .with_concurrent_heavy()
        .with_max_heavy_concurrent(2)
        .with_max_heavy_weight(50)
        .with_max_inflight_items(5);
    let mut committed = Vec::new();
    ctx.fork_stream_with_pool(
        &pool,
        schedule,
        &weights,
        |&w| w,
        &|local, &w| {
            let is_heavy = w >= 20;
            let mut guard = started.lock().unwrap();
            if is_heavy {
                guard.0 = true;
            } else {
                guard.1 = true;
            }
            cv.notify_all();
            let (guard, timeout) = cv
                .wait_timeout_while(guard, Duration::from_secs(10), |s| !s.0 || !s.1)
                .unwrap();
            assert!(!timeout.timed_out(), "heavy and normal did not overlap");
            assert!(guard.0 && guard.1);
            local.charge_entities(w, "item").ok().map(|()| w)
        },
        |idx, forked| {
            let f = forked.expect("fork succeeded");
            assert!(ctx.commit_fork(&f));
            committed.push((idx, f.value));
            true
        },
    );
    assert_eq!(
        committed,
        weights.iter().copied().enumerate().collect::<Vec<_>>()
    );
    assert_eq!(entities(&ctx), weights.iter().sum::<u64>());
}

#[test]
fn fork_stream_with_cancels_remaining_items_when_consume_returns_false() {
    let pool = worker_pool(4);
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let items: Vec<usize> = (0..12).collect();
    let mut seen = Vec::new();
    let schedule = super::ForkSchedule::from(options(4, Some(100))).with_max_inflight_items(4);
    ctx.fork_stream_with_pool(
        &pool,
        schedule,
        &items,
        |_| 1,
        &|_, &item| Some(item),
        |idx, forked| {
            let f = forked.expect("fork succeeded");
            assert_eq!(f.value, idx);
            seen.push(idx);
            idx < 3
        },
    );
    assert_eq!(seen, vec![0, 1, 2, 3]);
}

#[test]
fn fork_stream_with_progresses_past_oversized_head_without_deadlock() {
    let pool = worker_pool(4);
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let weights = [80_u64, 10, 10, 48, 30, 10];
    let active_heavy = AtomicUsize::new(0);
    let active_heavy_w = AtomicU64::new(0);
    let max_overlap_w = AtomicU64::new(0);
    let schedule = options(4, Some(5))
        .with_heavy_weight(10)
        .with_concurrent_heavy()
        .with_max_heavy_concurrent(2)
        .with_max_heavy_weight(52)
        .with_max_inflight_items(6);
    let mut out = Vec::new();
    ctx.fork_stream_with_pool(
        &pool,
        schedule,
        &weights,
        |&w| w,
        &|_, &w| {
            let prev_c = active_heavy.fetch_add(1, Ordering::SeqCst);
            let prev_w = active_heavy_w.fetch_add(w, Ordering::SeqCst);
            if prev_c >= 1 {
                max_overlap_w.fetch_max(prev_w + w, Ordering::SeqCst);
            }
            std::thread::sleep(Duration::from_millis(5));
            active_heavy_w.fetch_sub(w, Ordering::SeqCst);
            active_heavy.fetch_sub(1, Ordering::SeqCst);
            Some(w)
        },
        |idx, forked| {
            out.push((idx, forked.expect("fork succeeded").value));
            true
        },
    );
    assert_eq!(out, weights.iter().copied().enumerate().collect::<Vec<_>>());
    assert!(
        max_overlap_w.into_inner() <= 52,
        "overlapping heavy items must stay within max_heavy_weight"
    );
}

#[test]
fn fork_stream_with_single_worker_runs_in_order_without_spawning() {
    let pool = worker_pool(4);
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let items = [1_u64, 2, 3, 4];
    let mut seen = Vec::new();
    let forked_calls = AtomicUsize::new(0);
    ctx.fork_stream_with_pool(
        &pool,
        options(1, None),
        &items,
        |&w| w,
        &|_, _| {
            forked_calls.fetch_add(1, Ordering::SeqCst);
            Some(())
        },
        |idx, forked| {
            assert!(forked.is_none());
            seen.push(idx);
            idx < 2
        },
    );
    assert_eq!(forked_calls.into_inner(), 0);
    assert_eq!(seen, vec![0, 1, 2]);
}
