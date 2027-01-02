// SPDX-License-Identifier: Apache-2.0
//! The positions that part 10 compares with the vertices and the supports of
//! the topology: the ends of an edge's curve and of a coedge's use-curve, the
//! image of a coedge's pcurve on its face's surface, and the ends of each side
//! of a procedural curve's support.

use std::collections::BTreeMap;

use crate::document::CadIr;
use crate::eval::admission::{EvaluationAdmission, ModelEvaluationPass};
use crate::eval::curve_parameter_near_point;
use crate::eval::end_order::EndOrder;
use crate::eval::finite_or_refusal;
use crate::eval::foot::pcurve_foot;
use crate::eval::model_curve_point_by_id;
use crate::eval::model_surface_partials_by_id;
use crate::eval::model_surface_point_by_id;
use crate::eval::EvaluationFailure;
use crate::geometry::nurbs::nurbs_pcurve_parameter_domain;
use crate::geometry::{pcurve::PcurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use crate::math::Point3;
use crate::scalar::FiniteReal;
use crate::scalar::{FinitePoint3, FiniteVector3};

use crate::geometry::legacy_cache::FitTolerance;
use crate::units::{
    binding_allowance, coincidence_allowance, tolerance_in_force, COINCIDENCE_TOLERANCE,
};
use cadmpeg_core::decode::{DecodeContext, ResourceLimit, WorkBudget};
use cadmpeg_core::CodecError;

use crate::index::identities::BorrowedIdentities;
use crate::index::StandardIndex;

pub fn measured_point(
    evaluation: Result<FinitePoint3, EvaluationFailure<Point3>>,
) -> Result<Option<Point3>, ResourceLimit> {
    match evaluation {
        Ok(point) => Ok(Some(point.get())),
        Err(failure) => failure.non_finite(),
    }
}

#[derive(Clone, Copy)]
pub struct PassEvaluator<'pass, 'model, P = &'pass ModelEvaluationPass> {
    pub index: &'pass crate::index::ModelIndex<'model>,
    pub pass: P,
}

pub trait EvaluationWork: Copy {
    fn evaluate<T>(
        self,
        admission: EvaluationAdmission<'_, '_>,
        run: impl for<'a> FnOnce(EvaluationAdmission<'a, 'a>) -> Result<T, EvaluationFailure<Point3>>,
    ) -> Result<T, EvaluationFailure<Point3>>;
}

impl EvaluationWork for &ModelEvaluationPass {
    fn evaluate<T>(
        self,
        admission: EvaluationAdmission<'_, '_>,
        run: impl for<'a> FnOnce(EvaluationAdmission<'a, 'a>) -> Result<T, EvaluationFailure<Point3>>,
    ) -> Result<T, EvaluationFailure<Point3>> {
        ModelEvaluationPass::evaluate(self, admission, run)
    }
}

impl EvaluationWork for &WorkBudget {
    fn evaluate<T>(
        self,
        admission: EvaluationAdmission<'_, '_>,
        run: impl for<'a> FnOnce(EvaluationAdmission<'a, 'a>) -> Result<T, EvaluationFailure<Point3>>,
    ) -> Result<T, EvaluationFailure<Point3>> {
        admission.within_work_slice(self, run)
    }
}

impl<P: EvaluationWork> PassEvaluator<'_, '_, P> {
    pub fn curve_point(
        self,
        ctx: &DecodeContext<'_>,
        curve: &crate::ids::CurveId,
        parameter: f64,
    ) -> Result<FinitePoint3, EvaluationFailure<Point3>> {
        self.pass
            .evaluate(EvaluationAdmission::Decode(ctx), |admission| {
                model_curve_point_by_id(admission, self.index, curve, parameter)
            })
    }

    fn surface_point(
        self,
        ctx: &DecodeContext<'_>,
        surface: &crate::ids::SurfaceId,
        u: f64,
        v: f64,
    ) -> Result<FinitePoint3, EvaluationFailure<Point3>> {
        self.pass
            .evaluate(EvaluationAdmission::Decode(ctx), |admission| {
                model_surface_point_by_id(admission, self.index, surface, u, v)
            })
    }

    fn surface_partials(
        self,
        ctx: &DecodeContext<'_>,
        surface: &crate::ids::SurfaceId,
        u: f64,
        v: f64,
    ) -> Result<crate::eval::SurfacePartials<FinitePoint3, FiniteVector3>, EvaluationFailure<Point3>>
    {
        self.pass
            .evaluate(EvaluationAdmission::Decode(ctx), |admission| {
                model_surface_partials_by_id(admission, self.index, surface, u, v)
            })
    }
}

pub fn worse_mismatch(first: f64, second: f64) -> f64 {
    if first.is_nan() || second.is_nan() {
        f64::NAN
    } else {
        first.max(second)
    }
}

pub fn procedural_support_allowance(
    document_tolerance: crate::scalar::PositiveLength,
    cache_fit_tolerance: Option<f64>,
) -> f64 {
    COINCIDENCE_TOLERANCE + binding_allowance(document_tolerance, &[cache_fit_tolerance])
}

pub fn magnitude(points: &[Point3]) -> f64 {
    points
        .iter()
        .flat_map(|point| [point.x, point.y, point.z])
        .filter(|coordinate| coordinate.is_finite())
        .fold(0.0, |largest, coordinate| largest.max(coordinate.abs()))
}

/// The allowance of part 10 between `positions`, where one of them is an end of
/// an edge's curve or use-curve. `tolerances` are those of the edge and its
/// vertices, and `fit` is that of a curve that is a cache. The sum is at least
/// each of them, so no tolerance enters the floor again.
#[must_use]
pub fn curve_end_allowance(
    linear: crate::scalar::PositiveLength,
    tolerances: &[Option<f64>],
    fit: Option<f64>,
    positions: &[Point3],
) -> f64 {
    coincidence_allowance(
        tolerance_in_force(linear, tolerances),
        &[fit],
        magnitude(positions),
    )
    .max(binding_allowance(linear, &[]))
}

fn surface_cache_fit(index: &crate::index::ModelIndex<'_>, surface: &str) -> Option<f64> {
    index
        .procedural_surface_for_surface(surface, crate::index::StandardIndex)
        .and_then(crate::geometry::ProceduralSurface::cache_fit_tolerance)
        .or_else(|| {
            index
                .surfaces(surface, crate::index::StandardIndex)
                .and_then(|surface| surface.geometry.solved())
                .and_then(|surface| match surface {
                    crate::geometry::SolvedSurfaceGeometry::Nurbs(surface) => {
                        surface.cache_fit_tolerance()
                    }
                    _ => None,
                })
        })
        .map(FitTolerance::get)
}

#[derive(Clone, Copy)]
pub struct SideAllowance {
    binding: f64,
    fits: Option<[Option<f64>; 2]>,
}

impl SideAllowance {
    pub fn validation(
        linear: crate::scalar::PositiveLength,
        constrained: Option<f64>,
        witness: Option<f64>,
    ) -> Self {
        Self {
            binding: procedural_support_allowance(linear, witness),
            fits: Some([constrained, witness]),
        }
    }

    fn bound(
        self,
        linear: crate::scalar::PositiveLength,
        surface_fit: Option<f64>,
        magnitude: f64,
        witness: bool,
    ) -> f64 {
        let binding = self
            .binding
            .max(procedural_support_allowance(linear, surface_fit));
        match self.fits {
            None => binding,
            Some([constrained, witness_fit]) => coincidence_allowance(
                linear.get(),
                &[if witness { witness_fit } else { constrained }, surface_fit],
                magnitude,
            )
            .max(binding),
        }
    }
}

#[derive(Clone, Copy)]
pub enum SupportEndpointContract {
    Coincident([Point3; 2]),
    Offset {
        endpoints: [Point3; 2],
        distance: f64,
    },
}

/// Return support-side indexes whose endpoint images miss a solved cache.
/// Uses the same parameter maps, evaluation admission and distance allowance
/// as the procedural support consistency check. Unevaluable sides are absent;
/// resource refusals propagate.
pub fn cache_support_endpoint_failures(
    ctx: &DecodeContext<'_>,
    index: &crate::index::ModelIndex<'_>,
    curve: &crate::geometry::Curve,
    context: &crate::geometry::intersection_curves::IntcurveSupportContext,
    cache_fit_tolerance: Option<f64>,
) -> Result<Vec<usize>, CodecError> {
    let (solved_parameters, parameters) =
        support_contract_parameters(index, curve.id.as_str(), context);
    let solved = solved_parameters.map(|parameter| {
        measured_point(crate::eval::decode::curve_point(
            ctx,
            &curve.geometry,
            parameter,
        ))
    });
    let [Some(start), Some(end)] = [solved[0]?, solved[1]?] else {
        return Ok(Vec::new());
    };
    let witness = construction_witness(context, parameters, |parameter| {
        measured_point(crate::eval::decode::curve_point(
            ctx,
            &curve.geometry,
            parameter,
        ))
    })?;
    let evaluations = ModelEvaluationPass::new();
    let mut sides = Vec::new();
    visit_support_failures(
        ctx,
        (context, None, parameters, witness),
        SupportEndpointContract::Coincident([start, end]),
        PassEvaluator {
            index,
            pass: &evaluations,
        },
        SideAllowance {
            binding: procedural_support_allowance(
                index.ir().tolerances.linear,
                cache_fit_tolerance,
            ),
            fits: None,
        },
        |side, _mismatch| sides.push(side),
    )?;
    Ok(sides)
}

pub fn visit_support_failures(
    ctx: &DecodeContext<'_>,
    supports: (
        &crate::geometry::intersection_curves::IntcurveSupportContext,
        Option<&crate::geometry::intersection_curves::IntcurveSupportSide>,
        [f64; 2],
        Option<ConstructionWitness>,
    ),
    contract: SupportEndpointContract,
    model: PassEvaluator<'_, '_>,
    allowance: SideAllowance,
    mut failure: impl FnMut(usize, f64),
) -> Result<(), CodecError> {
    let (context, third, parameters, witness) = supports;
    let (constrained, expected_distance) = match contract {
        SupportEndpointContract::Coincident(endpoints) => (endpoints, None),
        SupportEndpointContract::Offset {
            endpoints,
            distance,
        } => (endpoints, Some(distance)),
    };
    for (side_index, side) in context.sides().iter().chain(third).enumerate() {
        let (Some(surface_id), Some(pcurve)) = (&side.surface, &side.pcurve) else {
            continue;
        };
        let surface_fit = surface_cache_fit(model.index, surface_id.as_str());
        let linear = model.index.ir().tolerances.linear;
        let mismatch_at = |constrained: [Point3; 2],
                           parameters: [f64; 2],
                           witness: bool|
         -> Result<Option<(f64, f64)>, ResourceLimit> {
            let support = parameters.map(|parameter| -> Result<Option<Point3>, ResourceLimit> {
                let Some(parameter) = side.pcurve_parameter(context.parameter_range(), parameter)
                else {
                    return Ok(None);
                };
                let uv =
                    match crate::eval::decode::pcurve_uv(ctx, &pcurve.geometry, parameter.get()) {
                        Ok(uv) => uv.get(),
                        Err(failure) => {
                            let Some(uv) = failure.non_finite()? else {
                                return Ok(None);
                            };
                            uv
                        }
                    };
                match model.surface_point(ctx, surface_id, uv.u, uv.v) {
                    Ok(point) => Ok(Some(point.get())),
                    Err(failure) => failure.non_finite(),
                }
            });
            let [Some(support_start), Some(support_end)] = [support[0]?, support[1]?] else {
                return Ok(None);
            };
            let endpoint_mismatch = |constrained, support| {
                let distance = Point3::distance(constrained, support);
                expected_distance.map_or(distance, |expected| (distance - expected).abs())
            };
            let mismatch = worse_mismatch(
                endpoint_mismatch(constrained[0], support_start),
                endpoint_mismatch(constrained[1], support_end),
            );
            let positions = [constrained[0], constrained[1], support_start, support_end];
            Ok(Some((
                mismatch,
                allowance.bound(linear, surface_fit, magnitude(&positions), witness),
            )))
        };
        let Some((mismatch, bound)) = mismatch_at(constrained, parameters, false)? else {
            continue;
        };
        let meets = |(mismatch, bound): (f64, f64)| mismatch.is_finite() && mismatch <= bound;
        if meets((mismatch, bound)) {
            continue;
        }
        let negated = parameters.map(|parameter| -parameter);
        if on_construction(context, negated)
            && mismatch_at(constrained, negated, false)?.is_some_and(meets)
        {
            continue;
        }
        if let Some((endpoints, construction)) = witness {
            if mismatch_at(endpoints, construction, true)?.is_some_and(meets) {
                continue;
            }
        }
        failure(side_index, mismatch);
    }
    Ok(())
}

pub type ConstructionWitness = ([Point3; 2], [f64; 2]);

pub fn construction_witness(
    context: &crate::geometry::intersection_curves::IntcurveSupportContext,
    parameters: [f64; 2],
    mut point: impl FnMut(f64) -> Result<Option<Point3>, ResourceLimit>,
) -> Result<Option<ConstructionWitness>, ResourceLimit> {
    let construction = context.parameter_range().endpoints();
    if parameters == construction {
        return Ok(None);
    }
    let (Some(start), Some(end)) = (point(construction[0])?, point(construction[1])?) else {
        return Ok(None);
    };
    Ok(Some(([start, end], construction)))
}

const EPS_USE_IN_CONSTRUCTION: f64 = 1.0e-9;

pub fn support_contract_parameters(
    index: &crate::index::ModelIndex<'_>,
    owner: &str,
    context: &crate::geometry::intersection_curves::IntcurveSupportContext,
) -> ([f64; 2], [f64; 2]) {
    let construction = context.parameter_range().endpoints();
    let Some(hull) = index.curve_use_hull(owner) else {
        return (construction, construction);
    };
    if on_construction(context, hull) {
        return (hull, hull);
    }
    let negated = hull.map(|parameter| -parameter);
    if on_construction(context, negated) {
        return (hull, negated);
    }
    (construction, construction)
}

fn on_construction(
    context: &crate::geometry::intersection_curves::IntcurveSupportContext,
    range: [f64; 2],
) -> bool {
    let [start, end] = context.parameter_range().endpoints();
    let (low, high) = (start.min(end), start.max(end));
    let slack = EPS_USE_IN_CONSTRUCTION * (high - low).max(1.0);
    range
        .iter()
        .all(|parameter| (low - slack..=high + slack).contains(parameter))
}

pub fn curve_owners(ir: &CadIr) -> BorrowedIdentities<'_, &crate::ids::CurveId> {
    BorrowedIdentities::build(|add| {
        for curve in &ir.geometry.curves {
            if let Some(construction) = curve.geometry.procedural_construction() {
                add(construction.as_str(), &curve.id);
            }
        }
    })
}

#[derive(Debug, Clone, Copy)]
pub struct ComparedEnd<'ir> {
    pub vertex: &'ir str,
    pub distance: f64,
    pub allowance: f64,
}

#[derive(Debug, Clone, Copy)]
pub enum ComparedCarrier<'ir> {
    Curve(&'ir crate::geometry::Curve),
    Surface(&'ir str, &'ir SurfaceGeometry),
}

#[derive(Debug)]
pub struct VertexComparison<'ir> {
    pub subject: &'ir str,
    pub records: ComparedRecords<'ir>,
    pub carrier: ComparedCarrier<'ir>,
    pub ends: [ComparedEnd<'ir>; 2],
    pub agrees: bool,
    pub against_use: bool,
    pub mismatch: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct ComparedRecords<'ir> {
    pcurves: &'ir [crate::topology::PcurveUse],
    others: [Option<&'ir str>; 4],
}

impl<'ir> ComparedRecords<'ir> {
    pub(crate) fn iter(&self) -> impl Iterator<Item = &'ir str> + '_ {
        self.pcurves
            .iter()
            .map(|pcurve| pcurve.pcurve.as_str())
            .chain(self.others.iter().flatten().copied())
    }
}

pub struct MeasuredEnds {
    pub at: [Point3; 2],
    pub vertices: [Point3; 2],
    pub bound: f64,
}

fn window_prefix<'a, I: Sync, T: Send>(
    ctx: &DecodeContext<'_>,
    workers: usize,
    items: &'a [I],
    (chunk_size, chunks_per_worker): (usize, usize),
    run: impl Fn(&DecodeContext<'_>, &'a [I]) -> Option<T> + Sync,
    mut accept: impl FnMut(&T) -> bool,
    mut consume: impl FnMut(T),
) -> usize {
    let mut done = 0;
    if workers > 1 && !cfg!(target_arch = "wasm32") && items.len() > chunk_size {
        let window_size = chunk_size
            .checked_mul(workers)
            .and_then(|n| n.checked_mul(chunks_per_worker))
            .unwrap_or(items.len());
        'windows: for window in items.chunks(window_size) {
            let chunks: Vec<_> = window.chunks(chunk_size).collect();
            let forks = ctx.fork_each(workers, &chunks, |local, chunk| run(local, chunk));
            let complete = forks.len() == chunks.len();
            for (chunk, fork) in chunks.iter().zip(forks) {
                if !accept(&fork.value) || !ctx.commit_fork(&fork) {
                    break 'windows;
                }
                consume(fork.value);
                done += chunk.len();
            }
            if !complete {
                break;
            }
        }
    }
    done
}

pub fn compared_chunks<'a, I: Sync, T: Send, E>(
    ctx: &DecodeContext<'_>,
    workers: usize,
    items: &'a [I],
    chunk_size: usize,
    run: impl Fn(&DecodeContext<'_>, &'a [I], &mut Vec<T>) -> Result<(), E> + Sync,
    mut consume: impl FnMut(Vec<T>),
) -> Result<(), E> {
    let done = window_prefix(
        ctx,
        workers,
        items,
        (chunk_size, 2),
        |local, chunk| {
            let mut values = Vec::new();
            run(local, chunk, &mut values).ok()?;
            Some(values)
        },
        |_| true,
        &mut consume,
    );
    for chunk in items[done..].chunks(chunk_size) {
        let mut values = Vec::new();
        let result = run(ctx, chunk, &mut values);
        consume(values);
        result?;
    }
    Ok(())
}

pub struct CurveEndComparisons<'index, 'ir> {
    pub index: &'index crate::index::ModelIndex<'ir>,
    widened: &'index BTreeMap<String, f64>,
    pub domains: BorrowedIdentities<'ir, [f64; 2]>,
    fits: BorrowedIdentities<'ir, Option<FitTolerance>>,
}

impl<'index, 'ir> CurveEndComparisons<'index, 'ir> {
    pub fn new(
        index: &'index crate::index::ModelIndex<'ir>,
        widened: &'index BTreeMap<String, f64>,
    ) -> Self {
        let ir = index.ir();
        let owners = curve_owners(ir);
        Self {
            index,
            widened,
            domains: BorrowedIdentities::build(|add| {
                for curve in &ir.geometry.curves {
                    if crate::eval::curve_parameterized_by_supports(index, curve) {
                        continue;
                    }
                    if let Some(domain) = crate::eval::edge_range::bounded_domain(curve) {
                        add(curve.id.as_str(), domain);
                    }
                }
            }),
            fits: BorrowedIdentities::build(|add| {
                for curve in &ir.geometry.procedural_curves {
                    if let Some(owner) = owners.get_unique(curve.id.as_str()) {
                        add(owner.as_str(), curve.cache_fit_tolerance());
                    }
                }
            }),
        }
    }

    pub fn curve(&self, id: &crate::ids::CurveId) -> Option<&'ir crate::geometry::Curve> {
        self.index.curves(id.as_str(), StandardIndex)
    }

    pub fn fit(&self, curve: &crate::geometry::Curve) -> Option<FitTolerance> {
        self.fits.get(curve.id.as_str()).copied().flatten()
    }

    pub fn measure(
        &self,
        ctx: &DecodeContext<'_>,
        edge: &crate::topology::Edge,
        curve: &crate::geometry::Curve,
        vertices: [&str; 2],
        [start_t, end_t]: [f64; 2],
    ) -> Result<Option<MeasuredEnds>, ResourceLimit> {
        let (Some((start, start_tol)), Some((end, end_tol))) = (
            self.index.vertex_position(vertices[0]),
            self.index.vertex_position(vertices[1]),
        ) else {
            return Ok(None);
        };
        let at = |parameter| {
            measured_point(crate::eval::edge_curve_point(
                EvaluationAdmission::Decode(ctx),
                self.index,
                curve,
                parameter,
            ))
        };
        let (Some(at_start), Some(at_end)) = (at(start_t)?, at(end_t)?) else {
            return Ok(None);
        };
        let tolerances = [
            edge.tolerance.map(crate::scalar::PositiveLength::get),
            self.widened.get(vertices[0]).copied().or(*start_tol),
            self.widened.get(vertices[1]).copied().or(*end_tol),
        ];
        let bound = curve_end_allowance(
            self.index.ir().tolerances.linear,
            &tolerances,
            self.fit(curve).map(FitTolerance::get),
            &[at_start, at_end, *start, *end],
        );
        Ok(Some(MeasuredEnds {
            at: [at_start, at_end],
            vertices: [*start, *end],
            bound,
        }))
    }

    fn comparison(
        subject: &'ir str,
        curve: &'ir crate::geometry::Curve,
        edge: Option<&'ir str>,
        vertices: [&'ir str; 2],
        measured: &MeasuredEnds,
    ) -> VertexComparison<'ir> {
        let records = ComparedRecords {
            pcurves: &[],
            others: [
                edge,
                Some(curve.id.as_str()),
                curve
                    .geometry
                    .procedural_construction()
                    .map(crate::ids::ProceduralCurveId::as_str),
                None,
            ],
        };
        let distances = [
            Point3::distance(measured.at[0], measured.vertices[0]),
            Point3::distance(measured.at[1], measured.vertices[1]),
        ];
        let mismatch = worse_mismatch(distances[0], distances[1]);
        let end = |index: usize| ComparedEnd {
            vertex: vertices[index],
            distance: distances[index],
            allowance: measured.bound,
        };
        VertexComparison {
            subject,
            records,
            carrier: ComparedCarrier::Curve(curve),
            ends: [end(0), end(1)],
            agrees: mismatch.is_finite() && mismatch <= measured.bound,
            against_use: false,
            mismatch,
        }
    }

    pub fn edge(
        &self,
        ctx: &DecodeContext<'_>,
        edge: &'ir crate::topology::Edge,
    ) -> Result<Option<VertexComparison<'ir>>, ResourceLimit> {
        let (Some(curve), Some(ends), Some(range)) = (
            edge.curve().and_then(|curve| self.curve(curve)),
            &edge.ends,
            edge.param_range(),
        ) else {
            return Ok(None);
        };
        let vertices = [ends.start.as_str(), ends.end.as_str()];
        let measured = self.measure(ctx, edge, curve, vertices, range.get())?;
        Ok(measured
            .map(|measured| Self::comparison(edge.id.as_str(), curve, None, vertices, &measured)))
    }

    pub fn coedge(
        &self,
        ctx: &DecodeContext<'_>,
        coedge: &'ir crate::topology::Coedge,
    ) -> Result<Option<VertexComparison<'ir>>, ResourceLimit> {
        let Some(use_curve) = &coedge.use_curve else {
            return Ok(None);
        };
        let (Some(curve), Some(edge)) = (
            self.curve(&use_curve.curve),
            self.index.edges(coedge.edge.as_str(), StandardIndex),
        ) else {
            return Ok(None);
        };
        let Some(ends) = &edge.ends else {
            return Ok(None);
        };
        let vertices = (coedge.sense).along([ends.start.as_str(), ends.end.as_str()]);
        let measured = self.measure(
            ctx,
            edge,
            curve,
            vertices,
            use_curve.parameter_range.endpoints(),
        )?;
        Ok(measured.map(|measured| {
            Self::comparison(
                coedge.id.as_str(),
                curve,
                Some(edge.id.as_str()),
                vertices,
                &measured,
            )
        }))
    }
}

/// The position in the edge arena of each ranged edge whose curve ends miss
/// the edge's vertices beyond the allowance of part 10, with the larger of the
/// two distances. A distance outside the finite range is a miss.
pub fn edge_curve_misses(
    ctx: &DecodeContext<'_>,
    index: &crate::index::ModelIndex<'_>,
) -> Result<Vec<(usize, f64)>, ResourceLimit> {
    let widened = BTreeMap::new();
    let comparisons = CurveEndComparisons::new(index, &widened);
    let mut misses = Vec::new();
    for (position, edge) in index.ir().geometry.edges.iter().enumerate() {
        if let Some(ends) = comparisons.edge(ctx, edge)?.filter(|ends| !ends.agrees) {
            misses.push((position, ends.mismatch));
        }
    }
    Ok(misses)
}

pub fn pcurve_image_comparisons<'ir>(
    ctx: &DecodeContext<'_>,
    index: &crate::index::ModelIndex<'ir>,
    evaluations: &ModelEvaluationPass,
    widened: &BTreeMap<String, f64>,
    workers: usize,
    mut visit: impl FnMut(VertexComparison<'ir>),
) -> Result<(), ResourceLimit> {
    const CHUNK: usize = 128;
    let ir = index.ir();
    let surface_owners = BorrowedIdentities::build(|add| {
        for surface in &ir.geometry.surfaces {
            if let Some(construction) = surface.geometry.procedural_construction() {
                add(construction.as_str(), &surface.id);
            }
        }
    });
    let procedurally_parameterized_surfaces = BorrowedIdentities::build(|add| {
        for surface in &ir.geometry.procedural_surfaces {
            if !matches!(
                surface.definition(),
                crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Subset(_)
            ) {
                if let Some(owner) = surface_owners.get_unique(surface.id.as_str()) {
                    add(owner.as_str(), ());
                }
            }
        }
    });
    let coedges = &ir.geometry.coedges;
    let shadow = ModelEvaluationPass::new();
    let charge = |pass: &ModelEvaluationPass, consumed| {
        pass.evaluate::<_, Point3>(EvaluationAdmission::Decode(ctx), |admission| {
            crate::index::IndexQuery::work(&admission, consumed, "pcurve image evaluations")?;
            Ok(())
        })
    };
    let done = window_prefix(
        ctx,
        workers,
        coedges,
        (CHUNK, 1),
        |local, chunk| {
            let work = WorkBudget::new(1 << 20);
            let mut found = Vec::new();
            compare_images(
                local,
                PassEvaluator { index, pass: &work },
                &procedurally_parameterized_surfaces,
                widened,
                chunk,
                &mut |v| found.push(v),
            )
            .ok()?;
            (!work.exhausted()).then(|| (work.consumed(), found))
        },
        |&(consumed, _)| charge(&shadow, consumed).is_ok(),
        |(consumed, found)| {
            assert!(
                charge(evaluations, consumed).is_ok(),
                "the fresh pass must admit the same prefix"
            );
            found.into_iter().for_each(&mut visit);
        },
    );
    compare_images(
        ctx,
        PassEvaluator {
            index,
            pass: evaluations,
        },
        &procedurally_parameterized_surfaces,
        widened,
        &coedges[done..],
        &mut visit,
    )
}

fn compare_images<'ir>(
    ctx: &DecodeContext<'_>,
    model: PassEvaluator<'_, 'ir, impl EvaluationWork>,
    procedurally_parameterized_surfaces: &BorrowedIdentities<'ir, ()>,
    widened: &BTreeMap<String, f64>,
    coedges: &'ir [crate::topology::Coedge],
    visit: &mut dyn FnMut(VertexComparison<'ir>),
) -> Result<(), ResourceLimit> {
    let index = model.index;
    let ir = index.ir();
    let vertices = |id: &str| {
        let (point, tolerance) = index.vertex_position(id)?;
        Some((point, widened.get(id).copied().or(*tolerance)))
    };
    for coedge in coedges {
        let Some((first_use, last_use)) = coedge.pcurves.first().zip(coedge.pcurves.last()) else {
            continue;
        };
        let (Some(first), Some(last)) = (
            index.pcurves(first_use.pcurve.as_str(), StandardIndex),
            index.pcurves(last_use.pcurve.as_str(), StandardIndex),
        ) else {
            continue;
        };
        let face = index
            .loops(coedge.owner_loop.as_str(), StandardIndex)
            .and_then(|lp| index.faces(lp.face.as_str(), StandardIndex));
        let Some(face) = face else {
            continue;
        };
        let Some(geometry) = index
            .surfaces(face.surface.as_str(), StandardIndex)
            .map(|surface| &surface.geometry)
        else {
            continue;
        };
        let procedural_only = procedurally_parameterized_surfaces.contains(face.surface.as_str());
        if procedural_only
            && !(first_use.parameter_range.is_some() && last_use.parameter_range.is_some())
        {
            continue;
        }
        let Some(edge) = index.edges(coedge.edge.as_str(), StandardIndex) else {
            continue;
        };
        let Some(ends) = &edge.ends else {
            continue;
        };
        let (Some((start, start_tol)), Some((end, end_tol))) =
            (vertices(ends.start.as_str()), vertices(ends.end.as_str()))
        else {
            continue;
        };
        let curve_geometry = match edge.curve() {
            Some(curve) => index
                .curves(curve.as_str(), StandardIndex)
                .map(|curve| &curve.geometry),
            None => None,
        };
        let in_force = tolerance_in_force(
            ir.tolerances.linear,
            &[
                edge.tolerance.map(crate::scalar::PositiveLength::get),
                start_tol,
                end_tol,
                face.tolerance.map(crate::scalar::PositiveLength::get),
            ],
        );
        let surface_fit = surface_cache_fit(index, face.surface.as_str());
        let image_fits = [
            first.fit_tolerance().map(FitTolerance::get),
            last.fit_tolerance().map(FitTolerance::get),
        ];
        let topology = [
            edge.tolerance.map(crate::scalar::PositiveLength::get),
            start_tol,
            end_tol,
            face.tolerance.map(crate::scalar::PositiveLength::get),
        ];
        let binding = binding_allowance(
            ir.tolerances.linear,
            &[
                topology[0],
                topology[1],
                topology[2],
                topology[3],
                image_fits[0],
                image_fits[1],
            ],
        );
        let compared =
            |image: Point3, (vertex, position): (&'ir str, Point3), end: usize| ComparedEnd {
                vertex,
                distance: Point3::distance(image, position),
                allowance: coincidence_allowance(
                    in_force,
                    &[image_fits[end], surface_fit],
                    magnitude(&[image, position]),
                )
                .max(binding),
            };
        let recovery_bound = binding_allowance(ir.tolerances.linear, &topology);
        // A malformed STEP export can retain a stale TRIMMED_CURVE interval
        // even though its carrier still reaches the edge vertices on another
        // interval. Check the declared interval, then recover a mapped
        // interval when the carrier needs another endpoint witness.
        let surface_context = SurfacePcurveContext {
            model,
            surface_id: &face.surface,
            geometry,
        };
        let stated_interval = first_use
            .parameter_range
            .zip(last_use.parameter_range)
            .map(|(a, b)| [a.endpoints()[0], b.endpoints()[1]]);
        let declared = if procedural_only {
            None
        } else if coedge.pcurves.len() == 1 {
            pcurve_parameter_ranges(
                ctx,
                first,
                first_use
                    .parameter_range
                    .map(crate::scalar::DirectedParameterRange::endpoints),
                edge.param_range().map(crate::scalar::FiniteVector::get),
            )?
        } else {
            let first_range = match first.stated_range_of(first_use) {
                Some(range) => Some(range),
                None => pcurve_parameter_extremes(ctx, first)?,
            };
            let last_range = match last.stated_range_of(last_use) {
                Some(range) => Some(range),
                None => pcurve_parameter_extremes(ctx, last)?,
            };
            match (first_range, last_range) {
                (Some([t0, _]), Some([_, t1])) => Some(vec![[t0, t1]]),
                _ => None,
            }
        };
        let start = (ends.start.as_str(), *start);
        let end = (ends.end.as_str(), *end);
        let mut minimum_mismatch: Option<f64> = None;
        let mut nearest: Option<[ComparedEnd<'ir>; 2]> = None;
        let mut qualified = false;
        let mut against_use = false;
        let states_interval = stated_interval.is_some();
        let mut qualifies = |ranges: &[[f64; 2]],
                             first_is_stated: bool|
         -> Result<bool, ResourceLimit> {
            for (place, &[t0, t1]) in ranges.iter().enumerate() {
                let pcurve_point = |geometry, parameter| match crate::eval::decode::pcurve_uv(
                    ctx, geometry, parameter,
                ) {
                    Ok(uv) => Ok(Some(uv.get())),
                    Err(failure) => failure.non_finite(),
                };
                let surface_point = |uv: crate::math::Point2| match model.surface_point(
                    ctx,
                    &face.surface,
                    uv.u,
                    uv.v,
                ) {
                    Ok(point) => Ok(Some(point.get())),
                    Err(failure) => failure.non_finite(),
                };
                let (Some(uv0), Some(uv1)) = (
                    pcurve_point(&first.geometry, t0)?,
                    pcurve_point(&last.geometry, t1)?,
                ) else {
                    continue;
                };
                let (Some(p0), Some(p1)) = (surface_point(uv0)?, surface_point(uv1)?) else {
                    continue;
                };
                let forward = [compared(p0, start, 0), compared(p1, end, 1)];
                let reversed = [compared(p0, end, 0), compared(p1, start, 1)];
                let [forward_mismatch, reversed_mismatch] = [forward, reversed]
                    .map(|ends| worse_mismatch(ends[0].distance, ends[1].distance));
                let mismatch = forward_mismatch.min(reversed_mismatch);
                let closer = if forward_mismatch.is_nan() || reversed_mismatch < forward_mismatch {
                    reversed
                } else {
                    forward
                };
                if minimum_mismatch.is_none_or(|minimum| {
                    minimum.is_nan() && !mismatch.is_nan() || mismatch < minimum
                }) {
                    nearest = Some(closer);
                }
                minimum_mismatch =
                    Some(minimum_mismatch.map_or(mismatch, |minimum| minimum.min(mismatch)));
                let agrees = |ends: &[ComparedEnd<'ir>; 2]| {
                    ends.iter()
                        .all(|end| end.distance.is_finite() && end.distance <= end.allowance)
                };
                if let Some(order) = EndOrder::of(agrees(&forward), agrees(&reversed)) {
                    nearest = Some(match order {
                        EndOrder::Along | EndOrder::Either => forward,
                        EndOrder::Against => reversed,
                    });
                    qualified = true;
                    against_use = first_is_stated
                        && place == 0
                        && order.sense().is_some_and(|sense| sense != coedge.sense);
                    return Ok(true);
                }
            }
            Ok(false)
        };
        if procedural_only {
            let Some(interval) = stated_interval else {
                continue;
            };
            qualifies(std::slice::from_ref(&interval), true)?;
            if !against_use {
                continue;
            }
        } else if !qualifies(declared.as_deref().unwrap_or(&[]), states_interval)? {
            let recovered = edge_pcurve_parameter_ranges(
                ctx,
                &surface_context,
                curve_geometry,
                [start.1, end.1],
                first,
                last,
                recovery_bound,
            )?;
            qualifies(recovered.as_deref().unwrap_or(&[]), false)?;
        }
        let (Some(mismatch), Some(ends)) = (minimum_mismatch, nearest) else {
            continue;
        };
        let records = ComparedRecords {
            pcurves: &coedge.pcurves,
            others: [
                Some(edge.id.as_str()),
                Some(face.id.as_str()),
                Some(face.surface.as_str()),
                geometry
                    .procedural_construction()
                    .map(crate::ids::ProceduralSurfaceId::as_str),
            ],
        };
        visit(VertexComparison {
            subject: coedge.id.as_str(),
            records,
            carrier: ComparedCarrier::Surface(face.surface.as_str(), geometry),
            ends,
            agrees: qualified,
            against_use,
            mismatch,
        });
    }
    Ok(())
}

fn pcurve_parameter_ranges(
    ctx: &DecodeContext<'_>,
    pcurve: &crate::geometry::pcurve::Pcurve,
    pcurve_range: Option<[f64; 2]>,
    edge_range: Option<[f64; 2]>,
) -> Result<Option<Vec<[f64; 2]>>, ResourceLimit> {
    let mut ranges = Vec::new();
    if let Some(range) = pcurve_range.or(pcurve
        .parameter_range()
        .map(crate::scalar::FiniteVector::get))
    {
        ranges.push(range);
    }
    if let Some([start, end]) = edge_range {
        ranges.extend([[start, end], [-start, -end]]);
    }
    ranges.extend(pcurve_parameter_extremes(ctx, pcurve)?);
    if !ranges.is_empty() {
        if let Some(domain) = pcurve.geometry.parameter_domain(ctx)? {
            ranges.push(domain.endpoints());
        }
    }
    Ok((!ranges.is_empty()).then_some(ranges))
}

struct SurfacePcurveContext<'index, 'model, P> {
    model: PassEvaluator<'index, 'model, P>,
    surface_id: &'index crate::ids::SurfaceId,
    geometry: &'index SurfaceGeometry,
}

fn edge_pcurve_parameter_ranges(
    ctx: &DecodeContext<'_>,
    context: &SurfacePcurveContext<'_, '_, impl EvaluationWork>,
    curve_geometry: Option<&crate::geometry::CurveGeometry>,
    endpoints: [Point3; 2],
    first: &crate::geometry::pcurve::Pcurve,
    last: &crate::geometry::pcurve::Pcurve,
    tolerance: f64,
) -> Result<Option<Vec<[f64; 2]>>, ResourceLimit> {
    let [start, end] = endpoints;
    let mut start_parameters = Vec::new();
    for seed in pcurve_parameter_seeds_on_surface(ctx, context, first)? {
        if let Some(parameter) = mapped_pcurve_parameter_near_point(
            ctx,
            context,
            &first.geometry,
            start,
            seed,
            tolerance,
        )? {
            start_parameters.push(parameter);
        }
    }
    let start_parameters = unique(start_parameters, Some);
    let mut end_parameters = Vec::new();
    for seed in pcurve_parameter_seeds_on_surface(ctx, context, last)? {
        if let Some(parameter) =
            mapped_pcurve_parameter_near_point(ctx, context, &last.geometry, end, seed, tolerance)?
        {
            end_parameters.push(parameter);
        }
    }
    let end_parameters = unique(end_parameters, Some);
    let ranges = parameter_pairs(&start_parameters, &end_parameters);
    if !ranges.is_empty() {
        return Ok(Some(ranges));
    }
    drop(ranges);
    drop(start_parameters);
    drop(end_parameters);
    let Some(curve_geometry) = curve_geometry else {
        return Ok(None);
    };
    if !matches!(
        curve_geometry,
        crate::geometry::CurveGeometry::Solved(solved) if solved.stated_line() == Some(false)
    ) {
        return Ok(None);
    }
    let mut seeds = pcurve_parameter_seeds_on_surface(ctx, context, first)?;
    seeds.extend(pcurve_parameter_seeds_on_surface(ctx, context, last)?);
    let mut start_parameters = Vec::new();
    for seed in &seeds {
        if let Some(parameter) =
            curve_parameter_near_point(ctx, curve_geometry, start, tolerance, seed.get())?
        {
            start_parameters.push(parameter);
        }
    }
    let start_parameters = unique(start_parameters, Some);
    let mut end_parameters = Vec::new();
    for seed in &seeds {
        if let Some(parameter) =
            curve_parameter_near_point(ctx, curve_geometry, end, tolerance, seed.get())?
        {
            end_parameters.push(parameter);
        }
    }
    let end_parameters = unique(end_parameters, Some);
    let ranges = parameter_pairs(&start_parameters, &end_parameters);
    Ok((!ranges.is_empty()).then_some(ranges))
}

fn parameter_pairs(starts: &[FiniteReal], ends: &[FiniteReal]) -> Vec<[f64; 2]> {
    let mut pairs = Vec::new();
    for start in starts {
        for end in ends {
            pairs.push([start.get(), end.get()]);
        }
    }
    pairs
}

fn mapped_pcurve_parameter_near_point(
    ctx: &DecodeContext<'_>,
    context: &SurfacePcurveContext<'_, '_, impl EvaluationWork>,
    pcurve_geometry: &PcurveGeometry,
    target: Point3,
    seed: FiniteReal,
    tolerance: f64,
) -> Result<Option<FiniteReal>, ResourceLimit> {
    if !tolerance.is_finite() || tolerance < 0.0 {
        return Ok(None);
    }
    let solved = matches!(context.geometry, SurfaceGeometry::Solved(_));
    let foot = pcurve_foot(
        ctx,
        pcurve_geometry,
        target,
        seed,
        tolerance,
        |uv| {
            finite_or_refusal(if solved {
                crate::eval::decode::surface_point(ctx, context.geometry, uv.u, uv.v)
            } else {
                context
                    .model
                    .surface_point(ctx, context.surface_id, uv.u, uv.v)
            })
        },
        |uv| {
            finite_or_refusal(if solved {
                crate::eval::surface_partials(ctx, context.geometry, uv.u, uv.v)
            } else {
                context
                    .model
                    .surface_partials(ctx, context.surface_id, uv.u, uv.v)
            })
        },
    )?;
    Ok(foot
        .filter(|foot| foot.distance <= tolerance)
        .map(|foot| foot.parameters[0]))
}

fn unique<T>(
    values: impl IntoIterator<Item = T>,
    mut project: impl FnMut(T) -> Option<FiniteReal>,
) -> Vec<FiniteReal> {
    let mut unique = Vec::new();
    for value in values {
        let Some(value) = project(value) else {
            continue;
        };
        let mut present = false;
        for candidate in &unique {
            if *candidate == value {
                present = true;
                break;
            }
        }
        if !present {
            unique.push(value);
        }
    }
    unique
}

fn pcurve_parameter_seeds(
    ctx: &DecodeContext<'_>,
    pcurve: &crate::geometry::pcurve::Pcurve,
) -> Result<Vec<f64>, ResourceLimit> {
    let mut seeds = Vec::new();
    seeds.push(0.0);
    if let Some(range) = pcurve.parameter_range() {
        seeds.extend(range.get());
    }
    let domain = pcurve.geometry.parameter_domain(ctx)?;
    if let Some(domain) = domain {
        let [start, end] = domain.endpoints();
        seeds.extend([start, start.midpoint(end), end]);
    }
    let domain_bounds = domain.map(crate::scalar::IncreasingParameterInterval::endpoints);
    let mut current = &pcurve.geometry;
    loop {
        match current {
            PcurveGeometry::Transformed(placed) => current = placed.basis(),
            PcurveGeometry::Trimmed(trimmed) => current = trimmed.basis(),
            PcurveGeometry::Offset(offset) => current = offset.basis(),
            PcurveGeometry::Nurbs { nurbs } => {
                push_knot_span_midpoints(nurbs.knots(), domain_bounds, &mut seeds);
                break;
            }
            PcurveGeometry::PolarNurbs { nurbs } => {
                push_knot_span_midpoints(nurbs.knots(), domain_bounds, &mut seeds);
                break;
            }
            _ => break,
        }
    }
    Ok(seeds)
}

fn push_knot_span_midpoints(knots: &[f64], domain: Option<[f64; 2]>, seeds: &mut Vec<f64>) {
    // resource-cap: MAX_SPAN_SEEDS = N
    const MAX_SPAN_SEEDS: usize = 128;
    let Some(last) = knots.len().checked_sub(1) else {
        return;
    };
    let span_midpoints = || {
        crate::geometry::nurbs::nonzero_knot_spans(knots, 0, last)
            .into_iter()
            .flatten()
            .filter_map(|(_, [a, b])| {
                let [lo, hi] = match domain {
                    Some([d0, d1]) => [a.max(d0), b.min(d1)],
                    None => [a, b],
                };
                (lo < hi).then(|| lo.midpoint(hi))
            })
    };
    let count = span_midpoints().count();
    if count <= MAX_SPAN_SEEDS {
        seeds.extend(span_midpoints());
    } else {
        let mut iter = span_midpoints();
        let mut seen = 0;
        for i in 0..MAX_SPAN_SEEDS {
            let target = i * (count - 1) / (MAX_SPAN_SEEDS - 1);
            if let Some(mid) = iter.nth(target - seen) {
                seeds.push(mid);
                seen = target + 1;
            }
        }
    }
}

fn pcurve_parameter_seeds_on_surface(
    ctx: &DecodeContext<'_>,
    context: &SurfacePcurveContext<'_, '_, impl EvaluationWork>,
    pcurve: &crate::geometry::pcurve::Pcurve,
) -> Result<Vec<FiniteReal>, ResourceLimit> {
    let mut seeds = pcurve_parameter_seeds(ctx, pcurve)?;
    let Some((origin, direction)) = pcurve.geometry.line_parameters(ctx)? else {
        return Ok(unique(seeds, FiniteReal::new));
    };
    if direction.u != 0.0
        && matches!(
            context.geometry.solved(),
            Some(SolvedSurfaceGeometry::Cylinder(_) | SolvedSurfaceGeometry::Cone(_))
        )
    {
        let quarter_turn = std::f64::consts::FRAC_PI_2 / direction.u;
        seeds.extend([quarter_turn, -quarter_turn]);
    }
    let domains = match context.geometry.solved() {
        Some(geometry) => solved_surface_parameter_domains(ctx, geometry)?,
        None => None,
    };
    let Some([[u_lower, u_upper], [v_lower, v_upper]]) = domains else {
        return Ok(unique(seeds, FiniteReal::new));
    };
    for boundary in [u_lower, u_lower.midpoint(u_upper), u_upper] {
        if direction.u != 0.0 {
            seeds.push((boundary - origin.u) / direction.u);
        }
    }
    for boundary in [v_lower, v_lower.midpoint(v_upper), v_upper] {
        if direction.v != 0.0 {
            seeds.push((boundary - origin.v) / direction.v);
        }
    }
    Ok(unique(seeds, FiniteReal::new))
}

fn solved_surface_parameter_domains(
    ctx: &DecodeContext<'_>,
    geometry: &SolvedSurfaceGeometry,
) -> Result<Option<[[f64; 2]; 2]>, ResourceLimit> {
    let _depth = ctx.enter_nested_limit("surface parameter domain nesting")?;

    Ok(match geometry {
        SolvedSurfaceGeometry::Nurbs(surface) => {
            let u_count = surface.u_count();
            let v_count = surface.v_count();
            match (
                nurbs_pcurve_parameter_domain(surface.u_degree(), surface.u_knots(), u_count),
                nurbs_pcurve_parameter_domain(surface.v_degree(), surface.v_knots(), v_count),
            ) {
                (Some(u), Some(v)) => Some([u.endpoints(), v.endpoints()]),
                _ => None,
            }
        }
        SolvedSurfaceGeometry::Transformed(placed) => {
            solved_surface_parameter_domains(ctx, placed.basis())?
        }
        SolvedSurfaceGeometry::Plane(_)
        | SolvedSurfaceGeometry::Cylinder(_)
        | SolvedSurfaceGeometry::Cone(_)
        | SolvedSurfaceGeometry::Sphere(_)
        | SolvedSurfaceGeometry::Torus(_)
        | SolvedSurfaceGeometry::Polygonal(_)
        | SolvedSurfaceGeometry::Unknown { .. } => None,
    })
}

fn pcurve_parameter_extremes(
    ctx: &DecodeContext<'_>,
    pcurve: &crate::geometry::pcurve::Pcurve,
) -> Result<Option<[f64; 2]>, ResourceLimit> {
    match pcurve
        .parameter_range()
        .map(crate::scalar::FiniteVector::get)
    {
        Some(range) => Ok(Some(range)),
        None => pcurve.geometry.trim_range(ctx),
    }
}

#[cfg(test)]
mod tests;
