// SPDX-License-Identifier: Apache-2.0
//! Curves of the edges that a family transfer leaves without one.
//!
//! An edge between two evaluated surfaces is their section. The display points
//! of the edge select the branch and the arc. The curve is the lift of a stored
//! parameter curve, the exact line or conic, a surface isoline, or a fit with
//! its measured distance. An edge beside an unresolved surface is the lift of a
//! parameter curve on its resolved side, or the polyline of its display points.
//! Without display points, the edge is the line, the arc nearest to its chord,
//! or the border of an adjacent NURBS surface.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, ResourceLimit};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::procedural_curves::{DirectedParameterRange, ProceduralCurveDefinition};
use cadmpeg_ir::geometry::sampled::{PolylineCurve, PolylineSamples};
use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{CurveId, FaceId, PcurveId, ProceduralCurveId, SurfaceId};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength};
use cadmpeg_ir::topology::{EdgeCarrier, ParameterInterval, PcurveUse, Sense};
use cadmpeg_ir::units::{FinitePoint3, FiniteVector};
use cadmpeg_ir::AnnotationBuilder;

use crate::families::freeform::rolling_ball_patch::fit_edge_with_error;
use crate::loss::CatiaLossCode;

mod exact;
mod fit;
pub(crate) mod support;
mod trace;

use fit::{SectionPoint, Sides};
use support::{Foot, Support};
use trace::{Outlines, Trace};

/// The largest distance to a side or a vertex that an edge states as its
/// tolerance.
const LARGEST_TOLERANCE_MM: f64 = 0.1;
/// The longest edge that the display mesh can show as a point.
const UNDISPLAYED_MM: f64 = 0.2;
/// The largest distance from a vertex to an assumed curve on surfaces that touch.
const VERTEX_MM: f64 = 2.0e-3;
/// The step that rounds a measured distance up to a stated tolerance.
const TOLERANCE_STEP_MM: f64 = 1.0e-9;
/// Largest distance, in millimetres, between a parameter curve and its edge.
const PARAMETER_CURVE_MM: f64 = 1.0e-2;
/// Display points at which the exact forms need no further section point.
const EXACT_POINTS: usize = 5;
// resource-cap: MAX_SURFACE_PAIRS = 2
const MAX_SURFACE_PAIRS: usize = 28;
/// Intervals between the points that a lifted parameter curve seeds.
const LIFT_STEPS: u32 = 16;

/// One use of an edge by a loop.
struct Use<'ir> {
    coedge: usize,
    face: &'ir FaceId,
    sense: Sense,
}

/// The surfaces and points of one edge without a curve.
struct Target<'ir> {
    edge: usize,
    /// The curve that the edge names, when it names one.
    curve: Option<usize>,
    ends: [Point3; 2],
    uses: Vec<Use<'ir>>,
    /// The distinct surfaces of the faces, each with the coedge that is its
    /// only use of the edge.
    surfaces: Vec<(&'ir SurfaceId, Option<usize>)>,
}

struct Completed {
    edge: usize,
    curve: Option<usize>,
    geometry: SolvedCurveGeometry,
    range: ParameterInterval,
    /// The measured distance of a fitted curve.
    fit: Option<f64>,
    tolerance: Option<PositiveLength>,
    pcurves: Vec<(usize, PcurveGeometry, FitTolerance)>,
    /// Whether the vertices alone select the curve on its surfaces.
    assumed: bool,
}

/// Give each edge without a curve the curve of its section or display points,
/// and count the edges that keep none.
pub(crate) fn complete(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut Annotations,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let missing = missing_edges(ir);
    if missing.is_empty() {
        return Ok(());
    }
    let (completed, bounded, pairs_capped) = curves(ctx, ir, &missing)?;
    let sampled = completed
        .iter()
        .filter(|found| matches!(found.geometry, SolvedCurveGeometry::Polyline(_)))
        .count();
    let sampled = u64_from_index(sampled);
    let assumed = u64_from_index(completed.iter().filter(|found| found.assumed).count());
    let left = u64_from_index(missing.len() - completed.len());
    let constructions = first_by_id(
        ir.geometry
            .procedural_curves
            .iter()
            .enumerate()
            .map(|(index, item)| (&item.id, index)),
    )
    .into_iter()
    .map(|(id, index)| (id.clone(), index))
    .collect::<HashMap<_, _>>();
    let mut builder = AnnotationBuilder::resume(std::mem::take(annotations));
    for found in completed {
        store(ir, &mut builder, &constructions, found)?;
    }
    *annotations = builder.build();
    if sampled != 0 {
        losses.push(
            CatiaLossCode::GeometryPointRunEdgeSampled
                .note(format!(
                    "{sampled} edges have an adjacent surface that is not resolved, or surfaces without a common section at the edge; each edge is the polyline through its display points."
                ))
                .with_count(sampled),
        );
    }
    if assumed != 0 {
        losses.push(
            CatiaLossCode::GeometryEdgeSectionAssumed
                .note(format!(
                    "{assumed} edges have no display points, and their vertices do not fix the curve; each edge is the line, the section arc nearest to its chord, or the border of an adjacent NURBS surface."
                ))
                .with_count(assumed),
        );
    }
    if left != 0 {
        let step_bound = if bounded {
            format!(
                " The search for display points reached its bound of {} steps for each display item.",
                trace::MAX_TRACE_STEPS_PER_ITEM
            )
        } else {
            String::new()
        };
        let pair_bound = if pairs_capped {
            format!(
                " The search for surface pairs reached its bound of {MAX_SURFACE_PAIRS} pairs for an edge."
            )
        } else {
            String::new()
        };
        losses.push(
            CatiaLossCode::GeometryEdgeCurveNotTransferred
                .note(format!(
                    "{left} edges have no 3D curve: no stored curve, section, or display points resolve.{step_bound}{pair_bound}"
                ))
                .with_count(left),
        );
    }
    Ok(())
}

pub(crate) fn first_by_id<'a, K, V>(items: impl Iterator<Item = (&'a K, V)>) -> HashMap<&'a K, V>
where
    K: Eq + std::hash::Hash,
{
    let mut index = HashMap::new();
    for (id, item) in items {
        index.entry(id).or_insert(item);
    }
    index
}

const fn is_solved(geometry: &CurveGeometry) -> bool {
    !matches!(
        geometry.solved(),
        None | Some(SolvedCurveGeometry::Unknown { .. })
    )
}

/// Each edge that states no evaluated curve.
fn missing_edges(ir: &CadIr) -> Vec<usize> {
    let curves = first_by_id(ir.geometry.curves.iter().map(|curve| (&curve.id, curve)));
    ir.geometry
        .edges
        .iter()
        .enumerate()
        .filter(|(_, edge)| {
            !edge
                .curve()
                .and_then(|id| curves.get(id))
                .is_some_and(|curve| is_solved(&curve.geometry))
        })
        .map(|(index, _)| index)
        .collect()
}

fn targets<'ir>(ir: &'ir CadIr, missing: &[usize]) -> Vec<Target<'ir>> {
    let geometry = &ir.geometry;
    let curves = first_by_id(
        geometry
            .curves
            .iter()
            .enumerate()
            .map(|(index, curve)| (&curve.id, index)),
    );
    let loops = first_by_id(geometry.loops.iter().map(|item| (&item.id, &item.face)));
    let faces = first_by_id(geometry.faces.iter().map(|item| (&item.id, item)));
    let vertices = first_by_id(geometry.vertices.iter().map(|item| (&item.id, &item.point)));
    let points = first_by_id(geometry.points.iter().map(|item| (&item.id, item)));
    let mut wanted = first_by_id(
        missing
            .iter()
            .map(|&edge| (&geometry.edges[edge].id, Vec::<Use<'ir>>::new())),
    );
    for (index, coedge) in geometry.coedges.iter().enumerate() {
        if let (Some(uses), Some(face)) =
            (wanted.get_mut(&coedge.edge), loops.get(&coedge.owner_loop))
        {
            uses.push(Use {
                coedge: index,
                face,
                sense: coedge.sense,
            });
        }
    }
    missing
        .iter()
        .filter_map(|&index| {
            let edge = &geometry.edges[index];
            let ends = edge.ends.as_ref()?;
            let position = |vertex| {
                let point = points.get(*vertices.get(vertex)?)?;
                Some(point.position().get())
            };
            let uses = wanted.remove(&edge.id)?;
            let mut surfaces = Vec::<(&SurfaceId, Option<usize>)>::new();
            for item in &uses {
                let surface = &faces.get(item.face)?.surface;
                match surfaces.iter_mut().find(|(known, _)| *known == surface) {
                    Some((_, coedge)) => *coedge = None,
                    None => surfaces.push((surface, Some(item.coedge))),
                }
            }
            Some(Target {
                edge: index,
                curve: match edge.curve() {
                    Some(id) => Some(*curves.get(id)?),
                    None => None,
                },
                ends: [position(&ends.start)?, position(&ends.end)?],
                uses,
                surfaces,
            })
        })
        .collect()
}

/// The curves that the edges of `missing` take, and whether the walks along
/// the display edges reached their bound.
fn curves(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    missing: &[usize],
) -> Result<(Vec<Completed>, bool, bool), CodecError> {
    let targets = targets(ir, missing);
    let geometry = &ir.geometry;
    let index = ModelIndex::new_model_only(ir);
    let surfaces = first_by_id(geometry.surfaces.iter().map(|item| (&item.id, item)));
    let curves = first_by_id(geometry.curves.iter().map(|item| (&item.id, item)));
    let faces = first_by_id(geometry.faces.iter().map(|item| (&item.id, item)));
    let surface_constructions = first_by_id(
        geometry
            .procedural_surfaces
            .iter()
            .map(|item| (&item.id, item)),
    );
    let curve_constructions = first_by_id(
        geometry
            .procedural_curves
            .iter()
            .map(|item| (&item.id, item)),
    );
    let mut supports = BTreeMap::new();
    for (id, _) in targets.iter().flat_map(|target| &target.surfaces) {
        if supports.contains_key(*id) {
            continue;
        }
        let support = match surfaces.get(*id) {
            Some(surface) => Support::new(
                &index,
                surface,
                |surface| {
                    let id = surface.geometry.procedural_construction()?;
                    surface_constructions.get(id).copied()
                },
                |id| surfaces.get(id).copied(),
                |id| curves.get(id)?.geometry.solved(),
            ),
            None => None,
        };
        supports.insert((*id).clone(), support);
    }
    let outlines = Outlines::new(ir);
    let pcurves = first_by_id(geometry.pcurves.iter().map(|item| (&item.id, item)));
    let mut completed = Vec::new();
    let mut pairs_capped = false;
    for target in &targets {
        let trace = trace(&outlines, target);
        let beside = target
            .surfaces
            .iter()
            .map(|(id, _)| supports.get(*id).and_then(Option::as_ref))
            .collect::<Option<Vec<_>>>();
        let context = target
            .curve
            .and_then(|curve| geometry.curves[curve].geometry.procedural_construction())
            .and_then(|id| curve_constructions.get(id))
            .and_then(|construction| support_context(construction.definition()));
        let stored = coedge_pcurves(ir, target, &faces, &pcurves);
        let mut candidates = context.map(context_pcurves).unwrap_or_default();
        let stored_hints = if candidates.is_empty() || trace.is_none() {
            candidates.extend_from_slice(&stored);
            &[][..]
        } else {
            stored.as_slice()
        };
        let mut found = None::<Completed>;
        let mut edge_capped = false;
        if let Some(beside) = beside {
            let (candidate_pairs, truncated) = pairs(beside.len());
            let mut resolved_exact = false;
            for pair in candidate_pairs {
                let part = Target {
                    surfaces: pair.iter().map(|&side| target.surfaces[side]).collect(),
                    uses: Vec::new(),
                    ..*target
                };
                let sides = Sides {
                    ctx,
                    supports: pair.iter().map(|&side| beside[side]).collect(),
                };
                let Some(next) =
                    between(ir, &sides, &part, &candidates, stored_hints, trace.as_ref())?
                else {
                    continue;
                };
                let others = Sides {
                    ctx,
                    supports: (0..beside.len())
                        .filter(|side| !pair.contains(side))
                        .map(|side| beside[side])
                        .collect(),
                };
                if !lies_on(&others, &next)? {
                    continue;
                }
                let assumed = next.assumed;
                if found.is_none() || !assumed {
                    found = Some(next);
                }
                if !assumed {
                    resolved_exact = true;
                    break;
                }
            }
            edge_capped = truncated && !resolved_exact;
        } else {
            found = lift_on_resolved(ctx, target, &supports, &candidates)?;
        }
        let resolved = found.or_else(|| polyline(target, &trace.or_else(|| short(target))?));
        if resolved.is_none() && edge_capped {
            pairs_capped = true;
        }
        completed.extend(resolved);
    }
    Ok((completed, outlines.exhausted(), pairs_capped))
}

/// The surfaces that are tried as the sides of an edge between `count`
/// surfaces: all of them up to two, and up to `MAX_SURFACE_PAIRS` pairs of
/// more.
fn pairs(count: usize) -> (Vec<Vec<usize>>, bool) {
    match count {
        0 => (Vec::new(), false),
        1 | 2 => (vec![(0..count).collect()], false),
        _ => {
            let mut result = Vec::new();
            for first in 0..count {
                for second in first + 1..count {
                    if result.len() == MAX_SURFACE_PAIRS {
                        return (result, true);
                    }
                    result.push(vec![first, second]);
                }
            }
            (result, false)
        }
    }
}

/// Whether `found` lies on each of the further surfaces of its edge.
fn lies_on(others: &Sides<'_, '_, '_, '_>, found: &Completed) -> Result<bool, CodecError> {
    if others.supports.is_empty() {
        return Ok(true);
    }
    let [low, high] = found.range.endpoints();
    let mut near = Vec::new();
    for step in 0..=LIFT_STEPS {
        let fraction = f64::from(step) / f64::from(LIFT_STEPS);
        let point = finite_or_refusal(cadmpeg_ir::eval::decode::curve_point_solved(
            others.ctx,
            &found.geometry,
            low + (high - low) * fraction,
        ))?;
        let gap = match point {
            Some(point) => others.distance(point.get(), &mut near)?,
            None => None,
        };
        if gap.is_none_or(|gap| gap > LARGEST_TOLERANCE_MM) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The curve of an edge between two surfaces, or on one. A stored parameter
/// curve that runs against the edge comes before a curve that the vertices
/// alone select.
fn between(
    ir: &CadIr,
    sides: &Sides<'_, '_, '_, '_>,
    target: &Target<'_>,
    candidates: &[PcurveCandidate<'_>],
    stored: &[PcurveCandidate<'_>],
    trace: Option<&Trace>,
) -> Result<Option<Completed>, CodecError> {
    let mut found = match lift(sides, target, candidates, stored, false)? {
        Some(Lift::Curve(found)) => Some(found),
        Some(Lift::Points(interior)) => section(
            ir,
            sides,
            target,
            &Trace {
                interior,
                sag: None,
            },
            true,
        )?,
        None => None,
    };
    if found.is_none() {
        found = match trace {
            Some(trace) => section(ir, sides, target, trace, true)?,
            None => undisplayed(ir, sides, target)?,
        };
    }
    if found.as_ref().is_none_or(|found| found.assumed) {
        if let Some(Lift::Curve(lifted)) = lift(sides, target, candidates, stored, true)? {
            return Ok(Some(lifted));
        }
    }
    if found.is_none() && trace.is_none() {
        found = border(ir, sides, target)?;
    }
    Ok(found)
}

/// The display points of the edge on the outline that its two faces share.
fn trace(outlines: &Outlines, target: &Target<'_>) -> Option<Trace> {
    let [first, others @ ..] = target.uses.as_slice() else {
        return None;
    };
    let other = others.iter().find(|other| other.face != first.face);
    if other.is_none() && !others.is_empty() {
        return None;
    }
    outlines.trace(
        first.face,
        first.sense,
        other.map(|other| other.face),
        target.ends,
    )
}

const fn support_context(
    definition: &ProceduralCurveDefinition,
) -> Option<&IntcurveSupportContext> {
    match definition {
        ProceduralCurveDefinition::Intersection { context, .. } => Some(context),
        ProceduralCurveDefinition::SurfaceCurve { family, .. } => Some(family.context()),
        _ => None,
    }
}

/// A parameter curve of an edge on one of its surfaces.
#[derive(Clone, Copy)]
struct PcurveCandidate<'a> {
    surface: &'a SurfaceId,
    geometry: &'a PcurveGeometry,
    range: [f64; 2],
}

/// The parameter curves of the construction of an edge.
fn context_pcurves(context: &IntcurveSupportContext) -> Vec<PcurveCandidate<'_>> {
    let fallback = context.parameter_range().endpoints();
    context
        .sides()
        .iter()
        .filter_map(|IntcurveSupportSide { surface, pcurve }| {
            let (surface, pcurve) = (surface.as_ref()?, pcurve.as_ref()?);
            let range = pcurve
                .parameter_range
                .map_or(fallback, DirectedParameterRange::endpoints);
            Some(PcurveCandidate {
                surface,
                geometry: &pcurve.geometry,
                range,
            })
        })
        .collect()
}

/// The parameter curves of the coedges of an edge.
fn coedge_pcurves<'a>(
    ir: &'a CadIr,
    target: &Target<'a>,
    faces: &HashMap<&FaceId, &'a cadmpeg_ir::topology::Face>,
    pcurves: &HashMap<&PcurveId, &'a Pcurve>,
) -> Vec<PcurveCandidate<'a>> {
    let mut candidates = Vec::new();
    for item in &target.uses {
        let Some(face) = faces.get(item.face) else {
            continue;
        };
        for pcurve_use in &ir.geometry.coedges[item.coedge].pcurves {
            let Some(pcurve) = pcurves.get(&pcurve_use.pcurve) else {
                continue;
            };
            let Some(range) = pcurve_use
                .parameter_range
                .map(DirectedParameterRange::endpoints)
                .or_else(|| pcurve.metadata.parameter_range().map(FiniteVector::get))
            else {
                continue;
            };
            candidates.push(PcurveCandidate {
                surface: &face.surface,
                geometry: &pcurve.geometry,
                range,
            });
        }
    }
    candidates
}

enum Lift {
    Curve(Completed),
    /// The interior points of a lift that the exact and fitted forms refine.
    Points(Vec<Point3>),
}

/// The parameters of an edge on one of its surfaces, by its stored curve there.
#[derive(Clone, Copy)]
struct Hint<'a> {
    geometry: &'a PcurveGeometry,
    /// The parameters at the start and at the end of the edge.
    range: [f64; 2],
}

/// The stored curve of the edge on each of its surfaces, along the edge.
fn hints<'a>(
    sides: &Sides<'_, '_, '_, '_>,
    target: &Target<'_>,
    lists: [&'a [PcurveCandidate<'a>]; 2],
) -> Result<Vec<Option<Hint<'a>>>, ResourceLimit> {
    let mut hints = Vec::with_capacity(sides.supports.len());
    for ((id, _), support) in target.surfaces.iter().zip(&sides.supports) {
        let mut found = None;
        for candidate in lists.into_iter().flatten().filter(|it| it.surface == *id) {
            let [first, last] = candidate.range;
            for range in [[first, last], [last, first]] {
                let hint = Hint {
                    geometry: candidate.geometry,
                    range,
                };
                let start = hint.foot(sides.ctx, support, 0.0)?;
                let at_start = |foot: &Foot| {
                    let start_distance = foot.point.distance(target.ends[0]);
                    start_distance <= LARGEST_TOLERANCE_MM
                        && start_distance <= foot.point.distance(target.ends[1])
                };
                if found.is_none() && start.as_ref().is_some_and(at_start) {
                    found = Some(hint);
                }
            }
        }
        hints.push(found);
    }
    Ok(hints)
}

impl Hint<'_> {
    /// The foot on `support` at the fraction of the edge.
    fn foot(
        &self,
        ctx: &DecodeContext<'_>,
        support: &Support<'_, '_>,
        fraction: f64,
    ) -> Result<Option<Foot>, ResourceLimit> {
        let [first, last] = self.range;
        let parameter = first + (last - first) * fraction;
        let uv = cadmpeg_ir::eval::decode::pcurve_uv(ctx, self.geometry, parameter);
        match finite_or_refusal(uv)? {
            Some(uv) => support.foot_at(ctx, uv.get()),
            None => Ok(None),
        }
    }
}

/// The lift of a stored parameter curve of the edge.
fn lift(
    sides: &Sides<'_, '_, '_, '_>,
    target: &Target<'_>,
    candidates: &[PcurveCandidate<'_>],
    stored: &[PcurveCandidate<'_>],
    allow_reversed: bool,
) -> Result<Option<Lift>, CodecError> {
    let ctx = sides.ctx;
    let hints = || hints(sides, target, [candidates, stored]);
    for candidate in candidates {
        let [start_param, end_param] = candidate.range;
        if !start_param.is_finite() || !end_param.is_finite() || start_param == end_param {
            continue;
        }
        let Some(support) = target
            .surfaces
            .iter()
            .position(|(id, _)| *id == candidate.surface)
            .map(|side| sides.supports[side])
        else {
            continue;
        };
        let at_raw = |parameter: f64| -> Result<Option<Point3>, ResourceLimit> {
            let uv = finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
                ctx,
                candidate.geometry,
                parameter,
            ))?;
            match uv {
                Some(uv) => support.point(ctx, uv.get()),
                None => Ok(None),
            }
        };
        let mut points = Vec::new();
        for step in 0..=LIFT_STEPS {
            let fraction = f64::from(step) / f64::from(LIFT_STEPS);
            points.extend(at_raw(start_param + (end_param - start_param) * fraction)?);
        }
        if points.len() != usize::try_from(LIFT_STEPS).map_or(0, |steps| steps + 1) {
            continue;
        }
        let miss = |points: &[Point3]| {
            points
                .first()
                .zip(points.last())
                .map_or(f64::INFINITY, |(first, last)| {
                    first
                        .distance(target.ends[0])
                        .max(last.distance(target.ends[1]))
                })
        };
        let along = miss(&points);
        points.reverse();
        let against = miss(&points);
        if along.min(against) > LARGEST_TOLERANCE_MM {
            continue;
        }
        let forward_geom = along <= against;
        let (low, high) = if start_param < end_param {
            (start_param, end_param)
        } else {
            (end_param, start_param)
        };
        let Ok(range) = ParameterInterval::new([low, high]) else {
            continue;
        };
        // Forward geometry with increasing parameter fits directly; reversed
        // direction waits until exact sectioning fails.
        if forward_geom && start_param < end_param {
            if let Some(found) = fitted_lift(sides, target, range, along, &hints()?, at_raw)? {
                return Ok(Some(Lift::Curve(found)));
            }
        } else if allow_reversed {
            let (p_first, p_last) = if forward_geom {
                (start_param, end_param)
            } else {
                (end_param, start_param)
            };
            let at_mapped = |parameter: f64| -> Result<Option<Point3>, ResourceLimit> {
                let fraction = (parameter - low) / (high - low);
                at_raw(p_first + (p_last - p_first) * fraction)
            };
            let endpoint_miss = if forward_geom { along } else { against };
            if let Some(found) =
                fitted_lift(sides, target, range, endpoint_miss, &hints()?, at_mapped)?
            {
                return Ok(Some(Lift::Curve(found)));
            }
        }
        if !allow_reversed {
            if forward_geom {
                points.reverse();
            }
            points.pop();
            points.remove(0);
            return Ok(Some(Lift::Points(points)));
        }
    }
    Ok(None)
}

/// The lift of a stored parameter curve on the resolved surfaces of an edge
/// beside an unresolved one.
fn lift_on_resolved(
    ctx: &DecodeContext<'_>,
    target: &Target<'_>,
    supports: &BTreeMap<SurfaceId, Option<Support<'_, '_>>>,
    candidates: &[PcurveCandidate<'_>],
) -> Result<Option<Completed>, CodecError> {
    let (surfaces, resolved): (Vec<_>, Vec<_>) = target
        .surfaces
        .iter()
        .filter_map(|side| Some((*side, supports.get(side.0)?.as_ref()?)))
        .unzip();
    if resolved.is_empty() {
        return Ok(None);
    }
    let sides = Sides {
        ctx,
        supports: resolved,
    };
    let target = Target {
        uses: Vec::new(),
        surfaces,
        ..*target
    };
    Ok(match lift(&sides, &target, candidates, &[], true)? {
        Some(Lift::Curve(found)) => Some(found),
        Some(Lift::Points(_)) | None => None,
    })
}

fn collinear_curve(
    range: ParameterInterval,
    at: &impl Fn(f64) -> Result<Option<Point3>, ResourceLimit>,
) -> Result<Option<cadmpeg_ir::geometry::nurbs::NurbsCurve>, ResourceLimit> {
    const LINEAR_TOL_MM: f64 = 1.0e-8;
    let [low, high] = range.endpoints();
    let (Some(start), Some(end)) = (at(low)?, at(high)?) else {
        return Ok(None);
    };
    let chord = end.vector_from(start);
    for step in 1..LIFT_STEPS {
        let fraction = f64::from(step) / f64::from(LIFT_STEPS);
        let Some(point) = at(low + (high - low) * fraction)? else {
            return Ok(None);
        };
        if point.distance(start.translated(chord, fraction)) > LINEAR_TOL_MM {
            return Ok(None);
        }
    }
    Ok(cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
        1,
        vec![low, low, high, high],
        vec![start, end],
        None,
        false,
    )
    .ok())
}

fn fitted_lift(
    sides: &Sides<'_, '_, '_, '_>,
    target: &Target<'_>,
    range: ParameterInterval,
    miss: f64,
    hints: &[Option<Hint<'_>>],
    at: impl Fn(f64) -> Result<Option<Point3>, ResourceLimit>,
) -> Result<Option<Completed>, CodecError> {
    let linear = collinear_curve(range, &at)?;
    let is_linear = linear.is_some();
    let fit_curve = || -> Result<Option<cadmpeg_ir::geometry::nurbs::NurbsCurve>, CodecError> {
        let refused = std::cell::RefCell::new(None);
        let curve = fit_edge_with_error(
            range.endpoints(),
            |parameter| match at(parameter) {
                Ok(point) => point.map(<[f64; 3]>::from),
                Err(limit) => {
                    refused.replace(Some(limit));
                    None
                }
            },
            fit::FIT_TARGET_MM,
        );
        if let Some(limit) = refused.into_inner() {
            return Err(limit.into());
        }
        Ok(curve)
    };
    let Some(mut geometry) = (match linear {
        Some(curve) => Some(SolvedCurveGeometry::Nurbs(curve)),
        None => fit_curve()?.map(SolvedCurveGeometry::Nurbs),
    }) else {
        return Ok(None);
    };
    let [low, high] = range.endpoints();
    let mut near = Vec::new();
    let mut check_midpoints =
        |geometry: &SolvedCurveGeometry| -> Result<Option<(f64, f64)>, ResourceLimit> {
            let mut max_distance = miss;
            let mut max_lift_error = 0.0_f64;
            near.clear();
            for step in 0..LIFT_STEPS {
                let fraction = (f64::from(step) + 0.5) / f64::from(LIFT_STEPS);
                let parameter = low + (high - low) * fraction;
                let point = finite_or_refusal(cadmpeg_ir::eval::decode::curve_point_solved(
                    sides.ctx, geometry, parameter,
                ))?;
                let (Some(point), Some(lifted)) = (point, at(parameter)?) else {
                    return Ok(None);
                };
                let Some(gap) = hinted_distance(sides, hints, fraction, point.get(), &mut near)?
                else {
                    return Ok(None);
                };
                let lift_error = point.get().distance(lifted);
                max_distance = max_distance.max(gap).max(lift_error);
                max_lift_error = max_lift_error.max(lift_error);
            }
            Ok(Some((max_distance, max_lift_error)))
        };
    let Some((mut distance, mid_error)) = check_midpoints(&geometry)? else {
        return Ok(None);
    };
    if is_linear && mid_error > fit::FIT_TARGET_MM {
        let Some(refitted) = fit_curve()? else {
            return Ok(None);
        };
        geometry = SolvedCurveGeometry::Nurbs(refitted);
        let Some((measured, _)) = check_midpoints(&geometry)? else {
            return Ok(None);
        };
        distance = measured;
    }
    Ok(tolerance(distance).map(|tolerance| Completed {
        edge: target.edge,
        curve: target.curve,
        geometry,
        range,
        fit: Some(distance),
        tolerance: Some(tolerance),
        pcurves: Vec::new(),
        assumed: false,
    }))
}

/// The largest distance of `point`, at the fraction of the edge, from its
/// surfaces. Where the foot of the point before leads to no near point, the
/// stored curve of the edge on that surface gives the start: a surface that
/// passes near itself has several near points.
fn hinted_distance(
    sides: &Sides<'_, '_, '_, '_>,
    hints: &[Option<Hint<'_>>],
    fraction: f64,
    point: Point3,
    near: &mut Vec<Option<Foot>>,
) -> Result<Option<f64>, ResourceLimit> {
    near.resize(sides.supports.len(), None);
    let miss = |foot: &Option<Foot>| {
        foot.as_ref()
            .map_or(f64::INFINITY, |foot| foot.point.distance(point))
    };
    let mut farthest = 0.0_f64;
    for ((support, near), hint) in sides.supports.iter().zip(near).zip(hints) {
        let mut foot = match (*near, hint) {
            (None, Some(_)) => None,
            (start, _) => support.foot(sides.ctx, point, start)?,
        };
        if let Some(hint) = hint.filter(|_| miss(&foot) > LARGEST_TOLERANCE_MM) {
            let start = hint.foot(sides.ctx, support, fraction)?;
            let other = support.foot(sides.ctx, point, start)?;
            if miss(&other) < miss(&foot) {
                foot = other;
            }
        }
        if near.is_none() && hint.is_some() && miss(&foot) > LARGEST_TOLERANCE_MM {
            let global = support.foot(sides.ctx, point, None)?;
            if miss(&global) < miss(&foot) {
                foot = global;
            }
        }
        if foot.is_none() {
            return Ok(None);
        }
        farthest = farthest.max(miss(&foot));
        *near = foot;
    }
    Ok(Some(farthest))
}

/// The tolerance that covers `distance`, when an edge can state it.
fn tolerance(distance: f64) -> Option<PositiveLength> {
    (distance <= LARGEST_TOLERANCE_MM)
        .then(|| PositiveLength::new(distance + TOLERANCE_STEP_MM))
        .flatten()
}

/// The exact section that the display points select, or a fit where `fitted`
/// admits one.
fn section(
    ir: &CadIr,
    sides: &Sides<'_, '_, '_, '_>,
    target: &Target<'_>,
    trace: &Trace,
    fitted: bool,
) -> Result<Option<Completed>, CodecError> {
    let seeds = passed(target, &trace.interior);
    let longest = seeds
        .windows(2)
        .map(|pair| pair[0].distance(pair[1]))
        .fold(0.0, f64::max);
    // The middle of a chord is at most half the chord from its arc.
    let reach = LARGEST_TOLERANCE_MM + 0.5 * longest;
    let mut track = Vec::<SectionPoint>::new();
    for seed in seeds {
        let Some(at) = sides.section_point(seed, starts(track.last()), reach)? else {
            return Ok(None);
        };
        // A display point away from the section shows another edge curve.
        if at.point.distance(seed) > LARGEST_TOLERANCE_MM {
            return Ok(None);
        }
        track.push(at);
    }
    if track.len() < 2 {
        return Ok(None);
    }
    let known = with_middles(sides, &track, reach)?;
    if let Some(found) = exact::section(sides, &known, target.ends)? {
        return Ok(exact_curve(ir, target, found));
    }
    if !fitted {
        return Ok(None);
    }
    let Some(fit) = fit::fit(sides, &track, target.ends, reach, LARGEST_TOLERANCE_MM)? else {
        return Ok(None);
    };
    let (Some(stated), Ok(range)) = (tolerance(fit.distance), ParameterInterval::new(fit.range))
    else {
        return Ok(None);
    };
    let mut pcurves = Vec::new();
    for (side, (_, coedge)) in target.surfaces.iter().enumerate() {
        let Some(coedge) = coedge.filter(|&index| ir.geometry.coedges[index].pcurves.is_empty())
        else {
            continue;
        };
        if let Some((curve, distance)) = fit::parameter_curve(sides, &fit, side)? {
            if distance <= PARAMETER_CURVE_MM {
                pcurves.push((
                    coedge,
                    PcurveGeometry::Nurbs { nurbs: curve },
                    FitTolerance::try_new(distance).map_err(CodecError::malformed)?,
                ));
            }
        }
    }
    Ok(Some(Completed {
        edge: target.edge,
        curve: target.curve,
        geometry: SolvedCurveGeometry::Nurbs(fit.curve),
        range,
        fit: Some(fit.distance),
        tolerance: Some(stated),
        pcurves,
        assumed: false,
    }))
}

fn exact_curve(ir: &CadIr, target: &Target<'_>, found: exact::Section) -> Option<Completed> {
    let stated = tolerance(found.distance)?;
    Some(Completed {
        edge: target.edge,
        curve: target.curve,
        geometry: found.curve,
        range: ParameterInterval::new(found.range).ok()?,
        fit: None,
        tolerance: (found.distance > ir.tolerances.linear.get()).then_some(stated),
        pcurves: Vec::new(),
        assumed: false,
    })
}

/// The section between the vertices without a display point: a line, or the arc
/// nearest to the chord. The vertices do not fix the curve where the surfaces
/// touch, or where the arc is long enough for the display mesh. Surfaces that
/// touch admit only an exact form.
fn undisplayed(
    ir: &CadIr,
    sides: &Sides<'_, '_, '_, '_>,
    target: &Target<'_>,
) -> Result<Option<Completed>, CodecError> {
    let mut track = Vec::new();
    for end in target.ends {
        match sides.section_point(end, starts(track.last()), LARGEST_TOLERANCE_MM)? {
            Some(at) => track.push(at),
            None => return Ok(None),
        }
    }
    let contact = track.iter().any(|at| at.contact);
    if let Some(found) = exact::straight(sides, &track, target.ends)? {
        return Ok(exact_curve(ir, target, found).map(|found| Completed {
            assumed: contact,
            ..found
        }));
    }
    let chord = Trace {
        interior: Vec::new(),
        sag: None,
    };
    let assumed = contact || short(target).is_none();
    let Some(found) = section(ir, sides, target, &chord, !contact)? else {
        return Ok(None);
    };
    // Two points of a common surface also select curves that pass between them.
    if contact && !meets(sides.ctx, &found, target.ends)? {
        return Ok(None);
    }
    Ok(Some(Completed { assumed, ..found }))
}

/// The border of a NURBS side between the vertices, where the vertices give no
/// other section.
fn border(
    ir: &CadIr,
    sides: &Sides<'_, '_, '_, '_>,
    target: &Target<'_>,
) -> Result<Option<Completed>, CodecError> {
    let found = exact::border(sides, target.ends)?;
    Ok(found
        .and_then(|found| exact_curve(ir, target, found))
        .map(|found| Completed {
            assumed: true,
            ..found
        }))
}

/// Whether the ends of `found` are at the vertices.
fn meets(
    ctx: &DecodeContext<'_>,
    found: &Completed,
    ends: [Point3; 2],
) -> Result<bool, ResourceLimit> {
    for (parameter, end) in found.range.endpoints().into_iter().zip(ends) {
        let point = finite_or_refusal(cadmpeg_ir::eval::decode::curve_point_solved(
            ctx,
            &found.geometry,
            parameter,
        ))?;
        if point.is_none_or(|point| point.get().distance(end) > VERTEX_MM) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The points of an edge that is too short for the display mesh.
fn short(target: &Target<'_>) -> Option<Trace> {
    (target.ends[0].distance(target.ends[1]) <= UNDISPLAYED_MM).then(|| Trace {
        interior: Vec::new(),
        sag: None,
    })
}

/// The points that the edge passes, without repetition.
fn passed(target: &Target<'_>, interior: &[Point3]) -> Vec<Point3> {
    let mut points = vec![target.ends[0]];
    points.extend_from_slice(interior);
    points.push(target.ends[1]);
    points.dedup();
    points
}

fn starts(at: Option<&SectionPoint>) -> Vec<Option<Foot>> {
    at.map_or_else(Vec::new, SectionPoint::starts)
}

/// A short track with the section points between its points. Where the surfaces
/// touch, they do not fix such a point, and the track stays.
fn with_middles(
    sides: &Sides<'_, '_, '_, '_>,
    track: &[SectionPoint],
    reach: f64,
) -> Result<Vec<SectionPoint>, ResourceLimit> {
    let mut known = track.to_vec();
    while known.len() < EXACT_POINTS && !known.iter().any(|at| at.contact) {
        let mut next = Vec::new();
        for pair in known.windows(2) {
            let [from, to] = pair else { continue };
            next.push(from.clone());
            let middle = Point3::new(
                0.5 * (from.point.x + to.point.x),
                0.5 * (from.point.y + to.point.y),
                0.5 * (from.point.z + to.point.z),
            );
            match sides.section_point(middle, from.starts(), reach)? {
                Some(at) => next.push(at),
                None => return Ok(track.to_vec()),
            }
        }
        next.extend(known.last().cloned());
        known = next;
    }
    Ok(known)
}

/// The polyline of the display points.
fn polyline(target: &Target<'_>, trace: &Trace) -> Option<Completed> {
    let points = passed(target, &trace.interior);
    let last = cadmpeg_core::convert::f64_from_index(points.len().checked_sub(1)?)?;
    let samples = PolylineSamples::<FiniteReal, FinitePoint3>::Unparameterized {
        points: points
            .into_iter()
            .map(FinitePoint3::new)
            .collect::<Option<Vec<_>>>()?
            .try_into()
            .ok()?,
    };
    Some(Completed {
        edge: target.edge,
        curve: target.curve,
        geometry: SolvedCurveGeometry::Polyline(
            PolylineCurve::from_checked_samples(samples, trace.sag).ok()?,
        ),
        range: ParameterInterval::new([0.0, last]).ok()?,
        fit: None,
        tolerance: None,
        pcurves: Vec::new(),
        assumed: false,
    })
}

/// Add a curve for an edge that names none, and answer its position.
fn mint_curve(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    edge: usize,
) -> Result<usize, CodecError> {
    let position = ir.geometry.curves.len();
    let id = crate::resource::compose_index_id(
        &cadmpeg_ir::identity_namespace!("catia", "section", "curve"),
        position,
        CurveId::mint,
    )?;
    crate::assemble::annotate(
        annotations,
        &id,
        "section",
        None,
        "section_curve",
        cadmpeg_ir::Exactness::Derived,
    )?;
    ir.geometry.curves.push(Curve {
        id: id.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
        source_object: None,
        parameter_range: None,
    });
    ir.geometry.edges[edge].carrier = EdgeCarrier::Curve(id);
    Ok(position)
}

fn store(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    constructions: &HashMap<ProceduralCurveId, usize>,
    found: Completed,
) -> Result<(), CodecError> {
    let position = match found.curve {
        Some(position) => position,
        None => mint_curve(ir, annotations, found.edge)?,
    };
    let curve = &mut ir.geometry.curves[position];
    match &mut curve.geometry {
        CurveGeometry::Procedural { cache, .. } => *cache = Some(found.geometry),
        geometry @ CurveGeometry::Solved(_) => *geometry = CurveGeometry::Solved(found.geometry),
    }
    annotations.derived(&curve.id, "geometry")?;
    let construction = curve
        .geometry
        .procedural_construction()
        .and_then(|id| constructions.get(id))
        .copied();
    let edge = &mut ir.geometry.edges[found.edge];
    edge.set_param_range(Some(found.range));
    annotations.derived(&edge.id, "carrier")?;
    if found.tolerance.is_some() {
        edge.tolerance = found.tolerance;
        annotations.derived(&edge.id, "tolerance")?;
    }
    if let Some(construction) = construction {
        let procedure = &mut ir.geometry.procedural_curves[construction];
        let context = support_context(procedure.definition())
            .filter(|context| context.parameter_range() != found.range)
            .and_then(|context| {
                // A stored parameter curve keeps its own interval.
                let stored = DirectedParameterRange::new(context.parameter_range().endpoints());
                let mut sides = context.sides().clone();
                for pcurve in sides.iter_mut().filter_map(|side| side.pcurve.as_mut()) {
                    pcurve.parameter_range = pcurve.parameter_range.or(stored.ok());
                }
                IntcurveSupportContext::without_discontinuities(sides, found.range.endpoints()).ok()
            });
        if let Some(context) = context {
            procedure.edit_definition(|definition| match definition {
                ProceduralCurveDefinition::Intersection { context: held, .. }
                | ProceduralCurveDefinition::SurfaceCurve {
                    family: SurfaceCurveFamily::Parametric { context: held, .. },
                    ..
                } => *held = context,
                _ => {}
            });
        }
        if let Some(fit) = found.fit {
            procedure
                .set_cache_fit_tolerance(Some(fit))
                .map_err(CodecError::malformed)?;
        }
        annotations.derived(&procedure.id, "definition")?;
    }
    for (coedge, geometry, fit) in found.pcurves {
        let id = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "section", "pcurve"),
            ir.geometry.pcurves.len(),
            PcurveId::mint,
        )?;
        crate::assemble::annotate(
            annotations,
            &id,
            "section",
            None,
            "section_pcurve",
            cadmpeg_ir::Exactness::Derived,
        )?;
        ir.geometry.pcurves.push(Pcurve {
            id: id.clone(),
            geometry,
            metadata: PcurveMetadata::general(
                None,
                FiniteVector::new(found.range.endpoints()),
                Some(fit),
            ),
        });
        let coedge = &mut ir.geometry.coedges[coedge];
        let against = coedge.sense == Sense::Reversed;
        coedge.pcurves.push(
            PcurveUse::over(id, found.range.endpoints(), against).map_err(CodecError::malformed)?,
        );
        annotations.derived(&coedge.id, "pcurves")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
