// SPDX-License-Identifier: Apache-2.0
//! Independent evaluations across worker threads, committed in input order.

use cadmpeg_core::decode::{DecodeArena, DecodeTrace};
use cadmpeg_core::parallelism::{Ordered, Schedule};
use cadmpeg_ir::eval::admission::EvaluationAdmission;

/// `run` of each of `items`, in order, under `admission`.
///
/// Items run on the calling thread for the serial span of `schedule`. Under
/// a write session or standard admission the rest run on its worker threads.
/// A write item runs against its own resumed copy of the session, and the
/// session accepts the item's charges in input order; from the first item
/// whose charges it does not accept, the items run again in order against
/// the session. Every schedule gives the same results.
pub(crate) fn map<T: Sync, R: Send>(
    schedule: Schedule,
    admission: EvaluationAdmission<'_, '_>,
    items: &[T],
    run: impl for<'a> Fn(EvaluationAdmission<'a, 'a>, &T) -> R + Sync,
) -> Vec<R> {
    let Ordered {
        serial: mut out,
        parallel,
    } = schedule.ordered(
        items.len(),
        |at| run(admission, &items[at]),
        || match admission {
            EvaluationAdmission::Write(context) => Some(Some(context.checkpoint())),
            EvaluationAdmission::Standard => Some(None),
            _ => None,
        },
        |checkpoint, at| -> (R, Option<DecodeTrace>) {
            let Some(checkpoint) = checkpoint else {
                return (run(EvaluationAdmission::Standard, &items[at]), None);
            };
            let arena = DecodeArena::new();
            let context = checkpoint.resume(&arena);
            let result = run(EvaluationAdmission::Write(&context), &items[at]);
            (result, Some(context.take_trace()))
        },
    );
    let rest = &items[out.len()..];
    let mut accepting = true;
    out.extend(rest.iter().zip(parallel).map(|(item, (result, trace))| {
        if accepting {
            accepting = match (admission, trace) {
                (EvaluationAdmission::Write(context), Some(trace)) => context.accept_trace(&trace),
                _ => true,
            };
            if accepting {
                return result;
            }
        }
        run(admission, item)
    }));
    out
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
    use cadmpeg_core::parallelism::Schedule;
    use cadmpeg_ir::eval::admission::EvaluationAdmission;

    /// Item `n` charges `n + 1` entities to its write session.
    fn charge(admission: EvaluationAdmission<'_, '_>, item: u64) -> Result<(), String> {
        let EvaluationAdmission::Write(context) = admission else {
            return Err("not a write session".to_owned());
        };
        context
            .charge_entities(item + 1, "an item's records")
            .map_err(|error| error.to_string())
    }

    /// Each item's charge result, then whether one more entity is admitted.
    fn charges(schedule: Schedule) -> (Vec<Result<(), String>>, bool) {
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        // Items 0..=9 charge 1 + 2 + … + 10 = 55 entities; item 10 is refused.
        policy.limits.max_entities = 60;
        let context = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
        let items: Vec<u64> = (0..24).collect();
        let results = super::map(
            schedule,
            EvaluationAdmission::Write(&context),
            &items,
            |admission: EvaluationAdmission<'_, '_>, item: &u64| charge(admission, *item),
        );
        (results, context.charge_entities(1, "one more").is_ok())
    }

    /// Workers that run every item give the charges and refusals of the
    /// calling thread running them in order.
    #[test]
    fn workers_commit_each_items_charges_in_input_order() {
        let serial = charges(Schedule {
            serial_span: Duration::MAX,
            workers: 1,
        });
        assert_eq!(serial.0.iter().filter(|result| result.is_ok()).count(), 10);
        assert!(!serial.1);
        for workers in [2, 4, 8] {
            let parallel = charges(Schedule {
                serial_span: Duration::ZERO,
                workers,
            });
            assert_eq!(parallel, serial, "{workers} workers");
        }
    }
}
