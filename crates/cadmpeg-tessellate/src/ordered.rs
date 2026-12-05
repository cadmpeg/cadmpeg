// SPDX-License-Identifier: Apache-2.0
//! Independent evaluations across worker threads, committed in input order.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use cadmpeg_core::decode::{DecodeArena, DecodeTrace};
use cadmpeg_ir::eval::admission::EvaluationAdmission;

/// Time the items of one call run on the calling thread before the rest
/// start worker threads, so that a short call starts none.
const SERIAL_SPAN: Duration = Duration::from_millis(5);

/// `run` of each of `items`, in order, under `admission`.
///
/// Items run on the calling thread for [`SERIAL_SPAN`]. Under a write session
/// or standard admission the rest run on [`cadmpeg_core::parallelism`]
/// threads. A write item runs against its own
/// resumed copy of the session, and the session accepts the item's charges
/// in input order; from the first item whose charges it does not accept, the
/// items run again in order against the session. Every thread count gives
/// the same results.
pub(crate) fn map<T: Sync, R: Send>(
    admission: EvaluationAdmission<'_, '_>,
    items: &[T],
    run: impl for<'a> Fn(EvaluationAdmission<'a, 'a>, &T) -> R + Sync,
) -> Vec<R> {
    let started = Instant::now();
    let mut out = Vec::with_capacity(items.len());
    let mut items = items;
    while let Some((item, rest)) = items.split_first() {
        if started.elapsed() >= SERIAL_SPAN {
            break;
        }
        out.push(run(admission, item));
        items = rest;
    }
    let workers = cadmpeg_core::parallelism().min(items.len());
    let checkpoint = match admission {
        EvaluationAdmission::Write(context) if workers > 1 => Some(context.checkpoint()),
        EvaluationAdmission::Standard if workers > 1 => None,
        _ => {
            out.extend(items.iter().map(|item| run(admission, item)));
            return out;
        }
    };
    let next = AtomicUsize::new(0);
    let mut slots: Vec<Option<(R, Option<DecodeTrace>)>> =
        std::iter::repeat_with(|| None).take(items.len()).collect();
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let at = next.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = items.get(at) else {
                            break done;
                        };
                        let evaluated = match &checkpoint {
                            Some(checkpoint) => {
                                let arena = DecodeArena::new();
                                let context = checkpoint.resume(&arena);
                                let result = run(EvaluationAdmission::Write(&context), item);
                                (result, Some(context.take_trace()))
                            }
                            None => (run(EvaluationAdmission::Standard, item), None),
                        };
                        done.push((at, evaluated));
                    }
                })
            })
            .collect();
        for handle in handles {
            match handle.join() {
                Ok(done) => {
                    for (at, evaluated) in done {
                        slots[at] = Some(evaluated);
                    }
                }
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
    });
    let mut accepting = true;
    out.extend(items.iter().zip(slots).map(|(item, slot)| {
        if let (true, Some((result, trace))) = (accepting, slot) {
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
