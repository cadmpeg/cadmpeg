// SPDX-License-Identifier: Apache-2.0
//! Independent writer items across worker threads, committed in item order.

use std::cell::Cell;

use cadmpeg_core::decode::{DecodeArena, DecodeContext};
use cadmpeg_core::parallelism::{Ordered, Schedule};
use cadmpeg_core::CodecError;

/// `run` of each of `items` under `ctx`, in item order, through the first
/// that fails.
///
/// Items run on the calling thread for the serial span of `schedule`, and
/// the rest on its worker threads. A worker item runs against its own
/// resumed copy of `ctx`, and `ctx` accepts the item's charges in item
/// order; from the first item whose charges it does not accept, the items
/// run again in order against `ctx`. The results, and the charges and
/// refusal `ctx` holds afterwards, are those of running the items in order
/// on the calling thread and stopping at the first failure.
pub(super) fn map_until_error<T: Sync, R: Send>(
    schedule: Schedule,
    ctx: &DecodeContext<'_>,
    items: &[T],
    run: impl Fn(&DecodeContext<'_>, &T) -> Result<R, CodecError> + Sync,
) -> Vec<Result<R, CodecError>> {
    let failed = Cell::new(false);
    let Ordered { serial, parallel } = schedule.ordered(
        items.len(),
        |at| {
            if failed.get() {
                return None;
            }
            let result = run(ctx, &items[at]);
            failed.set(result.is_err());
            Some(result)
        },
        || (!failed.get()).then(|| ctx.checkpoint()),
        |checkpoint, at| {
            let arena = DecodeArena::new();
            let local = checkpoint.resume(&arena);
            let result = run(&local, &items[at]);
            (result, local.take_trace())
        },
    );
    let mut out = serial.into_iter().flatten().collect::<Vec<_>>();
    let mut accepting = true;
    for (at, (result, trace)) in (out.len()..).zip(parallel) {
        accepting = accepting && ctx.accept_trace(&trace);
        let result = if accepting {
            result
        } else {
            run(ctx, &items[at])
        };
        let stop = result.is_err();
        out.push(result);
        if stop {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
    use cadmpeg_core::parallelism::Schedule;
    use cadmpeg_core::CodecError;

    /// Item `n` charges `n + 1` entities; item 13 fails without a charge.
    fn charge(ctx: &DecodeContext<'_>, item: u64) -> Result<u64, CodecError> {
        if item == 13 {
            return Err(CodecError::NotImplemented("item 13".into()));
        }
        ctx.charge_entities(item + 1, "an item's records")?;
        Ok(item)
    }

    /// Each item's result, then whether one more entity is admitted.
    fn charges(schedule: Schedule, max_entities: u64) -> (Vec<Result<u64, String>>, bool) {
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = max_entities;
        let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
        let items = (0..24).collect::<Vec<u64>>();
        let results =
            super::map_until_error(schedule, &ctx, &items, |ctx, item| charge(ctx, *item))
                .into_iter()
                .map(|result| result.map_err(|error| error.to_string()))
                .collect();
        (results, ctx.charge_entities(1, "one more").is_ok())
    }

    /// Workers that run every item give the results, charges and refusal of
    /// the calling thread running the items in order through the first
    /// failure, whether that failure is a refusal or another error.
    #[test]
    fn workers_give_the_serial_results_through_the_first_failure() {
        // Items 0..=9 charge 1 + 2 + … + 10 = 55 entities; item 10 is refused.
        // Items 0..=12 charge 91 entities; item 13 fails on its own.
        for (max_entities, ran) in [(60, 11), (100, 14)] {
            let serial = charges(
                Schedule {
                    serial_span: Duration::MAX,
                    workers: 1,
                },
                max_entities,
            );
            assert_eq!(serial.0.len(), ran);
            assert!(serial.0[..ran - 1].iter().all(Result::is_ok));
            assert!(serial.0[ran - 1].is_err());
            for workers in [2, 4, 8] {
                let parallel = charges(
                    Schedule {
                        serial_span: Duration::ZERO,
                        workers,
                    },
                    max_entities,
                );
                assert_eq!(
                    parallel, serial,
                    "{workers} workers, {max_entities} entities"
                );
            }
        }
    }
}
