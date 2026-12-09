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

use std::collections::HashSet;
use std::panic::AssertUnwindSafe;
use std::sync::{mpsc, Mutex};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeTrace};
use cadmpeg_core::CodecError;

use super::state::{Applied, State};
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
    /// The rules on `base` and on `now`. With `caches`, the state's status
    /// is `Current` and its procedural curves are compared with their solved
    /// carriers (Caches, K2).
    fn of(
        ctx: &DecodeContext<'_>,
        document: NativeView<'_>,
        (base, now): (Topology, Topology),
        caches: bool,
    ) -> Result<Self, CodecError> {
        let rules = nested::NestRules::All { caches };
        Ok(Self {
            inherited: nested::check(ctx, document, base, None, rules)?,
            found: nested::check(ctx, document, now, None, rules)?,
        })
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
    region: (Topology, Topology),
}

/// What a worker read of one job, with the context operations it made:
/// none where the rules failed or panicked.
struct Done<'a> {
    sent: usize,
    at: usize,
    holder: &'a str,
    compared: Option<Compared>,
    trace: DecodeTrace,
}

/// Where a walk sends the change of each record it checks.
pub(super) struct Checks<'s, 'c, 'd, 'a> {
    rules: &'s StateRules<'c, 'd>,
    /// The workers' queue; none when the rules run on the calling thread.
    queue: Option<mpsc::SyncSender<Job<'a>>>,
    sent: usize,
    /// Whether a region was sent after every worker stopped.
    lost: bool,
    /// The findings of each record, by its index.
    found: Vec<Vec<Finding>>,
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
        state: &State<'a>,
        applied: &Applied<'a>,
        holder: &'a str,
        caches: bool,
    ) -> Result<(), CodecError> {
        if applied.base.is_empty() {
            return Ok(());
        }
        let rules = self.rules;
        let region = state.region_topologies(rules.ctx, applied)?;
        let Some(queue) = &self.queue else {
            let mut compared = Compared::of(rules.ctx, rules.document, region, caches)?;
            if compared.limited() {
                let whole = state.whole_topologies(applied);
                compared = Compared::of(rules.ctx, rules.document, whole, caches)?;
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
        self.lost |= queue.send(job).is_err();
        Ok(())
    }
}

impl<'c, 'd> StateRules<'c, 'd> {
    pub(super) const fn new(ctx: &'c DecodeContext<'d>, document: NativeView<'c>) -> Self {
        Self { ctx, document }
    }

    /// Runs `walk` over `records` records, which sends each record it checks
    /// to [`Checks::check`], and returns what `walk` returns with the
    /// findings of the rules on each record, by its index. Up to `workers`
    /// threads run the rules; with fewer than two, or where the pass on
    /// workers stops at a work limit or fails, `walk` runs again with the
    /// rules on the calling thread.
    pub(super) fn run<'a, T>(
        &self,
        records: usize,
        workers: usize,
        mut walk: impl FnMut(&mut Checks<'_, 'c, 'd, 'a>) -> Result<T, CodecError>,
    ) -> Result<(T, Vec<Vec<Finding>>), CodecError> {
        let workers = workers.min(records);
        if workers >= 2 {
            if let Some(run) = self.on_workers(records, workers, &mut walk) {
                return Ok(run);
            }
        }
        let mut checks = Checks {
            rules: self,
            queue: None,
            sent: 0,
            lost: false,
            found: vec![Vec::new(); records],
        };
        let walked = walk(&mut checks)?;
        Ok((walked, checks.found))
    }

    /// [`Self::run`] with the rules on `workers - 1` threads beside the walk;
    /// none where the pass must run on the calling thread.
    fn on_workers<'a, T>(
        &self,
        records: usize,
        workers: usize,
        walk: &mut impl FnMut(&mut Checks<'_, 'c, 'd, 'a>) -> Result<T, CodecError>,
    ) -> Option<(T, Vec<Vec<Finding>>)> {
        let checkpoint = self.ctx.checkpoint();
        let document = self.document;
        let (queue, jobs) = mpsc::sync_channel::<Job<'a>>(workers);
        let jobs = Mutex::new(jobs);
        #[cfg(test)]
        let cap = crate::test_support::evaluation_work::EVALUATION_CAP.with(std::cell::Cell::get);
        let (walked, done) = std::thread::scope(|scope| {
            let handles: Vec<_> = (1..workers)
                .map(|_| {
                    let (checkpoint, jobs) = (&checkpoint, &jobs);
                    scope.spawn(move || {
                        #[cfg(test)]
                        crate::test_support::evaluation_work::EVALUATION_CAP
                            .with(|slot| slot.set(cap));
                        let mut done = Vec::new();
                        loop {
                            let job = match jobs.lock() {
                                Ok(jobs) => jobs.recv(),
                                Err(_) => break,
                            };
                            let Ok(job) = job else {
                                break;
                            };
                            let arena = DecodeArena::new();
                            let ctx = checkpoint.resume(&arena);
                            let compared = std::panic::catch_unwind(AssertUnwindSafe(|| {
                                Compared::of(&ctx, document, job.region, job.caches)
                            }))
                            .ok()
                            .and_then(Result::ok);
                            done.push(Done {
                                sent: job.sent,
                                at: job.at,
                                holder: job.holder,
                                compared,
                                trace: ctx.take_trace(),
                            });
                        }
                        done
                    })
                })
                .collect();
            let mut checks = Checks {
                rules: self,
                queue: Some(queue),
                sent: 0,
                lost: false,
                found: Vec::new(),
            };
            let walked = walk(&mut checks);
            let complete = !checks.lost;
            drop(checks);
            let done: Option<Vec<Done<'a>>> = handles
                .into_iter()
                .map(|handle| handle.join().ok())
                .try_fold(Vec::new(), |mut all, done| {
                    all.extend(done?);
                    Some(all)
                });
            (walked, done.filter(|_| complete))
        });
        let walked = walked.ok()?;
        let mut done = done?;
        if done
            .iter()
            .any(|done| done.compared.as_ref().is_none_or(Compared::limited))
        {
            return None;
        }
        done.sort_by_key(|done| done.sent);
        if !done.iter().all(|done| self.ctx.accept_trace(&done.trace)) {
            return None;
        }
        let mut found = vec![Vec::new(); records];
        for done in done {
            if let Some(compared) = done.compared {
                compared.report(done.holder, &mut found[done.at]);
            }
        }
        Some((walked, found))
    }
}

#[cfg(test)]
mod tests;
