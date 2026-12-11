// SPDX-License-Identifier: Apache-2.0
//! Exact geometry solves that the decode of the current state and the
//! replay of the saved states share.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::ThreadId;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, DecodeTrace};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::{
    NurbsCurve, NurbsError, NurbsPoleGrid, NurbsPoles3, NurbsSurface, WeightedPole3,
};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::NonZeroReal;
use cadmpeg_ir::units::OrthonormalFrame3;
use cadmpeg_ir::units::{FinitePoint2, FinitePoint3};

use super::blend_fit::{self, BlendFit, FitFailure, KeyAliases, Side, SolvedSpines};
use super::blend_surface::{self, BlendCache, BlendInputs, SolvedBlend, StretchFit};
use super::chart_refine::{self, ChartFit, RefinedChart, Support};
use super::graph::{
    self, IntersectionPcurve, IntersectionPcurveInputs, IntersectionPcurveSinks,
    NurbsPcurveFailure, NurbsPcurveResolution,
};
use super::spline::nurbs_surface_bytes;
use super::sweep::SweepKind;
use super::{fit, sp_curve};

/// An intersection pcurve as its derivation leaves it: whether a NURBS solve
/// stopped at its work cap, and the lane refusals it noted.
#[derive(Clone)]
struct DerivedIntersectionPcurve {
    pcurve: Option<IntersectionPcurve>,
    capped: bool,
    refusals: Vec<String>,
}

/// The range of an edge on a chart, whether it reverses, and its larger
/// vertex distance from the chart.
type ChartEdgeRange = ([f64; 2], bool, f64);

const CACHE_BYTES: u64 = 16 * 1024 * 1024;
const CACHE_ENTRIES: usize = 4096;
const KEY_WORDS: usize = 32 * 1024;

#[derive(Default)]
pub(crate) struct ReplaySolves {
    sections: Mutex<Memo<Option<SolvedBlend>>>,
    rolling: Mutex<Memo<Result<BlendFit, FitFailure>>>,
    charts: Mutex<Memo<ChartFit>>,
    /// The budget of the blend and chart fits. The other solves have their
    /// own budget, so the edges that a state solves before its blend faces
    /// cannot take the entries of the fits.
    fits: Budget,
    /// The caches fitted over one stretch of spine. A state whose blend face
    /// changed its boundary misses its section fit and can still span the
    /// stretch an earlier state fitted. These entries hold the surfaces of
    /// the section fits again, so they have their own budget.
    stretches: Mutex<Memo<Option<BlendCache>>>,
    stretch_fits: Budget,
    covers: Mutex<Memo<Option<bool>>>,
    vertex_misses: Mutex<Memo<Option<f64>>>,
    chart_ranges: Mutex<Memo<Option<ChartEdgeRange>>>,
    edge_pcurves: Mutex<Memo<Result<NurbsPcurveResolution, NurbsError>>>,
    intersection_pcurves: Mutex<Memo<DerivedIntersectionPcurve>>,
    surface_curves: Mutex<Memo<Option<NurbsCurve>>>,
    curve_parameters: Mutex<Memo<super::graph::InverseResolution<f64>>>,
    surface_residuals: Mutex<Memo<Option<f64>>>,
    edges: Budget,
}

/// The entries and accounted bytes that a group of memos holds.
///
/// States decode on several threads at once, so the memos and their budget
/// are shared. A solve runs outside every lock; a hit gives the stored result
/// and trace, and the caller replays the trace against its own decode.
#[derive(Default)]
struct Budget {
    /// The ordinal of the latest state started. A full budget evicts the
    /// entries of the state that used them least recently.
    state: AtomicU64,
    /// The accounted entries, held while an insertion makes room.
    held: Mutex<Held>,
}

#[derive(Default)]
struct Held {
    bytes: u64,
    entries: usize,
    /// The state whose own entries fill the budget. Until the next state it
    /// has no entry to evict.
    exhausted: Option<u64>,
}

struct Memo<T> {
    entries: HashMap<InputKey, Entry<T>>,
    /// The solves a thread runs now. Another thread that needs one of them
    /// waits for its result instead of running it again.
    running: HashMap<InputKey, Arc<Flight<T>>>,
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
struct Landing<'m, T> {
    memo: &'m Mutex<Memo<T>>,
    key: InputKey,
    flight: Arc<Flight<T>>,
    outcome: Option<Shared<T>>,
}

impl<T> Drop for Landing<'_, T> {
    fn drop(&mut self) {
        lock(self.memo).running.remove(&self.key);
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
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<T> Default for Memo<T> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            running: HashMap::new(),
        }
    }
}

/// The memos of one budget, by the states that last used their entries.
trait Generations {
    /// The least recent state before `state` that last used an entry.
    fn oldest_before(&self, state: u64) -> Option<u64>;
    /// Remove the entries that `state` used last, and give their bytes and
    /// count.
    fn evict(&self, state: u64) -> (u64, usize);
}

impl<T> Generations for Mutex<Memo<T>> {
    fn oldest_before(&self, state: u64) -> Option<u64> {
        lock(self)
            .entries
            .values()
            .map(|entry| entry.used.load(Ordering::Relaxed))
            .filter(|used| *used < state)
            .min()
    }

    fn evict(&self, state: u64) -> (u64, usize) {
        let mut bytes = 0;
        let mut count = 0;
        lock(self).entries.retain(|_, entry| {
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

impl ReplaySolves {
    /// Start the next state. The entries the earlier states used stay until
    /// a full budget evicts them, least recent state first.
    pub(crate) fn next_state(&self) {
        for budget in [&self.fits, &self.stretch_fits, &self.edges] {
            budget.state.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn fit<T: Clone>(
        &self,
        ctx: &DecodeContext<'_>,
        memo: &Mutex<Memo<T>>,
        key: Option<InputKey>,
        run: impl FnOnce() -> Result<T, CodecError>,
        heap_bytes: impl FnOnce(&T) -> Option<u64>,
    ) -> Result<T, CodecError> {
        let group: [&dyn Generations; 3] = [&self.sections, &self.rolling, &self.charts];
        self.fits.solve(ctx, &group, memo, key, run, heap_bytes)
    }

    fn edge<T: Clone>(
        &self,
        ctx: &DecodeContext<'_>,
        memo: &Mutex<Memo<T>>,
        key: Option<InputKey>,
        run: impl FnOnce() -> Result<T, CodecError>,
        heap_bytes: impl FnOnce(&T) -> Option<u64>,
    ) -> Result<T, CodecError> {
        let group: [&dyn Generations; 8] = [
            &self.curve_parameters,
            &self.surface_residuals,
            &self.covers,
            &self.vertex_misses,
            &self.chart_ranges,
            &self.edge_pcurves,
            &self.intersection_pcurves,
            &self.surface_curves,
        ];
        self.edges.solve(ctx, &group, memo, key, run, heap_bytes)
    }

    pub(super) fn curve_parameter(
        solves: Option<&Self>,
        ctx: &DecodeContext<'_>,
        curve: &NurbsCurve,
        point: Point3,
    ) -> Result<super::graph::InverseResolution<f64>, CodecError> {
        let run = || super::graph::nurbs_parameter_at_point(ctx, curve, point);
        let Some(solves) = solves else {
            return run();
        };
        let key = (|| {
            let mut key = InputKey::default();
            key.nurbs_curve(curve)?;
            key.points(&[point])?;
            Some(key)
        })();
        solves.edge(ctx, &solves.curve_parameters, key, run, |_| Some(0))
    }

    pub(crate) fn surface_residual(
        &self,
        ctx: &DecodeContext<'_>,
        surface: &SolvedSurfaceGeometry,
        point: Point3,
        tolerance: f64,
        run: impl FnOnce() -> Result<Option<f64>, CodecError>,
    ) -> Result<Option<f64>, CodecError> {
        let key = (|| {
            let mut key = InputKey::default();
            key.surface(surface)?;
            key.points(&[point])?;
            key.numbers(&[tolerance])?;
            Some(key)
        })();
        self.edge(ctx, &self.surface_residuals, key, run, |_| Some(0))
    }

    pub(super) fn fit_sections(
        solves: Option<&Self>,
        ctx: &DecodeContext<'_>,
        inputs: &BlendInputs<'_>,
    ) -> Result<Option<SolvedBlend>, CodecError> {
        let run = || {
            blend_surface::solve(ctx, inputs, |stretch, fit| {
                Self::fit_stretch(solves, ctx, inputs, stretch, fit)
            })
        };
        let Some(solves) = solves else {
            return run();
        };
        solves.fit(ctx, &solves.sections, InputKey::new(inputs), run, |fit| {
            surface_bytes(fit.as_ref().map(|fit| &fit.cache.surface))
        })
    }

    fn fit_stretch(
        solves: Option<&Self>,
        ctx: &DecodeContext<'_>,
        inputs: &BlendInputs<'_>,
        stretch: blend_surface::SpineExtent,
        fit: &dyn Fn() -> StretchFit,
    ) -> StretchFit {
        let Some(solves) = solves else {
            return fit();
        };
        let key = (|| {
            let mut key = InputKey::default();
            key.curve(inputs.spine)?;
            for support in inputs.supports {
                key.surface(support)?;
            }
            key.numbers(&[inputs.radius, inputs.tolerance])?;
            key.numbers(&stretch.range)?;
            key.numbers(&[f64::from(u8::from(stretch.full_period))])?;
            Some(key)
        })();
        solves.stretch_fits.solve(
            ctx,
            &[&solves.stretches],
            &solves.stretches,
            key,
            fit,
            |cache| surface_bytes(cache.as_ref().map(|cache| &cache.surface)),
        )
    }

    pub(super) fn fit_rolling(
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
            let mut key = InputKey::default();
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
            &solves.rolling,
            key,
            || blend_fit::fit(ctx, spine, sides, signed_radius, vertices, solved_spines),
            |fit| surface_bytes(fit.as_ref().ok().map(|fit| &fit.surface)),
        )
    }

    pub(super) fn refine_chart(
        solves: Option<&Self>,
        ctx: &DecodeContext<'_>,
        chart: &CurveGeometry,
        supports: [Support<'_, '_, '_>; 2],
    ) -> Result<ChartFit, CodecError> {
        let run = || {
            Ok(ChartFit::of(
                chart_refine::refine(chart, supports)?,
                supports,
            ))
        };
        let Some(solves) = solves else {
            return run();
        };
        let key = (|| {
            let mut key = InputKey::default();
            key.add([0].into_iter())?;
            key.curve(chart)?;
            key.chart_supports(supports)?;
            Some(key)
        })();
        solves.fit(ctx, &solves.charts, key, run, |fit| {
            chart_bytes(fit.chart.as_ref())
        })
    }

    pub(super) fn trace_chart(
        solves: Option<&Self>,
        ctx: &DecodeContext<'_>,
        ends: [Point3; 2],
        supports: [Support<'_, '_, '_>; 2],
    ) -> Result<ChartFit, CodecError> {
        let run = || Ok(ChartFit::of(chart_refine::trace(supports, ends)?, supports));
        let Some(solves) = solves else {
            return run();
        };
        let key = (|| {
            let mut key = InputKey::default();
            key.add([1].into_iter())?;
            key.points(&ends)?;
            key.chart_supports(supports)?;
            Some(key)
        })();
        solves.fit(ctx, &solves.charts, key, run, |fit| {
            chart_bytes(fit.chart.as_ref())
        })
    }

    pub(super) fn covers(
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
            let mut key = InputKey::default();
            key.curve(spine)?;
            key.nurbs_surface(&cache.surface)?;
            key.numbers(&[cache.fit_tolerance, allowed])?;
            key.points(points)?;
            Some(key)
        })();
        solves.edge(ctx, &solves.covers, key, run, |_| Some(0))
    }

    /// The largest distance of a vertex from `cache`, or `None` when one does
    /// not project onto `spine`.
    pub(super) fn vertex_miss(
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
            let mut key = InputKey::default();
            key.curve(spine)?;
            key.nurbs_surface(&cache.surface)?;
            key.points(vertices)?;
            Some(key)
        })();
        solves.edge(ctx, &solves.vertex_misses, key, run, |_| Some(0))
    }

    pub(super) fn chart_edge_range(
        solves: Option<&Self>,
        ctx: &DecodeContext<'_>,
        chart: &CurveGeometry,
        endpoints: [Point3; 2],
        allowance: f64,
    ) -> Result<Option<ChartEdgeRange>, CodecError> {
        let run = || graph::chart_edge_range(ctx, chart, endpoints, allowance);
        let Some(solves) = solves else {
            return run();
        };
        let key = (|| {
            let mut key = InputKey::default();
            key.curve(chart)?;
            key.points(&endpoints)?;
            key.numbers(&[allowance])?;
            Some(key)
        })();
        solves.edge(ctx, &solves.chart_ranges, key, run, |_| Some(0))
    }

    /// The pcurve of an edge on a NURBS face, or the carrier error that
    /// stops it.
    pub(super) fn edge_pcurve(
        solves: Option<&Self>,
        ctx: &DecodeContext<'_>,
        surface: &NurbsSurface,
        curve: &NurbsCurve,
        range: [f64; 2],
    ) -> Result<Result<NurbsPcurveResolution, NurbsError>, CodecError> {
        let run = || match graph::derive_nurbs_edge_pcurve(ctx, surface, curve, range) {
            Ok(resolution) => Ok(Ok(resolution)),
            Err(NurbsPcurveFailure::Carrier(error)) => Ok(Err(error)),
            Err(NurbsPcurveFailure::Resource(error)) => Err(error),
        };
        let Some(solves) = solves else {
            return run();
        };
        let key = (|| {
            let mut key = InputKey::default();
            key.nurbs_surface(surface)?;
            key.nurbs_curve(curve)?;
            key.numbers(&range)?;
            Some(key)
        })();
        solves.edge(
            ctx,
            &solves.edge_pcurves,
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

    /// The pcurve of an intersection edge on one of its supports, with the
    /// work cap and lane refusals its derivation reports into `sinks`.
    pub(super) fn intersection_support_pcurve(
        solves: Option<&Self>,
        ctx: &DecodeContext<'_>,
        inputs: IntersectionPcurveInputs<'_>,
        sinks: &mut IntersectionPcurveSinks<'_>,
    ) -> Result<Option<IntersectionPcurve>, CodecError> {
        let Some(solves) = solves else {
            return graph::intersection_support_pcurve(ctx, inputs, sinks);
        };
        let run = || {
            let mut refusal = crate::lane_refusal::LaneRefusals::new();
            let mut capped = false;
            let pcurve = graph::intersection_support_pcurve(
                ctx,
                inputs,
                &mut IntersectionPcurveSinks {
                    refusal: &mut refusal,
                    solver_capped: &mut capped,
                },
            )?;
            Ok(DerivedIntersectionPcurve {
                pcurve,
                capped,
                refusals: refusal.take_records(),
            })
        };
        let key = (|| {
            let IntersectionPcurveInputs {
                support_data,
                chart,
                surface_attr,
                surface,
                edge_endpoints,
            } = inputs;
            let mut key = InputKey::default();
            key.nurbs_curve(chart)?;
            key.surface_geometry(surface)?;
            key.add([u64::from(surface_attr)].into_iter())?;
            let super::intersection::IntersectionSupportData {
                supports,
                fit_tolerance_mm,
                support_uv,
            } = support_data;
            key.add(supports.map(u64::from).into_iter())?;
            match *fit_tolerance_mm {
                Some(tolerance) => {
                    key.add([1].into_iter())?;
                    key.numbers(&[tolerance])?;
                }
                None => key.add([0].into_iter())?,
            }
            match support_uv {
                Some(sides) => {
                    key.add([1].into_iter())?;
                    for side in sides {
                        key.parameters(side)?;
                    }
                }
                None => key.add([0].into_iter())?,
            }
            key.points(&edge_endpoints)?;
            Some(key)
        })();
        let derived = solves.edge(ctx, &solves.intersection_pcurves, key, run, |derived| {
            let refusals = derived.refusals.iter().map(String::len).sum::<usize>();
            let pcurve = derived
                .pcurve
                .as_ref()
                .map_or(Some(0), |(geometry, _, _)| pcurve_bytes(geometry))?;
            pcurve.checked_add(u64_from_index(refusals))
        })?;
        *sinks.solver_capped |= derived.capped;
        sinks.refusal.extend(derived.refusals);
        Ok(derived.pcurve)
    }

    /// The cubic B-curve fitted to `pcurve` on `support` over `range`, split
    /// at `breaks`.
    pub(super) fn fit_surface_curve(
        solves: Option<&Self>,
        ctx: &DecodeContext<'_>,
        support: sp_curve::Support<'_>,
        pcurve: &PcurveGeometry,
        range: [f64; 2],
        breaks: &[f64],
    ) -> Result<Option<NurbsCurve>, CodecError> {
        let run = || {
            fit::fit_curve(
                |t| support.point(ctx, pcurve, t),
                range,
                breaks,
                |low, high| support.resolves(ctx, pcurve, low, high),
            )
        };
        let Some(solves) = solves else {
            return run();
        };
        let key = (|| {
            let mut key = InputKey::default();
            match support {
                sp_curve::Support::Surface(surface) => {
                    key.add([2].into_iter())?;
                    key.surface_geometry(surface)?;
                }
                sp_curve::Support::Sweep(sp_curve::SweepSupport { profile, kind }) => {
                    key.add([0].into_iter())?;
                    key.curve(profile)?;
                    match kind {
                        SweepKind::Swept { direction } => {
                            key.add([0].into_iter())?;
                            key.numbers(&<[f64; 3]>::from(*direction.as_raw()))?;
                        }
                        SweepKind::Spun {
                            base,
                            axis,
                            profile_bounds,
                        } => {
                            key.add([1].into_iter())?;
                            key.numbers(&<[f64; 3]>::from(*base))?;
                            key.numbers(&<[f64; 3]>::from(*axis.as_raw()))?;
                            for bound in profile_bounds {
                                match bound {
                                    Some(bound) => {
                                        key.add([1].into_iter())?;
                                        key.numbers(&[*bound])?;
                                    }
                                    None => key.add([0].into_iter())?,
                                }
                            }
                        }
                    }
                }
                sp_curve::Support::Offset(sp_curve::OffsetSupport { base, distance }) => {
                    key.add([1].into_iter())?;
                    key.surface_geometry(base)?;
                    key.numbers(&[*distance])?;
                }
            }
            let PcurveGeometry::Nurbs { nurbs } = pcurve else {
                return None;
            };
            key.add([u64::from(nurbs.degree()), u64::from(nurbs.periodic())].into_iter())?;
            key.list(nurbs.knots().as_slice())?;
            key.parameters(
                &nurbs
                    .control_points()
                    .into_iter()
                    .map(FinitePoint2::get)
                    .collect::<Vec<_>>(),
            )?;
            match nurbs.weights() {
                Some(weights) => {
                    key.add([1].into_iter())?;
                    key.list(
                        &weights
                            .into_iter()
                            .map(NonZeroReal::get)
                            .collect::<Vec<_>>(),
                    )?;
                }
                None => key.add([0].into_iter())?,
            }
            key.numbers(&range)?;
            key.list(breaks)?;
            Some(key)
        })();
        solves.edge(ctx, &solves.surface_curves, key, run, |curve| {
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
    fn solve<T: Clone>(
        &self,
        ctx: &DecodeContext<'_>,
        group: &[&dyn Generations],
        memo: &Mutex<Memo<T>>,
        key: Option<InputKey>,
        run: impl FnOnce() -> Result<T, CodecError>,
        heap_bytes: impl FnOnce(&T) -> Option<u64>,
    ) -> Result<T, CodecError> {
        let Some(mut key) = key else {
            return run();
        };
        let state = self.state.load(Ordering::Relaxed);
        let found = {
            let mut memo = lock(memo);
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
                return if ctx.accept_trace(&trace) {
                    Ok(result)
                } else {
                    run()
                };
            }
            Found::Running(flight) => {
                return match flight.wait() {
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
            key.0.shrink_to_fit();
            let bytes = (|| {
                key.bytes()
                    .checked_add(trace.retained_bytes_estimate())?
                    .checked_add(heap_bytes(&result)?)
            })();
            if let Some(bytes) = bytes {
                let mut held = lock(&self.held);
                if self.make_room(&mut held, group, bytes) {
                    let mut memo = lock(memo);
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
    /// that earlier states used, least recent state first.
    fn make_room(&self, held: &mut Held, group: &[&dyn Generations], bytes: u64) -> bool {
        if bytes > CACHE_BYTES {
            return false;
        }
        let state = self.state.load(Ordering::Relaxed);
        while held.entries >= CACHE_ENTRIES || held.bytes > CACHE_BYTES - bytes {
            if held.exhausted == Some(state) {
                return false;
            }
            let Some(oldest) = group
                .iter()
                .filter_map(|memo| memo.oldest_before(state))
                .min()
            else {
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
    let Some(chart) = chart else {
        return Some(0);
    };
    let poles = chart
        .curve
        .pole_count()
        .checked_mul(std::mem::size_of::<WeightedPole3<FinitePoint3>>())?;
    poles
        .checked_add(std::mem::size_of_val(chart.curve.knots().as_slice()))
        .map(u64_from_index)
}

/// Exact solve inputs, including the sign of zero on every floating lane.
#[derive(Clone, Default, PartialEq, Eq, Hash)]
pub(super) struct InputKey(Vec<u64>);

impl InputKey {
    fn new(inputs: &BlendInputs<'_>) -> Option<Self> {
        let BlendInputs {
            spine,
            supports: [first, second],
            radius,
            boundary,
            vertices,
            tolerance,
        } = *inputs;
        let mut key = Self::default();
        key.curve(spine)?;
        key.surface(first)?;
        key.surface(second)?;
        key.numbers(&[radius, tolerance])?;
        key.points(boundary)?;
        key.points(vertices)?;
        Some(key)
    }

    pub(super) fn bytes(&self) -> u64 {
        u64_from_index(self.0.capacity()) * u64_from_index(std::mem::size_of::<u64>())
    }

    pub(super) fn add(&mut self, words: impl ExactSizeIterator<Item = u64>) -> Option<()> {
        if self.0.len().checked_add(words.len())? > KEY_WORDS {
            return None;
        }
        self.0.extend(words);
        Some(())
    }

    pub(super) fn numbers(&mut self, values: &[f64]) -> Option<()> {
        self.add(values.iter().map(|value| value.to_bits()))
    }

    fn list(&mut self, values: &[f64]) -> Option<()> {
        self.add([u64_from_index(values.len())].into_iter())?;
        self.numbers(values)
    }

    fn parameters(&mut self, points: &[Point2]) -> Option<()> {
        self.add([u64_from_index(points.len())].into_iter())?;
        for point in points {
            self.numbers(&[point.u, point.v])?;
        }
        Some(())
    }

    pub(super) fn points(&mut self, points: &[Point3]) -> Option<()> {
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

    pub(super) fn curve(&mut self, curve: &CurveGeometry) -> Option<()> {
        let CurveGeometry::Solved(curve) = curve else {
            return None;
        };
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

    pub(super) fn surface_geometry(&mut self, surface: &SurfaceGeometry) -> Option<()> {
        let SurfaceGeometry::Solved(surface) = surface else {
            return None;
        };
        self.surface(surface)
    }

    pub(super) fn surface(&mut self, surface: &SolvedSurfaceGeometry) -> Option<()> {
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

    fn nurbs_surface(&mut self, surface: &NurbsSurface) -> Option<()> {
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
        let tolerance = surface
            .cache_fit_tolerance()
            .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get);
        self.add([u64::from(tolerance.is_some())].into_iter())?;
        if let Some(tolerance) = tolerance {
            self.numbers(&[tolerance])?;
        }
        self.list(surface.u_knots().as_slice())?;
        self.list(surface.v_knots().as_slice())?;
        match surface.pole_grid() {
            NurbsPoleGrid::Polynomial { rows } => {
                self.add([0, u64_from_index(rows.len())].into_iter())?;
                for row in rows {
                    self.add([u64_from_index(row.len())].into_iter())?;
                    for point in row {
                        self.numbers(&<[f64; 3]>::from(point.get()))?;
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

impl InputKey {
    fn chart_supports(&mut self, supports: [Support<'_, '_, '_>; 2]) -> Option<()> {
        let mut aliases = KeyAliases::new();
        for support in supports {
            match support {
                Support::Analytic(surface) => {
                    self.add([0].into_iter())?;
                    self.surface_geometry(surface)?;
                }
                Support::Pipe(blend) => {
                    self.add([1].into_iter())?;
                    blend.write_key(self, &mut aliases)?;
                }
                Support::Track(blend, side) => {
                    self.add([2, u64_from_index(side)].into_iter())?;
                    blend.write_key(self, &mut aliases)?;
                }
            }
        }
        Some(())
    }
}

#[cfg(test)]
mod tests;
