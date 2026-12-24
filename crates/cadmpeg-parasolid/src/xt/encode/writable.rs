// SPDX-License-Identifier: Apache-2.0
//! Carrier reduction before XT writing.
//!
//! [`writable_model`] states every carrier in a family the XT writers emit
//! where an exact or cached form exists. A placed carrier becomes its basis
//! with the placement applied to the basis coordinates. A surface
//! intersection whose solved cache is its chart stays procedural, and the
//! transmit writer states its INTERSECTION record. A chart with a
//! constant-radius circular blend support also stays procedural when the
//! cache would drop an edge interval: the reader admits an edge interval on a
//! B-curve only inside its knot domain and with ends at the edge vertices
//! within the edge and vertex tolerances, and the chart chordal error states
//! the cache fit tolerance that admits the interval. Such a chart also stays
//! procedural when it is the spine of a blend with a face pcurve whose ends
//! reach the edge vertices only within the allowance that the spine cache fit
//! tolerance adds, or whose ends the reader admits over the decoded model and
//! rejects over the model with the spine stated as its cache: the blend
//! evaluates through its spine, a B-curve spine has no support lanes, and it
//! adds no cache fit tolerance to the endpoint allowance. Every other procedural
//! carrier with a solved cache becomes that cache, and the result names each
//! such construction, and each edge whose interval the cache drops, so the
//! host charges the reduction in its own loss vocabulary. A carrier that no face, edge, coedge, surface-curve support,
//! written intersection support, blend support, blend spine, offset support,
//! or sweep or revolution directrix references and that has no written family
//! is omitted, and the result names it. An unreferenced cacheless surface
//! curve is omitted and named apart, because the XT reader reads an
//! `SP_CURVE` only through the EDGE or FIN that references it. An unreferenced procedural surface
//! that the transmit writer states with every surface and curve its
//! construction names stays, with those carriers. A parameter-space curve whose surface coordinate is a polar angle has no
//! rational B-spline form. A polar-harmonic or polar-NURBS pcurve whose uses
//! are all on coedges whose edge states a 3D curve becomes a fitted B-curve on
//! the same parameter, and the result names its uses. Any other polar use on
//! a coedge whose edge states a 3D curve is omitted, and the result names it. An edge on a degenerate curve states no curve, because XT has no
//! point-curve record, and the result names it. A constant-radius blend whose
//! radius sign disagrees with its first support's offset side is named,
//! because a `BLEND_SURF` states the radius sign by that side. A POLYLINE
//! states the parameter `base_parm + i` at position `i`, so a polyline curve
//! with no source parameters is named: the writers state its sample indices
//! as its parameters. A `SWEPT_SURF` states a unit direction, so a linear
//! sweep whose sweep vector is not a unit vector is named: the writers state
//! the unit direction and scale the sweep parameter. An `OFFSET_SURF`
//! continues a B-spline support linearly outside its knot rectangle, so an
//! offset that ends a B-spline support at that rectangle is named. A face whose
//! surface rests on an opaque carrier is omitted, and an edge whose curve rests
//! on one states no curve; the result names both. An XT EDGE bounds its curve
//! by its vertices, so an edge with no interval on a degree-1 polynomial
//! B-curve whose domain ends are not its vertices is named: the reader reads
//! the interval between the points of the control polyline nearest the
//! vertices. Every other carrier stays as decoded, and the writers refuse it.

use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, ResourceLimit};
use cadmpeg_ir::codec::write::solved_form_pcurves::with_redrawn_pcurves;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::pcurve::Pcurve;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::placement;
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
use cadmpeg_ir::topology::{Coedge, Edge, EdgeCarrier, PcurveUse};

use super::describe;
use super::transmit::intersection::{chart, written_surface, BlendSupports, ChartIndex};
use super::transmit::{restated_sweep_length, FinInterval, FinIntervals};
use crate::xt::carrier::geometry_work::{
    model_geometry_work_limit, GeometryWorkBudget, MAX_ADAPTIVE_GEOMETRY_WORK,
    MAX_FIN_PCURVE_CHECK_GEOMETRY_WORK,
};
use crate::xt::carrier::pcurves::{
    ordered_parameter_range, pcurve_endpoint_check_with_index_and_budget,
    pcurve_ends_need_blend_spine_tolerance, pcurve_parameter_range, PcurveEndpointCheck,
};
use crate::xt::project::{
    canonical_trim_range, edge_range_allowance, orient_range_by_ends, polyline_vertex_range,
};
use opaque::without_opaque_carriers;
pub use opaque::{OmittedFace, OpaqueOmission};

mod polar_fit;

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
    /// The carrier family.
    pub(crate) carrier: CarrierFamily,
    /// The carrier identity.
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
    /// The carrier identity.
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
    /// The coedge identity.
    pub(crate) coedge: String,
    /// The parameter-space curve identity.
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
    /// with no fitted B-spline form, and the uses of curves that have no image
    /// on the spline that states their swept surface.
    pub omitted_pcurves: Vec<PcurveUseRecord>,
    /// The polar parameter-space curve uses on edges that state a 3D curve,
    /// stated as a fitted B-spline on the same parameter.
    pub fitted_pcurves: Vec<PcurveUseRecord>,
    /// The constant-radius blend constructions whose radius sign disagrees
    /// with the offset side of their first support. A `BLEND_SURF` states the
    /// radius sign by that side, so the written radius takes the side's sign.
    pub restated_blend_radii: Vec<String>,
    /// The edges whose carrier is a degenerate curve. XT has no point-curve
    /// record, so each such edge states no curve; its vertices state the point.
    pub degenerate_edge_curves: Vec<String>,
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
}

/// Return `ir` with placed carriers applied to their bases, procedural
/// carriers stated as their solved caches, unreferenced carriers with no
/// written family omitted, polar-harmonic and polar-NURBS parameter-space
/// curves fitted, and the remaining polar uses on edges with a 3D curve
/// omitted.
///
/// # Errors
///
/// Returns [`ResourceLimit`] when an edge-interval evaluation refuses to
/// continue.
pub fn writable_model(ir: &CadIr) -> Result<WritableModel<'_>, ResourceLimit> {
    let source = ir;
    let (ir, undrawn) = with_redrawn_pcurves(EvaluationAdmission::Standard, Cow::Borrowed(source))?;
    let (ir, degenerate_edge_curves) = without_degenerate_edge_curves(ir);
    let (ir, mut reduced, dropped_edge_intervals) = reduced_model_of(ir)?;
    let rewrite = without_opaque_carriers(ir);
    let (ir, opaque, derived) = (rewrite.ir, rewrite.omission, rewrite.derived);
    reduced.extend(rewrite.reduced);
    let (ir, mut omitted) = without_unwritten_orphans(ir);
    omitted.splice(0..0, derived);
    let (ir, mut omitted_pcurves, mut fitted_pcurves) = with_fitted_polar_pcurve_uses(ir)?;
    omitted_pcurves.extend(uses_of(source, &undrawn));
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
    Ok(WritableModel {
        ir,
        reduced,
        omitted,
        omitted_pcurves,
        fitted_pcurves,
        restated_blend_radii,
        degenerate_edge_curves,
        dropped_edge_intervals,
        indexed_polylines,
        unreached_pcurves,
        restated_sweep_vectors,
        restated_offset_extensions,
        opaque,
        vertex_intervals,
    })
}

/// The uses that the coedges of `ir` make of `pcurves`.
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

/// The edges with no interval on a degree-1 polynomial B-curve whose domain
/// ends miss the edge vertices beyond the edge range allowance, and whose
/// vertices lie on the control polyline within it.
///
/// # Errors
///
/// Returns [`ResourceLimit`] when a curve evaluation refuses to continue.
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
        let (Some(curve), Some(start), Some(end)) = (
            curves.get(curve),
            edge.start().and_then(|vertex| index.vertices.get(vertex)),
            edge.end().and_then(|vertex| index.vertices.get(vertex)),
        ) else {
            continue;
        };
        let allowance = edge_range_allowance(
            [
                edge.tolerance.map(cadmpeg_ir::scalar::PositiveLength::get),
                start.1,
                end.1,
                None,
            ],
            ir.tolerances.linear.get(),
        );
        let domain = curve
            .parameter_range
            .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
            .or_else(|| match curve.geometry.solved() {
                Some(SolvedCurveGeometry::Nurbs(nurbs)) => {
                    cadmpeg_ir::eval::nurbs_curve_parameter_domain(nurbs)
                        .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
                }
                _ => None,
            });
        if let Some(domain) = domain {
            let mut ends = [None; 2];
            for (slot, parameter) in ends.iter_mut().zip(domain) {
                *slot = finite_or_refusal(cadmpeg_ir::eval::decode::curve_point(
                    EvaluationAdmission::Standard,
                    &curve.geometry,
                    parameter,
                ))?
                .map(cadmpeg_ir::units::FinitePoint3::get);
            }
            if let [Some(first), Some(second)] = ends {
                if orient_range_by_ends(domain, [first, second], [start.0, end.0], allowance)
                    .is_some()
                {
                    continue;
                }
            }
        }
        if polyline_vertex_range(&curve.geometry, [start.0, end.0], allowance).is_some() {
            edges.push(edge.id.to_string());
        }
    }
    Ok(edges)
}

/// `ir` with each edge on a degenerate curve stated without a curve, those
/// curves removed, and the edge identities.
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

/// `ir` without the pcurve uses whose ends the reader rejects over the
/// interval that their FIN states, and those uses. The reader admits a FIN
/// pcurve when the ends of its interval evaluate through the face surface to
/// the edge vertices within the allowance of
/// [`pcurve_endpoint_check_with_index_and_budget`]. A use whose surface does
/// not evaluate at the ends stays, and so does a polar use, which the writers
/// refuse.
///
/// # Errors
///
/// Returns [`ResourceLimit`] when an endpoint evaluation refuses to continue.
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
                if check == PcurveEndpointCheck::Mismatched {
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

/// The record of one pcurve use.
fn use_record(coedge: &Coedge, use_: &PcurveUse, pcurve: &Pcurve) -> PcurveUseRecord {
    PcurveUseRecord {
        coedge: coedge.id.to_string(),
        pcurve: use_.pcurve.to_string(),
        kind: describe::pcurve_kind(&pcurve.geometry).to_owned(),
    }
}

/// The polyline curves whose samples carry no source parameters.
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

/// The linear sweep constructions of written surfaces whose sweep vector is
/// not a unit vector.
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

/// The offset constructions of written surfaces that end their support at the
/// support domain and whose recursive support is a B-spline surface.
fn restated_offset_extensions(ir: &CadIr) -> Vec<String> {
    let definitions: BTreeMap<&ProceduralSurfaceId, &ProceduralSurfaceDefinition> = ir
        .geometry
        .procedural_surfaces
        .iter()
        .map(|procedural| (&procedural.id, procedural.definition()))
        .collect();
    let surfaces: BTreeMap<&SurfaceId, &SurfaceGeometry> = ir
        .geometry
        .surfaces
        .iter()
        .map(|surface| (&surface.id, &surface.geometry))
        .collect();
    let definition = |id: &ProceduralSurfaceId| definitions.get(id).copied();
    let surface_of = |id: &SurfaceId| surfaces.get(id).copied();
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

/// The constant-radius blend constructions whose radius sign disagrees with
/// the offset side of their first support.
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

/// Whether `geometry` has a polar-angle surface coordinate, which is not a
/// rational function of any curve parameter, so no B-spline states it.
const fn polar_pcurve(geometry: &PcurveGeometry) -> bool {
    matches!(
        geometry,
        PcurveGeometry::PolarHarmonic(_)
            | PcurveGeometry::PolarNurbs { .. }
            | PcurveGeometry::SphericalGreatCircle(_)
    )
}

/// A model with its polar pcurves fitted or omitted, the omitted uses, and the
/// fitted uses.
type PolarUses<'a> = (Cow<'a, CadIr>, Vec<PcurveUseRecord>, Vec<PcurveUseRecord>);

/// The FIN intervals and records of the uses of one fittable polar pcurve.
type FittableUses = (Vec<FinInterval>, Vec<PcurveUseRecord>);

/// Whether `geometry` is a polar-harmonic or polar-NURBS curve, which the
/// writers state as a fitted B-spline.
const fn fittable_polar_pcurve(geometry: &PcurveGeometry) -> bool {
    matches!(
        geometry,
        PcurveGeometry::PolarHarmonic(_) | PcurveGeometry::PolarNurbs { .. }
    )
}

/// `ir` with its fittable polar pcurves stated as fitted B-curves, and then
/// without the remaining polar uses of coedges whose edge states a 3D curve;
/// the omitted uses and the fitted uses.
///
/// # Errors
///
/// Returns [`ResourceLimit`] when an evaluation refuses to continue.
fn with_fitted_polar_pcurve_uses(ir: Cow<'_, CadIr>) -> Result<PolarUses<'_>, ResourceLimit> {
    let (ir, fitted) = with_fitted_polar_pcurves(ir)?;
    let (ir, omitted) = without_polar_pcurve_uses(ir);
    Ok((ir, omitted, fitted))
}

/// `ir` with each polar-harmonic or polar-NURBS pcurve stated as its fitted
/// B-curve on the same parameter, and the uses of the fitted pcurves. A pcurve
/// is fitted when every use is on a coedge whose edge states a 3D curve and
/// has a stated or derived FIN interval, over the extent of those intervals.
/// A derived interval states no trim on a B-curve, so each derived interval
/// must be that extent.
///
/// # Errors
///
/// Returns [`ResourceLimit`] when an evaluation refuses to continue.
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
            if let Some(geometry) = polar_fit::fitted_polar_pcurve(&pcurve.geometry, extent)? {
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

/// The edges of `ir` that state a 3D curve.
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

/// `ir` without the polar parameter-space curve uses of coedges whose edge
/// states a 3D curve, and without the parameter-space curves that only those
/// uses referenced.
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

/// [`reduced_model`] of a model that may already be owned.
fn reduced_model_of(ir: Cow<'_, CadIr>) -> Result<Reduction<'_>, ResourceLimit> {
    match ir {
        Cow::Borrowed(ir) => reduced_model(ir),
        Cow::Owned(owned) => {
            let (reduced_ir, reduced, dropped) = reduced_model(&owned)?;
            let reduced_ir = match reduced_ir {
                Cow::Owned(reduced_ir) => reduced_ir,
                Cow::Borrowed(_) => owned,
            };
            Ok((Cow::Owned(reduced_ir), reduced, dropped))
        }
    }
}

/// A model with its reducible carriers reduced, the reduced procedural
/// carriers, and the edges whose interval a reduction drops.
type Reduction<'a> = (Cow<'a, CadIr>, Vec<ReducedProcedural>, Vec<String>);

/// The model index of one reduced curve, its written geometry, its
/// procedural construction kind, and the edges whose interval it drops.
type ReducedCurve = (usize, SolvedCurveGeometry, Option<String>, Vec<String>);

/// `ir` with placed and cached procedural carriers reduced.
///
/// # Errors
///
/// Returns [`ResourceLimit`] when an edge-interval evaluation refuses to
/// continue.
fn reduced_model(ir: &CadIr) -> Result<Reduction<'_>, ResourceLimit> {
    let surfaces: Vec<(usize, SolvedSurfaceGeometry, Option<String>)> = ir
        .geometry
        .surfaces
        .iter()
        .enumerate()
        .filter_map(|(index, surface)| match &surface.geometry {
            SurfaceGeometry::Solved(solved @ SolvedSurfaceGeometry::Transformed(_)) => {
                placed_surface_chain(solved).map(|written| (index, written, None))
            }
            SurfaceGeometry::Solved(_) => None,
            SurfaceGeometry::Procedural {
                construction,
                cache: Some(cache),
            } => Some((
                index,
                placed_surface_chain(cache).unwrap_or_else(|| cache.clone()),
                Some(describe::procedural_surface_kind(ir, construction)),
            )),
            SurfaceGeometry::Procedural { cache: None, .. } => None,
        })
        .collect();
    let chart_index = ChartIndex::new(ir);
    let mut intervals = EdgeIntervals::new(ir);
    let spine_uses = SpineUses::new(ir);
    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let budget = GeometryWorkBudget::from_context(
        &context,
        model_geometry_work_limit(MAX_ADAPTIVE_GEOMETRY_WORK, ir.geometry.coedges.len()),
    );
    let mut spine_candidates = Vec::new();
    let curves: Vec<ReducedCurve> = ir
        .geometry
        .curves
        .iter()
        .enumerate()
        .filter_map(|(index, curve)| match &curve.geometry {
            CurveGeometry::Solved(solved @ SolvedCurveGeometry::Transformed(_)) => {
                placed_curve_chain(solved).map(|written| Ok((index, written, None, Vec::new())))
            }
            CurveGeometry::Solved(_) => None,
            CurveGeometry::Procedural { cache: Some(_), .. }
                if chart(&chart_index, &curve.geometry, BlendSupports::Refused).is_some() =>
            {
                None
            }
            CurveGeometry::Procedural {
                construction,
                cache: Some(cache),
            } => {
                let written = placed_curve_chain(cache).unwrap_or_else(|| cache.clone());
                let dropped = match intervals.dropped(&curve.id, &written) {
                    Ok(dropped) => dropped,
                    Err(limit) => return Some(Err(limit)),
                };
                let spine = spine_uses.on_spine(&curve.id);
                let charted = (!dropped.is_empty() || !spine.is_empty())
                    && chart(&chart_index, &curve.geometry, BlendSupports::Admitted).is_some();
                if charted
                    && (!dropped.is_empty()
                        || match spine_uses.need_spine_tolerance(spine, &budget) {
                            Ok(needed) => needed,
                            Err(limit) => return Some(Err(limit)),
                        })
                {
                    return None;
                }
                if charted {
                    spine_candidates.push(index);
                }
                Some(Ok((
                    index,
                    written,
                    Some(describe::procedural_curve_kind(ir, construction)),
                    dropped,
                )))
            }
            CurveGeometry::Procedural { cache: None, .. } => None,
        })
        .collect::<Result<_, _>>()?;
    if surfaces.is_empty() && curves.is_empty() {
        return Ok((Cow::Borrowed(ir), Vec::new(), Vec::new()));
    }
    let mut owned = ir.clone();
    let mut reduced = Vec::new();
    for (index, written, construction) in surfaces {
        let surface = &mut owned.geometry.surfaces[index];
        if let Some(construction) = construction {
            reduced.push(ReducedProcedural {
                carrier: CarrierFamily::Surface,
                id: surface.id.to_string(),
                construction,
            });
        }
        surface.geometry = SurfaceGeometry::Solved(written);
    }
    let mut dropped_edge_intervals = Vec::new();
    for (index, written, construction, dropped) in curves {
        dropped_edge_intervals.extend(dropped);
        let curve = &mut owned.geometry.curves[index];
        if let Some(construction) = construction {
            reduced.push(ReducedProcedural {
                carrier: CarrierFamily::Curve,
                id: curve.id.to_string(),
                construction,
            });
        }
        curve.geometry = CurveGeometry::Solved(written);
    }
    let kept = spine_uses.spines_kept_procedural(&owned, &spine_candidates, &budget)?;
    for &index in &kept {
        let curve = &mut owned.geometry.curves[index];
        curve.geometry = ir.geometry.curves[index].geometry.clone();
        reduced.retain(|carrier| {
            carrier.carrier != CarrierFamily::Curve || carrier.id != curve.id.as_str()
        });
    }
    Ok((Cow::Owned(owned), reduced, dropped_edge_intervals))
}

/// One pcurve use on a blend face: the edge, the blend surface, the pcurve,
/// and the use interval.
type BlendPcurveUse<'a> = (&'a EdgeId, &'a SurfaceId, &'a Pcurve, Option<[f64; 2]>);

/// The pcurve uses on the faces of each blend, by blend spine.
struct SpineUses<'a> {
    ir: &'a CadIr,
    index: OnceCell<ModelIndex<'a>>,
    uses: BTreeMap<&'a CurveId, Vec<BlendPcurveUse<'a>>>,
}

impl<'a> SpineUses<'a> {
    fn new(ir: &'a CadIr) -> Self {
        let model = &ir.geometry;
        let spines: BTreeMap<_, _> = model
            .procedural_surfaces
            .iter()
            .filter_map(|procedural| match procedural.definition() {
                ProceduralSurfaceDefinition::Blend(blend) => {
                    Some((&procedural.id, blend.spine().as_ref()?))
                }
                _ => None,
            })
            .collect();
        let blend_spines: BTreeMap<_, _> = model
            .surfaces
            .iter()
            .filter_map(|surface| {
                let construction = surface.geometry.procedural_construction()?;
                Some((&surface.id, *spines.get(construction)?))
            })
            .collect();
        let face_surfaces: BTreeMap<_, _> = model
            .faces
            .iter()
            .map(|face| (&face.id, &face.surface))
            .collect();
        let loop_faces: BTreeMap<_, _> = model
            .loops
            .iter()
            .map(|loop_| (&loop_.id, &loop_.face))
            .collect();
        let pcurves: BTreeMap<_, _> = model
            .pcurves
            .iter()
            .map(|pcurve| (&pcurve.id, pcurve))
            .collect();
        let mut uses: BTreeMap<&CurveId, Vec<BlendPcurveUse<'a>>> = BTreeMap::new();
        for coedge in &model.coedges {
            let Some((surface, spine)) = loop_faces
                .get(&coedge.owner_loop)
                .and_then(|face| face_surfaces.get(face))
                .and_then(|surface| Some((*surface, *blend_spines.get(surface)?)))
            else {
                continue;
            };
            for use_ in &coedge.pcurves {
                let Some(pcurve) = pcurves.get(&use_.pcurve) else {
                    continue;
                };
                let interval = use_
                    .parameter_range
                    .and_then(|range| ordered_parameter_range(range.endpoints()))
                    .or_else(|| {
                        pcurve
                            .parameter_range()
                            .map(cadmpeg_ir::units::FiniteVector::get)
                    })
                    .or_else(|| pcurve_parameter_range(&pcurve.geometry));
                uses.entry(spine)
                    .or_default()
                    .push((&coedge.edge, surface, pcurve, interval));
            }
        }
        Self {
            ir,
            index: OnceCell::new(),
            uses,
        }
    }

    /// The pcurve uses on the faces of the blends along `spine`.
    fn on_spine(&self, spine: &CurveId) -> &[BlendPcurveUse<'a>] {
        self.uses.get(spine).map_or(&[], Vec::as_slice)
    }

    /// Whether the reader admits one of `uses` only within the allowance that
    /// the effective tolerance of its blend spine adds. A B-curve spine adds
    /// no tolerance.
    fn need_spine_tolerance(
        &self,
        uses: &[BlendPcurveUse<'a>],
        budget: &GeometryWorkBudget<'_>,
    ) -> Result<bool, ResourceLimit> {
        for (edge, surface, pcurve, interval) in uses {
            if pcurve_ends_need_blend_spine_tolerance(
                self.index
                    .get_or_init(|| ModelIndex::new_model_only(self.ir)),
                edge,
                surface,
                &pcurve.geometry,
                *interval,
                pcurve
                    .fit_tolerance()
                    .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
                &budget.phase(MAX_FIN_PCURVE_CHECK_GEOMETRY_WORK),
            )? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The spines among the curves at `candidates` that stay procedural.
    ///
    /// `reduced` states every candidate spine as its chart cache. A spine
    /// stays procedural when the reader rejects the ends of a pcurve use on a
    /// face of its blend over `reduced` and admits them over the decoded
    /// model. The blend evaluates through its spine, and a B-curve spine adds
    /// no cache fit tolerance to the endpoint allowance.
    ///
    /// # Errors
    ///
    /// Returns [`ResourceLimit`] when an endpoint evaluation refuses to
    /// continue.
    fn spines_kept_procedural(
        &self,
        reduced: &CadIr,
        candidates: &[usize],
        decoded_budget: &GeometryWorkBudget<'_>,
    ) -> Result<Vec<usize>, ResourceLimit> {
        if candidates.is_empty() {
            return Ok(Vec::new());
        }
        let reduced_index = ModelIndex::new_model_only(reduced);
        let arena = DecodeArena::new();
        let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
        let reduced_budget = GeometryWorkBudget::from_context(
            &context,
            model_geometry_work_limit(MAX_ADAPTIVE_GEOMETRY_WORK, reduced.geometry.coedges.len()),
        );
        let mut kept = Vec::new();
        for &index in candidates {
            let Some(spine) = self.ir.geometry.curves.get(index) else {
                continue;
            };
            for (edge, surface, pcurve, interval) in self.on_spine(&spine.id) {
                let fit_tolerance = pcurve
                    .fit_tolerance()
                    .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get);
                let rejected = |index: &ModelIndex<'_>, budget: &GeometryWorkBudget<'_>| {
                    pcurve_endpoint_check_with_index_and_budget(
                        index,
                        edge,
                        surface,
                        &pcurve.geometry,
                        *interval,
                        fit_tolerance,
                        &budget.phase(MAX_FIN_PCURVE_CHECK_GEOMETRY_WORK),
                    )
                    .map(|check| check == PcurveEndpointCheck::Mismatched)
                };
                if rejected(&reduced_index, &reduced_budget)?
                    && !rejected(
                        self.index
                            .get_or_init(|| ModelIndex::new_model_only(self.ir)),
                        decoded_budget,
                    )?
                {
                    kept.push(index);
                    break;
                }
            }
        }
        Ok(kept)
    }
}

/// The bounded edges of a model by carrier, and the vertex positions and
/// tolerances, built at first use.
struct EdgeIntervals<'a> {
    ir: &'a CadIr,
    index: Option<EdgeIntervalIndex<'a>>,
}

struct EdgeIntervalIndex<'a> {
    edges: BTreeMap<&'a CurveId, Vec<&'a Edge>>,
    vertices: BTreeMap<&'a VertexId, (Point3, Option<f64>)>,
}

impl<'a> EdgeIntervals<'a> {
    const fn new(ir: &'a CadIr) -> Self {
        Self { ir, index: None }
    }

    /// The bounded edges on `curve` whose interval the reader drops when the
    /// transmit stream states `curve` as the B-curve `written`. The reader
    /// keeps an interval that lies in the knot domain up to modeler
    /// floating-point noise and whose ends reach the edge vertices within the
    /// edge and vertex tolerances. A cache fit tolerance does not travel with
    /// a B-curve.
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
        let point = |parameter: f64| -> Result<Option<Point3>, ResourceLimit> {
            Ok(finite_or_refusal(cadmpeg_ir::eval::decode::curve_point(
                EvaluationAdmission::Standard,
                &geometry,
                parameter,
            ))?
            .map(cadmpeg_ir::units::FinitePoint3::get))
        };
        let mut dropped = Vec::new();
        for edge in edges {
            let EdgeCarrier::Bounded(_, interval) = &edge.carrier else {
                continue;
            };
            let (Some(start), Some(end)) = (
                edge.start().and_then(|vertex| index.vertices.get(vertex)),
                edge.end().and_then(|vertex| index.vertices.get(vertex)),
            ) else {
                continue;
            };
            let kept = match canonical_trim_range(&geometry, interval.endpoints()) {
                Some(range) => match (point(range[0])?, point(range[1])?) {
                    (Some(first), Some(second)) => {
                        let allowance = edge_range_allowance(
                            [
                                edge.tolerance.map(cadmpeg_ir::scalar::PositiveLength::get),
                                start.1,
                                end.1,
                                None,
                            ],
                            ir.tolerances.linear.get(),
                        );
                        orient_range_by_ends(range, [first, second], [start.0, end.0], allowance)
                            .is_some()
                    }
                    _ => false,
                },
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
        let points: BTreeMap<_, _> = model
            .points
            .iter()
            .map(|point| (&point.id, point.position().get()))
            .collect();
        let vertices = model
            .vertices
            .iter()
            .filter_map(|vertex| {
                let position = *points.get(&vertex.point)?;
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
        Self { edges, vertices }
    }
}

/// Whether the XT writers state no record family for `geometry`.
const fn unwritten_surface(geometry: &SurfaceGeometry) -> bool {
    matches!(
        geometry,
        SurfaceGeometry::Procedural { cache: None, .. }
            | SurfaceGeometry::Solved(
                SolvedSurfaceGeometry::Polygonal(_)
                    | SolvedSurfaceGeometry::Transformed(_)
                    | SolvedSurfaceGeometry::Unknown { .. }
            )
    )
}

/// Whether the XT writers state no record family for `geometry` apart from a
/// surface-curve construction, which needs a referencing edge.
const fn unwritten_curve(geometry: &CurveGeometry) -> bool {
    matches!(
        geometry,
        CurveGeometry::Procedural { cache: None, .. }
            | CurveGeometry::Solved(
                SolvedCurveGeometry::Parabola(_)
                    | SolvedCurveGeometry::Hyperbola(_)
                    | SolvedCurveGeometry::Degenerate(_)
                    | SolvedCurveGeometry::Composite { .. }
                    | SolvedCurveGeometry::Polyline(_)
                    | SolvedCurveGeometry::Transformed(_)
                    | SolvedCurveGeometry::Unknown { .. }
            )
    )
}

/// `ir` without the carriers that no face, edge, coedge, surface-curve
/// support, written intersection support, blend support, blend spine, offset
/// support, or sweep or revolution directrix references and that have no
/// written family. A cacheless procedural surface that the transmit writer
/// states with its whole construction counts as referenced.
fn without_unwritten_orphans(ir: Cow<'_, CadIr>) -> (Cow<'_, CadIr>, Vec<OmittedCarrier>) {
    let model = &ir.geometry;
    let mut surfaces: BTreeSet<&SurfaceId> = model.faces.iter().map(|face| &face.surface).collect();
    let index = ChartIndex::new(&ir);
    surfaces.extend(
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
    );
    let procedural_curves: BTreeSet<_> = model
        .curves
        .iter()
        .filter_map(|curve| curve.geometry.procedural_construction())
        .collect();
    for procedural in &model.procedural_curves {
        let context = match procedural.definition() {
            ProceduralCurveDefinition::SurfaceCurve { family, .. } => family.context(),
            ProceduralCurveDefinition::Intersection { context, .. }
                if procedural_curves.contains(&procedural.id) =>
            {
                context
            }
            _ => continue,
        };
        surfaces.extend(
            context
                .sides()
                .iter()
                .filter_map(|side| side.surface.as_ref()),
        );
    }
    let mut curves: BTreeSet<&CurveId> = model
        .edges
        .iter()
        .filter_map(|edge| match &edge.carrier {
            EdgeCarrier::Curve(curve) | EdgeCarrier::Bounded(curve, _) => Some(curve),
            EdgeCarrier::Free | EdgeCarrier::Endpoints(_) => None,
        })
        .collect();
    curves.extend(
        model
            .coedges
            .iter()
            .filter_map(|coedge| coedge.use_curve.as_ref().map(|use_curve| &use_curve.curve)),
    );
    for procedural in &model.procedural_surfaces {
        if let ProceduralSurfaceDefinition::Blend(blend) = procedural.definition() {
            surfaces.extend(blend.supports().iter().flatten().map(|side| &side.surface));
            curves.extend(blend.spine());
        }
    }
    let definitions: BTreeMap<_, _> = model
        .procedural_surfaces
        .iter()
        .map(|procedural| (&procedural.id, procedural.definition()))
        .collect();
    loop {
        let known = (surfaces.len(), curves.len());
        for surface in &model.surfaces {
            let SurfaceGeometry::Procedural {
                construction,
                cache: None,
            } = &surface.geometry
            else {
                continue;
            };
            if !surfaces.contains(&surface.id) {
                continue;
            }
            match definitions.get(construction) {
                Some(ProceduralSurfaceDefinition::Offset(offset)) => {
                    surfaces.insert(offset.support());
                }
                Some(ProceduralSurfaceDefinition::LinearSweep(sweep)) => {
                    curves.insert(sweep.directrix());
                }
                Some(ProceduralSurfaceDefinition::AxisRevolution(revolution)) => {
                    curves.insert(revolution.directrix());
                }
                _ => {}
            }
        }
        if (surfaces.len(), curves.len()) == known {
            break;
        }
    }
    let mut omitted = Vec::new();
    let mut omitted_surfaces = BTreeSet::new();
    for surface in &model.surfaces {
        if !surfaces.contains(&surface.id) && unwritten_surface(&surface.geometry) {
            omitted.push(OmittedCarrier {
                carrier: CarrierFamily::Surface,
                id: surface.id.to_string(),
                kind: describe::surface_kind(&ir, &surface.geometry),
                reason: OmissionReason::NoRecordFamily,
            });
            omitted_surfaces.insert(surface.id.clone());
        }
    }
    let curve_definitions: BTreeMap<_, _> = model
        .procedural_curves
        .iter()
        .map(|procedural| (&procedural.id, procedural.definition()))
        .collect();
    let mut omitted_curves = BTreeSet::new();
    for curve in &model.curves {
        if !curves.contains(&curve.id) && unwritten_curve(&curve.geometry) {
            let surface_curve = matches!(
                curve
                    .geometry
                    .procedural_construction()
                    .and_then(|construction| curve_definitions.get(construction)),
                Some(ProceduralCurveDefinition::SurfaceCurve { .. })
            );
            omitted.push(OmittedCarrier {
                carrier: CarrierFamily::Curve,
                id: curve.id.to_string(),
                kind: describe::curve_kind(&ir, &curve.geometry),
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

/// The leaf basis of a placed surface chain with the composed placement
/// applied, or `None` when `geometry` is not placed or a placement does not
/// keep the basis parameterization.
fn placed_surface_chain(geometry: &SolvedSurfaceGeometry) -> Option<SolvedSurfaceGeometry> {
    let mut placements = Vec::new();
    let mut current = geometry;
    while let SolvedSurfaceGeometry::Transformed(placed) = current {
        placements.push(placed.transform());
        current = placed.basis();
    }
    if placements.is_empty() {
        return None;
    }
    placement::placed_surface(placement::composed(&placements)?, current)
}

/// The leaf basis of a placed curve chain with the composed placement applied,
/// or `None` when `geometry` is not placed or a placement does not keep the
/// basis parameterization.
fn placed_curve_chain(geometry: &SolvedCurveGeometry) -> Option<SolvedCurveGeometry> {
    let mut placements = Vec::new();
    let mut current = geometry;
    while let SolvedCurveGeometry::Transformed(placed) = current {
        placements.push(placed.transform());
        current = placed.basis();
    }
    if placements.is_empty() {
        return None;
    }
    placement::placed_curve(placement::composed(&placements)?, current)
}

mod opaque;

#[cfg(test)]
mod tests;
