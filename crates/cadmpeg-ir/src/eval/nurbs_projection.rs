// SPDX-License-Identifier: Apache-2.0
//! Exact NURBS projection inputs and the rolling-ball contacts of a replay.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{BuildHasher, Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock};

use cadmpeg_core::decode::u64_from_index;

use super::admission::EvaluationAdmission;
use super::EvaluationFailure;
use crate::geometry::legacy_cache::FitTolerance;
use crate::geometry::nurbs::{NurbsPoleGrid, NurbsSurface};
use crate::index::FastBuildHasher;
use crate::math::Point3;

// resource-cap: MAX_SURFACE_KEY_WORDS = N
const MAX_SURFACE_KEY_WORDS: usize = 32 * 1024;
// resource-cap: MAX_FOOT_BYTES = N
const MAX_FOOT_BYTES: usize = 2 * 1024 * 1024;
// resource-cap: MAX_REGISTRY_BYTES = N
const MAX_REGISTRY_BYTES: usize = MAX_FOOT_BYTES / 2;
const SHARD_COUNT: usize = 64;
// resource-cap: SHARD_FOOT_BYTES = N
const SHARD_FOOT_BYTES: usize = MAX_FOOT_BYTES / SHARD_COUNT;

static NEXT_STORE_ID: AtomicU64 = AtomicU64::new(1);

thread_local! {
    static KEY_BUFFER: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
    static FEET: RefCell<Option<Arc<SupportFeet>>> = const { RefCell::new(None) };
}

fn surface_word_count(surface: &NurbsSurface) -> Option<usize> {
    let mut count = 5_usize
        .checked_add(2)?
        .checked_add(1)?
        .checked_add(surface.u_knots().len())?
        .checked_add(1)?
        .checked_add(surface.v_knots().len())?
        .checked_add(2)?;
    match surface.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => {
            for row in rows {
                let row_words = row.len().checked_mul(3)?.checked_add(1)?;
                count = count.checked_add(row_words)?;
            }
        }
        NurbsPoleGrid::Rational { rows } => {
            for row in rows {
                let row_words = row.len().checked_mul(4)?.checked_add(1)?;
                count = count.checked_add(row_words)?;
            }
        }
    }
    (count <= MAX_SURFACE_KEY_WORDS).then_some(count)
}

fn for_each_surface_word(surface: &NurbsSurface, mut emit: impl FnMut(u64) -> bool) -> bool {
    let fit = surface.cache_fit_tolerance().map(FitTolerance::get);
    for word in [
        u64::from(surface.u_degree()),
        u64::from(surface.v_degree()),
        u64::from(surface.u_periodic()),
        u64::from(surface.v_periodic()),
        u64::from(surface.normal_reversed()),
        u64::from(fit.is_some()),
        fit.unwrap_or(0.0).to_bits(),
    ] {
        if !emit(word) {
            return false;
        }
    }
    for knots in [surface.u_knots(), surface.v_knots()] {
        if !emit(u64_from_index(knots.len())) {
            return false;
        }
        for value in knots.as_slice() {
            if !emit(value.to_bits()) {
                return false;
            }
        }
    }
    match surface.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => {
            if !emit(0) || !emit(u64_from_index(rows.len())) {
                return false;
            }
            for row in rows {
                if !emit(u64_from_index(row.len())) {
                    return false;
                }
                for pole in row {
                    let p = pole.get();
                    for word in [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()] {
                        if !emit(word) {
                            return false;
                        }
                    }
                }
            }
        }
        NurbsPoleGrid::Rational { rows } => {
            if !emit(1) || !emit(u64_from_index(rows.len())) {
                return false;
            }
            for row in rows {
                if !emit(u64_from_index(row.len())) {
                    return false;
                }
                for pole in row {
                    let p = pole.point.get();
                    for word in [
                        p.x.to_bits(),
                        p.y.to_bits(),
                        p.z.to_bits(),
                        pole.weight.get().to_bits(),
                    ] {
                        if !emit(word) {
                            return false;
                        }
                    }
                }
            }
        }
    }
    true
}

fn surface_word_count_and_hash(surface: &NurbsSurface) -> Option<(usize, u64)> {
    let count = surface_word_count(surface)?;
    let mut hasher = FastBuildHasher::default().build_hasher();
    for_each_surface_word(surface, |word| {
        hasher.write_u64(word);
        true
    });
    Some((count, hasher.finish()))
}

fn surface_matches_words(surface: &NurbsSurface, words: &[u64]) -> bool {
    if surface_word_count(surface) != Some(words.len()) {
        return false;
    }
    let mut iter = words.iter().copied();
    for_each_surface_word(surface, |word| iter.next() == Some(word)) && iter.next().is_none()
}

/// The complete projection input of a surface, including signed zeros.
pub struct SurfaceKey(Vec<u64>);

impl Drop for SurfaceKey {
    fn drop(&mut self) {
        self.0.clear();
        KEY_BUFFER.with(|buffer| {
            let mut buffer = buffer.borrow_mut();
            if self.0.capacity() > buffer.capacity() {
                *buffer = std::mem::take(&mut self.0);
            }
        });
    }
}

impl SurfaceKey {
    /// The surface key, or no key if it would exceed the scratch limit.
    pub fn new(surface: &NurbsSurface) -> Option<Self> {
        let count = surface_word_count(surface)?;
        let mut words = Self(KEY_BUFFER.with(|buffer| std::mem::take(&mut *buffer.borrow_mut())));
        words.0.reserve(count);
        for_each_surface_word(surface, |word| {
            words.0.push(word);
            true
        });
        Some(words)
    }

    /// The key in storage order.
    pub fn words(&self) -> &[u64] {
        &self.0
    }
}

type Foot = Option<(Point3, [f64; 2])>;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Query {
    point: [u64; 3],
    start: Option<[u64; 2]>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct FootKey {
    surface_id: u32,
    query: Query,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SurfaceToken {
    store_id: u64,
    surface_id: u32,
}

type SurfaceBucket = Vec<(u32, Box<[u64]>)>;

#[derive(Default)]
struct SurfaceRegistry {
    by_hash: HashMap<u64, SurfaceBucket, FastBuildHasher>,
    /// Monotonic across `by_hash` clears so live [`SurfaceToken`] values never collide.
    next_surface_id: u32,
    bytes: usize,
}

impl SurfaceRegistry {
    fn find(&self, surface: &NurbsSurface, surface_hash: u64) -> Option<u32> {
        let bucket = self.by_hash.get(&surface_hash)?;
        bucket
            .iter()
            .find(|(_, words)| surface_matches_words(surface, words))
            .map(|&(id, _)| id)
    }

    fn register(
        &mut self,
        surface: &NurbsSurface,
        word_count: usize,
        surface_hash: u64,
    ) -> Option<u32> {
        if let Some(id) = self.find(surface, surface_hash) {
            return Some(id);
        }
        if self.next_surface_id == u32::MAX {
            return None;
        }
        let required = word_count
            .checked_mul(std::mem::size_of::<u64>())
            .and_then(|bytes| bytes.checked_add(256))
            .filter(|&n| n <= MAX_REGISTRY_BYTES)?;
        if self.bytes > MAX_REGISTRY_BYTES - required {
            self.by_hash.clear();
            self.bytes = 0;
        }
        if !self.by_hash.contains_key(&surface_hash) && self.by_hash.try_reserve(1).is_err() {
            return None;
        }
        let mut words = Vec::with_capacity(word_count);
        for_each_surface_word(surface, |word| {
            words.push(word);
            true
        });
        let id = self.next_surface_id;
        self.next_surface_id += 1;
        self.by_hash
            .entry(surface_hash)
            .or_default()
            .push((id, words.into_boxed_slice()));
        self.bytes += required;
        Some(id)
    }
}

#[derive(Default)]
struct FootShard {
    entries: HashMap<FootKey, (Foot, usize), FastBuildHasher>,
    bytes: usize,
}

impl FootShard {
    fn insert(&mut self, key: FootKey, value: Foot, work: usize) {
        const ENTRY_BYTES: usize = 128;
        if self.entries.contains_key(&key) {
            return;
        }
        if self.bytes > SHARD_FOOT_BYTES - ENTRY_BYTES {
            self.entries.clear();
            self.bytes = 0;
        }
        if self.entries.try_reserve(1).is_ok() {
            self.entries.insert(key, (value, work));
            self.bytes += ENTRY_BYTES;
        }
    }
}

fn fast_hash<T: Hash>(value: &T) -> u64 {
    FastBuildHasher::default().hash_one(value)
}

/// NURBS contacts shared across the states of one rolling-ball construction.
pub struct SupportFeet {
    store_id: u64,
    registry: RwLock<SurfaceRegistry>,
    shards: [RwLock<FootShard>; SHARD_COUNT],
}

impl Default for SupportFeet {
    fn default() -> Self {
        Self {
            store_id: NEXT_STORE_ID.fetch_add(1, Ordering::Relaxed),
            registry: RwLock::default(),
            shards: std::array::from_fn(|_| RwLock::default()),
        }
    }
}

struct Scope(Option<Arc<SupportFeet>>);

impl Drop for Scope {
    fn drop(&mut self) {
        FEET.with(|current| *current.borrow_mut() = self.0.take());
    }
}

impl SupportFeet {
    /// Share the support projections made by this thread during `run`.
    pub fn scope<T>(self: &Arc<Self>, run: impl FnOnce() -> T) -> T {
        let _scope = Scope(FEET.with(|current| current.replace(Some(Arc::clone(self)))));
        run()
    }

    fn resolve_surface_id(&self, surface: &NurbsSurface) -> Option<u32> {
        let (word_count, surface_hash) = surface_word_count_and_hash(surface)?;
        {
            let registry = self.registry.read().unwrap_or_else(PoisonError::into_inner);
            if let Some(id) = registry.find(surface, surface_hash) {
                return Some(id);
            }
        }
        let mut registry = self
            .registry
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        registry.register(surface, word_count, surface_hash)
    }
}

/// A direct NURBS jet spends only evaluation steps. A smaller slice must
/// run the solve to reach the same refused step and leave the same balance.
#[cfg(test)]
pub(super) fn foot(
    admission: EvaluationAdmission<'_, '_>,
    surface: &NurbsSurface,
    point: Point3,
    start: Option<[f64; 2]>,
    solve: impl FnOnce() -> Result<Foot, EvaluationFailure<Point3>>,
) -> Result<Foot, EvaluationFailure<Point3>> {
    let mut token = None;
    foot_with_token(admission, surface, point, start, &mut token, solve)
}

/// [`foot`], reusing a surface registration token pinned to one immutable
/// support surface within a [`SupportFeet`] instance.
pub(super) fn foot_with_token(
    admission: EvaluationAdmission<'_, '_>,
    surface: &NurbsSurface,
    point: Point3,
    start: Option<[f64; 2]>,
    token: &mut Option<SurfaceToken>,
    solve: impl FnOnce() -> Result<Foot, EvaluationFailure<Point3>>,
) -> Result<Foot, EvaluationFailure<Point3>> {
    let Some(shared) = FEET.with(|current| current.borrow().clone()) else {
        return solve();
    };
    let Some(before) = admission.counted_work() else {
        return solve();
    };
    if super::charges_each_step() || admission.refusal().is_some() {
        return solve();
    }
    let surface_id = match *token {
        Some(cached) if cached.store_id == shared.store_id => cached.surface_id,
        _ => {
            let Some(id) = shared.resolve_surface_id(surface) else {
                return solve();
            };
            *token = Some(SurfaceToken {
                store_id: shared.store_id,
                surface_id: id,
            });
            id
        }
    };
    let query = Query {
        point: [point.x.to_bits(), point.y.to_bits(), point.z.to_bits()],
        start: start.map(|uv| uv.map(f64::to_bits)),
    };
    let foot_key = FootKey { surface_id, query };
    let shard_idx = usize::try_from(fast_hash(&foot_key) & 63).unwrap_or(0);
    let shard = &shared.shards[shard_idx];
    let known = shard
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .entries
        .get(&foot_key)
        .copied();
    if let Some((value, work)) = known {
        if work <= admission.work_allowance() {
            admission.work(work)?;
            return Ok(value);
        }
    }
    let value = solve()?;
    if let Some(work) = admission
        .counted_work()
        .and_then(|after| after.checked_sub(before))
    {
        if admission.refusal().is_none() {
            shard
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(foot_key, value, work);
        }
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use cadmpeg_core::decode::WorkBudget;

    use super::{
        foot_with_token, surface_matches_words, surface_word_count_and_hash, SupportFeet,
        SurfaceKey, SurfaceToken,
    };
    use crate::eval::admission::EvaluationAdmission;
    use crate::eval::EvaluationFailure;
    use crate::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use crate::math::Point3;

    fn sample_surface(z_offset: f64, grid_size: u32) -> NurbsSurface {
        let knots: Vec<f64> = vec![0.0; 2]
            .into_iter()
            .chain((1..grid_size - 1).map(f64::from))
            .chain([f64::from(grid_size) - 1.0; 2])
            .collect();
        let u_axis = NurbsSurfaceAxis::new(1, knots, false);
        let v_axis = u_axis.clone();
        let rows = (0..grid_size)
            .map(|u| {
                (0..grid_size)
                    .map(|v| {
                        let z = if u == 0 && v == 0 {
                            z_offset
                        } else {
                            z_offset + 0.1 * f64::from(u + v)
                        };
                        Point3::new(f64::from(u), f64::from(v), z)
                    })
                    .collect()
            })
            .collect();
        NurbsSurface::from_lanes(u_axis, v_axis, NurbsSurfaceLanes::new(rows, None), false).unwrap()
    }

    #[test]
    fn borrowed_hashing_and_matching_agree_with_surface_key_and_signed_zeros() {
        let pos_zero = sample_surface(0.0_f64, 3);
        let neg_zero = sample_surface(-0.0_f64, 3);
        let key_pos = SurfaceKey::new(&pos_zero).unwrap();
        let key_neg = SurfaceKey::new(&neg_zero).unwrap();
        assert_ne!(key_pos.words(), key_neg.words());

        let (count_pos, hash_pos) = surface_word_count_and_hash(&pos_zero).unwrap();
        let (count_neg, _) = surface_word_count_and_hash(&neg_zero).unwrap();
        assert_eq!(count_pos, key_pos.words().len());
        assert_eq!(count_neg, key_neg.words().len());
        assert!(surface_matches_words(&pos_zero, key_pos.words()));
        assert!(!surface_matches_words(&neg_zero, key_pos.words()));
        assert!(surface_matches_words(&neg_zero, key_neg.words()));

        let rational = NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceLanes::new(
                vec![
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                    vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
                ],
                Some(vec![vec![1.0, 2.0], vec![1.0, 1.5]]),
            ),
            true,
        )
        .unwrap();
        let key_rat = SurfaceKey::new(&rational).unwrap();
        let (count_rat, hash_rat) = surface_word_count_and_hash(&rational).unwrap();
        assert_eq!(count_rat, key_rat.words().len());
        assert_ne!(hash_rat, hash_pos);
        assert!(surface_matches_words(&rational, key_rat.words()));
        assert!(!surface_matches_words(&pos_zero, key_rat.words()));
    }

    #[test]
    fn multi_threaded_sharded_support_feet_matches_direct_solve_across_work_boundaries() {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let surface = sample_surface(1.25, 4);
        let shared = Arc::new(SupportFeet::default());

        let queries: Vec<(Point3, Option<[f64; 2]>, usize)> = (0_u32..128)
            .map(|idx| {
                let point = Point3::new(f64::from(idx) * 0.25, f64::from(idx % 13) * 0.5, 2.0);
                let start = (idx % 2 == 0).then_some([0.1 * f64::from(idx), 0.2]);
                let cost = 5 + usize::try_from(idx % 9).unwrap();
                (point, start, cost)
            })
            .collect();

        let direct_solve = |admission: EvaluationAdmission<'_, '_>,
                            point: Point3,
                            start: Option<[f64; 2]>,
                            cost: usize| {
            admission.work(cost)?;
            let uv = start.unwrap_or([0.5, 0.5]);
            Ok::<_, EvaluationFailure<Point3>>(Some((
                Point3::new(point.x + 0.5, point.y - 0.25, 1.25),
                [uv[0] + 0.1, uv[1] + 0.2],
            )))
        };

        let run_direct = |limit, point, start, cost| {
            let budget = WorkBudget::new(limit);
            let res = EvaluationAdmission::Decode(&ctx).within_work_slice(&budget, |admission| {
                direct_solve(admission, point, start, cost)
            });
            (res, budget.consumed(), budget.exhausted())
        };

        let baselines: Vec<_> = queries
            .iter()
            .map(|&(point, start, cost)| {
                [
                    run_direct(cost - 1, point, start, cost),
                    run_direct(cost, point, start, cost),
                    run_direct(cost + 1, point, start, cost),
                ]
            })
            .collect();

        // Populate the 64 shards across 8 threads, then verify bit-for-bit parity on hits.
        std::thread::scope(|threads| {
            for chunk in queries.chunks(16) {
                let shared = Arc::clone(&shared);
                let surface = &surface;
                threads.spawn(move || {
                    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
                    shared.scope(|| {
                        let mut token: Option<SurfaceToken> = None;
                        for &(point, start, cost) in chunk {
                            let budget = WorkBudget::new(cost + 10);
                            let res = EvaluationAdmission::Decode(&ctx)
                                .within_work_slice(&budget, |admission| {
                                    foot_with_token(
                                        admission,
                                        surface,
                                        point,
                                        start,
                                        &mut token,
                                        || direct_solve(admission, point, start, cost),
                                    )
                                })
                                .unwrap()
                                .unwrap();
                            assert_eq!(res.0.x.to_bits(), (point.x + 0.5).to_bits());
                        }
                    });
                });
            }
        });

        std::thread::scope(|threads| {
            for (chunk_idx, chunk) in queries.chunks(16).enumerate() {
                let shared = Arc::clone(&shared);
                let surface = &surface;
                let baselines = &baselines[chunk_idx * 16..(chunk_idx + 1) * 16];
                threads.spawn(move || {
                    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
                    shared.scope(|| {
                        let mut token: Option<SurfaceToken> = None;
                        for (&(point, start, cost), expected) in chunk.iter().zip(baselines) {
                            for (limit, exp) in [cost - 1, cost, cost + 1].into_iter().zip(expected)
                            {
                                let budget = WorkBudget::new(limit);
                                let solve_calls = AtomicUsize::new(0);
                                let res = EvaluationAdmission::Decode(&ctx).within_work_slice(
                                    &budget,
                                    |admission| {
                                        foot_with_token(
                                            admission,
                                            surface,
                                            point,
                                            start,
                                            &mut token,
                                            || {
                                                solve_calls.fetch_add(1, Ordering::Relaxed);
                                                direct_solve(admission, point, start, cost)
                                            },
                                        )
                                    },
                                );
                                if limit >= cost {
                                    assert_eq!(solve_calls.load(Ordering::Relaxed), 0);
                                }
                                assert_eq!(
                                    (res, budget.consumed(), budget.exhausted()),
                                    *exp,
                                    "mismatch at limit={limit} cost={cost}"
                                );
                            }
                        }
                    });
                });
            }
        });
    }

    #[test]
    fn surface_token_isolates_distinct_support_feet_stores() {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let s1 = sample_surface(1.0, 3);
        let s2 = sample_surface(9.0, 3);
        let store_a = Arc::new(SupportFeet::default());
        let store_b = Arc::new(SupportFeet::default());
        let point = Point3::new(0.5, 0.5, 0.0);

        let mut token: Option<SurfaceToken> = None;
        let budget = WorkBudget::new(100);
        let foot_a = store_a.scope(|| {
            EvaluationAdmission::Decode(&ctx)
                .within_work_slice(&budget, |admission| {
                    foot_with_token(admission, &s1, point, None, &mut token, || {
                        admission.work(3)?;
                        Ok(Some((Point3::new(1.0, 1.0, 1.0), [0.1, 0.1])))
                    })
                })
                .unwrap()
        });
        assert_eq!(foot_a, Some((Point3::new(1.0, 1.0, 1.0), [0.1, 0.1])));
        let token_a = token.expect("token cached for store_a");
        assert_eq!(token_a.surface_id, 0);

        // Register s2 first in store_b so s2 gets surface_id 0 in store_b.
        let mut token_b_s2: Option<SurfaceToken> = None;
        let budget = WorkBudget::new(100);
        store_b
            .scope(|| {
                EvaluationAdmission::Decode(&ctx).within_work_slice(&budget, |admission| {
                    foot_with_token(admission, &s2, point, None, &mut token_b_s2, || {
                        admission.work(3)?;
                        Ok(Some((Point3::new(9.0, 9.0, 9.0), [0.9, 0.9])))
                    })
                })
            })
            .unwrap();
        assert_eq!(token_b_s2.unwrap().surface_id, 0);

        // Using s1's token from store_a inside store_b must NOT hit s2's entry!
        let budget = WorkBudget::new(100);
        let foot_b_s1 = store_b.scope(|| {
            EvaluationAdmission::Decode(&ctx)
                .within_work_slice(&budget, |admission| {
                    foot_with_token(admission, &s1, point, None, &mut token, || {
                        admission.work(4)?;
                        Ok(Some((Point3::new(1.0, 1.0, 1.0), [0.1, 0.1])))
                    })
                })
                .unwrap()
        });
        assert_eq!(foot_b_s1, Some((Point3::new(1.0, 1.0, 1.0), [0.1, 0.1])));
        assert_eq!(token.unwrap().store_id, store_b.store_id);
        assert_eq!(token.unwrap().surface_id, 1);
    }

    #[test]
    fn registry_clear_preserves_monotonic_surface_ids_for_live_tokens() {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let store = Arc::new(SupportFeet::default());
        let s1 = sample_surface(1.0, 3);
        let point = Point3::new(0.25, 0.25, 0.0);

        let mut token1: Option<SurfaceToken> = None;
        let budget = WorkBudget::new(100);
        store
            .scope(|| {
                EvaluationAdmission::Decode(&ctx).within_work_slice(&budget, |admission| {
                    foot_with_token(admission, &s1, point, None, &mut token1, || {
                        admission.work(2)?;
                        Ok(Some((Point3::new(1.0, 2.0, 3.0), [0.2, 0.3])))
                    })
                })
            })
            .unwrap();
        let initial_id = token1.unwrap().surface_id;

        // Fill registry past MAX_REGISTRY_BYTES (1 MiB) with 64x64 surfaces (~98 KiB each).
        for idx in 1..=16 {
            let filler = sample_surface(f64::from(idx) + 10.0, 64);
            let mut filler_token = None;
            let budget = WorkBudget::new(100);
            store
                .scope(|| {
                    EvaluationAdmission::Decode(&ctx).within_work_slice(&budget, |admission| {
                        foot_with_token(admission, &filler, point, None, &mut filler_token, || {
                            admission.work(2)?;
                            Ok(Some((Point3::new(99.0, 99.0, 99.0), [0.9, 0.9])))
                        })
                    })
                })
                .unwrap();
        }
        assert!(
            store.registry.read().unwrap().next_surface_id >= 16,
            "surface_id must stay strictly monotonic across registry clears"
        );

        // Live token1 for s1 must still resolve s1's foot (never colliding with new surfaces).
        let budget = WorkBudget::new(100);
        let resolved = store
            .scope(|| {
                EvaluationAdmission::Decode(&ctx).within_work_slice(&budget, |admission| {
                    foot_with_token(admission, &s1, point, None, &mut token1, || {
                        admission.work(2)?;
                        Ok(Some((Point3::new(1.0, 2.0, 3.0), [0.2, 0.3])))
                    })
                })
            })
            .unwrap();
        assert_eq!(token1.unwrap().surface_id, initial_id);
        assert_eq!(resolved, Some((Point3::new(1.0, 2.0, 3.0), [0.2, 0.3])));
    }
}
