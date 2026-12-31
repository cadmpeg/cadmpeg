// SPDX-License-Identifier: Apache-2.0
//! Parameter-preserving sampled carriers for finite procedural domains.

use crate::eval::end_order::EndMisses;
use crate::eval::nurbs_projection::SupportFeet;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use crate::eval::admission::EvaluationAdmission;
use crate::eval::decode::pcurve_uv;
use crate::eval::{
    exact_blend_cap_point, exact_blend_rail_point, exact_intersection_point, finite_or_refusal,
    model_curve_point_by_id, model_surface_point_by_id, procedural_surface_breaks,
    spine_rolling_ball::exact_intersection_point_within, spine_rolling_ball_domain,
    EvaluationFailure, SmoothChart,
};
use crate::geometry::nurbs::nurbs_curve_parameter_domain;
use crate::geometry::nurbs::{
    bezier::cubic_through, NurbsCurve, NurbsPoleGrid, NurbsPoles3, NurbsSurface, NurbsSurfaceAxis,
};
use crate::geometry::pcurve::PcurveGeometry;
use crate::geometry::procedural_curves::ProceduralCurveDefinition;
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use crate::identity_hash::FastBuildHasher;
use crate::ids::{CurveId, SurfaceId};
use crate::index::{ModelIndex, StandardIndex};
use crate::math::{Point2, Point3};
use crate::topology::{Edge, Face};
use crate::CadIr;
use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, Forked, ResourceLimit, WorkBudget};

// resource-cap: MAX_PATCHES = N
const MAX_PATCHES: usize = 1024;
// resource-cap: MAX_POLES = N
const MAX_POLES: usize = 1 << 20;
// resource-cap: MAX_SAMPLES = N
const MAX_SAMPLES: usize = 1 << 23;
// resource-cap: MAX_EVALUATION_WORK = N
const MAX_EVALUATION_WORK: usize = 1 << 31;
// resource-cap: MAX_EXACT_CURVE_WORK = N
const MAX_EXACT_CURVE_WORK: usize = 1 << 26;
// resource-cap: MAX_STRICT_CURVE_WORK = N
const MAX_STRICT_CURVE_WORK: usize = 1 << 26;
pub(crate) const TOLERANCE_FRACTION: f64 = 0.25;
const DOMAIN_SLACK_RELATIVE: f64 = 1.0e-9;
const PROBES: [f64; 5] = [0.0, 0.125, 0.5, 0.875, 1.0];
const SEED_PATCHES: usize = 4;
const FREE_FORM_BLEND_RESIDUAL: f64 = 1.0e-3;
const ANALYTIC_BLEND_RESIDUAL: f64 = 1.0e-4;
const EDGE_DOMAIN_SAMPLES: usize = 16;
const CURVE_PROJECT_STEP_FRACTION: f64 = 1.0e-12;

type Evaluate<'f> = dyn FnMut(f64, f64) -> Option<Point3> + 'f;

struct FitEvaluation<'c> {
    context: &'c DecodeContext<'c>,
    work: WorkBudget,
    exact_curve_work: WorkBudget,
    strict_curve_work: WorkBudget,
    refusal: Cell<Option<ResourceLimit>>,
    ahead: Option<Drawn<'c>>,
}

struct Drawn<'p> {
    pools: &'p AheadPools,
    item: usize,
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

    fn counters(&self) -> [&WorkBudget; 3] {
        [&self.work, &self.exact_curve_work, &self.strict_curve_work]
    }

    fn strict_curve_work(&self) -> &WorkBudget {
        if let Some(drawn) = &self.ahead {
            drawn.used_strict.set(true);
        }
        &self.strict_curve_work
    }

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
            if exhausted_here.get() {
                continue;
            }
            let spent = counter.consumed();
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

#[derive(Clone, Copy, Debug)]
struct FitBudget {
    samples: usize,
    poles: usize,
    largest_grid: usize,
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

    fn take_sample(&mut self) -> Option<()> {
        let Some(left) = self.samples.checked_sub(1) else {
            self.samples_ran_out = true;
            return None;
        };
        self.samples = left;
        Some(())
    }
}

#[derive(Debug)]
struct SurfaceFit {
    surface: NurbsSurface,
    free_form_blend: bool,
    analytic_blend: bool,
    failed_trim_faces: Vec<String>,
}

#[derive(Debug)]
struct AheadFit<T> {
    fit: T,
    work: [usize; 3],
    strict_exhausted: bool,
    assumed_strict_exhausted: bool,
    used_strict: bool,
    samples: usize,
    poles: usize,
    largest_grid: usize,
}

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

struct AheadPools {
    work: [PrefixSums; 3],
    samples: PrefixSums,
    poles: PrefixSums,
    start_work: [usize; 3],
    strict_initially_exhausted: bool,
    start: FitBudget,
}

struct PrefixSums(Vec<AtomicUsize>);

impl PrefixSums {
    fn new(items: usize) -> Self {
        Self((0..items).map(|_| AtomicUsize::new(0)).collect())
    }

    fn update(&self, item: usize, work: usize, apply: impl Fn(&AtomicUsize, usize)) {
        if work == 0 {
            return;
        }
        let mut node = item + 1;
        while let Some(counter) = self.0.get(node - 1) {
            apply(counter, work);
            node += lowest_bit(node);
        }
    }

    fn add(&self, item: usize, work: usize) {
        self.update(item, work, |counter, work| {
            counter.fetch_add(work, Ordering::Relaxed);
        });
    }

    fn sub(&self, item: usize, work: usize) {
        self.update(item, work, |counter, work| {
            counter.fetch_sub(work, Ordering::Relaxed);
        });
    }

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
    failed_trim_faces: HashMap<String, Vec<String>>,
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
            failed_trim_faces: HashMap::new(),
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
        if !fit.failed_trim_faces.is_empty() {
            self.failed_trim_faces
                .insert(surface.to_owned(), fit.failed_trim_faces);
        }
        self.free_form_blends += usize::from(fit.free_form_blend);
        self.analytic_blends += usize::from(fit.analytic_blend);
        Some(SolvedSurfaceGeometry::Nurbs(fit.surface))
    }

    /// Whether `face` failed trim validation on the fitted carrier of `surface`.
    pub fn face_trim_failed(&self, surface: &str, face: &str) -> bool {
        self.failed_trim_faces
            .get(surface)
            .is_some_and(|faces| faces.iter().any(|id| id == face))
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
        self.fit_requests_ahead_with_workers(
            surfaces.iter().copied().map(AheadRequest::Surface),
            cadmpeg_core::parallelism::parallelism(),
        );
    }

    /// Fits the exact intersections `exact` and the sampled carriers `sampled`, each in the
    /// order it is expected to be asked for, on forks of the export's context and on worker
    /// threads, so that [`Self::exact_intersection`] and [`Self::curve`] can take each fit
    /// instead of running it. A fit is taken only as [`Self::fit_ahead`] states.
    pub fn fit_curves_ahead(&mut self, exact: &[&str], sampled: &[&str]) {
        self.fit_requests_ahead_with_workers(
            exact
                .iter()
                .copied()
                .map(AheadRequest::ExactIntersection)
                .chain(sampled.iter().copied().map(AheadRequest::Sampled)),
            cadmpeg_core::parallelism::parallelism(),
        );
    }

    /// Fits `requests`, in the order they are expected to be asked for, on up to `workers`
    /// worker threads without wave barriers, sharing [`AheadPools`] prefix budgets.
    pub fn fit_requests_ahead_with_workers<'req>(
        &mut self,
        requests: impl IntoIterator<Item = AheadRequest<'req>>,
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
        let filtered: Vec<AheadRequest<'req>> = requests
            .into_iter()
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
}

fn fits_budget<T>(
    ahead: &AheadFit<T>,
    rem_work: &[Option<usize>; 3],
    rem_samples: usize,
    rem_poles: usize,
) -> bool {
    let strict_matches = if ahead.assumed_strict_exhausted {
        rem_work[2].is_none()
    } else if ahead.used_strict || ahead.strict_exhausted || ahead.work[2] > 0 {
        rem_work[2].is_some()
    } else {
        true
    };
    strict_matches
        && rem_work
            .iter()
            .zip(ahead.work)
            .all(|(rem, work)| work == 0 || rem.is_some_and(|remaining| work <= remaining))
        && ahead.samples <= rem_samples
        && ahead.largest_grid <= rem_poles
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CurveSlot {
    Exact,
    Sampled,
}

enum AheadLookup<'a, T> {
    Cached(Option<&'a T>),
    Ahead(Option<&'a T>),
    Miss,
}

fn lookup_ahead<'a, F, T>(
    cached: Option<&'a HashMap<String, Option<T>>>,
    ahead: &'a HashMap<String, Forked<Option<AheadFit<Option<F>>>>>,
    key: &str,
    extract: fn(&F) -> &T,
) -> AheadLookup<'a, T> {
    if let Some(cached) = cached.and_then(|map| map.get(key)) {
        return AheadLookup::Cached(cached.as_ref());
    }
    match ahead.get(key).and_then(|forked| forked.value.as_ref()) {
        Some(ahead) => AheadLookup::Ahead(ahead.fit.as_ref().map(extract)),
        None => AheadLookup::Miss,
    }
}

impl Approximator<'_> {
    fn take<T>(&mut self, forked: Forked<Option<AheadFit<T>>>) -> Option<AheadFit<T>> {
        let ahead = forked.value.as_ref()?;
        let counters = self.evaluation.counters();
        let rem_work = counters.map(|counter| (!counter.exhausted()).then(|| counter.remaining()));
        if !fits_budget(ahead, &rem_work, self.budget.samples, self.budget.poles)
            || !self.evaluation.context.commit_fork(&forked)
        {
            return None;
        }
        let ahead = forked.value?;
        for (counter, work) in self.evaluation.counters().into_iter().zip(ahead.work) {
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

    fn resolve_curve(&mut self, curve: &str, slot: CurveSlot) -> Option<SolvedCurveGeometry> {
        let cached = match slot {
            CurveSlot::Exact => self.exact_intersections.get(curve),
            CurveSlot::Sampled => self.curves.get(curve),
        };
        if let Some(fitted) = cached {
            return fitted.clone();
        }
        let ahead = match slot {
            CurveSlot::Exact => self.exact_ahead.remove(curve),
            CurveSlot::Sampled => self.sampled_ahead.remove(curve),
        };
        let fit = match ahead.and_then(|ahead| self.take(ahead)) {
            Some(ahead) => ahead.fit,
            None => {
                let ir = self.ir;
                let index = &*self
                    .index
                    .get_or_insert_with(|| ModelIndex::new_model_only(ir));
                match slot {
                    CurveSlot::Exact => fit_exact_intersection(
                        ir,
                        index,
                        &self.edges,
                        &self.evaluation,
                        &mut self.budget,
                        curve,
                    ),
                    CurveSlot::Sampled => sample_curve(
                        ir,
                        index,
                        &self.edges,
                        &self.evaluation,
                        &mut self.budget,
                        curve,
                    )
                    .map(|curve| CurveFit {
                        curve,
                        relaxed: false,
                    }),
                }
            }
        };
        let fitted = fit.map(|fit| {
            if slot == CurveSlot::Exact {
                self.free_form_curves += usize::from(fit.relaxed);
            }
            fit.curve
        });
        match slot {
            CurveSlot::Exact => self
                .exact_intersections
                .insert(curve.to_owned(), fitted.clone()),
            CurveSlot::Sampled => self.curves.insert(curve.to_owned(), fitted.clone()),
        };
        fitted
    }
}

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
        point.map(crate::scalar::FinitePoint3::get)
    };
    let owner_faces = faces.get(owner);
    let trimmed_faces: Vec<&Face> = owner_faces
        .iter()
        .copied()
        .filter(|face| face_has_trim(index, face))
        .collect();
    let mut failed_trim_faces = Vec::new();
    for face in &trimmed_faces {
        if !trims_meet_vertices(
            ir,
            index,
            &[*face],
            ranges,
            tolerance,
            evaluation,
            &mut evaluate,
        ) {
            failed_trim_faces.push(face.id.as_str().to_owned());
        }
    }
    if !trimmed_faces.is_empty() && failed_trim_faces.len() == trimmed_faces.len() {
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
            failed_trim_faces,
        });
    }
    if let Some(surface) = exact_ruled(index, procedural.definition(), ranges) {
        budget.poles = (budget.poles).checked_sub(surface.u_count() * surface.v_count())?;
        return Some(SurfaceFit {
            surface,
            free_form_blend,
            analytic_blend,
            failed_trim_faces,
        });
    }
    let Grid {
        rows,
        knots: [u_knots, v_knots],
        ..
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
        failed_trim_faces,
    })
}

impl Approximator<'_> {
    /// A B-spline carrier on the exact intersection of two solved surfaces, for
    /// an intersection curve whose stored carrier is a coarse degree-one chart. It
    /// keeps the chart's parameters, so edge ranges and pcurves stay valid. Where
    /// the whole chart has no exact curve, for example because it runs past the
    /// border of a surface, the curve covers the stretch that the edges use. Where
    /// that has none either, it can pass a border by as much as the chart states
    /// for its own distance from the surfaces.
    pub fn exact_intersection(&mut self, curve: &str) -> Option<SolvedCurveGeometry> {
        self.resolve_curve(curve, CurveSlot::Exact)
    }

    /// A degree-one intersection chart with its ends on the vertices of its edges,
    /// for a curve with no exact carrier.
    pub fn chart_on_edge_vertices(&mut self, curve: &str) -> Option<SolvedCurveGeometry> {
        let ir = self.ir;
        self.index
            .get_or_insert_with(|| ModelIndex::new_model_only(ir));
        self.ahead_view().chart_on_edge_vertices_ro(curve)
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
        self.resolve_curve(curve, CurveSlot::Sampled)
    }
}

/// Read-only `Sync` view of precomputed [`Approximator`] fits for parallel emission.
#[derive(Clone, Copy)]
pub struct ApproximatorView<'view, 'ir> {
    index: Option<&'view ModelIndex<'ir>>,
    edges: &'view CurveEdges<'ir>,
    surface_work_spent: bool,
    failed_surfaces: &'view HashSet<String>,
    failed_trim_faces: &'view HashMap<String, Vec<String>>,
    ahead: &'view HashMap<String, Forked<Option<AheadFit<Option<SurfaceFit>>>>>,
    exact_ahead: &'view HashMap<String, Forked<Option<AheadFit<Option<CurveFit>>>>>,
    sampled_ahead: &'view HashMap<String, Forked<Option<AheadFit<Option<CurveFit>>>>>,
    exact_intersections: &'view HashMap<String, Option<SolvedCurveGeometry>>,
    curves: &'view HashMap<String, Option<SolvedCurveGeometry>>,
}

impl<'view> ApproximatorView<'view, '_> {
    /// Read-only check for whether `face` failed trim validation on `surface`.
    pub fn face_trim_failed(&self, surface: &str, face: &str) -> bool {
        if let Some(faces) = self.failed_trim_faces.get(surface) {
            return faces.iter().any(|id| id == face);
        }
        self.ahead
            .get(surface)
            .and_then(|fork| fork.value.as_ref())
            .and_then(|ahead| ahead.fit.as_ref())
            .is_some_and(|fit| fit.failed_trim_faces.iter().any(|id| id == face))
    }

    /// Read-only check for a precomputed surface approximation.
    pub fn peek_surface(&self, surface: &str) -> SurfacePeek<'view> {
        if self.surface_work_spent || self.failed_surfaces.contains(surface) {
            return SurfacePeek::Failed;
        }
        match lookup_ahead(None, self.ahead, surface, |fit| &fit.surface) {
            AheadLookup::Ahead(surface) => SurfacePeek::Ahead(surface),
            AheadLookup::Cached(_) | AheadLookup::Miss => SurfacePeek::Miss,
        }
    }

    /// Read-only check for a precomputed exact intersection curve.
    pub fn peek_exact_intersection(&self, curve: &str) -> ExactCurvePeek<'view> {
        match lookup_ahead(
            Some(self.exact_intersections),
            self.exact_ahead,
            curve,
            |fit| &fit.curve,
        ) {
            AheadLookup::Cached(cached) => ExactCurvePeek::Cached(cached),
            AheadLookup::Ahead(curve) => ExactCurvePeek::Ahead(curve),
            AheadLookup::Miss => {
                let Some(index) = self.index else {
                    return ExactCurvePeek::Miss;
                };
                if exact_intersection_chart(index, curve).is_none() {
                    ExactCurvePeek::NotApplicable
                } else {
                    ExactCurvePeek::Miss
                }
            }
        }
    }

    /// Read-only check for a precomputed sampled procedural curve.
    pub fn peek_sampled_curve(&self, curve: &str) -> SampledCurvePeek<'view> {
        match lookup_ahead(Some(self.curves), self.sampled_ahead, curve, |fit| {
            &fit.curve
        }) {
            AheadLookup::Cached(cached) => SampledCurvePeek::Cached(cached),
            AheadLookup::Ahead(curve) => SampledCurvePeek::Ahead(curve),
            AheadLookup::Miss => SampledCurvePeek::Miss,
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
            failed_trim_faces: &self.failed_trim_faces,
            ahead: &self.ahead,
            exact_ahead: &self.exact_ahead,
            sampled_ahead: &self.sampled_ahead,
            exact_intersections: &self.exact_intersections,
            curves: &self.curves,
        }
    }

    /// Read-only check for whether `face` failed trim validation on `surface`.
    pub fn face_trim_failed(&self, surface: &str, face: &str) -> bool {
        if let Some(faces) = self.failed_trim_faces.get(surface) {
            return faces.iter().any(|id| id == face);
        }
        self.ahead
            .get(surface)
            .and_then(|fork| fork.value.as_ref())
            .and_then(|ahead| ahead.fit.as_ref())
            .is_some_and(|fit| fit.failed_trim_faces.iter().any(|id| id == face))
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
            if !fits_budget(ahead, rem_work, *rem_samples, *rem_poles) {
                return BatchCommitOutcome::ApproximatorMismatch;
            }
            for (rem_slot, work) in rem_work.iter_mut().zip(ahead.work) {
                if work > 0 {
                    *rem_slot = rem_slot.map(|rem| rem - work);
                }
            }
            if ahead.strict_exhausted {
                rem_work[2] = None;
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
            let slot = match kind {
                AheadKind::ExactIntersection => CurveSlot::Exact,
                AheadKind::SampledCurve => CurveSlot::Sampled,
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
                    continue;
                }
            };
            let ahead = match slot {
                CurveSlot::Exact => self.exact_ahead.remove(key),
                CurveSlot::Sampled => self.sampled_ahead.remove(key),
            };
            let Some(ahead) = ahead.and_then(|forked| self.take(forked)) else {
                debug_assert!(false, "verified ahead curve must commit");
                return BatchCommitOutcome::ApproximatorMismatch;
            };
            let fitted = ahead.fit.map(|fit| {
                if slot == CurveSlot::Exact {
                    self.free_form_curves += usize::from(fit.relaxed);
                }
                fit.curve
            });
            match slot {
                CurveSlot::Exact => self.exact_intersections.insert(key.to_owned(), fitted),
                CurveSlot::Sampled => self.curves.insert(key.to_owned(), fitted),
            };
        }
        let committed = self.evaluation.context.commit_fork(chunk_fork);
        debug_assert!(committed, "verified chunk fork must commit");
        BatchCommitOutcome::Committed
    }
}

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
        .map(crate::scalar::IncreasingParameterInterval::endpoints)?;
    let stretch = stretch_of_edges(edges.get(owner), range);
    let stated = cache
        .filter(|_| matches!(carrier, ExactCarrier::Intersection(_)))
        .map(|cache| (stretch.unwrap_or(range), Some(cache.fit_tolerance().get())));
    let passes = std::iter::once((range, None))
        .chain(stretch.map(|stretch| (stretch, None)))
        .chain(stated);
    let seeds = &SmoothChart::of(chart)?;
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
    Arc::<SupportFeet>::default().scope(|| {
        crate::eval::with_section_memo(|| {
            for (range, reach) in passes {
                for (attempt, &(tolerance, work)) in attempts.iter().enumerate() {
                    let mut evaluate = |u: f64| {
                        let point = keep_refusal(
                            &evaluation.refusal,
                            evaluation.admission().within_work_slice(
                                work,
                                |admission| match carrier {
                                    ExactCarrier::Intersection(supports) => match reach {
                                        Some(reach) => exact_intersection_point_within(
                                            admission, supports, seeds, u, reach,
                                        ),
                                        None => {
                                            exact_intersection_point(admission, supports, seeds, u)
                                        }
                                    },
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
                                },
                            ),
                        );
                        evaluation.settle(1);
                        point.map(crate::scalar::FinitePoint3::get)
                    };
                    let axis = Axis::new(range, &[], SEED_PATCHES)?;
                    if let Some((curve, _)) = fit_curve(axis, tolerance, budget, &mut evaluate) {
                        return Some(CurveFit {
                            curve: SolvedCurveGeometry::Nurbs(curve),
                            relaxed: free_form && attempt > 0,
                        });
                    }
                    if evaluation.ahead.as_ref().is_some_and(|drawn| {
                        drawn.strict_interrupted.get() || drawn.hard_interrupted.get()
                    }) {
                        return None;
                    }
                }
            }
            None
        })
    })
}

/// The part of `range` that the edges on a curve use, where it is shorter.
fn stretch_of_edges(edges: &[&Edge], range: [f64; 2]) -> Option<[f64; 2]> {
    let slack = DOMAIN_SLACK_RELATIVE * (range[1] - range[0]).abs().max(1.0);
    let mut stretch = [f64::INFINITY, f64::NEG_INFINITY];
    for edge in edges {
        let [start, end] = edge.param_range()?.get();
        stretch = [
            stretch[0].min(start.min(end)),
            stretch[1].max(start.max(end)),
        ];
    }
    let inside = stretch[0] >= range[0] - slack && stretch[1] <= range[1] + slack;
    let stretch = [stretch[0].max(range[0]), stretch[1].min(range[1])];
    let shorter = stretch[0] > range[0] || stretch[1] < range[1];
    (inside && shorter && stretch[0] < stretch[1]).then_some(stretch)
}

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
        .filter_map(|edge| edge.param_range().map(crate::scalar::FiniteVector::get))
        .all(|[start, end]| {
            start.min(end) >= range[0] - slack && start.max(end) <= range[1] + slack
        });
    if !edges_inside {
        return None;
    }
    if let Some(exact) = exact_projection_or_offset(index, procedural.definition(), range) {
        return Some(exact);
    }
    if let ProceduralCurveDefinition::Projection(payload) = procedural.definition() {
        return certified::fit(index, payload, range, tolerance, evaluation, budget, owner);
    }
    if let Some(exact) = spline_through_plane(index, procedural.definition(), range)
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
        point.map(crate::scalar::FinitePoint3::get)
    };
    let axis = match procedural.definition().plane_offset() {
        Some(offset) => {
            let source = index.curves(offset.source.as_str(), StandardIndex)?;
            let knots = source.geometry.solved().map(distinct_knots);
            Axis::over_spans(range, &knots.unwrap_or_default())?
        }
        None => Axis::new(
            range,
            &curve_corner_parameters(procedural.definition(), range),
            SEED_PATCHES,
        )?,
    };
    let (curve, _) = fit_curve(axis, tolerance, budget, &mut evaluate)?;
    Some(SolvedCurveGeometry::Nurbs(curve))
}

fn fit_curve(
    axis: Axis,
    tolerance: f64,
    budget: &mut FitBudget,
    evaluate: &mut dyn FnMut(f64) -> Option<Point3>,
) -> Option<(NurbsCurve, f64)> {
    let Grid {
        rows,
        knots: [knots, _],
        miss,
    } = sample(
        [axis, Axis::new([0.0, 1.0], &[], 1)?],
        true,
        tolerance,
        budget,
        &mut |u, _| evaluate(u),
    )?;
    let points: Vec<_> = rows
        .into_iter()
        .filter_map(|row| row.first().copied())
        .collect();
    let count = points.len();
    let curve = NurbsCurve::new(3, knots, NurbsPoles3::Polynomial { points }, false).ok()?;
    budget.poles = budget.poles.checked_sub(count)?;
    Some((curve, miss))
}

pub(crate) fn follow_spans(
    range: [f64; 2],
    breaks: &[f64],
    tolerance: f64,
    evaluate: &mut dyn FnMut(f64) -> Option<Point3>,
) -> Option<(NurbsCurve, f64)> {
    fit_curve(
        Axis::over_spans(range, breaks)?,
        tolerance,
        &mut FitBudget::new(MAX_SAMPLES, MAX_POLES),
        evaluate,
    )
}

pub(crate) fn distinct_knots(curve: &SolvedCurveGeometry) -> Vec<f64> {
    match curve.unplaced() {
        SolvedCurveGeometry::Nurbs(nurbs) => {
            let mut knots = nurbs.knots().as_slice().to_vec();
            knots.dedup();
            knots
        }
        _ => Vec::new(),
    }
}

fn single_side_parametric(
    definition: &ProceduralCurveDefinition,
) -> Option<(&crate::ids::SurfaceId, &PcurveGeometry)> {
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
    Some((side.surface.as_ref()?, &side.pcurve.as_ref()?.geometry))
}

fn straight_pcurve(pcurve: &PcurveGeometry) -> Option<(Point2, Point2, (f64, f64))> {
    let PcurveGeometry::Nurbs { nurbs } = pcurve else {
        return None;
    };
    let ([first, last], 1) = (
        <[Point2; 2]>::try_from(nurbs.pole_rows().raw_points()).ok()?,
        nurbs.degree(),
    ) else {
        return None;
    };
    let knots = nurbs.knots().as_slice();
    Some((first, last, (*knots.first()?, *knots.last()?)))
}

/// Lifts `nurbs` onto `plane` over the directed parameter interval `range`,
/// reversing the lifted curve when `range[0] > range[1]`. Returns `None` if
/// `range` leaves the parameter domain or lifting fails.
pub fn lift_nurbs_on_plane(
    nurbs: &crate::geometry::pcurve::PcurveNurbs,
    plane: &crate::geometry::analytic::PlaneSurface,
    range: [f64; 2],
) -> Option<NurbsCurve> {
    let domain = crate::geometry::nurbs::nurbs_pcurve_parameter_domain(
        nurbs.degree(),
        nurbs.knots(),
        nurbs.pole_rows().count(),
    )?
    .endpoints();
    let low = range[0].min(range[1]);
    let high = range[0].max(range[1]);
    if low < domain[0] || high > domain[1] {
        return None;
    }
    let mut curve = nurbs.lift(|uv| plane.point(uv)).ok()?;
    if range[0] > range[1] {
        curve.reverse_parameterization_in_range(
            crate::scalar::FiniteReal::new(low)?,
            crate::scalar::FiniteReal::new(high)?,
        )?;
    }
    Some(curve)
}

fn spline_through_plane(
    index: &ModelIndex<'_>,
    definition: &ProceduralCurveDefinition,
    range: [f64; 2],
) -> Option<NurbsCurve> {
    let (surface_id, pcurve) = single_side_parametric(definition)?;
    let carrier = index.surfaces(surface_id.as_str(), StandardIndex)?;
    let Some(SolvedSurfaceGeometry::Plane(plane)) = carrier.geometry.solved() else {
        return None;
    };
    let PcurveGeometry::Nurbs { nurbs } = pcurve else {
        return None;
    };
    let knots = nurbs.knots().as_slice();
    if knots.first() != Some(&range[0]) || knots.last() != Some(&range[1]) {
        return None;
    }
    lift_nurbs_on_plane(nurbs, plane, range)
}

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

fn isocurve_of_spline_surface(
    index: &ModelIndex<'_>,
    definition: &ProceduralCurveDefinition,
    evaluation: &FitEvaluation<'_>,
) -> Option<NurbsCurve> {
    let (surface_id, pcurve) = single_side_parametric(definition)?;
    let carrier = index.surfaces(surface_id.as_str(), StandardIndex)?;
    let Some(SolvedSurfaceGeometry::Nurbs(surface)) = carrier.geometry.solved() else {
        return None;
    };
    let (first, last, line_domain) = straight_pcurve(pcurve)?;
    let domain = |knots: &[f64]| Some((*knots.first()?, *knots.last()?));
    let u_domain = domain(surface.u_knots().as_slice())?;
    let v_domain = domain(surface.v_knots().as_slice())?;
    let (axis, at, crossing) = if let Some(crossing) =
        LineCrossing::between_domain(line_domain, u_domain, first.u, last.u)
            .filter(|_| first.v == last.v)
    {
        (
            crate::geometry::nurbs::SurfaceParameterAxis::V,
            first.v,
            crossing,
        )
    } else {
        (
            crate::geometry::nurbs::SurfaceParameterAxis::U,
            first.u,
            LineCrossing::between_domain(line_domain, v_domain, first.v, last.v)
                .filter(|_| first.u == last.u)?,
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

#[derive(Clone, Copy)]
enum LineCrossing {
    Forward,
    Backward,
}

impl LineCrossing {
    fn between_domain(
        line_domain: (f64, f64),
        domain: (f64, f64),
        from: f64,
        to: f64,
    ) -> Option<Self> {
        if line_domain != domain {
            None
        } else if from == domain.0 && to == domain.1 {
            Some(Self::Forward)
        } else if from == domain.1 && to == domain.0 {
            Some(Self::Backward)
        } else {
            None
        }
    }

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

fn isocurve_of_linear_sweep(
    index: &ModelIndex<'_>,
    definition: &ProceduralCurveDefinition,
) -> Option<NurbsCurve> {
    let (surface_id, pcurve) = single_side_parametric(definition)?;
    let procedural = index.procedural_surface_for_surface(surface_id.as_str(), StandardIndex)?;
    let ProceduralSurfaceDefinition::LinearSweep(sweep) = procedural.definition() else {
        return None;
    };
    let (first, last, line_domain) = straight_pcurve(pcurve)?;
    let directrix = index.curves(sweep.directrix().as_str(), StandardIndex)?;
    let Some(SolvedCurveGeometry::Nurbs(directrix)) = directrix.geometry.solved() else {
        return None;
    };
    let knots = directrix.knots().as_slice();
    let domain = (*knots.first()?, *knots.last()?);
    if first.v != last.v {
        return None;
    }
    let crossing = LineCrossing::between_domain(line_domain, domain, first.u, last.u)?;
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

fn face_has_trim(index: &ModelIndex<'_>, face: &Face) -> bool {
    face.loops
        .boundary()
        .into_iter()
        .flatten()
        .filter_map(|loop_id| index.loops(loop_id.as_str(), StandardIndex))
        .flat_map(crate::topology::Loop::coedges)
        .filter_map(|coedge_id| index.coedges(coedge_id.as_str(), StandardIndex))
        .any(|coedge| !coedge.pcurves.is_empty())
}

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
                    let mut place = |t: f64| {
                        let uv = keep_refusal(
                            &evaluation.refusal,
                            evaluation
                                .admission()
                                .within_work_slice(&evaluation.work, |admission| {
                                    pcurve_uv(admission, &pcurve.geometry, t)
                                }),
                        )?
                        .get();
                        inside(uv).then(|| evaluate(uv.u, uv.v)).flatten()
                    };
                    let [first, second] = range.endpoints();
                    let (Some(first_pt), Some(second_pt)) = (place(first), place(second)) else {
                        return false;
                    };
                    let misses = EndMisses::new([first_pt, second_pt], [start, end]);
                    if misses.within(allowance).is_none() {
                        return false;
                    }
                    let Some(curve) = edge.curve() else {
                        continue;
                    };
                    let Some(edge_range) = edge
                        .param_range()
                        .map(crate::scalar::FiniteVector::get)
                        .or_else(|| {
                            let solved = index
                                .curves(curve.as_str(), StandardIndex)?
                                .geometry
                                .solved()?;
                            solved
                                .closed_traversal_range()
                                .map(crate::scalar::IncreasingParameterInterval::endpoints)
                        })
                    else {
                        continue;
                    };
                    let eval_edge = |t: f64| {
                        keep_refusal(
                            &evaluation.refusal,
                            evaluation
                                .admission()
                                .within_work_slice(&evaluation.work, |admission| {
                                    model_curve_point_by_id(admission, index, curve, t)
                                }),
                        )
                        .map(crate::scalar::FinitePoint3::get)
                    };
                    let mut curve_params = Vec::with_capacity(EDGE_DOMAIN_SAMPLES + 1);
                    let mut curve_samples = Vec::with_capacity(EDGE_DOMAIN_SAMPLES + 1);
                    for step in 0..=EDGE_DOMAIN_SAMPLES {
                        let fraction = real(step) / real(EDGE_DOMAIN_SAMPLES);
                        let t = parameter(edge_range, fraction);
                        let Some(sample) = eval_edge(t) else {
                            curve_samples.clear();
                            break;
                        };
                        curve_params.push(t);
                        curve_samples.push(sample);
                    }
                    if curve_samples.len() < 2 {
                        continue;
                    }
                    let reverse_edge = if start == end {
                        // On a closed edge both ends match equally; orient from interior samples.
                        let mut arc_fwd = Vec::with_capacity(curve_samples.len());
                        arc_fwd.push(0.0_f64);
                        for pair in curve_samples.windows(2) {
                            arc_fwd.push(
                                arc_fwd.last().copied().unwrap_or(0.0) + pair[0].distance(pair[1]),
                            );
                        }
                        let coarse_arc = |pt: Point3| {
                            let (idx, _) = curve_samples
                                .iter()
                                .enumerate()
                                .map(|(i, s)| (i, pt.distance(*s)))
                                .min_by(|a, b| a.1.total_cmp(&b.1))
                                .unwrap_or((0, f64::INFINITY));
                            arc_fwd[idx]
                        };
                        match (
                            place(parameter([first, second], 0.25)),
                            place(parameter([first, second], 0.75)),
                        ) {
                            (Some(p1), Some(p2)) => coarse_arc(p2) < coarse_arc(p1),
                            _ => false,
                        }
                    } else {
                        misses.along > misses.against
                    };
                    if reverse_edge {
                        curve_params.reverse();
                        curve_samples.reverse();
                    }
                    let mut arc = Vec::with_capacity(curve_samples.len());
                    arc.push(0.0_f64);
                    for pair in curve_samples.windows(2) {
                        arc.push(arc.last().copied().unwrap_or(0.0) + pair[0].distance(pair[1]));
                    }
                    let span = (edge_range[1] - edge_range[0]).abs();
                    let min_step = CURVE_PROJECT_STEP_FRACTION * span.max(1.0);
                    let arc_at = |t: f64| -> f64 {
                        for (seg, pair) in curve_params.windows(2).enumerate() {
                            let (t0, t1) = (pair[0], pair[1]);
                            let (lo, hi) = (t0.min(t1), t0.max(t1));
                            if t >= lo && t <= hi {
                                let d = t1 - t0;
                                let u = if d == 0.0 {
                                    0.0
                                } else {
                                    ((t - t0) / d).clamp(0.0, 1.0)
                                };
                                return arc[seg] + u * (arc[seg + 1] - arc[seg]);
                            }
                        }
                        if (t - curve_params[0]).abs()
                            <= (t - curve_params[curve_params.len() - 1]).abs()
                        {
                            0.0
                        } else {
                            arc[arc.len() - 1]
                        }
                    };
                    let mut furthest = 0.0_f64;
                    let mut check_interior = |point: Point3| -> bool {
                        // Bracket around the closest coarse curve sample and refine on the curve.
                        let (best_idx, init_dist) = curve_samples
                            .iter()
                            .enumerate()
                            .map(|(i, s)| (i, point.distance(*s)))
                            .min_by(|a, b| a.1.total_cmp(&b.1))
                            .unwrap_or((0, f64::INFINITY));
                        let last = curve_params.len() - 1;
                        let phi = 0.618_033_988_749_894_9_f64;
                        let mut refine = |lo: f64, hi: f64| -> (f64, f64) {
                            let (mut a, mut b) = (lo, hi);
                            let mut best = (init_dist, curve_params[best_idx]);
                            let probe = |t: f64, best: &mut (f64, f64)| -> Option<f64> {
                                let dist = point.distance(eval_edge(t)?);
                                if dist < best.0 {
                                    *best = (dist, t);
                                }
                                Some(dist)
                            };
                            let (mut c, mut d) = (b - phi * (b - a), a + phi * (b - a));
                            if let (Some(mut fc), Some(mut fd)) =
                                (probe(c, &mut best), probe(d, &mut best))
                            {
                                for _ in 0..40 {
                                    if (b - a).abs() <= min_step || best.0 <= allowance * 0.25 {
                                        break;
                                    }
                                    if fc < fd {
                                        (b, d, fd) = (d, c, fc);
                                        c = b - phi * (b - a);
                                        let Some(dist) = probe(c, &mut best) else {
                                            break;
                                        };
                                        fc = dist;
                                    } else {
                                        (a, c, fc) = (c, d, fd);
                                        d = a + phi * (b - a);
                                        let Some(dist) = probe(d, &mut best) else {
                                            break;
                                        };
                                        fd = dist;
                                    }
                                }
                            }
                            best
                        };
                        // On a closed edge both seam endpoints coincide, so check both
                        // seam-adjacent segments when the closest sample lands at the seam.
                        let (best_dist, best_t) =
                            if start == end && (best_idx == 0 || best_idx == last) {
                                let r0 = refine(curve_params[0], curve_params[1]);
                                let r1 = refine(curve_params[last - 1], curve_params[last]);
                                if r0.0 <= r1.0 {
                                    r0
                                } else {
                                    r1
                                }
                            } else {
                                let lo = if let Some(prev) = best_idx.checked_sub(1) {
                                    curve_params[prev]
                                } else {
                                    curve_params[0]
                                };
                                refine(lo, curve_params[(best_idx + 1).min(last)])
                            };
                        let best_arc = arc_at(best_t);
                        if !best_dist.is_finite()
                            || best_dist > allowance
                            || best_arc + allowance < furthest
                        {
                            return false;
                        }
                        furthest = furthest.max(best_arc);
                        true
                    };
                    for step in 1..EDGE_DOMAIN_SAMPLES {
                        let fraction = real(step) / real(EDGE_DOMAIN_SAMPLES);
                        let Some(point) = place(parameter([first, second], fraction)) else {
                            return false;
                        };
                        if !check_interior(point) {
                            return false;
                        }
                    }
                }
            }
        }
    }
    true
}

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

#[derive(Clone, Copy)]
enum ExactCarrier<'ir> {
    Intersection([crate::eval::SectionSupport<'ir>; 2]),
    BlendRail {
        supports: [crate::eval::SectionSupport<'ir>; 2],
        side: usize,
        radius: f64,
    },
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

fn is_spine_blend(definition: &ProceduralSurfaceDefinition) -> bool {
    matches!(definition, ProceduralSurfaceDefinition::Blend(payload) if payload.native().is_none())
}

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
                        .map(crate::scalar::FiniteVector::get)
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

/// The exact spline of a ruled surface whose two curves have splines with their
/// own parameter. The spline of a conic runs at another parameter, and a ruling
/// joins the points at equal parameters.
fn exact_ruled(
    index: &ModelIndex<'_>,
    definition: &ProceduralSurfaceDefinition,
    [along, across]: [[f64; 2]; 2],
) -> Option<NurbsSurface> {
    let ProceduralSurfaceDefinition::Ruled { first, second, .. } = definition else {
        return None;
    };
    let spline = |curve: &CurveId| {
        let solved = index
            .curves(curve.as_str(), StandardIndex)?
            .geometry
            .solved()?;
        matches!(
            solved,
            SolvedCurveGeometry::Line(_)
                | SolvedCurveGeometry::Parabola(_)
                | SolvedCurveGeometry::Polyline(_)
                | SolvedCurveGeometry::Nurbs(_)
        )
        .then(|| solved.to_nurbs(along, 1).ok())?
    };
    NurbsSurface::ruled(&spline(first)?, &spline(second)?, across).ok()
}

fn curve_domain(
    index: &ModelIndex<'_>,
    edges: &CurveEdges<'_>,
    curve: &CurveId,
) -> Option<[f64; 2]> {
    let carrier = index.curves(curve.as_str(), StandardIndex)?;
    if let Some(range) = carrier.parameter_range {
        return Some(range.endpoints());
    }
    if let Some(domain) = carrier
        .geometry
        .solved()
        .filter(|solved| matches!(solved, SolvedCurveGeometry::Nurbs(_)))
        .and_then(SolvedCurveGeometry::closed_traversal_range)
    {
        return Some(domain.endpoints());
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
    let definition = index
        .procedural_curves_for_curve(curve.as_str(), StandardIndex)
        .and_then(|curves| curves.first())
        .map(|curve| curve.definition());
    if let Some(definition) = definition {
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
        .filter_map(|edge| edge.param_range().map(crate::scalar::FiniteVector::get))
        .reduce(|a, b| [a[0].min(b[0]), a[1].max(b[1])])
        .or_else(|| {
            carrier
                .geometry
                .solved()
                .and_then(SolvedCurveGeometry::closed_traversal_range)
                .map(crate::scalar::IncreasingParameterInterval::endpoints)
        })
        .or_else(|| {
            let source =
                index.curves(definition?.plane_offset()?.source.as_str(), StandardIndex)?;
            source
                .geometry
                .solved()?
                .closed_traversal_range()
                .map(crate::scalar::IncreasingParameterInterval::endpoints)
        })
}

fn exact_projection_or_offset(
    index: &ModelIndex<'_>,
    definition: &ProceduralCurveDefinition,
    range: [f64; 2],
) -> Option<SolvedCurveGeometry> {
    use crate::geometry::analytic::LineCurve;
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
                        .try_map_control_points(|_, point| {
                            surface.nearest_point(point.get()).ok_or(())
                        })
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
                    let origin = surface.nearest_point(line.origin().get())?;
                    let end = surface.nearest_point(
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
                        surface
                            .nearest_point(
                                line.origin()
                                    .get()
                                    .translated(*line.direction().as_raw(), t),
                            )
                            .map(crate::scalar::FinitePoint3::get)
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
        _ => {
            let offset = definition.plane_offset()?;
            offset.solve(
                index
                    .curves(offset.source.as_str(), StandardIndex)?
                    .geometry
                    .solved()?,
            )
        }
    }
}

mod certified;
mod linear_sweep;

pub use certified::{certified_polyline, Refusal};

use linear_sweep::LinearSweep;

/// The exact directrix `D` of the extrusion or linear sweep `procedural`, in
/// the surface parameter `u` of the model evaluator, so that the surface is
/// `D(u) + v·direction`. `None` where the construction has no such spline.
#[must_use]
pub fn linear_sweep_directrix<'ir>(
    index: &ModelIndex<'ir>,
    procedural: &'ir crate::geometry::ProceduralSurface,
) -> Option<crate::geometry::nurbs::NurbsCurve> {
    LinearSweep::of(index, procedural)?.exact_directrix()
}

struct Grid {
    rows: Vec<Vec<Point3>>,
    knots: [Vec<f64>; 2],
    miss: f64,
}

fn real(count: usize) -> f64 {
    f64_from_index(count).unwrap_or(f64::NAN)
}

fn parameter(range: [f64; 2], fraction: f64) -> f64 {
    range[0] * (1.0 - fraction) + range[1] * fraction
}

#[derive(Clone, Copy)]
struct Patch {
    range: [f64; 2],
    index: usize,
    count: usize,
}

impl Patch {
    fn parameter(self, fraction: f64) -> f64 {
        parameter(self.range, (real(self.index) + fraction) / real(self.count))
    }

    fn third(self, step: usize) -> f64 {
        parameter(
            self.range,
            real(3 * self.index + step) / real(3 * self.count),
        )
    }

    fn halves(self) -> [Self; 2] {
        [0, 1].map(|half| Self {
            range: self.range,
            index: 2 * self.index + half,
            count: 2 * self.count,
        })
    }
}

struct Axis {
    patches: Vec<Patch>,
    limit: usize,
}

impl Axis {
    fn new(range: [f64; 2], breaks: &[f64], seed: usize) -> Option<Self> {
        let breaks: &[f64] = if breaks.len() < MAX_PATCHES {
            breaks
        } else {
            &[]
        };
        Self::divided(range, breaks, seed, MAX_PATCHES)
    }

    fn over_spans(range: [f64; 2], breaks: &[f64]) -> Option<Self> {
        let inside: Vec<f64> = breaks
            .iter()
            .copied()
            .filter(|parameter| *parameter > range[0] && *parameter < range[1])
            .collect();
        Self::divided(range, &inside, SEED_PATCHES, usize::MAX)
    }

    fn divided(range: [f64; 2], breaks: &[f64], seed: usize, limit: usize) -> Option<Self> {
        if !range[0].is_finite() || !range[1].is_finite() || range[0] >= range[1] {
            return None;
        }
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
            limit,
        })
    }

    fn patch_count(&self) -> usize {
        self.patches.len()
    }

    fn too_fine(&self) -> bool {
        self.patch_count() > self.limit
            || self.patches.iter().any(|patch| patch.count > MAX_PATCHES)
    }

    fn samples(&self) -> Vec<f64> {
        let mut samples: Vec<f64> = self
            .patches
            .iter()
            .flat_map(|&patch| (0..3).map(move |step| patch.third(step)))
            .collect();
        samples.extend(self.patches.last().map(|patch| patch.third(3)));
        samples
    }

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

    fn refine(&mut self, grow: &HashSet<usize, FastBuildHasher>) {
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

fn controls(points: &mut [Point3]) {
    let mut start = 0;
    while let Some([first, second, third, last]) = points.get_mut(start..start + 4) {
        let samples = [*first, *second, *third, *last].map(|point| [point.x, point.y, point.z]);
        let [_, second_pole, third_pole, _] = cubic_through(samples);
        *second = Point3::from(second_pole);
        *third = Point3::from(third_pole);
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
    let mut known: HashMap<(u64, u64), Point3, FastBuildHasher> =
        HashMap::with_hasher(FastBuildHasher::default());
    let poles_left = budget.poles;
    let mut point = |known: &mut HashMap<(u64, u64), Point3, FastBuildHasher>,
                     budget: &mut FitBudget,
                     u: f64,
                     v: f64| {
        let key = (u.to_bits(), v.to_bits());
        if let Some(&point) = known.get(&key) {
            return Some(point);
        }
        budget.take_sample()?;
        let point = evaluate(u, v)?;
        known.insert(key, point);
        Some(point)
    };
    loop {
        let patches = axes.each_ref().map(Axis::patch_count);
        if axes.iter().any(Axis::too_fine) {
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
                row.push(point(&mut known, budget, u, v)?);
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
        let mut grow: [HashSet<usize, FastBuildHasher>; 2] = Default::default();
        let mut interior: [HashSet<usize, FastBuildHasher>; 2] = Default::default();
        let mut miss = 0.0_f64;
        for (u_index, u_patch) in axes[0].patches.iter().copied().enumerate() {
            for (v_index, &v_patch) in v_patches.iter().enumerate() {
                for along_u in PROBES {
                    for &along_v in v_probes {
                        let exact = point(
                            &mut known,
                            budget,
                            u_patch.parameter(along_u),
                            v_patch.parameter(along_v),
                        )?;
                        let fit = patch(&rows, 3 * u_index, 3 * v_index, along_u, along_v, curve)?;
                        let residual = fit.distance(exact);
                        if residual.is_finite() && residual <= tolerance {
                            miss = miss.max(residual);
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
                    miss,
                });
            }
            let [u_interior, v_interior] = interior;
            grow = [
                u_interior,
                if curve {
                    HashSet::with_hasher(FastBuildHasher::default())
                } else {
                    v_interior
                },
            ];
        }
        for (axis, grow) in axes.iter_mut().zip(&grow) {
            axis.refine(grow);
        }
        let [next_u, next_v] = axes.each_ref().map(|axis| {
            let probes = axis
                .patches
                .iter()
                .flat_map(|patch| PROBES.map(|along| patch.parameter(along)));
            axis.samples()
                .into_iter()
                .chain(probes)
                .map(f64::to_bits)
                .collect::<HashSet<_, FastBuildHasher>>()
        });
        known.retain(|(u, v), _| next_u.contains(u) && next_v.contains(v));
    }
}

#[cfg(test)]
mod tests;
