// SPDX-License-Identifier: Apache-2.0
//! Completion lanes run on worker threads and committed in lane order.
//!
//! A lane reads the model and shares two caches with the lanes after it: the
//! blend-frame cache of its [`LaneGeometryWork`] and a [`WaveCache`]. A cache
//! hit costs less work than the evaluation it replaces, so the cache state a
//! lane starts from can change its result. A worker runs a lane against a
//! checkpoint of the decode session and empty caches that log each access.
//! Lanes are committed in order: a lane is accepted when the shared caches
//! answer each of its logged lookups as its own caches did and the session
//! accepts its resource trace. Then the lane would have run identically in
//! order. Any other lane runs again in order against the shared state.

use super::geometry_work::LaneGeometryWork;
use cadmpeg_core::decode::{DecodeArena, DecodeTrace};
use cadmpeg_core::parallelism::{Ordered, Schedule};
use cadmpeg_core::CodecError;
use std::cell::Cell;
use std::collections::BTreeMap;

enum WaveCacheAccess<K> {
    Found(K, bool),
    Inserted(K),
}

/// Values that the lanes of one completion wave compute once per key.
pub(super) struct WaveCache<K, V> {
    values: BTreeMap<K, V>,
    log: Option<Vec<WaveCacheAccess<K>>>,
}

impl<K: Ord + Clone, V> WaveCache<K, V> {
    pub(super) fn new() -> Self {
        Self {
            values: BTreeMap::new(),
            log: None,
        }
    }

    fn recording() -> Self {
        Self {
            values: BTreeMap::new(),
            log: Some(Vec::new()),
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

    /// Applies the accesses of `recorded`, a cache that started empty, as
    /// [`super::blend::BlendSurfaceFrameCache::replay`] does. Returns the
    /// replaced values for [`Self::undo`].
    fn replay(&mut self, mut recorded: Self) -> Option<Vec<(K, Option<V>)>> {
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
    V: Send,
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
            let arena = DecodeArena::new();
            let worker = checkpoint.resume(&arena);
            let work = LaneGeometryWork::recording(&worker, lane_limit);
            let mut wave = WaveCache::recording();
            let outcome = attempt(&lanes[index], &work, &mut wave);
            let blend = work.blend_frame_cache().borrow_mut().take_log();
            Speculation {
                outcome,
                trace: worker.take_trace(),
                blend,
                wave,
            }
        },
    );
    let first = serial.len();
    for (lane, outcome) in lanes.iter().zip(serial) {
        let Some(outcome) = outcome else {
            break;
        };
        commit(lane, outcome?);
    }
    for (lane, speculation) in lanes[first..].iter().zip(parallel) {
        let outcome = match accept(lane_work, wave_cache, speculation) {
            Some(outcome) => outcome,
            None => attempt(lane, lane_work, wave_cache)?,
        };
        commit(lane, outcome);
    }
    Ok(())
}

/// Commits a speculation's cache accesses and resource trace when the shared
/// state answers them as the speculation's own state did.
fn accept<T, K: Ord + Clone, V>(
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
    use super::{complete_lanes_in_order, WaveCache};
    use crate::decode::geometry_work::LaneGeometryWork;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use std::time::{Duration, Instant};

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
}
