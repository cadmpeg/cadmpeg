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

use std::collections::{HashSet, VecDeque};
use std::panic::AssertUnwindSafe;
use std::sync::{Condvar, Mutex, PoisonError};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeTrace};
use cadmpeg_core::CodecError;

use super::state::{Applied, RegionRecords, State};
use crate::document::Topology;
use crate::native::view::NativeView;
use crate::report::check::{Check, Finding};
use crate::validate::nested_finding;
use crate::validate::topology::nested;

/// The rules of one topology on the resolved states of one validation pass.
pub(super) struct StateRules<'c, 'd> {
    ctx: &'c DecodeContext<'d>,
    document: NativeView<'c>,
}

/// The findings of the rules on the records a change reaches, in the base
/// and in the state.
struct Compared {
    inherited: Vec<Finding>,
    found: Vec<Finding>,
}

impl Compared {
    /// The rules on `region`: builds only the state topology first and
    /// materializes the base topology only if the state reports findings.
    fn of_region(
        ctx: &DecodeContext<'_>,
        document: NativeView<'_>,
        region: &RegionRecords<'_>,
        caches: bool,
        schedule: Option<cadmpeg_core::parallelism::Schedule>,
    ) -> Result<Self, CodecError> {
        let rules = nested::NestRules::All { caches };
        let found = nested::check_with_schedule(
            ctx,
            document,
            region.state_topology(),
            None,
            rules,
            schedule,
        )?;
        let inherited = if found.is_empty() {
            Vec::new()
        } else {
            nested::check_with_schedule(
                ctx,
                document,
                region.base_topology(),
                None,
                rules,
                schedule,
            )?
        };
        Ok(Self { inherited, found })
    }

    /// The rules on `base` and on `now`. With `caches`, the state's status
    /// is `Current` and its procedural curves are compared with their solved
    /// carriers (Caches, K2).
    fn of(
        ctx: &DecodeContext<'_>,
        document: NativeView<'_>,
        (base, now): (Topology, Topology),
        caches: bool,
        schedule: Option<cadmpeg_core::parallelism::Schedule>,
    ) -> Result<Self, CodecError> {
        let rules = nested::NestRules::All { caches };
        let found = nested::check_with_schedule(ctx, document, now, None, rules, schedule)?;
        let inherited = if found.is_empty() {
            Vec::new()
        } else {
            nested::check_with_schedule(ctx, document, base, None, rules, schedule)?
        };
        Ok(Self { inherited, found })
    }

    /// Whether a rule stopped at its work limit in either state.
    fn limited(&self) -> bool {
        self.inherited.iter().chain(&self.found).any(|finding| {
            finding.rule == crate::rule_name!("eval.model-carrier-evaluations-reached-local-work")
        })
    }

    /// Reports against `holder` each finding of the state that the base does
    /// not have.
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

/// The region of one record, sent to a worker.
struct Job<'a> {
    sent: usize,
    at: usize,
    holder: &'a str,
    caches: bool,
    region: RegionRecords<'a>,
}

/// What a worker read of one job, with the context operations it made:
/// none where the rules stopped at their work limit, failed, or panicked.
struct Done {
    sent: usize,
    at: usize,
    findings: Option<Vec<Finding>>,
    trace: DecodeTrace,
}

fn run_job(
    checkpoint: &cadmpeg_core::decode::DecodeCheckpoint,
    document: NativeView<'_>,
    job: &Job<'_>,
) -> Done {
    let arena = DecodeArena::new();
    let ctx = checkpoint.resume(&arena);
    let serial_schedule = cadmpeg_core::parallelism::Schedule {
        workers: 1,
        ..cadmpeg_core::parallelism::Schedule::default()
    };
    let compared = std::panic::catch_unwind(AssertUnwindSafe(|| {
        Compared::of_region(
            &ctx,
            document,
            &job.region,
            job.caches,
            Some(serial_schedule),
        )
    }))
    .ok()
    .and_then(Result::ok);
    let findings = compared.and_then(|compared| {
        if compared.limited() {
            None
        } else {
            let mut reported = Vec::new();
            compared.report(job.holder, &mut reported);
            Some(reported)
        }
    });
    Done {
        sent: job.sent,
        at: job.at,
        findings,
        trace: ctx.take_trace(),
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

/// Where a walk sends the change of each record it checks.
pub(super) struct Checks<'s, 'c, 'd, 'a> {
    rules: &'s StateRules<'c, 'd>,
    /// The workers' queue; none when the rules run on the calling thread.
    queue: Option<WorkerQueue<'s, 'a>>,
    sent: usize,
    /// The findings of each record, by its index.
    found: &'s mut [Vec<Finding>],
}

impl<'a> Checks<'_, '_, '_, 'a> {
    /// Checks the rules on `state` against the record `at`, which `holder`
    /// names, where `applied` is what its delta changed. The rules read the
    /// records that the change reaches through references, in the base and in
    /// the state; where a rule reports that it stopped at its work limit, they
    /// read both states whole. With `caches`, the state's status is `Current`
    /// and its procedural curves are compared with their solved carriers
    /// (Caches, K2).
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
                &region,
                caches,
                Some(serial_schedule),
            )?;
            if compared.limited() {
                let whole = state.whole_topologies(applied);
                compared = Compared::of(rules.ctx, rules.document, whole, caches, None)?;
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
        self.sent += 1;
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

    /// Runs `walk`, which sends each record it checks to [`Checks::check`],
    /// and returns what `walk` returns. The findings of the rules on each
    /// record go to `found`, by the record's index. Up to `workers` threads
    /// run the rules; with fewer than two, or where the pass on workers stops
    /// at a work limit or fails, `walk` runs again with the rules on the
    /// calling thread.
    pub(super) fn run<'a, T>(
        &self,
        workers: usize,
        found: &mut [Vec<Finding>],
        mut walk: impl FnMut(&mut Checks<'_, 'c, 'd, 'a>) -> Result<T, CodecError>,
    ) -> Result<T, CodecError> {
        // resource-cap: MAX_WORKERS = N
        const MAX_WORKERS: usize = 4;
        let workers = workers.min(MAX_WORKERS).min(found.len());
        if workers >= 2 {
            if let Some(walked) = self.on_workers(workers, found, &mut walk) {
                return Ok(walked);
            }
        }
        let mut checks = Checks {
            rules: self,
            queue: None,
            sent: 0,
            found,
        };
        walk(&mut checks)
    }

    /// [`Self::run`] with the rules on `workers - 1` threads beside the walk;
    /// none where the pass must run on the calling thread.
    fn on_workers<'a, T>(
        &self,
        workers: usize,
        found: &mut [Vec<Finding>],
        walk: &mut impl FnMut(&mut Checks<'_, 'c, 'd, 'a>) -> Result<T, CodecError>,
    ) -> Option<T> {
        let checkpoint = self.ctx.checkpoint();
        let document = self.document;
        let shared = SharedQueue::new(workers);
        let all_done = Mutex::new(Vec::new());
        #[cfg(test)]
        let cap = crate::test_support::evaluation_work::EVALUATION_CAP.with(std::cell::Cell::get);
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
        let walked = cadmpeg_core::parallelism::join_pool(workers - 1, &drain, || {
            let walked = {
                let _close = CloseOnDrop(&shared);
                let mut checks = Checks {
                    rules: self,
                    queue: Some(WorkerQueue {
                        shared: &shared,
                        checkpoint: &checkpoint,
                        inline_done: Vec::new(),
                    }),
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
        let walked = walked.ok()?;
        let mut done = all_done
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner);
        if done.iter().any(|done| done.findings.is_none()) {
            return None;
        }
        done.sort_by_key(|done| done.sent);
        if !done.iter().all(|done| self.ctx.accept_trace(&done.trace)) {
            return None;
        }
        for done in done {
            if let Some(mut reported) = done.findings {
                found[done.at].append(&mut reported);
            }
        }
        Some(walked)
    }
}

#[cfg(test)]
mod tests;
