// SPDX-License-Identifier: Apache-2.0
//! Independent evaluations across worker threads, committed in input order.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_ir::eval::admission::EvaluationAdmission;

pub(crate) fn dispatch<'a, T: Sync, R: Send, O: Send>(
    schedule: Schedule,
    admission: EvaluationAdmission<'a, 'a>,
    items: &[T],
    run: impl for<'c> Fn(EvaluationAdmission<'c, 'c>, &T) -> R + Sync,
    wrap: impl Fn(R) -> O + Sync,
    write: impl FnOnce(&'a DecodeContext<'a>, &[T]) -> Vec<O>,
    fallback: impl FnOnce() -> Vec<O>,
) -> Vec<O> {
    match admission {
        EvaluationAdmission::Write(context) => write(context, items),
        EvaluationAdmission::Standard => schedule.map(items.len(), |at| {
            wrap(run(EvaluationAdmission::Standard, &items[at]))
        }),
        _ => fallback(),
    }
}

pub(crate) fn map<T: Sync, R: Send>(
    schedule: Schedule,
    admission: EvaluationAdmission<'_, '_>,
    items: &[T],
    run: impl for<'a> Fn(EvaluationAdmission<'a, 'a>, &T) -> R + Sync,
) -> Vec<R> {
    dispatch(
        schedule,
        admission,
        items,
        &run,
        |value| value,
        |context, items| {
            context.map_ordered_with(schedule, items, |context, item| {
                run(EvaluationAdmission::Write(context), item)
            })
        },
        || items.iter().map(|item| run(admission, item)).collect(),
    )
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
    use cadmpeg_core::parallelism::Schedule;
    use cadmpeg_ir::eval::admission::EvaluationAdmission;

    fn charge(admission: EvaluationAdmission<'_, '_>, item: u64) -> Result<(), String> {
        let EvaluationAdmission::Write(context) = admission else {
            return Err("not a write session".to_owned());
        };
        context
            .charge_entities(item + 1, "an item's records")
            .map_err(|error| error.to_string())
    }

    fn charges(schedule: Schedule) -> (Vec<Result<(), String>>, bool) {
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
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
