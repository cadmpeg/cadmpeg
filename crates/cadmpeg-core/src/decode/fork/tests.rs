// SPDX-License-Identifier: Apache-2.0

use std::time::Duration;

use crate::parallelism::Schedule;
use crate::CodecError;

use super::super::{
    Companion, Companions, DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, ResourceLimit,
    ResourceLimits,
};

/// One resource operation of an item.
#[derive(Debug, Clone, Copy)]
enum Op {
    Entities(u64),
    Retain(u64),
    Expanded(u64),
    /// Enter this many nesting levels, then leave them.
    Nest(u64),
    /// Read the retained allowance and keep `bytes` when it affords them.
    Enrich(u64),
    /// Read the exact retained bytes available.
    Available,
    Optional(u64, u64),
    Input(u64),
}

/// What one operation returned.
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
            Op::Expanded(bytes) => charged(ctx.budget.charge_expanded(bytes, "item expansion")),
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

/// splitmix64.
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

/// Every result, the counters, the fuse and the address spaces a context
/// ends with.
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

/// An entity limit that refuses the charge of item `at`: every item
/// before it fits, item `at` does not.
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
fn forks_with_room_commit_every_item_in_order() {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let items: Vec<u64> = (0..64).collect();
    let committed = ctx.fork_prefix(8, &items, |ctx, &item| {
        ctx.charge_entities(item, "item entities").ok()?;
        ctx.retain_bytes(2 * item, "item bytes").ok()?;
        Some(item)
    });
    assert_eq!(committed, items);
    let state = ctx.budget.state();
    assert_eq!(
        (state.entities, state.retained),
        (items.iter().sum(), 2 * items.iter().sum::<u64>())
    );
}

/// Item `n` keeps `n + 1` entities: a fork that cannot draw them from the
/// pool does not commit, so the forks together never hold more than the
/// session had left.
#[test]
fn forks_draw_their_charges_from_one_pool() {
    let arena = DecodeArena::new();
    let limits = policy(10, 1 << 20, 1 << 20, 8);
    let ctx = DecodeContext::new(&arena, &limits, DecodeDepth::Design);
    let items: Vec<u64> = (0..16).collect();
    let committed = ctx.fork_prefix(16, &items, |ctx, &item| {
        ctx.charge_entities(item + 1, "item entities").ok()
    });
    // Items 0..=3 keep 1 + 2 + 3 + 4 = 10 entities; item 4 cannot.
    assert!(committed.len() <= 4);
    assert_eq!(
        ctx.budget.state().entities,
        (1..=u64::try_from(committed.len()).unwrap()).sum::<u64>()
    );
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
    fn open(&self, _: Option<&str>, path: &str, _: u64) -> Result<Companion, String> {
        Ok(Companion {
            id: path.to_owned(),
            bytes: vec![1, 2, 3],
        })
    }
}

/// A fork has no companion source: one that asks for a companion file
/// runs again on the session, which opens it.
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
