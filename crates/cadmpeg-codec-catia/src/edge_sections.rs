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

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, ResourceLimit};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::sampled::{PolylineCurve, PolylineSamples};
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::{CurveId, FaceId, PcurveId, ProceduralCurveId, SurfaceId};
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::ParameterInterval;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector};
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength};
use cadmpeg_ir::topology::{EdgeCarrier, PcurveUse, Sense};
use cadmpeg_ir::AnnotationBuilder;

use crate::families::freeform::rolling_ball_patch::fit_refusable_edge;
use crate::loss::CatiaLossCode;
use crate::nurbs::support_context;
use crate::places::first_by_id;

mod exact;
mod fit;
mod trace;

use crate::support::{Foot, Support};
use fit::{SectionPoint, Sides};
use trace::{Outlines, Trace};

const LARGEST_TOLERANCE_MM: f64 = 0.1;
const UNDISPLAYED_MM: f64 = 0.2;
const VERTEX_MM: f64 = crate::families::ENDPOINT_MATCH_TOLERANCE_MM;
const TOLERANCE_STEP_MM: f64 = 1.0e-9;
const PARAMETER_CURVE_MM: f64 = 1.0e-2;
const EXACT_POINTS: usize = 5;
// resource-cap: MAX_SURFACE_PAIRS = 2
const MAX_SURFACE_PAIRS: usize = 28;
const LIFT_STEPS: u32 = 16;
const STATION_SHARE: f64 = 1.0e-3;

struct Use<'ir> {
    coedge: usize,
    face: &'ir FaceId,
    sense: Sense,
}

struct Target<'ir> {
    edge: usize,
    curve: Option<usize>,
    ends: [Point3; 2],
    uses: Vec<Use<'ir>>,
    surfaces: Vec<(&'ir SurfaceId, Option<usize>)>,
}

struct Completed {
    edge: usize,
    curve: Option<usize>,
    geometry: SolvedCurveGeometry,
    range: ParameterInterval,
    fit: Option<f64>,
    tolerance: Option<PositiveLength>,
    pcurves: Vec<(usize, PcurveGeometry, FitTolerance)>,
    assumed: bool,
}

pub(crate) fn complete(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut Annotations,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    complete_curves(ctx, ir, annotations, losses)?;
    complete_parameter_curves(ctx, ir, annotations)
}

/// Give the other faces of an edge their parameter curves where a record states
/// the edge curve and the parameter curve on one face only.
fn complete_parameter_curves(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut Annotations,
) -> Result<(), CodecError> {
    let edges = edges_with_some_parameter_curves(ir);
    if edges.is_empty() {
        return Ok(());
    }
    let targets = targets(ir, &edges);
    let index = ModelIndex::new_model_only(ir);
    let records = TopologyRecords::new(&ir.geometry);
    let supports = build_supports(&index, &records, &targets);
    let mut found = Vec::new();
    for target in &targets {
        let curve = target
            .curve
            .and_then(|curve| ir.geometry.curves[curve].geometry.solved());
        let (Some(curve), EdgeCarrier::Bounded(_, range)) =
            (curve, &ir.geometry.edges[target.edge].carrier)
        else {
            continue;
        };
        let (surfaces, supports) = target
            .surfaces
            .iter()
            .filter_map(|&surface| Some((surface, supports.get(surface.0)?.as_ref()?)))
            .unzip();
        let sides = Sides { ctx, supports };
        let part = Target {
            surfaces,
            uses: Vec::new(),
            ..*target
        };
        let stations = stations(curve, range.endpoints());
        found.push((
            *range,
            parameter_curves(ir, &sides, &part, curve, &stations)?,
        ));
    }
    let mut builder = AnnotationBuilder::resume(std::mem::take(annotations));
    for (range, pcurves) in found {
        store_parameter_curves(ir, &mut builder, range, pcurves)?;
    }
    *annotations = builder.build();
    Ok(())
}

/// The edges with a parameter curve on some, but not all, of their coedges.
fn edges_with_some_parameter_curves(ir: &CadIr) -> Vec<usize> {
    let mut stated = HashMap::<_, [bool; 2]>::new();
    for coedge in &ir.geometry.coedges {
        let sides = stated.entry(&coedge.edge).or_default();
        sides[usize::from(coedge.pcurves.is_empty())] = true;
    }
    let edges = ir.geometry.edges.iter().enumerate();
    edges
        .filter(|(_, edge)| stated.get(&edge.id) == Some(&[true; 2]))
        .map(|(index, _)| index)
        .collect()
}

fn complete_curves(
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
    let left = u64_from_index(missing.len().checked_sub(completed.len()).ok_or_else(|| {
        CodecError::malformed("CATIA edge section completed count exceeds missing edges")
    })?);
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
        losses.push(sampled_loss_note(sampled));
    }
    if assumed != 0 {
        losses.push(assumed_loss_note(assumed));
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

fn sampled_loss_note(sampled: u64) -> LossNote {
    CatiaLossCode::GeometryPointRunEdgeSampled
        .note(format!(
            "{sampled} edges have an adjacent surface that is not resolved, or surfaces without a common section at the edge; each edge is the polyline through its display points."
        ))
        .with_count(sampled)
}

fn assumed_loss_note(assumed: u64) -> LossNote {
    CatiaLossCode::GeometryEdgeSectionAssumed
        .note(format!(
            "{assumed} edges have no display points, and their vertices do not fix the curve; each edge is the line, the section arc nearest to its chord, or the border of an adjacent NURBS surface."
        ))
        .with_count(assumed)
}

/// Re-run section resolution for polyline edges adjacent to surfaces that
/// gained NURBS caches after the initial `complete` pass.
pub(crate) fn upgrade_sampled(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut Annotations,
    losses: &mut Vec<LossNote>,
    cached: &HashSet<SurfaceId>,
) -> Result<(), CodecError> {
    if cached.is_empty() {
        return Ok(());
    }
    let sampled_edges = sampled_edges_touching(ir, cached);
    if sampled_edges.is_empty() {
        return Ok(());
    }
    let indices = sampled_edges
        .iter()
        .map(|&(edge, _)| edge)
        .collect::<Vec<_>>();
    let traces = sampled_edges
        .into_iter()
        .map(|(edge, interior)| {
            (
                edge,
                Trace {
                    interior,
                    sag: None,
                },
            )
        })
        .collect::<HashMap<_, _>>();
    let targets = targets(ir, &indices);
    let geometry = &ir.geometry;
    let index = ModelIndex::new_model_only(ir);
    let records = TopologyRecords::new(geometry);
    let supports = build_supports(&index, &records, &targets);
    let lookup = Lookup {
        ctx,
        ir,
        supports: &supports,
        records: &records,
    };
    let mut upgraded = Vec::new();
    for target in &targets {
        let Some(trace) = traces.get(&target.edge) else {
            continue;
        };
        let (found, _) = lookup.resolve(target, Some(trace))?;
        if let Some(next) =
            found.filter(|found| !matches!(found.geometry, SolvedCurveGeometry::Polyline(_)))
        {
            upgraded.push(next);
        }
    }
    if upgraded.is_empty() {
        return Ok(());
    }
    let upgraded_count = u64_from_index(upgraded.len());
    let assumed_added = u64_from_index(upgraded.iter().filter(|found| found.assumed).count());
    let constructions = first_by_id(
        ir.geometry
            .procedural_curves
            .iter()
            .enumerate()
            .map(|(position, item)| (&item.id, position)),
    )
    .into_iter()
    .map(|(id, position)| (id.clone(), position))
    .collect::<HashMap<_, _>>();
    let mut builder = AnnotationBuilder::resume(std::mem::take(annotations));
    for found in upgraded {
        store(ir, &mut builder, &constructions, found)?;
    }
    *annotations = builder.build();
    adjust_loss_count(
        losses,
        CatiaLossCode::GeometryPointRunEdgeSampled,
        upgraded_count,
        false,
        sampled_loss_note,
    )?;
    if assumed_added != 0 {
        adjust_loss_count(
            losses,
            CatiaLossCode::GeometryEdgeSectionAssumed,
            assumed_added,
            true,
            assumed_loss_note,
        )?;
    }
    Ok(())
}

fn adjust_loss_count(
    losses: &mut Vec<LossNote>,
    code: CatiaLossCode,
    delta: u64,
    add: bool,
    make_note: fn(u64) -> LossNote,
) -> Result<(), CodecError> {
    let kind = code.kind();
    if let Some(position) = losses
        .iter()
        .rposition(|note| note.code == kind && note.count.is_some())
    {
        let current = losses[position].count.unwrap_or(0);
        let next = if add {
            current
                .checked_add(delta)
                .ok_or_else(|| CodecError::malformed("CATIA edge section loss count overflow"))?
        } else {
            current
                .checked_sub(delta)
                .ok_or_else(|| CodecError::malformed("CATIA edge section loss count underflow"))?
        };
        if next == 0 {
            losses.remove(position);
        } else {
            losses[position] = make_note(next);
        }
    } else if add && delta != 0 {
        losses.push(make_note(delta));
    }
    Ok(())
}

fn sampled_edges_touching(ir: &CadIr, cached: &HashSet<SurfaceId>) -> Vec<(usize, Vec<Point3>)> {
    let geometry = &ir.geometry;
    let records = TopologyRecords::new(geometry);
    let mut touches_cached = HashSet::new();
    for coedge in &geometry.coedges {
        let surface = records.coedge_surface(coedge);
        if surface.is_some_and(|surface| cached.contains(&surface.id)) {
            touches_cached.insert(&coedge.edge);
        }
    }
    geometry
        .edges
        .iter()
        .enumerate()
        .filter_map(|(edge_index, edge)| {
            if !touches_cached.contains(&edge.id) {
                return None;
            }
            let SolvedCurveGeometry::Polyline(polyline) = edge
                .curve()
                .and_then(|id| records.curves(id.as_str())?.geometry.solved())?
            else {
                return None;
            };
            let count = polyline.point_count();
            if count < 2 {
                return None;
            }
            let mut interior = polyline
                .points()
                .skip(1)
                .map(FinitePoint3::get)
                .collect::<Vec<_>>();
            interior.pop();
            Some((edge_index, interior))
        })
        .collect()
}

const fn is_solved(geometry: &CurveGeometry) -> bool {
    !matches!(
        geometry.solved(),
        None | Some(SolvedCurveGeometry::Unknown { .. })
    )
}

fn missing_edges(ir: &CadIr) -> Vec<usize> {
    let records = TopologyRecords::new(&ir.geometry);
    ir.geometry
        .edges
        .iter()
        .enumerate()
        .filter(|(_, edge)| {
            !edge
                .curve()
                .and_then(|id| records.curves(id.as_str()))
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
    let records = TopologyRecords::new(geometry);
    let mut wanted = first_by_id(
        missing
            .iter()
            .map(|&edge| (&geometry.edges[edge].id, Vec::<Use<'ir>>::new())),
    );
    for (index, coedge) in geometry.coedges.iter().enumerate() {
        if let (Some(uses), Some(owner)) = (
            wanted.get_mut(&coedge.edge),
            records.loops(coedge.owner_loop.as_str()),
        ) {
            uses.push(Use {
                coedge: index,
                face: &owner.face,
                sense: coedge.sense,
            });
        }
    }
    missing
        .iter()
        .filter_map(|&index| {
            let edge = &geometry.edges[index];
            let ends = edge.ends.as_ref()?;
            let position = |vertex: &cadmpeg_ir::ids::VertexId| {
                let point = records.points(records.vertices(vertex.as_str())?.point.as_str())?;
                Some(point.position().get())
            };
            let uses = wanted.remove(&edge.id)?;
            let mut surfaces = Vec::<(&SurfaceId, Option<usize>)>::new();
            for item in &uses {
                let surface = &records.faces(item.face.as_str())?.surface;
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

fn curves(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    missing: &[usize],
) -> Result<(Vec<Completed>, bool, bool), CodecError> {
    let targets = targets(ir, missing);
    let geometry = &ir.geometry;
    let index = ModelIndex::new_model_only(ir);
    let records = TopologyRecords::new(geometry);
    let supports = build_supports(&index, &records, &targets);
    let outlines = Outlines::new(ir)?;
    let lookup = Lookup {
        ctx,
        ir,
        supports: &supports,
        records: &records,
    };
    let mut completed = Vec::new();
    let mut pairs_capped = false;
    for target in &targets {
        let trace = trace(&outlines, target);
        let (found, edge_capped) = lookup.resolve(target, trace.as_ref())?;
        let resolved = found.or_else(|| polyline(target, &trace.or_else(|| short(target))?));
        if resolved.is_none() && edge_capped {
            pairs_capped = true;
        }
        completed.extend(resolved);
    }
    Ok((completed, outlines.exhausted(), pairs_capped))
}

fn build_supports<'index, 'ir>(
    index: &'index ModelIndex<'ir>,
    records: &TopologyRecords<'ir>,
    targets: &[Target<'ir>],
) -> BTreeMap<SurfaceId, Option<Support<'index, 'ir>>>
where
    'ir: 'index,
{
    let mut supports = BTreeMap::new();
    for (id, _) in targets.iter().flat_map(|target| &target.surfaces) {
        if supports.contains_key(*id) {
            continue;
        }
        let support = match records.surfaces(id.as_str()) {
            Some(surface) => Support::new(index, surface),
            None => None,
        };
        supports.insert((*id).clone(), support);
    }
    supports
}

struct Lookup<'a, 'ctx, 'index, 'ir> {
    ctx: &'a DecodeContext<'ctx>,
    ir: &'ir CadIr,
    supports: &'a BTreeMap<SurfaceId, Option<Support<'index, 'ir>>>,
    records: &'a TopologyRecords<'ir>,
}

impl<'ir> Lookup<'_, '_, '_, 'ir> {
    fn resolve(
        &self,
        target: &Target<'ir>,
        trace: Option<&Trace>,
    ) -> Result<(Option<Completed>, bool), CodecError> {
        let geometry = &self.ir.geometry;
        let beside = target
            .surfaces
            .iter()
            .map(|(id, _)| self.supports.get(*id).and_then(Option::as_ref))
            .collect::<Option<Vec<_>>>();
        let context = target
            .curve
            .and_then(|curve| geometry.curves[curve].geometry.procedural_construction())
            .and_then(|id| self.records.procedural_curves(id.as_str()))
            .and_then(|construction| support_context(construction.definition()));
        let stored = coedge_pcurves(self.ir, target, self.records);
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
                    ctx: self.ctx,
                    supports: pair.iter().map(|&side| beside[side]).collect(),
                };
                let Some(next) = between(self.ir, &sides, &part, &candidates, stored_hints, trace)?
                else {
                    continue;
                };
                let others = Sides {
                    ctx: self.ctx,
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
            found = lift_on_resolved(self.ctx, target, self.supports, &candidates)?;
        }
        Ok((found, edge_capped))
    }
}

fn pairs(count: usize) -> (Vec<Vec<usize>>, bool) {
    match count {
        0 => (Vec::new(), false),
        1 | 2 => (vec![(0..count).collect()], false),
        _ => {
            let mut result = Vec::new();
            for first in 0..count {
                let Some(start) = first.checked_add(1) else {
                    break;
                };
                for second in start..count {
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

fn lies_on(others: &Sides<'_, '_, '_, '_>, found: &Completed) -> Result<bool, CodecError> {
    if others.supports.is_empty() {
        return Ok(true);
    }
    let [low, high] = found.range.endpoints();
    let mut near = Vec::new();
    for step in 0..=LIFT_STEPS {
        let fraction = f64::from(step) / f64::from(LIFT_STEPS);
        let point = finite_or_refusal(cadmpeg_ir::eval::decode::curve_point(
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
    if found.is_none() {
        found = match trace {
            None => border(ir, sides, target)?,
            Some(trace) => displayed_border(ir, sides, target, trace)?,
        };
    }
    Ok(found)
}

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

#[derive(Clone, Copy)]
struct PcurveCandidate<'a> {
    surface: &'a SurfaceId,
    geometry: &'a PcurveGeometry,
    range: [f64; 2],
}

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

fn coedge_pcurves<'a>(
    ir: &'a CadIr,
    target: &Target<'a>,
    records: &TopologyRecords<'a>,
) -> Vec<PcurveCandidate<'a>> {
    let mut candidates = Vec::new();
    for item in &target.uses {
        let Some(face) = records.faces(item.face.as_str()) else {
            continue;
        };
        for pcurve_use in &ir.geometry.coedges[item.coedge].pcurves {
            let Some(pcurve) = records.pcurves(pcurve_use.pcurve.as_str()) else {
                continue;
            };
            let Some(range) = pcurve.stated_range_of(pcurve_use) else {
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
    Points(Vec<Point3>),
}

#[derive(Clone, Copy)]
struct Hint<'a> {
    geometry: &'a PcurveGeometry,
    range: [f64; 2],
}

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
        let Some(expected_points) = usize::try_from(LIFT_STEPS)
            .ok()
            .and_then(|steps| steps.checked_add(1))
        else {
            continue;
        };
        if points.len() != expected_points {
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
        let corners = candidate.geometry.breaks_between(low, high);
        if forward_geom && start_param < end_param {
            let corners: Vec<f64> = corners.collect();
            if let Some(found) =
                fitted_lift(sides, target, (range, &corners), along, &hints()?, at_raw)?
            {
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
            let mut corners: Vec<f64> = corners
                .map(|corner| low + (corner - p_first) / (p_last - p_first) * (high - low))
                .collect();
            corners.sort_by(f64::total_cmp);
            let endpoint_miss = if forward_geom { along } else { against };
            if let Some(found) = fitted_lift(
                sides,
                target,
                (range, &corners),
                endpoint_miss,
                &hints()?,
                at_mapped,
            )? {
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
    (range, corners): (ParameterInterval, &[f64]),
    at: &impl Fn(f64) -> Result<Option<Point3>, ResourceLimit>,
) -> Result<Option<cadmpeg_ir::geometry::nurbs::NurbsCurve>, ResourceLimit> {
    const LINEAR_TOL_MM: f64 = 1.0e-8;
    let [low, high] = range.endpoints();
    let (Some(start), Some(end)) = (at(low)?, at(high)?) else {
        return Ok(None);
    };
    let chord = end.vector_from(start);
    let samples = (1..LIFT_STEPS).map(|step| f64::from(step) / f64::from(LIFT_STEPS));
    let corners = corners.iter().map(|corner| (corner - low) / (high - low));
    for fraction in samples.chain(corners) {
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
    (range, corners): (ParameterInterval, &[f64]),
    miss: f64,
    hints: &[Option<Hint<'_>>],
    at: impl Fn(f64) -> Result<Option<Point3>, ResourceLimit>,
) -> Result<Option<Completed>, CodecError> {
    // A corner where the sides give no point is left out.
    let mut measured = Vec::with_capacity(corners.len());
    for &corner in corners {
        if at(corner)?.is_some() {
            measured.push(corner);
        }
    }
    let corners = measured.as_slice();
    let linear = collinear_curve((range, corners), &at)?;
    let is_linear = linear.is_some();
    let fit_from = |seeds: &[f64]| {
        fit_refusable_edge(
            range.endpoints(),
            seeds,
            |parameter| Ok::<_, ResourceLimit>(at(parameter)?.map(<[f64; 3]>::from)),
            fit::FIT_TARGET_MM,
        )
    };
    // Next to a corner a span can have no point where the fit from the range
    // alone has one.
    let fit_curve = || match fit_from(corners)? {
        None if !corners.is_empty() => fit_from(&[]),
        found => Ok(found),
    };
    let Some(mut geometry) = (match linear {
        Some(curve) => Some(SolvedCurveGeometry::Nurbs(curve)),
        None => fit_curve()?.map(SolvedCurveGeometry::Nurbs),
    }) else {
        return Ok(None);
    };
    let [low, high] = range.endpoints();
    // Each station, with whether it is a corner.
    let mut stations: Vec<(f64, bool)> = (0..LIFT_STEPS)
        .map(|step| ((f64::from(step) + 0.5) / f64::from(LIFT_STEPS), false))
        .chain(
            corners
                .iter()
                .map(|corner| ((corner - low) / (high - low), true)),
        )
        .collect();
    stations.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut near = Vec::new();
    let mut check_midpoints =
        |geometry: &SolvedCurveGeometry| -> Result<Option<(f64, f64)>, ResourceLimit> {
            let mut max_distance = miss;
            let mut max_lift_error = 0.0_f64;
            near.clear();
            for &(fraction, corner) in &stations {
                let parameter = low + (high - low) * fraction;
                let point = finite_or_refusal(cadmpeg_ir::eval::decode::curve_point(
                    sides.ctx, geometry, parameter,
                ))?;
                let (Some(point), Some(lifted)) = (point, at(parameter)?) else {
                    return Ok(None);
                };
                let lift_error = point.get().distance(lifted);
                let gap = match hinted_distance(sides, hints, fraction, point.get(), &mut near)? {
                    Some(gap) => gap,
                    None if corner => 0.0,
                    None => return Ok(None),
                };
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

fn tolerance(distance: f64) -> Option<PositiveLength> {
    (distance <= LARGEST_TOLERANCE_MM)
        .then(|| PositiveLength::new(distance + TOLERANCE_STEP_MM))
        .flatten()
}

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
    let reach = LARGEST_TOLERANCE_MM + 0.5 * longest;
    let mut track = Vec::<SectionPoint>::new();
    for seed in seeds {
        let Some(at) = sides.section_point(seed, starts(track.last()), reach)? else {
            return Ok(None);
        };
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
        return exact_curve(ir, sides, target, found);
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
    let geometry = SolvedCurveGeometry::Nurbs(fit.curve);
    let pcurves = parameter_curves(ir, sides, target, &geometry, &fit.knots)?;
    Ok(Some(Completed {
        edge: target.edge,
        curve: target.curve,
        geometry,
        range,
        fit: Some(fit.distance),
        tolerance: Some(stated),
        pcurves,
        assumed: false,
    }))
}

fn exact_curve(
    ir: &CadIr,
    sides: &Sides<'_, '_, '_, '_>,
    target: &Target<'_>,
    found: exact::Section,
) -> Result<Option<Completed>, CodecError> {
    let (Some(stated), Ok(range)) = (
        tolerance(found.distance),
        ParameterInterval::new(found.range),
    ) else {
        return Ok(None);
    };
    let stations = stations(&found.curve, found.range);
    let pcurves = parameter_curves(ir, sides, target, &found.curve, &stations)?;
    Ok(Some(Completed {
        edge: target.edge,
        curve: target.curve,
        geometry: found.curve,
        range,
        fit: None,
        tolerance: (found.distance > ir.tolerances.linear.get()).then_some(stated),
        pcurves,
        assumed: false,
    }))
}

/// Parameters over `range`: equal steps, and the knots between them.
fn stations(curve: &SolvedCurveGeometry, range: [f64; 2]) -> Vec<f64> {
    let [low, high] = range;
    let step = (high - low) / f64::from(LIFT_STEPS);
    let mut inner = (1..LIFT_STEPS)
        .map(|index| low + step * f64::from(index))
        .collect::<Vec<_>>();
    if let SolvedCurveGeometry::Nurbs(curve) = curve {
        inner.extend(curve.knots().iter().copied());
    }
    inner.sort_by(f64::total_cmp);
    let mut stations = vec![low];
    for parameter in inner {
        let last = stations.last().copied().unwrap_or(low);
        if parameter - last > STATION_SHARE * step && high - parameter > STATION_SHARE * step {
            stations.push(parameter);
        }
    }
    stations.push(high);
    stations
}

/// Whether the image of `curve` in the parameters of `surface` has a closed
/// form: a line or a conic on an analytic surface.
const fn has_closed_form(curve: &SolvedCurveGeometry, surface: &SolvedSurfaceGeometry) -> bool {
    matches!(
        curve,
        SolvedCurveGeometry::Line(_)
            | SolvedCurveGeometry::Circle(_)
            | SolvedCurveGeometry::Ellipse(_)
            | SolvedCurveGeometry::Parabola(_)
            | SolvedCurveGeometry::Hyperbola(_)
    ) && matches!(
        surface,
        SolvedSurfaceGeometry::Plane(_)
            | SolvedSurfaceGeometry::Cylinder(_)
            | SolvedSurfaceGeometry::Cone(_)
            | SolvedSurfaceGeometry::Sphere(_)
            | SolvedSurfaceGeometry::Torus(_)
    )
}

/// The images of the edge on the coedges that state none. An image that has a
/// closed form takes no spline.
fn parameter_curves(
    ir: &CadIr,
    sides: &Sides<'_, '_, '_, '_>,
    target: &Target<'_>,
    curve: &SolvedCurveGeometry,
    parameters: &[f64],
) -> Result<Vec<(usize, PcurveGeometry, FitTolerance)>, CodecError> {
    let mut pcurves = Vec::new();
    for (side, (_, coedge)) in target.surfaces.iter().enumerate() {
        let stated = sides.supports[side]
            .solved()
            .is_some_and(|surface| has_closed_form(curve, surface));
        let Some(coedge) =
            coedge.filter(|&index| !stated && ir.geometry.coedges[index].pcurves.is_empty())
        else {
            continue;
        };
        if let Some((image, distance)) = fit::parameter_curve(sides, side, curve, parameters)? {
            if distance <= PARAMETER_CURVE_MM {
                pcurves.push((
                    coedge,
                    image,
                    FitTolerance::try_new(distance).map_err(CodecError::malformed)?,
                ));
            }
        }
    }
    Ok(pcurves)
}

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
        return Ok(
            exact_curve(ir, sides, target, found)?.map(|found| Completed {
                assumed: contact,
                ..found
            }),
        );
    }
    let chord = Trace {
        interior: Vec::new(),
        sag: None,
    };
    let assumed = contact || short(target).is_none();
    let Some(found) = section(ir, sides, target, &chord, !contact)? else {
        return Ok(None);
    };
    if contact && !meets(sides.ctx, &found, target.ends)? {
        return Ok(None);
    }
    Ok(Some(Completed { assumed, ..found }))
}

fn border(
    ir: &CadIr,
    sides: &Sides<'_, '_, '_, '_>,
    target: &Target<'_>,
) -> Result<Option<Completed>, CodecError> {
    let Some(found) = exact::border(sides, target.ends)? else {
        return Ok(None);
    };
    Ok(
        exact_curve(ir, sides, target, found)?.map(|found| Completed {
            assumed: true,
            ..found
        }),
    )
}

fn displayed_border(
    ir: &CadIr,
    sides: &Sides<'_, '_, '_, '_>,
    target: &Target<'_>,
    trace: &Trace,
) -> Result<Option<Completed>, CodecError> {
    let points = passed(target, &trace.interior);
    let Some(found) = exact::displayed_border(sides, target.ends, &points)? else {
        return Ok(None);
    };
    Ok(
        exact_curve(ir, sides, target, found)?.map(|found| Completed {
            assumed: trace.interior.is_empty(),
            ..found
        }),
    )
}

fn meets(
    ctx: &DecodeContext<'_>,
    found: &Completed,
    ends: [Point3; 2],
) -> Result<bool, ResourceLimit> {
    for (parameter, end) in found.range.endpoints().into_iter().zip(ends) {
        let point = finite_or_refusal(cadmpeg_ir::eval::decode::curve_point(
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

fn short(target: &Target<'_>) -> Option<Trace> {
    (target.ends[0].distance(target.ends[1]) <= UNDISPLAYED_MM).then(|| Trace {
        interior: Vec::new(),
        sag: None,
    })
}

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
    ir.geometry.curves.push(Curve::new(
        id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
    ));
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
        crate::nurbs::set_support_range(procedure, found.range);
        if let Some(fit) = found.fit {
            procedure
                .set_cache_fit_tolerance(Some(fit))
                .map_err(CodecError::malformed)?;
        }
        annotations.derived(&procedure.id, "definition")?;
    }
    store_parameter_curves(ir, annotations, found.range, found.pcurves)
}

fn store_parameter_curves(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    range: ParameterInterval,
    pcurves: Vec<(usize, PcurveGeometry, FitTolerance)>,
) -> Result<(), CodecError> {
    for (coedge, geometry, fit) in pcurves {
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
                FiniteVector::new(range.endpoints()),
                Some(fit),
            ),
        });
        let coedge = &mut ir.geometry.coedges[coedge];
        let against = coedge.sense == Sense::Reversed;
        coedge
            .pcurves
            .push(PcurveUse::over(id, range.endpoints(), against).map_err(CodecError::malformed)?);
        annotations.derived(&coedge.id, "pcurves")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
