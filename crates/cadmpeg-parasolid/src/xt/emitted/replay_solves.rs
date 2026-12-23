// SPDX-License-Identifier: Apache-2.0
//! Exact geometry solves that successive decodes of one site share.
//!
//! A host that decodes several saved states of one site passes one
//! [`ReplaySolves`] to each decode and calls [`ReplaySolves::next_state`]
//! between them. A solve whose exact inputs an earlier decode solved reuses
//! that result and replays the resource operations it recorded; a solve
//! whose recorded operations the decode would refuse runs again. The decoded
//! output, losses and resource charges do not change.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{
    Arc, Condvar, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard,
};
use std::thread::ThreadId;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, DecodeTrace, ResourceLimit};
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
use cadmpeg_ir::index::FastBuildHasher;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::OrthonormalFrame3;

use crate::xt::carrier::geometry_work::projections::Projections;
use crate::xt::carrier::intersection::SupportUv;
use crate::xt::carrier::nurbs::Parsed as ParsedNurbs;
use crate::xt::emitted::blend_fit::{self, BlendFit, FitFailure, KeyAliases, Side, SolvedSpines};
use crate::xt::emitted::blend_surface::{self, BlendCache, BlendInputs, SolvedBlend, StretchFit};
use crate::xt::emitted::carrier::{self};
use crate::xt::emitted::chart_refine::RefinedChart;
use crate::xt::emitted::project::nurbs::inverse::{
    derive_nurbs_edge_pcurve, NurbsPcurveFailure, NurbsPcurveResolution,
};
use crate::xt::emitted::project::{nurbs_parameter_at_point, InverseResolution};
use crate::xt::emitted::{fit, support};

/// The range of an edge on a chart, whether it reverses, and its larger
/// vertex distance from the chart.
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

type RestateEdgeMemo = RwLock<Memo<(Option<[f64; 2]>, f64), CompactInputKey>>;
type RestatePcurveMemo = RwLock<Memo<(f64, Option<(PcurveGeometry, f64)>), CompactInputKey>>;

struct SharedSolves {
    blend_workers: AtomicUsize,
    projections: Arc<Projections>,
    spines: SolvedSpines,
    sections: RwLock<Memo<Option<Arc<SolvedBlend>>, CompactInputKey>>,
    rolling: RwLock<Memo<Result<BlendFit, FitFailure>, CompactInputKey>>,
    charts: RwLock<Memo<Option<Arc<RefinedChart>>, CompactInputKey>>,
    /// The budget of the blend and chart fits. The other solves have their
    /// own budget, so the edges that a state solves before its blend faces
    /// cannot take the entries of the fits.
    fits: Budget,
    /// The caches fitted over one stretch of spine. A state whose blend face
    /// changed its boundary misses its section fit and can still span the
    /// stretch an earlier state fitted. These entries hold the surfaces of
    /// the section fits again, so they have their own budget.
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
    support_deviations: RwLock<CompactMemo<SupportDevKey, (u64, bool)>>,
    side_departures: RwLock<CompactMemo<SideDepartureKey, (u64, bool)>>,
    support_endpoint_checks: RwLock<CompactMemo<SupportEndpointKey, u8>>,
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
            blend_workers: AtomicUsize::new(0),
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
            waiting_flights: Arc::default(),
            fin_dispatch_shift: AtomicUsize::default(),
            compact_state: AtomicU64::default(),
            compact_min_active: AtomicU64::default(),
            next_state_ordinal: AtomicU64::default(),
            active_states: Mutex::default(),
        }
    }
}

/// The cache of one blend surface and what it states about each face on the
/// surface, by the position of the face among them.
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

/// Wrapper distinguishing a cached `Option` hit from a cache miss.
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
        use super::project::site::{BlendCacheIssue, BlendUnsolved};
        let baseline = &self.baseline;
        baseline.budget.solve_with_wait(
            (ctx, Some(&self.waiting)),
            (&[&baseline.faces, &baseline.charts], &baseline.faces),
            key,
            || run().map(Arc::new),
            |fit| {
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
            },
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

/// The entries and accounted bytes that a group of memos holds.
///
/// States decode on several threads at once, so the memos and their budget
/// are shared. A solve runs outside every lock; a hit gives the stored result
/// and trace, and the caller replays the trace against its own decode.
struct Budget {
    max_bytes: u64,
    max_entries: usize,
    /// The ordinal of the latest state started. A full budget evicts the
    /// entries of the state that used them least recently.
    state: AtomicU64,
    /// The lowest ordinal among currently active state decodes. Retired states
    /// have ordinals below this and are evicted before active siblings.
    min_active: AtomicU64,
    /// The accounted entries, held while an insertion makes room.
    held: Mutex<Held>,
}

impl Default for Budget {
    fn default() -> Self {
        Self::with_caps(CACHE_BYTES, CACHE_ENTRIES)
    }
}

impl Budget {
    fn with_caps(max_bytes: u64, max_entries: usize) -> Self {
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
    /// The state whose own entries fill the budget. Until the next state it
    /// has no entry to evict.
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct CompactInputKey {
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

    pub(crate) fn clear(&mut self) {
        KeySink::clear(self);
    }

    pub(crate) fn add(&mut self, words: impl ExactSizeIterator<Item = u64>) -> Option<()> {
        KeySink::add(self, words)
    }

    pub(crate) fn numbers(&mut self, values: &[f64]) -> Option<()> {
        KeySink::numbers(self, values)
    }

    pub(crate) fn points(&mut self, points: &[Point3]) -> Option<()> {
        KeySink::points(self, points)
    }

    pub(crate) fn pcurve(&mut self, pcurve: &PcurveGeometry) -> Option<()> {
        KeySink::pcurve(self, pcurve)
    }

    pub(crate) fn curve(&mut self, curve: &CurveGeometry) -> Option<()> {
        KeySink::curve(self, curve)
    }

    pub(crate) fn solved_curve(&mut self, curve: &SolvedCurveGeometry) -> Option<()> {
        KeySink::solved_curve(self, curve)
    }

    pub(crate) fn nurbs_curve(&mut self, curve: &NurbsCurve) -> Option<()> {
        KeySink::nurbs_curve(self, curve)
    }

    pub(crate) fn nurbs_surface(&mut self, surface: &NurbsSurface) -> Option<()> {
        KeySink::nurbs_surface(self, surface)
    }

    pub(crate) fn surface_geometry(&mut self, surface: &SurfaceGeometry) -> Option<()> {
        KeySink::surface_geometry(self, surface)
    }

    pub(crate) fn surface(&mut self, surface: &SolvedSurfaceGeometry) -> Option<()> {
        KeySink::surface(self, surface)
    }
}

impl MemoKey for CompactInputKey {
    fn key_bytes(&self) -> u64 {
        u64_from_index(std::mem::size_of::<Self>())
    }
}

struct Memo<T, K = CompactInputKey> {
    entries: HashMap<K, Entry<T>, FastBuildHasher>,
    /// The solves a thread runs now. Another thread that needs one of them
    /// waits for its result instead of running it again.
    running: HashMap<K, Arc<Flight<T>>, FastBuildHasher>,
}

impl<T, K> Default for Memo<T, K> {
    fn default() -> Self {
        Self {
            entries: HashMap::default(),
            running: HashMap::default(),
        }
    }
}

/// A solve's result and the decode operations it recorded.
type Shared<T> = (T, Arc<DecodeTrace>);

/// Where a running solve is.
enum Outcome<T> {
    Running,
    Solved(Shared<T>),
    /// The solve ended with no result to share: a refusal, or a panic.
    Unshared,
}

/// A solve one thread runs and others wait for.
struct Flight<T> {
    outcome: Mutex<Outcome<T>>,
    done: Condvar,
    /// The thread that runs the solve. A solve that needs its own key runs
    /// it again instead of waiting for itself.
    runner: ThreadId,
}

impl<T: Clone> Flight<T> {
    fn new() -> Self {
        Self {
            outcome: Mutex::new(Outcome::Running),
            done: Condvar::new(),
            runner: std::thread::current().id(),
        }
    }

    fn wait(&self) -> Option<Shared<T>> {
        let mut outcome = lock(&self.outcome);
        loop {
            match &*outcome {
                Outcome::Running => {}
                Outcome::Solved(shared) => return Some(shared.clone()),
                Outcome::Unshared => return None,
            }
            outcome = self
                .done
                .wait(outcome)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// Ends a running solve, on every return and unwind of the thread that runs
/// it.
struct Landing<'m, T, K: MemoKey = CompactInputKey> {
    memo: &'m RwLock<Memo<T, K>>,
    key: K,
    flight: Arc<Flight<T>>,
    outcome: Option<Shared<T>>,
}

impl<T, K: MemoKey> Drop for Landing<'_, T, K> {
    fn drop(&mut self) {
        write_lock(self.memo).running.remove(&self.key);
        *lock(&self.flight.outcome) = self
            .outcome
            .take()
            .map_or(Outcome::Unshared, Outcome::Solved);
        self.flight.done.notify_all();
    }
}

struct Entry<T> {
    result: T,
    trace: Arc<DecodeTrace>,
    /// The bytes the budget accounts for the entry.
    bytes: u64,
    /// The last state that used the entry.
    used: AtomicU64,
}

/// The value behind `mutex`, also after a thread panicked while it held it.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The shared value behind `rw`, also after a thread panicked while it held it.
fn read_lock<T>(rw: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    rw.read().unwrap_or_else(PoisonError::into_inner)
}

/// The exclusive value behind `rw`, also after a thread panicked while it held it.
fn write_lock<T>(rw: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    rw.write().unwrap_or_else(PoisonError::into_inner)
}

/// The memos of one budget, by the states that last used their entries.
trait Generations {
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
            entry.used.store(state, Ordering::Relaxed);
            entry.value
        })
    }

    fn insert(&mut self, key: K, value: V, state: u64, min_active: u64) {
        if self.entries.contains_key(&key) {
            return;
        }
        while self.entries.len() >= COMPACT_CACHE_ENTRIES {
            if self.exhausted == Some(state) {
                return;
            }
            let oldest = self
                .entries
                .values()
                .map(|entry| entry.used.load(Ordering::Relaxed))
                .filter(|&used| used < min_active)
                .min()
                .or_else(|| {
                    self.entries
                        .values()
                        .map(|entry| entry.used.load(Ordering::Relaxed))
                        .filter(|&used| used < state)
                        .min()
                });
            let Some(oldest) = oldest else {
                self.exhausted = Some(state);
                return;
            };
            self.entries
                .retain(|_, entry| entry.used.load(Ordering::Relaxed) != oldest);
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

/// Canonical bit-exact geometry stamp for compact cross-state memos.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SupportStamp {
    hash: [u64; 2],
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct SupportDevKey {
    curve: SupportStamp,
    surface: SupportStamp,
}

/// A chart, one of its support surfaces, and one support pcurve of that
/// surface.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct SideDepartureKey {
    chart: SupportStamp,
    surface: SupportStamp,
    pcurve: SupportStamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct SupportEndpointKey {
    curve: SupportStamp,
    surfaces: [Option<SupportStamp>; 2],
    context_hash: [u64; 2],
}

pub(super) struct BlendWorkers<'a> {
    active: &'a AtomicUsize,
    pub(super) count: usize,
}

impl Drop for BlendWorkers<'_> {
    fn drop(&mut self) {
        self.active.fetch_sub(self.count, Ordering::Relaxed);
    }
}

/// Worker reservation held by a host phase that shares the site's thread budget.
pub struct FitWorkers<'a>(BlendWorkers<'a>);

impl FitWorkers<'_> {
    /// Number of worker threads leased to this caller (`0` means run serially).
    #[must_use]
    pub const fn count(&self) -> usize {
        self.0.count
    }
}

/// Reservation of active state-decode threads against the shared worker budget.
pub struct StateWorkers<'a> {
    active: &'a AtomicUsize,
    count: usize,
}

impl Drop for StateWorkers<'_> {
    fn drop(&mut self) {
        self.active.fetch_sub(self.count, Ordering::Relaxed);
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

    pub(super) fn blend_workers(&self, requested: usize) -> BlendWorkers<'_> {
        self.blend_workers_within(requested, cadmpeg_core::parallelism())
    }

    pub(super) fn blend_workers_within(&self, requested: usize, limit: usize) -> BlendWorkers<'_> {
        let available = |active: usize| {
            let waiting = self.shared.waiting_flights.load(Ordering::Relaxed);
            let idle = match active.checked_sub(waiting) {
                Some(busy) => limit.checked_sub(busy),
                None => Some(limit),
            };
            let Some(idle) = idle else {
                return 0;
            };
            let count = requested.min(idle);
            if count >= 2 {
                count
            } else {
                0
            }
        };
        let mut active = self.shared.blend_workers.load(Ordering::Relaxed);
        let count = loop {
            let count = available(active);
            match self.shared.blend_workers.compare_exchange_weak(
                active,
                active + count,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break count,
                Err(actual) => active = actual,
            }
        };
        BlendWorkers {
            active: &self.shared.blend_workers,
            count,
        }
    }

    /// Lease up to `requested` workers without exceeding the shared concurrency budget.
    #[must_use]
    pub fn fit_workers(&self, requested: usize) -> FitWorkers<'_> {
        FitWorkers(self.blend_workers(requested))
    }

    #[cfg(test)]
    pub(super) fn fit_workers_within(&self, requested: usize, limit: usize) -> FitWorkers<'_> {
        FitWorkers(self.blend_workers_within(requested, limit))
    }

    /// Reserve `requested` active state-decode threads against the shared worker budget.
    #[must_use]
    pub fn reserve_state_workers(&self, requested: usize) -> StateWorkers<'_> {
        self.reserve_state_workers_within(requested, cadmpeg_core::parallelism())
    }

    fn reserve_state_workers_within(&self, requested: usize, limit: usize) -> StateWorkers<'_> {
        let mut active = self.shared.blend_workers.load(Ordering::Relaxed);
        let count = loop {
            let count = if active >= limit {
                0
            } else {
                (limit - active).min(requested)
            };
            match self.shared.blend_workers.compare_exchange_weak(
                active,
                active + count,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break count,
                Err(actual) => active = actual,
            }
        };
        StateWorkers {
            active: &self.shared.blend_workers,
            count,
        }
    }

    /// Stamp solved curve geometry for compact cross-state memos.
    #[must_use]
    pub fn support_curve_stamp(&self, curve: &CurveGeometry) -> Option<SupportStamp> {
        let hash = hash_curve_geometry(curve)?;
        Some(SupportStamp { hash })
    }

    /// Stamp solved surface geometry for compact cross-state memos.
    #[must_use]
    pub fn support_surface_stamp(&self, surface: &SurfaceGeometry) -> Option<SupportStamp> {
        let hash = hash_surface_geometry(surface)?;
        Some(SupportStamp { hash })
    }

    /// Memoize a pure `support_deviation` check across unchanged states; refusals are never cached.
    ///
    /// # Errors
    ///
    /// Propagates any resource limit returned by `run`.
    pub fn support_deviation(
        &self,
        curve: Option<SupportStamp>,
        surface: Option<SupportStamp>,
        run: impl FnOnce() -> Result<(f64, bool), ResourceLimit>,
    ) -> Result<(f64, bool), ResourceLimit> {
        let (Some(curve), Some(surface)) = (curve, surface) else {
            return run();
        };
        let key = SupportDevKey { curve, surface };
        let state = self.shared.compact_state.load(Ordering::Relaxed);
        let hit = read_lock(&self.shared.support_deviations).get(&key, state);
        if let Some((bits, complete)) = hit {
            return Ok((f64::from_bits(bits), complete));
        }
        let (maximum, complete) = run()?;
        let min_active = self.shared.compact_min_active.load(Ordering::Relaxed);
        write_lock(&self.shared.support_deviations).insert(
            key,
            (maximum.to_bits(), complete),
            state,
            min_active,
        );
        Ok((maximum, complete))
    }

    /// Stamp a support pcurve over the construction interval `solved` and the
    /// pcurve's own parameter range, for compact cross-state memos.
    #[must_use]
    pub fn support_pcurve_stamp(
        &self,
        pcurve: &PcurveGeometry,
        solved: [f64; 2],
        pcurve_range: Option<[f64; 2]>,
    ) -> Option<SupportStamp> {
        let mut mix = HashMix::new();
        mix_pcurve(&mut mix, pcurve)?;
        mix.write_f64(solved[0]);
        mix.write_f64(solved[1]);
        match pcurve_range {
            Some([low, high]) => {
                mix.write_u64(1);
                mix.write_f64(low);
                mix.write_f64(high);
            }
            None => mix.write_u64(0),
        }
        Some(SupportStamp {
            hash: mix.finish_u64_pair(),
        })
    }

    /// Memoize a pure side-pcurve departure measurement across unchanged
    /// states; refusals and lanes without a stamp are never cached.
    ///
    /// # Errors
    ///
    /// Propagates any resource limit returned by `run`.
    pub fn support_side_departure(
        &self,
        chart: Option<SupportStamp>,
        surface: Option<SupportStamp>,
        pcurve: Option<SupportStamp>,
        run: impl FnOnce() -> Result<(f64, bool), ResourceLimit>,
    ) -> Result<(f64, bool), ResourceLimit> {
        let (Some(chart), Some(surface), Some(pcurve)) = (chart, surface, pcurve) else {
            return run();
        };
        let key = SideDepartureKey {
            chart,
            surface,
            pcurve,
        };
        let state = self.shared.compact_state.load(Ordering::Relaxed);
        let hit = read_lock(&self.shared.side_departures).get(&key, state);
        if let Some((bits, complete)) = hit {
            return Ok((f64::from_bits(bits), complete));
        }
        let (maximum, complete) = run()?;
        let min_active = self.shared.compact_min_active.load(Ordering::Relaxed);
        write_lock(&self.shared.side_departures).insert(
            key,
            (maximum.to_bits(), complete),
            state,
            min_active,
        );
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

    pub(crate) fn is_fin_endpoint_running(&self, key: &CompactInputKey) -> bool {
        read_lock(&self.shared.fin_endpoints)
            .running
            .get(key)
            .is_some_and(|flight| flight.runner != std::thread::current().id())
    }

    pub(crate) fn fin_endpoint(
        &self,
        ctx: &DecodeContext<'_>,
        key: Option<CompactInputKey>,
        run: impl FnOnce() -> Result<Option<[Point3; 2]>, cadmpeg_core::decode::ResourceLimit>,
    ) -> Result<Option<[Point3; 2]>, cadmpeg_core::decode::ResourceLimit> {
        self.shared.fin_budget.solve_with_wait(
            (ctx, Some(&self.shared.waiting_flights)),
            (&[&self.shared.fin_endpoints], &self.shared.fin_endpoints),
            key,
            run,
            |_| Some(u64_from_index(std::mem::size_of::<Option<[Point3; 2]>>())),
        )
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
        key: &SupportEndpointKey,
    ) -> Option<u8> {
        if ctx.resource_refusal().is_some() {
            return None;
        }
        let state = self.shared.compact_state.load(Ordering::Relaxed);
        read_lock(&self.shared.support_endpoint_checks).get(key, state)
    }

    pub(crate) fn record_support_endpoint_check(
        &self,
        ctx: &DecodeContext<'_>,
        key: Option<SupportEndpointKey>,
        mask: u8,
    ) {
        if ctx.resource_refusal().is_some() {
            return;
        }
        let Some(key) = key else {
            return;
        };
        let state = self.shared.compact_state.load(Ordering::Relaxed);
        let min_active = self.shared.compact_min_active.load(Ordering::Relaxed);
        write_lock(&self.shared.support_endpoint_checks).insert(key, mask, state, min_active);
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

    /// Read rail orders in input order, sharing worker capacity with blend fits.
    /// A refused fork and the remaining items run on the caller.
    ///
    /// # Errors
    ///
    /// Propagates the refusal of `read`.
    pub(crate) fn rail_starts<I: Sync>(
        solves: Option<&Self>,
        ctx: &DecodeContext<'_>,
        workers: usize,
        items: &[I],
        read: impl Fn(&DecodeContext<'_>, &I) -> Result<Option<usize>, ResourceLimit> + Sync,
    ) -> Result<Vec<Option<usize>>, ResourceLimit> {
        // Forks draw from one pool. A later rail can otherwise spend the
        // last entity before an earlier cached rail replays its charge.
        // Limit speculation only; unstarted items still run in input order.
        let speculative = usize::try_from(ctx.policy().limits.max_entities)
            .map_or(items.len(), |limit| items.len().min(limit));
        let leased = workers.min(speculative);
        let permit = solves.map(|shared| shared.blend_workers(leased));
        let fork_workers = permit.as_ref().map_or(leased, |permit| permit.count);
        let shared_projections = solves.map(|site| &site.shared.projections);
        let mut starts = if fork_workers > 1 {
            ctx.fork_prefix(fork_workers, &items[..speculative], |ctx, item| {
                Projections::scoped(shared_projections, || read(ctx, item)).ok()
            })
        } else {
            Vec::new()
        };
        drop(permit);
        if starts.len() == items.len() {
            return Ok(starts);
        }
        Projections::scoped(shared_projections, || {
            for item in items.iter().skip(starts.len()) {
                starts.push(read(ctx, item)?);
            }
            Ok(starts)
        })
    }

    /// Start the next state. The entries the earlier states used stay until
    /// a full budget evicts them, least recent state first.
    pub fn next_state(&self) {
        self.shared.projections.next_state();
        let ordinal = self
            .shared
            .next_state_ordinal
            .fetch_add(1, Ordering::Relaxed)
            + 1;
        let min_active = {
            let active = lock(&self.shared.active_states);
            active.iter().next().copied().unwrap_or(ordinal)
        };
        self.advance_state(ordinal, min_active);
    }

    /// Begin decoding one state under a guard that pins its active ordinal so
    /// sibling workers evict retired states before active siblings.
    #[must_use]
    pub fn begin_state(&self) -> ActiveState<'_> {
        self.shared.projections.next_state();
        let ordinal = self
            .shared
            .next_state_ordinal
            .fetch_add(1, Ordering::Relaxed)
            + 1;
        let min_active = {
            let mut active = lock(&self.shared.active_states);
            active.insert(ordinal);
            active.iter().next().copied().unwrap_or(ordinal)
        };
        self.advance_state(ordinal, min_active);
        ActiveState {
            solves: self,
            ordinal,
        }
    }

    fn advance_state(&self, ordinal: u64, min_active: u64) {
        self.shared
            .compact_state
            .fetch_max(ordinal, Ordering::Relaxed);
        self.shared
            .compact_min_active
            .store(min_active, Ordering::Relaxed);
        if let Some(version) = self.version() {
            for budget in [&version.baseline.rail_budget, &version.baseline.budget] {
                budget.state.fetch_max(ordinal, Ordering::Relaxed);
                budget.min_active.store(min_active, Ordering::Relaxed);
            }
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
        ] {
            budget.state.fetch_max(ordinal, Ordering::Relaxed);
            budget.min_active.store(min_active, Ordering::Relaxed);
        }
    }

    fn set_min_active(&self, min_active: u64) {
        self.shared
            .compact_min_active
            .store(min_active, Ordering::Relaxed);
        if let Some(version) = self.version() {
            version
                .baseline
                .rail_budget
                .min_active
                .store(min_active, Ordering::Relaxed);
            version
                .baseline
                .budget
                .min_active
                .store(min_active, Ordering::Relaxed);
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
        ] {
            budget.min_active.store(min_active, Ordering::Relaxed);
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
        let group: [&dyn Generations; 3] = [
            &self.shared.sections,
            &self.shared.rolling,
            &self.shared.charts,
        ];
        self.shared.fits.solve_with_wait(
            (ctx, Some(&self.shared.waiting_flights)),
            (&group, memo),
            key,
            run,
            heap_bytes,
        )
    }

    fn edge<T: Clone>(
        &self,
        ctx: &DecodeContext<'_>,
        memo: &RwLock<Memo<T, CompactInputKey>>,
        key: Option<CompactInputKey>,
        run: impl FnOnce() -> Result<T, CodecError>,
        heap_bytes: impl FnOnce(&T) -> Option<u64>,
    ) -> Result<T, CodecError> {
        let group: [&dyn Generations; 6] = [
            &self.shared.covers,
            &self.shared.vertex_misses,
            &self.shared.chart_ranges,
            &self.shared.edge_pcurves,
            &self.shared.surface_curves,
            &self.shared.blend_pcurves,
        ];
        self.shared
            .edges
            .solve(ctx, &group, memo, key, run, heap_bytes)
    }

    fn compact_edge<T: Clone>(
        &self,
        ctx: &DecodeContext<'_>,
        memo: &RwLock<Memo<T, CompactInputKey>>,
        key: Option<CompactInputKey>,
        run: impl FnOnce() -> Result<T, CodecError>,
    ) -> Result<T, CodecError> {
        let group: [&dyn Generations; 2] = [
            &self.shared.curve_parameters,
            &self.shared.surface_residuals,
        ];
        self.shared
            .compact_edges
            .solve(ctx, &group, memo, key, run, |_| Some(0))
    }

    /// The parameter of `point` on `curve`, reused where `solves` holds the
    /// same inversion.
    ///
    /// # Errors
    ///
    /// Propagates an evaluator's resource refusal.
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

    /// The cache [`blend_surface::solve`] gives for `inputs`, reused from an
    /// earlier state where `solves` holds it.
    ///
    /// # Errors
    ///
    /// Propagates an evaluator's resource refusal.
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
        stretch: blend_surface::SpineExtent,
        fit: &dyn Fn() -> StretchFit,
    ) -> Result<Option<Arc<BlendCache>>, CodecError> {
        let Some(solves) = solves else {
            return fit().map(|cache| cache.map(Arc::new));
        };
        let key = (|| {
            let mut key = CompactInputKey::default();
            key.curve(inputs.spine)?;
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

    /// The cache [`blend_fit::fit`] gives for a rolling ball between `sides`,
    /// reused from an earlier state where `solves` holds it.
    ///
    /// # Errors
    ///
    /// Propagates an evaluator's resource refusal.
    pub(crate) fn fit_rolling(
        solves: Option<&Self>,
        ctx: &DecodeContext<'_>,
        spine: &CurveGeometry,
        sides: [Side<'_, '_>; 2],
        signed_radius: f64,
        vertices: &[Point3],
        solved_spines: &SolvedSpines,
    ) -> Result<Result<BlendFit, FitFailure>, CodecError> {
        let Some(solves) = solves else {
            return blend_fit::fit(ctx, spine, sides, signed_radius, vertices, solved_spines);
        };
        let key = (|| {
            let mut key = CompactInputKey::default();
            let mut aliases = KeyAliases::new();
            key.curve(spine)?;
            for side in &sides {
                side.write_key(&mut key, &mut aliases)?;
            }
            key.numbers(&[signed_radius])?;
            key.points(vertices)?;
            Some(key)
        })();
        solves.fit(
            ctx,
            &solves.shared.rolling,
            key,
            || blend_fit::fit(ctx, spine, sides, signed_radius, vertices, solved_spines),
            |fit| surface_bytes(fit.as_ref().ok().map(|fit| &fit.surface)),
        )
    }

    /// Reuse a blend-face fit across Current and Saved States on a pure
    /// geometry key (without `face.id`). Callers restamp `issue.face` on hit.
    pub(crate) fn face_shared(
        &self,
        ctx: &DecodeContext<'_>,
        key: Option<CompactInputKey>,
        run: impl FnOnce() -> Result<FaceFit, CodecError>,
    ) -> Result<Arc<FaceFit>, CodecError> {
        use super::project::site::{BlendCacheIssue, BlendUnsolved};
        self.shared.face_budget.solve_with_wait(
            (ctx, Some(&self.shared.waiting_flights)),
            (&[&self.shared.faces], &self.shared.faces),
            key,
            || run().map(Arc::new),
            |fit| {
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
            },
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

    /// Reuse a refined chart (or `None` when stored chord accuracy already holds)
    /// across equal keys on the site's shared chart memo for both Current and
    /// Saved States.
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

    pub(crate) fn pcurve_on_cache(
        &self,
        ctx: &DecodeContext<'_>,
        (chart, geometry, cache, allowed, ends): (
            &CurveGeometry,
            &PcurveGeometry,
            &NurbsSurface,
            f64,
            Option<[Point3; 2]>,
        ),
        run: impl FnOnce() -> Result<Option<PcurveGeometry>, CodecError>,
    ) -> Result<Option<Arc<PcurveGeometry>>, CodecError> {
        let key = (|| {
            let mut key = CompactInputKey::default();
            key.curve(chart)?;
            key.pcurve(geometry)?;
            key.nurbs_surface(cache)?;
            key.numbers(&[allowed])?;
            match ends {
                Some(ends) => {
                    key.add([1].into_iter())?;
                    key.points(&ends)?;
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
        if ctx.resource_refusal().is_some() {
            return None;
        }
        let state = self
            .shared
            .intersection_support_uv_budget
            .state
            .load(Ordering::Relaxed);
        let hit = read_lock(&self.shared.intersection_support_uvs)
            .entries
            .get(key)
            .map(|entry| {
                entry.used.store(state, Ordering::Relaxed);
                (entry.result.clone(), Arc::clone(&entry.trace))
            });
        hit.and_then(|((uv, work_used), trace)| {
            (can_charge(work_used) && ctx.accept_trace(&trace)).then_some((uv, work_used))
        })
    }

    pub(crate) fn store_intersection_support_uv(
        &self,
        ctx: &DecodeContext<'_>,
        mut key: CompactInputKey,
        result: (SupportUv, usize),
        trace: DecodeTrace,
    ) {
        if ctx.resource_refusal().is_some() {
            return;
        }
        let state = self
            .shared
            .intersection_support_uv_budget
            .state
            .load(Ordering::Relaxed);
        let trace = Arc::new(trace);
        key.shrink_storage();
        let count: usize = result
            .0
            .iter()
            .flatten()
            .map(|lane| lane.as_slice().len())
            .sum();
        let Some(entry_bytes) = count
            .checked_mul(std::mem::size_of::<[f64; 2]>())
            .map(u64_from_index)
        else {
            return;
        };
        let Some(bytes) = key
            .key_bytes()
            .checked_add(trace.retained_bytes_estimate())
            .and_then(|sum| sum.checked_add(entry_bytes))
        else {
            return;
        };
        let mut held = lock(&self.shared.intersection_support_uv_budget.held);
        if self.shared.intersection_support_uv_budget.make_room(
            &mut held,
            &[&self.shared.intersection_support_uvs],
            bytes,
        ) {
            let mut memo = write_lock(&self.shared.intersection_support_uvs);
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

    /// Whether every point lies within `allowed` of `cache`, as
    /// [`blend_surface::covers`] answers, reused from an earlier state where
    /// `solves` holds it.
    ///
    /// # Errors
    ///
    /// Propagates an evaluator's resource refusal.
    pub(crate) fn covers(
        solves: Option<&Self>,
        ctx: &DecodeContext<'_>,
        cache: &BlendCache,
        spine: &CurveGeometry,
        points: &[Point3],
        allowed: f64,
    ) -> Result<Option<bool>, CodecError> {
        let run = || blend_surface::covers(ctx, cache, spine, points, allowed);
        let Some(solves) = solves else {
            return run();
        };
        let key = (|| {
            let mut key = CompactInputKey::default();
            key.curve(spine)?;
            key.nurbs_surface(&cache.surface)?;
            key.numbers(&[cache.fit_tolerance, allowed])?;
            key.points(points)?;
            Some(key)
        })();
        solves.edge(ctx, &solves.shared.covers, key, run, |_| Some(0))
    }

    /// The largest distance of a vertex from `cache`, or `None` when one does
    /// not project onto `spine`, as [`blend_surface::vertex_miss`] answers,
    /// reused from an earlier state where `solves` holds it.
    ///
    /// # Errors
    ///
    /// Propagates an evaluator's resource refusal.
    pub(crate) fn vertex_miss(
        solves: Option<&Self>,
        ctx: &DecodeContext<'_>,
        cache: &BlendCache,
        spine: &CurveGeometry,
        vertices: &[Point3],
    ) -> Result<Option<f64>, CodecError> {
        let run = || blend_surface::vertex_miss(ctx, cache, spine, vertices);
        let Some(solves) = solves else {
            return run();
        };
        let key = (|| {
            let mut key = CompactInputKey::default();
            key.curve(spine)?;
            key.nurbs_surface(&cache.surface)?;
            key.points(vertices)?;
            Some(key)
        })();
        solves.edge(ctx, &solves.shared.vertex_misses, key, run, |_| Some(0))
    }

    /// The pcurve of an edge on a NURBS face, or the carrier error that
    /// stops it.
    pub(crate) fn edge_pcurve(
        solves: Option<&Self>,
        ctx: &DecodeContext<'_>,
        surface: &NurbsSurface,
        curve: &NurbsCurve,
        range: [f64; 2],
    ) -> Result<Result<NurbsPcurveResolution, NurbsError>, CodecError> {
        let run = || match derive_nurbs_edge_pcurve(ctx, surface, curve, range) {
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

    /// The cubic B-curve [`fit::fit_curve`] fits to `pcurve` on `support`
    /// over `range`, split at `breaks`, reused from an earlier state where
    /// `solves` holds it.
    ///
    /// # Errors
    ///
    /// Propagates an evaluator's resource refusal.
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

/// What a memo holds for a key when a solve looks it up.
enum Found<T> {
    Stored(T, Arc<DecodeTrace>),
    Running(Arc<Flight<T>>),
    Missing(Arc<Flight<T>>),
}

impl Budget {
    fn lookup<T: Clone, K: MemoKey>(
        &self,
        ctx: &DecodeContext<'_>,
        memo: &RwLock<Memo<T, K>>,
        key: &K,
    ) -> Option<T> {
        let state = self.state.load(Ordering::Relaxed);
        let hit = read_lock(memo).entries.get(key).map(|entry| {
            entry.used.store(state, Ordering::Relaxed);
            (entry.result.clone(), Arc::clone(&entry.trace))
        });
        hit.and_then(|(result, trace)| ctx.accept_trace(&trace).then_some(result))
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
        let Some(mut key) = key else {
            return run();
        };
        let state = self.state.load(Ordering::Relaxed);
        let hit = read_lock(memo).entries.get(&key).map(|entry| {
            entry.used.store(state, Ordering::Relaxed);
            (entry.result.clone(), Arc::clone(&entry.trace))
        });
        if let Some((result, trace)) = hit {
            if ctx.accept_trace(&trace) {
                return Ok(result);
            }
            return run();
        }
        let found = {
            let mut memo = write_lock(memo);
            if let Some(entry) = memo.entries.get(&key) {
                entry.used.store(state, Ordering::Relaxed);
                Found::Stored(entry.result.clone(), Arc::clone(&entry.trace))
            } else if let Some(flight) = memo
                .running
                .get(&key)
                .filter(|flight| flight.runner != std::thread::current().id())
            {
                Found::Running(Arc::clone(flight))
            } else {
                let flight = Arc::new(Flight::new());
                memo.running.insert(key.clone(), Arc::clone(&flight));
                Found::Missing(flight)
            }
        };
        let flight = match found {
            Found::Stored(result, trace) => {
                if ctx.accept_trace(&trace) {
                    return Ok(result);
                }
                return run();
            }
            Found::Running(flight) => {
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
                let res = flight.wait();
                drop(wait_guard);
                return match res {
                    Some((result, trace)) if ctx.accept_trace(&trace) => Ok(result),
                    _ => run(),
                };
            }
            Found::Missing(flight) => flight,
        };
        let mut landing = Landing {
            memo,
            key: key.clone(),
            flight,
            outcome: None,
        };
        let (result, trace) = ctx.record_trace(run);
        let result = result?;
        if ctx.resource_refusal().is_none() {
            let trace = Arc::new(trace);
            landing.outcome = Some((result.clone(), Arc::clone(&trace)));
            key.shrink_storage();
            let bytes = (|| {
                key.key_bytes()
                    .checked_add(trace.retained_bytes_estimate())?
                    .checked_add(heap_bytes(&result)?)
            })();
            if let Some(bytes) = bytes {
                let mut held = lock(&self.held);
                if self.make_room(&mut held, group, bytes) {
                    let mut memo = write_lock(memo);
                    if !memo.entries.contains_key(&key) && memo.entries.try_reserve(1).is_ok() {
                        memo.entries.insert(
                            key,
                            Entry {
                                result: result.clone(),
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
        }
        Ok(result)
    }

    /// Whether an entry of `bytes` fits once the budget evicts the entries
    /// that earlier states used, preferring retired states below `min_active`
    /// before active sibling states.
    fn make_room(&self, held: &mut Held, group: &[&dyn Generations], bytes: u64) -> bool {
        if bytes > self.max_bytes {
            return false;
        }
        let state = self.state.load(Ordering::Relaxed);
        let min_active = self.min_active.load(Ordering::Relaxed);
        while held.entries >= self.max_entries || held.bytes > self.max_bytes - bytes {
            if held.exhausted == Some(state) {
                return false;
            }
            let oldest = group
                .iter()
                .filter_map(|memo| memo.oldest_before(min_active))
                .min()
                .or_else(|| {
                    group
                        .iter()
                        .filter_map(|memo| memo.oldest_before(state))
                        .min()
                });
            let Some(oldest) = oldest else {
                held.exhausted = Some(state);
                return false;
            };
            for memo in group {
                let (bytes, count) = memo.evict(oldest);
                held.bytes -= bytes;
                held.entries -= count;
            }
        }
        true
    }
}

/// Bytes one NURBS surface keeps for `rows` × `columns` poles and `knots`
/// knot values, or `None` past `u64`. Rational poles are the larger form, so
/// the count bounds either form.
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

/// The heap a NURBS pcurve holds: its knots and, at most, as many
/// homogeneous poles.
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
    curve_bytes(chart.map(|chart| &chart.curve))
}

pub(crate) trait KeySink {
    fn clear(&mut self);
    fn add(&mut self, words: impl ExactSizeIterator<Item = u64>) -> Option<()>;
    fn nurbs_surface(&mut self, surface: &NurbsSurface) -> Option<()>;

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
                self.add([5].into_iter())?;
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
    key.curve(spine)?;
    key.surface(first)?;
    key.surface(second)?;
    key.numbers(&[radius, tolerance])?;
    key.points(boundary)?;
    key.points(vertices)?;
    Some(())
}

type SurfaceDigestMap = HashMap<usize, (u64, [u64; 4]), FastBuildHasher>;

thread_local! {
    static SURFACE_DIGEST_CACHE: RefCell<Option<(usize, usize, SurfaceDigestMap)>> =
        const { RefCell::new(None) };
}

pub(crate) struct SurfaceDigestScope {
    active: bool,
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
        Self { active }
    }
}

impl Drop for SurfaceDigestScope {
    fn drop(&mut self) {
        if self.active {
            SURFACE_DIGEST_CACHE.with(|cell| {
                *cell.borrow_mut() = None;
            });
        }
    }
}

impl CompactInputKey {
    fn nurbs_surface_raw(&mut self, surface: &NurbsSurface) -> Option<()> {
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
        match surface.cache_fit_tolerance() {
            Some(tol) => self.add([1, tol.get().to_bits()].into_iter())?,
            None => self.add([0].into_iter())?,
        }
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
            sub.nurbs_surface_raw(surface)?;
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

/// Exact solve inputs, including the sign of zero on every floating lane.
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

    pub(crate) fn add(&mut self, words: impl ExactSizeIterator<Item = u64>) -> Option<()> {
        KeySink::add(self, words)
    }

    pub(crate) fn curve(&mut self, curve: &CurveGeometry) -> Option<()> {
        KeySink::curve(self, curve)
    }

    pub(crate) fn surface_geometry(&mut self, surface: &SurfaceGeometry) -> Option<()> {
        KeySink::surface_geometry(self, surface)
    }
}

struct HashMix {
    fast: <FastBuildHasher as std::hash::BuildHasher>::Hasher,
    alt: u64,
}

impl HashMix {
    const ALT_SEED: u64 = 0xd6e8_feb8_6659_fd93_u64;
    const ALT_MULT: u64 = 0xa076_1d64_78bd_642f_u64;

    fn new() -> Self {
        Self {
            fast: std::hash::BuildHasher::build_hasher(&FastBuildHasher::default()),
            alt: Self::ALT_SEED,
        }
    }

    #[inline]
    fn write_u64(&mut self, value: u64) {
        std::hash::Hasher::write_u64(&mut self.fast, value);
        let mixed = (self.alt ^ value).rotate_left(31);
        // wrapping-exception: 64-bit multiplicative hash mixing operates modulo 2^64
        self.alt = mixed.wrapping_mul(Self::ALT_MULT);
    }

    #[inline]
    fn write_f64(&mut self, value: f64) {
        self.write_u64(value.to_bits());
    }

    #[inline]
    fn write_opt_f64(&mut self, value: Option<f64>) {
        match value {
            Some(v) => {
                self.write_u64(1);
                self.write_f64(v);
            }
            None => self.write_u64(0),
        }
    }

    #[inline]
    fn write_xyz(&mut self, xyz: [f64; 3]) {
        self.write_f64(xyz[0]);
        self.write_f64(xyz[1]);
        self.write_f64(xyz[2]);
    }

    #[inline]
    fn write_point3(&mut self, point: Point3) {
        self.write_f64(point.x);
        self.write_f64(point.y);
        self.write_f64(point.z);
    }

    #[inline]
    fn write_frame(&mut self, origin: Point3, frame: &OrthonormalFrame3) {
        self.write_point3(origin);
        self.write_xyz(<[f64; 3]>::from(*frame.axis().as_raw()));
        self.write_xyz(<[f64; 3]>::from(*frame.reference().as_raw()));
    }

    fn finish_u64_pair(self) -> [u64; 2] {
        let mut alt = self.alt;
        // wrapping-exception: 64-bit finalizer avalanche operates modulo 2^64
        alt = (alt ^ (alt >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9_u64);
        // wrapping-exception: 64-bit finalizer avalanche operates modulo 2^64
        alt = (alt ^ (alt >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb_u64);
        alt ^= alt >> 31;
        [std::hash::Hasher::finish(&self.fast), alt]
    }
}

fn mix_nurbs_curve(mix: &mut HashMix, curve: &NurbsCurve) {
    mix.write_u64(u64::from(curve.degree()));
    mix.write_u64(u64::from(curve.periodic()));
    let knots = curve.knots().as_slice();
    mix.write_u64(u64_from_index(knots.len()));
    for &k in knots {
        mix.write_f64(k);
    }
    match curve.pole_rows() {
        NurbsPoles3::Polynomial { points } => {
            mix.write_u64(0);
            mix.write_u64(u64_from_index(points.len()));
            for point in points {
                mix.write_point3(point.get());
            }
        }
        NurbsPoles3::Rational { points } => {
            mix.write_u64(1);
            mix.write_u64(u64_from_index(points.len()));
            for pole in points {
                mix.write_point3(pole.point.get());
                mix.write_f64(pole.weight.get());
            }
        }
    }
}

fn mix_solved_curve(mix: &mut HashMix, curve: &SolvedCurveGeometry) -> Option<()> {
    match curve {
        SolvedCurveGeometry::Nurbs(curve) => {
            mix.write_u64(0);
            mix_nurbs_curve(mix, curve);
        }
        SolvedCurveGeometry::Line(line) => {
            mix.write_u64(1);
            mix.write_point3(line.origin().get());
            mix.write_xyz(<[f64; 3]>::from(*line.direction().as_raw()));
        }
        SolvedCurveGeometry::Circle(circle) => {
            mix.write_u64(2);
            mix.write_frame(circle.center().get(), circle.frame());
            mix.write_f64(circle.radius().get());
        }
        SolvedCurveGeometry::Ellipse(ellipse) => {
            mix.write_u64(3);
            mix.write_frame(ellipse.center().get(), ellipse.frame());
            mix.write_f64(ellipse.major_radius().get());
            mix.write_f64(ellipse.minor_radius().get());
        }
        _ => return None,
    }
    Some(())
}

fn hash_curve_geometry(curve: &CurveGeometry) -> Option<[u64; 2]> {
    let solved = curve.solved()?;
    let mut mix = HashMix::new();
    mix_solved_curve(&mut mix, solved)?;
    Some(mix.finish_u64_pair())
}

fn mix_nurbs_surface(mix: &mut HashMix, surface: &NurbsSurface) {
    mix.write_u64(u64::from(surface.u_degree()));
    mix.write_u64(u64::from(surface.v_degree()));
    mix.write_u64(u64::from(surface.u_periodic()));
    mix.write_u64(u64::from(surface.v_periodic()));
    mix.write_u64(u64::from(surface.normal_reversed()));
    mix.write_opt_f64(
        surface
            .cache_fit_tolerance()
            .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
    );
    for knots in [surface.u_knots(), surface.v_knots()] {
        mix.write_u64(u64_from_index(knots.len()));
        for &k in knots.as_slice() {
            mix.write_f64(k);
        }
    }
    match surface.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => {
            mix.write_u64(0);
            mix.write_u64(u64_from_index(rows.len()));
            for row in rows {
                mix.write_u64(u64_from_index(row.len()));
                for pole in row {
                    mix.write_point3(pole.get());
                }
            }
        }
        NurbsPoleGrid::Rational { rows } => {
            mix.write_u64(1);
            mix.write_u64(u64_from_index(rows.len()));
            for row in rows {
                mix.write_u64(u64_from_index(row.len()));
                for pole in row {
                    mix.write_point3(pole.point.get());
                    mix.write_f64(pole.weight.get());
                }
            }
        }
    }
}

fn mix_solved_surface(mix: &mut HashMix, surface: &SolvedSurfaceGeometry) -> Option<()> {
    match surface {
        SolvedSurfaceGeometry::Nurbs(surface) => {
            mix.write_u64(0);
            mix_nurbs_surface(mix, surface);
        }
        SolvedSurfaceGeometry::Plane(plane) => {
            mix.write_u64(1);
            mix.write_frame(plane.origin().get(), plane.frame());
        }
        SolvedSurfaceGeometry::Cylinder(cylinder) => {
            mix.write_u64(2);
            mix.write_frame(cylinder.origin().get(), cylinder.frame());
            mix.write_f64(cylinder.radius().get());
        }
        SolvedSurfaceGeometry::Cone(cone) => {
            mix.write_u64(3);
            mix.write_frame(cone.origin().get(), cone.frame());
            mix.write_f64(cone.radius().get());
            mix.write_f64(cone.ratio().get());
            mix.write_f64(cone.half_angle().get());
        }
        SolvedSurfaceGeometry::Sphere(sphere) => {
            mix.write_u64(4);
            mix.write_frame(sphere.center().get(), sphere.frame());
            mix.write_f64(sphere.radius().get());
        }
        SolvedSurfaceGeometry::Torus(torus) => {
            mix.write_u64(5);
            mix.write_frame(torus.center().get(), torus.frame());
            mix.write_f64(torus.major_radius().get());
            mix.write_f64(torus.minor_radius().get());
        }
        _ => return None,
    }
    Some(())
}

fn hash_surface_geometry(surface: &SurfaceGeometry) -> Option<[u64; 2]> {
    let solved = surface.solved()?;
    let mut mix = HashMix::new();
    mix_solved_surface(&mut mix, solved)?;
    Some(mix.finish_u64_pair())
}

fn mix_pcurve(mix: &mut HashMix, pcurve: &PcurveGeometry) -> Option<()> {
    match pcurve {
        PcurveGeometry::Line(line) => {
            mix.write_u64(0);
            mix.write_f64(line.origin().get().u);
            mix.write_f64(line.origin().get().v);
            mix.write_f64(line.direction().as_raw().u);
            mix.write_f64(line.direction().as_raw().v);
        }
        PcurveGeometry::Nurbs { nurbs } => {
            mix.write_u64(1);
            mix.write_u64(u64::from(nurbs.degree()));
            mix.write_u64(u64::from(nurbs.periodic()));
            let knots = nurbs.knots().as_slice();
            mix.write_u64(u64_from_index(knots.len()));
            for &k in knots {
                mix.write_f64(k);
            }
            let points = nurbs.control_points();
            mix.write_u64(u64_from_index(points.len()));
            for p in points {
                mix.write_f64(p.get().u);
                mix.write_f64(p.get().v);
            }
            match nurbs.weights() {
                Some(weights) => {
                    mix.write_u64(1);
                    mix.write_u64(u64_from_index(weights.len()));
                    for w in weights {
                        mix.write_f64(w.get());
                    }
                }
                None => mix.write_u64(0),
            }
        }
        _ => return None,
    }
    Some(())
}

impl SupportEndpointKey {
    pub(crate) fn from_inputs(
        solves: &ReplaySolves,
        index: &cadmpeg_ir::index::ModelIndex<'_>,
        owner: &cadmpeg_ir::geometry::Curve,
        context: &cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext,
        cache_fit_tolerance: Option<f64>,
    ) -> Option<Self> {
        let curve = solves.support_curve_stamp(&owner.geometry)?;
        let mut mix = HashMix::new();
        mix.write_f64(index.ir().tolerances.linear.get());
        mix.write_opt_f64(cache_fit_tolerance);
        let construction = context.parameter_range().endpoints();
        mix.write_f64(construction[0]);
        mix.write_f64(construction[1]);
        match index.curve_use_hull(owner.id.as_str()) {
            Some([low, high]) => {
                mix.write_u64(1);
                mix.write_f64(low);
                mix.write_f64(high);
            }
            None => mix.write_u64(0),
        }
        let mut surfaces = [None, None];
        for (slot, side) in context.sides().iter().enumerate() {
            let (Some(surface_id), Some(pcurve)) = (&side.surface, &side.pcurve) else {
                mix.write_u64(0);
                continue;
            };
            let Some(surface) =
                index.surfaces(surface_id.as_str(), cadmpeg_ir::index::StandardIndex)
            else {
                mix.write_u64(1);
                continue;
            };
            let surface_stamp = solves.support_surface_stamp(&surface.geometry)?;
            surfaces[slot] = Some(surface_stamp);
            mix.write_u64(2);
            let surface_fit = index
                .procedural_surface_for_surface(
                    surface_id.as_str(),
                    cadmpeg_ir::index::StandardIndex,
                )
                .and_then(cadmpeg_ir::geometry::ProceduralSurface::cache_fit_tolerance)
                .or_else(|| {
                    surface.geometry.solved().and_then(|solved| match solved {
                        SolvedSurfaceGeometry::Nurbs(nurbs) => nurbs.cache_fit_tolerance(),
                        _ => None,
                    })
                })
                .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get);
            mix.write_opt_f64(surface_fit);
            match side.pcurve_parameter_range() {
                Some(range) => {
                    let [a, b] = range.endpoints();
                    mix.write_u64(1);
                    mix.write_f64(a);
                    mix.write_f64(b);
                }
                None => mix.write_u64(0),
            }
            mix_pcurve(&mut mix, &pcurve.geometry)?;
        }
        Some(Self {
            curve,
            surfaces,
            context_hash: mix.finish_u64_pair(),
        })
    }
}

#[cfg(test)]
mod tests;
