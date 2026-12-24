// SPDX-License-Identifier: Apache-2.0
//! Parameter-preserving sampled carriers for finite procedural domains.

use crate::eval::nurbs_projection::SupportFeet;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use crate::eval::{
    admission::EvaluationAdmission, decode::pcurve_uv, exact_blend_cap_point,
    exact_blend_rail_point, exact_intersection_point, finite_or_refusal, model_curve_point_by_id,
    model_surface_point_by_id, nurbs_curve_parameter_domain, procedural_surface_breaks,
    spine_rolling_ball_domain, EvaluationFailure, SmoothChart,
};
use crate::geometry::nurbs::{
    NurbsCurve, NurbsPoleGrid, NurbsPoles3, NurbsSurface, NurbsSurfaceAxis,
};
use crate::geometry::pcurve::PcurveGeometry;
use crate::geometry::procedural_curves::ProceduralCurveDefinition;
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use crate::ids::{CurveId, SurfaceId};
use crate::index::{FastBuildHasher, ModelIndex, StandardIndex};
use crate::math::{Point2, Point3};
use crate::topology::{Edge, Face};
use crate::CadIr;
use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, Forked, ResourceLimit, WorkBudget};

/// Largest patch count along one parameter axis.
// resource-cap: MAX_PATCHES = N
const MAX_PATCHES: usize = 1024;
/// Stored approximation poles one export may write.
// resource-cap: MAX_POLES = N
const MAX_POLES: usize = 1 << 20;
/// Point evaluations one export may spend on sampling and residual probes.
// resource-cap: MAX_SAMPLES = N
const MAX_SAMPLES: usize = 1 << 23;
/// Model evaluation work one export may spend.
// resource-cap: MAX_EVALUATION_WORK = N
const MAX_EVALUATION_WORK: usize = 1 << 31;
/// Model evaluation work one export may spend on exact curves, which can fall back to their charts.
// resource-cap: MAX_EXACT_CURVE_WORK = N
const MAX_EXACT_CURVE_WORK: usize = 1 << 26;
/// Model evaluation work one export may spend on strict-limit attempts at exact curves on
/// free-form surfaces. An exhausted attempt leaves the curve to the free-form limit.
// resource-cap: MAX_STRICT_CURVE_WORK = N
const MAX_STRICT_CURVE_WORK: usize = 1 << 26;
/// Share of the model linear tolerance that one sampled carrier may use.
const TOLERANCE_FRACTION: f64 = 0.25;
/// Relative slack for a trim parameter at the end of a sampled domain.
const DOMAIN_SLACK_RELATIVE: f64 = 1.0e-9;
/// Probe fractions inside each patch. The end fractions lie on knot lines.
const PROBES: [f64; 5] = [0.0, 0.125, 0.5, 0.875, 1.0];
/// Initial patch count along a sampled parameter axis.
const SEED_PATCHES: usize = 4;
/// Residual limit for a blend with a free-form support, in model length units. A
/// piecewise support makes the blend only piecewise smooth, so the strict limit
/// would spend the export's whole evaluation budget without being reached.
const FREE_FORM_BLEND_RESIDUAL: f64 = 1.0e-3;
/// Residual limit for a blend on analytic supports, in model length units. The
/// patch count along each direction grows with the inverse fourth root of the
/// limit, and the strict limit makes a single blend face megabytes long.
const ANALYTIC_BLEND_RESIDUAL: f64 = 1.0e-4;
/// Intervals sampled along each edge of a blend face without trim pcurves.
const EDGE_DOMAIN_SAMPLES: usize = 16;

/// A point evaluation: `Some` point, or `None` when the carrier states no
/// point there or a budget ran out.
type Evaluate<'f> = dyn FnMut(f64, f64) -> Option<Point3> + 'f;

struct FitEvaluation<'c> {
    context: &'c DecodeContext<'c>,
    work: WorkBudget,
    // Separate from `work`, because an exact curve can fall back to its chart while a
    // surface that runs out of work drops its face from the shell.
    exact_curve_work: WorkBudget,
    // Strict-limit attempts draw on their own counter, so an attempt that fails does not
    // exhaust the work that the free-form limit needs.
    strict_curve_work: WorkBudget,
    refusal: Cell<Option<ResourceLimit>>,
    /// The pools a fit run ahead draws on.
    ahead: Option<Drawn<'c>>,
}

/// The pools of the fits run ahead, and the work one fit has drawn from them.
struct Drawn<'p> {
    pools: &'p AheadPools,
    item: usize,
    /// The work of each counter, in the order of [`FitEvaluation::counters`].
    work: [Cell<usize>; 3],
    exhausted_by_settle: [Cell<bool>; 3],
    samples: Cell<usize>,
    strict_interrupted: Cell<bool>,
    hard_interrupted: Cell<bool>,
    used_strict: Cell<bool>,
}

impl<'c> FitEvaluation<'c> {
    fn admission(&self) -> EvaluationAdmission<'c, 'c> {
        EvaluationAdmission::Write(self.context)
    }

    /// The work counters: general, exact curve, and strict curve work.
    fn counters(&self) -> [&WorkBudget; 3] {
        [&self.work, &self.exact_curve_work, &self.strict_curve_work]
    }

    fn strict_curve_work(&self) -> &WorkBudget {
        if let Some(drawn) = &self.ahead {
            drawn.used_strict.set(true);
        }
        &self.strict_curve_work
    }

    /// For a fit run ahead, adds the work spent since the last call to its item and draws
    /// `samples` point evaluations. A counter the fit draws on runs out where the items up to
    /// this one have spent more of it than the export had, or where the evaluations are spent.
    fn settle(&self, samples: usize) {
        let Some(drawn) = &self.ahead else {
            return;
        };
        let pools = drawn.pools;
        if samples > 0 {
            drawn.samples.set(drawn.samples.get() + samples);
            pools.samples.add(drawn.item, samples);
        }
        let starved = pools
            .samples
            .through(drawn.item)
            .is_none_or(|total| total > pools.start.samples);
        for (at, ((((counter, drawn_work), exhausted_here), sums), start)) in self
            .counters()
            .into_iter()
            .zip(&drawn.work)
            .zip(&drawn.exhausted_by_settle)
            .zip(&pools.work)
            .zip(pools.start_work)
            .enumerate()
        {
            // Once `settle` exhausted this counter, `counter.consumed()` includes the forfeited
            // remainder (`self.limit`) rather than real work spent by this item.
            if exhausted_here.get() {
                continue;
            }
            let spent = counter.consumed();
            // A counter's consumption only grows.
            if let Some(added) = spent.checked_sub(drawn_work.replace(spent)) {
                sums.add(drawn.item, added);
            }
            let over = sums.through(drawn.item).is_none_or(|work| work > start);
            if starved {
                drawn.hard_interrupted.set(true);
                if spent > 0 {
                    exhausted_here.set(true);
                    counter.exhaust();
                }
            } else if spent > 0 && over {
                if at == 2 {
                    drawn.strict_interrupted.set(true);
                } else {
                    drawn.hard_interrupted.set(true);
                }
                exhausted_here.set(true);
                counter.exhaust();
            }
        }
    }
}

/// The point evaluations and poles that fits may still use, and the most a fit asked for.
#[derive(Clone, Copy, Debug)]
struct FitBudget {
    samples: usize,
    /// Poles left to write. A fit's grid may hold at most this many.
    poles: usize,
    /// The largest grid, in poles, that a fit on this budget asked for.
    largest_grid: usize,
    /// Whether a fit on this budget was refused a point evaluation.
    samples_ran_out: bool,
}

impl FitBudget {
    fn new(samples: usize, poles: usize) -> Self {
        Self {
            samples,
            poles,
            largest_grid: 0,
            samples_ran_out: false,
        }
    }
}

/// A sampled surface and the residual limit it was held to.
#[derive(Debug)]
struct SurfaceFit {
    surface: NurbsSurface,
    free_form_blend: bool,
    analytic_blend: bool,
}

/// A fit run on a fork by [`Approximator::fit_ahead`] or [`Approximator::fit_curves_ahead`],
/// and what it spent.
#[derive(Debug)]
struct AheadFit<T> {
    fit: T,
    /// The work of each counter, in the order of [`FitEvaluation::counters`].
    work: [usize; 3],
    strict_exhausted: bool,
    assumed_strict_exhausted: bool,
    used_strict: bool,
    samples: usize,
    poles: usize,
    largest_grid: usize,
}

/// A curve fit: the carrier, and whether it keeps the free-form limit.
#[derive(Debug)]
struct CurveFit {
    curve: SolvedCurveGeometry,
    relaxed: bool,
}

/// A surface or curve approximation request to execute ahead of emission.
#[derive(Clone, Copy)]
pub enum AheadRequest<'a> {
    /// A procedural surface to sample as a B-spline carrier.
    Surface(&'a str),
    /// An intersection curve chart to fit against its exact supports.
    ExactIntersection(&'a str),
    /// A procedural curve to sample as a B-spline carrier.
    Sampled(&'a str),
}

/// Kind of precomputed [`Approximator`] entry consumed during parallel emission.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AheadKind {
    /// A precomputed procedural surface approximation.
    Surface,
    /// A precomputed exact surface-surface intersection curve.
    ExactIntersection,
    /// A precomputed sampled procedural curve.
    SampledCurve,
}

/// Result of a read-only [`Approximator::peek_surface`] lookup.
pub enum SurfacePeek<'a> {
    /// Already known to fail or the evaluation budget is spent.
    Failed,
    /// Precomputed ahead; `None` inside means fitting returned no surface.
    Ahead(Option<&'a NurbsSurface>),
    /// Not precomputed ahead; caller must fall back to serial mutation.
    Miss,
}

/// Result of a read-only [`Approximator::peek_exact_intersection`] lookup.
pub enum ExactCurvePeek<'a> {
    /// Already resolved and cached by an earlier call.
    Cached(Option<&'a SolvedCurveGeometry>),
    /// Precomputed ahead; `None` inside means fitting returned no curve.
    Ahead(Option<&'a SolvedCurveGeometry>),
    /// Not an eligible degree-one intersection chart; serial call would return `None` with zero budget.
    NotApplicable,
    /// Eligible intersection chart not precomputed ahead; caller must fall back to serial mutation.
    Miss,
}

/// Result of a read-only [`Approximator::peek_sampled_curve`] lookup.
pub enum SampledCurvePeek<'a> {
    /// Already resolved and cached by an earlier call.
    Cached(Option<&'a SolvedCurveGeometry>),
    /// Precomputed ahead; `None` inside means sampling returned no curve.
    Ahead(Option<&'a SolvedCurveGeometry>),
    /// Not precomputed ahead; caller must fall back to serial mutation.
    Miss,
}

/// Outcome of atomically committing a parallel chunk's precomputed approximations and context fork.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchCommitOutcome {
    /// All precomputed approximations and the chunk fork committed cleanly.
    Committed,
    /// An approximation budget differed from the precomputed fit; fall back to serial for this chunk.
    ApproximatorMismatch,
    /// The `DecodeContext` refused a fork; fall back to serial from this chunk onward.
    ContextRefused,
}

enum AheadResult {
    Surface(Option<AheadFit<Option<SurfaceFit>>>),
    Curve(Option<AheadFit<Option<CurveFit>>>),
}

/// What the fits run ahead draw on together. The fits are items in the order they are expected
/// to be asked for, and an item may spend the work, point evaluations, and poles that the export
/// had left when they started less what the items before it spent, as it would when asked for in
/// that order.
struct AheadPools {
    /// The work of each counter, in the order of [`FitEvaluation::counters`].
    work: [PrefixSums; 3],
    samples: PrefixSums,
    poles: PrefixSums,
    /// The export's work and budgets when the fits started, which each fit is allowed.
    start_work: [usize; 3],
    strict_initially_exhausted: bool,
    start: FitBudget,
}

/// Work spent by item, summed by prefix in a Fenwick tree whose counters only grow, so a sum
/// read while items spend is at most what those items spend in the end.
struct PrefixSums(Vec<AtomicUsize>);

impl PrefixSums {
    fn new(items: usize) -> Self {
        Self((0..items).map(|_| AtomicUsize::new(0)).collect())
    }

    fn add(&self, item: usize, work: usize) {
        let mut node = item + 1;
        while let Some(counter) = self.0.get(node - 1) {
            counter.fetch_add(work, Ordering::Relaxed);
            node += lowest_bit(node);
        }
    }

    fn sub(&self, item: usize, work: usize) {
        if work == 0 {
            return;
        }
        let mut node = item + 1;
        while let Some(counter) = self.0.get(node - 1) {
            counter.fetch_sub(work, Ordering::Relaxed);
            node += lowest_bit(node);
        }
    }

    /// The work of the items up to and including `item`, or `None` past `usize::MAX`.
    fn through(&self, item: usize) -> Option<usize> {
        let mut node = item + 1;
        let mut sum = 0_usize;
        while let Some(counter) = node.checked_sub(1).and_then(|at| self.0.get(at)) {
            sum = sum.checked_add(counter.load(Ordering::Relaxed))?;
            node -= lowest_bit(node);
        }
        Some(sum)
    }
}

/// The lowest set bit of a positive `node`.
fn lowest_bit(node: usize) -> usize {
    1 << node.trailing_zeros()
}

impl AheadPools {
    fn new(
        items: usize,
        work: [usize; 3],
        strict_initially_exhausted: bool,
        budget: FitBudget,
    ) -> Self {
        Self {
            work: [(); 3].map(|()| PrefixSums::new(items)),
            samples: PrefixSums::new(items),
            poles: PrefixSums::new(items),
            start_work: work,
            strict_initially_exhausted,
            start: FitBudget::new(budget.samples, budget.poles),
        }
    }

    fn strict_pre_exhausted(&self, item: usize) -> bool {
        self.strict_initially_exhausted
            || (self.start_work[2] > 0
                && item > 0
                && self.work[2]
                    .through(item - 1)
                    .is_none_or(|spent| spent >= self.start_work[2]))
    }

    /// Runs `fit`, item `item`, on `context`. `None` where a pool, a budget or a refusal cut
    /// the fit short, so that the same fit could end otherwise on the export's budgets.
    fn run<T>(
        &self,
        context: &DecodeContext<'_>,
        item: usize,
        required_work_counter: usize,
        mut relaxed: impl FnMut(&T) -> bool,
        mut fit: impl FnMut(&FitEvaluation<'_>, &mut FitBudget) -> T,
    ) -> Option<AheadFit<T>> {
        let (work, start) = (self.start_work, self.start);
        if work[required_work_counter] == 0
            || self.work[required_work_counter]
                .through(item)
                .is_none_or(|spent| spent >= work[required_work_counter])
            || self
                .samples
                .through(item)
                .is_none_or(|spent| spent >= start.samples)
            || self
                .poles
                .through(item)
                .is_none_or(|spent| spent >= start.poles)
        {
            return None;
        }
        let mut assumed_strict_exhausted =
            required_work_counter == 1 && self.strict_pre_exhausted(item);
        loop {
            let strict_curve_work = if assumed_strict_exhausted {
                let budget = WorkBudget::new(0);
                budget.exhaust();
                budget
            } else {
                WorkBudget::new(work[2])
            };
            let evaluation = FitEvaluation {
                context,
                work: WorkBudget::new(work[0]),
                exact_curve_work: WorkBudget::new(work[1]),
                strict_curve_work,
                refusal: Cell::new(None),
                ahead: Some(Drawn {
                    pools: self,
                    item,
                    work: Default::default(),
                    exhausted_by_settle: Default::default(),
                    samples: Cell::new(0),
                    strict_interrupted: Cell::new(false),
                    hard_interrupted: Cell::new(false),
                    used_strict: Cell::new(false),
                }),
            };
            let mut budget = start;
            let fitted = fit(&evaluation, &mut budget);
            evaluation.settle(0);
            let drawn = evaluation.ahead.as_ref()?;
            let drawn_samples = start.samples - budget.samples;
            if !assumed_strict_exhausted
                && drawn.strict_interrupted.get()
                && !drawn.hard_interrupted.get()
                && !budget.samples_ran_out
                && evaluation.refusal.get().is_none()
                && !evaluation.work.exhausted()
                && !evaluation.exact_curve_work.exhausted()
            {
                self.samples.sub(item, drawn.samples.replace(0));
                if self.strict_pre_exhausted(item) {
                    for (sums, drawn_work) in self.work.iter().zip(&drawn.work) {
                        sums.sub(item, drawn_work.replace(0));
                    }
                    assumed_strict_exhausted = true;
                    continue;
                }
                return None;
            }
            let poles = start.poles - budget.poles;
            let whole = !budget.samples_ran_out
                && budget.largest_grid <= start.poles
                && evaluation.refusal.get().is_none()
                && !evaluation.work.exhausted()
                && !evaluation.exact_curve_work.exhausted()
                && !drawn.hard_interrupted.get()
                && (assumed_strict_exhausted
                    || (!drawn.strict_interrupted.get()
                        && (!evaluation.strict_curve_work.exhausted() || relaxed(&fitted))));
            if !whole {
                return None;
            }
            self.poles.add(item, poles);
            if self
                .poles
                .through(item)
                .is_none_or(|total| total > start.poles)
            {
                self.poles.sub(item, poles);
                return None;
            }
            return Some(AheadFit {
                fit: fitted,
                work: evaluation.counters().map(WorkBudget::consumed),
                strict_exhausted: evaluation.strict_curve_work.exhausted(),
                assumed_strict_exhausted,
                used_strict: drawn.used_strict.get(),
                samples: drawn_samples,
                poles,
                largest_grid: budget.largest_grid,
            });
        }
    }
}

struct SurfaceFaces<'a> {
    faces: &'a [Face],
    by_surface: OnceLock<HashMap<&'a SurfaceId, Vec<&'a Face>, FastBuildHasher>>,
}

impl SurfaceFaces<'_> {
    fn get(&self, surface: &SurfaceId) -> &[&Face] {
        let by_surface = self.by_surface.get_or_init(|| {
            let mut groups = HashMap::<_, Vec<_>, FastBuildHasher>::default();
            for face in self.faces {
                groups.entry(&face.surface).or_default().push(face);
            }
            groups
        });
        by_surface.get(surface).map_or(&[], Vec::as_slice)
    }
}

struct CurveEdges<'a> {
    edges: &'a [Edge],
    by_curve: OnceLock<HashMap<&'a CurveId, Vec<&'a Edge>, FastBuildHasher>>,
}

impl CurveEdges<'_> {
    fn warm(&self) -> &HashMap<&CurveId, Vec<&Edge>, FastBuildHasher> {
        self.by_curve.get_or_init(|| {
            let mut groups = HashMap::<_, Vec<_>, FastBuildHasher>::default();
            for edge in self.edges {
                if let Some(curve) = edge.curve() {
                    groups.entry(curve).or_default().push(edge);
                }
            }
            groups
        })
    }

    fn get(&self, curve: &CurveId) -> &[&Edge] {
        self.warm().get(curve).map_or(&[], Vec::as_slice)
    }
}

/// Lazily sampled carriers and the export-wide sampling budget.
///
/// Helix curves and helix surfaces are not sampled here: the writer fits
/// them through `crate::eval::helix_nurbs`. An evaluation without a value or
/// an exhausted work slice leaves the carrier unwritten. A resource refusal
/// is retained for the caller.
pub struct Approximator<'a> {
    ir: &'a CadIr,
    index: Option<ModelIndex<'a>>,
    faces: SurfaceFaces<'a>,
    edges: CurveEdges<'a>,
    evaluation: FitEvaluation<'a>,
    budget: FitBudget,
    curves: HashMap<String, Option<SolvedCurveGeometry>>,
    failed_surfaces: HashSet<String>,
    ahead: HashMap<String, Forked<Option<AheadFit<Option<SurfaceFit>>>>>,
    exact_ahead: HashMap<String, Forked<Option<AheadFit<Option<CurveFit>>>>>,
    sampled_ahead: HashMap<String, Forked<Option<AheadFit<Option<CurveFit>>>>>,
    free_form_blends: usize,
    analytic_blends: usize,
    free_form_curves: usize,
    exact_intersections: HashMap<String, Option<SolvedCurveGeometry>>,
}

impl<'a> Approximator<'a> {
    /// Create an approximation budget for this document. Evaluations nest
    /// under `context`, whose limits are the encode's.
    pub fn new(ir: &'a CadIr, context: &'a DecodeContext<'a>) -> Self {
        Self {
            ir,
            index: None,
            faces: SurfaceFaces {
                faces: &ir.geometry.faces,
                by_surface: OnceLock::new(),
            },
            edges: CurveEdges {
                edges: &ir.geometry.edges,
                by_curve: OnceLock::new(),
            },
            evaluation: FitEvaluation {
                context,
                work: WorkBudget::new(MAX_EVALUATION_WORK),
                exact_curve_work: WorkBudget::new(MAX_EXACT_CURVE_WORK),
                strict_curve_work: WorkBudget::new(MAX_STRICT_CURVE_WORK),
                refusal: Cell::new(None),
                ahead: None,
            },
            budget: FitBudget::new(MAX_SAMPLES, MAX_POLES),
            curves: HashMap::new(),
            failed_surfaces: HashSet::new(),
            ahead: HashMap::new(),
            exact_ahead: HashMap::new(),
            sampled_ahead: HashMap::new(),
            free_form_blends: 0,
            analytic_blends: 0,
            free_form_curves: 0,
            exact_intersections: HashMap::new(),
        }
    }

    /// Overrides the remaining pole budget for this approximator, clamped to
    /// the default cap.
    #[doc(hidden)]
    #[must_use]
    pub fn with_pole_budget(mut self, poles: usize) -> Self {
        self.budget.poles = poles.min(MAX_POLES);
        self
    }

    /// The sampled residual limit in model length units.
    pub fn residual_limit(&self) -> f64 {
        self.ir.tolerances.linear.get() * TOLERANCE_FRACTION
    }

    /// The number of sampled blends with a free-form support, and their residual
    /// limit in model length units, which differs from [`Self::residual_limit`].
    pub fn free_form_blend_fits(&self) -> (usize, f64) {
        (self.free_form_blends, FREE_FORM_BLEND_RESIDUAL)
    }

    /// The number of sampled blends on analytic supports, and their residual limit
    /// in model length units, which differs from [`Self::residual_limit`].
    pub fn analytic_blend_fits(&self) -> (usize, f64) {
        (self.analytic_blends, ANALYTIC_BLEND_RESIDUAL)
    }

    /// The number of fitted curves that lie on a free-form surface and missed the strict
    /// limit within the work caps, and the residual limit they keep in model length units,
    /// which differs from [`Self::residual_limit`].
    pub fn free_form_curve_fits(&self) -> (usize, f64) {
        (self.free_form_curves, FREE_FORM_BLEND_RESIDUAL)
    }

    /// The first resource refusal encountered while fitting.
    pub fn resource_limit(&self) -> Option<ResourceLimit> {
        self.evaluation.refusal.get()
    }

    /// A sampled B-spline carrier for a procedural surface. A surface whose
    /// fit failed is not sampled again.
    pub fn surface(&mut self, surface: &str) -> Option<SolvedSurfaceGeometry> {
        // Every evaluation charges a work step first, so once the work is spent a fit can only
        // fail, unless the session refused and a fit would report that refusal.
        let spent = self.evaluation.work.exhausted()
            && self.evaluation.context.resource_refusal().is_none();
        if spent || self.failed_surfaces.contains(surface) {
            return None;
        }
        let fit = match self
            .ahead
            .remove(surface)
            .and_then(|ahead| self.take(ahead))
        {
            Some(ahead) => ahead.fit,
            None => {
                let ir = self.ir;
                let index = &*self
                    .index
                    .get_or_insert_with(|| ModelIndex::new_model_only(ir));
                let (evaluation, budget) = (&self.evaluation, &mut self.budget);
                crate::eval::with_section_memo(|| {
                    fit_surface(
                        ir,
                        index,
                        &self.faces,
                        &self.edges,
                        evaluation,
                        budget,
                        surface,
                    )
                })
            }
        };
        let Some(fit) = fit else {
            self.failed_surfaces.insert(surface.to_owned());
            return None;
        };
        self.free_form_blends += usize::from(fit.free_form_blend);
        self.analytic_blends += usize::from(fit.analytic_blend);
        Some(SolvedSurfaceGeometry::Nurbs(fit.surface))
    }

    /// Fits `surfaces`, in the order they are expected to be asked for, on forks of the
    /// export's context and on worker threads, so that [`Self::surface`] can take each fit
    /// instead of running it.
    ///
    /// A fit is taken only where it runs the same way on the export's budgets when it is asked
    /// for: it spent no more work, point evaluations or poles than those budgets have left then,
    /// and nothing of its own cut it short. A fit depends on the document and on its budgets
    /// only through whether they run out, so what is written does not depend on which fits ran
    /// ahead, nor on the number of workers.
    pub fn fit_ahead(&mut self, surfaces: &[&str]) {
        self.fit_ahead_with_workers(surfaces, cadmpeg_core::parallelism::parallelism());
    }

    /// Fits `surfaces`, in the order they are expected to be asked for, on up to `workers`
    /// worker threads.
    pub fn fit_ahead_with_workers(&mut self, surfaces: &[&str], workers: usize) {
        let requests: Vec<AheadRequest<'_>> = surfaces
            .iter()
            .copied()
            .map(AheadRequest::Surface)
            .collect();
        self.fit_requests_ahead_with_workers(&requests, workers);
    }

    /// Fits the exact intersections `exact` and the sampled carriers `sampled`, each in the
    /// order it is expected to be asked for, on forks of the export's context and on worker
    /// threads, so that [`Self::exact_intersection`] and [`Self::curve`] can take each fit
    /// instead of running it. A fit is taken only as [`Self::fit_ahead`] states.
    pub fn fit_curves_ahead(&mut self, exact: &[&str], sampled: &[&str]) {
        self.fit_curves_ahead_with_workers(
            exact,
            sampled,
            cadmpeg_core::parallelism::parallelism(),
        );
    }

    /// Fits the exact intersections `exact` and the sampled carriers `sampled`, each in the
    /// order it is expected to be asked for, on up to `workers` worker threads.
    pub fn fit_curves_ahead_with_workers(
        &mut self,
        exact: &[&str],
        sampled: &[&str],
        workers: usize,
    ) {
        let requests: Vec<AheadRequest<'_>> = exact
            .iter()
            .copied()
            .map(AheadRequest::ExactIntersection)
            .chain(sampled.iter().copied().map(AheadRequest::Sampled))
            .collect();
        self.fit_requests_ahead_with_workers(&requests, workers);
    }

    /// Fits `requests`, in the order they are expected to be asked for, on up to `workers`
    /// worker threads without wave barriers, sharing [`AheadPools`] prefix budgets.
    pub fn fit_requests_ahead_with_workers(
        &mut self,
        requests: &[AheadRequest<'_>],
        workers: usize,
    ) {
        let ir = self.ir;
        let index = &*self
            .index
            .get_or_insert_with(|| ModelIndex::new_model_only(ir));
        index.warm_geometry();
        index.warm_procedural();
        self.edges.warm();
        if workers < 2 || self.evaluation.context.resource_refusal().is_some() {
            return;
        }
        let rem_work = self.evaluation.counters().map(WorkBudget::remaining);
        if self.budget.samples == 0
            || self.budget.poles == 0
            || (rem_work[0] == 0 && rem_work[1] == 0)
        {
            return;
        }
        let mut seen_surfaces = HashSet::new();
        let mut seen_exact = HashSet::new();
        let mut seen_sampled = HashSet::new();
        let filtered: Vec<AheadRequest<'_>> = requests
            .iter()
            .copied()
            .filter(|request| match *request {
                AheadRequest::Surface(surface) => {
                    rem_work[0] > 0
                        && !self.failed_surfaces.contains(surface)
                        && !self.ahead.contains_key(surface)
                        && seen_surfaces.insert(surface)
                }
                AheadRequest::ExactIntersection(curve) => {
                    rem_work[1] > 0
                        && !self.exact_intersections.contains_key(curve)
                        && !self.exact_ahead.contains_key(curve)
                        && exact_intersection_chart(index, curve).is_some()
                        && seen_exact.insert(curve)
                }
                AheadRequest::Sampled(curve) => {
                    rem_work[0] > 0
                        && !self.curves.contains_key(curve)
                        && !self.sampled_ahead.contains_key(curve)
                        && index
                            .procedural_curves_for_curve(curve, StandardIndex)
                            .and_then(|constructions| constructions.first())
                            .is_some_and(|procedural| {
                                !matches!(
                                    procedural.definition(),
                                    ProceduralCurveDefinition::Helix(_)
                                )
                            })
                        && seen_sampled.insert(curve)
                }
            })
            .collect();
        if filtered.len() < 2 {
            return;
        }
        let pools = AheadPools::new(
            filtered.len(),
            rem_work,
            self.evaluation.strict_curve_work.exhausted(),
            self.budget,
        );
        let (faces, edges) = (&self.faces, &self.edges);
        let items: Vec<(usize, AheadRequest<'_>)> = filtered.iter().copied().enumerate().collect();
        let forks =
            self.evaluation
                .context
                .fork_each(workers, &items, |context, &(item, request)| match request {
                    AheadRequest::Surface(surface) => Some(AheadResult::Surface(pools.run(
                        context,
                        item,
                        0,
                        |_| false,
                        |evaluation, budget| {
                            crate::eval::with_section_memo(|| {
                                fit_surface(ir, index, faces, edges, evaluation, budget, surface)
                            })
                        },
                    ))),
                    AheadRequest::ExactIntersection(curve) => Some(AheadResult::Curve(pools.run(
                        context,
                        item,
                        1,
                        |fit: &Option<CurveFit>| fit.as_ref().is_some_and(|fit| fit.relaxed),
                        |evaluation, budget| {
                            fit_exact_intersection(ir, index, edges, evaluation, budget, curve)
                        },
                    ))),
                    AheadRequest::Sampled(curve) => Some(AheadResult::Curve(pools.run(
                        context,
                        item,
                        0,
                        |fit: &Option<CurveFit>| fit.as_ref().is_some_and(|fit| fit.relaxed),
                        |evaluation, budget| {
                            sample_curve(ir, index, edges, evaluation, budget, curve).map(|curve| {
                                CurveFit {
                                    curve,
                                    relaxed: false,
                                }
                            })
                        },
                    ))),
                });
        for (request, forked) in filtered.into_iter().zip(forks) {
            match request {
                AheadRequest::Surface(surface) => {
                    let forked = forked.map(|result| match result {
                        AheadResult::Surface(value) => value,
                        AheadResult::Curve(_) => None,
                    });
                    if forked.value.is_some() {
                        self.ahead.insert(surface.to_owned(), forked);
                    }
                }
                AheadRequest::ExactIntersection(curve) => {
                    let forked = forked.map(|result| match result {
                        AheadResult::Curve(value) => value,
                        AheadResult::Surface(_) => None,
                    });
                    if forked.value.is_some() {
                        self.exact_ahead.insert(curve.to_owned(), forked);
                    }
                }
                AheadRequest::Sampled(curve) => {
                    let forked = forked.map(|result| match result {
                        AheadResult::Curve(value) => value,
                        AheadResult::Surface(_) => None,
                    });
                    if forked.value.is_some() {
                        self.sampled_ahead.insert(curve.to_owned(), forked);
                    }
                }
            }
        }
    }

    /// The fit `forked` ran ahead, where the export's budgets now allow the same fit, with its
    /// spending charged to them. `None` where the fit has to run here.
    fn take<T>(&mut self, forked: Forked<Option<AheadFit<T>>>) -> Option<AheadFit<T>> {
        let ahead = forked.value.as_ref()?;
        let counters = self.evaluation.counters();
        let strict_matches = if ahead.assumed_strict_exhausted {
            counters[2].exhausted()
        } else if ahead.used_strict || ahead.strict_exhausted || ahead.work[2] > 0 {
            !counters[2].exhausted()
        } else {
            true
        };
        // A fit that drew nothing on a counter runs the same on a spent one.
        let affordable = strict_matches
            && counters.iter().zip(ahead.work).all(|(counter, work)| {
                work == 0 || (!counter.exhausted() && work <= counter.remaining())
            })
            && ahead.samples <= self.budget.samples
            && ahead.largest_grid <= self.budget.poles;
        if !affordable || !self.evaluation.context.commit_fork(&forked) {
            return None;
        }
        let ahead = forked.value?;
        for (counter, work) in self.evaluation.counters().into_iter().zip(ahead.work) {
            // Within the remainder, so the charge cannot exhaust the budget.
            let charged = work == 0 || counter.charge_by(work);
            debug_assert!(charged);
        }
        if ahead.strict_exhausted {
            self.evaluation.strict_curve_work.exhaust();
        }
        self.budget.samples -= ahead.samples;
        self.budget.poles -= ahead.poles;
        Some(ahead)
    }
}

/// Samples the procedural surface `surface` into a cubic B-spline within its residual limit,
/// drawing on `evaluation` and `budget`. A surface swept along a fixed direction is of
/// degree one along the sweep.
fn fit_surface(
    ir: &CadIr,
    index: &ModelIndex<'_>,
    faces: &SurfaceFaces<'_>,
    edges: &CurveEdges<'_>,
    evaluation: &FitEvaluation<'_>,
    budget: &mut FitBudget,
    surface: &str,
) -> Option<SurfaceFit> {
    let strict_tolerance = ir.tolerances.linear.get() * TOLERANCE_FRACTION;
    let procedural = index.procedural_surface_for_surface(surface, StandardIndex)?;
    let owner = &index.surfaces(surface, StandardIndex)?.id;
    let free_form_blend = blend_has_free_form_support(index, procedural.definition());
    let analytic_blend = !free_form_blend && is_spine_blend(procedural.definition());
    let tolerance = if free_form_blend {
        FREE_FORM_BLEND_RESIDUAL
    } else if analytic_blend {
        ANALYTIC_BLEND_RESIDUAL
    } else {
        strict_tolerance
    };
    let (ranges, seeds) = match procedural.definition() {
        ProceduralSurfaceDefinition::Helix { .. } => return None,
        ProceduralSurfaceDefinition::Ruled { first, second, .. } => {
            let a = curve_domain(index, edges, first)?;
            let b = curve_domain(index, edges, second)?;
            (
                [[a[0].max(b[0]), a[1].min(b[1])], [0.0, 1.0]],
                [SEED_PATCHES, 1],
            )
        }
        ProceduralSurfaceDefinition::Sum(construction) => (
            [
                curve_domain(index, edges, construction.first())?,
                curve_domain(index, edges, construction.second())?,
            ],
            [SEED_PATCHES; 2],
        ),
        definition => {
            let faces = faces.get(owner);
            let by_spine = || spine_blend_face_domain(index, edges, faces, definition, evaluation);
            // Pcurves of closed rails can start past the seam of a closed spine, and a band
            // that stops short of its seam has no surface for the two rails to bound.
            let ranges = if has_closed_rail(index, faces) {
                by_spine().or_else(|| face_domain(index, faces))
            } else {
                face_domain(index, faces).or_else(by_spine)
            };
            (ranges?, [SEED_PATCHES; 2])
        }
    };
    let mut evaluate = |u: f64, v: f64| {
        let point = keep_refusal(
            &evaluation.refusal,
            evaluation
                .admission()
                .within_work_slice(&evaluation.work, |admission| {
                    model_surface_point_by_id(admission, index, owner, u, v)
                }),
        );
        evaluation.settle(1);
        point.map(crate::units::FinitePoint3::get)
    };
    if !trims_meet_vertices(
        ir,
        index,
        faces.get(owner),
        ranges,
        tolerance,
        evaluation,
        &mut evaluate,
    ) {
        return None;
    }
    let breaks = keep_refusal(
        &evaluation.refusal,
        procedural_surface_breaks(evaluation.admission(), index, owner, ranges)
            .map_err(EvaluationFailure::<()>::ResourceLimit),
    )?;
    if let Some(sweep) = LinearSweep::of(index, procedural) {
        let surface = sweep.fit(
            ranges,
            &breaks[0],
            tolerance,
            evaluation,
            budget,
            &mut evaluate,
        )?;
        return Some(SurfaceFit {
            surface,
            free_form_blend,
            analytic_blend,
        });
    }
    let Grid {
        rows,
        knots: [u_knots, v_knots],
    } = sample(
        [
            Axis::new(ranges[0], &breaks[0], seeds[0])?,
            Axis::new(ranges[1], &breaks[1], seeds[1])?,
        ],
        false,
        tolerance,
        budget,
        &mut evaluate,
    )?;
    let count = rows.len().checked_mul(rows.first()?.len())?;
    let surface = NurbsSurface::new(
        NurbsSurfaceAxis::new(3, u_knots, false),
        NurbsSurfaceAxis::new(3, v_knots, false),
        NurbsPoleGrid::Polynomial { rows },
        false,
    )
    .ok()?;
    budget.poles = budget.poles.checked_sub(count)?;
    Some(SurfaceFit {
        surface,
        free_form_blend,
        analytic_blend,
    })
}

impl Approximator<'_> {
    /// A B-spline carrier on the exact intersection of two solved surfaces, for
    /// an intersection curve whose stored carrier is a coarse degree-one chart. It
    /// keeps the chart's parameter interval, so edge ranges and pcurves stay valid.
    pub fn exact_intersection(&mut self, curve: &str) -> Option<SolvedCurveGeometry> {
        if let Some(fitted) = self.exact_intersections.get(curve) {
            return fitted.clone();
        }
        let fit = match self
            .exact_ahead
            .remove(curve)
            .and_then(|ahead| self.take(ahead))
        {
            Some(ahead) => ahead.fit,
            None => {
                let ir = self.ir;
                let index = &*self
                    .index
                    .get_or_insert_with(|| ModelIndex::new_model_only(ir));
                fit_exact_intersection(
                    ir,
                    index,
                    &self.edges,
                    &self.evaluation,
                    &mut self.budget,
                    curve,
                )
            }
        };
        let fitted = fit.map(|fit| {
            self.free_form_curves += usize::from(fit.relaxed);
            fit.curve
        });
        self.exact_intersections
            .insert(curve.to_owned(), fitted.clone());
        fitted
    }

    /// A degree-one intersection chart with its ends on the vertices of its edges,
    /// for a curve with no exact carrier.
    pub fn chart_on_edge_vertices(&mut self, curve: &str) -> Option<SolvedCurveGeometry> {
        let ir = self.ir;
        let index = &*self
            .index
            .get_or_insert_with(|| ModelIndex::new_model_only(ir));
        let (owner, chart, cache) = exact_intersection_chart(index, curve)?;
        chart_ending_on_edge_vertices(index, self.edges.get(owner), chart, cache)
            .map(SolvedCurveGeometry::Nurbs)
    }

    /// Fit a carrier with the edge's residual limit in model length units.
    pub fn curve_with_residual_limit(
        &mut self,
        curve: &str,
        tolerance: crate::scalar::PositiveLength,
    ) -> Option<SolvedCurveGeometry> {
        let ir = self.ir;
        let index = &*self
            .index
            .get_or_insert_with(|| ModelIndex::new_model_only(ir));
        sample_curve_with_limit(
            index,
            &self.edges,
            &self.evaluation,
            &mut self.budget,
            curve,
            tolerance.get(),
        )
    }

    /// A sampled B-spline carrier for a procedural curve, sampled once.
    pub fn curve(&mut self, curve: &str) -> Option<SolvedCurveGeometry> {
        if let Some(sampled) = self.curves.get(curve) {
            return sampled.clone();
        }
        let sampled = match self
            .sampled_ahead
            .remove(curve)
            .and_then(|ahead| self.take(ahead))
        {
            Some(ahead) => ahead.fit.map(|fit| fit.curve),
            None => {
                let ir = self.ir;
                let index = &*self
                    .index
                    .get_or_insert_with(|| ModelIndex::new_model_only(ir));
                sample_curve(
                    ir,
                    index,
                    &self.edges,
                    &self.evaluation,
                    &mut self.budget,
                    curve,
                )
            }
        };
        self.curves.insert(curve.to_owned(), sampled.clone());
        sampled
    }
}

/// Read-only `Sync` view of precomputed [`Approximator`] fits for parallel emission.
#[derive(Clone, Copy)]
pub struct ApproximatorView<'view, 'ir> {
    index: Option<&'view ModelIndex<'ir>>,
    edges: &'view CurveEdges<'ir>,
    surface_work_spent: bool,
    failed_surfaces: &'view HashSet<String>,
    ahead: &'view HashMap<String, Forked<Option<AheadFit<Option<SurfaceFit>>>>>,
    exact_ahead: &'view HashMap<String, Forked<Option<AheadFit<Option<CurveFit>>>>>,
    sampled_ahead: &'view HashMap<String, Forked<Option<AheadFit<Option<CurveFit>>>>>,
    exact_intersections: &'view HashMap<String, Option<SolvedCurveGeometry>>,
    curves: &'view HashMap<String, Option<SolvedCurveGeometry>>,
}

impl<'view> ApproximatorView<'view, '_> {
    /// Read-only check for a precomputed surface approximation.
    pub fn peek_surface(&self, surface: &str) -> SurfacePeek<'view> {
        if self.surface_work_spent || self.failed_surfaces.contains(surface) {
            return SurfacePeek::Failed;
        }
        match self.ahead.get(surface) {
            Some(forked) => match forked.value.as_ref() {
                Some(ahead) => SurfacePeek::Ahead(ahead.fit.as_ref().map(|fit| &fit.surface)),
                None => SurfacePeek::Miss,
            },
            None => SurfacePeek::Miss,
        }
    }

    /// Read-only check for a precomputed exact intersection curve.
    pub fn peek_exact_intersection(&self, curve: &str) -> ExactCurvePeek<'view> {
        if let Some(cached) = self.exact_intersections.get(curve) {
            return ExactCurvePeek::Cached(cached.as_ref());
        }
        if let Some(forked) = self.exact_ahead.get(curve) {
            return match forked.value.as_ref() {
                Some(ahead) => ExactCurvePeek::Ahead(ahead.fit.as_ref().map(|fit| &fit.curve)),
                None => ExactCurvePeek::Miss,
            };
        }
        let Some(index) = self.index else {
            return ExactCurvePeek::Miss;
        };
        if exact_intersection_chart(index, curve).is_none() {
            ExactCurvePeek::NotApplicable
        } else {
            ExactCurvePeek::Miss
        }
    }

    /// Read-only check for a precomputed sampled procedural curve.
    pub fn peek_sampled_curve(&self, curve: &str) -> SampledCurvePeek<'view> {
        if let Some(cached) = self.curves.get(curve) {
            return SampledCurvePeek::Cached(cached.as_ref());
        }
        match self.sampled_ahead.get(curve) {
            Some(forked) => match forked.value.as_ref() {
                Some(ahead) => SampledCurvePeek::Ahead(ahead.fit.as_ref().map(|fit| &fit.curve)),
                None => SampledCurvePeek::Miss,
            },
            None => SampledCurvePeek::Miss,
        }
    }

    /// Read-only equivalent of [`Approximator::chart_on_edge_vertices`] using the index
    /// initialized by [`Approximator::fit_requests_ahead_with_workers`].
    pub fn chart_on_edge_vertices_ro(&self, curve: &str) -> Option<SolvedCurveGeometry> {
        let index = self.index?;
        let (owner, chart, cache) = exact_intersection_chart(index, curve)?;
        chart_ending_on_edge_vertices(index, self.edges.get(owner), chart, cache)
            .map(SolvedCurveGeometry::Nurbs)
    }
}

impl<'ir> Approximator<'ir> {
    /// Returns a `Sync` read-only view of precomputed fits for parallel region emission.
    pub fn ahead_view(&self) -> ApproximatorView<'_, 'ir> {
        ApproximatorView {
            index: self.index.as_ref(),
            edges: &self.edges,
            surface_work_spent: self.evaluation.work.exhausted()
                && self.evaluation.context.resource_refusal().is_none(),
            failed_surfaces: &self.failed_surfaces,
            ahead: &self.ahead,
            exact_ahead: &self.exact_ahead,
            sampled_ahead: &self.sampled_ahead,
            exact_intersections: &self.exact_intersections,
            curves: &self.curves,
        }
    }

    /// Read-only check for a precomputed surface approximation.
    pub fn peek_surface(&self, surface: &str) -> SurfacePeek<'_> {
        self.ahead_view().peek_surface(surface)
    }

    /// Read-only check for a precomputed exact intersection curve.
    pub fn peek_exact_intersection(&self, curve: &str) -> ExactCurvePeek<'_> {
        self.ahead_view().peek_exact_intersection(curve)
    }

    /// Read-only check for a precomputed sampled procedural curve.
    pub fn peek_sampled_curve(&self, curve: &str) -> SampledCurvePeek<'_> {
        self.ahead_view().peek_sampled_curve(curve)
    }

    /// Read-only equivalent of [`Self::chart_on_edge_vertices`] using the index initialized by
    /// [`Self::fit_requests_ahead_with_workers`].
    pub fn chart_on_edge_vertices_ro(&self, curve: &str) -> Option<SolvedCurveGeometry> {
        self.ahead_view().chart_on_edge_vertices_ro(curve)
    }

    /// Atomically verifies and commits a chunk's precomputed approximation hits (in exact call
    /// order) together with `chunk_fork`. On failure, neither `self` nor the context is mutated.
    pub fn commit_ahead_batch_with_chunk<T>(
        &mut self,
        items: &[(AheadKind, &str)],
        chunk_fork: &Forked<T>,
    ) -> BatchCommitOutcome {
        fn check_entry<U>(
            forked: Option<&Forked<Option<AheadFit<U>>>>,
            trial: &DecodeContext<'_>,
            rem_work: &mut [Option<usize>; 3],
            rem_samples: &mut usize,
            rem_poles: &mut usize,
        ) -> BatchCommitOutcome {
            let Some(forked) = forked else {
                return BatchCommitOutcome::ApproximatorMismatch;
            };
            let Some(ahead) = forked.value.as_ref() else {
                return BatchCommitOutcome::ApproximatorMismatch;
            };
            let strict_matches = if ahead.assumed_strict_exhausted {
                rem_work[2].is_none()
            } else if ahead.used_strict || ahead.strict_exhausted || ahead.work[2] > 0 {
                rem_work[2].is_some()
            } else {
                true
            };
            if !strict_matches {
                return BatchCommitOutcome::ApproximatorMismatch;
            }
            for (rem_slot, &work) in rem_work.iter_mut().zip(&ahead.work) {
                if work > 0 {
                    let Some(rem) = *rem_slot else {
                        return BatchCommitOutcome::ApproximatorMismatch;
                    };
                    if work > rem {
                        return BatchCommitOutcome::ApproximatorMismatch;
                    }
                    *rem_slot = Some(rem - work);
                }
            }
            if ahead.strict_exhausted {
                rem_work[2] = None;
            }
            if ahead.samples > *rem_samples || ahead.largest_grid > *rem_poles {
                return BatchCommitOutcome::ApproximatorMismatch;
            }
            *rem_samples -= ahead.samples;
            *rem_poles -= ahead.poles;
            if !trial.commit_fork(forked) {
                return BatchCommitOutcome::ContextRefused;
            }
            BatchCommitOutcome::Committed
        }

        if items.is_empty() {
            return if self.evaluation.context.commit_fork(chunk_fork) {
                BatchCommitOutcome::Committed
            } else {
                BatchCommitOutcome::ContextRefused
            };
        }

        let surface_spent = self.evaluation.work.exhausted()
            && self.evaluation.context.resource_refusal().is_none();
        let counters = self.evaluation.counters();
        let mut rem_work =
            counters.map(|counter| (!counter.exhausted()).then(|| counter.remaining()));
        let mut rem_samples = self.budget.samples;
        let mut rem_poles = self.budget.poles;
        let arena = DecodeArena::new();
        let trial = self.evaluation.context.checkpoint().resume(&arena);

        let mut seen = HashSet::new();
        for &(kind, key) in items {
            if !seen.insert((kind, key)) {
                return BatchCommitOutcome::ApproximatorMismatch;
            }
            if matches!(kind, AheadKind::Surface)
                && (surface_spent || self.failed_surfaces.contains(key))
            {
                return BatchCommitOutcome::ApproximatorMismatch;
            }
            let outcome = match kind {
                AheadKind::Surface => check_entry(
                    self.ahead.get(key),
                    &trial,
                    &mut rem_work,
                    &mut rem_samples,
                    &mut rem_poles,
                ),
                AheadKind::ExactIntersection => check_entry(
                    self.exact_ahead.get(key),
                    &trial,
                    &mut rem_work,
                    &mut rem_samples,
                    &mut rem_poles,
                ),
                AheadKind::SampledCurve => check_entry(
                    self.sampled_ahead.get(key),
                    &trial,
                    &mut rem_work,
                    &mut rem_samples,
                    &mut rem_poles,
                ),
            };
            if outcome != BatchCommitOutcome::Committed {
                return outcome;
            }
        }
        if !trial.commit_fork(chunk_fork) {
            return BatchCommitOutcome::ContextRefused;
        }

        for &(kind, key) in items {
            match kind {
                AheadKind::Surface => {
                    let Some(ahead) = self.ahead.remove(key).and_then(|forked| self.take(forked))
                    else {
                        debug_assert!(false, "verified ahead surface must commit");
                        return BatchCommitOutcome::ApproximatorMismatch;
                    };
                    if let Some(fit) = ahead.fit {
                        self.free_form_blends += usize::from(fit.free_form_blend);
                        self.analytic_blends += usize::from(fit.analytic_blend);
                    } else {
                        self.failed_surfaces.insert(key.to_owned());
                    }
                }
                AheadKind::ExactIntersection => {
                    let Some(ahead) = self
                        .exact_ahead
                        .remove(key)
                        .and_then(|forked| self.take(forked))
                    else {
                        debug_assert!(false, "verified ahead exact intersection must commit");
                        return BatchCommitOutcome::ApproximatorMismatch;
                    };
                    let fitted = ahead.fit.map(|fit| {
                        self.free_form_curves += usize::from(fit.relaxed);
                        fit.curve
                    });
                    self.exact_intersections.insert(key.to_owned(), fitted);
                }
                AheadKind::SampledCurve => {
                    let Some(ahead) = self
                        .sampled_ahead
                        .remove(key)
                        .and_then(|forked| self.take(forked))
                    else {
                        debug_assert!(false, "verified ahead sampled curve must commit");
                        return BatchCommitOutcome::ApproximatorMismatch;
                    };
                    let sampled = ahead.fit.map(|fit| fit.curve);
                    self.curves.insert(key.to_owned(), sampled);
                }
            }
        }
        let committed = self.evaluation.context.commit_fork(chunk_fork);
        debug_assert!(committed, "verified chunk fork must commit");
        BatchCommitOutcome::Committed
    }
}

/// The owner, degree-one chart and cache of an intersection curve whose stored carrier is a
/// degree-one chart.
fn exact_intersection_chart<'a>(
    index: &ModelIndex<'a>,
    curve: &str,
) -> Option<(
    &'a CurveId,
    &'a NurbsCurve,
    Option<&'a crate::geometry::legacy_cache::LegacyCache>,
)> {
    let procedural = index
        .procedural_curves_for_curve(curve, StandardIndex)?
        .first()?;
    let ProceduralCurveDefinition::Intersection { cache, .. } = procedural.definition() else {
        return None;
    };
    let owner = index.curves(curve, StandardIndex)?;
    let SolvedCurveGeometry::Nurbs(chart) = owner.geometry.solved()? else {
        return None;
    };
    (chart.degree() == 1).then_some((&owner.id, chart, cache.as_ref()))
}

/// The exact intersection carrier of `curve` within the strict limit, or within the free-form
/// limit for a curve on a free-form surface that misses the strict limit, drawing on
/// `evaluation` and `budget`.
fn fit_exact_intersection(
    ir: &CadIr,
    index: &ModelIndex<'_>,
    edges: &CurveEdges<'_>,
    evaluation: &FitEvaluation<'_>,
    budget: &mut FitBudget,
    curve: &str,
) -> Option<CurveFit> {
    let strict_limit = ir.tolerances.linear.get() * TOLERANCE_FRACTION;
    let (owner, chart, cache) = exact_intersection_chart(index, curve)?;
    let ProceduralCurveDefinition::Intersection { context, .. } = index
        .procedural_curves_for_curve(curve, StandardIndex)?
        .first()?
        .definition()
    else {
        return None;
    };
    let chart = &chart_ending_on_edge_vertices(index, edges.get(owner), chart, cache)?;
    let carrier = exact_carrier(index, context)?;
    let free_form = carrier.has_free_form_surface();
    let range = nurbs_curve_parameter_domain(chart)
        .map(crate::topology::IncreasingParameterInterval::endpoints)?;
    let seeds = &SmoothChart::of(chart)?;
    // A curve on a free-form surface first tries the strict limit. A piecewise support can
    // make that limit unreachable within the work caps, and the curve then keeps the
    // free-form limit, which the export states.
    let attempts: &[(f64, &WorkBudget)] = if free_form {
        &[
            (strict_limit, evaluation.strict_curve_work()),
            (
                FREE_FORM_BLEND_RESIDUAL.max(strict_limit),
                &evaluation.exact_curve_work,
            ),
        ]
    } else {
        &[(strict_limit, &evaluation.exact_curve_work)]
    };
    // Keep repeated projections within a fit local to its worker. Sharing
    // the store between unrelated curves serializes every projection.
    let fit = Arc::<SupportFeet>::default().scope(|| {
        crate::eval::with_section_memo(|| {
            let mut fit = None;
            for (attempt, &(tolerance, work)) in attempts.iter().enumerate() {
                let mut evaluate = |u: f64, _: f64| {
                    let point = keep_refusal(
                        &evaluation.refusal,
                        evaluation
                            .admission()
                            .within_work_slice(work, |admission| match carrier {
                                ExactCarrier::Intersection(supports) => {
                                    exact_intersection_point(admission, supports, seeds, u)
                                }
                                ExactCarrier::BlendRail {
                                    supports,
                                    side,
                                    radius,
                                } => exact_blend_rail_point(
                                    admission, supports, side, radius, seeds, u,
                                ),
                                ExactCarrier::BlendCap {
                                    supports,
                                    radius,
                                    other,
                                } => exact_blend_cap_point(
                                    admission, supports, radius, other, seeds, u,
                                ),
                            }),
                    );
                    evaluation.settle(1);
                    point.map(crate::units::FinitePoint3::get)
                };
                let fitted = sample(
                    [
                        Axis::new(range, &[], SEED_PATCHES)?,
                        Axis::new([0.0, 1.0], &[], 1)?,
                    ],
                    true,
                    tolerance,
                    budget,
                    &mut evaluate,
                );
                if let Some(grid) = fitted {
                    fit = Some((grid, free_form && attempt > 0));
                    break;
                }
                if evaluation.ahead.as_ref().is_some_and(|drawn| {
                    drawn.strict_interrupted.get() || drawn.hard_interrupted.get()
                }) {
                    break;
                }
            }
            fit
        })
    });
    let (
        Grid {
            rows,
            knots: [knots, _],
        },
        relaxed,
    ) = fit?;
    let points: Vec<_> = rows
        .into_iter()
        .filter_map(|row| row.first().copied())
        .collect();
    let count = points.len();
    let fitted = NurbsCurve::new(3, knots, NurbsPoles3::Polynomial { points }, false).ok()?;
    budget.poles = budget.poles.checked_sub(count)?;
    Some(CurveFit {
        curve: SolvedCurveGeometry::Nurbs(fitted),
        relaxed,
    })
}

/// A sampled B-spline carrier for the procedural curve `curve`, drawing on `evaluation` and
/// `budget`.
fn sample_curve(
    ir: &CadIr,
    index: &ModelIndex<'_>,
    edges: &CurveEdges<'_>,
    evaluation: &FitEvaluation<'_>,
    budget: &mut FitBudget,
    curve: &str,
) -> Option<SolvedCurveGeometry> {
    sample_curve_with_limit(
        index,
        edges,
        evaluation,
        budget,
        curve,
        ir.tolerances.linear.get() * TOLERANCE_FRACTION,
    )
}

fn sample_curve_with_limit(
    index: &ModelIndex<'_>,
    edges: &CurveEdges<'_>,
    evaluation: &FitEvaluation<'_>,
    budget: &mut FitBudget,
    curve: &str,
    tolerance: f64,
) -> Option<SolvedCurveGeometry> {
    let procedural = index
        .procedural_curves_for_curve(curve, StandardIndex)?
        .first()?;
    if matches!(procedural.definition(), ProceduralCurveDefinition::Helix(_)) {
        return None;
    }
    let owner = &index.curves(curve, StandardIndex)?.id;
    let range = curve_domain(index, edges, owner)?;
    let slack = DOMAIN_SLACK_RELATIVE * (range[1] - range[0]).abs().max(1.0);
    let edges_inside = edges
        .get(owner)
        .iter()
        .filter_map(|edge| edge.param_range().map(crate::units::FiniteVector::get))
        .all(|[start, end]| {
            start.min(end) >= range[0] - slack && start.max(end) <= range[1] + slack
        });
    if !edges_inside {
        return None;
    }
    if let Some(exact) = exact_projection_or_offset(index, procedural.definition(), range) {
        return Some(exact);
    }
    if matches!(
        procedural.definition(),
        ProceduralCurveDefinition::Projection(_) | ProceduralCurveDefinition::Offset(_)
    ) {
        return certified::fit(
            index,
            procedural.definition(),
            range,
            tolerance,
            evaluation,
            budget,
            owner,
        );
    }
    if let Some(exact) = spline_through_plane(index, procedural.definition(), range, evaluation)
        .or_else(|| isocurve_of_spline_surface(index, procedural.definition(), evaluation))
        .or_else(|| isocurve_of_linear_sweep(index, procedural.definition()))
    {
        return Some(SolvedCurveGeometry::Nurbs(exact));
    }
    let mut evaluate = |u: f64| {
        let point = keep_refusal(
            &evaluation.refusal,
            evaluation
                .admission()
                .within_work_slice(&evaluation.work, |admission| {
                    model_curve_point_by_id(admission, index, owner, u)
                }),
        );
        evaluation.settle(1);
        point.map(crate::units::FinitePoint3::get)
    };
    // A uniform fit cannot converge across a corner that falls between its samples, so
    // supply known corner parameters as axis breaks.
    let breaks = curve_corner_parameters(procedural.definition(), range);
    let (knots, points) = fit_curve(range, &breaks, tolerance, budget, &mut evaluate)?;
    let count = points.len();
    let curve = NurbsCurve::new(3, knots, NurbsPoles3::Polynomial { points }, false).ok()?;
    budget.poles = budget.poles.checked_sub(count)?;
    Some(SolvedCurveGeometry::Nurbs(curve))
}

/// The knots and poles of the clamped cubic that follows `evaluate` over
/// `range` within `tolerance`, on spans that start at `breaks`.
fn fit_curve(
    range: [f64; 2],
    breaks: &[f64],
    tolerance: f64,
    budget: &mut FitBudget,
    evaluate: &mut dyn FnMut(f64) -> Option<Point3>,
) -> Option<(Vec<f64>, Vec<Point3>)> {
    let Grid {
        rows,
        knots: [knots, _],
    } = sample(
        [
            Axis::new(range, breaks, SEED_PATCHES)?,
            Axis::new([0.0, 1.0], &[], 1)?,
        ],
        true,
        tolerance,
        budget,
        &mut |u, _| evaluate(u),
    )?;
    let points = rows
        .into_iter()
        .filter_map(|row| row.first().copied())
        .collect();
    Some((knots, points))
}

/// [`fit_curve`] with a budget for one curve.
pub(crate) fn follow_curve(
    range: [f64; 2],
    breaks: &[f64],
    tolerance: f64,
    evaluate: &mut dyn FnMut(f64) -> Option<Point3>,
) -> Option<(Vec<f64>, Vec<Point3>)> {
    let mut budget = FitBudget::new(MAX_SAMPLES, MAX_POLES);
    fit_curve(range, breaks, tolerance, &mut budget, evaluate)
}

/// The exact spline of a parameter-space spline on a plane. A plane is affine in its parameters,
/// so the curve keeps its knots, including the corners that a uniform sampled fit cannot resolve.
fn spline_through_plane(
    index: &ModelIndex<'_>,
    definition: &ProceduralCurveDefinition,
    range: [f64; 2],
    evaluation: &FitEvaluation<'_>,
) -> Option<NurbsCurve> {
    let ProceduralCurveDefinition::SurfaceCurve {
        family:
            crate::geometry::surface_curves::SurfaceCurveFamily::Parametric {
                context,
                tail: None,
            },
        ..
    } = definition
    else {
        return None;
    };
    let [side, other] = context.sides();
    if other.surface.is_some() || other.pcurve.is_some() {
        return None;
    }
    let surface = side.surface.as_ref()?;
    let carrier = index.surfaces(surface.as_str(), StandardIndex)?;
    if !matches!(
        carrier.geometry.solved(),
        Some(SolvedSurfaceGeometry::Plane(_))
    ) {
        return None;
    }
    let PcurveGeometry::Nurbs { nurbs } = &side.pcurve.as_ref()?.geometry else {
        return None;
    };
    let knots = nurbs.knots().as_slice();
    if knots.first() != Some(&range[0]) || knots.last() != Some(&range[1]) {
        return None;
    }
    let on_plane = |u: f64, v: f64| {
        keep_refusal(
            &evaluation.refusal,
            evaluation
                .admission()
                .within_work_slice(&evaluation.work, |admission| {
                    model_surface_point_by_id(admission, index, surface, u, v)
                }),
        )
        .map(crate::units::FinitePoint3::get)
    };
    let origin = on_plane(0.0, 0.0)?;
    let along_u = on_plane(1.0, 0.0)?;
    let along_v = on_plane(0.0, 1.0)?;
    let points = nurbs
        .pole_rows()
        .raw_points()
        .into_iter()
        .map(|pole| {
            Point3::new(
                origin.x + (along_u.x - origin.x) * pole.u + (along_v.x - origin.x) * pole.v,
                origin.y + (along_u.y - origin.y) * pole.u + (along_v.y - origin.y) * pole.v,
                origin.z + (along_u.z - origin.z) * pole.u + (along_v.z - origin.z) * pole.v,
            )
        })
        .collect();
    NurbsCurve::from_lanes(
        nurbs.degree(),
        knots.to_vec(),
        points,
        nurbs.pole_rows().weights(),
        nurbs.periodic(),
    )
    .ok()
}

/// The parameters inside `range` where the parameter-space spline of a surface curve has only
/// position continuity: its interior knots repeated as often as its degree.
fn curve_corner_parameters(definition: &ProceduralCurveDefinition, range: [f64; 2]) -> Vec<f64> {
    let ProceduralCurveDefinition::SurfaceCurve {
        family: crate::geometry::surface_curves::SurfaceCurveFamily::Parametric { context, .. },
        ..
    } = definition
    else {
        return Vec::new();
    };
    let [side, _] = context.sides();
    let Some(PcurveGeometry::Nurbs { nurbs }) = side.pcurve.as_ref().map(|pcurve| &pcurve.geometry)
    else {
        return Vec::new();
    };
    let Ok(degree) = usize::try_from(nurbs.degree()) else {
        return Vec::new();
    };
    nurbs
        .knots()
        .as_slice()
        .chunk_by(|a, b| a == b)
        .filter(|run| run.len() >= degree)
        .filter_map(|run| run.first().copied())
        .filter(|knot| *knot > range[0] && *knot < range[1])
        .collect()
}

/// The exact isocurve of a straight parameter-space line that crosses a whole spline surface at a
/// constant parameter. Its knots can be far too dense for a uniform sampled fit to resolve.
fn isocurve_of_spline_surface(
    index: &ModelIndex<'_>,
    definition: &ProceduralCurveDefinition,
    evaluation: &FitEvaluation<'_>,
) -> Option<NurbsCurve> {
    let ProceduralCurveDefinition::SurfaceCurve {
        family:
            crate::geometry::surface_curves::SurfaceCurveFamily::Parametric {
                context,
                tail: None,
            },
        ..
    } = definition
    else {
        return None;
    };
    let [side, other] = context.sides();
    if other.surface.is_some() || other.pcurve.is_some() {
        return None;
    }
    let carrier = index.surfaces(side.surface.as_ref()?.as_str(), StandardIndex)?;
    let Some(SolvedSurfaceGeometry::Nurbs(surface)) = carrier.geometry.solved() else {
        return None;
    };
    let PcurveGeometry::Nurbs { nurbs } = &side.pcurve.as_ref()?.geometry else {
        return None;
    };
    let ([first, last], 1) = (
        <[Point2; 2]>::try_from(nurbs.pole_rows().raw_points()).ok()?,
        nurbs.degree(),
    ) else {
        return None;
    };
    let domain = |knots: &[f64]| Some((*knots.first()?, *knots.last()?));
    // The isocurve keeps the surface's own knots, so it has the parameters of this line only
    // when the line covers the same parameter interval. A line that runs backward takes the
    // reversed isocurve.
    let line_domain = domain(nurbs.knots().as_slice())?;
    let crossing = |domain: (f64, f64), a: f64, b: f64| {
        (line_domain == domain)
            .then(|| LineCrossing::between(domain, a, b))
            .flatten()
    };
    let u_domain = domain(surface.u_knots().as_slice())?;
    let v_domain = domain(surface.v_knots().as_slice())?;
    let (axis, at, crossing) =
        if let Some(crossing) = crossing(u_domain, first.u, last.u).filter(|_| first.v == last.v) {
            (
                crate::geometry::nurbs::SurfaceParameterAxis::V,
                first.v,
                crossing,
            )
        } else {
            (
                crate::geometry::nurbs::SurfaceParameterAxis::U,
                first.u,
                crossing(v_domain, first.v, last.v).filter(|_| first.u == last.u)?,
            )
        };
    match crate::eval::nurbs_surface_isocurve(evaluation.admission(), surface, axis, at) {
        Ok(curve) => crossing.orient(curve?, line_domain),
        Err(limit) => {
            if evaluation.refusal.get().is_none() {
                evaluation.refusal.set(Some(limit));
            }
            None
        }
    }
}

/// The direction in which a straight parameter-space line crosses a whole parameter interval.
#[derive(Clone, Copy)]
enum LineCrossing {
    Forward,
    Backward,
}

impl LineCrossing {
    fn between(domain: (f64, f64), from: f64, to: f64) -> Option<Self> {
        if from == domain.0 && to == domain.1 {
            Some(Self::Forward)
        } else if from == domain.1 && to == domain.0 {
            Some(Self::Backward)
        } else {
            None
        }
    }

    /// `curve` in the direction of the line, over the same parameter interval.
    fn orient(self, mut curve: NurbsCurve, domain: (f64, f64)) -> Option<NurbsCurve> {
        if matches!(self, Self::Backward) {
            curve.reverse_parameterization_in_range(
                crate::scalar::FiniteReal::new(domain.0)?,
                crate::scalar::FiniteReal::new(domain.1)?,
            )?;
        }
        Some(curve)
    }
}

/// The directrix of a linear sweep, moved along the sweep, for a straight parameter-space line
/// that crosses the whole sweep at a constant sweep parameter. Its knots can be far too dense for
/// a uniform sampled fit to resolve.
fn isocurve_of_linear_sweep(
    index: &ModelIndex<'_>,
    definition: &ProceduralCurveDefinition,
) -> Option<NurbsCurve> {
    let ProceduralCurveDefinition::SurfaceCurve {
        family:
            crate::geometry::surface_curves::SurfaceCurveFamily::Parametric {
                context,
                tail: None,
            },
        ..
    } = definition
    else {
        return None;
    };
    let [side, other] = context.sides();
    if other.surface.is_some() || other.pcurve.is_some() {
        return None;
    }
    let procedural =
        index.procedural_surface_for_surface(side.surface.as_ref()?.as_str(), StandardIndex)?;
    let ProceduralSurfaceDefinition::LinearSweep(sweep) = procedural.definition() else {
        return None;
    };
    let PcurveGeometry::Nurbs { nurbs } = &side.pcurve.as_ref()?.geometry else {
        return None;
    };
    let ([first, last], 1) = (
        <[Point2; 2]>::try_from(nurbs.pole_rows().raw_points()).ok()?,
        nurbs.degree(),
    ) else {
        return None;
    };
    let directrix = index.curves(sweep.directrix().as_str(), StandardIndex)?;
    let Some(SolvedCurveGeometry::Nurbs(directrix)) = directrix.geometry.solved() else {
        return None;
    };
    let knots = directrix.knots().as_slice();
    let line_knots = nurbs.knots().as_slice();
    // The moved directrix keeps its own knots, so it has the parameters of this line only when
    // the line covers the same parameter interval. A line that runs backward takes the reversed
    // directrix.
    let domain = (*knots.first()?, *knots.last()?);
    if first.v != last.v || (*line_knots.first()?, *line_knots.last()?) != domain {
        return None;
    }
    let crossing = LineCrossing::between(domain, first.u, last.u)?;
    let direction = sweep.direction().get();
    let points = directrix
        .pole_rows()
        .raw_points()
        .into_iter()
        .map(|pole| {
            Point3::new(
                pole.x + direction.x * first.v,
                pole.y + direction.y * first.v,
                pole.z + direction.z * first.v,
            )
        })
        .collect();
    NurbsCurve::from_lanes(
        directrix.degree(),
        knots.to_vec(),
        points,
        directrix.pole_rows().weights(),
        directrix.periodic(),
    )
    .ok()
    .and_then(|moved| crossing.orient(moved, domain))
}

fn keep_refusal<T, R>(
    refusal: &Cell<Option<ResourceLimit>>,
    result: Result<T, EvaluationFailure<R>>,
) -> Option<T> {
    match finite_or_refusal(result) {
        Ok(value) => value,
        Err(limit) => {
            if refusal.get().is_none() {
                refusal.set(Some(limit));
            }
            None
        }
    }
}

/// Whether every trim endpoint of these faces lies in the sampled
/// domain and maps onto one of its edge vertices. A pcurve the evaluator
/// cannot place at an endpoint, of any kind, fails the check.
fn trims_meet_vertices(
    ir: &CadIr,
    index: &ModelIndex<'_>,
    faces: &[&Face],
    ranges: [[f64; 2]; 2],
    residual: f64,
    evaluation: &FitEvaluation<'_>,
    evaluate: &mut Evaluate<'_>,
) -> bool {
    let slack = ranges.map(|range| DOMAIN_SLACK_RELATIVE * (range[1] - range[0]).abs().max(1.0));
    let inside = |uv: Point2| {
        uv.u >= ranges[0][0] - slack[0]
            && uv.u <= ranges[0][1] + slack[0]
            && uv.v >= ranges[1][0] - slack[1]
            && uv.v <= ranges[1][1] + slack[1]
    };
    let vertex = |id: &str| {
        let vertex = index.vertices(id, StandardIndex)?;
        let point = index.points(vertex.point.as_str(), StandardIndex)?;
        Some((
            point.position().get(),
            vertex
                .tolerance
                .map_or(0.0, crate::scalar::PositiveLength::get),
        ))
    };
    for face in faces {
        let Some(boundary) = face.loops.boundary() else {
            return false;
        };
        for loop_id in boundary {
            let Some(loop_) = index.loops(loop_id.as_str(), StandardIndex) else {
                return false;
            };
            for coedge_id in loop_.coedges() {
                let Some(coedge) = index.coedges(coedge_id.as_str(), StandardIndex) else {
                    return false;
                };
                let Some(edge) = index.edges(coedge.edge.as_str(), StandardIndex) else {
                    return false;
                };
                let Some(ends) = &edge.ends else {
                    return false;
                };
                let (Some((start, start_tolerance)), Some((end, end_tolerance))) =
                    (vertex(ends.start.as_str()), vertex(ends.end.as_str()))
                else {
                    return false;
                };
                let allowance = [
                    start_tolerance,
                    end_tolerance,
                    edge.tolerance
                        .map_or(0.0, crate::scalar::PositiveLength::get),
                ]
                .into_iter()
                .fold(ir.tolerances.linear.get(), f64::max)
                    + residual;
                for use_ in &coedge.pcurves {
                    let Some(range) = use_.parameter_range else {
                        continue;
                    };
                    let Some(pcurve) = index.pcurves(use_.pcurve.as_str(), StandardIndex) else {
                        return false;
                    };
                    for t in range.endpoints() {
                        let uv = keep_refusal(
                            &evaluation.refusal,
                            evaluation
                                .admission()
                                .within_work_slice(&evaluation.work, |admission| {
                                    pcurve_uv(admission, &pcurve.geometry, t)
                                }),
                        );
                        let Some(uv) = uv else {
                            return false;
                        };
                        let uv = uv.get();
                        if !inside(uv) {
                            return false;
                        }
                        let Some(point) = evaluate(uv.u, uv.v) else {
                            return false;
                        };
                        if point.distance(start).min(point.distance(end)) > allowance {
                            return false;
                        }
                    }
                }
            }
        }
    }
    true
}

/// The bounding box of the faces' trim pcurves.
fn face_domain(index: &ModelIndex<'_>, faces: &[&Face]) -> Option<[[f64; 2]; 2]> {
    let mut bounds: Option<[[f64; 2]; 2]> = None;
    for face in faces {
        for loop_id in face.loops.boundary()? {
            let loop_ = index.loops(loop_id.as_str(), StandardIndex)?;
            for coedge_id in loop_.coedges() {
                let coedge = index.coedges(coedge_id.as_str(), StandardIndex)?;
                if coedge.pcurves.is_empty() {
                    return None;
                }
                for use_ in &coedge.pcurves {
                    let pcurve = index.pcurves(use_.pcurve.as_str(), StandardIndex)?;
                    let points = match &pcurve.geometry {
                        PcurveGeometry::Line(line) => {
                            let range = use_.parameter_range?.endpoints();
                            let origin = line.origin().get();
                            let direction = *line.direction().as_raw();
                            range
                                .map(|t| {
                                    Point2::new(
                                        origin.u + t * direction.u,
                                        origin.v + t * direction.v,
                                    )
                                })
                                .to_vec()
                        }
                        PcurveGeometry::Nurbs { nurbs } => {
                            if nurbs
                                .pole_rows()
                                .weights()
                                .is_some_and(|weights| weights.iter().any(|w| *w <= 0.0))
                            {
                                return None;
                            }
                            nurbs.pole_rows().raw_points()
                        }
                        _ => return None,
                    };
                    for point in points {
                        if !point.u.is_finite() || !point.v.is_finite() {
                            return None;
                        }
                        match &mut bounds {
                            Some([u, v]) => {
                                u[0] = u[0].min(point.u);
                                u[1] = u[1].max(point.u);
                                v[0] = v[0].min(point.v);
                                v[1] = v[1].max(point.v);
                            }
                            None => bounds = Some([[point.u, point.u], [point.v, point.v]]),
                        }
                    }
                }
            }
        }
    }
    bounds
}

/// How to evaluate an intersection curve exactly.
#[derive(Clone, Copy)]
enum ExactCarrier<'ir> {
    /// A transversal intersection of two solved surfaces.
    Intersection([crate::eval::SectionSupport<'ir>; 2]),
    /// The contact of a constant blend with its solved support `side`.
    BlendRail {
        supports: [crate::eval::SectionSupport<'ir>; 2],
        side: usize,
        radius: f64,
    },
    /// A constant blend's crossing with a solved surface that is not a support.
    BlendCap {
        supports: [crate::eval::SectionSupport<'ir>; 2],
        radius: f64,
        other: crate::eval::SectionSupport<'ir>,
    },
}

impl ExactCarrier<'_> {
    fn has_free_form_surface(&self) -> bool {
        let is_free_form = |surface: &crate::eval::SectionSupport<'_>| match surface {
            crate::eval::SectionSupport::Surface(geometry) => {
                matches!(geometry.solved(), Some(SolvedSurfaceGeometry::Nurbs(_)))
            }
            crate::eval::SectionSupport::Sweep { .. } => true,
            crate::eval::SectionSupport::Edge(_) => false,
        };
        match self {
            Self::Intersection(supports) | Self::BlendRail { supports, .. } => {
                supports.iter().any(&is_free_form)
            }
            Self::BlendCap {
                supports, other, ..
            } => is_free_form(other) || supports.iter().any(&is_free_form),
        }
    }
}

fn exact_carrier<'ir>(
    index: &ModelIndex<'ir>,
    context: &crate::geometry::intersection_curves::IntcurveSupportContext,
) -> Option<ExactCarrier<'ir>> {
    let [first, second] = context.sides();
    let solved = |surface: &SurfaceId| {
        let geometry = &index.surfaces(surface.as_str(), StandardIndex)?.geometry;
        if geometry.solved().is_some() {
            Some(crate::eval::SectionSupport::Surface(geometry))
        } else {
            match crate::eval::support_geometry(EvaluationAdmission::Standard, index, surface)
                .ok()?
            {
                support @ crate::eval::SectionSupport::Sweep { .. } => Some(support),
                _ => None,
            }
        }
    };
    let first = first.surface.as_ref()?;
    let second = second.surface.as_ref()?;
    if let (Some(first), Some(second)) = (solved(first), solved(second)) {
        return Some(ExactCarrier::Intersection([first, second]));
    }
    let (blend, other) = if solved(first).is_none() {
        (first, second)
    } else {
        (second, first)
    };
    let ProceduralSurfaceDefinition::Blend(payload) = index
        .procedural_surface_for_surface(blend.as_str(), StandardIndex)?
        .definition()
    else {
        return None;
    };
    let crate::geometry::blends::BlendRadiusLaw::Constant { signed_radius } = payload.radius()
    else {
        return None;
    };
    let [support_a, support_b] = payload.supports();
    let support_a = &support_a.as_ref()?.surface;
    let support_b = &support_b.as_ref()?.surface;
    let supports = [solved(support_a)?, solved(support_b)?];
    let other_geometry = solved(other)?;
    let radius = signed_radius.get().abs();
    Some(
        match [support_a, support_b].iter().position(|support| {
            if *support == other {
                return true;
            }
            let a = index
                .surfaces(support.as_str(), StandardIndex)
                .and_then(|s| s.geometry.solved());
            let b = index
                .surfaces(other.as_str(), StandardIndex)
                .and_then(|s| s.geometry.solved());
            a.is_some() && a == b
        }) {
            Some(side) => ExactCarrier::BlendRail {
                supports,
                side,
                radius,
            },
            None => ExactCarrier::BlendCap {
                supports,
                radius,
                other: other_geometry,
            },
        },
    )
}

/// Copy a degree-one chart with each end moved onto a vertex of an edge on the
/// curve when the vertex lies within the chart's fit tolerance. A chart can stop
/// short of a tangential end of its curve, and a fitted carrier must reach the
/// vertices of its edges.
fn chart_ending_on_edge_vertices(
    index: &ModelIndex<'_>,
    edges: &[&Edge],
    chart: &NurbsCurve,
    cache: Option<&crate::geometry::legacy_cache::LegacyCache>,
) -> Option<NurbsCurve> {
    let Some(tolerance) = cache.map(|cache| cache.fit_tolerance().get()) else {
        return Some(chart.clone());
    };
    let vertices = edges
        .iter()
        .flat_map(|edge| edge.vertices())
        .filter_map(|vertex| {
            let vertex = index.vertices(vertex.as_str(), StandardIndex)?;
            Some(
                index
                    .points(vertex.point.as_str(), StandardIndex)?
                    .position()
                    .get(),
            )
        })
        .collect::<Vec<_>>();
    let last = chart.pole_rows().raw_points().len().checked_sub(1)?;
    let mut pole = 0;
    chart.map_control_points(|point| {
        let ordinal = pole;
        pole += 1;
        if ordinal != 0 && ordinal != last {
            return point;
        }
        vertices
            .iter()
            .copied()
            .filter(|vertex| vertex.distance(point) <= tolerance)
            .min_by(|a, b| a.distance(point).total_cmp(&b.distance(point)))
            .unwrap_or(point)
    })
}

/// Whether a surface is a blend without a stored section cache.
fn is_spine_blend(definition: &ProceduralSurfaceDefinition) -> bool {
    matches!(definition, ProceduralSurfaceDefinition::Blend(payload) if payload.native().is_none())
}

/// Whether a blend without a stored section cache rests on a NURBS surface.
fn blend_has_free_form_support(
    index: &ModelIndex<'_>,
    definition: &ProceduralSurfaceDefinition,
) -> bool {
    let ProceduralSurfaceDefinition::Blend(payload) = definition else {
        return false;
    };
    payload.native().is_none()
        && payload.supports().iter().flatten().any(|support| {
            index
                .surfaces(support.surface.as_str(), StandardIndex)
                .and_then(|surface| surface.geometry.solved())
                .is_some_and(|solved| matches!(solved, SolvedSurfaceGeometry::Nurbs(_)))
        })
}

fn has_closed_rail(index: &ModelIndex<'_>, faces: &[&Face]) -> bool {
    faces
        .iter()
        .flat_map(|face| face.loops.stated())
        .filter_map(|loop_id| index.loops(loop_id.as_str(), StandardIndex))
        .flat_map(crate::topology::Loop::coedges)
        .filter_map(|coedge| index.coedges(coedge.as_str(), StandardIndex))
        .filter_map(|coedge| index.edges(coedge.edge.as_str(), StandardIndex))
        .any(|edge| edge.ends.as_ref().is_none_or(|ends| ends.start == ends.end))
}

/// The domain of a blend from sample points along the edges of its faces.
fn spine_blend_face_domain(
    index: &ModelIndex<'_>,
    edges: &CurveEdges<'_>,
    faces: &[&Face],
    definition: &ProceduralSurfaceDefinition,
    evaluation: &FitEvaluation<'_>,
) -> Option<[[f64; 2]; 2]> {
    let ProceduralSurfaceDefinition::Blend(payload) = definition else {
        return None;
    };
    if payload.native().is_some() {
        return None;
    }
    let mut points = Vec::new();
    let mut whole_spine = false;
    for face in faces {
        for loop_id in face.loops.boundary()? {
            let loop_ = index.loops(loop_id.as_str(), StandardIndex)?;
            for coedge_id in loop_.coedges() {
                let coedge = index.coedges(coedge_id.as_str(), StandardIndex)?;
                let edge = index.edges(coedge.edge.as_str(), StandardIndex)?;
                whole_spine |= edge.ends.as_ref().is_none_or(|ends| ends.start == ends.end);
                for vertex in edge.vertices() {
                    let vertex = index.vertices(vertex.as_str(), StandardIndex)?;
                    points.push(
                        index
                            .points(vertex.point.as_str(), StandardIndex)?
                            .position()
                            .get(),
                    );
                }
                let Some((curve, range)) = edge.curve().and_then(|curve| {
                    let range = edge
                        .param_range()
                        .map(crate::units::FiniteVector::get)
                        .or_else(|| curve_domain(index, edges, curve))?;
                    Some((curve, range))
                }) else {
                    continue;
                };
                for step in 0..=EDGE_DOMAIN_SAMPLES {
                    let fraction = real(step) / real(EDGE_DOMAIN_SAMPLES);
                    let point = keep_refusal(
                        &evaluation.refusal,
                        evaluation
                            .admission()
                            .within_work_slice(&evaluation.work, |admission| {
                                model_curve_point_by_id(
                                    admission,
                                    index,
                                    curve,
                                    parameter(range, fraction),
                                )
                            }),
                    )?;
                    points.push(point.get());
                }
            }
        }
    }
    keep_refusal(
        &evaluation.refusal,
        evaluation
            .admission()
            .within_work_slice(&evaluation.work, |admission| {
                spine_rolling_ball_domain(admission, index, payload, &points, whole_spine)
            }),
    )?
}

/// The parameter domain of a rail curve: its stated range, its solved
/// B-spline domain, or the hull of its edge ranges.
fn curve_domain(
    index: &ModelIndex<'_>,
    edges: &CurveEdges<'_>,
    curve: &CurveId,
) -> Option<[f64; 2]> {
    let carrier = index.curves(curve.as_str(), StandardIndex)?;
    if let Some(range) = carrier.parameter_range {
        return Some(range.endpoints());
    }
    if let Some(SolvedCurveGeometry::Nurbs(nurbs)) = carrier.geometry.solved() {
        return nurbs_curve_parameter_domain(nurbs)
            .map(crate::topology::IncreasingParameterInterval::endpoints);
    }
    if let Some(ProceduralCurveDefinition::SurfaceCurve {
        family: crate::geometry::surface_curves::SurfaceCurveFamily::Parametric { context, .. },
        ..
    }) = index
        .procedural_curves_for_curve(curve.as_str(), StandardIndex)
        .and_then(|curves| curves.first())
        .map(|curve| curve.definition())
    {
        return Some(context.parameter_range().endpoints());
    }
    if let Some(definition) = index
        .procedural_curves_for_curve(curve.as_str(), StandardIndex)
        .and_then(|curves| curves.first())
        .map(|curve| curve.definition())
    {
        match definition {
            ProceduralCurveDefinition::Projection(payload) => {
                return Some(payload.context().parameter_range().endpoints());
            }
            ProceduralCurveDefinition::Offset(payload) => {
                use crate::geometry::curve_offsets::CurveOffsetRange;
                if let Some(CurveOffsetRange::Uniform { parameter_range }) = payload.range() {
                    return Some(parameter_range.endpoints());
                }
            }
            _ => {}
        }
    }
    edges
        .get(curve)
        .iter()
        .filter_map(|edge| edge.param_range().map(crate::units::FiniteVector::get))
        .reduce(|a, b| [a[0].min(b[0]), a[1].max(b[1])])
}

fn exact_projection_or_offset(
    index: &ModelIndex<'_>,
    definition: &ProceduralCurveDefinition,
    range: [f64; 2],
) -> Option<SolvedCurveGeometry> {
    use crate::eval::projected_curve::{offset, project};
    use crate::geometry::analytic::{CircleCurve, LineCurve};
    use crate::geometry::curve_offsets::{CurveOffsetRange, OffsetSide};
    match definition {
        ProceduralCurveDefinition::Projection(payload) => {
            let mut supports = payload
                .context()
                .sides()
                .iter()
                .filter_map(|side| side.surface.as_ref());
            let support = supports.next()?;
            if supports.next().is_some() {
                return None;
            }
            let surface = index
                .surfaces(support.as_str(), StandardIndex)?
                .geometry
                .solved()?;
            let SolvedSurfaceGeometry::Plane(_) = surface else {
                return None;
            };
            let source = index
                .curves(payload.source().as_str(), StandardIndex)?
                .geometry
                .solved()?;
            match source {
                SolvedCurveGeometry::Nurbs(nurbs) => {
                    let mut result = nurbs.clone();
                    result
                        .try_map_control_points(|_, point| project(surface, point.get()).ok_or(()))
                        .ok()?;
                    Some(SolvedCurveGeometry::Nurbs(result))
                }
                SolvedCurveGeometry::Circle(circle) => certified::conic(
                    surface,
                    circle.center().get(),
                    circle.frame(),
                    circle.radius().get(),
                    circle.radius().get(),
                ),
                SolvedCurveGeometry::Ellipse(ellipse) => certified::conic(
                    surface,
                    ellipse.center().get(),
                    ellipse.frame(),
                    ellipse.major_radius().get(),
                    ellipse.minor_radius().get(),
                ),
                SolvedCurveGeometry::Line(line) => {
                    let origin = project(surface, line.origin().get())?;
                    let end = project(
                        surface,
                        line.origin()
                            .get()
                            .translated(*line.direction().as_raw(), 1.0),
                    )?;
                    if let Ok(line) =
                        LineCurve::try_new(origin.get(), end.get().vector_from(origin.get()))
                    {
                        return Some(SolvedCurveGeometry::Line(line));
                    }
                    let points = range.map(|t| {
                        project(
                            surface,
                            line.origin()
                                .get()
                                .translated(*line.direction().as_raw(), t),
                        )
                        .map(crate::units::FinitePoint3::get)
                    });
                    let [Some(first), Some(last)] = points else {
                        return None;
                    };
                    Some(SolvedCurveGeometry::Nurbs(
                        NurbsCurve::new(
                            1,
                            vec![range[0], range[0], range[1], range[1]],
                            NurbsPoles3::Polynomial {
                                points: vec![first, last],
                            },
                            false,
                        )
                        .ok()?,
                    ))
                }
                _ => None,
            }
        }
        ProceduralCurveDefinition::Offset(payload) => {
            if matches!(payload.range(), Some(CurveOffsetRange::Variable { .. })) {
                return None;
            }
            let OffsetSide::PlaneNormal { normal } = payload.side() else {
                return None;
            };
            let source = index
                .curves(payload.source().as_str(), StandardIndex)?
                .geometry
                .solved()?;
            match source {
                SolvedCurveGeometry::Line(line) => {
                    let origin = offset(
                        line.origin().get(),
                        *line.direction().as_raw(),
                        normal.get(),
                        payload.distance().get(),
                    )?;
                    Some(SolvedCurveGeometry::Line(LineCurve::new(
                        origin,
                        line.direction(),
                    )))
                }
                SolvedCurveGeometry::Circle(circle) => {
                    let polarity = normal.get().dot(*circle.frame().axis().as_raw());
                    if polarity.abs() != 1.0 {
                        return None;
                    }
                    let radius = circle.radius().get() - polarity * payload.distance().get();
                    Some(SolvedCurveGeometry::Circle(
                        CircleCurve::try_new(
                            circle.center().get(),
                            *circle.frame().axis().as_raw(),
                            *circle.frame().reference().as_raw(),
                            radius,
                        )
                        .ok()?,
                    ))
                }
                _ => None,
            }
        }
        _ => None,
    }
}

mod certified;
mod linear_sweep;

use linear_sweep::LinearSweep;

struct Grid {
    rows: Vec<Vec<Point3>>,
    knots: [Vec<f64>; 2],
}

/// A grid count as a real; counts stay far below 2^53.
fn real(count: usize) -> f64 {
    f64_from_index(count).unwrap_or(f64::NAN)
}

fn parameter(range: [f64; 2], fraction: f64) -> f64 {
    range[0] * (1.0 - fraction) + range[1] * fraction
}

/// One patch of a sampled axis: the interval from `index / count` to `(index + 1) / count` of
/// its span. A patch that refines splits into two patches of twice the count, so a parameter
/// is the same fraction of its span, and has the same bits, however the axis reached it.
#[derive(Clone, Copy)]
struct Patch {
    range: [f64; 2],
    index: usize,
    count: usize,
}

impl Patch {
    /// The axis parameter at `fraction` of the patch.
    fn parameter(self, fraction: f64) -> f64 {
        parameter(self.range, (real(self.index) + fraction) / real(self.count))
    }

    /// The parameter `step` thirds into the patch.
    fn third(self, step: usize) -> f64 {
        parameter(
            self.range,
            real(3 * self.index + step) / real(3 * self.count),
        )
    }

    /// The two halves of the patch.
    fn halves(self) -> [Self; 2] {
        [0, 1].map(|half| Self {
            range: self.range,
            index: 2 * self.index + half,
            count: 2 * self.count,
        })
    }
}

/// One sampled parameter axis: patches over the spans between carrier breaks, in parameter
/// order. Each patch refines on its own, so a fit spends samples only where its probes miss.
struct Axis {
    patches: Vec<Patch>,
}

impl Axis {
    /// The spans of `range` between `breaks`, which lie strictly inside it in
    /// increasing order, sharing `seed` patches. An axis with as many breaks
    /// as the patch limit has one span.
    fn new(range: [f64; 2], breaks: &[f64], seed: usize) -> Option<Self> {
        if !range[0].is_finite() || !range[1].is_finite() || range[0] >= range[1] {
            return None;
        }
        let breaks: &[f64] = if breaks.len() < MAX_PATCHES {
            breaks
        } else {
            &[]
        };
        let count = (seed / (breaks.len() + 1)).max(1);
        let ends: Vec<f64> = std::iter::once(range[0])
            .chain(breaks.iter().copied())
            .chain(std::iter::once(range[1]))
            .collect();
        Some(Self {
            patches: ends
                .windows(2)
                .flat_map(|pair| {
                    (0..count).map(move |index| Patch {
                        range: [pair[0], pair[1]],
                        index,
                        count,
                    })
                })
                .collect(),
        })
    }

    fn patch_count(&self) -> usize {
        self.patches.len()
    }

    /// Whether a patch is finer than the patch limit allows a whole span to be.
    fn too_fine(&self) -> bool {
        self.patches.iter().any(|patch| patch.count > MAX_PATCHES)
    }

    /// The parameters at thirds of each patch and at the end of the axis.
    fn samples(&self) -> Vec<f64> {
        let mut samples: Vec<f64> = self
            .patches
            .iter()
            .flat_map(|&patch| (0..3).map(move |step| patch.third(step)))
            .collect();
        samples.extend(self.patches.last().map(|patch| patch.third(3)));
        samples
    }

    /// Clamped knots of the piecewise cubic Bézier chain over the axis.
    fn knots(&self) -> Vec<f64> {
        let mut knots: Vec<f64> = self
            .patches
            .first()
            .map(|patch| patch.range[0])
            .into_iter()
            .collect();
        for patch in &self.patches {
            knots.extend([patch.third(0); 3]);
        }
        if let Some(patch) = self.patches.last() {
            knots.extend([patch.third(3); 3]);
            knots.push(patch.range[1]);
        }
        knots
    }

    /// Split each patch in `grow`, by its position on the axis.
    fn refine(&mut self, grow: &HashSet<usize>) {
        self.patches = self
            .patches
            .iter()
            .enumerate()
            .flat_map(|(index, &patch)| {
                if grow.contains(&index) {
                    patch.halves().to_vec()
                } else {
                    vec![patch]
                }
            })
            .collect();
    }
}

fn blend(points: [Point3; 4], weights: [f64; 4]) -> Point3 {
    let lane = |coordinate: fn(Point3) -> f64| {
        points
            .into_iter()
            .zip(weights)
            .map(|(point, weight)| coordinate(point) * weight)
            .sum()
    };
    Point3::new(lane(|p| p.x), lane(|p| p.y), lane(|p| p.z))
}

/// Replace each run of samples at fractions 0, 1/3, 2/3 and 1 by the Bézier
/// poles of the cubic that interpolates them.
fn controls(points: &mut [Point3]) {
    let mut start = 0;
    while let Some(&[p0, p1, p2, p3]) = points.get(start..start + 4) {
        let p = [p0, p1, p2, p3];
        if let Some(slot) = points.get_mut(start + 1) {
            *slot = blend(p, [-5.0 / 6.0, 3.0, -1.5, 1.0 / 3.0]);
        }
        if let Some(slot) = points.get_mut(start + 2) {
            *slot = blend(p, [1.0 / 3.0, -1.5, 3.0, -5.0 / 6.0]);
        }
        start += 3;
    }
}

fn bezier(points: [Point3; 4], t: f64) -> Point3 {
    let s = 1.0 - t;
    blend(
        points,
        [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t],
    )
}

fn four(row: &[Point3], start: usize) -> Option<[Point3; 4]> {
    match *row.get(start..start + 4)? {
        [a, b, c, d] => Some([a, b, c, d]),
        _ => None,
    }
}

/// Point of the Bézier patch whose first pole is `(i, j)`.
fn patch(rows: &[Vec<Point3>], i: usize, j: usize, u: f64, v: f64, curve: bool) -> Option<Point3> {
    let mut columns = [Point3::new(0.0, 0.0, 0.0); 4];
    for (k, column) in columns.iter_mut().enumerate() {
        let row = rows.get(i + k)?;
        *column = if curve {
            *row.first()?
        } else {
            bezier(four(row, j)?, v)
        };
    }
    Some(bezier(columns, u))
}

/// Sample a cubic Bézier-chain carrier over `axes`, and split each patch
/// whose probes miss `tolerance`.
fn sample(
    mut axes: [Axis; 2],
    curve: bool,
    tolerance: f64,
    budget: &mut FitBudget,
    evaluate: &mut Evaluate<'_>,
) -> Option<Grid> {
    if !tolerance.is_finite() || tolerance <= 0.0 {
        return None;
    }
    // Points evaluated so far, by the bits of their parameters. Refinement halves patches, so
    // the grid of each pass holds the previous grid and the probes at patch midpoints, and an
    // axis that does not refine probes the same parameters again.
    let mut known: HashMap<(u64, u64), Point3> = HashMap::new();
    let poles_left = budget.poles;
    let (samples, ran_out) = (&mut budget.samples, &mut budget.samples_ran_out);
    let mut point = |known: &mut HashMap<(u64, u64), Point3>, u: f64, v: f64| {
        let key = (u.to_bits(), v.to_bits());
        if let Some(&point) = known.get(&key) {
            return Some(point);
        }
        let Some(left) = samples.checked_sub(1) else {
            *ran_out = true;
            return None;
        };
        *samples = left;
        let point = evaluate(u, v)?;
        known.insert(key, point);
        Some(point)
    };
    loop {
        let patches = axes.each_ref().map(Axis::patch_count);
        if patches.iter().any(|&count| count > MAX_PATCHES) || axes.iter().any(Axis::too_fine) {
            return None;
        }
        let width = 3 * patches[0] + 1;
        let height = if curve { 1 } else { 3 * patches[1] + 1 };
        let Some(count) = width.checked_mul(height) else {
            budget.largest_grid = usize::MAX;
            return None;
        };
        budget.largest_grid = budget.largest_grid.max(count);
        if count > poles_left {
            return None;
        }
        let v_samples = axes[1].samples();
        let mut rows = Vec::with_capacity(width);
        for u in axes[0].samples() {
            let mut row = Vec::with_capacity(height);
            for &v in v_samples.iter().take(height) {
                row.push(point(&mut known, u, v)?);
            }
            if !curve {
                controls(&mut row);
            }
            rows.push(row);
        }
        for column_index in 0..height {
            let mut column: Vec<_> = rows
                .iter()
                .filter_map(|row| row.get(column_index).copied())
                .collect();
            controls(&mut column);
            for (row, pole) in rows.iter_mut().zip(column) {
                if let Some(slot) = row.get_mut(column_index) {
                    *slot = pole;
                }
            }
        }
        let v_probes: &[f64] = if curve { &PROBES[..1] } else { &PROBES };
        let v_patches = if curve {
            axes[1].patches.get(..1)?
        } else {
            axes[1].patches.as_slice()
        };
        let mut grow: [HashSet<usize>; 2] = Default::default();
        let mut interior: [HashSet<usize>; 2] = Default::default();
        for (u_index, u_patch) in axes[0].patches.iter().copied().enumerate() {
            for (v_index, &v_patch) in v_patches.iter().enumerate() {
                for along_u in PROBES {
                    for &along_v in v_probes {
                        let exact = point(
                            &mut known,
                            u_patch.parameter(along_u),
                            v_patch.parameter(along_v),
                        )?;
                        let fit = patch(&rows, 3 * u_index, 3 * v_index, along_u, along_v, curve)?;
                        let residual = fit.distance(exact);
                        if residual.is_finite() && residual <= tolerance {
                            continue;
                        }
                        let on_v_knot = curve || along_v == 0.0 || along_v == 1.0;
                        let on_u_knot = along_u == 0.0 || along_u == 1.0;
                        if on_v_knot {
                            grow[0].insert(u_index);
                        }
                        if on_u_knot {
                            grow[1].insert(v_index);
                        }
                        if !on_v_knot && !on_u_knot {
                            interior[0].insert(u_index);
                            interior[1].insert(v_index);
                        }
                    }
                }
            }
        }
        if grow.iter().all(HashSet::is_empty) {
            if interior.iter().all(HashSet::is_empty) {
                return Some(Grid {
                    rows,
                    knots: axes.each_ref().map(Axis::knots),
                });
            }
            let [u_interior, v_interior] = interior;
            grow = [u_interior, if curve { HashSet::new() } else { v_interior }];
        }
        for (axis, grow) in axes.iter_mut().zip(&grow) {
            axis.refine(grow);
        }
        // Keep only the points the next pass can ask for again, on its grid and its probes,
        // so the memo stays the size of one pass.
        let [next_u, next_v] = axes.each_ref().map(|axis| {
            let probes = axis
                .patches
                .iter()
                .flat_map(|patch| PROBES.map(|along| patch.parameter(along)));
            axis.samples()
                .into_iter()
                .chain(probes)
                .map(f64::to_bits)
                .collect::<HashSet<_>>()
        });
        known.retain(|(u, v), _| next_u.contains(u) && next_v.contains(v));
    }
}

#[cfg(test)]
mod tests;
