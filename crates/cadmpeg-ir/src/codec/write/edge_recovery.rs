// SPDX-License-Identifier: Apache-2.0
//! Recover edge carriers from retained coedge geometry for semantic writers.

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, ResourceLimit, WorkBudget};

use super::approximation::Approximator;
use crate::document::CadIr;
use crate::eval::admission::EvaluationAdmission;
use crate::eval::composition_bounds::CompositionBound;
use crate::eval::end_order::EndMisses;
use crate::eval::{
    decode, finite_or_refusal, model_curve_point_by_id, model_surface_point_by_id,
    nurbs_curve_parameter_domain, nurbs_pcurve_parameter_domain, surface_isocurve,
    EvaluationFailure,
};
use crate::geometry::analytic::CircleCurve;
use crate::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use crate::geometry::nurbs::{NurbsCurve, NurbsPoles3, SurfaceParameterAxis};
use crate::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry};
use crate::geometry::procedural_curves::{
    DirectedParameterRange, ProceduralCurveDefinition, SupportPcurve,
};
use crate::geometry::surface_curves::SurfaceCurveFamily;
use crate::geometry::{
    Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry, SolvedSurfaceGeometry,
};
use crate::ids::{CurveId, EdgeId, ProceduralCurveId, SurfaceId};
use crate::index::{FastBuildHasher, ModelIndex, StandardIndex};
use crate::math::{Point2, Point3, Vector3};
use crate::report::loss::LossNote;
use crate::scalar::FiniteReal;
use crate::topology::{Coedge, Edge, EdgeCarrier, PcurveUse, Sense};

// resource-cap: MAX_RECOVERY_WORK = N
const MAX_RECOVERY_WORK: usize = 1 << 26;
const AGREEMENT_PARAMETERS: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];

struct RecoveryEvaluation<'c> {
    context: &'c DecodeContext<'c>,
    work: WorkBudget,
    refusal: Cell<Option<ResourceLimit>>,
}

impl RecoveryEvaluation<'_> {
    fn evaluate<T, R>(
        &self,
        run: impl for<'slice> FnOnce(
            EvaluationAdmission<'slice, 'slice>,
        ) -> Result<T, EvaluationFailure<R>>,
    ) -> Option<T> {
        if self.refusal.get().is_some() {
            return None;
        }
        match finite_or_refusal(
            EvaluationAdmission::Write(self.context).within_work_slice(&self.work, run),
        ) {
            Ok(value) => value,
            Err(limit) => {
                self.refusal.set(Some(limit));
                None
            }
        }
    }
}

struct PcurveCandidate<'a> {
    geometry: &'a PcurveGeometry,
    surface: SurfaceId,
    range: [f64; 2],
}

/// The recovered edges that rest on samples.
#[derive(Debug, Clone, PartialEq)]
pub struct SampledRecovery {
    /// Edges whose different coedge curves agreed only at sampled parameters.
    pub agreements: Vec<EdgeId>,
    /// Edges recovered as sampled B-splines.
    pub fits: Vec<EdgeId>,
    /// Maximum sampled fit residual in the document's length unit.
    pub residual_limit: f64,
}

impl SampledRecovery {
    fn none(residual_limit: f64) -> Self {
        Self {
            agreements: Vec::new(),
            fits: Vec::new(),
            residual_limit,
        }
    }

    /// Drops each edge that `keeps` refuses.
    pub fn retain(&mut self, keeps: impl Fn(&EdgeId) -> bool) {
        self.agreements.retain(&keeps);
        self.fits.retain(&keeps);
    }

    /// The losses of the sampled edges. `agreed` and `fitted` give the codec's codes.
    pub fn losses(
        &self,
        agreed: impl FnOnce(String) -> LossNote,
        fitted: impl FnOnce(String) -> LossNote,
    ) -> Vec<LossNote> {
        let mut losses = Vec::new();
        if !self.agreements.is_empty() {
            losses.push(agreed(format!(
                "{} recovered edge(s) have coedge curves compared at five parameters; agreement between samples is not established",
                self.agreements.len()
            )));
        }
        if !self.fits.is_empty() {
            losses.push(fitted(format!(
                "{} recovered edge(s) were fitted as B-splines with sampled residual at most {} model length units",
                self.fits.len(),
                self.residual_limit
            )));
        }
        losses
    }
}

/// A working export document and its recovered edges.
pub struct EdgeRecovery<'a> {
    /// The original document or a recovered working copy.
    pub document: Cow<'a, CadIr>,
    /// Edges whose missing curves were recovered.
    pub recovered_edges: HashSet<EdgeId>,
    /// The edges among them that rest on samples.
    pub sampled: SampledRecovery,
}

enum Recovery {
    Existing {
        curve: CurveId,
        range: [f64; 2],
    },
    Solved {
        geometry: SolvedCurveGeometry,
        range: [f64; 2],
    },
    Procedural {
        geometry: PcurveGeometry,
        surface: SurfaceId,
        range: [f64; 2],
    },
}

/// Borrow the input when no edge carrier can be recovered; otherwise return a
/// working document with carriers derived from its coedge geometry.
///
/// The source document and its retained bytes are not changed. Evaluations
/// nest under `context`, whose limits are the encode's.
pub fn recover_edge_curves<'a>(
    ir: &'a CadIr,
    context: &DecodeContext<'_>,
) -> Result<EdgeRecovery<'a>, ResourceLimit> {
    recover_with_workers(ir, context, cadmpeg_core::parallelism())
}

fn recover_with_workers<'a>(
    ir: &'a CadIr,
    context: &DecodeContext<'_>,
    workers: usize,
) -> Result<EdgeRecovery<'a>, ResourceLimit> {
    let residual_limit = Approximator::new(ir, context).residual_limit();
    if !ir
        .geometry
        .edges
        .iter()
        .any(|edge| edge.curve().is_none() && has_distinct_ends(edge))
    {
        return Ok(EdgeRecovery {
            document: Cow::Borrowed(ir),
            recovered_edges: HashSet::new(),
            sampled: SampledRecovery::none(residual_limit),
        });
    }
    let index = ModelIndex::build(ir);
    let work = RecoveryEvaluation {
        context,
        work: WorkBudget::new(MAX_RECOVERY_WORK),
        refusal: Cell::new(None),
    };
    let mut uses: HashMap<&str, Vec<&Coedge>, FastBuildHasher> = HashMap::default();
    for coedge in &ir.geometry.coedges {
        uses.entry(coedge.edge.as_str()).or_default().push(coedge);
    }
    let candidates: Vec<_> = ir
        .geometry
        .edges
        .iter()
        .enumerate()
        .filter(|(_, edge)| edge.curve().is_none() && has_distinct_ends(edge))
        .collect();
    let recover = |edge: &Edge, work: &RecoveryEvaluation<'_>| {
        let coedges = uses.get(edge.id.as_str())?;
        let (start, end, tolerance) = endpoints(edge, &index, ir)?;
        if start.distance(end) <= tolerance {
            return None;
        }
        if coedges.iter().all(|coedge| coedge.pcurves.is_empty()) {
            return existing_curve(coedges, start, end, tolerance, &index, work)
                .map(|r| (false, r));
        }
        let (candidate, mut sampled) =
            pcurve_candidate(coedges, start, end, tolerance, &index, work)?;
        if coedges.iter().any(|coedge| coedge.use_curve.is_some()) {
            if !coedge_curves_agree(&candidate, coedges, start, end, tolerance, &index, work) {
                return None;
            }
            sampled = true;
        }
        let fit_limit = edge
            .tolerance
            .map_or(residual_limit, crate::scalar::PositiveLength::get);
        let composition = match exact_curve(&candidate, &index, work) {
            Some((geometry, range)) => Composition::Solved(geometry, range),
            None => certified_composition(&candidate, fit_limit, &index, work),
        };
        let recovery = match composition {
            Composition::Solved(geometry, range) => Recovery::Solved { geometry, range },
            Composition::Unbounded => Recovery::Procedural {
                geometry: candidate.geometry.clone(),
                surface: candidate.surface,
                range: candidate.range,
            },
            Composition::Refused => return None,
        };
        Some((sampled, recovery))
    };
    let pool = std::sync::Arc::new(cadmpeg_core::decode::AtomicWorkPool::new(
        MAX_RECOVERY_WORK,
        workers,
    ));
    let forks = context.fork_each(workers, &candidates, |ctx, &(_, edge)| {
        let local = RecoveryEvaluation {
            context: ctx,
            work: WorkBudget::drawing_from(&pool, MAX_RECOVERY_WORK),
            refusal: Cell::new(None),
        };
        let result = recover(edge, &local);
        (!local.work.exhausted() && local.refusal.get().is_none())
            .then(|| (local.work.consumed(), result))
    });
    let mut recovered = Vec::new();
    let mut committed = 0;
    for (&(ordinal, _), fork) in candidates.iter().zip(forks) {
        let (cost, _) = &fork.value;
        if *cost > work.work.remaining() || !context.commit_fork(&fork) {
            break;
        }
        let charged = work.work.charge_by(*cost);
        debug_assert!(charged);
        if let (_, Some((sampled, recovery))) = fork.value {
            recovered.push((ordinal, sampled, recovery));
        }
        committed += 1;
    }
    for &(ordinal, edge) in &candidates[committed..] {
        if let Some((sampled, recovery)) = recover(edge, &work) {
            recovered.push((ordinal, sampled, recovery));
        }
    }
    if let Some(limit) = work.refusal.get() {
        return Err(limit);
    }
    if recovered.is_empty() {
        return Ok(EdgeRecovery {
            document: Cow::Borrowed(ir),
            recovered_edges: HashSet::new(),
            sampled: SampledRecovery::none(residual_limit),
        });
    }
    let mut document = ir.clone();
    let mut generated = HashSet::new();
    let mut counter = 0usize;
    let mut sampled_agreements = Vec::new();
    let mut fitted_candidates = Vec::new();
    for (ordinal, sampled, recovery) in recovered {
        let mut fit_construction = None;
        let (curve, range, geometry) = match recovery {
            Recovery::Existing { curve, range } => (curve, range, None),
            Recovery::Solved { geometry, range } => {
                let Some(id) = unique_id(&index, &mut generated, &mut counter, "curve") else {
                    continue;
                };
                let Ok(id) = CurveId::mint(id) else { continue };
                (id, range, Some(CurveGeometry::Solved(geometry)))
            }
            Recovery::Procedural {
                geometry,
                surface,
                range,
            } => {
                let Some(id) = unique_id(&index, &mut generated, &mut counter, "curve") else {
                    continue;
                };
                let Ok(curve_id) = CurveId::mint(id) else {
                    continue;
                };
                let Some(id) = unique_id(&index, &mut generated, &mut counter, "construction")
                else {
                    continue;
                };
                let Ok(construction_id) = ProceduralCurveId::mint(id) else {
                    continue;
                };
                let Ok(range) = DirectedParameterRange::new(range) else {
                    continue;
                };
                let Ok(context) = IntcurveSupportContext::without_discontinuities(
                    [
                        IntcurveSupportSide {
                            surface: Some(surface),
                            pcurve: Some(SupportPcurve::new(geometry, Some(range))),
                        },
                        IntcurveSupportSide {
                            surface: None,
                            pcurve: None,
                        },
                    ],
                    [0.0, 1.0],
                ) else {
                    continue;
                };
                document
                    .geometry
                    .procedural_curves
                    .push(ProceduralCurve::new(
                        construction_id.clone(),
                        ProceduralCurveDefinition::SurfaceCurve {
                            family: SurfaceCurveFamily::Parametric {
                                context,
                                tail: None,
                            },

                            fit_tolerance: None,
                        },
                    ));
                fit_construction = Some(construction_id.clone());
                (
                    curve_id,
                    [0.0, 1.0],
                    Some(CurveGeometry::Procedural {
                        construction: construction_id,
                        cache: None,
                    }),
                )
            }
        };
        if let Some(geometry) = geometry {
            let curve_index = document.geometry.curves.len();
            document.geometry.curves.push(Curve {
                id: curve.clone(),
                geometry,
                parameter_range: None,
                source_object: None,
            });
            if let Some(construction) = fit_construction {
                fitted_candidates.push((ordinal, curve_index, curve.clone(), construction));
            }
        }
        if let Ok(carrier) = EdgeCarrier::new(Some(curve), Some(range)) {
            document.geometry.edges[ordinal].carrier = carrier;
            if sampled {
                sampled_agreements.push(document.geometry.edges[ordinal].id.clone());
            }
        }
    }
    let (fits, refusal) = {
        let mut approximator = Approximator::new(&document, context);
        let sampled: Vec<_> = fitted_candidates
            .iter()
            .filter(|(ordinal, _, _, _)| document.geometry.edges[*ordinal].tolerance.is_none())
            .map(|(_, _, curve, _)| curve.as_str())
            .collect();
        if sampled.len() > 1 {
            approximator.fit_curves_ahead(&[], &sampled);
        }
        let fits = fitted_candidates
            .iter()
            .map(|(ordinal, _, curve, _)| {
                if approximator.resource_limit().is_some() {
                    None
                } else {
                    match document.geometry.edges[*ordinal].tolerance {
                        Some(tolerance) => {
                            approximator.curve_with_residual_limit(curve.as_str(), tolerance)
                        }
                        None => approximator.curve(curve.as_str()),
                    }
                }
            })
            .collect::<Vec<_>>();
        (fits, approximator.resource_limit())
    };
    if let Some(limit) = refusal {
        return Err(limit);
    }
    let mut residual_limit = residual_limit;
    let mut sampled_fits = Vec::new();
    let mut failed_curves = HashSet::new();
    let mut failed_edges = HashSet::new();
    let mut constructions = HashSet::new();
    for ((ordinal, curve_index, curve_id, construction_id), fit) in
        fitted_candidates.into_iter().zip(fits)
    {
        constructions.insert(construction_id);
        if let (Some(geometry), Some(curve)) = (fit, document.geometry.curves.get_mut(curve_index))
        {
            curve.geometry = CurveGeometry::Solved(geometry);
            if let Some(tolerance) = document.geometry.edges[ordinal].tolerance {
                residual_limit = residual_limit.max(tolerance.get());
            }
            sampled_fits.push(document.geometry.edges[ordinal].id.clone());
        } else {
            document.geometry.edges[ordinal].carrier = ir.geometry.edges[ordinal].carrier.clone();
            failed_curves.insert(curve_id);
            failed_edges.insert(document.geometry.edges[ordinal].id.clone());
        }
    }
    document
        .geometry
        .curves
        .retain(|curve| !failed_curves.contains(&curve.id));
    document
        .geometry
        .procedural_curves
        .retain(|curve| !constructions.contains(&curve.id));
    sampled_agreements.retain(|edge| !failed_edges.contains(edge));
    let recovered_edges = document
        .geometry
        .edges
        .iter()
        .zip(&ir.geometry.edges)
        .filter_map(|(edge, original)| {
            (original.curve().is_none() && edge.curve().is_some()).then_some(edge.id.clone())
        })
        .collect::<HashSet<_>>();
    for coedge in &mut document.geometry.coedges {
        if !recovered_edges.contains(&coedge.edge) {
            continue;
        }
        let Some(edge) = index.edges(coedge.edge.as_str(), StandardIndex) else {
            continue;
        };
        let Some((start, end, _)) = endpoints(edge, &index, ir) else {
            continue;
        };
        let Some(face) = index
            .loops(coedge.owner_loop.as_str(), StandardIndex)
            .and_then(|lp| index.faces(lp.face.as_str(), StandardIndex))
        else {
            continue;
        };
        for use_ in &mut coedge.pcurves {
            if use_.parameter_range.is_some() {
                continue;
            }
            let Some(pcurve) = index.pcurves(use_.pcurve.as_str(), StandardIndex) else {
                continue;
            };
            use_.parameter_range = pcurve_range(use_, pcurve, &face.surface, start, end, &index)
                .and_then(|range| DirectedParameterRange::new(range).ok());
        }
    }
    Ok(EdgeRecovery {
        document: Cow::Owned(document),
        recovered_edges,
        sampled: SampledRecovery {
            agreements: sampled_agreements,
            fits: sampled_fits,
            residual_limit,
        },
    })
}

fn unique_id(
    index: &ModelIndex<'_>,
    generated: &mut HashSet<String>,
    counter: &mut usize,
    kind: &str,
) -> Option<String> {
    loop {
        let id = format!("cadmpeg:export:{kind}#{counter}");
        *counter = counter.checked_add(1)?;
        if !index.contains(&id, StandardIndex) && generated.insert(id.clone()) {
            return Some(id);
        }
    }
}

fn has_distinct_ends(edge: &Edge) -> bool {
    edge.ends
        .as_ref()
        .is_some_and(|ends| ends.start != ends.end)
}

fn endpoints(edge: &Edge, index: &ModelIndex<'_>, ir: &CadIr) -> Option<(Point3, Point3, f64)> {
    let ends = edge.ends.as_ref()?;
    let start = index.vertices(ends.start.as_str(), StandardIndex)?;
    let end = index.vertices(ends.end.as_str(), StandardIndex)?;
    let first = index
        .points(start.point.as_str(), StandardIndex)?
        .position()
        .get();
    let last = index
        .points(end.point.as_str(), StandardIndex)?
        .position()
        .get();
    let mut tolerance = ir.tolerances.linear.get();
    for value in [edge.tolerance, start.tolerance, end.tolerance]
        .into_iter()
        .flatten()
    {
        tolerance = tolerance.max(value.get());
    }
    Some((first, last, tolerance))
}

fn existing_curve(
    coedges: &[&Coedge],
    start: Point3,
    end: Point3,
    tolerance: f64,
    index: &ModelIndex<'_>,
    work: &RecoveryEvaluation<'_>,
) -> Option<Recovery> {
    let mut uses = coedges
        .iter()
        .filter_map(|coedge| coedge.use_curve.as_ref());
    let first_use = uses.next()?;
    if uses.any(|use_| use_ != first_use) {
        return None;
    }
    let curve = index.curves(first_use.curve.as_str(), StandardIndex)?;
    let range = first_use.parameter_range.endpoints();
    let at = |t| {
        work.evaluate(|admission| model_curve_point_by_id(admission, index, &curve.id, t))
            .map(crate::units::FinitePoint3::get)
    };
    let (first, last) = (at(range[0])?, at(range[1])?);
    match edge_direction([first, last], [start, end], tolerance)? {
        Sense::Forward => Some(Recovery::Existing {
            curve: first_use.curve.clone(),
            range,
        }),
        Sense::Reversed => {
            let mut geometry = curve.geometry.solved()?.clone();
            match &mut geometry {
                SolvedCurveGeometry::Line(line) => line.reverse_parameterization(),
                SolvedCurveGeometry::Circle(circle) => circle.reverse_parameterization(),
                SolvedCurveGeometry::Ellipse(ellipse) => ellipse.reverse_parameterization(),
                SolvedCurveGeometry::Nurbs(nurbs) => nurbs.reverse_parameterization(),
                _ => return None,
            }
            Some(Recovery::Solved {
                geometry,
                range: [-range[1], -range[0]],
            })
        }
    }
}

/// The direction in which a range runs along the edge, where exactly one order
/// of its ends meets the vertices.
fn edge_direction(images: [Point3; 2], ends: [Point3; 2], tolerance: f64) -> Option<Sense> {
    EndMisses::new(images, ends).within(tolerance)?.sense()
}

fn candidate_point(
    candidate: &PcurveCandidate<'_>,
    fraction: f64,
    index: &ModelIndex<'_>,
    work: &RecoveryEvaluation<'_>,
) -> Option<Point3> {
    let t = candidate.range[0] * (1.0 - fraction) + candidate.range[1] * fraction;
    let uv = work
        .evaluate(|admission| decode::pcurve_uv(admission, candidate.geometry, t))?
        .get();
    work.evaluate(|admission| {
        model_surface_point_by_id(admission, index, &candidate.surface, uv.u, uv.v)
    })
    .map(crate::units::FinitePoint3::get)
}

fn coedge_curves_agree(
    candidate: &PcurveCandidate<'_>,
    coedges: &[&Coedge],
    start: Point3,
    end: Point3,
    tolerance: f64,
    index: &ModelIndex<'_>,
    work: &RecoveryEvaluation<'_>,
) -> bool {
    for use_ in coedges
        .iter()
        .filter_map(|coedge| coedge.use_curve.as_ref())
    {
        let Some(curve) = index.curves(use_.curve.as_str(), StandardIndex) else {
            return false;
        };
        let mut range = use_.parameter_range.endpoints();
        let at = |t| {
            work.evaluate(|admission| model_curve_point_by_id(admission, index, &curve.id, t))
                .map(crate::units::FinitePoint3::get)
        };
        let (Some(first), Some(last)) = (at(range[0]), at(range[1])) else {
            return false;
        };
        match edge_direction([first, last], [start, end], tolerance) {
            Some(Sense::Forward) => {}
            Some(Sense::Reversed) => range.swap(0, 1),
            None => return false,
        }
        for fraction in AGREEMENT_PARAMETERS {
            let parameter = range[0] * (1.0 - fraction) + range[1] * fraction;
            let (Some(source), Some(lifted)) = (
                at(parameter),
                candidate_point(candidate, fraction, index, work),
            ) else {
                return false;
            };
            if source.distance(lifted) > tolerance {
                return false;
            }
        }
    }
    true
}

fn pcurve_candidate<'a>(
    coedges: &[&'a Coedge],
    start: Point3,
    end: Point3,
    tolerance: f64,
    index: &'a ModelIndex<'a>,
    work: &RecoveryEvaluation<'_>,
) -> Option<(PcurveCandidate<'a>, bool)> {
    let mut chosen: Option<PcurveCandidate<'_>> = None;
    let mut sampled = false;
    for coedge in coedges {
        if coedge.pcurves.is_empty() {
            continue;
        }
        let [use_] = coedge.pcurves.as_slice() else {
            return None;
        };
        let pcurve = index.pcurves(use_.pcurve.as_str(), StandardIndex)?;
        let lp = index.loops(coedge.owner_loop.as_str(), StandardIndex)?;
        let face = index.faces(lp.face.as_str(), StandardIndex)?;
        let range = pcurve_range(use_, pcurve, &face.surface, start, end, index)?;
        if range[0] == range[1] {
            return None;
        }
        let mut candidate = PcurveCandidate {
            geometry: &pcurve.geometry,
            surface: face.surface.clone(),
            range,
        };
        let first = candidate_point(&candidate, 0.0, index, work)?;
        let last = candidate_point(&candidate, 1.0, index, work)?;
        if edge_direction([first, last], [start, end], tolerance)? == Sense::Reversed {
            candidate.range.swap(0, 1);
        }
        if let Some(previous) = &chosen {
            if previous.surface == candidate.surface
                && previous.geometry == candidate.geometry
                && previous.range == candidate.range
            {
                continue;
            }
            for fraction in AGREEMENT_PARAMETERS {
                if candidate_point(previous, fraction, index, work)?
                    .distance(candidate_point(&candidate, fraction, index, work)?)
                    > tolerance
                {
                    return None;
                }
            }
            sampled = true;
        } else {
            chosen = Some(candidate);
        }
    }
    chosen.map(|candidate| (candidate, sampled))
}

fn pcurve_range(
    use_: &PcurveUse,
    pcurve: &Pcurve,
    surface: &SurfaceId,
    start: Point3,
    end: Point3,
    index: &ModelIndex<'_>,
) -> Option<[f64; 2]> {
    pcurve
        .range_of(use_)
        .or_else(|| planar_line_range(&pcurve.geometry, surface, start, end, index))
}

fn planar_line_range(
    geometry: &PcurveGeometry,
    surface: &SurfaceId,
    start: Point3,
    end: Point3,
    index: &ModelIndex<'_>,
) -> Option<[f64; 2]> {
    let PcurveGeometry::Line(line) = geometry else {
        return None;
    };
    let surface = index.surfaces(surface.as_str(), StandardIndex)?;
    let Some(SolvedSurfaceGeometry::Plane(plane)) = surface.geometry.solved() else {
        return None;
    };
    let origin = plane.origin().get();
    let u = *plane.frame().reference().as_raw();
    let v = plane.frame().axis().as_raw().cross(u);
    let line_origin = line.origin().as_raw();
    let direction = line.direction().as_raw();
    let parameter = |point: Point3| {
        let offset = Vector3::new(point.x - origin.x, point.y - origin.y, point.z - origin.z);
        if direction.u.abs() >= direction.v.abs() {
            (offset.dot(u) - line_origin.u) / direction.u
        } else {
            (offset.dot(v) - line_origin.v) / direction.v
        }
    };
    let range = [parameter(start), parameter(end)];
    (range[0].is_finite() && range[1].is_finite() && range[0] != range[1]).then_some(range)
}

// resource-cap: MAX_CERTIFIED_SPANS = N
const MAX_CERTIFIED_SPANS: usize = 4096;

/// A pcurve lifted onto its surface as an edge carrier.
enum Composition {
    /// A carrier that is exact or within the fit limit everywhere.
    Solved(SolvedCurveGeometry, [f64; 2]),
    /// No spline within the fit limit fits the span or work caps.
    Refused,
    /// No continuous bound exists for this composition.
    Unbounded,
}

fn certified_composition(
    candidate: &PcurveCandidate<'_>,
    tolerance: f64,
    index: &ModelIndex<'_>,
    work: &RecoveryEvaluation<'_>,
) -> Composition {
    let Some(surface) = index
        .surfaces(candidate.surface.as_str(), StandardIndex)
        .and_then(|surface| surface.geometry.solved())
    else {
        return Composition::Unbounded;
    };
    // A straight segment on a NURBS surface has a tighter residual hull bound.
    let segment = match (candidate.geometry, surface) {
        (PcurveGeometry::Line(line), SolvedSurfaceGeometry::Nurbs(nurbs)) => Some((line, nurbs)),
        _ => None,
    };
    let bound = if segment.is_some() {
        None
    } else {
        match CompositionBound::new(candidate.geometry, surface, candidate.range, &work.work) {
            Some(bound) => Some(bound),
            None if work.work.exhausted() => return Composition::Refused,
            None => return Composition::Unbounded,
        }
    };
    let parameter =
        |fraction: f64| candidate.range[0] * (1.0 - fraction) + candidate.range[1] * fraction;
    let uv = |fraction: f64| {
        work.evaluate(|admission| {
            decode::pcurve_uv(admission, candidate.geometry, parameter(fraction))
        })
        .map(crate::units::FinitePoint2::get)
    };
    let mut breaks = vec![0.0];
    if let Some(bound) = &bound {
        let [first, last] = candidate.range;
        breaks.extend(
            bound
                .breakpoints(candidate.range)
                .into_iter()
                .map(|knot| (knot - first) / (last - first)),
        );
        breaks.sort_unstable_by(f64::total_cmp);
    }
    breaks.push(1.0);
    let mut spans = breaks.len() - 1;
    if spans > MAX_CERTIFIED_SPANS {
        return Composition::Refused;
    }
    let mut pending: Vec<_> = breaks
        .windows(2)
        .rev()
        .map(|span| (span[0], span[1]))
        .collect();
    let Some(start) = candidate_point(candidate, 0.0, index, work) else {
        return Composition::Refused;
    };
    let mut points = vec![start];
    let mut knots = vec![0.0, 0.0];
    while let Some((a, b)) = pending.pop() {
        let Some(last) = candidate_point(candidate, b, index, work) else {
            return Composition::Refused;
        };
        let deviation = match (&bound, segment) {
            (Some(bound), _) => {
                let Some(middle) = uv(f64::midpoint(a, b)) else {
                    return Composition::Refused;
                };
                bound.chord_bound([parameter(a), parameter(b)], middle, &work.work)
            }
            (None, Some((line, nurbs))) => {
                let origin = line.origin().as_raw();
                let direction = line.direction().as_raw();
                let at = |fraction: f64| {
                    let t = parameter(fraction);
                    Point2::new(origin.u + t * direction.u, origin.v + t * direction.v)
                };
                let Some(first) = candidate_point(candidate, a, index, work) else {
                    return Composition::Refused;
                };
                crate::eval::nurbs_surface_parameter_segment_chord_bound_with_budget(
                    work.context,
                    nurbs,
                    [at(a), at(b)],
                    [first, last],
                    &work.work,
                )
                .ok()
                .flatten()
            }
            (None, None) => None,
        };
        let deviation = match deviation {
            Some(deviation) => deviation,
            None if work.work.exhausted() => return Composition::Refused,
            None => return Composition::Unbounded,
        };
        if deviation <= tolerance * (1.0 - 64.0 * f64::EPSILON) {
            points.push(last);
            knots.push(b);
        } else {
            if spans >= MAX_CERTIFIED_SPANS {
                return Composition::Refused;
            }
            spans += 1;
            let middle = f64::midpoint(a, b);
            pending.push((middle, b));
            pending.push((a, middle));
        }
    }
    knots.push(1.0);
    match NurbsCurve::new(1, knots, NurbsPoles3::Polynomial { points }, false) {
        Ok(curve) => Composition::Solved(SolvedCurveGeometry::Nurbs(curve), [0.0, 1.0]),
        Err(_) => Composition::Refused,
    }
}

/// The straight edge between the ends of a candidate.
fn chord(
    candidate: &PcurveCandidate<'_>,
    index: &ModelIndex<'_>,
    work: &RecoveryEvaluation<'_>,
) -> Option<(SolvedCurveGeometry, [f64; 2])> {
    let points = vec![
        candidate_point(candidate, 0.0, index, work)?,
        candidate_point(candidate, 1.0, index, work)?,
    ];
    let curve = NurbsCurve::new(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        NurbsPoles3::Polynomial { points },
        false,
    )
    .ok()?;
    Some((SolvedCurveGeometry::Nurbs(curve), [0.0, 1.0]))
}

/// The curve of a straight pcurve along which one parameter of `surface` is
/// constant.
fn exact_isocurve(
    candidate: &PcurveCandidate<'_>,
    line: &LinePcurve,
    surface: &SolvedSurfaceGeometry,
    index: &ModelIndex<'_>,
    work: &RecoveryEvaluation<'_>,
) -> Option<(SolvedCurveGeometry, [f64; 2])> {
    let (origin, direction) = (line.origin().as_raw(), line.direction().as_raw());
    let (fixed, at, start, speed) = if direction.u == 0.0 {
        (SurfaceParameterAxis::U, origin.u, origin.v, direction.v)
    } else if direction.v == 0.0 {
        (SurfaceParameterAxis::V, origin.v, origin.u, direction.u)
    } else {
        return None;
    };
    let mut curve = work.evaluate(|admission| {
        surface_isocurve(admission, surface, fixed, at, 0.0)?
            .ok_or(EvaluationFailure::<()>::NoValue)
    })?;
    let [first, last] = candidate
        .range
        .map(|t| curve.parameter(speed.mul_add(t, start)));
    match &curve.geometry {
        SolvedCurveGeometry::Line(_) => return chord(candidate, index, work),
        SolvedCurveGeometry::Nurbs(nurbs) => {
            let [lower, upper] = nurbs_curve_parameter_domain(nurbs)?.endpoints();
            let inside = |parameter: f64| (lower..=upper).contains(&parameter);
            if first == last || !inside(first) || !inside(last) {
                return None;
            }
        }
        _ => {
            let span = (last - first).abs();
            if span.is_nan() || span == 0.0 || span >= std::f64::consts::TAU {
                return None;
            }
        }
    }
    if first < last {
        return Some((curve.geometry, [first, last]));
    }
    curve.geometry.reverse_parameterization()?;
    Some((curve.geometry, [-first, -last]))
}

fn exact_curve(
    candidate: &PcurveCandidate<'_>,
    index: &ModelIndex<'_>,
    work: &RecoveryEvaluation<'_>,
) -> Option<(SolvedCurveGeometry, [f64; 2])> {
    let surface = index.surfaces(candidate.surface.as_str(), StandardIndex)?;
    let crate::geometry::SurfaceGeometry::Solved(solved) = &surface.geometry else {
        return None;
    };
    let SolvedSurfaceGeometry::Plane(plane) = solved else {
        let PcurveGeometry::Line(line) = candidate.geometry else {
            return None;
        };
        return exact_isocurve(candidate, line, solved, index, work);
    };
    let range = candidate.range;
    let ascending = range[0] < range[1];
    let low = range[0].min(range[1]);
    let high = range[0].max(range[1]);
    let point = |uv: Point2| plane.point(uv);
    match candidate.geometry {
        PcurveGeometry::Line(_) => chord(candidate, index, work),
        PcurveGeometry::Nurbs { nurbs } => {
            let domain = nurbs_pcurve_parameter_domain(
                nurbs.degree(),
                nurbs.knots(),
                nurbs.pole_rows().count(),
            )?
            .endpoints();
            if low < domain[0] || high > domain[1] {
                return None;
            }
            let mut curve = nurbs.lift(point).ok()?;
            if !ascending {
                curve.reverse_parameterization_in_range(
                    FiniteReal::new(low)?,
                    FiniteReal::new(high)?,
                )?;
            }
            Some((SolvedCurveGeometry::Nurbs(curve), [low, high]))
        }
        PcurveGeometry::Circle(circle) => {
            let center = point(circle.center().get());
            let origin = plane.origin().get();
            let axis_point = point(circle.x_axis().get());
            let second_axis_point = point(circle.y_axis().get());
            let x = Vector3::new(
                axis_point.x - origin.x,
                axis_point.y - origin.y,
                axis_point.z - origin.z,
            );
            let y = Vector3::new(
                second_axis_point.x - origin.x,
                second_axis_point.y - origin.y,
                second_axis_point.z - origin.z,
            );
            if x.dot(x) != 1.0 || y.dot(y) != 1.0 || x.dot(y) != 0.0 {
                return None;
            }
            let normal = x.cross(y);
            let normal = if ascending {
                normal
            } else {
                Vector3::new(-normal.x, -normal.y, -normal.z)
            };
            let circle = CircleCurve::try_new(center, normal, x, circle.radius().get()).ok()?;
            let range = if ascending {
                [low, high]
            } else {
                [-high, -low]
            };
            Some((SolvedCurveGeometry::Circle(circle), range))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
