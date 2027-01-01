// SPDX-License-Identifier: Apache-2.0
//! Exact geometry solves that successive decodes of one site share.
//!
//! A host that decodes several saved states of one site passes one
//! [`ReplaySolves`] to each decode and calls [`ReplaySolves::next_state`]
//! between them. A solve whose exact inputs an earlier decode solved reuses
//! that result and replays the resource operations it recorded; a solve
//! whose recorded operations the decode would refuse runs again. The decoded
//! output, losses and resource charges do not change.
//!
//! The parameters of a stored chart are the exception. A reused result takes no
//! geometry work, so a decode near that limit can state more charts. The
//! compact measurement stores (`support_deviations`, `side_departures`, and
//! `offset_fits`) memoize pure `WorkBudget`/`GeometryWorkBudget` checks that
//! make no `DecodeContext` charges.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, DecodeTrace, ResourceLimit};
use cadmpeg_core::parallelism::{Schedule, WorkerLease};
use cadmpeg_core::CodecError;
#[cfg(test)]
use cadmpeg_ir::eval::nurbs_projection::SurfaceKey;
use cadmpeg_ir::geometry::nurbs::{
    NurbsCurve, NurbsError, NurbsPoleGrid, NurbsPoles3, NurbsSurface, WeightedPole3,
};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::OrthonormalFrame3;

use crate::xt::carrier::geometry_work::projections::Projections;
use crate::xt::carrier::intersection::SupportUv;
use crate::xt::carrier::nurbs::Parsed as ParsedNurbs;
use crate::xt::emitted::blend_fit::{
    self, BlendFit, FacePoints, FitFailure, KeyAliases, Side, SolvedSpines,
};
use crate::xt::emitted::blend_patches::SpineExtent;
use crate::xt::emitted::blend_surface::{
    self, BlendCache, BlendInputs, ProjectedSpine, SolvedBlend, StretchFit,
};
use crate::xt::emitted::carrier::{self};
use crate::xt::emitted::chart_refine::RefinedChart;
use crate::xt::emitted::project::nurbs::inverse::{
    derive_nurbs_edge_pcurve, NurbsPcurveFailure, NurbsPcurveResolution,
};
use crate::xt::emitted::project::{nurbs_parameter_at_point, InverseResolution};
use crate::xt::emitted::{fit, support};
use crate::xt::flight::{evict_oldest_until, lock, run_recorded_flight, Claim, Flights};

type ChartEdgeRange = ([f64; 2], bool, f64);

const CACHE_BYTES: u64 = 16 * 1024 * 1024;
const CACHE_ENTRIES: usize = 4096;
const FIT_CACHE_BYTES: u64 = 24 * 1024 * 1024;
const STRETCH_CACHE_BYTES: u64 = 8 * 1024 * 1024;
const EDGE_CACHE_BYTES: u64 = 24 * 1024 * 1024;
const GEOMETRY_CACHE_ENTRIES: usize = 32_768;
const COMPACT_EDGE_BYTES: u64 = 8 * 1024 * 1024;
const COMPACT_EDGE_ENTRIES: usize = 8_192;
const COMPACT_CACHE_ENTRIES: usize = 65_536;
const PARSED_NURBS_CACHE_BYTES: u64 = 1024 * 1024;
const PARSED_NURBS_CACHE_ENTRIES: usize = 512;
const SUPPORT_UV_MEMO_BYTES: u64 = 1024 * 1024;
const SUPPORT_UV_MEMO_ENTRIES: usize = 2048;
const POINT_CHART_MEMO_BYTES: u64 = 8 * 1024 * 1024;
const POINT_CHART_MEMO_ENTRIES: usize = 8192;
#[cfg(test)]
const KEY_WORDS: usize = 32 * 1024;

/// The exact solves the decodes of one site's saved states share.
///
/// Each memo keys a solve by its exact inputs, including the sign of zero on
/// every floating lane, and holds its result with the resource operations it
/// recorded. Budgets of `CACHE_ENTRIES` entries and `CACHE_BYTES`
/// accounted bytes each bound the memos; a full budget evicts the entries of
/// the state that used them least recently.
#[derive(Clone, Default)]
pub struct ReplaySolves {
    shared: Arc<SharedSolves>,
    state: Option<StateVersion>,
}

/// The native parameters of a chart that stores points alone, where its
/// supports give them.
pub(crate) type PointChartSolve = Option<Arc<[f64]>>;

/// The ends of the edge that uses a pcurve: its two points, and the interval of
/// the pcurve between them where the use or the edge states one.
pub(crate) type EdgeSpan = ([Point3; 2], Option<[f64; 2]>);

type RestateEdgeMemo = RwLock<Memo<(Option<[f64; 2]>, f64), CompactInputKey>>;
type RestatePcurveMemo = RwLock<Memo<(f64, Option<(PcurveGeometry, f64)>), CompactInputKey>>;

struct SharedSolves {
    workers: AtomicUsize,
    projections: Arc<Projections>,
    spines: SolvedSpines,
    sections: RwLock<Memo<Option<Arc<SolvedBlend>>, CompactInputKey>>,
    rolling: RwLock<Memo<Result<BlendFit, FitFailure>, CompactInputKey>>,
    charts: RwLock<Memo<Option<Arc<RefinedChart>>, CompactInputKey>>,
    fits: Budget,
    stretches: RwLock<Memo<Option<Arc<BlendCache>>, CompactInputKey>>,
    stretch_fits: Budget,
    faces: RwLock<Memo<Arc<FaceFit>, CompactInputKey>>,
    face_budget: Budget,
    covers: RwLock<Memo<Option<bool>, CompactInputKey>>,
    vertex_misses: RwLock<Memo<Option<f64>, CompactInputKey>>,
    chart_ranges: RwLock<Memo<Option<ChartEdgeRange>, CompactInputKey>>,
    edge_pcurves: RwLock<Memo<Result<NurbsPcurveResolution, NurbsError>, CompactInputKey>>,
    surface_curves: RwLock<Memo<Option<NurbsCurve>, CompactInputKey>>,
    blend_pcurves: RwLock<Memo<Option<Arc<PcurveGeometry>>, CompactInputKey>>,
    edges: Budget,
    curve_parameters: RwLock<Memo<InverseResolution<f64>, CompactInputKey>>,
    surface_residuals: RwLock<Memo<Option<f64>, CompactInputKey>>,
    compact_edges: Budget,
    support_deviations: RwLock<CompactMemo<[CompactInputKey; 2], (u64, bool)>>,
    side_departures: RwLock<CompactMemo<[CompactInputKey; 3], (u64, bool)>>,
    support_endpoint_checks: RwLock<Memo<u8, CompactInputKey>>,
    offset_fits: RwLock<CompactMemo<CompactInputKey, Option<u64>>>,
    fin_endpoints: RwLock<Memo<Option<[Point3; 2]>, CompactInputKey>>,
    fin_budget: Budget,
    restate_edges: RestateEdgeMemo,
    restate_pcurves: RestatePcurveMemo,
    restate_budget: Budget,
    parsed_nurbs: RwLock<Memo<Arc<ParsedNurbs>, CompactInputKey>>,
    parsed_nurbs_budget: Budget,
    intersection_support_uvs: RwLock<Memo<(SupportUv, usize), CompactInputKey>>,
    intersection_support_uv_budget: Budget,
    point_charts: RwLock<Memo<PointChartSolve, CompactInputKey>>,
    point_chart_budget: Budget,
    waiting_flights: Arc<AtomicUsize>,
    fin_dispatch_shift: AtomicUsize,
    compact_state: AtomicU64,
    compact_min_active: AtomicU64,
    next_state_ordinal: AtomicU64,
    active_states: Mutex<BTreeSet<u64>>,
}

impl Default for SharedSolves {
    fn default() -> Self {
        Self {
            workers: AtomicUsize::new(0),
            projections: Arc::default(),
            spines: SolvedSpines::default(),
            sections: RwLock::default(),
            rolling: RwLock::default(),
            charts: RwLock::default(),
            fits: Budget::with_caps(FIT_CACHE_BYTES, GEOMETRY_CACHE_ENTRIES),
            stretches: RwLock::default(),
            stretch_fits: Budget::with_caps(STRETCH_CACHE_BYTES, GEOMETRY_CACHE_ENTRIES),
            faces: RwLock::default(),
            face_budget: Budget::with_caps(24 * 1024 * 1024, 16_384),
            covers: RwLock::default(),
            vertex_misses: RwLock::default(),
            chart_ranges: RwLock::default(),
            edge_pcurves: RwLock::default(),
            surface_curves: RwLock::default(),
            blend_pcurves: RwLock::default(),
            edges: Budget::with_caps(EDGE_CACHE_BYTES, GEOMETRY_CACHE_ENTRIES),
            curve_parameters: RwLock::default(),
            surface_residuals: RwLock::default(),
            compact_edges: Budget::with_caps(COMPACT_EDGE_BYTES, COMPACT_EDGE_ENTRIES),
            support_deviations: RwLock::default(),
            side_departures: RwLock::default(),
            support_endpoint_checks: RwLock::default(),
            offset_fits: RwLock::default(),
            fin_endpoints: RwLock::default(),
            fin_budget: Budget::with_caps(2 * 1024 * 1024, 4_096),
            restate_edges: RwLock::default(),
            restate_pcurves: RwLock::default(),
            restate_budget: Budget::with_caps(2 * 1024 * 1024, 4_096),
            parsed_nurbs: RwLock::default(),
            parsed_nurbs_budget: Budget::with_caps(
                PARSED_NURBS_CACHE_BYTES,
                PARSED_NURBS_CACHE_ENTRIES,
            ),
            intersection_support_uvs: RwLock::default(),
            intersection_support_uv_budget: Budget::with_caps(
                SUPPORT_UV_MEMO_BYTES,
                SUPPORT_UV_MEMO_ENTRIES,
            ),
            point_charts: RwLock::default(),
            point_chart_budget: Budget::with_caps(POINT_CHART_MEMO_BYTES, POINT_CHART_MEMO_ENTRIES),
            waiting_flights: Arc::default(),
            fin_dispatch_shift: AtomicUsize::default(),
            compact_state: AtomicU64::default(),
            compact_min_active: AtomicU64::default(),
            next_state_ordinal: AtomicU64::default(),
            active_states: Mutex::default(),
        }
    }
}

type FaceFit = (
    Option<BlendCache>,
    Vec<(usize, super::project::site::BlendCacheIssue)>,
);

/// The changes along one main line and the solves scoped to its XMT namespace.
pub struct StateBaseline {
    marks: HashMap<u32, usize, FastBuildHasher>,
    #[cfg(test)]
    changes: HashMap<u32, Vec<usize>, FastBuildHasher>,
    #[cfg(test)]
    faces: RwLock<Memo<Arc<FaceFit>, CompactInputKey>>,
    rails: RwLock<Memo<Option<usize>, CompactInputKey>>,
    rail_budget: Budget,
    #[cfg(test)]
    charts: RwLock<Memo<Option<Arc<RefinedChart>>, CompactInputKey>>,
    budget: Budget,
}

impl Default for StateBaseline {
    fn default() -> Self {
        Self {
            marks: HashMap::default(),
            #[cfg(test)]
            changes: HashMap::default(),
            #[cfg(test)]
            faces: RwLock::default(),
            rails: RwLock::default(),
            rail_budget: Budget::with_caps(CACHE_BYTES, 16_384),
            #[cfg(test)]
            charts: RwLock::default(),
            budget: Budget::with_caps(24 * 1024 * 1024, 16_384),
        }
    }
}

impl StateBaseline {
    /// Index all steps, including intervening marks that the host never projects.
    #[must_use]
    pub fn new(
        primary: &crate::records::PrimaryRecords<'_>,
        deltas: &[crate::deltas::replay::Delta<'_>],
    ) -> Self {
        #[cfg(not(test))]
        // discarded-value: primary is read only when test dependency stamping is compiled.
        let _ = primary;
        #[cfg(test)]
        let Some(changes) = crate::deltas::replay::dependencies::generations(primary, deltas) else {
            return Self::default();
        };
        let marks = deltas
            .iter()
            .enumerate()
            .map(|(step, delta)| (delta.target().identifier(), step))
            .collect();
        Self {
            marks,
            #[cfg(test)]
            changes,
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test(marks: &[(u32, usize)]) -> Self {
        Self {
            marks: marks.iter().copied().collect(),
            ..Self::default()
        }
    }
}

#[derive(Clone)]
pub(crate) struct StateVersion {
    baseline: Arc<StateBaseline>,
    #[cfg(test)]
    waiting: Arc<AtomicUsize>,
    #[cfg(test)]
    step: usize,
}

#[repr(transparent)]
pub(crate) struct MemoHit<T>(pub(crate) T);

impl StateVersion {
    #[cfg(test)]
    pub(crate) fn stamp_parts(&self, id: &str) -> Option<(u32, u64)> {
        let xmt = id.split_once('#')?.1.parse::<u32>().ok()?;
        let generation = self
            .baseline
            .changes
            .get(&xmt)
            .map_or(0, |steps| steps.partition_point(|&step| step <= self.step));
        Some((xmt, u64_from_index(generation)))
    }

    #[cfg(test)]
    pub(crate) fn stamp(&self, key: &mut impl KeySink, id: &str) -> Option<()> {
        let (xmt, generation) = self.stamp_parts(id)?;
        key.add([u64::from(xmt), generation].into_iter())
    }

    #[cfg(test)]
    pub(super) fn face(
        &self,
        ctx: &DecodeContext<'_>,
        key: Option<CompactInputKey>,
        run: impl FnOnce() -> Result<FaceFit, CodecError>,
    ) -> Result<Arc<FaceFit>, CodecError> {
        let baseline = &self.baseline;
        baseline.budget.solve_with_wait(
            (ctx, Some(&self.waiting)),
            (&[&baseline.faces, &baseline.charts], &baseline.faces),
            key,
            || run().map(Arc::new),
            face_fit_bytes,
        )
    }

    #[cfg(test)]
    pub(super) fn chart_arc(
        &self,
        ctx: &DecodeContext<'_>,
        key: Option<CompactInputKey>,
        run: impl FnOnce() -> Result<Option<Arc<RefinedChart>>, CodecError>,
    ) -> Result<Option<Arc<RefinedChart>>, CodecError> {
        let baseline = &self.baseline;
        baseline.budget.solve_with_wait(
            (ctx, Some(&self.waiting)),
            (&[&baseline.faces, &baseline.charts], &baseline.charts),
            key,
            run,
            |chart| chart_bytes(chart.as_deref()),
        )
    }

    #[cfg(test)]
    pub(super) fn chart(
        &self,
        ctx: &DecodeContext<'_>,
        key: Option<CompactInputKey>,
        run: impl FnOnce() -> Result<Option<RefinedChart>, CodecError>,
    ) -> Result<Option<Arc<RefinedChart>>, CodecError> {
        self.chart_arc(ctx, key, || run().map(|chart| chart.map(Arc::new)))
    }
}

pub(super) struct Budget {
    max_bytes: u64,
    max_entries: usize,
    state: AtomicU64,
    min_active: AtomicU64,
    held: Mutex<Held>,
}

impl Default for Budget {
    fn default() -> Self {
        Self::with_caps(CACHE_BYTES, CACHE_ENTRIES)
    }
}

impl Budget {
    pub(super) fn with_caps(max_bytes: u64, max_entries: usize) -> Self {
        Self {
            max_bytes,
            max_entries,
            state: AtomicU64::default(),
            min_active: AtomicU64::default(),
            held: Mutex::default(),
        }
    }
}

#[derive(Default)]
struct Held {
    bytes: u64,
    entries: usize,
    exhausted: Option<u64>,
}

pub(crate) trait MemoKey: Eq + std::hash::Hash + Clone + Send + Sync {
    fn key_bytes(&self) -> u64;
    fn shrink_storage(&mut self) {}
}

#[cfg(test)]
impl MemoKey for InputKey {
    fn key_bytes(&self) -> u64 {
        self.bytes()
    }

    fn shrink_storage(&mut self) {
        self.0.shrink_to_fit();
    }
}

/// A digest of the exact bits of the inputs of a solve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CompactInputKey {
    words: u64,
    digest: [u64; 4],
}

impl Default for CompactInputKey {
    fn default() -> Self {
        Self {
            words: 0,
            digest: Self::INIT_DIGEST,
        }
    }
}

impl CompactInputKey {
    /// A compact key for one NURBS surface, reusing the thread-local digest cache.
    pub(crate) fn from_nurbs_surface(surface: &NurbsSurface) -> Option<Self> {
        let mut key = Self::default();
        key.nurbs_surface(surface)?;
        Some(key)
    }

    #[cfg(test)]
    pub(crate) fn from_word_for_test(word: u64) -> Self {
        let mut key = Self::default();
        let _ = key.add([word].into_iter());
        key
    }

    const SEEDS: [(u64, u32); 4] = [
        (0x9e37_79b9_7f4a_7c15, 29),
        (0xc2b2_ae3d_27d4_eb4f, 31),
        (0x1656_67b1_9e37_79f9, 27),
        (0x85eb_ca77_c2b2_ae63, 33),
    ];
    const INIT_DIGEST: [u64; 4] = [
        0x243f_6a88_85a3_08d3_u64,
        0x1319_8a2e_0370_7344_u64,
        0xa409_3822_299f_31d0_u64,
        0x082e_fa98_ec4e_6c89_u64,
    ];

    fn push_word(&mut self, word: u64) {
        for (lane, &(mult, rot)) in Self::SEEDS.iter().enumerate() {
            // wrapping-exception: 64-bit multiplicative hash mixing operates modulo 2^64
            self.digest[lane] = self.digest[lane].rotate_left(rot).wrapping_mul(mult) ^ word;
        }
    }

    fn from_blend_inputs(inputs: &BlendInputs<'_>) -> Option<Self> {
        let mut key = Self::default();
        write_blend_inputs(&mut key, inputs)?;
        Some(key)
    }
}

impl MemoKey for CompactInputKey {
    fn key_bytes(&self) -> u64 {
        u64_from_index(std::mem::size_of::<Self>())
    }
}

pub(super) struct Memo<T, K = CompactInputKey> {
    entries: HashMap<K, Entry<T>, FastBuildHasher>,
    running: Flights<K, Shared<T>>,
}

impl<T, K> Default for Memo<T, K> {
    fn default() -> Self {
        Self {
            entries: HashMap::default(),
            running: Flights::default(),
        }
    }
}

type Shared<T> = (T, Arc<DecodeTrace>);

struct Entry<T> {
    result: T,
    trace: Arc<DecodeTrace>,
    bytes: u64,
    used: AtomicU64,
}

fn read_lock<T>(rw: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    rw.read().unwrap_or_else(PoisonError::into_inner)
}

fn write_lock<T>(rw: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    rw.write().unwrap_or_else(PoisonError::into_inner)
}

/// The memos of one budget, by the states that last used their entries.
pub(super) trait Generations {
    /// The least recent state before `state` that last used an entry.
    fn oldest_before(&self, state: u64) -> Option<u64>;
    /// Remove the entries that `state` used last, and give their bytes and
    /// count.
    fn evict(&self, state: u64) -> (u64, usize);
}

impl<T, K: MemoKey> Generations for RwLock<Memo<T, K>> {
    fn oldest_before(&self, state: u64) -> Option<u64> {
        read_lock(self)
            .entries
            .values()
            .map(|entry| entry.used.load(Ordering::Relaxed))
            .filter(|used| *used < state)
            .min()
    }

    fn evict(&self, state: u64) -> (u64, usize) {
        let mut bytes = 0;
        let mut count = 0;
        let mut guard = write_lock(self);
        guard.entries.retain(|_, entry| {
            let keep = entry.used.load(Ordering::Relaxed) != state;
            if !keep {
                bytes += entry.bytes;
                count += 1;
            }
            keep
        });
        (bytes, count)
    }
}

struct CompactEntry<V: Copy> {
    value: V,
    used: AtomicU64,
}

struct CompactMemo<K, V: Copy> {
    entries: HashMap<K, CompactEntry<V>, FastBuildHasher>,
    exhausted: Option<u64>,
}

impl<K, V: Copy> Default for CompactMemo<K, V> {
    fn default() -> Self {
        Self {
            entries: HashMap::default(),
            exhausted: None,
        }
    }
}

impl<K: Eq + std::hash::Hash, V: Copy> CompactMemo<K, V> {
    fn get(&self, key: &K, state: u64) -> Option<V> {
        self.entries.get(key).map(|entry| {
            if entry.used.load(Ordering::Relaxed) < state {
                entry.used.fetch_max(state, Ordering::Relaxed);
            }
            entry.value
        })
    }

    fn insert(&mut self, key: K, value: V, state: u64, min_active: u64) {
        if self.entries.contains_key(&key) {
            return;
        }
        if !evict_oldest_until(
            &mut self.entries,
            state,
            &mut self.exhausted,
            &[min_active, state],
            |entries| entries.len() >= COMPACT_CACHE_ENTRIES,
            |entries, bound| {
                entries
                    .values()
                    .map(|entry| entry.used.load(Ordering::Relaxed))
                    .filter(|&used| used < bound)
                    .min()
            },
            |entries, oldest| {
                entries.retain(|_, entry| entry.used.load(Ordering::Relaxed) != oldest);
            },
        ) {
            return;
        }
        if self.entries.try_reserve(1).is_ok() {
            self.entries.insert(
                key,
                CompactEntry {
                    value,
                    used: AtomicU64::new(state),
                },
            );
        }
    }
}

/// Active state-decode guard so cache eviction prefers retired states.
pub struct ActiveState<'a> {
    solves: &'a ReplaySolves,
    ordinal: u64,
}

impl Drop for ActiveState<'_> {
    fn drop(&mut self) {
        let min_active = {
            let mut active = lock(&self.solves.shared.active_states);
            active.remove(&self.ordinal);
            active.iter().next().copied().unwrap_or_else(|| {
                self.solves
                    .shared
                    .next_state_ordinal
                    .load(Ordering::Relaxed)
            })
        };
        self.solves.set_min_active(min_active);
    }
}

/// The lease of up to `requested` workers from the budget of `solves`, and the
/// number of workers that the pass runs with. Without a shared budget, it runs
/// with `requested`.
#[must_use]
pub fn lease_workers(
    solves: Option<&ReplaySolves>,
    requested: usize,
) -> (Option<WorkerLease<'_>>, usize) {
    let lease = |count| solves.map(|shared| shared.fit_workers(count));
    lease_from(requested, lease)
}

/// [`lease_workers`] from the budget that `lease` draws from.
pub(crate) fn lease_from<'a>(
    requested: usize,
    lease: impl FnOnce(usize) -> Option<WorkerLease<'a>>,
) -> (Option<WorkerLease<'a>>, usize) {
    let permit = Some(requested).filter(|&count| count > 1).and_then(lease);
    let workers = permit.as_ref().map_or(requested, WorkerLease::count).max(1);
    (permit, workers)
}

impl ReplaySolves {
    /// Bind a worker to its own mark while retaining the site's exact solves.
    #[must_use]
    pub fn at_mark(&self, baseline: &Arc<StateBaseline>, mark: u32) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
            state: baseline.marks.get(&mark).map(|&step| {
                #[cfg(not(test))]
                // discarded-value: step is read only by test dependency stamping.
                let _ = step;
                StateVersion {
                    baseline: Arc::clone(baseline),
                    #[cfg(test)]
                    waiting: Arc::clone(&self.shared.waiting_flights),
                    #[cfg(test)]
                    step,
                }
            }),
        }
    }

    pub(crate) fn version(&self) -> Option<&StateVersion> {
        self.state.as_ref()
    }

    pub(super) fn spines(&self) -> &SolvedSpines {
        &self.shared.spines
    }

    /// Lease up to `requested` workers of the thread budget that all solves of
    /// the site share. A worker that waits for the solve of another is idle. A
    /// single worker is no gain over the calling thread, so the lease has two
    /// at least or none.
    #[must_use]
    pub fn fit_workers(&self, requested: usize) -> WorkerLease<'_> {
        self.fit_workers_within(requested, cadmpeg_core::parallelism())
    }

    fn fit_workers_within(&self, requested: usize, limit: usize) -> WorkerLease<'_> {
        WorkerLease::take(&self.shared.workers, |active| {
            let waiting = self.shared.waiting_flights.load(Ordering::Relaxed);
            let busy = active - waiting.min(active);
            Some(requested.min(limit - busy.min(limit)))
                .filter(|&count| count >= 2)
                .unwrap_or(0)
        })
    }

    /// Lease up to `requested` threads that decode states from the budget of
    /// [`Self::fit_workers`].
    #[must_use]
    pub fn reserve_state_workers(&self, requested: usize) -> WorkerLease<'_> {
        self.reserve_state_workers_within(requested, cadmpeg_core::parallelism())
    }

    fn reserve_state_workers_within(&self, requested: usize, limit: usize) -> WorkerLease<'_> {
        WorkerLease::take(&self.shared.workers, |active| {
            requested.min(limit - active.min(limit))
        })
    }

    /// Stamp solved curve geometry for compact cross-state memos.
    #[must_use]
    pub fn support_curve_stamp(&self, curve: &CurveGeometry) -> Option<CompactInputKey> {
        let mut key = CompactInputKey::default();
        key.solved_curve(curve.solved()?)?;
        Some(key)
    }

    /// Stamp solved surface geometry for compact cross-state memos.
    #[must_use]
    pub fn support_surface_stamp(&self, surface: &SurfaceGeometry) -> Option<CompactInputKey> {
        let mut key = CompactInputKey::default();
        key.surface(surface.solved()?)?;
        Some(key)
    }

    /// Memoize a pure `support_deviation` check across unchanged states; refusals are never cached.
    ///
    /// # Errors
    ///
    /// Propagates any resource limit returned by `run`.
    pub fn support_deviation(
        &self,
        curve: Option<CompactInputKey>,
        surface: Option<CompactInputKey>,
        run: impl FnOnce() -> Result<(f64, bool), ResourceLimit>,
    ) -> Result<(f64, bool), ResourceLimit> {
        self.compact_measurement(
            &self.shared.support_deviations,
            curve.zip(surface).map(|(c, s)| [c, s]),
            run,
        )
    }

    /// Stamp a support pcurve over the construction interval `solved` and the
    /// pcurve's own parameter range, for compact cross-state memos.
    #[must_use]
    pub fn support_pcurve_stamp(
        &self,
        pcurve: &PcurveGeometry,
        solved: [f64; 2],
        pcurve_range: Option<[f64; 2]>,
    ) -> Option<CompactInputKey> {
        let mut key = CompactInputKey::default();
        key.pcurve(pcurve)?;
        key.numbers(&solved)?;
        key.optional_range(pcurve_range)?;
        Some(key)
    }

    /// Memoize a pure side-pcurve departure measurement across unchanged
    /// states; refusals and lanes without a stamp are never cached.
    ///
    /// # Errors
    ///
    /// Propagates any resource limit returned by `run`.
    pub fn support_side_departure(
        &self,
        chart: Option<CompactInputKey>,
        surface: Option<CompactInputKey>,
        pcurve: Option<CompactInputKey>,
        run: impl FnOnce() -> Result<(f64, bool), ResourceLimit>,
    ) -> Result<(f64, bool), ResourceLimit> {
        self.compact_measurement(
            &self.shared.side_departures,
            chart.zip(surface).zip(pcurve).map(|((c, s), p)| [c, s, p]),
            run,
        )
    }

    fn compact_measurement<K: Eq + std::hash::Hash>(
        &self,
        memo: &RwLock<CompactMemo<K, (u64, bool)>>,
        key: Option<K>,
        run: impl FnOnce() -> Result<(f64, bool), ResourceLimit>,
    ) -> Result<(f64, bool), ResourceLimit> {
        let Some(key) = key else {
            return run();
        };
        let state = self.shared.compact_state.load(Ordering::Relaxed);
        let hit = read_lock(memo).get(&key, state);
        if let Some((bits, complete)) = hit {
            return Ok((f64::from_bits(bits), complete));
        }
        let (maximum, complete) = run()?;
        let min_active = self.shared.compact_min_active.load(Ordering::Relaxed);
        write_lock(memo).insert(key, (maximum.to_bits(), complete), state, min_active);
        Ok((maximum, complete))
    }

    pub(crate) fn lookup_fin_endpoint(
        &self,
        ctx: &DecodeContext<'_>,
        key: &CompactInputKey,
    ) -> Option<MemoHit<Option<[Point3; 2]>>> {
        self.shared
            .fin_budget
            .lookup(ctx, &self.shared.fin_endpoints, key)
            .map(MemoHit)
    }

    pub(crate) fn next_fin_dispatch_shift(&self) -> usize {
        self.shared
            .fin_dispatch_shift
            .fetch_add(1, Ordering::Relaxed)
    }

    pub(crate) fn store_fin_endpoint(
        &self,
        ctx: &DecodeContext<'_>,
        key: CompactInputKey,
        result: Option<[Point3; 2]>,
        trace: DecodeTrace,
    ) {
        self.shared.fin_budget.store(
            ctx,
            &[&self.shared.fin_endpoints],
            &self.shared.fin_endpoints,
            (key, result, trace),
            |_| Some(u64_from_index(std::mem::size_of::<Option<[Point3; 2]>>())),
        );
    }

    pub(crate) fn lookup_restate_chart_edge(
        &self,
        ctx: &DecodeContext<'_>,
        key: &CompactInputKey,
    ) -> Option<(Option<[f64; 2]>, f64)> {
        self.shared
            .restate_budget
            .lookup(ctx, &self.shared.restate_edges, key)
    }

    pub(crate) fn restate_chart_edge(
        &self,
        ctx: &DecodeContext<'_>,
        key: Option<CompactInputKey>,
        run: impl FnOnce() -> Result<(Option<[f64; 2]>, f64), CodecError>,
    ) -> Result<(Option<[f64; 2]>, f64), CodecError> {
        self.shared.restate_budget.solve(
            ctx,
            &[&self.shared.restate_edges, &self.shared.restate_pcurves],
            &self.shared.restate_edges,
            key,
            run,
            |_| {
                Some(u64_from_index(
                    std::mem::size_of::<(Option<[f64; 2]>, f64)>(),
                ))
            },
        )
    }

    pub(crate) fn lookup_restate_chart_pcurve(
        &self,
        ctx: &DecodeContext<'_>,
        key: &CompactInputKey,
    ) -> Option<(f64, Option<(PcurveGeometry, f64)>)> {
        self.shared
            .restate_budget
            .lookup(ctx, &self.shared.restate_pcurves, key)
    }

    pub(crate) fn restate_chart_pcurve(
        &self,
        ctx: &DecodeContext<'_>,
        key: Option<CompactInputKey>,
        run: impl FnOnce() -> Result<(f64, Option<(PcurveGeometry, f64)>), CodecError>,
    ) -> Result<(f64, Option<(PcurveGeometry, f64)>), CodecError> {
        let res = self.shared.restate_budget.solve(
            ctx,
            &[&self.shared.restate_edges, &self.shared.restate_pcurves],
            &self.shared.restate_pcurves,
            key,
            run,
            |(_, replacement)| {
                let extra = replacement
                    .as_ref()
                    .map_or(Some(0), |(geom, _)| pcurve_bytes(geom))?;
                extra.checked_add(u64_from_index(std::mem::size_of::<(
                    f64,
                    Option<(PcurveGeometry, f64)>,
                )>()))
            },
        );
        res
    }

    pub(crate) fn cached_support_endpoint_check(
        &self,
        ctx: &DecodeContext<'_>,
        key: &CompactInputKey,
    ) -> Option<u8> {
        self.shared
            .compact_edges
            .lookup(ctx, &self.shared.support_endpoint_checks, key)
    }

    pub(crate) fn record_support_endpoint_check(
        &self,
        ctx: &DecodeContext<'_>,
        key: CompactInputKey,
        mask: u8,
        trace: DecodeTrace,
    ) {
        let group: [&dyn Generations; 3] = [
            &self.shared.curve_parameters,
            &self.shared.surface_residuals,
            &self.shared.support_endpoint_checks,
        ];
        self.shared.compact_edges.store(
            ctx,
            &group,
            &self.shared.support_endpoint_checks,
            (key, mask, trace),
            |_| Some(0),
        );
    }

    /// Share the carrier projections of the current state and its replay.
    pub fn with_projections<T>(&self, run: impl FnOnce() -> T) -> T {
        self.shared.projections.scope(run)
    }

    pub(crate) fn rail_order(
        &self,
        ctx: &DecodeContext<'_>,
        key: Option<CompactInputKey>,
        run: impl FnOnce() -> Result<Option<usize>, ResourceLimit>,
    ) -> Result<Option<usize>, ResourceLimit> {
        let Some(state) = self.version() else {
            return run();
        };
        let baseline = &state.baseline;
        baseline.rail_budget.solve_with_wait(
            (ctx, Some(&self.shared.waiting_flights)),
            (&[&baseline.rails], &baseline.rails),
            key,
            run,
            |_| Some(0),
        )
    }

    pub(crate) fn rail_starts<I: Sync>(
        solves: Option<&Self>,
        ctx: &DecodeContext<'_>,
        workers: usize,
        items: &[I],
        read: impl Fn(&DecodeContext<'_>, &I) -> Result<Option<usize>, ResourceLimit> + Sync,
    ) -> Result<Vec<Option<usize>>, ResourceLimit> {
        let speculative = usize::try_from(ctx.policy().limits.max_entities)
            .map_or(items.len(), |limit| items.len().min(limit));
        let leased = workers.min(speculative);
        let (permit, fork_workers) = lease_workers(solves, leased);
        let shared_projections = solves.map(|site| &site.shared.projections);
        let read = |ctx: &DecodeContext<'_>, item: &I| {
            Projections::scoped(shared_projections, || read(ctx, item))
        };
        let (speculated, rest) = items.split_at(speculative);
        let schedule = if speculated.len() >= 2 {
            Schedule::at_once(fork_workers)
        } else {
            Schedule {
                workers: fork_workers,
                ..Schedule::default()
            }
        };
        let mut starts = ctx.try_map_ordered_with(schedule, speculated, read)?;
        drop(permit);
        for item in rest {
            starts.push(read(ctx, item)?);
        }
        Ok(starts)
    }

    fn start_state(&self, pin: bool) -> u64 {
        self.shared.projections.next_state();
        let ordinal = self
            .shared
            .next_state_ordinal
            .fetch_add(1, Ordering::Relaxed)
            + 1;
        let min_active = {
            let mut active = lock(&self.shared.active_states);
            if pin {
                active.insert(ordinal);
            }
            active.iter().next().copied().unwrap_or(ordinal)
        };
        self.advance_state(ordinal, min_active);
        ordinal
    }

    /// Start the next state. The entries the earlier states used stay until
    /// a full budget evicts them, least recent state first.
    pub fn next_state(&self) {
        self.start_state(false);
    }

    /// Begin decoding one state under a guard that pins its active ordinal so
    /// sibling workers evict retired states before active siblings.
    #[must_use]
    pub fn begin_state(&self) -> ActiveState<'_> {
        ActiveState {
            solves: self,
            ordinal: self.start_state(true),
        }
    }

    fn advance_state(&self, ordinal: u64, min_active: u64) {
        self.shared.projections.set_min_active(min_active);
        self.shared
            .compact_state
            .fetch_max(ordinal, Ordering::Relaxed);
        self.shared
            .compact_min_active
            .store(min_active, Ordering::Relaxed);
        self.for_each_state_budget(|budget| {
            budget.state.fetch_max(ordinal, Ordering::Relaxed);
            budget.min_active.store(min_active, Ordering::Relaxed);
        });
    }

    fn set_min_active(&self, min_active: u64) {
        self.shared.projections.set_min_active(min_active);
        self.shared
            .compact_min_active
            .store(min_active, Ordering::Relaxed);
        self.for_each_state_budget(|budget| {
            budget.min_active.store(min_active, Ordering::Relaxed);
        });
    }

    fn for_each_state_budget(&self, visit: impl Fn(&Budget)) {
        if let Some(version) = self.version() {
            visit(&version.baseline.rail_budget);
            visit(&version.baseline.budget);
        }
        for budget in [
            &self.shared.fits,
            &self.shared.stretch_fits,
            &self.shared.face_budget,
            &self.shared.edges,
            &self.shared.fin_budget,
            &self.shared.restate_budget,
            &self.shared.compact_edges,
            &self.shared.parsed_nurbs_budget,
            &self.shared.intersection_support_uv_budget,
            &self.shared.point_chart_budget,
            self.shared.spines.budget(),
        ] {
            visit(budget);
        }
    }

    fn solve_in<T: Clone>(
        &self,
        group: BudgetGroup,
        ctx: &DecodeContext<'_>,
        memo: &RwLock<Memo<T, CompactInputKey>>,
        key: Option<CompactInputKey>,
        run: impl FnOnce() -> Result<T, CodecError>,
        heap_bytes: impl FnOnce(&T) -> Option<u64>,
    ) -> Result<T, CodecError> {
        match group {
            BudgetGroup::Fits => {
                let members: [&dyn Generations; 3] = [
                    &self.shared.sections,
                    &self.shared.rolling,
                    &self.shared.charts,
                ];
                self.shared.fits.solve_with_wait(
                    (ctx, Some(&self.shared.waiting_flights)),
                    (&members, memo),
                    key,
                    run,
                    heap_bytes,
                )
            }
            BudgetGroup::Edges => {
                let members: [&dyn Generations; 6] = [
                    &self.shared.covers,
                    &self.shared.vertex_misses,
                    &self.shared.chart_ranges,
                    &self.shared.edge_pcurves,
                    &self.shared.surface_curves,
                    &self.shared.blend_pcurves,
                ];
                self.shared
                    .edges
                    .solve(ctx, &members, memo, key, run, heap_bytes)
            }
            BudgetGroup::CompactEdges => {
                let members: [&dyn Generations; 3] = [
                    &self.shared.curve_parameters,
                    &self.shared.surface_residuals,
                    &self.shared.support_endpoint_checks,
                ];
                self.shared
                    .compact_edges
                    .solve(ctx, &members, memo, key, run, heap_bytes)
            }
        }
    }

    fn fit<T: Clone>(
        &self,
        ctx: &DecodeContext<'_>,
        memo: &RwLock<Memo<T, CompactInputKey>>,
        key: Option<CompactInputKey>,
        run: impl FnOnce() -> Result<T, CodecError>,
        heap_bytes: impl FnOnce(&T) -> Option<u64>,
    ) -> Result<T, CodecError> {
        self.solve_in(BudgetGroup::Fits, ctx, memo, key, run, heap_bytes)
    }

    fn edge<T: Clone>(
        &self,
        ctx: &DecodeContext<'_>,
        memo: &RwLock<Memo<T, CompactInputKey>>,
        key: Option<CompactInputKey>,
        run: impl FnOnce() -> Result<T, CodecError>,
        heap_bytes: impl FnOnce(&T) -> Option<u64>,
    ) -> Result<T, CodecError> {
        self.solve_in(BudgetGroup::Edges, ctx, memo, key, run, heap_bytes)
    }

    fn compact_edge<T: Clone>(
        &self,
        ctx: &DecodeContext<'_>,
        memo: &RwLock<Memo<T, CompactInputKey>>,
        key: Option<CompactInputKey>,
        run: impl FnOnce() -> Result<T, CodecError>,
    ) -> Result<T, CodecError> {
        self.solve_in(BudgetGroup::CompactEdges, ctx, memo, key, run, |_| Some(0))
    }

    pub(crate) fn curve_parameter(
        solves: Option<&Self>,
        ctx: &DecodeContext<'_>,
        curve: &NurbsCurve,
        point: Point3,
    ) -> Result<InverseResolution<f64>, CodecError> {
        let run = || nurbs_parameter_at_point(ctx, curve, point);
        let Some(solves) = solves else {
            return run();
        };
        let key = (|| {
            let mut key = CompactInputKey::default();
            key.nurbs_curve(curve)?;
            key.points(&[point])?;
            Some(key)
        })();
        solves.compact_edge(ctx, &solves.shared.curve_parameters, key, run)
    }

    /// The residual that `run` measures from `point` to `surface` within
    /// `tolerance`, reused where an earlier solve holds the same inputs.
    ///
    /// # Errors
    ///
    /// Propagates the refusal of `run`.
    pub fn surface_residual(
        &self,
        ctx: &DecodeContext<'_>,
        surface: &SolvedSurfaceGeometry,
        point: Point3,
        tolerance: f64,
        run: impl FnOnce() -> Result<Option<f64>, CodecError>,
    ) -> Result<Option<f64>, CodecError> {
        let key = (|| {
            let mut key = CompactInputKey::default();
            key.surface(surface)?;
            key.points(&[point])?;
            key.numbers(&[tolerance])?;
            Some(key)
        })();
        self.compact_edge(ctx, &self.shared.surface_residuals, key, run)
    }

    pub(crate) fn fit_sections(
        solves: Option<&Self>,
        ctx: &DecodeContext<'_>,
        inputs: &BlendInputs<'_>,
    ) -> Result<Option<Arc<SolvedBlend>>, CodecError> {
        let run = || {
            blend_surface::solve(ctx, inputs, |stretch, fit| {
                Self::fit_stretch(solves, ctx, inputs, stretch, fit).map(|cached| {
                    cached.map(|arc| Arc::try_unwrap(arc).unwrap_or_else(|arc| (*arc).clone()))
                })
            })
        };
        let Some(solves) = solves else {
            return run().map(|solved| solved.map(Arc::new));
        };
        solves.fit(
            ctx,
            &solves.shared.sections,
            CompactInputKey::from_blend_inputs(inputs),
            || run().map(|solved| solved.map(Arc::new)),
            |fit| surface_bytes(fit.as_deref().map(|fit| &fit.cache.surface)),
        )
    }

    fn fit_stretch(
        solves: Option<&Self>,
        ctx: &DecodeContext<'_>,
        inputs: &BlendInputs<'_>,
        stretch: SpineExtent,
        fit: &dyn Fn() -> StretchFit,
    ) -> Result<Option<Arc<BlendCache>>, CodecError> {
        let Some(solves) = solves else {
            return fit().map(|cache| cache.map(Arc::new));
        };
        let key = (|| {
            let mut key = CompactInputKey::default();
            key.curve(inputs.spine.curve)?;
            for support in inputs.supports {
                key.surface(support)?;
            }
            key.numbers(&[inputs.radius, inputs.tolerance])?;
            key.numbers(&stretch.range)?;
            key.numbers(&[f64::from(u8::from(stretch.full_period))])?;
            Some(key)
        })();
        solves.shared.stretch_fits.solve_with_wait(
            (ctx, Some(&solves.shared.waiting_flights)),
            (&[&solves.shared.stretches], &solves.shared.stretches),
            key,
            || fit().map(|cache| cache.map(Arc::new)),
            |cache| surface_bytes(cache.as_deref().map(|cache| &cache.surface)),
        )
    }

    pub(crate) fn fit_rolling(
        solves: Option<&Self>,
        ctx: &DecodeContext<'_>,
        spine: &CurveGeometry,
        sides: [Side<'_, '_>; 2],
        signed_radius: f64,
        points: FacePoints<'_>,
        solved_spines: &SolvedSpines,
    ) -> Result<Result<BlendFit, FitFailure>, CodecError> {
        let Some(solves) = solves else {
            return blend_fit::fit(ctx, spine, sides, signed_radius, points, solved_spines);
        };
        let reads_boundary = blend_fit::reads_boundary(ctx, spine)?;
        let key = (|| {
            let mut key = CompactInputKey::default();
            let mut aliases = KeyAliases::new();
            key.curve(spine)?;
            for side in &sides {
                side.write_key(&mut key, &mut aliases)?;
            }
            key.numbers(&[signed_radius])?;
            key.points(points.vertices)?;
            if reads_boundary {
                key.points(points.boundary)?;
            }
            Some(key)
        })();
        solves.fit(
            ctx,
            &solves.shared.rolling,
            key,
            || blend_fit::fit(ctx, spine, sides, signed_radius, points, solved_spines),
            |fit| surface_bytes(fit.as_ref().ok().map(|fit| &fit.surface)),
        )
    }

    pub(crate) fn face_shared(
        &self,
        ctx: &DecodeContext<'_>,
        key: Option<CompactInputKey>,
        run: impl FnOnce() -> Result<FaceFit, CodecError>,
    ) -> Result<Arc<FaceFit>, CodecError> {
        self.shared.face_budget.solve_with_wait(
            (ctx, Some(&self.shared.waiting_flights)),
            (&[&self.shared.faces], &self.shared.faces),
            key,
            || run().map(Arc::new),
            face_fit_bytes,
        )
    }

    pub(crate) fn offset_fit_get(&self, key: &CompactInputKey) -> Option<MemoHit<Option<u64>>> {
        let state = self.shared.compact_state.load(Ordering::Relaxed);
        read_lock(&self.shared.offset_fits)
            .get(key, state)
            .map(MemoHit)
    }

    pub(crate) fn offset_fit_insert(&self, key: CompactInputKey, value: Option<u64>) {
        let state = self.shared.compact_state.load(Ordering::Relaxed);
        let min_active = self.shared.compact_min_active.load(Ordering::Relaxed);
        write_lock(&self.shared.offset_fits).insert(key, value, state, min_active);
    }

    pub(crate) fn chart_arc_shared(
        &self,
        ctx: &DecodeContext<'_>,
        key: Option<CompactInputKey>,
        run: impl FnOnce() -> Result<Option<Arc<RefinedChart>>, CodecError>,
    ) -> Result<Option<Arc<RefinedChart>>, CodecError> {
        let key = key.and_then(|mut k| {
            k.add([1].into_iter())?;
            Some(k)
        });
        self.fit(ctx, &self.shared.charts, key, run, |chart| {
            chart_bytes(chart.as_deref())
        })
    }

    pub(crate) fn try_warm_chart_arc_shared(
        &self,
        ctx: &DecodeContext<'_>,
        key: &CompactInputKey,
        run: impl FnOnce() -> Result<Option<Arc<RefinedChart>>, CodecError>,
    ) -> Result<bool, CodecError> {
        let mut key = *key;
        if key.add([1].into_iter()).is_none() {
            return Ok(false);
        }
        let members: [&dyn Generations; 3] = [
            &self.shared.sections,
            &self.shared.rolling,
            &self.shared.charts,
        ];
        self.shared
            .fits
            .try_warm(ctx, (&members, &self.shared.charts), key, run, |chart| {
                chart_bytes(chart.as_deref())
            })
    }

    pub(crate) fn pcurve_on_cache(
        &self,
        ctx: &DecodeContext<'_>,
        (chart, geometry, cache, allowed, span): (
            &CurveGeometry,
            &PcurveGeometry,
            &NurbsSurface,
            f64,
            Option<EdgeSpan>,
        ),
        run: impl FnOnce() -> Result<Option<PcurveGeometry>, CodecError>,
    ) -> Result<Option<Arc<PcurveGeometry>>, CodecError> {
        let key = (|| {
            let mut key = CompactInputKey::default();
            key.curve(chart)?;
            key.pcurve(geometry)?;
            key.nurbs_surface(cache)?;
            key.numbers(&[allowed])?;
            match span {
                Some((ends, interval)) => {
                    key.add([1, u64::from(interval.is_some())].into_iter())?;
                    key.points(&ends)?;
                    key.numbers(&interval.unwrap_or_default())?;
                }
                None => key.add([0].into_iter())?,
            }
            Some(key)
        })();
        self.edge(
            ctx,
            &self.shared.blend_pcurves,
            key,
            || run().map(|pcurve| pcurve.map(Arc::new)),
            |pcurve| pcurve.as_deref().map_or(Some(0), pcurve_bytes),
        )
    }

    pub(crate) fn parsed_nurbs(
        &self,
        ctx: &DecodeContext<'_>,
        key: Option<CompactInputKey>,
        run: impl FnOnce() -> ParsedNurbs,
    ) -> Arc<ParsedNurbs> {
        let Ok(parsed) = self.shared.parsed_nurbs_budget.solve(
            ctx,
            &[&self.shared.parsed_nurbs],
            &self.shared.parsed_nurbs,
            key,
            || Ok::<_, std::convert::Infallible>(Arc::new(run())),
            |parsed| {
                let mut total = 0_u64;
                for surface in &parsed.surfaces {
                    if let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) =
                        &surface.geometry
                    {
                        total = total.checked_add(surface_bytes(Some(nurbs))?)?;
                    }
                }
                for curve in &parsed.curves {
                    if let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) =
                        &curve.geometry
                    {
                        total = total.checked_add(curve_bytes(Some(nurbs))?)?;
                    }
                }
                total.checked_add(u64_from_index(parsed.pcurves.len() * 128))
            },
        );
        parsed
    }

    pub(crate) fn lookup_intersection_support_uv(
        &self,
        ctx: &DecodeContext<'_>,
        key: &CompactInputKey,
        can_charge: impl FnOnce(usize) -> bool,
    ) -> Option<(SupportUv, usize)> {
        self.shared.intersection_support_uv_budget.lookup_if(
            ctx,
            &self.shared.intersection_support_uvs,
            key,
            |&(_, work_used)| can_charge(work_used),
        )
    }

    pub(crate) fn store_intersection_support_uv(
        &self,
        ctx: &DecodeContext<'_>,
        key: CompactInputKey,
        result: (SupportUv, usize),
        trace: DecodeTrace,
    ) {
        self.shared.intersection_support_uv_budget.store(
            ctx,
            &[&self.shared.intersection_support_uvs],
            &self.shared.intersection_support_uvs,
            (key, result, trace),
            |result| {
                let count: usize = result
                    .0
                    .iter()
                    .flatten()
                    .map(|lane| lane.as_slice().len())
                    .sum();
                count
                    .checked_mul(std::mem::size_of::<[f64; 2]>())
                    .map(u64_from_index)
            },
        );
    }

    pub(crate) fn lookup_point_chart(
        &self,
        ctx: &DecodeContext<'_>,
        key: &CompactInputKey,
    ) -> Option<PointChartSolve> {
        self.shared
            .point_chart_budget
            .lookup(ctx, &self.shared.point_charts, key)
    }

    pub(crate) fn store_point_chart(
        &self,
        ctx: &DecodeContext<'_>,
        key: CompactInputKey,
        result: PointChartSolve,
        trace: DecodeTrace,
    ) {
        self.shared.point_chart_budget.store(
            ctx,
            &[&self.shared.point_charts],
            &self.shared.point_charts,
            (key, result, trace),
            |parameters| {
                parameters.as_ref().map_or(Some(0), |parameters| {
                    u64_from_index(parameters.len()).checked_mul(8)
                })
            },
        );
    }

    pub(crate) fn point_chart<E>(
        &self,
        ctx: &DecodeContext<'_>,
        key: Option<CompactInputKey>,
        run: impl FnOnce() -> Result<PointChartSolve, E>,
    ) -> Result<PointChartSolve, E> {
        let memo = &self.shared.point_charts;
        self.shared
            .point_chart_budget
            .solve(ctx, &[memo], memo, key, run, |parameters| {
                parameters.as_ref().map_or(Some(0), |parameters| {
                    u64_from_index(parameters.len()).checked_mul(8)
                })
            })
    }

    fn solve_blend_surface_check<T: Clone>(
        solves: Option<&Self>,
        ctx: &DecodeContext<'_>,
        memo: fn(&SharedSolves) -> &RwLock<Memo<T, CompactInputKey>>,
        (cache, spine, points, extra_numbers): (
            &BlendCache,
            &ProjectedSpine<'_>,
            &[Point3],
            &[f64],
        ),
        run: impl FnOnce() -> Result<T, CodecError>,
    ) -> Result<T, CodecError> {
        let Some(solves) = solves else {
            return run();
        };
        let key = (|| {
            let mut key = CompactInputKey::default();
            key.curve(spine.curve)?;
            key.nurbs_surface(&cache.surface)?;
            if !extra_numbers.is_empty() {
                key.numbers(extra_numbers)?;
            }
            key.points(points)?;
            Some(key)
        })();
        solves.edge(ctx, memo(&solves.shared), key, run, |_| Some(0))
    }

    pub(crate) fn covers(
        solves: Option<&Self>,
        ctx: &DecodeContext<'_>,
        cache: &BlendCache,
        spine: &ProjectedSpine<'_>,
        points: &[Point3],
        allowed: f64,
    ) -> Result<Option<bool>, CodecError> {
        Self::solve_blend_surface_check(
            solves,
            ctx,
            |shared| &shared.covers,
            (cache, spine, points, &[cache.fit_tolerance, allowed]),
            || blend_surface::covers(ctx, cache, spine, points, allowed),
        )
    }

    pub(crate) fn vertex_miss(
        solves: Option<&Self>,
        ctx: &DecodeContext<'_>,
        cache: &BlendCache,
        spine: &ProjectedSpine<'_>,
        vertices: &[Point3],
    ) -> Result<Option<f64>, CodecError> {
        Self::solve_blend_surface_check(
            solves,
            ctx,
            |shared| &shared.vertex_misses,
            (cache, spine, vertices, &[]),
            || blend_surface::vertex_miss(ctx, cache, spine, vertices),
        )
    }

    pub(crate) fn edge_pcurve(
        solves: Option<&Self>,
        ctx: &DecodeContext<'_>,
        surface: &NurbsSurface,
        curve: &NurbsCurve,
        range: [f64; 2],
        measured: bool,
    ) -> Result<Result<NurbsPcurveResolution, NurbsError>, CodecError> {
        let run = || match derive_nurbs_edge_pcurve(ctx, surface, curve, range, measured) {
            Ok(resolution) => Ok(Ok(resolution)),
            Err(NurbsPcurveFailure::Carrier(error)) => Ok(Err(error)),
            Err(NurbsPcurveFailure::Resource(error)) => Err(error),
        };
        let Some(solves) = solves else {
            return run();
        };
        let key = (|| {
            let mut key = CompactInputKey::default();
            key.nurbs_surface(surface)?;
            key.nurbs_curve(curve)?;
            key.numbers(&range)?;
            key.add([u64::from(measured)].into_iter())?;
            Some(key)
        })();
        solves.edge(
            ctx,
            &solves.shared.edge_pcurves,
            key,
            run,
            |resolution| match resolution {
                Ok(
                    NurbsPcurveResolution::Exact(geometry)
                    | NurbsPcurveResolution::Cache { geometry, .. },
                ) => pcurve_bytes(geometry),
                _ => Some(0),
            },
        )
    }

    pub(crate) fn fit_surface_curve(
        solves: Option<&Self>,
        ctx: &DecodeContext<'_>,
        support: carrier::Support<'_>,
        pcurve: &PcurveGeometry,
        range: [f64; 2],
        breaks: &[f64],
    ) -> Result<Option<NurbsCurve>, CodecError> {
        let run = || {
            fit::fit_curve(
                |t| support::support_point(ctx, support, pcurve, t),
                range,
                breaks,
                |low, high| support::support_resolves(ctx, support, pcurve, low, high),
            )
        };
        let Some(solves) = solves else {
            return run();
        };
        let key = (|| {
            let mut key = CompactInputKey::default();
            match support {
                carrier::Support::Surface(surface) => {
                    key.add([2].into_iter())?;
                    key.surface_geometry(surface)?;
                }
                // Many curves can share one long section, and each would
                // hash it whole.
                carrier::Support::LinearSweep { .. } => return None,
            }
            key.pcurve(pcurve)?;
            key.numbers(&range)?;
            key.list(breaks)?;
            Some(key)
        })();
        solves.edge(ctx, &solves.shared.surface_curves, key, run, |curve| {
            curve_bytes(curve.as_ref())
        })
    }
}

impl Budget {
    fn lookup<T: Clone, K: MemoKey>(
        &self,
        ctx: &DecodeContext<'_>,
        memo: &RwLock<Memo<T, K>>,
        key: &K,
    ) -> Option<T> {
        self.lookup_if(ctx, memo, key, |_| true)
    }

    fn lookup_if<T: Clone, K: MemoKey>(
        &self,
        ctx: &DecodeContext<'_>,
        memo: &RwLock<Memo<T, K>>,
        key: &K,
        admits: impl FnOnce(&T) -> bool,
    ) -> Option<T> {
        if ctx.resource_refusal().is_some() {
            return None;
        }
        let state = self.state.load(Ordering::Relaxed);
        let hit = read_lock(memo).entries.get(key).map(|entry| {
            let stale = entry.used.load(Ordering::Relaxed) < state;
            (entry.result.clone(), Arc::clone(&entry.trace), stale)
        });
        let (result, trace, stale) = hit?;
        if !admits(&result) || !ctx.accept_trace(&trace) {
            return None;
        }
        if stale {
            if let Some(entry) = read_lock(memo).entries.get(key) {
                if entry.used.load(Ordering::Relaxed) < state {
                    entry.used.fetch_max(state, Ordering::Relaxed);
                }
            }
        }
        Some(result)
    }

    fn insert_entry<T, K: MemoKey>(
        &self,
        state: u64,
        group: &[&dyn Generations],
        memo: &RwLock<Memo<T, K>>,
        (mut key, result, trace): (K, T, Arc<DecodeTrace>),
        heap_bytes: impl FnOnce(&T) -> Option<u64>,
    ) {
        key.shrink_storage();
        let Some(bytes) = key
            .key_bytes()
            .checked_add(trace.retained_bytes_estimate())
            .and_then(|sum| sum.checked_add(heap_bytes(&result)?))
        else {
            return;
        };
        let mut held = lock(&self.held);
        if read_lock(memo).entries.contains_key(&key) {
            return;
        }
        if self.make_room(&mut held, group, bytes) {
            let mut memo = write_lock(memo);
            if !memo.entries.contains_key(&key) && memo.entries.try_reserve(1).is_ok() {
                memo.entries.insert(
                    key,
                    Entry {
                        result,
                        trace,
                        bytes,
                        used: AtomicU64::new(state),
                    },
                );
                held.bytes += bytes;
                held.entries += 1;
            }
        }
    }

    fn store<T, K: MemoKey>(
        &self,
        ctx: &DecodeContext<'_>,
        group: &[&dyn Generations],
        memo: &RwLock<Memo<T, K>>,
        (key, result, trace): (K, T, DecodeTrace),
        heap_bytes: impl FnOnce(&T) -> Option<u64>,
    ) {
        if ctx.resource_refusal().is_some() {
            return;
        }
        let state = self.state.load(Ordering::Relaxed);
        self.insert_entry(
            state,
            group,
            memo,
            (key, result, Arc::new(trace)),
            heap_bytes,
        );
    }

    fn solve<T: Clone, K: MemoKey, E>(
        &self,
        ctx: &DecodeContext<'_>,
        group: &[&dyn Generations],
        memo: &RwLock<Memo<T, K>>,
        key: Option<K>,
        run: impl FnOnce() -> Result<T, E>,
        heap_bytes: impl FnOnce(&T) -> Option<u64>,
    ) -> Result<T, E> {
        self.solve_with_wait((ctx, None), (group, memo), key, run, heap_bytes)
    }

    fn solve_with_wait<T: Clone, K: MemoKey, E>(
        &self,
        (ctx, wait_counter): (&DecodeContext<'_>, Option<&AtomicUsize>),
        (group, memo): (&[&dyn Generations], &RwLock<Memo<T, K>>),
        key: Option<K>,
        run: impl FnOnce() -> Result<T, E>,
        heap_bytes: impl FnOnce(&T) -> Option<u64>,
    ) -> Result<T, E> {
        self.solve_guarded(
            (ctx, wait_counter),
            (group, memo),
            key,
            |_, trace| ctx.accept_trace(trace),
            run,
            heap_bytes,
        )
    }

    pub(super) fn solve_guarded<T: Clone, K: MemoKey, E>(
        &self,
        (ctx, wait_counter): (&DecodeContext<'_>, Option<&AtomicUsize>),
        (group, memo): (&[&dyn Generations], &RwLock<Memo<T, K>>),
        key: Option<K>,
        accept: impl Fn(&T, &DecodeTrace) -> bool,
        run: impl FnOnce() -> Result<T, E>,
        heap_bytes: impl FnOnce(&T) -> Option<u64>,
    ) -> Result<T, E> {
        let Some(key) = key else {
            return run();
        };
        let state = self.state.load(Ordering::Relaxed);
        let hit = read_lock(memo).entries.get(&key).map(|entry| {
            let stale = entry.used.load(Ordering::Relaxed) < state;
            (entry.result.clone(), Arc::clone(&entry.trace), stale)
        });
        if let Some((result, trace, stale)) = hit {
            if accept(&result, &trace) {
                if stale {
                    if let Some(entry) = read_lock(memo).entries.get(&key) {
                        if entry.used.load(Ordering::Relaxed) < state {
                            entry.used.fetch_max(state, Ordering::Relaxed);
                        }
                    }
                }
                return Ok(result);
            }
            return run();
        }
        let claim = {
            let mut memo = write_lock(memo);
            if let Some(entry) = memo.entries.get(&key) {
                Err((entry.result.clone(), Arc::clone(&entry.trace)))
            } else {
                Ok(memo.running.claim(key.clone()))
            }
        };
        let accept_shared = |(result, trace): Shared<T>| {
            accept(&result, &trace).then(|| {
                if let Some(entry) = read_lock(memo).entries.get(&key) {
                    if entry.used.load(Ordering::Relaxed) < state {
                        entry.used.fetch_max(state, Ordering::Relaxed);
                    }
                }
                result
            })
        };
        let flight = match claim {
            Err(stored) => return accept_shared(stored).map_or_else(run, Ok),
            Ok(Claim::Direct) => return run(),
            Ok(Claim::Wait(flight)) => {
                struct WaitGuard<'a>(&'a AtomicUsize);
                impl Drop for WaitGuard<'_> {
                    fn drop(&mut self) {
                        self.0.fetch_sub(1, Ordering::Relaxed);
                    }
                }
                let wait_guard = wait_counter.map(|w| {
                    w.fetch_add(1, Ordering::Relaxed);
                    WaitGuard(w)
                });
                let shared = flight.wait();
                drop(wait_guard);
                return shared.and_then(accept_shared).map_or_else(run, Ok);
            }
            Ok(Claim::Run(flight)) => flight,
        };
        let release = key.clone();
        run_recorded_flight(
            ctx,
            flight,
            || write_lock(memo).running.release(&release),
            run,
            |result, trace| {
                let shared = (result.clone(), Arc::clone(&trace));
                self.insert_entry(state, group, memo, (key, result.clone(), trace), heap_bytes);
                Some(shared)
            },
        )
    }

    pub(super) fn try_warm<T: Clone, K: MemoKey, E>(
        &self,
        ctx: &DecodeContext<'_>,
        (group, memo): (&[&dyn Generations], &RwLock<Memo<T, K>>),
        key: K,
        run: impl FnOnce() -> Result<T, E>,
        heap_bytes: impl FnOnce(&T) -> Option<u64>,
    ) -> Result<bool, E> {
        let state = self.state.load(Ordering::Relaxed);
        {
            let memo = read_lock(memo);
            if memo.entries.contains_key(&key) || memo.running.runs_elsewhere(&key) {
                return Ok(false);
            }
        }
        let flight = {
            let mut memo = write_lock(memo);
            if memo.entries.contains_key(&key) {
                return Ok(false);
            }
            match memo.running.claim(key.clone()) {
                Claim::Run(flight) => flight,
                Claim::Wait(_) | Claim::Direct => return Ok(false),
            }
        };
        let release = key.clone();
        run_recorded_flight(
            ctx,
            flight,
            || write_lock(memo).running.release(&release),
            run,
            |result, trace| {
                let shared = (result.clone(), Arc::clone(&trace));
                self.insert_entry(state, group, memo, (key, result.clone(), trace), heap_bytes);
                Some(shared)
            },
        )?;
        Ok(true)
    }

    fn make_room(&self, held: &mut Held, group: &[&dyn Generations], bytes: u64) -> bool {
        if bytes > self.max_bytes {
            return false;
        }
        let state = self.state.load(Ordering::Relaxed);
        let min_active = self.min_active.load(Ordering::Relaxed);
        let mut counters = (&mut held.bytes, &mut held.entries);
        evict_oldest_until(
            &mut counters,
            state,
            &mut held.exhausted,
            &[min_active, state],
            |(held_bytes, held_entries)| {
                **held_entries >= self.max_entries || **held_bytes > self.max_bytes - bytes
            },
            |_, bound| {
                group
                    .iter()
                    .filter_map(|memo| memo.oldest_before(bound))
                    .min()
            },
            |(held_bytes, held_entries), oldest| {
                for memo in group {
                    let (bytes, count) = memo.evict(oldest);
                    **held_bytes -= bytes;
                    **held_entries -= count;
                }
            },
        )
    }
}

#[derive(Clone, Copy)]
enum BudgetGroup {
    Fits,
    Edges,
    CompactEdges,
}

fn face_fit_bytes(fit: &Arc<FaceFit>) -> Option<u64> {
    use super::project::site::{BlendCacheIssue, BlendUnsolved};
    let (fit, issues) = fit.as_ref();
    let extra: usize = issues
        .iter()
        .map(|(_, issue)| {
            std::mem::size_of_val(issue)
                + match issue {
                    BlendCacheIssue::Unsolved {
                        why: BlendUnsolved::RollingFit { rolling, .. },
                        ..
                    } => rolling.len() + std::mem::size_of::<BlendUnsolved>(),
                    _ => 0,
                }
        })
        .sum();
    surface_bytes(fit.as_ref().map(|fit| &fit.surface))?
        .checked_add(u64_from_index(extra + std::mem::size_of::<FaceFit>()))
}

fn nurbs_surface_bytes(rows: usize, columns: usize, knots: usize) -> Option<u64> {
    type Pole = WeightedPole3<FinitePoint3>;
    let poles = rows
        .checked_mul(columns)
        .and_then(|count| count.checked_mul(std::mem::size_of::<Pole>()));
    let headers = rows.checked_mul(std::mem::size_of::<Vec<Pole>>());
    let knots = knots.checked_mul(std::mem::size_of::<f64>());
    poles
        .zip(headers)
        .and_then(|(poles, headers)| poles.checked_add(headers))
        .zip(knots)
        .and_then(|(bytes, knots)| bytes.checked_add(knots))
        .map(u64_from_index)
}

fn surface_bytes(surface: Option<&NurbsSurface>) -> Option<u64> {
    let Some(surface) = surface else {
        return Some(0);
    };
    let knots = surface
        .u_knots()
        .len()
        .checked_add(surface.v_knots().len())?;
    nurbs_surface_bytes(surface.u_count(), surface.v_count(), knots)
}

fn pcurve_bytes(geometry: &PcurveGeometry) -> Option<u64> {
    match geometry {
        PcurveGeometry::Nurbs { nurbs } => std::mem::size_of_val(nurbs.knots().as_slice())
            .checked_mul(4)
            .map(u64_from_index),
        _ => Some(0),
    }
}

fn curve_bytes(curve: Option<&NurbsCurve>) -> Option<u64> {
    let Some(curve) = curve else {
        return Some(0);
    };
    let poles = curve
        .pole_count()
        .checked_mul(std::mem::size_of::<WeightedPole3<FinitePoint3>>())?;
    poles
        .checked_add(std::mem::size_of_val(curve.knots().as_slice()))
        .map(u64_from_index)
}

fn chart_bytes(chart: Option<&RefinedChart>) -> Option<u64> {
    let left_points = chart.map_or(0, |chart| chart.left_points.len());
    curve_bytes(chart.map(|chart| &chart.curve))?
        .checked_add(u64_from_index(left_points).checked_mul(16)?)
}

pub(crate) trait KeySink {
    fn clear(&mut self);
    fn add(&mut self, words: impl ExactSizeIterator<Item = u64>) -> Option<()>;
    fn nurbs_surface(&mut self, surface: &NurbsSurface) -> Option<()>;

    /// Every field of `surface`, for a sink that holds or mixes each word.
    fn nurbs_surface_words(&mut self, surface: &NurbsSurface) -> Option<()> {
        self.add(
            [
                u64::from(surface.u_degree()),
                u64::from(surface.v_degree()),
                u64::from(surface.u_periodic()),
                u64::from(surface.v_periodic()),
                u64::from(surface.normal_reversed()),
            ]
            .into_iter(),
        )?;
        self.optional(
            surface
                .cache_fit_tolerance()
                .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
        )?;
        self.list(surface.u_knots().as_slice())?;
        self.list(surface.v_knots().as_slice())?;
        match surface.pole_grid() {
            NurbsPoleGrid::Polynomial { rows } => {
                self.add([0, u64_from_index(rows.len())].into_iter())?;
                for row in rows {
                    self.add([u64_from_index(row.len())].into_iter())?;
                    for pole in row {
                        self.numbers(&<[f64; 3]>::from(pole.get()))?;
                    }
                }
            }
            NurbsPoleGrid::Rational { rows } => {
                self.add([1, u64_from_index(rows.len())].into_iter())?;
                for row in rows {
                    self.add([u64_from_index(row.len())].into_iter())?;
                    for pole in row {
                        self.numbers(&<[f64; 3]>::from(pole.point.get()))?;
                        self.numbers(&[pole.weight.get()])?;
                    }
                }
            }
        }
        Some(())
    }

    fn optional(&mut self, value: Option<f64>) -> Option<()> {
        match value {
            Some(value) => self.add([1, value.to_bits()].into_iter()),
            None => self.add([0].into_iter()),
        }
    }

    fn optional_range(&mut self, range: Option<[f64; 2]>) -> Option<()> {
        match range {
            Some([first, last]) => self.add([1, first.to_bits(), last.to_bits()].into_iter()),
            None => self.add([0].into_iter()),
        }
    }

    fn text(&mut self, value: &str) -> Option<()> {
        let bytes = value.as_bytes();
        self.add([u64_from_index(bytes.len())].into_iter())?;
        for chunk in bytes.chunks(8) {
            let mut buf = [0_u8; 8];
            buf[..chunk.len()].copy_from_slice(chunk);
            // endian-exception: reconstructed-scalar
            self.add([u64::from_le_bytes(buf)].into_iter())?;
        }
        Some(())
    }

    fn numbers(&mut self, values: &[f64]) -> Option<()> {
        self.add(values.iter().map(|value| value.to_bits()))
    }

    fn list(&mut self, values: &[f64]) -> Option<()> {
        self.add([u64_from_index(values.len())].into_iter())?;
        self.numbers(values)
    }

    fn points(&mut self, points: &[Point3]) -> Option<()> {
        self.add([u64_from_index(points.len())].into_iter())?;
        for &point in points {
            self.numbers(&<[f64; 3]>::from(point))?;
        }
        Some(())
    }

    fn frame(&mut self, origin: Point3, frame: &OrthonormalFrame3) -> Option<()> {
        self.numbers(&<[f64; 3]>::from(origin))?;
        self.numbers(&<[f64; 3]>::from(*frame.axis().as_raw()))?;
        self.numbers(&<[f64; 3]>::from(*frame.reference().as_raw()))
    }

    fn pcurve(&mut self, pcurve: &PcurveGeometry) -> Option<()> {
        if let PcurveGeometry::Line(line) = pcurve {
            self.add([0].into_iter())?;
            let origin = line.origin().get();
            let dir = *line.direction().as_raw();
            return self.add(
                [
                    2,
                    origin.u.to_bits(),
                    origin.v.to_bits(),
                    dir.u.to_bits(),
                    dir.v.to_bits(),
                ]
                .into_iter(),
            );
        }
        self.add([1].into_iter())?;
        let PcurveGeometry::Nurbs { nurbs } = pcurve else {
            return None;
        };
        self.add([u64::from(nurbs.degree()), u64::from(nurbs.periodic())].into_iter())?;
        self.list(nurbs.knots().as_slice())?;
        let points = nurbs.control_points();
        self.add([u64_from_index(points.len())].into_iter())?;
        for p in points {
            let pt = p.get();
            self.numbers(&[pt.u, pt.v])?;
        }
        match nurbs.weights() {
            Some(weights) => {
                self.add([1, u64_from_index(weights.len())].into_iter())?;
                for w in weights {
                    self.numbers(&[w.get()])?;
                }
            }
            None => self.add([0].into_iter())?,
        }
        Some(())
    }

    fn curve(&mut self, curve: &CurveGeometry) -> Option<()> {
        let CurveGeometry::Solved(curve) = curve else {
            return None;
        };
        self.solved_curve(curve)
    }

    fn solved_curve(&mut self, curve: &SolvedCurveGeometry) -> Option<()> {
        match curve {
            SolvedCurveGeometry::Nurbs(curve) => {
                self.add([0].into_iter())?;
                self.nurbs_curve(curve)
            }
            SolvedCurveGeometry::Line(line) => {
                self.add([1].into_iter())?;
                self.numbers(&<[f64; 3]>::from(line.origin().get()))?;
                self.numbers(&<[f64; 3]>::from(*line.direction().as_raw()))
            }
            SolvedCurveGeometry::Circle(circle) => {
                self.add([2].into_iter())?;
                self.frame(circle.center().get(), circle.frame())?;
                self.numbers(&[circle.radius().get()])
            }
            SolvedCurveGeometry::Ellipse(ellipse) => {
                self.add([3].into_iter())?;
                self.frame(ellipse.center().get(), ellipse.frame())?;
                self.numbers(&[ellipse.major_radius().get(), ellipse.minor_radius().get()])
            }
            _ => None,
        }
    }

    fn surface_geometry(&mut self, surface: &SurfaceGeometry) -> Option<()> {
        let SurfaceGeometry::Solved(surface) = surface else {
            return None;
        };
        self.surface(surface)
    }

    fn surface(&mut self, surface: &SolvedSurfaceGeometry) -> Option<()> {
        match surface {
            SolvedSurfaceGeometry::Nurbs(surface) => {
                self.add([0].into_iter())?;
                self.nurbs_surface(surface)
            }
            SolvedSurfaceGeometry::Plane(plane) => {
                self.add([1].into_iter())?;
                self.frame(plane.origin().get(), plane.frame())
            }
            SolvedSurfaceGeometry::Cylinder(cylinder) => {
                self.add([2].into_iter())?;
                self.frame(cylinder.origin().get(), cylinder.frame())?;
                self.numbers(&[cylinder.radius().get()])
            }
            SolvedSurfaceGeometry::Cone(cone) => {
                self.add([3].into_iter())?;
                self.frame(cone.origin().get(), cone.frame())?;
                self.numbers(&[
                    cone.radius().get(),
                    cone.ratio().get(),
                    cone.half_angle().get(),
                ])
            }
            SolvedSurfaceGeometry::Sphere(sphere) => {
                self.add([4].into_iter())?;
                self.frame(sphere.center().get(), sphere.frame())?;
                self.numbers(&[sphere.radius().get()])
            }
            SolvedSurfaceGeometry::Torus(torus) => {
                self.add([5, u64::from(torus.parameter_frame_reversed())].into_iter())?;
                self.frame(torus.center().get(), torus.frame())?;
                self.numbers(&[torus.major_radius().get(), torus.minor_radius().get()])
            }
            _ => None,
        }
    }

    fn nurbs_curve(&mut self, curve: &NurbsCurve) -> Option<()> {
        self.add([u64::from(curve.degree()), u64::from(curve.periodic())].into_iter())?;
        self.list(curve.knots().as_slice())?;
        match curve.pole_rows() {
            NurbsPoles3::Polynomial { points } => {
                self.add([0, u64_from_index(points.len())].into_iter())?;
                for point in points {
                    self.numbers(&<[f64; 3]>::from(point.get()))?;
                }
            }
            NurbsPoles3::Rational { points } => {
                self.add([1, u64_from_index(points.len())].into_iter())?;
                for pole in points {
                    self.numbers(&<[f64; 3]>::from(pole.point.get()))?;
                    self.numbers(&[pole.weight.get()])?;
                }
            }
        }
        Some(())
    }
}

fn write_blend_inputs(key: &mut impl KeySink, inputs: &BlendInputs<'_>) -> Option<()> {
    let BlendInputs {
        spine,
        supports: [first, second],
        radius,
        boundary,
        vertices,
        tolerance,
    } = *inputs;
    key.curve(spine.curve)?;
    key.surface(first)?;
    key.surface(second)?;
    key.numbers(&[radius, tolerance])?;
    key.points(boundary)?;
    key.points(vertices)?;
    Some(())
}

type SurfaceDigestMap = HashMap<usize, (u64, [u64; 4]), FastBuildHasher>;
type SurfaceDigests = (usize, usize, SurfaceDigestMap);

thread_local! {
    static SURFACE_DIGEST_CACHE: RefCell<Option<SurfaceDigests>> =
        const { RefCell::new(None) };
}

pub(crate) struct SurfaceDigestScope {
    active: bool,
    outer: Option<SurfaceDigests>,
}

impl SurfaceDigestScope {
    pub(crate) fn for_surfaces(surfaces: &[Surface]) -> Self {
        let range = surfaces.as_ptr_range();
        let start = range.start.addr();
        let end = range.end.addr();
        let active = SURFACE_DIGEST_CACHE.with(|cell| {
            let mut borrow = cell.borrow_mut();
            if borrow.is_none() {
                *borrow = Some((start, end, HashMap::with_hasher(FastBuildHasher::default())));
                true
            } else {
                false
            }
        });
        Self {
            active,
            outer: None,
        }
    }

    pub(crate) fn for_surface(surface: &NurbsSurface) -> Self {
        let range = std::slice::from_ref(surface).as_ptr_range();
        let digests = (range.start.addr(), range.end.addr(), HashMap::default());
        Self {
            active: true,
            outer: SURFACE_DIGEST_CACHE.replace(Some(digests)),
        }
    }
}

impl Drop for SurfaceDigestScope {
    fn drop(&mut self) {
        if self.active {
            SURFACE_DIGEST_CACHE.set(self.outer.take());
        }
    }
}

impl KeySink for CompactInputKey {
    fn clear(&mut self) {
        *self = Self::default();
    }

    fn add(&mut self, words: impl ExactSizeIterator<Item = u64>) -> Option<()> {
        let next_words = self.words.checked_add(u64_from_index(words.len()))?;
        self.words = next_words;
        for word in words {
            self.push_word(word);
        }
        Some(())
    }

    fn nurbs_surface(&mut self, surface: &NurbsSurface) -> Option<()> {
        let ptr = std::ptr::from_ref(surface).addr();
        let cached = SURFACE_DIGEST_CACHE.with(|cell| {
            let borrow = cell.borrow();
            let (start, end, map) = borrow.as_ref()?;
            (ptr >= *start && ptr < *end)
                .then(|| map.get(&ptr).copied())
                .flatten()
        });
        let (words, digest) = if let Some(hit) = cached {
            hit
        } else {
            let mut sub = CompactInputKey::default();
            sub.nurbs_surface_words(surface)?;
            let pair = (sub.words, sub.digest);
            SURFACE_DIGEST_CACHE.with(|cell| {
                let mut borrow = cell.borrow_mut();
                if let Some((start, end, map)) = borrow.as_mut() {
                    if ptr >= *start && ptr < *end {
                        map.insert(ptr, pair);
                    }
                }
            });
            pair
        };
        self.add([words, digest[0], digest[1], digest[2], digest[3]].into_iter())
    }
}

#[cfg(test)]
#[derive(Clone, Default, PartialEq, Eq, Hash)]
pub(crate) struct InputKey(Vec<u64>);

#[cfg(test)]
impl KeySink for InputKey {
    fn clear(&mut self) {
        self.0.clear();
    }

    fn add(&mut self, words: impl ExactSizeIterator<Item = u64>) -> Option<()> {
        if self.0.len().checked_add(words.len())? > KEY_WORDS {
            return None;
        }
        self.0.extend(words);
        Some(())
    }

    fn nurbs_surface(&mut self, surface: &NurbsSurface) -> Option<()> {
        self.add(SurfaceKey::new(surface)?.words().iter().copied())
    }
}

#[cfg(test)]
impl InputKey {
    fn new(inputs: &BlendInputs<'_>) -> Option<Self> {
        let mut key = Self::default();
        write_blend_inputs(&mut key, inputs)?;
        Some(key)
    }

    pub(crate) fn bytes(&self) -> u64 {
        u64_from_index(self.0.capacity()) * u64_from_index(std::mem::size_of::<u64>())
    }
}

impl CompactInputKey {
    /// The key of the endpoint check of an intersection curve against the
    /// supports of `context`.
    pub(crate) fn from_support_endpoints(
        index: &cadmpeg_ir::index::ModelIndex<'_>,
        owner: &cadmpeg_ir::geometry::Curve,
        context: &cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext,
        cache_fit_tolerance: Option<f64>,
    ) -> Option<Self> {
        let mut key = Self::default();
        let mut aliases = HashMap::with_hasher(FastBuildHasher::default());
        key.solved_curve(owner.geometry.solved()?)?;
        key.numbers(&[index.ir().tolerances.linear.get()])?;
        key.optional(cache_fit_tolerance)?;
        key.numbers(&context.parameter_range().endpoints())?;
        key.optional_range(index.curve_use_hull(owner.id.as_str()))?;
        for side in context.sides() {
            let (Some(surface_id), Some(pcurve)) = (&side.surface, &side.pcurve) else {
                key.add([0].into_iter())?;
                continue;
            };
            let Some(surface) =
                index.surfaces(surface_id.as_str(), cadmpeg_ir::index::StandardIndex)
            else {
                key.add([1].into_iter())?;
                continue;
            };
            key.add([2].into_iter())?;
            support_endpoint_surface(&mut key, index, surface_id, &mut aliases, 0)?;
            let surface_fit = index
                .procedural_surface_for_surface(
                    surface_id.as_str(),
                    cadmpeg_ir::index::StandardIndex,
                )
                .and_then(cadmpeg_ir::geometry::ProceduralSurface::cache_fit_tolerance)
                .or_else(|| match surface.geometry.solved() {
                    Some(SolvedSurfaceGeometry::Nurbs(nurbs)) => nurbs.cache_fit_tolerance(),
                    _ => None,
                })
                .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get);
            key.optional(surface_fit)?;
            key.optional_range(
                side.pcurve_parameter_range()
                    .map(cadmpeg_ir::scalar::DirectedParameterRange::endpoints),
            )?;
            key.pcurve(&pcurve.geometry)?;
        }
        Some(key)
    }
}

/// The deepest support chain an endpoint-check key encodes; a deeper chain
/// has no key and is checked without the memo.
const SUPPORT_ENDPOINT_CHAIN_DEPTH: usize = 16;

/// Every input the model evaluation of support `id` reads, as the model
/// surface walk takes it: the solved geometry where the walk evaluates the
/// solved cache, and the construction and its supports where the walk
/// evaluates the construction. A surface reached twice is keyed by the order
/// it was first reached, so two keys agree only on the same support graph. A
/// construction the key does not encode leaves the check without a key.
fn support_endpoint_surface(
    key: &mut CompactInputKey,
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    id: &cadmpeg_ir::ids::SurfaceId,
    aliases: &mut HashMap<usize, usize, FastBuildHasher>,
    depth: usize,
) -> Option<()> {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition as Definition;
    if depth > SUPPORT_ENDPOINT_CHAIN_DEPTH {
        return None;
    }
    let Some(carrier) = index.surfaces(id.as_str(), cadmpeg_ir::index::StandardIndex) else {
        return key.add([0].into_iter());
    };
    let next = aliases.len();
    match aliases.entry(std::ptr::from_ref(carrier).addr()) {
        std::collections::hash_map::Entry::Occupied(entry) => {
            return key.add([1, u64_from_index(*entry.get())].into_iter());
        }
        std::collections::hash_map::Entry::Vacant(entry) => {
            entry.insert(next);
        }
    }
    let solved = carrier.geometry.solved();
    let has_cache = !matches!(solved, None | Some(SolvedSurfaceGeometry::Unknown { .. }));
    let cached = |key: &mut CompactInputKey| {
        key.add([2].into_iter())?;
        key.surface(solved?)
    };
    let Some(owner) =
        index.procedural_surface_for_surface(id.as_str(), cadmpeg_ir::index::StandardIndex)
    else {
        return cached(key);
    };
    let definition = owner.definition();
    match definition {
        Definition::Sweep(payload) if payload.native().as_deref().is_none() => cached(key),
        Definition::Blend(payload) if payload.native().is_none() && has_cache => cached(key),
        Definition::Helix { .. } if has_cache => cached(key),
        Definition::CurveBounded { support, .. } => {
            key.add([3].into_iter())?;
            support_endpoint_surface(key, index, support, aliases, depth + 1)
        }
        Definition::Subset(payload) => {
            key.add([4].into_iter())?;
            for range in payload.parameter_ranges() {
                key.numbers(
                    &range
                        .finite_endpoints()
                        .map(cadmpeg_ir::scalar::FiniteReal::get),
                )?;
            }
            for sense in [*payload.u_sense(), *payload.v_sense()] {
                key.add([sense.map_or(0, |sense| 1 + u64::from(sense))].into_iter())?;
            }
            support_endpoint_surface(key, index, payload.support(), aliases, depth + 1)
        }
        Definition::AxisRevolution(_)
        | Definition::Extrusion(_)
        | Definition::LinearSweep(_)
        | Definition::Revolution(_)
        | Definition::Helix { .. }
        | Definition::Ruled { .. }
        | Definition::Sum(_)
        | Definition::Sweep(_)
        | Definition::VariableBlend(_)
        | Definition::Blend(_)
        | Definition::RollingBallJet(_)
        | Definition::Replica { .. } => None,
        _ => match definition.uniform_offset() {
            Some((support, distance)) => {
                key.add([5].into_iter())?;
                key.numbers(&[distance.get()])?;
                support_endpoint_surface(key, index, support, aliases, depth + 1)
            }
            None => cached(key),
        },
    }
}

#[cfg(test)]
mod tests;
