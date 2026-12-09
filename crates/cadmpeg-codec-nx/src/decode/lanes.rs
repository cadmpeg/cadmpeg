// SPDX-License-Identifier: Apache-2.0
//! Completion lanes run on worker threads and committed in lane order.
//!
//! A lane reads the model and shares two caches with the lanes after it: the
//! blend-frame cache of its [`LaneGeometryWork`] and a [`WaveCache`]. A cache
//! hit costs less work than the evaluation it replaces, so the cache state a
//! lane starts from can change its result. After the schedule's serial span,
//! each lane runs on a forked context of the decode session
//! ([`DecodeContext::fork_each`]) with empty caches that log each access.
//! Replaying those logs in lane order predicts the cache state each lane
//! meets; a lane whose lookups disagree with its prediction runs once more on
//! a fork, with the predicted values of the keys it looked up.
//! Lanes are committed in order: a lane is accepted when the shared caches
//! answer each of its logged lookups as its own caches did and the session
//! accepts the fork's operations ([`DecodeContext::commit_fork`]). Then the
//! lane would have run identically in order. Any other lane runs again in
//! order against the shared state; from the first fork the session does not
//! accept, every later lane does.

use super::blend::BlendSurfaceFrameCache;
use super::geometry_work::{GeometryWorkBudget, LaneGeometryWork};
use cadmpeg_core::decode::{DecodeContext, Forked, ResourceLimit};
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::{Point2, Point3};
use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

enum WaveCacheAccess<K> {
    Found(K, bool),
    Inserted(K),
}

/// Equality of every bit of a cached value.
pub(super) trait SameBits {
    fn same_bits(&self, other: &Self) -> bool;
}

impl SameBits for Option<Vec<(Point2, Point3)>> {
    fn same_bits(&self, other: &Self) -> bool {
        let bits = |(uv, point): &(Point2, Point3)| {
            [uv.u, uv.v, point.x, point.y, point.z].map(f64::to_bits)
        };
        match (self, other) {
            (Some(first), Some(second)) => {
                first.len() == second.len()
                    && first.iter().zip(second).all(|(a, b)| bits(a) == bits(b))
            }
            (first, second) => first.is_none() && second.is_none(),
        }
    }
}

/// Values that the lanes of one completion wave compute once per key.
pub(super) struct WaveCache<K, V> {
    values: BTreeMap<K, V>,
    log: Option<Vec<WaveCacheAccess<K>>>,
    /// The entries a recording cache started with.
    seeded: Vec<(K, V)>,
}

impl<K: Ord + Clone, V> WaveCache<K, V> {
    pub(super) fn new() -> Self {
        Self {
            values: BTreeMap::new(),
            log: None,
            seeded: Vec::new(),
        }
    }

    fn recording() -> Self {
        Self {
            values: BTreeMap::new(),
            log: Some(Vec::new()),
            seeded: Vec::new(),
        }
    }

    pub(super) fn contains_key(&mut self, key: &K) -> bool {
        let found = self.values.contains_key(key);
        if let Some(log) = &mut self.log {
            log.push(WaveCacheAccess::Found(key.clone(), found));
        }
        found
    }

    pub(super) fn get(&mut self, key: &K) -> Option<&V> {
        if let Some(log) = &mut self.log {
            log.push(WaveCacheAccess::Found(
                key.clone(),
                self.values.contains_key(key),
            ));
        }
        self.values.get(key)
    }

    pub(super) fn insert(&mut self, key: K, value: V) {
        if let Some(log) = &mut self.log {
            log.push(WaveCacheAccess::Inserted(key.clone()));
        }
        self.values.insert(key, value);
    }

    /// Applies the accesses of `recorded`, a cache that started empty or
    /// seeded, as [`super::blend::BlendSurfaceFrameCache::replay`] does.
    /// Returns the replaced values for [`Self::undo`].
    fn replay(&mut self, recorded: &mut Self) -> Option<Vec<(K, Option<V>)>>
    where
        V: SameBits,
    {
        if recorded.seeded.iter().any(|(key, value)| {
            self.values
                .get(key)
                .is_some_and(|held| !held.same_bits(value))
        }) {
            return None;
        }
        let mut undo = Vec::new();
        for access in recorded.log.take().unwrap_or_default() {
            match access {
                WaveCacheAccess::Found(key, found) => {
                    if self.values.contains_key(&key) != found {
                        self.undo(undo);
                        return None;
                    }
                }
                WaveCacheAccess::Inserted(key) => {
                    if let Some(value) = recorded.values.remove(&key) {
                        let previous = self.values.insert(key.clone(), value);
                        undo.push((key, previous));
                    }
                }
            }
        }
        Some(undo)
    }

    /// This cache's values, without a log, for [`Self::predict`].
    fn snapshot(&self) -> Self
    where
        V: Clone,
    {
        Self {
            values: self.values.clone(),
            log: None,
            seeded: Vec::new(),
        }
    }

    /// Applies the insertions of `recorded`, a cache that started empty, for
    /// the keys this cache does not hold, and returns whether each of its
    /// lookups found a value in this cache exactly when `recorded` found one.
    fn predict(&mut self, recorded: &Self) -> bool
    where
        V: Clone,
    {
        let mut consistent = true;
        for access in recorded.log.iter().flatten() {
            match access {
                WaveCacheAccess::Found(key, found) => {
                    consistent &= self.values.contains_key(key) == *found;
                }
                WaveCacheAccess::Inserted(key) => {
                    if let Some(value) = recorded.values.get(key) {
                        if !self.values.contains_key(key) {
                            self.values.insert(key.clone(), value.clone());
                        }
                    }
                }
            }
        }
        consistent
    }

    /// A cache that logs each access, holding this cache's values for the
    /// keys that `recorded` looks up. [`Self::replay`] of it refuses a cache
    /// that holds other bits for one of those keys.
    fn recording_seeded(&self, recorded: &Self) -> Self
    where
        V: Clone,
    {
        let mut seeded = Self::recording();
        for access in recorded.log.iter().flatten() {
            if let WaveCacheAccess::Found(key, _) = access {
                if let Some(value) = self.values.get(key) {
                    seeded.values.insert(key.clone(), value.clone());
                    seeded.seeded.push((key.clone(), value.clone()));
                }
            }
        }
        seeded
    }

    fn undo(&mut self, undo: Vec<(K, Option<V>)>) {
        for (key, previous) in undo.into_iter().rev() {
            match previous {
                Some(value) => {
                    self.values.insert(key, value);
                }
                None => {
                    self.values.remove(&key);
                }
            }
        }
    }
}

/// A lane run on a forked context, with the cache accesses that produced its
/// outcome. A failed run has no outcome: the lane then runs again in order.
struct Speculation<T, K, V> {
    outcome: Option<T>,
    blend: super::blend::BlendCacheLog,
    wave: WaveCache<K, V>,
}

/// What the in-order commit does with one fork.
enum Commit<T> {
    /// The fork's outcome, with its charges and cache accesses applied.
    Accepted(T),
    /// Run this item again in order.
    Rerun,
    /// The session does not accept the fork's operations: run this item and
    /// every later one in order.
    Stop,
}

/// Runs `attempt` for each lane and passes each outcome to `commit` in lane
/// order. The outcomes, the session's resource state and both caches are
/// those of running the lanes one after another; the first error ends the
/// run.
pub(super) fn complete_lanes_in_order<L, T, K, V>(
    lane_work: &LaneGeometryWork<'_>,
    wave_cache: &mut WaveCache<K, V>,
    lanes: &[L],
    attempt: impl Fn(&L, &LaneGeometryWork<'_>, &mut WaveCache<K, V>) -> Result<T, CodecError> + Sync,
    mut commit: impl FnMut(&L, T),
) -> Result<(), CodecError>
where
    L: Sync,
    T: Send,
    K: Ord + Clone + Send,
    V: Clone + Send + SameBits,
{
    let schedule = Schedule::default();
    let started = Instant::now();
    let mut first = 0;
    while first < lanes.len() && started.elapsed() < schedule.serial_span {
        let lane = &lanes[first];
        commit(lane, attempt(lane, lane_work, wave_cache)?);
        first += 1;
    }
    let lanes = &lanes[first..];
    let lane_limit = lane_work.lane_limit();
    let forks = lane_work
        .ctx
        .fork_each(schedule.workers, lanes, |fork, lane| {
            Some(speculate(
                fork,
                lane_limit,
                lane,
                BlendSurfaceFrameCache::recording(),
                WaveCache::recording(),
                &attempt,
            ))
        });
    let mut forks = Some(respeculate(lane_work, wave_cache, lanes, forks, &attempt).into_iter());
    for lane in lanes {
        let accepted = match forks.as_mut().and_then(Iterator::next) {
            Some(forked) => match accept(lane_work, wave_cache, forked) {
                Commit::Accepted(outcome) => Some(outcome),
                Commit::Rerun => None,
                Commit::Stop => {
                    forks = None;
                    None
                }
            },
            None => None,
        };
        let outcome = match accepted {
            Some(outcome) => outcome,
            None => attempt(lane, lane_work, wave_cache)?,
        };
        commit(lane, outcome);
    }
    Ok(())
}

/// Runs `lane` on `fork` with the recording caches `blend` and `wave`.
fn speculate<L, T, K, V>(
    fork: &DecodeContext<'_>,
    lane_limit: usize,
    lane: &L,
    blend: BlendSurfaceFrameCache,
    mut wave: WaveCache<K, V>,
    attempt: &impl Fn(&L, &LaneGeometryWork<'_>, &mut WaveCache<K, V>) -> Result<T, CodecError>,
) -> Speculation<T, K, V> {
    let work = LaneGeometryWork::recording(fork, lane_limit, blend);
    let outcome = attempt(lane, &work, &mut wave).ok();
    let blend = work.blend_frame_cache().borrow_mut().take_log();
    Speculation {
        outcome,
        blend,
        wave,
    }
}

/// Replays `speculations`, the runs of `lanes` from empty caches, in lane
/// order on copies of the shared caches. Each lane whose run failed or whose
/// lookups disagree with the copies runs again on a fork, with the values
/// the copies hold for the keys it looked up. Returns the speculations with
/// those runs in place.
fn respeculate<L, T, K, V>(
    lane_work: &LaneGeometryWork<'_>,
    wave_cache: &WaveCache<K, V>,
    lanes: &[L],
    mut speculations: Vec<Forked<Speculation<T, K, V>>>,
    attempt: &(impl Fn(&L, &LaneGeometryWork<'_>, &mut WaveCache<K, V>) -> Result<T, CodecError> + Sync),
) -> Vec<Forked<Speculation<T, K, V>>>
where
    L: Sync,
    T: Send,
    K: Ord + Clone + Send,
    V: Clone + Send,
{
    let mut blend = lane_work.blend_frame_cache().borrow().snapshot();
    let mut wave = wave_cache.snapshot();
    let mut seeded = Vec::new();
    for (index, forked) in speculations.iter().enumerate() {
        let speculation = &forked.value;
        let blend_seed = blend.recording_seeded(&speculation.blend);
        let wave_seed = wave.recording_seeded(&speculation.wave);
        let consistent = blend.predict(&speculation.blend) & wave.predict(&speculation.wave);
        if !consistent || speculation.outcome.is_none() {
            seeded.push((index, Mutex::new(Some((blend_seed, wave_seed)))));
        }
    }
    let lane_limit = lane_work.lane_limit();
    let reruns = lane_work.ctx.fork_each(
        Schedule::default().workers,
        &seeded,
        |fork, (index, seed)| {
            let (blend, wave) = seed.lock().unwrap_or_else(PoisonError::into_inner).take()?;
            Some(speculate(
                fork,
                lane_limit,
                &lanes[*index],
                blend,
                wave,
                attempt,
            ))
        },
    );
    for ((index, _), rerun) in seeded.iter().zip(reruns) {
        speculations[*index] = rerun;
    }
    speculations
}

/// An evaluation run on a forked context with a fresh budget of the shared
/// budget's remainder, with what it charged and the cache accesses that
/// produced its outcome. A failed run has no outcome: the item then runs
/// again in order.
struct Evaluation<T> {
    outcome: Option<T>,
    blend: super::blend::BlendCacheLog,
    consumed: usize,
    exhausted: bool,
}

/// Runs `attempt` for each item against `budget` and returns the outcomes in
/// item order. The outcomes, the session's resource state, `budget` and its
/// blend-frame cache are those of running the items one after another; the
/// first error ends the run.
///
/// A fork runs an item with a budget of the shared budget's remainder when
/// the forks start. Work reaches an evaluation only through charges that
/// succeed or fail, so an item whose fork budget was never exhausted runs
/// identically in order when the shared budget can still pay what it
/// charged. Such an item is accepted when, in addition, the shared
/// blend-frame cache answers its logged lookups as the fork's did and the
/// session accepts the fork's operations. Any other item runs again in
/// order.
pub(super) fn evaluate_in_order<I, T>(
    budget: &GeometryWorkBudget<'_>,
    items: &[I],
    attempt: impl Fn(&I, &GeometryWorkBudget<'_>) -> Result<T, ResourceLimit> + Sync,
) -> Result<Vec<T>, ResourceLimit>
where
    I: Sync,
    T: Send,
{
    let schedule = Schedule::default();
    let started = Instant::now();
    let mut outcomes = Vec::with_capacity(items.len());
    while outcomes.len() < items.len() && started.elapsed() < schedule.serial_span {
        outcomes.push(attempt(&items[outcomes.len()], budget)?);
    }
    let items = &items[outcomes.len()..];
    let forks = if budget.exhausted() {
        Vec::new()
    } else {
        let limit = budget.remaining();
        budget.ctx.fork_each(schedule.workers, items, |fork, item| {
            let work = GeometryWorkBudget::recording(fork, limit);
            let outcome = attempt(item, &work).ok();
            let blend = work.blend_frame_cache().borrow_mut().take_log();
            Some(Evaluation {
                outcome,
                blend,
                consumed: work.consumed(),
                exhausted: work.exhausted(),
            })
        })
    };
    let mut forks = Some(forks.into_iter());
    for item in items {
        let accepted = match forks.as_mut().and_then(Iterator::next) {
            Some(forked) => match accept_evaluation(budget, forked) {
                Commit::Accepted(outcome) => Some(outcome),
                Commit::Rerun => None,
                Commit::Stop => {
                    forks = None;
                    None
                }
            },
            None => None,
        };
        outcomes.push(match accepted {
            Some(outcome) => outcome,
            None => attempt(item, budget)?,
        });
    }
    Ok(outcomes)
}

/// Commits an evaluation's charges, cache accesses and fork operations when
/// running it in order against the shared state would have done the same.
fn accept_evaluation<T>(
    budget: &GeometryWorkBudget<'_>,
    mut forked: Forked<Evaluation<T>>,
) -> Commit<T> {
    let Some(outcome) = forked.value.outcome.take() else {
        return Commit::Rerun;
    };
    let Evaluation {
        ref blend,
        consumed,
        exhausted,
        ..
    } = forked.value;
    if exhausted || budget.exhausted() || budget.remaining() < consumed {
        return Commit::Rerun;
    }
    let blend_cache = budget.blend_frame_cache();
    let Some(blend_undo) = blend_cache.borrow_mut().replay(blend) else {
        return Commit::Rerun;
    };
    if !budget.ctx.commit_fork(&forked) {
        blend_cache.borrow_mut().undo(blend_undo);
        return Commit::Stop;
    }
    let charged = budget.charge_by(consumed);
    debug_assert!(
        charged,
        "the shared budget pays what it was checked to afford"
    );
    Commit::Accepted(outcome)
}

/// Commits a speculation's cache accesses and fork operations when the
/// shared state answers them as the speculation's own state did.
fn accept<T, K: Ord + Clone, V: SameBits>(
    lane_work: &LaneGeometryWork<'_>,
    wave_cache: &mut WaveCache<K, V>,
    mut forked: Forked<Speculation<T, K, V>>,
) -> Commit<T> {
    let Some(outcome) = forked.value.outcome.take() else {
        return Commit::Rerun;
    };
    let blend_cache = lane_work.blend_frame_cache();
    let Some(blend_undo) = blend_cache.borrow_mut().replay(&forked.value.blend) else {
        return Commit::Rerun;
    };
    let Some(wave_undo) = wave_cache.replay(&mut forked.value.wave) else {
        blend_cache.borrow_mut().undo(blend_undo);
        return Commit::Rerun;
    };
    if !lane_work.ctx.commit_fork(&forked) {
        wave_cache.undo(wave_undo);
        blend_cache.borrow_mut().undo(blend_undo);
        return Commit::Stop;
    }
    Commit::Accepted(outcome)
}

#[cfg(test)]
mod tests {
    use super::{complete_lanes_in_order, evaluate_in_order, SameBits, WaveCache};
    use crate::decode::geometry_work::{GeometryWorkBudget, LaneGeometryWork};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use std::time::{Duration, Instant};

    impl SameBits for usize {
        fn same_bits(&self, other: &Self) -> bool {
            self == other
        }
    }

    impl SameBits for () {
        fn same_bits(&self, (): &Self) -> bool {
            true
        }
    }

    #[test]
    fn lanes_commit_the_outcomes_of_running_in_order() {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("empty input opens a session");
        let work = LaneGeometryWork::from_context(&ctx, 1);
        let lanes: Vec<usize> = (0..200).collect();
        // Each lane takes long enough that the schedule leaves its serial
        // span, and each reads the value the first lane of its key stored.
        let attempt =
            |lane: &usize, _: &LaneGeometryWork<'_>, cache: &mut WaveCache<usize, usize>| {
                let started = Instant::now();
                while started.elapsed() < Duration::from_micros(200) {}
                let key = lane % 7;
                if !cache.contains_key(&key) {
                    cache.insert(key, *lane);
                }
                Ok(cache.get(&key).copied())
            };
        let mut committed = Vec::new();
        let mut cache = WaveCache::new();
        complete_lanes_in_order(&work, &mut cache, &lanes, attempt, |lane, first| {
            committed.push((*lane, first));
        })
        .expect("no lane fails");
        let expected: Vec<_> = lanes.iter().map(|lane| (*lane, Some(lane % 7))).collect();
        assert_eq!(committed, expected);
        for key in 0..7 {
            assert_eq!(cache.get(&key), Some(&key));
        }
    }

    #[test]
    fn the_first_failing_lane_ends_the_run() {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("empty input opens a session");
        let work = LaneGeometryWork::from_context(&ctx, 1);
        let lanes: Vec<usize> = (0..100).collect();
        let attempt = |lane: &usize, _: &LaneGeometryWork<'_>, _: &mut WaveCache<usize, ()>| {
            let started = Instant::now();
            while started.elapsed() < Duration::from_micros(200) {}
            if *lane % 40 == 39 {
                Err(cadmpeg_core::CodecError::malformed(format_args!(
                    "lane {lane}"
                )))
            } else {
                Ok(*lane)
            }
        };
        let mut committed = Vec::new();
        let error =
            complete_lanes_in_order(&work, &mut WaveCache::new(), &lanes, attempt, |_, lane| {
                committed.push(lane);
            })
            .expect_err("lane 39 fails");
        assert_eq!(committed, (0..39).collect::<Vec<_>>());
        assert!(error.to_string().contains("lane 39"));
    }

    #[test]
    fn lanes_that_read_a_mispredicted_value_run_again_in_order() {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("empty input opens a session");
        let work = LaneGeometryWork::from_context(&ctx, 1);
        let lanes: Vec<usize> = (0..300).collect();
        // The first lane of each key stores a value that depends on whether
        // the previous key is stored, so a run from an empty cache stores
        // another value than the run in order does.
        let attempt =
            |lane: &usize, _: &LaneGeometryWork<'_>, cache: &mut WaveCache<usize, usize>| {
                let started = Instant::now();
                while started.elapsed() < Duration::from_micros(200) {}
                let key = lane / 10;
                let previous = key
                    .checked_sub(1)
                    .is_some_and(|key| cache.contains_key(&key));
                if !cache.contains_key(&key) {
                    cache.insert(key, lane * 2 + usize::from(previous));
                }
                Ok(cache.get(&key).copied())
            };
        let mut serial = WaveCache::new();
        let expected: Vec<_> = lanes
            .iter()
            .map(|lane| {
                (
                    *lane,
                    attempt(lane, &work, &mut serial).expect("no lane fails"),
                )
            })
            .collect();
        let mut committed = Vec::new();
        let mut cache = WaveCache::new();
        complete_lanes_in_order(&work, &mut cache, &lanes, attempt, |lane, value| {
            committed.push((*lane, value));
        })
        .expect("no lane fails");
        assert_eq!(committed, expected);
    }

    #[test]
    fn evaluations_charge_the_shared_budget_as_in_order() {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("empty input opens a session");
        let items: Vec<usize> = (0..200).collect();
        // Each item charges one unit per step and stops at the first refused
        // charge; the shared budget runs out partway through the items.
        let attempt = |item: &usize, budget: &GeometryWorkBudget<'_>| {
            let started = Instant::now();
            while started.elapsed() < Duration::from_micros(200) {}
            let steps = 1 + item % 5;
            Ok((0..steps).take_while(|_| budget.charge()).count())
        };
        let limit = 300;
        let serial = GeometryWorkBudget::from_context(&ctx, limit);
        let expected: Vec<usize> = items
            .iter()
            .map(|item| attempt(item, &serial).expect("no item fails"))
            .collect();
        let shared = GeometryWorkBudget::from_context(&ctx, limit);
        let outcomes = evaluate_in_order(&shared, &items, attempt).expect("no item fails");
        assert_eq!(outcomes, expected);
        assert_eq!(shared.exhausted(), serial.exhausted());
        assert_eq!(shared.remaining(), serial.remaining());
    }
}
