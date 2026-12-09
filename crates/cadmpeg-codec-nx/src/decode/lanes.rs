// SPDX-License-Identifier: Apache-2.0
//! Completion lanes run on worker threads and committed in lane order.
//!
//! A lane reads the model and shares two caches with the lanes after it: the
//! blend-frame cache of its [`LaneGeometryWork`] and a [`WaveCache`]. A cache
//! hit costs less work than the evaluation it replaces, so the cache state a
//! lane starts from can change its result. A worker runs a lane against a
//! checkpoint of the decode session and empty caches that log each access.
//! Replaying those logs in lane order predicts the cache state each lane
//! meets; a lane whose lookups disagree with its prediction runs once more on
//! a worker, with the predicted values of the keys it looked up.
//! Lanes are committed in order: a lane is accepted when the shared caches
//! answer each of its logged lookups as its own caches did and the session
//! accepts its resource trace. Then the lane would have run identically in
//! order. Any other lane runs again in order against the shared state.

use super::blend::BlendSurfaceFrameCache;
use super::geometry_work::{GeometryWorkBudget, LaneGeometryWork};
use cadmpeg_core::decode::{DecodeArena, DecodeCheckpoint, DecodeTrace, ResourceLimit};
use cadmpeg_core::parallelism::{Ordered, Schedule};
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::{Point2, Point3};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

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
    fn replay(&mut self, mut recorded: Self) -> Option<Vec<(K, Option<V>)>>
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

/// A lane run against a session checkpoint, with the resource trace and the
/// cache accesses that produced its outcome.
struct Speculation<T, K, V> {
    outcome: Result<T, CodecError>,
    trace: DecodeTrace,
    blend: super::blend::BlendCacheLog,
    wave: WaveCache<K, V>,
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
    let ctx = lane_work.ctx;
    let lane_limit = lane_work.lane_limit();
    let stopped = Cell::new(false);
    let Ordered { serial, parallel } = Schedule::default().ordered(
        lanes.len(),
        |index| {
            if stopped.get() {
                return None;
            }
            let outcome = attempt(&lanes[index], lane_work, wave_cache);
            stopped.set(outcome.is_err());
            Some(outcome)
        },
        || (!stopped.get()).then(|| ctx.checkpoint()),
        |checkpoint, index| {
            speculate(
                checkpoint,
                lane_limit,
                &lanes[index],
                BlendSurfaceFrameCache::recording(),
                WaveCache::recording(),
                &attempt,
            )
        },
    );
    let first = serial.len();
    for (lane, outcome) in lanes.iter().zip(serial) {
        let Some(outcome) = outcome else {
            break;
        };
        commit(lane, outcome?);
    }
    let parallel = respeculate(lane_work, wave_cache, &lanes[first..], parallel, &attempt);
    for (lane, speculation) in lanes[first..].iter().zip(parallel) {
        let outcome = match accept(lane_work, wave_cache, speculation) {
            Some(outcome) => outcome,
            None => attempt(lane, lane_work, wave_cache)?,
        };
        commit(lane, outcome);
    }
    Ok(())
}

/// Runs `lane` against `checkpoint` with the recording caches `blend` and
/// `wave`.
fn speculate<L, T, K, V>(
    checkpoint: &DecodeCheckpoint,
    lane_limit: usize,
    lane: &L,
    blend: BlendSurfaceFrameCache,
    mut wave: WaveCache<K, V>,
    attempt: &impl Fn(&L, &LaneGeometryWork<'_>, &mut WaveCache<K, V>) -> Result<T, CodecError>,
) -> Speculation<T, K, V> {
    let arena = DecodeArena::new();
    let worker = checkpoint.resume(&arena);
    let work = LaneGeometryWork::recording(&worker, lane_limit, blend);
    let outcome = attempt(lane, &work, &mut wave);
    let blend = work.blend_frame_cache().borrow_mut().take_log();
    Speculation {
        outcome,
        trace: worker.take_trace(),
        blend,
        wave,
    }
}

/// Replays `speculations`, the runs of `lanes` from empty caches, in lane
/// order on copies of the shared caches. Each lane whose run failed or whose
/// lookups disagree with the copies runs again on a worker, with the values
/// the copies hold for the keys it looked up. Returns the speculations with
/// those runs in place.
fn respeculate<L, T, K, V>(
    lane_work: &LaneGeometryWork<'_>,
    wave_cache: &WaveCache<K, V>,
    lanes: &[L],
    mut speculations: Vec<Speculation<T, K, V>>,
    attempt: &(impl Fn(&L, &LaneGeometryWork<'_>, &mut WaveCache<K, V>) -> Result<T, CodecError> + Sync),
) -> Vec<Speculation<T, K, V>>
where
    L: Sync,
    T: Send,
    K: Ord + Clone + Send,
    V: Clone + Send,
{
    let mut blend = lane_work.blend_frame_cache().borrow().snapshot();
    let mut wave = wave_cache.snapshot();
    let mut seeded = Vec::new();
    for (index, speculation) in speculations.iter().enumerate() {
        let blend_seed = blend.recording_seeded(&speculation.blend);
        let wave_seed = wave.recording_seeded(&speculation.wave);
        let consistent = blend.predict(&speculation.blend) & wave.predict(&speculation.wave);
        if !consistent || speculation.outcome.is_err() {
            seeded.push((index, Mutex::new(Some((blend_seed, wave_seed)))));
        }
    }
    if seeded.is_empty() {
        return speculations;
    }
    let checkpoint = lane_work.ctx.checkpoint();
    let lane_limit = lane_work.lane_limit();
    let run = |slot: usize| {
        let (index, seed) = &seeded[slot];
        let (blend, wave) = seed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .unwrap_or_else(|| (BlendSurfaceFrameCache::recording(), WaveCache::recording()));
        speculate(
            &checkpoint,
            lane_limit,
            &lanes[*index],
            blend,
            wave,
            attempt,
        )
    };
    let Ordered { serial, parallel } =
        Schedule::default().ordered(seeded.len(), run, || Some(()), |(), slot| run(slot));
    for ((index, _), speculation) in seeded.iter().zip(serial.into_iter().chain(parallel)) {
        speculations[*index] = speculation;
    }
    speculations
}

/// An evaluation run against a session checkpoint and a fresh budget of the
/// shared budget's remainder, with what it charged and the cache accesses
/// that produced its outcome.
struct Evaluation<T> {
    outcome: Result<T, ResourceLimit>,
    trace: DecodeTrace,
    blend: super::blend::BlendCacheLog,
    consumed: usize,
    exhausted: bool,
}

/// Runs `attempt` for each item against `budget` and returns the outcomes in
/// item order. The outcomes, the session's resource state, `budget` and its
/// blend-frame cache are those of running the items one after another; the
/// first error ends the run.
///
/// A worker runs an item against a checkpoint of the session and a budget of
/// the shared budget's remainder when the workers start. Work reaches an
/// evaluation only through charges that succeed or fail, so an item whose
/// worker budget was never exhausted runs identically in order when the
/// shared budget can still pay what it charged. Such an item is accepted
/// when, in addition, the shared blend-frame cache answers its logged lookups
/// as the worker's did and the session accepts its resource trace. Any other
/// item runs again in order.
pub(super) fn evaluate_in_order<I, T>(
    budget: &GeometryWorkBudget<'_>,
    items: &[I],
    attempt: impl Fn(&I, &GeometryWorkBudget<'_>) -> Result<T, ResourceLimit> + Sync,
) -> Result<Vec<T>, ResourceLimit>
where
    I: Sync,
    T: Send,
{
    let ctx = budget.ctx;
    let stopped = Cell::new(false);
    let Ordered { serial, parallel } = Schedule::default().ordered(
        items.len(),
        |index| {
            if stopped.get() {
                return None;
            }
            let outcome = attempt(&items[index], budget);
            stopped.set(outcome.is_err());
            Some(outcome)
        },
        || (!stopped.get() && !budget.exhausted()).then(|| (ctx.checkpoint(), budget.remaining())),
        |(checkpoint, limit), index| {
            let arena = DecodeArena::new();
            let worker = checkpoint.resume(&arena);
            let work = GeometryWorkBudget::recording(&worker, *limit);
            let outcome = attempt(&items[index], &work);
            let blend = work.blend_frame_cache().borrow_mut().take_log();
            Evaluation {
                outcome,
                consumed: work.consumed(),
                exhausted: work.exhausted(),
                trace: worker.take_trace(),
                blend,
            }
        },
    );
    let mut outcomes = Vec::with_capacity(items.len());
    let first = serial.len();
    for outcome in serial {
        let Some(outcome) = outcome else {
            break;
        };
        outcomes.push(outcome?);
    }
    for (item, evaluation) in items[first..].iter().zip(parallel) {
        let outcome = match accept_evaluation(budget, evaluation) {
            Some(outcome) => outcome,
            None => attempt(item, budget)?,
        };
        outcomes.push(outcome);
    }
    Ok(outcomes)
}

/// Commits an evaluation's charges, cache accesses and resource trace when
/// running it in order against the shared state would have done the same.
fn accept_evaluation<T>(budget: &GeometryWorkBudget<'_>, evaluation: Evaluation<T>) -> Option<T> {
    let Evaluation {
        outcome,
        trace,
        blend,
        consumed,
        exhausted,
    } = evaluation;
    let outcome = outcome.ok()?;
    if exhausted || budget.exhausted() || budget.remaining() < consumed {
        return None;
    }
    let blend_cache = budget.blend_frame_cache();
    let blend_undo = blend_cache.borrow_mut().replay(&blend)?;
    if !budget.ctx.accept_trace(&trace) {
        blend_cache.borrow_mut().undo(blend_undo);
        return None;
    }
    let charged = budget.charge_by(consumed);
    debug_assert!(
        charged,
        "the shared budget pays what it was checked to afford"
    );
    Some(outcome)
}

/// Commits a speculation's cache accesses and resource trace when the shared
/// state answers them as the speculation's own state did.
fn accept<T, K: Ord + Clone, V: SameBits>(
    lane_work: &LaneGeometryWork<'_>,
    wave_cache: &mut WaveCache<K, V>,
    speculation: Speculation<T, K, V>,
) -> Option<T> {
    let Speculation {
        outcome,
        trace,
        blend,
        wave,
    } = speculation;
    let outcome = outcome.ok()?;
    let blend_cache = lane_work.blend_frame_cache();
    let blend_undo = blend_cache.borrow_mut().replay(&blend)?;
    let Some(wave_undo) = wave_cache.replay(wave) else {
        blend_cache.borrow_mut().undo(blend_undo);
        return None;
    };
    if !lane_work.ctx.accept_trace(&trace) {
        wave_cache.undo(wave_undo);
        blend_cache.borrow_mut().undo(blend_undo);
        return None;
    }
    Some(outcome)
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
