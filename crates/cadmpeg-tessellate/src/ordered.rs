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
