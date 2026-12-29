// SPDX-License-Identifier: Apache-2.0
//! Test-only charge probes and decode contexts. Normal builds contain no
//! probe state or calls.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicUsize, Ordering};

use super::{
    DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, ResourceDimension, ResourceLimits,
};

/// A service-policy decode context for a test that creates native records
/// without reading a source file.
#[must_use]
pub fn service_decode_context() -> DecodeContext<'static> {
    let arena = Box::leak(Box::new(DecodeArena::new()));
    DecodeContext::new(arena, &DecodePolicy::service(), DecodeDepth::Design)
}

/// A desktop-policy decode context, the session of a write under the default
/// limits, for a test that reads in memory under those limits.
pub fn desktop_decode_context() -> DecodeContext<'static> {
    let arena = Box::leak(Box::new(DecodeArena::new()));
    DecodeContext::new(arena, &DecodePolicy::desktop(), DecodeDepth::Design)
}

/// Run `run` in a decode session over `root` under `policy`.
///
/// # Panics
///
/// Panics when `policy` refuses `root`.
#[allow(clippy::expect_used)]
pub fn with_decode_context<T>(
    root: &[u8],
    policy: &DecodePolicy,
    run: impl FnOnce(&DecodeContext<'_>) -> T,
) -> T {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(root, &arena, policy).expect("test root is admitted");
    run(&ctx)
}

/// [`with_decode_context`] under the service policy after `adjust` edits it.
pub fn with_decode_context_over<T>(
    root: &[u8],
    adjust: impl FnOnce(&mut DecodePolicy),
    run: impl FnOnce(&DecodeContext<'_>) -> T,
) -> T {
    let mut policy = DecodePolicy::service();
    adjust(&mut policy);
    with_decode_context(root, &policy, run)
}

#[derive(Debug)]
struct Target {
    dimension: ResourceDimension,
    operation: String,
    skip: usize,
    peak: u64,
}

#[derive(Debug)]
struct Recording {
    dimension: ResourceDimension,
    operation: String,
    charged: u64,
}

static TARGET_ACTIVE: AtomicUsize = AtomicUsize::new(0);
static RECORDING_ACTIVE: AtomicUsize = AtomicUsize::new(0);
static WORK_ACTIVE: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static TARGET: RefCell<Option<Target>> = const { RefCell::new(None) };
    static RECORDING: RefCell<Option<Recording>> = const { RefCell::new(None) };
    static WORK: Cell<Option<u64>> = const { Cell::new(None) };
}

#[derive(Debug)]
struct RestoreTarget(Option<Target>);

impl Drop for RestoreTarget {
    fn drop(&mut self) {
        TARGET.with(|target| *target.borrow_mut() = self.0.take());
        TARGET_ACTIVE.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Refuse a named charge at a new budget boundary, one unit below its need.
///
/// `skip` counts matching boundaries admitted before probing. A charge is
/// reachable by a normal ceiling only when its need exceeds all earlier needs
/// in this dimension. Released storage can make later needs smaller.
/// Only budgets whose selected policy ceiling is `u64::MAX` participate.
/// Fixture setup with a separate fixed policy keeps its normal behavior.
///
/// The probe can only lower a policy ceiling. It affects this thread until
/// `run` returns or unwinds; nested probes restore the outer target. Tests
/// must repeat the decode with the discovered policy ceiling and no probe.
pub fn at_charge<T>(
    dimension: ResourceDimension,
    operation: &str,
    skip: usize,
    run: impl FnOnce() -> T,
) -> T {
    with_target(
        Some(Target {
            dimension,
            operation: operation.to_owned(),
            skip,
            peak: 0,
        }),
        run,
    )
}

/// Run `run` and return its result with the amount charged to `dimension`
/// under `operation`.
///
/// Use this to prove that a route charges a named allocation when released
/// storage keeps that charge below an earlier peak, so no ceiling can make it
/// the refusing charge. Nested recordings restore the outer recording.
pub fn charged_at<T>(
    dimension: ResourceDimension,
    operation: &str,
    run: impl FnOnce() -> T,
) -> (T, u64) {
    RECORDING_ACTIVE.fetch_add(1, Ordering::Relaxed);
    let previous = RECORDING.with(|recording| {
        recording.replace(Some(Recording {
            dimension,
            operation: operation.to_owned(),
            charged: 0,
        }))
    });
    let guard = RestoreRecording(previous);
    let result = run();
    let charged = RECORDING.with(|recording| {
        recording
            .borrow()
            .as_ref()
            .map_or(0, |recording| recording.charged)
    });
    drop(guard);
    (result, charged)
}

#[derive(Debug)]
struct RestoreRecording(Option<Recording>);

impl Drop for RestoreRecording {
    fn drop(&mut self) {
        RECORDING.with(|recording| *recording.borrow_mut() = self.0.take());
        RECORDING_ACTIVE.fetch_sub(1, Ordering::Relaxed);
    }
}

pub(super) fn record_charge(dimension: ResourceDimension, operation: &str, amount: u64) {
    if RECORDING_ACTIVE.load(Ordering::Relaxed) == 0 {
        return;
    }
    RECORDING.with(|recording| {
        if let Some(recording) = recording.borrow_mut().as_mut() {
            if recording.dimension == dimension && recording.operation == operation {
                if let Some(total) = recording.charged.checked_add(amount) {
                    recording.charged = total;
                }
            }
        }
    });
}

/// Run `run` and return its result with the work units charged to every
/// [`WorkBudget`](super::WorkBudget) on this thread.
///
/// A charge counts once, at the counter that made it, even when a charging
/// slice also debits its ancestors; [`WorkBudget::consume_child`](super::WorkBudget::consume_child)
/// transfers count nothing. Nested recordings add to the outer recording.
pub fn work_charged<T>(run: impl FnOnce() -> T) -> (T, u64) {
    WORK_ACTIVE.fetch_add(1, Ordering::Relaxed);
    let outer = WORK.with(|work| work.replace(Some(0)));
    let guard = RestoreWork(outer);
    let result = run();
    let charged = WORK.with(|work| work.get().unwrap_or(0));
    drop(guard);
    (result, charged)
}

#[derive(Debug)]
struct RestoreWork(Option<u64>);

impl Drop for RestoreWork {
    fn drop(&mut self) {
        let inner = WORK.with(|work| work.get().unwrap_or(0));
        let outer = self.0.map(|outer| outer.saturating_add(inner));
        WORK.with(|work| work.set(outer));
        WORK_ACTIVE.fetch_sub(1, Ordering::Relaxed);
    }
}

pub(super) fn record_work(work: usize) {
    if WORK_ACTIVE.load(Ordering::Relaxed) == 0 {
        return;
    }
    WORK.with(|recorded| {
        if let Some(total) = recorded.get() {
            let work = u64::try_from(work).unwrap_or(u64::MAX);
            recorded.set(Some(total.saturating_add(work)));
        }
    });
}

/// What a decode session has charged in each dimension, and its current
/// recursion depth.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourceUsage {
    /// Input bytes.
    pub input: u64,
    /// Decompressed bytes.
    pub decompressed: u64,
    /// Retained output bytes.
    pub retained: u64,
    /// Entities.
    pub entities: u64,
    /// The recursion depth now held.
    pub depth: u64,
}

impl DecodeContext<'_> {
    /// What this session has charged, for a test that compares two decodes
    /// of one input.
    #[must_use]
    pub fn usage(&self) -> ResourceUsage {
        let state = self.budget.state();
        ResourceUsage {
            input: state.input,
            decompressed: state.decompressed,
            retained: state.retained,
            entities: state.entities,
            depth: state.depth,
        }
    }
}

/// Run a normal policy check while suspending any enclosing charge probe.
/// The outer probe is restored when `run` returns or unwinds.
pub fn without_probe<T>(run: impl FnOnce() -> T) -> T {
    with_target(None, run)
}

fn with_target<T>(replacement: Option<Target>, run: impl FnOnce() -> T) -> T {
    TARGET_ACTIVE.fetch_add(1, Ordering::Relaxed);
    let previous = TARGET.with(|target| target.replace(replacement));
    let guard = RestoreTarget(previous);
    let result = run();
    drop(guard);
    result
}

pub(super) fn charge_limit(
    limits: &ResourceLimits,
    dimension: ResourceDimension,
    operation: &str,
    used: u64,
    additional: u64,
) -> Option<u64> {
    if additional == 0 || TARGET_ACTIVE.load(Ordering::Relaxed) == 0 {
        return None;
    }
    TARGET.with(|target| {
        let mut target = target.borrow_mut();
        let target = target.as_mut()?;
        if target.dimension != dimension {
            return None;
        }
        let ceiling = match dimension {
            ResourceDimension::InputBytes => limits.max_input_bytes,
            ResourceDimension::DecompressedBytes => limits.max_decompressed_bytes_total,
            ResourceDimension::RetainedBytes => limits.max_retained_bytes,
            ResourceDimension::Entities => limits.max_entities,
            ResourceDimension::RecursionDepth => limits.max_recursion_depth,
        };
        if ceiling != u64::MAX {
            return None;
        }
        let need = used.checked_add(additional)?;
        if need <= target.peak {
            return None;
        }
        target.peak = need;
        if target.operation != operation {
            return None;
        }
        if target.skip > 0 {
            target.skip -= 1;
            return None;
        }
        need.checked_sub(1)
    })
}

#[cfg(test)]
mod tests {
    use super::{at_charge, charged_at, without_probe, work_charged};
    use crate::decode::budget::DecodeBudget;
    use crate::decode::{DecodePolicy, ResourceDimension, ResourceLimit, WorkBudget};

    fn entity_probe_policy() -> DecodePolicy {
        let mut policy = DecodePolicy::desktop();
        policy.limits.max_entities = u64::MAX;
        policy
    }

    fn run(policy: DecodePolicy) -> Result<(), ResourceLimit> {
        let limit = |error| match error {
            crate::CodecError::ResourceLimit(limit) => limit,
            other => panic!("expected a resource refusal: {other:?}"),
        };
        let budget = DecodeBudget::new(policy, 0);
        budget
            .charge_for(crate::decode::budget::Charge::Entities, 2, "before")
            .map_err(limit)?;
        budget
            .charge_for(crate::decode::budget::Charge::Entities, 0, "target")
            .map_err(limit)?;
        budget
            .charge_for(crate::decode::budget::Charge::Entities, 2, "target")
            .map_err(limit)
    }

    #[test]
    fn probe_matches_normal_policy_refusal() {
        let found = at_charge(ResourceDimension::Entities, "target", 0, || {
            run(entity_probe_policy())
        })
        .expect_err("target is probed");
        assert_eq!(
            (found.operation, found.used, found.additional),
            ("target", 2, 2)
        );
        let mut policy = DecodePolicy::desktop();
        policy.limits.max_entities = found.used + found.additional - 1;
        assert_eq!(run(policy), Err(found));
        assert!(run(entity_probe_policy()).is_ok());
    }

    #[test]
    fn probes_are_suspended_and_restored() {
        at_charge(ResourceDimension::Entities, "target", 0, || {
            assert!(without_probe(|| run(entity_probe_policy())).is_ok());
            assert!(run(entity_probe_policy()).is_err());
        });
        assert!(run(entity_probe_policy()).is_ok());
    }

    #[test]
    fn work_recording_counts_each_charge_once() {
        let root = WorkBudget::new(10);
        let ((), outer) = work_charged(|| {
            let child = root.charging_slice(5);
            let ((), inner) = work_charged(|| assert!(child.charge_by(2)));
            assert_eq!(inner, 2);
            let detached = root.child_slice(3);
            assert!(detached.charge_by(3));
            assert!(root.consume_child(&detached).is_ok());
            assert!(!child.charge_by(4));
        });
        assert_eq!(outer, 5);
        assert_eq!(root.consumed(), 5);
    }

    #[test]
    fn recording_sums_matching_charges() {
        let (result, charged) = charged_at(ResourceDimension::Entities, "target", || {
            run(entity_probe_policy())
        });
        assert_eq!(result, Ok(()));
        assert_eq!(charged, 2);
    }
}
