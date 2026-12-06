// SPDX-License-Identifier: Apache-2.0
//! Decodes of planned binding steps, run in parallel ahead of the serial walk.

use super::{decode_record_refs, ParallelContainerPlan, ParallelStepPlan};
use crate::history_records::AsmHistoricalTopology;
use cadmpeg_asm::sab::Record;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeTrace};
use std::sync::atomic::{AtomicUsize, Ordering};

/// The inputs of one history-record decode, apart from its records.
pub(super) struct DecodeInputs<'i> {
    pub(super) bytes: &'i [u8],
    pub(super) header: Option<&'i cadmpeg_asm::kernel_header::KernelHeader>,
    pub(super) subtypes: &'i cadmpeg_asm::nurbs::toks::SubtypeTable,
}

type InputsIdentity = (
    *const u8,
    usize,
    Option<*const cadmpeg_asm::kernel_header::KernelHeader>,
    *const cadmpeg_asm::nurbs::toks::SubtypeTable,
);

impl DecodeInputs<'_> {
    fn identity(&self) -> InputsIdentity {
        (
            self.bytes.as_ptr(),
            self.bytes.len(),
            self.header.map(std::ptr::from_ref),
            std::ptr::from_ref(self.subtypes),
        )
    }
}

/// One record list of a plan: the full or input records, or the records of
/// a complex container decode.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Main,
    Container,
}

struct Decoded {
    step: usize,
    part: Part,
    topology: AsmHistoricalTopology,
    trace: DecodeTrace,
}

pub(super) struct Lookahead<'a> {
    plans: Vec<ParallelStepPlan<'a>>,
    workers: usize,
    /// The record count of one batch: as many workers as there are, each
    /// with the largest plan. `None` places no limit.
    batch_records: Option<usize>,
    /// Steps the serial walk has entered.
    entered: usize,
    /// The first plan that no batch has decoded.
    next: usize,
    /// The decode inputs of the batch in `ready`.
    inputs: Option<InputsIdentity>,
    ready: Vec<Decoded>,
}

impl<'a> Lookahead<'a> {
    /// `plans` are the plans of the first steps of the walk, in walk order.
    pub(super) fn new(plans: Vec<ParallelStepPlan<'a>>, workers: usize) -> Self {
        let largest = plans
            .iter()
            .map(ParallelStepPlan::work_cost)
            .max()
            .unwrap_or(0);
        Self {
            plans,
            workers,
            batch_records: largest.checked_mul(workers),
            entered: 0,
            next: 0,
            inputs: None,
            ready: Vec::new(),
        }
    }

    /// Enters the next step of the walk, and releases the decodes of the
    /// steps before it.
    pub(super) fn advance(&mut self) {
        self.entered += 1;
        let step = self.entered - 1;
        self.ready.retain(|decoded| decoded.step >= step);
    }

    /// The decode of `records` in the current step, if a batch has it and
    /// `ctx` accepts its trace.
    pub(super) fn take(
        &mut self,
        ctx: &DecodeContext<'_>,
        records: &[&Record],
        inputs: &DecodeInputs<'_>,
    ) -> Option<AsmHistoricalTopology> {
        let step = self.entered.checked_sub(1)?;
        if step >= self.plans.len() {
            return None;
        }
        if step >= self.next {
            self.decode_batch(ctx, step, inputs);
        }
        if self.inputs != Some(inputs.identity()) {
            return None;
        }
        let position = self.ready.iter().position(|decoded| {
            decoded.step == step
                && same_records(plan_records(&self.plans, step, decoded.part), records)
        })?;
        let decoded = self.ready.swap_remove(position);
        ctx.accept_trace(&decoded.trace).then_some(decoded.topology)
    }

    /// Decodes the plans from `first` on, up to one batch of records, on the
    /// worker threads. A decode that fails keeps no result; the serial walk
    /// repeats it.
    fn decode_batch(&mut self, ctx: &DecodeContext<'_>, first: usize, inputs: &DecodeInputs<'_>) {
        let mut end = first;
        let mut batch = Some(0_usize);
        while let Some(plan) = self.plans.get(end) {
            let next = batch.and_then(|batch| batch.checked_add(plan.work_cost()));
            let over = self
                .batch_records
                .is_some_and(|limit| next.is_none_or(|next| next > limit));
            if end > first && over {
                break;
            }
            batch = next;
            end += 1;
        }
        self.next = end;
        self.inputs = Some(inputs.identity());
        let mut jobs: Vec<(usize, Part)> = Vec::new();
        for step in first..end {
            jobs.push((step, Part::Main));
            if matches!(
                self.plans[step],
                ParallelStepPlan::Incremental {
                    container: ParallelContainerPlan::Complex { .. },
                    ..
                }
            ) {
                jobs.push((step, Part::Container));
            }
        }
        // Longest decodes first, so that the short ones fill the gaps.
        let plans = &self.plans;
        jobs.sort_by_key(|&(step, part)| std::cmp::Reverse(plan_records(plans, step, part).len()));
        let checkpoint = ctx.checkpoint();
        let cursor = AtomicUsize::new(0);
        let (jobs, cursor) = (&jobs, &cursor);
        let batches = crate::scoped::scope(|scope| {
            let handles: Vec<_> = (0..self.workers.min(jobs.len()))
                .map(|_| {
                    let checkpoint = checkpoint.clone();
                    scope.spawn(move || {
                        let mut decoded = Vec::new();
                        while let Some(&(step, part)) =
                            jobs.get(cursor.fetch_add(1, Ordering::Relaxed))
                        {
                            let arena = DecodeArena::new();
                            let local = checkpoint.resume(&arena);
                            if let Ok(Some(topology)) = decode_record_refs(
                                &local,
                                plan_records(plans, step, part),
                                inputs.bytes,
                                inputs.header,
                                inputs.subtypes,
                            ) {
                                decoded.push(Decoded {
                                    step,
                                    part,
                                    topology,
                                    trace: local.take_trace(),
                                });
                            }
                        }
                        decoded
                    })
                })
                .collect();
            handles
                .into_iter()
                .filter_map(|handle| handle.join().ok())
                .collect::<Vec<_>>()
        });
        self.ready.extend(batches.into_iter().flatten());
    }
}

fn same_records(left: &[&Record], right: &[&Record]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(left, right)| std::ptr::eq(*left, *right))
}

fn plan_records<'p, 'a>(
    plans: &'p [ParallelStepPlan<'a>],
    step: usize,
    part: Part,
) -> &'p [&'a Record] {
    match (&plans[step], part) {
        (
            ParallelStepPlan::Initial { records, .. }
            | ParallelStepPlan::ReplaceFull { records, .. },
            Part::Main,
        )
        | (
            ParallelStepPlan::Incremental {
                container: ParallelContainerPlan::Complex { records },
                ..
            },
            Part::Container,
        ) => records,
        (ParallelStepPlan::Incremental { input_records, .. }, Part::Main) => input_records,
        _ => &[],
    }
}
