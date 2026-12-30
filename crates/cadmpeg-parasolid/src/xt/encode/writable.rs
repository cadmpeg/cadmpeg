// SPDX-License-Identifier: Apache-2.0
//! Carrier reduction before XT writing.
//!
//! [`writable_model`] states every carrier in a family the XT writers emit
//! where an exact or cached form exists. A placed carrier becomes its basis
//! with the placement applied to the basis coordinates. A surface
//! intersection whose solved cache is its chart stays procedural, and the
//! transmit writer states its INTERSECTION record. The chart must read back
//! with its parameters, and the reader takes them from the written supports.
//! Where a chart does not follow the cache of a blend, it names the blend
//! itself, as a surface without a face beside the cache. Every other
//! procedural carrier with a solved cache becomes that cache, and the result names each
//! such construction, and each edge whose interval the cache drops, so the
//! host charges the reduction in its own loss vocabulary. An edge curve that
//! states only a construction with no XT record becomes a curve fitted to that
//! construction, and the result names it. A carrier that no
//! face, edge, coedge, support of a procedural curve carrier, or record of a
//! cacheless procedural carrier names and that has no written family is
//! omitted, and the result names it. An unreferenced cacheless surface
//! curve is omitted and named apart, because the XT reader reads an
//! `SP_CURVE` only through the EDGE or FIN that references it. An unreferenced procedural surface
//! that the transmit writer states with every surface and curve its
//! construction names stays, with those carriers. A parameter-space curve whose surface coordinate is a polar angle has no
//! rational B-spline form. A polar-harmonic or polar-NURBS pcurve whose uses
//! are all on coedges whose edge states a 3D curve becomes a fitted B-curve on
//! the same parameter, and the result names its uses. Any other polar use on
//! a coedge whose edge states a 3D curve is omitted, and the result names it. An edge on a degenerate curve states no curve, because XT has no
//! point-curve record, and the result names it. An edge on such a curve that
//! starts and ends at one vertex becomes that vertex. A constant-radius blend whose
//! radius sign disagrees with its first support's offset side is named,
//! because a `BLEND_SURF` states the radius sign by that side. A POLYLINE
//! states the parameter `base_parm + i` at position `i`, so a polyline curve
//! with no source parameters is named: the writers state its sample indices
//! as its parameters. A `SWEPT_SURF` states a unit direction, so a linear
//! sweep whose sweep vector is not a unit vector is named: the writers state
//! the unit direction and scale the sweep parameter. An `OFFSET_SURF`
//! continues a B-spline support linearly outside its knot rectangle, so an
//! offset that ends a B-spline support at that rectangle is named. A cacheless
//! procedural carrier is opaque where no record states its construction or a
//! carrier that the construction names. A face whose
//! surface rests on an opaque carrier is omitted, and an edge whose curve rests
//! on one states no curve; the result names both. An XT EDGE bounds its curve
//! by its vertices, so an edge with no interval on a degree-1 polynomial
//! B-curve whose domain ends are not its vertices is named: the reader reads
//! the interval between the points of the control polyline nearest the
//! vertices. Every other carrier stays as decoded, and the writers refuse it.

use cadmpeg_ir::index::records::TopologyRecords;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, ResourceLimit};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::pcurve::Pcurve;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::{
    blends::BlendRadiusLaw, procedural_curves::ProceduralCurveDefinition,
    procedural_surfaces::ProceduralSurfaceDefinition, CurveGeometry, SolvedCurveGeometry,
    SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    CurveId, EdgeId, LoopId, PcurveId, ProceduralSurfaceId, SurfaceId, VertexId,
};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::{Coedge, Edge, EdgeCarrier, PcurveUse};
use cadmpeg_lower::curve_fits::{with_fitted_curves, FittedCurves};
use cadmpeg_lower::edge_ranges::edges_with_directed_uses;
use cadmpeg_lower::solved_form_pcurves::with_redrawn_pcurves;

use super::construction::{
    curve_has_record, surface_has_record, CarrierId, NamedCarriers, SurfaceCurveRecord,
};
use super::describe;
use super::parts::PartStructure;
use super::profile::EmitterProfile;
use super::transmit::intersection::{chart, written_surface, ChartIndex, FoundSteps};
use super::transmit::{
    restated_sweep_length, write_stream, FinInterval, FinIntervals, TRANSMIT_DESCRIPTION,
};
use crate::xt::carrier::geometry_work::{
    model_geometry_work_limit, GeometryWorkBudget, MAX_ADAPTIVE_GEOMETRY_WORK,
    MAX_FIN_PCURVE_CHECK_GEOMETRY_WORK,
};
use crate::xt::carrier::pcurves::{
    ordered_parameter_range, pcurve_endpoint_check_with_index_and_budget, pcurve_parameter_range,
    PcurveEndpointCheck,
};
use crate::xt::emitted::polar_fit::fitted_polar_pcurve;
use crate::xt::project::{canonical_trim_range, polyline_vertex_range, range_points, EdgeEnds};
pub use edge_forms::exact_edge_pcurve_uses;
use edge_forms::without_point_edges;
use opaque::{curve_supports, without_opaque_carriers};
pub use opaque::{OmittedFace, OpaqueOmission};

mod ball_supports;
mod edge_forms;

/// The family of one reduced or omitted carrier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CarrierFamily {
    /// A surface carrier.
    Surface,
    /// A curve carrier.
    Curve,
}

/// One procedural carrier stated as its solved cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReducedProcedural {
    pub(crate) carrier: CarrierFamily,
    pub(crate) id: String,
    /// The procedural construction kind.
    pub construction: String,
}

/// Why the XT writers omit one unreferenced carrier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OmissionReason {
    /// The XT writers state no record family for the carrier.
    NoRecordFamily,
    /// The carrier is a cacheless surface curve. The XT reader reads an
    /// `SP_CURVE` only through the EDGE or FIN that references it.
    SurfaceCurveWithoutEdge,
}

/// One unreferenced carrier that the XT writers omit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OmittedCarrier {
    /// The carrier family.
    pub carrier: CarrierFamily,
    pub(crate) id: String,
    /// The carrier kind.
    pub kind: String,
    /// Why the writers omit the carrier.
    pub reason: OmissionReason,
}

/// One parameter-space curve use of a coedge that the XT writers restate or
/// omit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PcurveUseRecord {
    /// The coedge that states the use.
    pub coedge: String,
    pub(crate) pcurve: String,
    /// The parameter-space curve kind.
    pub kind: String,
}

/// The model the XT writers read, the procedural constructions it reduces,
/// and the carriers it omits.
pub struct WritableModel<'a> {
    /// The model with every reducible carrier stated in a written family.
    pub ir: Cow<'a, CadIr>,
    /// The procedural carriers stated as their solved caches.
    pub reduced: Vec<ReducedProcedural>,
    /// The unreferenced carriers with no written family.
    pub omitted: Vec<OmittedCarrier>,
    /// The polar parameter-space curve uses on edges that state a 3D curve
    /// with no fitted B-spline form, the uses of curves that have no image on
    /// the spline that states their swept surface, and the uses beside the one
    /// curve that a FIN states.
    pub omitted_pcurves: Vec<PcurveUseRecord>,
    /// The polar parameter-space curve uses on edges that state a 3D curve,
    /// stated as a fitted B-spline on the same parameter.
    pub fitted_pcurves: Vec<PcurveUseRecord>,
    /// The curves of edges that state only a construction with no XT record,
    /// stated as a curve computed from it within the tolerance of the model.
    pub fitted_curves: Vec<String>,
    /// What the ranges between the vertices of edges on those curves assume or
    /// change, one text for each vertex or edge.
    pub fitted_curve_assumptions: Vec<String>,
    /// The constant-radius blend constructions whose radius sign disagrees
    /// with the offset side of their first support. A `BLEND_SURF` states the
    /// radius sign by that side, so the written radius takes the side's sign.
    pub restated_blend_radii: Vec<String>,
    /// The edges whose carrier is a degenerate curve. XT has no point-curve
    /// record, so each such edge states no curve; its vertices state the point.
    pub degenerate_edge_curves: Vec<String>,
    /// Edges that are one point: the loop states their vertex alone.
    pub point_edges: Vec<String>,
    /// The edges whose interval the solved cache of their reduced procedural
    /// carrier drops: the interval leaves the cache knot domain, or its ends
    /// miss the edge vertices beyond the edge and vertex tolerances.
    pub dropped_edge_intervals: Vec<String>,
    /// The polyline curves with no source parameters. A POLYLINE states the
    /// parameter `base_parm + i` at position `i`, so the writers state the
    /// sample index as the parameter of each such curve.
    pub indexed_polylines: Vec<String>,
    /// The parameter-space curve uses whose ends the reader rejects: over the
    /// interval that the FIN states, the ends evaluate through the face
    /// surface and miss the edge vertices beyond the reader's allowance, or
    /// a pcurve with no range reaches the edge vertices over no interval.
    pub unreached_pcurves: Vec<PcurveUseRecord>,
    /// The linear sweep constructions whose sweep vector is not a unit
    /// vector. A `SWEPT_SURF` states a unit direction, so the writers state
    /// the unit direction of each such vector and scale the sweep parameter
    /// of every parameter-space curve on the surface by the vector length.
    pub restated_sweep_vectors: Vec<String>,
    /// The offset constructions that end a B-spline support at its knot
    /// rectangle. An `OFFSET_SURF` continues a B-spline support linearly
    /// outside that rectangle, so the writers state each such offset with
    /// that continuation; inside the rectangle the points are the same.
    pub restated_offset_extensions: Vec<String>,
    /// The faces, edge curves, and bodies omitted or restated because they
    /// rest on an opaque carrier.
    pub opaque: OpaqueOmission,
    /// The edges with no interval on a degree-1 polynomial B-curve whose
    /// domain ends are not the edge vertices. An XT EDGE bounds such a curve
    /// by its vertices, so the reader reads the interval between the points
    /// of the control polyline nearest the vertices.
    pub vertex_intervals: Vec<String>,
    found: FoundSteps,
}

impl WritableModel<'_> {
    /// Write the transmit stream of the model as
    /// [`write_transmit_stream_with`](super::write_transmit_stream_with)
    /// does, without a second search of the charts that the model keeps.
    ///
    /// # Errors
    ///
    /// Returns the errors of that function.
    pub fn transmit_stream(
        &self,
        profile: &EmitterProfile<'_>,
        parts: &PartStructure,
    ) -> Result<Vec<u8>, CodecError> {
        write_stream(&self.ir, profile, parts, TRANSMIT_DESCRIPTION, &self.found)
    }
}

/// Return `ir` with placed carriers applied to their bases, procedural
/// carriers stated as their solved caches, unreferenced carriers with no
/// written family omitted, polar-harmonic and polar-NURBS parameter-space
/// curves fitted, and the remaining polar uses on edges with a 3D curve
/// omitted.
///
/// # Errors
///
/// Returns the refusal of an edge-interval evaluation to continue, and the
/// errors of the ranges of fitted edge curves.
pub fn writable_model(ir: &CadIr) -> Result<WritableModel<'_>, CodecError> {
    let source = ir;
    let (ir, further_uses) = with_one_curve_per_fin(Cow::Borrowed(source));
    let (ir, undrawn) = with_redrawn_pcurves(EvaluationAdmission::Standard, ir)?;
    let (ir, point_edges) = without_point_edges(ir);
    let (ir, degenerate_edge_curves) = without_degenerate_edge_curves(ir);
    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let directed: BTreeSet<_> = edges_with_directed_uses(&ir.geometry)
        .into_iter()
        .cloned()
        .collect();
    let FittedCurves {
        ir,
        curves,
        assumptions: fitted_curve_assumptions,
    } = with_fitted_curves(
        &context,
        ir,
        |definition| SurfaceCurveRecord::of(definition).is_none(),
        |edge| directed.contains(&edge.id),
    )?;
    let fitted_curves: Vec<_> = curves.iter().map(ToString::to_string).collect();
    let found = FoundSteps::default();
    let ir = ball_supports::with_ball_supports(ir, &found)?;
    let (ir, mut reduced, mut dropped_edge_intervals) = reduced_model_of(ir, &found)?;
    let rewrite = without_opaque_carriers(ir);
    let (ir, opaque, derived) = (rewrite.ir, rewrite.omission, rewrite.derived);
    reduced.extend(rewrite.reduced);
    reduced.retain(|procedural| {
        procedural.carrier != CarrierFamily::Curve || !fitted_curves.contains(&procedural.id)
    });
    let (ir, mut omitted) = without_unwritten_orphans(ir);
    omitted.splice(0..0, derived);
    let (ir, mut omitted_pcurves, mut fitted_pcurves) = with_fitted_polar_pcurve_uses(ir)?;
    omitted_pcurves.extend(uses_of(source, &undrawn));
    omitted_pcurves.extend(further_uses);
    let (ir, unreached_pcurves) = without_unreached_pcurve_uses(ir)?;
    fitted_pcurves.retain(|fitted| {
        !unreached_pcurves
            .iter()
            .any(|unreached| unreached.coedge == fitted.coedge && unreached.pcurve == fitted.pcurve)
    });
    let restated_blend_radii = restated_blend_radii(&ir);
    let indexed_polylines = indexed_polylines(&ir);
    let restated_sweep_vectors = restated_sweep_vectors(&ir);
    let restated_offset_extensions = restated_offset_extensions(&ir);
    let vertex_intervals = vertex_intervals(&ir)?;
    {
        let records = TopologyRecords::new(&ir.geometry);
        for edge in &ir.geometry.edges {
            let EdgeCarrier::Bounded(curve, interval) = &edge.carrier else {
                continue;
            };
            let Some(CurveGeometry::Solved(SolvedCurveGeometry::Polyline(polyline))) =
                records.curves(curve.as_str()).map(|curve| &curve.geometry)
            else {
                continue;
            };
            let end = |index: usize| {
                polyline
                    .parameter_at(index)
                    .map(cadmpeg_ir::scalar::FiniteReal::get)
            };
            let whole = [end(0), end(polyline.point_count() - 1)];
            if interval.endpoints().map(Some) != whole {
                dropped_edge_intervals.push(edge.id.to_string());
            }
        }
    }
    Ok(WritableModel {
        ir,
        reduced,
        omitted,
        omitted_pcurves,
        fitted_pcurves,
        fitted_curves,
        fitted_curve_assumptions,
        restated_blend_radii,
        degenerate_edge_curves,
        point_edges,
        dropped_edge_intervals,
        indexed_polylines,
        unreached_pcurves,
        restated_sweep_vectors,
        restated_offset_extensions,
        opaque,
        vertex_intervals,
        found,
    })
}

/// Leave the one curve on each coedge that a FIN can state: its local 3D
/// curve, else its first parameter-space curve.
fn with_one_curve_per_fin(ir: Cow<'_, CadIr>) -> (Cow<'_, CadIr>, Vec<PcurveUseRecord>) {
    let kept = |coedge: &Coedge| usize::from(coedge.use_curve.is_none());
    let further = |coedge: &Coedge| coedge.pcurves.len() > kept(coedge);
    if !ir.geometry.coedges.iter().any(further) {
        return (ir, Vec::new());
    }
    let records = cadmpeg_ir::index::records::TopologyRecords::new(&ir.geometry);
    let omitted = ir
        .geometry
        .coedges
        .iter()
        .flat_map(|coedge| {
            let further = coedge.pcurves.iter().skip(kept(coedge));
            further.map(move |use_| (coedge, use_))
        })
        .filter_map(|(coedge, use_)| {
            Some(use_record(
                coedge,
                use_,
                records.pcurves(use_.pcurve.as_str())?,
            ))
        })
        .collect();
    let mut owned = ir.into_owned();
    for coedge in &mut owned.geometry.coedges {
        let kept = kept(coedge);
        coedge.pcurves.truncate(kept);
    }
    (Cow::Owned(owned), omitted)
}

fn uses_of(ir: &CadIr, pcurves: &[PcurveId]) -> Vec<PcurveUseRecord> {
    if pcurves.is_empty() {
        return Vec::new();
    }
    let model = &ir.geometry;
    let named: BTreeSet<_> = pcurves.iter().collect();
    let records: BTreeMap<_, _> = model
        .pcurves
        .iter()
        .filter(|pcurve| named.contains(&pcurve.id))
        .map(|pcurve| (&pcurve.id, pcurve))
        .collect();
    model
        .coedges
        .iter()
        .flat_map(|coedge| coedge.pcurves.iter().map(move |use_| (coedge, use_)))
        .filter_map(|(coedge, use_)| Some(use_record(coedge, use_, records.get(&use_.pcurve)?)))
        .collect()
}

fn vertex_intervals(ir: &CadIr) -> Result<Vec<String>, ResourceLimit> {
    let curves: BTreeMap<&CurveId, &cadmpeg_ir::geometry::Curve> = ir
        .geometry
        .curves
        .iter()
        .filter(|curve| match curve.geometry.solved() {
            Some(SolvedCurveGeometry::Nurbs(nurbs)) => nurbs.degree() == 1 && !nurbs.periodic(),
            _ => false,
        })
        .map(|curve| (&curve.id, curve))
        .collect();
    if curves.is_empty() {
        return Ok(Vec::new());
    }
    let index = EdgeIntervalIndex::new(ir);
    let mut edges = Vec::new();
    for edge in &ir.geometry.edges {
        let EdgeCarrier::Curve(curve) = &edge.carrier else {
            continue;
        };
        let (Some(curve), Some(ends)) = (curves.get(curve), index.ends(edge)) else {
            continue;
        };
        let domain = curve
            .parameter_range
            .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints)
            .or_else(|| match curve.geometry.solved() {
                Some(SolvedCurveGeometry::Nurbs(nurbs)) => {
                    cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(nurbs)
                        .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints)
                }
                _ => None,
            });
        if let Some(domain) = domain {
            if range_meets(&ends, &curve.geometry, domain)? {
                continue;
            }
        }
        if polyline_vertex_range(&curve.geometry, &ends).is_some() {
            edges.push(edge.id.to_string());
        }
    }
    Ok(edges)
}

fn without_degenerate_edge_curves(ir: Cow<'_, CadIr>) -> (Cow<'_, CadIr>, Vec<String>) {
    let degenerate: BTreeSet<CurveId> = ir
        .geometry
        .curves
        .iter()
        .filter(|curve| {
            matches!(
                curve.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(_))
            )
        })
        .map(|curve| curve.id.clone())
        .collect();
    let edges: Vec<String> = ir
        .geometry
        .edges
        .iter()
        .filter(|edge| edge.curve().is_some_and(|curve| degenerate.contains(curve)))
        .map(|edge| edge.id.to_string())
        .collect();
    if edges.is_empty() {
        return (ir, edges);
    }
    let mut owned = ir.into_owned();
    for edge in &mut owned.geometry.edges {
        if edge.curve().is_some_and(|curve| degenerate.contains(curve)) {
            edge.carrier = EdgeCarrier::Free;
        }
    }
    owned
        .geometry
        .curves
        .retain(|curve| !degenerate.contains(&curve.id));
    (Cow::Owned(owned), edges)
}

fn without_unreached_pcurve_uses(
    ir: Cow<'_, CadIr>,
) -> Result<(Cow<'_, CadIr>, Vec<PcurveUseRecord>), ResourceLimit> {
    let unreached = {
        let model = &ir.geometry;
        if model.coedges.iter().all(|coedge| coedge.pcurves.is_empty()) {
            return Ok((ir, Vec::new()));
        }
        let fin_intervals = FinIntervals::new(&ir);
        let index = ModelIndex::new_model_only(&ir);
        let arena = DecodeArena::new();
        let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
        let budget = GeometryWorkBudget::from_context(
            &context,
            model_geometry_work_limit(MAX_ADAPTIVE_GEOMETRY_WORK, model.coedges.len()),
        );
        let loop_surfaces: BTreeMap<&LoopId, &SurfaceId> = model
            .faces
            .iter()
            .flat_map(|face| face.loops.stated().map(move |loop_| (loop_, &face.surface)))
            .collect();
        let mut unreached = Vec::new();
        for coedge in &model.coedges {
            let Some(surface) = loop_surfaces.get(&coedge.owner_loop) else {
                continue;
            };
            for use_ in &coedge.pcurves {
                let Some(pcurve) = fin_intervals
                    .pcurve(use_)
                    .filter(|pcurve| !polar_pcurve(&pcurve.geometry))
                else {
                    continue;
                };
                let interval = match fin_intervals.of(coedge, use_)? {
                    FinInterval::Stated(interval) | FinInterval::Derived(interval) => {
                        ordered_parameter_range(interval)
                    }
                    FinInterval::Domain => pcurve_parameter_range(&pcurve.geometry),
                    FinInterval::Unreached => {
                        unreached.push(use_record(coedge, use_, pcurve));
                        continue;
                    }
                };
                let check = pcurve_endpoint_check_with_index_and_budget(
                    &index,
                    &coedge.edge,
                    surface,
                    &pcurve.geometry,
                    interval,
                    pcurve
                        .fit_tolerance()
                        .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
                    &budget.phase(MAX_FIN_PCURVE_CHECK_GEOMETRY_WORK),
                )?;
                if matches!(check, PcurveEndpointCheck::Mismatched(_)) {
                    unreached.push(use_record(coedge, use_, pcurve));
                }
            }
        }
        unreached
    };
    if unreached.is_empty() {
        return Ok((ir, unreached));
    }
    let omitted: BTreeSet<(&str, &str)> = unreached
        .iter()
        .map(|use_| (use_.coedge.as_str(), use_.pcurve.as_str()))
        .collect();
    let mut owned = ir.into_owned();
    for coedge in &mut owned.geometry.coedges {
        let id = coedge.id.to_string();
        coedge
            .pcurves
            .retain(|use_| !omitted.contains(&(id.as_str(), use_.pcurve.as_str())));
    }
    let referenced: BTreeSet<PcurveId> = owned
        .geometry
        .coedges
        .iter()
        .flat_map(|coedge| coedge.pcurves.iter().map(|use_| use_.pcurve.clone()))
        .collect();
    let dropped: BTreeSet<&str> = unreached.iter().map(|use_| use_.pcurve.as_str()).collect();
    owned
        .geometry
        .pcurves
        .retain(|pcurve| referenced.contains(&pcurve.id) || !dropped.contains(pcurve.id.as_str()));
    Ok((Cow::Owned(owned), unreached))
}

fn use_record(coedge: &Coedge, use_: &PcurveUse, pcurve: &Pcurve) -> PcurveUseRecord {
    PcurveUseRecord {
        coedge: coedge.id.to_string(),
        pcurve: use_.pcurve.to_string(),
        kind: describe::pcurve_kind(&pcurve.geometry).to_owned(),
    }
}

fn indexed_polylines(ir: &CadIr) -> Vec<String> {
    ir.geometry
        .curves
        .iter()
        .filter(|curve| match &curve.geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Polyline(polyline)) => {
                polyline.parameters().is_none()
            }
            _ => false,
        })
        .map(|curve| curve.id.to_string())
        .collect()
}

fn restated_sweep_vectors(ir: &CadIr) -> Vec<String> {
    let written: BTreeSet<&ProceduralSurfaceId> = ir
        .geometry
        .surfaces
        .iter()
        .filter_map(|surface| match &surface.geometry {
            SurfaceGeometry::Procedural { construction, .. } => Some(construction),
            SurfaceGeometry::Solved(_) => None,
        })
        .collect();
    ir.geometry
        .procedural_surfaces
        .iter()
        .filter(|procedural| written.contains(&procedural.id))
        .filter(|procedural| match procedural.definition() {
            ProceduralSurfaceDefinition::LinearSweep(sweep) => {
                restated_sweep_length(sweep).is_some()
            }
            _ => false,
        })
        .map(|procedural| procedural.id.to_string())
        .collect()
}

fn restated_offset_extensions(ir: &CadIr) -> Vec<String> {
    let records = TopologyRecords::new(&ir.geometry);
    let definition = |id: &ProceduralSurfaceId| {
        records
            .procedural_surfaces(id.as_str())
            .map(cadmpeg_ir::geometry::ProceduralSurface::definition)
    };
    let surface_of = |id: &SurfaceId| {
        records
            .surfaces(id.as_str())
            .map(|surface| &surface.geometry)
    };
    ir.geometry
        .surfaces
        .iter()
        .filter_map(|surface| {
            let SurfaceGeometry::Procedural { construction, .. } = &surface.geometry else {
                return None;
            };
            let ProceduralSurfaceDefinition::Offset(offset) = definition(construction)? else {
                return None;
            };
            if offset.linear_support_extension() == Some(true) {
                return None;
            }
            let support = crate::xt::carrier::offset::parameterization_support(
                surface_of(offset.support())?,
                &definition,
                &surface_of,
            )?;
            matches!(
                support,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
            )
            .then(|| construction.to_string())
        })
        .collect()
}

fn restated_blend_radii(ir: &CadIr) -> Vec<String> {
    ir.geometry
        .procedural_surfaces
        .iter()
        .filter(|procedural| match procedural.definition() {
            ProceduralSurfaceDefinition::Blend(blend) => {
                let BlendRadiusLaw::Constant { signed_radius } = blend.radius() else {
                    return false;
                };
                let radius = signed_radius.get();
                radius != 0.0
                    && blend.supports()[0]
                        .as_ref()
                        .is_some_and(|first| first.reversed != radius.is_sign_negative())
            }
            _ => false,
        })
        .map(|procedural| procedural.id.to_string())
        .collect()
}

const fn polar_pcurve(geometry: &PcurveGeometry) -> bool {
    matches!(
        geometry,
        PcurveGeometry::PolarHarmonic(_)
            | PcurveGeometry::PolarNurbs { .. }
            | PcurveGeometry::SphericalGreatCircle(_)
    )
}

type PolarUses<'a> = (Cow<'a, CadIr>, Vec<PcurveUseRecord>, Vec<PcurveUseRecord>);

type FittableUses = (Vec<FinInterval>, Vec<PcurveUseRecord>);

const fn fittable_polar_pcurve(geometry: &PcurveGeometry) -> bool {
    matches!(
        geometry,
        PcurveGeometry::PolarHarmonic(_) | PcurveGeometry::PolarNurbs { .. }
    )
}

fn with_fitted_polar_pcurve_uses(ir: Cow<'_, CadIr>) -> Result<PolarUses<'_>, ResourceLimit> {
    let (ir, fitted) = with_fitted_polar_pcurves(ir)?;
    let (ir, omitted) = without_polar_pcurve_uses(ir);
    Ok((ir, omitted, fitted))
}

fn with_fitted_polar_pcurves(
    ir: Cow<'_, CadIr>,
) -> Result<(Cow<'_, CadIr>, Vec<PcurveUseRecord>), ResourceLimit> {
    let (mut fits, fitted) = {
        let model = &ir.geometry;
        if !model
            .pcurves
            .iter()
            .any(|pcurve| fittable_polar_pcurve(&pcurve.geometry))
        {
            return Ok((ir, Vec::new()));
        }
        let curved = curved_edges(&ir);
        let fin_intervals = FinIntervals::new(&ir);
        let mut uses: BTreeMap<&PcurveId, (&Pcurve, Option<FittableUses>)> = BTreeMap::new();
        for coedge in &model.coedges {
            for use_ in &coedge.pcurves {
                let Some(pcurve) = fin_intervals
                    .pcurve(use_)
                    .filter(|pcurve| fittable_polar_pcurve(&pcurve.geometry))
                else {
                    continue;
                };
                let (_, entry) = uses
                    .entry(&pcurve.id)
                    .or_insert_with(|| (pcurve, Some((Vec::new(), Vec::new()))));
                let Some((intervals, records)) = entry else {
                    continue;
                };
                let interval = if curved.contains(&coedge.edge) {
                    fin_intervals.of(coedge, use_)?
                } else {
                    FinInterval::Unreached
                };
                if interval.interval().is_none() {
                    *entry = None;
                    continue;
                }
                intervals.push(interval);
                records.push(use_record(coedge, use_, pcurve));
            }
        }
        let mut fits = BTreeMap::new();
        let mut fitted = Vec::new();
        for (id, (pcurve, entry)) in uses {
            let Some((intervals, records)) = entry else {
                continue;
            };
            let Some(ordered) = intervals
                .iter()
                .map(|interval| interval.interval().and_then(ordered_parameter_range))
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            let Some(first) = ordered.first().copied() else {
                continue;
            };
            let extent = ordered.iter().fold(first, |extent, interval| {
                [extent[0].min(interval[0]), extent[1].max(interval[1])]
            });
            if intervals.iter().zip(&ordered).any(|(interval, range)| {
                matches!(interval, FinInterval::Derived(_)) && *range != extent
            }) {
                continue;
            }
            if let Some(geometry) = fitted_polar_pcurve(&pcurve.geometry, extent)? {
                fits.insert(id.clone(), geometry);
                fitted.extend(records);
            }
        }
        (fits, fitted)
    };
    if fits.is_empty() {
        return Ok((ir, fitted));
    }
    let mut owned = ir.into_owned();
    for pcurve in &mut owned.geometry.pcurves {
        if let Some(geometry) = fits.remove(&pcurve.id) {
            pcurve.geometry = geometry;
        }
    }
    Ok((Cow::Owned(owned), fitted))
}

fn curved_edges(ir: &CadIr) -> BTreeSet<&EdgeId> {
    ir.geometry
        .edges
        .iter()
        .filter(|edge| {
            matches!(
                edge.carrier,
                EdgeCarrier::Curve(_) | EdgeCarrier::Bounded(_, _)
            )
        })
        .map(|edge| &edge.id)
        .collect()
}

fn without_polar_pcurve_uses(ir: Cow<'_, CadIr>) -> (Cow<'_, CadIr>, Vec<PcurveUseRecord>) {
    let model = &ir.geometry;
    let polar: BTreeMap<&PcurveId, &PcurveGeometry> = model
        .pcurves
        .iter()
        .filter(|pcurve| polar_pcurve(&pcurve.geometry))
        .map(|pcurve| (&pcurve.id, &pcurve.geometry))
        .collect();
    if polar.is_empty() {
        return (ir, Vec::new());
    }
    let curved = curved_edges(&ir);
    let mut omitted = Vec::new();
    for coedge in &model.coedges {
        if !curved.contains(&coedge.edge) {
            continue;
        }
        for use_ in &coedge.pcurves {
            if let Some(geometry) = polar.get(&use_.pcurve) {
                omitted.push(PcurveUseRecord {
                    coedge: coedge.id.to_string(),
                    pcurve: use_.pcurve.to_string(),
                    kind: describe::pcurve_kind(geometry).to_owned(),
                });
            }
        }
    }
    if omitted.is_empty() {
        return (ir, omitted);
    }
    let polar: BTreeSet<PcurveId> = polar.into_keys().cloned().collect();
    let curved: BTreeSet<EdgeId> = curved.into_iter().cloned().collect();
    let mut owned = ir.into_owned();
    for coedge in &mut owned.geometry.coedges {
        if curved.contains(&coedge.edge) {
            coedge.pcurves.retain(|use_| !polar.contains(&use_.pcurve));
        }
    }
    let referenced: BTreeSet<PcurveId> = owned
        .geometry
        .coedges
        .iter()
        .flat_map(|coedge| coedge.pcurves.iter().map(|use_| use_.pcurve.clone()))
        .collect();
    owned
        .geometry
        .pcurves
        .retain(|pcurve| !polar.contains(&pcurve.id) || referenced.contains(&pcurve.id));
    (Cow::Owned(owned), omitted)
}

fn reduced_model_of<'a>(
    ir: Cow<'a, CadIr>,
    found: &FoundSteps,
) -> Result<Reduction<'a>, ResourceLimit> {
    match ir {
        Cow::Borrowed(ir) => reduced_model(ir, found),
        Cow::Owned(owned) => {
            let (reduced_ir, reduced, dropped) = reduced_model(&owned, found)?;
            let reduced_ir = match reduced_ir {
                Cow::Owned(reduced_ir) => reduced_ir,
                Cow::Borrowed(_) => owned,
            };
            Ok((Cow::Owned(reduced_ir), reduced, dropped))
        }
    }
}

type Reduction<'a> = (Cow<'a, CadIr>, Vec<ReducedProcedural>, Vec<String>);

type ReducedCurve = (
    usize,
    SolvedCurveGeometry,
    Option<&'static str>,
    Vec<String>,
);

fn reduced_model<'a>(ir: &'a CadIr, found: &FoundSteps) -> Result<Reduction<'a>, ResourceLimit> {
    let records = TopologyRecords::new(&ir.geometry);
    let surfaces: Vec<(usize, SolvedSurfaceGeometry, Option<&'static str>)> = ir
        .geometry
        .surfaces
        .iter()
        .enumerate()
        .filter_map(|(index, surface)| match &surface.geometry {
            SurfaceGeometry::Solved(solved @ SolvedSurfaceGeometry::Transformed(_)) => {
                Some((index, solved.flattened()?.into_owned(), None))
            }
            SurfaceGeometry::Solved(_) => None,
            SurfaceGeometry::Procedural {
                construction,
                cache: Some(cache),
            } => Some((
                index,
                cache
                    .flattened()
                    .unwrap_or(Cow::Borrowed(cache))
                    .into_owned(),
                Some(describe::procedural_surface_kind(&records, construction)),
            )),
            SurfaceGeometry::Procedural { cache: None, .. } => None,
        })
        .collect();
    let mut reduced = Vec::new();
    let mut owned = Cow::Borrowed(ir);
    if !surfaces.is_empty() {
        let model = &mut owned.to_mut().geometry;
        for (index, written, construction) in surfaces {
            let surface = &mut model.surfaces[index];
            if let Some(construction) = construction {
                reduced.push(ReducedProcedural {
                    carrier: CarrierFamily::Surface,
                    id: surface.id.to_string(),
                    construction: construction.to_owned(),
                });
            }
            surface.geometry = SurfaceGeometry::Solved(written);
        }
    }
    // The reader evaluates the written supports.
    let evaluated = owned.clone();
    let chart_index = ChartIndex::evaluated_on(ir, &evaluated).sharing(found);
    let mut intervals = EdgeIntervals::new(ir);
    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let curves: Vec<ReducedCurve> = ir
        .geometry
        .curves
        .iter()
        .enumerate()
        .filter_map(|(index, curve)| match &curve.geometry {
            CurveGeometry::Solved(solved @ SolvedCurveGeometry::Transformed(_)) => Some(Ok((
                index,
                solved.flattened()?.into_owned(),
                None,
                Vec::new(),
            ))),
            CurveGeometry::Solved(_) => None,
            CurveGeometry::Procedural {
                construction,
                cache: Some(cache),
            } => {
                match chart(&chart_index, &curve.geometry, &context) {
                    Ok(Some(_)) => return None,
                    Ok(None) => {}
                    Err(limit) => return Some(Err(limit)),
                }
                let written = cache
                    .flattened()
                    .unwrap_or(Cow::Borrowed(cache))
                    .into_owned();
                let dropped = match intervals.dropped(&curve.id, &written) {
                    Ok(dropped) => dropped,
                    Err(limit) => return Some(Err(limit)),
                };
                Some(Ok((
                    index,
                    written,
                    Some(describe::procedural_curve_kind(&records, construction)),
                    dropped,
                )))
            }
            CurveGeometry::Procedural { cache: None, .. } => None,
        })
        .collect::<Result<_, _>>()?;
    if curves.is_empty() {
        return Ok((owned, reduced, Vec::new()));
    }
    let mut owned = owned.into_owned();
    let mut dropped_edge_intervals = Vec::new();
    for (index, written, construction, dropped) in curves {
        dropped_edge_intervals.extend(dropped);
        let curve = &mut owned.geometry.curves[index];
        if let Some(construction) = construction {
            reduced.push(ReducedProcedural {
                carrier: CarrierFamily::Curve,
                id: curve.id.to_string(),
                construction: construction.to_owned(),
            });
        }
        curve.geometry = CurveGeometry::Solved(written);
    }
    Ok((Cow::Owned(owned), reduced, dropped_edge_intervals))
}

fn curve_point(
    geometry: &CurveGeometry,
    parameter: f64,
) -> Result<Option<FinitePoint3>, ResourceLimit> {
    finite_or_refusal(cadmpeg_ir::eval::decode::curve_point(
        EvaluationAdmission::Standard,
        geometry,
        parameter,
    ))
}

struct EdgeIntervals<'a> {
    ir: &'a CadIr,
    index: Option<EdgeIntervalIndex<'a>>,
}

struct EdgeIntervalIndex<'a> {
    linear_tolerance: f64,
    edges: BTreeMap<&'a CurveId, Vec<&'a Edge>>,
    vertices: BTreeMap<&'a VertexId, (Point3, Option<f64>)>,
}

impl<'a> EdgeIntervals<'a> {
    const fn new(ir: &'a CadIr) -> Self {
        Self { ir, index: None }
    }

    fn dropped(
        &mut self,
        curve: &CurveId,
        written: &SolvedCurveGeometry,
    ) -> Result<Vec<String>, ResourceLimit> {
        let ir = self.ir;
        let index = self.index.get_or_insert_with(|| EdgeIntervalIndex::new(ir));
        let Some(edges) = index.edges.get(curve) else {
            return Ok(Vec::new());
        };
        let geometry = CurveGeometry::Solved(written.clone());
        let mut dropped = Vec::new();
        for edge in edges {
            let EdgeCarrier::Bounded(_, interval) = &edge.carrier else {
                continue;
            };
            let Some(ends) = index.ends(edge) else {
                continue;
            };
            let kept = match canonical_trim_range(&geometry, interval.endpoints()) {
                Some(range) => range_meets(&ends, &geometry, range)?,
                None => false,
            };
            if !kept {
                dropped.push(edge.id.to_string());
            }
        }
        Ok(dropped)
    }
}

impl<'a> EdgeIntervalIndex<'a> {
    fn new(ir: &'a CadIr) -> Self {
        let model = &ir.geometry;
        let mut edges: BTreeMap<&CurveId, Vec<&Edge>> = BTreeMap::new();
        for edge in &model.edges {
            if let EdgeCarrier::Bounded(curve, _) = &edge.carrier {
                edges.entry(curve).or_default().push(edge);
            }
        }
        let records = TopologyRecords::new(model);
        let vertices = model
            .vertices
            .iter()
            .filter_map(|vertex| {
                let position = records
                    .points(vertex.point.as_str())
                    .map(|point| point.position().get())?;
                Some((
                    &vertex.id,
                    (
                        position,
                        vertex
                            .tolerance
                            .map(cadmpeg_ir::scalar::PositiveLength::get),
                    ),
                ))
            })
            .collect();
        Self {
            linear_tolerance: ir.tolerances.linear.get(),
            edges,
            vertices,
        }
    }

    /// The two placed vertices of `edge`.
    fn ends(&self, edge: &Edge) -> Option<EdgeEnds> {
        let start = self.vertices.get(edge.start()?)?;
        let end = self.vertices.get(edge.end()?)?;
        Some(EdgeEnds::new(
            [*start, *end],
            edge.tolerance,
            None,
            self.linear_tolerance,
        ))
    }
}

/// Whether the ends of `range` on `geometry` lie at `ends`, in either order.
fn range_meets(
    ends: &EdgeEnds,
    geometry: &CurveGeometry,
    range: [f64; 2],
) -> Result<bool, ResourceLimit> {
    let at = range_points(range, |parameter| curve_point(geometry, parameter))?;
    Ok(at.is_some_and(|at| ends.orient(range, at).is_some()))
}

fn unwritten_surface(geometry: &SurfaceGeometry) -> bool {
    match geometry {
        SurfaceGeometry::Procedural { cache: None, .. } => true,
        SurfaceGeometry::Procedural {
            cache: Some(solved),
            ..
        }
        | SurfaceGeometry::Solved(solved) => !surface_has_record(solved),
    }
}

const fn unwritten_curve(geometry: &CurveGeometry) -> bool {
    match geometry {
        CurveGeometry::Procedural { cache: None, .. } => true,
        CurveGeometry::Procedural {
            cache: Some(solved),
            ..
        }
        | CurveGeometry::Solved(solved) => !curve_has_record(solved),
    }
}

fn without_unwritten_orphans(ir: Cow<'_, CadIr>) -> (Cow<'_, CadIr>, Vec<OmittedCarrier>) {
    let model = &ir.geometry;
    let index = ChartIndex::new(&ir);
    let mut referenced: BTreeSet<CarrierId<'_>> = model
        .faces
        .iter()
        .map(|face| &face.surface)
        .chain(
            model
                .surfaces
                .iter()
                .filter(|surface| {
                    matches!(
                        surface.geometry,
                        SurfaceGeometry::Procedural { cache: None, .. }
                    ) && written_surface(&index, &surface.id)
                })
                .map(|surface| &surface.id),
        )
        .map(CarrierId::Surface)
        .collect();
    let procedural_curves: BTreeSet<_> = model
        .curves
        .iter()
        .filter_map(|curve| curve.geometry.procedural_construction())
        .collect();
    for procedural in &model.procedural_curves {
        if procedural_curves.contains(&procedural.id) {
            referenced.extend(
                curve_supports(procedural.definition())
                    .into_iter()
                    .map(CarrierId::Surface),
            );
        }
    }
    referenced.extend(
        model
            .edges
            .iter()
            .filter_map(Edge::curve)
            .chain(
                model
                    .coedges
                    .iter()
                    .filter_map(|coedge| Some(&coedge.use_curve.as_ref()?.curve)),
            )
            .map(CarrierId::Curve),
    );
    NamedCarriers::new(model).extend(&mut referenced);
    let records = TopologyRecords::new(model);
    let mut omitted = Vec::new();
    let mut omitted_surfaces = BTreeSet::new();
    for surface in &model.surfaces {
        if !referenced.contains(&CarrierId::Surface(&surface.id))
            && unwritten_surface(&surface.geometry)
        {
            omitted.push(OmittedCarrier {
                carrier: CarrierFamily::Surface,
                id: surface.id.to_string(),
                kind: describe::surface_kind(&records, &surface.geometry),
                reason: OmissionReason::NoRecordFamily,
            });
            omitted_surfaces.insert(surface.id.clone());
        }
    }
    let mut omitted_curves = BTreeSet::new();
    for curve in &model.curves {
        if !referenced.contains(&CarrierId::Curve(&curve.id)) && unwritten_curve(&curve.geometry) {
            let surface_curve = matches!(
                curve
                    .geometry
                    .procedural_construction()
                    .and_then(|construction| records
                        .procedural_curves(construction.as_str())
                        .map(cadmpeg_ir::geometry::ProceduralCurve::definition)),
                Some(ProceduralCurveDefinition::SurfaceCurve { .. })
            );
            omitted.push(OmittedCarrier {
                carrier: CarrierFamily::Curve,
                id: curve.id.to_string(),
                kind: describe::curve_kind(&records, &curve.geometry),
                reason: if surface_curve {
                    OmissionReason::SurfaceCurveWithoutEdge
                } else {
                    OmissionReason::NoRecordFamily
                },
            });
            omitted_curves.insert(curve.id.clone());
        }
    }
    if omitted.is_empty() {
        return (ir, omitted);
    }
    let mut owned = ir.into_owned();
    owned
        .geometry
        .surfaces
        .retain(|surface| !omitted_surfaces.contains(&surface.id));
    owned
        .geometry
        .curves
        .retain(|curve| !omitted_curves.contains(&curve.id));
    (Cow::Owned(owned), omitted)
}

mod opaque;

#[cfg(test)]
mod tests;
