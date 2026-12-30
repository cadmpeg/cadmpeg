// SPDX-License-Identifier: Apache-2.0
//! The rules of one `Topology` on a resolved state (part 10, Coincidence:
//! every `Topology` of a document is checked at its `tolerances`). The
//! state's records are checked as the geometry of a document of their own, by
//! the checks that the current geometry runs.
//!
//! A finding is reported once along a chain, against the record whose delta
//! makes it: a finding that the base state also has is the base's, which the
//! base record reports, or the current-geometry checks do.
//!
//! Worker threads run the rules on each record's region while the walk reads
//! the next region. A pass in which the rules stop at their work limit or
//! fail runs again on the calling thread, which reads the whole state there.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{HashSet, VecDeque};
use std::panic::AssertUnwindSafe;
use std::sync::{Condvar, Mutex, PoisonError};

use cadmpeg_core::decode::{DecodeContext, DecodeTrace};
use cadmpeg_core::CodecError;

use crate::validate::nested_finding;
use crate::validate::topology::nested;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::document::native_view::NativeView;
use cadmpeg_ir::queries::states::state::{Applied, RegionRecords, State};
use cadmpeg_ir::report::check::{Check, Finding};

pub(super) struct StateRules<'c, 'd> {
    ctx: &'c DecodeContext<'d>,
    document: NativeView<'c>,
}

struct Compared {
    inherited: Vec<Finding>,
    found: Vec<Finding>,
}

impl Compared {
    /// The rules on `now`, and on `base` only where the state has findings,
    /// so a clean state never builds its base. With `caches`, the state's
    /// status is `Current` and its procedural curves are compared with their
    /// solved carriers (Caches, K2).
    fn of(
        ctx: &DecodeContext<'_>,
        document: NativeView<'_>,
        base: impl FnOnce() -> Topology,
        now: Topology,
        caches: bool,
        schedule: Option<cadmpeg_core::parallelism::Schedule>,
    ) -> Result<Self, CodecError> {
        Self::evaluate(ctx, document, base, now, (caches, false), schedule)
    }

    fn of_region(
        ctx: &DecodeContext<'_>,
        document: NativeView<'_>,
        base: impl FnOnce() -> Topology,
        now: Topology,
        caches: bool,
        schedule: Option<cadmpeg_core::parallelism::Schedule>,
    ) -> Result<Self, CodecError> {
        Self::evaluate(ctx, document, base, now, (caches, true), schedule)
    }

    fn evaluate(
        ctx: &DecodeContext<'_>,
        document: NativeView<'_>,
        base: impl FnOnce() -> Topology,
        now: Topology,
        (caches, skip_base_on_limit): (bool, bool),
        schedule: Option<cadmpeg_core::parallelism::Schedule>,
    ) -> Result<Self, CodecError> {
        let rules = nested::NestRules::All { caches };
        let check =
            |topology| nested::check_with_schedule(ctx, document, topology, None, rules, schedule);
        let found = check(now)?;
        let inherited = if found.is_empty() || (skip_base_on_limit && has_work_limit(&found)) {
            Vec::new()
        } else {
            check(base())?
        };
        Ok(Self { inherited, found })
    }

    fn limited(&self) -> bool {
        has_work_limit(&self.inherited) || has_work_limit(&self.found)
    }

    fn report(self, holder: &str, findings: &mut Vec<Finding>) {
        let inherited: HashSet<&Finding> = self.inherited.iter().collect();
        findings.extend(
            self.found
                .into_iter()
                .filter(|finding| !inherited.contains(finding))
                .map(|finding| nested_finding(finding, Check::Design, holder, "resolved state")),
        );
    }
}

fn has_work_limit(findings: &[Finding]) -> bool {
    findings.iter().any(|finding| {
        finding.rule == cadmpeg_ir::rule_name!("eval.model-carrier-evaluations-reached-local-work")
    })
}

struct Job<'a> {
    sent: usize,
    at: usize,
    holder: &'a str,
    caches: bool,
    region: RegionRecords<'a>,
}

enum DoneOutcome {
    Ok(Vec<Finding>),
    Limited,
    Failed,
}

struct Done {
    sent: usize,
    at: usize,
    outcome: DoneOutcome,
    trace: DecodeTrace,
}

fn run_job(
    checkpoint: &cadmpeg_core::decode::DecodeCheckpoint,
    document: NativeView<'_>,
    job: &Job<'_>,
) -> Done {
    let serial_schedule = cadmpeg_core::parallelism::Schedule {
        workers: 1,
        ..cadmpeg_core::parallelism::Schedule::default()
    };
    let mut limited = false;
    let (result, reported, trace) = crate::validate::run_detached(checkpoint, |ctx, reported| {
        let compared = std::panic::catch_unwind(AssertUnwindSafe(|| {
            Compared::of_region(
                ctx,
                document,
                || job.region.base_topology(),
                job.region.state_topology(),
                job.caches,
                Some(serial_schedule),
            )
        }));
        match compared {
            Ok(Ok(compared)) => {
                if compared.limited() {
                    limited = true;
                } else {
                    compared.report(job.holder, reported);
                }
                Ok(())
            }
            Ok(Err(error)) => Err(error),
            Err(_) => Err(CodecError::malformed("state topology worker panicked")),
        }
    });
    let outcome = match result {
        Ok(()) if limited => DoneOutcome::Limited,
        Ok(()) => DoneOutcome::Ok(reported),
        Err(_) => DoneOutcome::Failed,
    };
    Done {
        sent: job.sent,
        at: job.at,
        outcome,
        trace,
    }
}

#[derive(Default)]
struct JobQueue<'a> {
    jobs: VecDeque<Job<'a>>,
    closed: bool,
}

struct SharedQueue<'a> {
    state: Mutex<JobQueue<'a>>,
    not_empty: Condvar,
    capacity: usize,
}

impl<'a> SharedQueue<'a> {
    fn new(capacity: usize) -> Self {
        Self {
            state: Mutex::default(),
            not_empty: Condvar::new(),
            capacity,
        }
    }

    fn try_push(&self, job: Job<'a>) -> Option<Job<'a>> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.closed || state.jobs.len() >= self.capacity {
            return Some(job);
        }
        state.jobs.push_back(job);
        drop(state);
        self.not_empty.notify_one();
        None
    }

    fn pop(&self) -> Option<Job<'a>> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(job) = state.jobs.pop_front() {
                return Some(job);
            }
            if state.closed {
                return None;
            }
            state = self
                .not_empty
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn close(&self) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .closed = true;
        self.not_empty.notify_all();
    }
}

struct CloseOnDrop<'q, 'a>(&'q SharedQueue<'a>);

impl Drop for CloseOnDrop<'_, '_> {
    fn drop(&mut self) {
        self.0.close();
    }
}

struct WorkerQueue<'q, 'a> {
    shared: &'q SharedQueue<'a>,
    checkpoint: &'q cadmpeg_core::decode::DecodeCheckpoint,
    inline_done: Vec<Done>,
}

pub(super) struct Checks<'s, 'c, 'd, 'a> {
    rules: &'s StateRules<'c, 'd>,
    queue: Option<WorkerQueue<'s, 'a>>,
    only: Option<&'s HashSet<usize>>,
    sent: usize,
    found: &'s mut [Vec<Finding>],
}

impl<'a> Checks<'_, '_, '_, 'a> {
    pub(super) fn check(
        &mut self,
        at: usize,
        state: &mut State<'a>,
        applied: &Applied,
        holder: &'a str,
        caches: bool,
    ) -> Result<(), CodecError> {
        if applied.is_empty() {
            return Ok(());
        }
        if let Some(only) = self.only {
            if !only.contains(&at) {
                return Ok(());
            }
            let (base, now) = state.whole_topologies(applied);
            let compared = Compared::of(
                self.rules.ctx,
                self.rules.document,
                || base,
                now,
                caches,
                None,
            )?;
            compared.report(holder, &mut self.found[at]);
            return Ok(());
        }
        let rules = self.rules;
        let region = state.region_records(applied);
        let Some(worker_queue) = &mut self.queue else {
            let serial_schedule = cadmpeg_core::parallelism::Schedule {
                workers: 1,
                ..cadmpeg_core::parallelism::Schedule::default()
            };
            let mut compared = Compared::of_region(
                rules.ctx,
                rules.document,
                || region.base_topology(),
                region.state_topology(),
                caches,
                Some(serial_schedule),
            )?;
            if compared.limited() {
                let (base, now) = state.whole_topologies(applied);
                compared = Compared::of(rules.ctx, rules.document, || base, now, caches, None)?;
            }
            compared.report(holder, &mut self.found[at]);
            return Ok(());
        };
        let job = Job {
            sent: self.sent,
            at,
            holder,
            caches,
            region,
        };
        if let Some(next) = self.sent.checked_add(1_usize) {
            self.sent = next;
        }
        if let Some(job) = worker_queue.shared.try_push(job) {
            worker_queue
                .inline_done
                .push(run_job(worker_queue.checkpoint, rules.document, &job));
        }
        Ok(())
    }
}

impl<'c, 'd> StateRules<'c, 'd> {
    pub(super) const fn new(ctx: &'c DecodeContext<'d>, document: NativeView<'c>) -> Self {
        Self { ctx, document }
    }

    pub(super) fn run<'a, T>(
        &self,
        workers: usize,
        found: &mut [Vec<Finding>],
        mut walk: impl FnMut(&mut Checks<'_, 'c, 'd, 'a>) -> Result<T, CodecError>,
    ) -> Result<T, CodecError> {
        // resource-cap: MAX_WORKERS = N
        const MAX_WORKERS: usize = 12;
        let workers = workers.min(MAX_WORKERS).min(found.len());
        if workers >= 2 {
            match self.on_workers(workers, found, &mut walk) {
                WorkerOutcome::Done(walked) => return Ok(walked),
                WorkerOutcome::Partial(_walked, failed) => {
                    let mut checks = Checks {
                        rules: self,
                        queue: None,
                        only: Some(&failed),
                        sent: 0,
                        found,
                    };
                    return walk(&mut checks);
                }
                WorkerOutcome::Fallback => {}
            }
        }
        let mut checks = Checks {
            rules: self,
            queue: None,
            only: None,
            sent: 0,
            found,
        };
        walk(&mut checks)
    }

    fn on_workers<'a, T>(
        &self,
        workers: usize,
        found: &mut [Vec<Finding>],
        walk: &mut impl FnMut(&mut Checks<'_, 'c, 'd, 'a>) -> Result<T, CodecError>,
    ) -> WorkerOutcome<T> {
        let checkpoint = self.ctx.checkpoint();
        let document = self.document;
        let shared = SharedQueue::new(workers);
        let all_done = Mutex::new(Vec::new());
        #[cfg(test)]
        let cap =
            cadmpeg_ir::test_support::evaluation_work::EVALUATION_CAP.with(std::cell::Cell::get);
        let drain = || {
            #[cfg(test)]
            let _restore_cap = crate::validate::EvaluationCapGuard::install(cap);
            let mut done = Vec::new();
            while let Some(job) = shared.pop() {
                done.push(run_job(&checkpoint, document, &job));
            }
            if !done.is_empty() {
                all_done
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .append(&mut done);
            }
        };
        let extra_workers = workers.checked_sub(1_usize).map_or(0_usize, |w| w);
        let walked = cadmpeg_core::parallelism::join_pool(extra_workers, &drain, || {
            let walked = {
                let _close = CloseOnDrop(&shared);
                let mut checks = Checks {
                    rules: self,
                    queue: Some(WorkerQueue {
                        shared: &shared,
                        checkpoint: &checkpoint,
                        inline_done: Vec::new(),
                    }),
                    only: None,
                    sent: 0,
                    found: &mut [],
                };
                let walked = walk(&mut checks);
                let inline_done = checks
                    .queue
                    .map_or_else(Vec::new, |worker_queue| worker_queue.inline_done);
                if !inline_done.is_empty() {
                    all_done
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .extend(inline_done);
                }
                walked
            };
            drain();
            walked
        });
        let Ok(walked) = walked else {
            return WorkerOutcome::Fallback;
        };
        let mut done = all_done
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner);
        done.sort_by_key(|done| done.sent);
        if done
            .iter()
            .any(|done| matches!(done.outcome, DoneOutcome::Failed))
        {
            return WorkerOutcome::Fallback;
        }
        if !done
            .iter()
            .filter(|done| matches!(done.outcome, DoneOutcome::Ok(_)))
            .all(|done| self.ctx.accept_trace(&done.trace))
        {
            return WorkerOutcome::Fallback;
        }
        let mut limited = HashSet::new();
        for done in done {
            match done.outcome {
                DoneOutcome::Ok(mut reported) => found[done.at].append(&mut reported),
                DoneOutcome::Limited => {
                    limited.insert(done.at);
                }
                DoneOutcome::Failed => return WorkerOutcome::Fallback,
            }
        }
        if limited.is_empty() {
            WorkerOutcome::Done(walked)
        } else {
            WorkerOutcome::Partial(walked, limited)
        }
    }
}

enum WorkerOutcome<T> {
    Done(T),
    Partial(T, HashSet<usize>),
    Fallback,
}

#[cfg(test)]
mod tests;
