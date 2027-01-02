// SPDX-License-Identifier: Apache-2.0
//! The generic B-rep projection chain.
//!
//! The module starts with the pure helpers the host chain read before it built
//! its B-rep: the shell-component split, the typed ownership hierarchy
//! projection, the sheet-dummy edge recovery, and the sequence sorts. Later
//! sub-stages grow the chain here; the host keeps its policy, context, and
//! accounting.

use cadmpeg_ir::eval::decode;
use cadmpeg_lower::joined_knots::knot_runs;
use std::borrow::Cow;
use std::collections::HashMap;
type FastMap<K, V> = std::collections::HashMap<K, V, cadmpeg_ir::identity_hash::FastBuildHasher>;

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::{AnnotationBuilder, AnnotationKey, Annotations, StreamHandle};
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveMetadata};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    CoedgeId, CurveId, EdgeId, FaceId, Identity, IdentityKey, IdentityKeyTail, LoopId, PointId,
    SurfaceId, VertexId,
};
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::topology::owners::loops_from_faces;
use cadmpeg_ir::topology::{
    Body, Coedge as IrCoedge, Edge, Face, FaceLoops, Loop, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::topology::{Loop as IrLoop, LoopBoundary as IrLoopBoundary, PcurveUse};
use cadmpeg_ir::Exactness;

use crate::xt::carrier::geometry_work::projections::Projections;
use crate::xt::emitted::carrier::{chart_between, LINEAR_RESOLUTION_MM};
use crate::xt::emitted::evaluate::{self, finite};
use crate::xt::emitted::lane_refusal::LaneRefusals;
use crate::xt::emitted::polar_fit::{fitted_polar_pcurve, polar_fit_departure};
use crate::xt::emitted::replay_solves::{lease_workers, ReplaySolves, SurfaceDigestScope};
use crate::xt::identity::{XtIdentityKind, XtScopeRole};
use crate::xt::issue::UnresolvedRangeReason;
use crate::xt::policy::{EmittedProjectionHost, IdentityCandidate, XtKeySources, XtProjectionSite};
use cadmpeg_ir::eval::edge_range::{conic_angle_within, forward_arc, is_full_turn};
use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
use cadmpeg_ir::geometry::nurbs::homogeneous::RANGE_ROUNDING;
use cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain;
use cadmpeg_ir::geometry::pcurve::{image::CurveImage, PcurveGeometry};
use cadmpeg_ir::geometry::revolved::RevolvedForm;
use cadmpeg_ir::scalar::FinitePoint3;

/// The staging a shared projection writes through while it resolves host steps.
pub struct ProjectedSink<'a> {
    /// The projected B-rep the shared orchestrator stages into.
    pub brep: &'a mut ProjectedBrep,
    /// The annotations the emission records.
    pub annotations: &'a mut AnnotationBuilder,
    /// The memo of exact solves the decodes of the site's saved states share,
    /// when the host keeps one.
    pub solves: Option<&'a ReplaySolves>,
}

/// One approximate carrier the shared chain counts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ApproximationEvent {
    /// An intersection chart curve with its stored fit tolerance.
    Intersection(
        /// The chart's stored fit tolerance, or `None` when absent.
        Option<f64>,
    ),
    /// A fitted surface-parameter curve at its sampled tolerance.
    SurfaceCurve(
        /// The sampled fit tolerance, millimetres.
        f64,
    ),
    /// A fitted blend surface at its fit tolerance.
    Blend(
        /// The fit tolerance, millimetres.
        f64,
    ),
    /// An inverse NURBS boundary cache at its sampled maximum distance.
    InverseBoundary(
        /// The sampled maximum distance, millimetres.
        f64,
    ),
    /// A bounded wrapper that crosses the seam of a closed intersection
    /// chart.
    ChartSeamCrossing,
    /// A cylinder line pcurve of a circle whose axis is tilted from the
    /// cylinder axis, at its fit tolerance.
    TiltedCircleLine(
        /// The fit tolerance, millimetres.
        f64,
    ),
}

/// A degree-one intersection chart copied onto a trim whose parameters leave
/// its knot domain, with what a refinement reads from the construction of the
/// chart.
#[derive(Debug, Clone)]
pub struct BoundedChart {
    /// The two support surfaces of the intersection.
    pub supports: [SurfaceId; 2],
    /// The fit tolerance the intersection construction states, millimetres.
    pub fit_tolerance: f64,
}

/// The IR arenas and neutral facts one projected B-rep stages.
///
/// The shared chain writes the arenas and records every issue it meets. The
/// host maps both to its model and its loss vocabulary.
#[derive(Debug, Default)]
pub struct ProjectedBrep {
    /// Source locations for projected entities.
    pub annotations: Annotations,
    /// Top-level solid or sheet bodies.
    pub bodies: Vec<Body>,
    /// Solid regions and sheet regions owned by each body.
    pub regions: Vec<Region>,
    /// Shells owned by each region.
    pub shells: Vec<Shell>,
    /// Faces reached through face-use bridge records.
    pub faces: Vec<Face>,
    /// Loops reached through `00 0f` loop heads.
    pub loops: Vec<Loop>,
    /// Coedges in loop-ring order.
    pub coedges: Vec<IrCoedge>,
    /// Edges resolved from edge-use records.
    pub edges: Vec<Edge>,
    /// Vertices resolved from vertex-use and world-point records.
    pub vertices: Vec<Vertex>,
    /// World points converted to millimetres.
    pub points: Vec<Point>,
    /// Analytic, NURBS, or opaque support surfaces.
    pub surfaces: Vec<Surface>,
    /// Exact procedural constructions behind emitted support surfaces.
    pub procedural_surfaces: Vec<ProceduralSurface>,
    /// Analytic, NURBS, or opaque support curves.
    pub curves: Vec<Curve>,
    /// Parametric constructions behind emitted surface-parameter curves.
    pub procedural_curves: Vec<ProceduralCurve>,
    /// Pcurves derived for supported analytic and NURBS-boundary cases.
    pub pcurves: Vec<Pcurve>,
    /// Records whose carrier kind the codec does not type, retained as opaque
    /// payloads.
    pub unknowns: Vec<UnknownRecord>,
    /// Approximate carriers the chain counted, for the host's loss vocabulary.
    pub approximations: Vec<ApproximationEvent>,
    /// The curves of [`Self::curves`] that copy an intersection chart.
    pub bounded_charts: std::collections::BTreeMap<CurveId, BoundedChart>,
    /// The fields of stated records that the completion replaced with a value
    /// it computed.
    pub computed_fields: std::collections::BTreeSet<(AnnotationKey, &'static str)>,
}

pub(crate) fn mint<T: From<Identity>>(
    projection: &dyn EmittedProjectionHost,
    role: XtScopeRole,
    kind: XtIdentityKind,
    site: XtProjectionSite,
    candidate: &IdentityCandidate<'_>,
) -> Result<T, CodecError> {
    let scope = projection.identity_scope(role)?;
    let kind_text = projection.identity_kind(kind);
    let source = projection.identity_key(site, candidate);
    let key = match source {
        XtKeySources::RecordAttr => candidate.node.map(|xmt| IdentityKey::from(u32::from(xmt))),
        XtKeySources::OwnerAttr => candidate.owner.map(|xmt| IdentityKey::from(u32::from(xmt))),
        XtKeySources::Ordinal => Some(IdentityKey::from(candidate.ordinal)),
        XtKeySources::Composite => match candidate.composite {
            Some(composite) => {
                Some(IdentityKey::try_from(composite).map_err(CodecError::malformed)?)
            }
            None => {
                return Err(CodecError::malformed(format!(
                    "{site:?} states a composite identity key with no composite key supplied"
                )))
            }
        },
    };
    let Some(key) = key else {
        return Err(CodecError::malformed(format!(
            "{site:?} states no candidate identity key"
        )));
    };
    let key = match candidate.site_key {
        Some(site_key) => match projection.identity_tail(site, Some(site_key)) {
            Some(tail) => {
                let tail = IdentityKeyTail::try_new(tail).map_err(CodecError::malformed)?;
                key.with_tail(&tail)
            }
            None => key,
        },
        None => key,
    };
    scope.id_from_display_kind::<T>(kind_text, key)
}

pub(crate) const NURBS_CACHE_SAMPLES_PER_SPAN: u32 = 8;

pub(crate) fn looser_tolerance(left: f64, right: f64) -> f64 {
    if left >= right {
        left
    } else {
        right
    }
}

/// The golden-section steps that refine the sample nearest a point.
pub(crate) const NEAREST_REFINEMENTS: u32 = 80;

/// The range of a compact circle or ellipse edge from its vertex angles and
/// marker (spec §7.2), and whether the marker reverses it. `allowances` bound
/// how far each vertex may lie off the carrier.
pub(crate) fn conic_edge_range(
    geometry: &CurveGeometry,
    marker_reversed: bool,
    [start, end]: [cadmpeg_ir::math::Point3; 2],
    allowances: [f64; 2],
    closed: bool,
) -> Option<([f64; 2], bool)> {
    let CurveGeometry::Solved(conic) = geometry else {
        return None;
    };
    let (start_angle, end_angle) = (
        conic_angle_within(conic, start, allowances[0])?,
        conic_angle_within(conic, end, allowances[1])?,
    );
    if !closed && (start.distance(end) <= LINEAR_RESOLUTION_MM || start_angle == end_angle) {
        return None;
    }
    let ends = if closed {
        [start_angle; 2]
    } else if marker_reversed {
        [end_angle, start_angle]
    } else {
        [start_angle, end_angle]
    };
    Some((forward_arc(ends)?, marker_reversed))
}

/// The range between the parameters where `nurbs` passes within `allowance` of
/// each endpoint, and whether the edge runs against it. A curve that passes an
/// endpoint twice, or whose seam is as near to it as any other place, states no
/// range: the edge can start or end on either side of the seam.
pub(crate) fn nurbs_vertex_range(
    ctx: &DecodeContext<'_>,
    nurbs: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    endpoints: [cadmpeg_ir::math::Point3; 2],
    allowance: f64,
) -> Result<Result<([f64; 2], bool), UnresolvedRangeReason>, cadmpeg_core::CodecError> {
    let poles = nurbs.pole_rows();
    let closed = poles.point_at(0) == poles.point_at(poles.count() - 1);
    let mut parameters = [0.0; 2];
    for (slot, target) in endpoints.into_iter().enumerate() {
        let Some((domain, mut candidates)) =
            nurbs_minima_near(ctx, nurbs, target, allowance, true)?
        else {
            return Ok(Err(UnresolvedRangeReason::NoDomain));
        };
        let [low, high] = domain;
        candidates.sort_by(|left, right| left.0.total_cmp(&right.0));
        let within = |&(_, squared): &(f64, f64)| squared <= allowance * allowance;
        let passes = candidates
            .chunk_by(|left, right| within(left) == within(right))
            .filter(|pass| within(&pass[0]))
            .count();
        let seam = |at: f64| candidates.iter().any(|near| near.0 == at && within(near));
        let around_seam = closed && passes > 1 && seam(low) && seam(high);
        if passes - usize::from(around_seam) != 1 {
            return Ok(Err(if passes == 0 {
                UnresolvedRangeReason::VertexOffCurve
            } else {
                UnresolvedRangeReason::VertexPassedMultipleTimes
            }));
        }
        let Some(&(parameter, nearest)) = candidates
            .iter()
            .min_by(|left, right| left.1.total_cmp(&right.1))
        else {
            return Ok(Err(UnresolvedRangeReason::NoDomain));
        };
        let reach = nearest.sqrt() + LINEAR_RESOLUTION_MM;
        if around_seam
            && candidates
                .iter()
                .any(|&(at, squared)| (at == low || at == high) && squared.sqrt() <= reach)
        {
            return Ok(Err(UnresolvedRangeReason::SeamAmbiguous));
        }
        parameters[slot] = parameter;
    }
    let [start, end] = parameters;
    Ok(match start.partial_cmp(&end) {
        Some(std::cmp::Ordering::Less) => Ok(([start, end], false)),
        Some(std::cmp::Ordering::Greater) => Ok(([end, start], true)),
        _ => Err(UnresolvedRangeReason::EqualParameters),
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum InverseResolution<T> {
    NoMatch,
    Unique(T),
    Ambiguous,
}

pub(crate) const INVERSE_SAMPLE_COUNT: usize = 32;

pub(crate) const INVERSE_PARAMETER_TOLERANCE: f64 = 1.0e-10;

pub(crate) const INVERSE_ABSOLUTE_TOLERANCE_MM: f64 = 1.0e-6;

pub(crate) const INVERSE_RELATIVE_TOLERANCE: f64 = 8.0 * f64::EPSILON;

pub(crate) fn unique_inverse_parameter(
    mut candidates: Vec<(f64, f64)>,
    tolerance: f64,
    parameter_domain: [f64; 2],
) -> InverseResolution<f64> {
    let tolerance_squared = tolerance * tolerance;
    candidates.retain(|(parameter, error)| {
        parameter.is_finite() && error.is_finite() && *error <= tolerance_squared
    });
    candidates.sort_by(|left, right| left.0.total_cmp(&right.0));
    let parameter_tolerance = (INVERSE_PARAMETER_TOLERANCE * parameter_domain[1]
        - INVERSE_PARAMETER_TOLERANCE * parameter_domain[0])
        .abs();
    let mut unique_len = 0;
    for index in 0..candidates.len() {
        let candidate = candidates[index];
        if unique_len > 0
            && (candidate.0 - candidates[unique_len - 1].0).abs() <= parameter_tolerance
        {
            if candidate.1 < candidates[unique_len - 1].1 {
                candidates[unique_len - 1] = candidate;
            }
        } else {
            candidates[unique_len] = candidate;
            unique_len += 1;
        }
    }
    candidates.truncate(unique_len);
    match candidates.as_slice() {
        [] => InverseResolution::NoMatch,
        [(parameter, _)] => InverseResolution::Unique(*parameter),
        _ => InverseResolution::Ambiguous,
    }
}

pub(crate) fn nurbs_parameter_at_point(
    ctx: &DecodeContext<'_>,
    nurbs: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    target: cadmpeg_ir::math::Point3,
) -> Result<InverseResolution<f64>, cadmpeg_core::CodecError> {
    let key = || {
        use super::replay_solves::{CompactInputKey, KeySink};
        let mut key = CompactInputKey::default();
        key.add([target.x.to_bits(), target.y.to_bits(), target.z.to_bits()].into_iter())?;
        key.nurbs_curve(nurbs)?;
        Some(key)
    };
    super::inverse_cache::reuse_slot(key, || {
        nurbs_parameter_at_point_with(ctx, nurbs, target, true)
    })
}

/// [`nurbs_parameter_at_point`], with `prune` choosing whether knot spans
/// whose pole box lies farther from `target` than the acceptance tolerance
/// are skipped.
///
/// Every candidate comes from a parameter inside one knot span, and
/// [`unique_inverse_parameter`] keeps only candidates whose squared distance
/// is within the squared tolerance. A span whose pole box excludes `target`
/// by more than that tolerance plus the rounding allowance holds no such
/// candidate, so skipping it removes only candidates the filter would drop.
pub(crate) fn nurbs_parameter_at_point_with(
    ctx: &DecodeContext<'_>,
    nurbs: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    target: cadmpeg_ir::math::Point3,
    prune: bool,
) -> Result<InverseResolution<f64>, cadmpeg_core::CodecError> {
    let tolerance = match nurbs.pole_rows() {
        cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial { points } => {
            inverse_coordinate_tolerance(
                points
                    .iter()
                    .copied()
                    .map(FinitePoint3::get)
                    .chain(std::iter::once(target)),
            )
        }
        cadmpeg_ir::geometry::nurbs::NurbsPoles3::Rational { points } => {
            inverse_coordinate_tolerance(
                points
                    .iter()
                    .map(|pole| pole.point.get())
                    .chain(std::iter::once(target)),
            )
        }
    };
    let Some((domain, candidates)) = nurbs_minima_near(ctx, nurbs, target, tolerance, prune)?
    else {
        return Ok(InverseResolution::NoMatch);
    };
    Ok(unique_inverse_parameter(candidates, tolerance, domain))
}

/// A curve domain, and the parameter and squared distance of samples and local
/// minima in it.
type MinimaNear = ([f64; 2], Vec<(f64, f64)>);

/// The domain of `nurbs`, and each sample and local minimum of its distance to
/// `target`. With `prune`, a knot span
/// whose pole box lies farther than `reach` gives none.
fn nurbs_minima_near(
    ctx: &DecodeContext<'_>,
    nurbs: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    target: cadmpeg_ir::math::Point3,
    reach: f64,
    prune: bool,
) -> Result<Option<MinimaNear>, cadmpeg_core::CodecError> {
    let Some(domain) = nurbs_curve_parameter_domain(nurbs)
        .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints)
    else {
        return Ok(None);
    };
    let candidates = sampled_minima::sampled_parameter_minima(
        nurbs.knots(),
        domain,
        INVERSE_ABSOLUTE_TOLERANCE_MM,
        |parameter| {
            Ok(
                finite(decode::nurbs_curve_point_at(ctx, nurbs, parameter))?.map(|point| {
                    (point.x - target.x).powi(2)
                        + (point.y - target.y).powi(2)
                        + (point.z - target.z).powi(2)
                }),
            )
        },
        |span| {
            !prune
                || !cadmpeg_ir::eval::pole_box::PoleBox::of_curve_span(nurbs, span)
                    .is_some_and(|hull| hull.excludes(target, reach))
        },
    )?;
    Ok(candidates.map(|candidates| (domain, candidates)))
}

/// Whether the part of `nurbs` over `range` keeps clear of the half turn of
/// `form`, where the angle of a polar image jumps by a turn. Poles of weight
/// zero or less do not bound their curve.
fn misses_half_turn(
    form: &RevolvedForm,
    nurbs: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    range: [f64; 2],
) -> bool {
    let Ok(used) = nurbs.restricted(range, RANGE_ROUNDING) else {
        return false;
    };
    used.weights()
        .is_none_or(|weights| weights.iter().all(|weight| weight.get() > 0.0))
        && matches!(form.spline_image(&used), Ok(Some(image)) if !image.meets_half_turn())
}

pub(crate) fn nurbs_edge_parameter_range(
    ctx: &DecodeContext<'_>,
    solves: Option<&ReplaySolves>,
    edge: &Edge,
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    endpoints: Option<[cadmpeg_ir::math::Point3; 2]>,
) -> Result<Option<[f64; 2]>, cadmpeg_core::CodecError> {
    let Some(domain) = nurbs_curve_parameter_domain(curve) else {
        return Ok(None);
    };
    let domain = domain.endpoints();
    let range = if let Some(range) = edge.param_range() {
        range.get()
    } else {
        let Some([start, end]) = endpoints else {
            return Ok(None);
        };
        match (
            ReplaySolves::curve_parameter(solves, ctx, curve, start)?,
            ReplaySolves::curve_parameter(solves, ctx, curve, end)?,
        ) {
            (InverseResolution::Unique(start), InverseResolution::Unique(end)) => [start, end],
            _ => return Ok(None),
        }
    };
    if !range[0].is_finite()
        || !range[1].is_finite()
        || range[0] == range[1]
        || range
            .iter()
            .any(|parameter| *parameter < domain[0] || *parameter > domain[1])
    {
        return Ok(None);
    }
    Ok(Some([range[0].min(range[1]), range[0].max(range[1])]))
}

fn coordinate_scale(points: impl IntoIterator<Item = cadmpeg_ir::math::Point3>) -> Option<f64> {
    points
        .into_iter()
        .flat_map(|point| [point.x.abs(), point.y.abs(), point.z.abs()])
        .filter(|magnitude| magnitude.is_finite())
        .fold(None, |largest, magnitude| match largest {
            Some(known) if known >= magnitude => Some(known),
            _ => Some(magnitude),
        })
}

pub(crate) fn inverse_coordinate_tolerance(
    points: impl IntoIterator<Item = cadmpeg_ir::math::Point3>,
) -> f64 {
    match coordinate_scale(points) {
        Some(scale) => looser_tolerance(
            INVERSE_ABSOLUTE_TOLERANCE_MM,
            scale * INVERSE_RELATIVE_TOLERANCE,
        ),
        None => INVERSE_ABSOLUTE_TOLERANCE_MM,
    }
}

/// The host step that charges one admitted entity.
///
/// The edge walk charges each record it emits. A host implements it over its
/// decode budget; no host type crosses the interface.
pub trait EdgeAdmission {
    /// Charge one admitted B-rep entity.
    ///
    /// # Errors
    ///
    /// Propagates the host's resource refusal.
    fn admit_entity(&mut self) -> Result<(), CodecError>;
}

/// [`EdgeAdmission`] that charges one entity to a [`DecodeContext`] under a
/// host-supplied operation label.
pub struct ContextEdgeAdmission<'a, 'ctx>(pub &'a DecodeContext<'ctx>, pub &'static str);

impl EdgeAdmission for ContextEdgeAdmission<'_, '_> {
    fn admit_entity(&mut self) -> Result<(), CodecError> {
        self.0.charge_entities(1, self.1)?;
        Ok(())
    }
}

/// The B-rep arenas that one derived pass reads.
#[derive(Clone, Copy)]
pub struct BrepArenas<'a> {
    pub(crate) faces: &'a [Face],
    pub(crate) surfaces: &'a [Surface],
    pub(crate) loops: &'a [IrLoop],
    pub(crate) coedges: &'a [IrCoedge],
    pub(crate) edges: &'a [Edge],
    pub(crate) curves: &'a [Curve],
    pub(crate) points: &'a [Point],
    pub(crate) vertices: &'a [Vertex],
}

impl<'a> BrepArenas<'a> {
    /// The arenas of `brep`.
    #[must_use]
    pub fn of(brep: &'a ProjectedBrep) -> Self {
        Self {
            faces: &brep.faces,
            surfaces: &brep.surfaces,
            loops: &brep.loops,
            coedges: &brep.coedges,
            edges: &brep.edges,
            curves: &brep.curves,
            points: &brep.points,
            vertices: &brep.vertices,
        }
    }
}

pub(crate) struct BrepLookup<'a> {
    loop_faces: FastMap<&'a LoopId, &'a Face>,
    surfaces: FastMap<&'a SurfaceId, &'a Surface>,
    edges: FastMap<&'a EdgeId, &'a Edge>,
    curves: FastMap<&'a CurveId, &'a Curve>,
    vertex_points: FastMap<&'a VertexId, &'a Point>,
}

impl<'a> BrepLookup<'a> {
    #[cfg(test)]
    pub(crate) fn new(arenas: BrepArenas<'a>) -> Self {
        Self::from_parts(
            arenas.faces,
            arenas.surfaces,
            arenas.loops,
            arenas.edges,
            arenas.curves,
            arenas.points,
            arenas.vertices,
        )
    }

    pub(crate) fn from_parts(
        faces: &'a [Face],
        surfaces: &'a [Surface],
        loops: &'a [IrLoop],
        edges: &'a [Edge],
        curves: &'a [Curve],
        points: &'a [Point],
        vertices: &'a [Vertex],
    ) -> Self {
        let faces = faces
            .iter()
            .map(|face| (&face.id, face))
            .collect::<FastMap<_, _>>();
        let loop_faces = loops_from_faces(&faces, loops);
        let surfaces = surfaces
            .iter()
            .map(|surface| (&surface.id, surface))
            .collect::<FastMap<_, _>>();
        let edges = edges
            .iter()
            .map(|edge| (&edge.id, edge))
            .collect::<FastMap<_, _>>();
        let curves = curves
            .iter()
            .map(|curve| (&curve.id, curve))
            .collect::<FastMap<_, _>>();
        let points = points
            .iter()
            .map(|point| (&point.id, point))
            .collect::<FastMap<_, _>>();
        let vertex_points = vertices
            .iter()
            .filter_map(|vertex| points.get(&vertex.point).map(|point| (&vertex.id, *point)))
            .collect::<FastMap<_, _>>();
        Self {
            loop_faces,
            surfaces,
            edges,
            curves,
            vertex_points,
        }
    }
}

/// A coedge without a pcurve, with the carriers that can state one.
#[derive(Clone, Copy)]
struct BareCoedge<'a> {
    /// The place of the coedge in its arena.
    index: usize,
    coedge: &'a IrCoedge,
    surface: &'a SurfaceGeometry,
    edge: &'a Edge,
    curve: &'a CurveGeometry,
}

/// The coedges of `coedges` that have no pcurve and whose face and edge have a
/// carrier.
fn bare_coedges<'a>(
    lookup: &'a BrepLookup<'a>,
    coedges: &'a [IrCoedge],
) -> impl Iterator<Item = BareCoedge<'a>> {
    coedges.iter().enumerate().filter_map(|(index, coedge)| {
        if !coedge.pcurves.is_empty() {
            return None;
        }
        let face = lookup.loop_faces.get(&coedge.owner_loop)?;
        let edge = lookup.edges.get(&coedge.edge)?;
        Some(BareCoedge {
            index,
            coedge,
            surface: &lookup.surfaces.get(&face.surface)?.geometry,
            edge,
            curve: &lookup.curves.get(edge.curve()?)?.geometry,
        })
    })
}

/// The derived pcurve `geometry` with the identity that `key` gives.
fn derived_pcurve(
    policy: &dyn EmittedProjectionHost,
    scope_role: XtScopeRole,
    key: &str,
    geometry: PcurveGeometry,
    metadata: PcurveMetadata,
) -> Result<Pcurve, CodecError> {
    let id = mint(
        policy,
        scope_role,
        XtIdentityKind::Pcurve,
        XtProjectionSite::Pcurve,
        &IdentityCandidate {
            composite: Some(key),
            ..IdentityCandidate::default()
        },
    )?;
    Ok(Pcurve {
        id,
        geometry,
        metadata,
    })
}

// resource-cap: MAX_DERIVED_PCURVE_WORKERS = N
const MAX_DERIVED_PCURVE_WORKERS: usize = 16;

const PARALLEL_CYLINDRICAL_MIN_CANDIDATES: usize = 32;

const PARALLEL_SPHERICAL_MIN_CANDIDATES: usize = 16;

const PARALLEL_NURBS_MIN_CANDIDATES: usize = 4;

fn ordered_on_workers<I: Sync, T: Send>(
    ctx: &DecodeContext<'_>,
    solves: Option<&ReplaySolves>,
    max_workers: usize,
    inputs: &[I],
    evaluate: impl Fn(&DecodeContext<'_>, &I) -> Result<T, CodecError> + Sync,
) -> Result<Vec<T>, CodecError> {
    ordered_on_workers_with_serial_warm(ctx, solves, max_workers, inputs, |_, _| {}, evaluate)
}

fn ordered_on_workers_with_serial_warm<I: Sync, T: Send>(
    ctx: &DecodeContext<'_>,
    solves: Option<&ReplaySolves>,
    max_workers: usize,
    inputs: &[I],
    warm_serial: impl FnOnce(&DecodeContext<'_>, &[I]),
    evaluate: impl Fn(&DecodeContext<'_>, &I) -> Result<T, CodecError> + Sync,
) -> Result<Vec<T>, CodecError> {
    let workers = cadmpeg_core::parallelism()
        .min(max_workers)
        .min(inputs.len());
    let (permit, workers) = lease_workers(solves, workers);
    if permit.as_ref().is_some_and(|lease| lease.count() == 0) {
        warm_serial(ctx, inputs);
    }
    let schedule = if inputs.len() >= 2 {
        Schedule::at_once(workers)
    } else {
        Schedule {
            workers,
            ..Schedule::default()
        }
    };
    let shared = Projections::current();
    ctx.try_map_ordered_with(schedule, inputs, |ctx, input| {
        Projections::scoped(shared.as_ref(), || evaluate(ctx, input))
    })
}

const PERIODIC_FULL_TURN_TOLERANCE: f64 = 1.0e-9;

#[derive(Debug, Default)]
pub(crate) struct FullTurnRanges {
    pub(crate) moved: Vec<(cadmpeg_ir::ids::EdgeId, cadmpeg_ir::topology::EdgeCarrier)>,
    pub(crate) derived: Vec<cadmpeg_ir::ids::EdgeId>,
}

/// Start each full-turn circle or ellipse edge range at its vertex (spec
/// §7.2), once the seam passes have placed the derived vertex of a sentinel
/// closed circle. A closed circle or ellipse edge with no range receives the
/// full turn from its vertex. A moved or stated range is derived.
pub(crate) fn phase_full_turn_edge_ranges(
    vertices: &[Vertex],
    points: &[Point],
    curves: &[Curve],
    edges: &[Edge],
) -> FullTurnRanges {
    let vertex_points = vertices
        .iter()
        .map(|vertex| {
            let bound = vertex.tolerance.map_or(LINEAR_RESOLUTION_MM, |tolerance| {
                looser_tolerance(tolerance.get(), LINEAR_RESOLUTION_MM)
            });
            (&vertex.id, (&vertex.point, bound))
        })
        .collect::<HashMap<_, _>>();
    let points = points
        .iter()
        .map(|point| (&point.id, point.position().get()))
        .collect::<HashMap<_, _>>();
    let curves = curves
        .iter()
        .map(|curve| (&curve.id, &curve.geometry))
        .collect::<HashMap<_, _>>();
    let mut ranges = FullTurnRanges::default();
    for edge in edges {
        if edge.start() != edge.end() {
            continue;
        }
        let stated = edge
            .param_range()
            .map(cadmpeg_ir::scalar::FiniteVector::get);
        if stated.is_some_and(|[start, end]| !is_full_turn(end - start)) {
            continue;
        }
        let Some(curve_id) = edge.curve() else {
            continue;
        };
        let (Some(CurveGeometry::Solved(geometry)), Some(&(point, bound))) = (
            curves.get(curve_id),
            edge.start().and_then(|vertex| vertex_points.get(vertex)),
        ) else {
            continue;
        };
        let Some(range) = points
            .get(point)
            .and_then(|point| conic_angle_within(geometry, *point, bound))
            .and_then(|phase| forward_arc([phase; 2]))
        else {
            continue;
        };
        if stated.is_some_and(|[start, end]| {
            (range[0] - start.min(end)).abs() <= PERIODIC_FULL_TURN_TOLERANCE
        }) {
            continue;
        }
        if let Ok(carrier) =
            cadmpeg_ir::topology::EdgeCarrier::new(Some(curve_id.clone()), Some(range))
        {
            ranges.moved.push((edge.id.clone(), carrier));
            ranges.derived.push(edge.id.clone());
        }
    }
    ranges
}

pub(crate) const EPS_AXIS_ALIGNMENT: f64 = 1.0e-9;

pub(crate) const EPS_NORMAL_NONZERO: f64 = 1.0e-12;
pub(crate) const EPS_PLANAR_DISTANCE: f64 = 1.0e-6;
pub(crate) const EPS_GEOMETRY_RESIDUAL: f64 = 1.0e-9;

fn axes_align(tilt: f64) -> bool {
    tilt * tilt <= 2.0 * EPS_AXIS_ALIGNMENT
}

fn planar_image(plane: &PlaneSurface, curve: &CurveGeometry) -> Option<PcurveGeometry> {
    let CurveGeometry::Solved(curve) = curve else {
        return None;
    };
    let aligned = match curve {
        SolvedCurveGeometry::Line(_) => |tilt: f64| tilt <= EPS_GEOMETRY_RESIDUAL,
        SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_) => axes_align,
        _ => return None,
    };
    let CurveImage { pcurve, departure } = plane.image(curve).ok()??;
    (departure.offset <= EPS_PLANAR_DISTANCE && aligned(departure.tilt)).then_some(pcurve)
}

#[derive(Debug, Default)]
pub(crate) struct PlanarPcurves {
    pub(crate) derived: Vec<(usize, Pcurve)>,
}

pub(crate) fn derive_planar_pcurves_with_lookup(
    lookup: &BrepLookup<'_>,
    coedges: &[IrCoedge],
    policy: &dyn EmittedProjectionHost,
    scope_role: XtScopeRole,
) -> Result<PlanarPcurves, CodecError> {
    let mut derived = Vec::new();
    for bare in bare_coedges(lookup, coedges) {
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = bare.surface else {
            continue;
        };
        let Some(geometry) = planar_image(plane, bare.curve) else {
            continue;
        };
        let key = bare.coedge.id.key();
        let metadata = PcurveMetadata::default();
        let pcurve = derived_pcurve(policy, scope_role, key.as_str(), geometry, metadata)?;
        derived.push((bare.index, pcurve));
    }
    Ok(PlanarPcurves { derived })
}

pub(crate) const EPS_CIRCLE_RADIUS_MATCH: f64 = 1.0e-6;
pub(crate) const EPS_RADIUS_ABSOLUTE: f64 = 1.0e-6;
pub(crate) const EPS_RADIUS_RELATIVE: f64 = 1.0e-9;

#[derive(Debug, Default)]
pub(crate) struct CylindricalPcurves {
    pub(crate) derived: Vec<(usize, Pcurve)>,
    pub(crate) refusals: Vec<String>,
    pub(crate) ambiguous_pcurve_parameters: usize,
    pub(crate) approximations: Vec<ApproximationEvent>,
}

#[cfg(test)]
pub(crate) fn derive_cylindrical_pcurves(
    ctx: &DecodeContext<'_>,
    arenas: BrepArenas<'_>,
    policy: &dyn EmittedProjectionHost,
    scope_role: XtScopeRole,
    key_prefix: &'static str,
) -> Result<CylindricalPcurves, CodecError> {
    let lookup = BrepLookup::new(arenas);
    derive_cylindrical_pcurves_with_lookup(
        ctx,
        None,
        &lookup,
        arenas.coedges,
        policy,
        scope_role,
        key_prefix,
    )
}

pub(crate) fn derive_cylindrical_pcurves_with_lookup(
    ctx: &DecodeContext<'_>,
    solves: Option<&ReplaySolves>,
    lookup: &BrepLookup<'_>,
    coedges: &[IrCoedge],
    policy: &dyn EmittedProjectionHost,
    scope_role: XtScopeRole,
    key_prefix: &'static str,
) -> Result<CylindricalPcurves, CodecError> {
    enum CylindricalOutcome {
        Derived {
            geometry: PcurveGeometry,
            parameter_range: Option<[f64; 2]>,
            fit_tolerance: Option<f64>,
        },
        Ambiguous,
        Refusal(String),
        Skip,
    }
    let mut refusals = Vec::new();
    let mut ambiguous_pcurve_parameters = 0_usize;
    let mut approximations = Vec::new();
    let position = |vertex_id: &VertexId| {
        lookup
            .vertex_points
            .get(vertex_id)
            .map(|point| point.position().get())
    };
    let evaluate_candidate =
        |ctx: &DecodeContext<'_>, (bare, cylinder): &(BareCoedge<'_>, &CylinderSurface)| {
            let edge = bare.edge;
            let form = RevolvedForm::from(*cylinder);
            let radius = cylinder.radius();
            let mut parameter_range = None;
            let mut fit_tolerance = None;
            let CurveGeometry::Solved(curve) = bare.curve else {
                return Ok(CylindricalOutcome::Skip);
            };
            let geometry = match curve {
                SolvedCurveGeometry::Circle(circle) => {
                    let Some(CurveImage { pcurve, departure }) = form.image(curve, 0.0) else {
                        return Ok(CylindricalOutcome::Skip);
                    };
                    let fits = departure.offset <= EPS_PLANAR_DISTANCE
                        && departure.radius < EPS_CIRCLE_RADIUS_MATCH
                        && axes_align(departure.tilt);
                    if !fits {
                        return Ok(CylindricalOutcome::Skip);
                    }
                    let center = circle.center().get();
                    let distance = departure.of_circle(circle.radius().get())
                        + evaluate::rounding_scale(cadmpeg_ir::math::Point3::new(
                            center.x.abs() + radius.get(),
                            center.y.abs() + radius.get(),
                            center.z.abs() + radius.get(),
                        ));
                    if distance > LINEAR_RESOLUTION_MM {
                        fit_tolerance = Some(distance);
                    }
                    pcurve
                }
                SolvedCurveGeometry::Line(_) | SolvedCurveGeometry::Ellipse(_) => {
                    let Some(CurveImage { pcurve, departure }) = form.image(curve, 0.0) else {
                        return Ok(CylindricalOutcome::Skip);
                    };
                    let tolerance = EPS_RADIUS_ABSOLUTE.max(radius.get() * EPS_RADIUS_RELATIVE);
                    let fits = departure.offset <= tolerance
                        && departure.radius <= tolerance
                        && axes_align(departure.tilt);
                    if !fits {
                        return Ok(CylindricalOutcome::Skip);
                    }
                    pcurve
                }
                SolvedCurveGeometry::Nurbs(nurbs) => {
                    let polar = match form.spline_image(nurbs) {
                        Ok(Some(polar)) => polar,
                        Ok(None) => return Ok(CylindricalOutcome::Skip),
                        Err(error) => {
                            return Ok(CylindricalOutcome::Refusal(format!(
                                "cylindrical pcurve for edge {}: {error}",
                                edge.id
                            )));
                        }
                    };
                    let radial_control_points: Vec<_> = polar
                        .radial_control_points()
                        .into_iter()
                        .map(cadmpeg_ir::scalar::FinitePoint2::get)
                        .collect();
                    if !quadratic_nurbs_has_constant_radius(
                        &radial_control_points,
                        polar.pole_rows().weights().as_deref(),
                        nurbs.knots(),
                        radius,
                    ) {
                        return Ok(CylindricalOutcome::Skip);
                    }
                    parameter_range = if let Some(range) = edge.param_range() {
                        Some(range.get())
                    } else {
                        let (Some(start), Some(end)) = (
                            edge.start().and_then(position),
                            edge.end().and_then(position),
                        ) else {
                            return Ok(CylindricalOutcome::Skip);
                        };
                        match (
                            nurbs_parameter_at_point(ctx, nurbs, start)?,
                            nurbs_parameter_at_point(ctx, nurbs, end)?,
                        ) {
                            (InverseResolution::Unique(start), InverseResolution::Unique(end)) => {
                                Some([start.min(end), start.max(end)])
                            }
                            (InverseResolution::Ambiguous, _)
                            | (_, InverseResolution::Ambiguous) => {
                                return Ok(CylindricalOutcome::Ambiguous);
                            }
                            _ => return Ok(CylindricalOutcome::Skip),
                        }
                    };
                    let Some(range) = parameter_range else {
                        return Ok(CylindricalOutcome::Skip);
                    };
                    let clear = misses_half_turn(&form, nurbs, range);
                    let polar = PcurveGeometry::PolarNurbs { nurbs: polar };
                    if clear {
                        polar
                    } else {
                        // The angle of the fit goes on past the half turn.
                        let extent = [range[0].min(range[1]), range[0].max(range[1])];
                        let Some(fitted) = fitted_polar_pcurve(&polar, extent)? else {
                            return Ok(CylindricalOutcome::Skip);
                        };
                        let distance = polar_fit_departure(&fitted, radius.get());
                        if distance > LINEAR_RESOLUTION_MM {
                            fit_tolerance = Some(distance);
                        }
                        fitted
                    }
                }
                _ => return Ok(CylindricalOutcome::Skip),
            };
            Ok(CylindricalOutcome::Derived {
                geometry,
                parameter_range,
                fit_tolerance,
            })
        };
    let mut candidates = Vec::new();
    let mut nurbs_without_range = 0_usize;
    for bare in bare_coedges(lookup, coedges) {
        let Some(SolvedSurfaceGeometry::Cylinder(cylinder)) = bare.surface.solved() else {
            continue;
        };
        if matches!(
            bare.curve,
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_))
        ) && bare.edge.param_range().is_none()
        {
            nurbs_without_range += 1;
        }
        candidates.push((bare, cylinder));
    }
    let outcomes =
        if candidates.len() >= PARALLEL_CYLINDRICAL_MIN_CANDIDATES || nurbs_without_range >= 4 {
            ordered_on_workers(
                ctx,
                solves,
                MAX_DERIVED_PCURVE_WORKERS,
                &candidates,
                evaluate_candidate,
            )?
        } else {
            candidates
                .iter()
                .map(|candidate| evaluate_candidate(ctx, candidate))
                .collect::<Result<Vec<_>, _>>()?
        };
    let mut derived = Vec::new();
    for ((bare, _), outcome) in candidates.into_iter().zip(outcomes) {
        let (geometry, parameter_range, fit_tolerance) = match outcome {
            CylindricalOutcome::Derived {
                geometry,
                parameter_range,
                fit_tolerance,
            } => (geometry, parameter_range, fit_tolerance),
            CylindricalOutcome::Ambiguous => {
                ambiguous_pcurve_parameters += 1;
                continue;
            }
            CylindricalOutcome::Refusal(message) => {
                refusals.push(message);
                continue;
            }
            CylindricalOutcome::Skip => continue,
        };
        let parameter_range = match parameter_range.map(cadmpeg_ir::scalar::FiniteVector::new) {
            Some(None) => continue,
            Some(Some(range)) => Some(range),
            None => None,
        };
        let fit_tolerance =
            match fit_tolerance.map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new) {
                Some(Err(_)) => continue,
                Some(Ok(tolerance)) => Some(tolerance),
                None => None,
            };
        if let Some(tolerance) = fit_tolerance {
            approximations.push(ApproximationEvent::TiltedCircleLine(tolerance.get()));
        }
        let key = format!("{key_prefix}{}", bare.coedge.id.key());
        let metadata = PcurveMetadata::general(None, parameter_range, fit_tolerance);
        let pcurve = derived_pcurve(policy, scope_role, &key, geometry, metadata)?;
        derived.push((bare.index, pcurve));
    }
    Ok(CylindricalPcurves {
        derived,
        refusals,
        ambiguous_pcurve_parameters,
        approximations,
    })
}

#[must_use]
pub(crate) fn quadratic_nurbs_has_constant_radius(
    radial_control_points: &[cadmpeg_ir::math::Point2],
    weights: Option<&[f64]>,
    knots: &[f64],
    radius: cadmpeg_ir::scalar::PositiveLength,
) -> bool {
    if radial_control_points.len() < 3
        || radial_control_points.len().is_multiple_of(2)
        || knots.len() != radial_control_points.len() + 3
        || weights.is_some_and(|weights| weights.len() != radial_control_points.len())
    {
        return false;
    }
    let radius = radius.get();
    let (values, multiplicities) = knot_runs(knots);
    let spans = (radial_control_points.len() - 1) / 2;
    if values.iter().any(|value| !value.is_finite())
        || values.windows(2).any(|pair| pair[1] <= pair[0])
        || multiplicities.len() != spans + 1
        || multiplicities
            .iter()
            .enumerate()
            .any(|(run, &count)| count != if run == 0 || run == spans { 3 } else { 2 })
    {
        return false;
    }
    let weight = |index: usize| weights.map_or(1.0, |weights| weights[index]);
    let choose_2 = [1.0, 2.0, 1.0];
    let choose_4 = [1.0, 4.0, 6.0, 4.0, 1.0];
    let tolerance = EPS_RADIUS_ABSOLUTE.max(radius * radius * EPS_RADIUS_RELATIVE);
    for start in (0..radial_control_points.len() - 1).step_by(2) {
        let homogeneous = [0, 1, 2].map(|offset| {
            let weight = weight(start + offset);
            let point = radial_control_points[start + offset];
            (point.u * weight, point.v * weight, weight)
        });
        for (degree, &denominator) in choose_4.iter().enumerate() {
            let mut identity = 0.0_f64;
            for i in 0usize..=2 {
                let Some(j) = degree.checked_sub(i) else {
                    continue;
                };
                if j > 2 {
                    continue;
                }
                let factor = choose_2[i] * choose_2[j] / denominator;
                identity += factor
                    * (homogeneous[i].0 * homogeneous[j].0 + homogeneous[i].1 * homogeneous[j].1
                        - radius * radius * homogeneous[i].2 * homogeneous[j].2);
            }
            if identity.abs() > tolerance {
                return false;
            }
        }
    }
    true
}

fn coaxial_circle_image(
    surface: &SolvedSurfaceGeometry,
    circle: &SolvedCurveGeometry,
) -> Option<PcurveGeometry> {
    let tolerance = match surface {
        SolvedSurfaceGeometry::Cone(cone)
            if (cone.ratio().get() - 1.0).abs() < EPS_NORMAL_NONZERO =>
        {
            EPS_CIRCLE_RADIUS_MATCH
        }
        SolvedSurfaceGeometry::Torus(torus) => {
            EPS_RADIUS_ABSOLUTE.max(torus.minor_radius().get().abs() * EPS_RADIUS_RELATIVE)
        }
        _ => return None,
    };
    let CurveImage { pcurve, departure } = RevolvedForm::of(surface)?.image(circle, 0.0)?;
    (runs_along_parallel(&pcurve)
        && departure.offset <= EPS_PLANAR_DISTANCE
        && departure.radius <= tolerance
        && axes_align(departure.tilt))
    .then_some(pcurve)
}

fn cone_generator_image(
    cone: &cadmpeg_ir::geometry::analytic::ConeSurface,
    line: &SolvedCurveGeometry,
    at: f64,
) -> Option<PcurveGeometry> {
    let CurveImage { pcurve, departure } = RevolvedForm::from(cone).image(line, at)?;
    let tolerance = EPS_RADIUS_ABSOLUTE.max(cone.radius().get().abs() * EPS_RADIUS_RELATIVE);
    (departure.offset <= tolerance && axes_align(departure.tilt)).then_some(pcurve)
}

fn runs_along_parallel(pcurve: &PcurveGeometry) -> bool {
    matches!(pcurve, PcurveGeometry::Line(line) if line.direction().as_raw().v == 0.0)
}

#[derive(Debug, Default)]
pub(crate) struct RevolvedPcurves {
    pub(crate) derived: Vec<(usize, Pcurve)>,
}

#[cfg(test)]
pub(crate) fn derive_revolved_pcurves(
    arenas: BrepArenas<'_>,
    policy: &dyn EmittedProjectionHost,
    scope_role: XtScopeRole,
    key_prefixes: [&'static str; 2],
) -> Result<RevolvedPcurves, CodecError> {
    let lookup = BrepLookup::new(arenas);
    derive_revolved_pcurves_with_lookup(&lookup, arenas.coedges, policy, scope_role, key_prefixes)
}

pub(crate) fn derive_revolved_pcurves_with_lookup(
    lookup: &BrepLookup<'_>,
    coedges: &[IrCoedge],
    policy: &dyn EmittedProjectionHost,
    scope_role: XtScopeRole,
    [circle_prefix, generator_prefix]: [&'static str; 2],
) -> Result<RevolvedPcurves, CodecError> {
    let mut derived = Vec::new();
    for bare in bare_coedges(lookup, coedges) {
        let (SurfaceGeometry::Solved(surface), CurveGeometry::Solved(curve)) =
            (bare.surface, bare.curve)
        else {
            continue;
        };
        let (image, key_prefix) = match (surface, curve) {
            (_, SolvedCurveGeometry::Circle(_)) => {
                (coaxial_circle_image(surface, curve), circle_prefix)
            }
            (SolvedSurfaceGeometry::Cone(cone), SolvedCurveGeometry::Line(_)) => {
                let middle = bare.edge.param_range().map_or(0.0, |range| {
                    let [start, end] = range.get();
                    start.midpoint(end)
                });
                (cone_generator_image(cone, curve, middle), generator_prefix)
            }
            _ => continue,
        };
        let Some(geometry) = image else {
            continue;
        };
        let key = format!("{key_prefix}{}", bare.coedge.id.key());
        let metadata = PcurveMetadata::default();
        let pcurve = derived_pcurve(policy, scope_role, &key, geometry, metadata)?;
        derived.push((bare.index, pcurve));
    }
    Ok(RevolvedPcurves { derived })
}

pub(crate) fn admitted_surface_poles(
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
) -> impl Iterator<Item = FinitePoint3> + '_ {
    (0..surface.u_count())
        .flat_map(move |u| (0..surface.v_count()).filter_map(move |v| surface.pole(u, v)))
}

#[derive(Debug, Default)]
pub(crate) struct SphericalPcurves {
    pub(crate) derived: Vec<(usize, Pcurve, Option<[f64; 2]>)>,
}

/// The largest angle from an end of a meridian at which a pole is that end.
const WIDEST_POLE_MARGIN: f64 = std::f64::consts::FRAC_PI_4;

pub(crate) struct SphereLineSpan {
    pub(crate) geometry: PcurveGeometry,
    pub(crate) range: Option<[f64; 2]>,
}

pub(crate) fn meridian_interval(
    range: Option<[f64; 2]>,
    vertex_angles: Option<[f64; 2]>,
    closed: bool,
) -> Option<[f64; 2]> {
    range.or_else(|| {
        let [start, end] = vertex_angles?;
        if start == end && !closed {
            return vertex_angles;
        }
        forward_arc([start, end])
    })
}

pub(crate) fn meridian_spans(
    ctx: &DecodeContext<'_>,
    sphere: &RevolvedForm,
    circle: &SolvedCurveGeometry,
    interval: Option<[f64; 2]>,
    margin: f64,
    reversed: bool,
) -> Result<Vec<SphereLineSpan>, CodecError> {
    let Some(PcurveGeometry::Line(line)) = sphere.image(circle, 0.0).map(|image| image.pcurve)
    else {
        return Ok(Vec::new());
    };
    let Some(interval) = interval else {
        return Ok(vec![SphereLineSpan {
            geometry: PcurveGeometry::Line(line),
            range: None,
        }]);
    };
    // The fit tolerance of a sphere that is not larger than it reaches past a
    // pole on every arc.
    let margin = margin.min(WIDEST_POLE_MARGIN);
    let mut spans = Vec::new();
    for (piece, [start, end]) in line.pieces_between_poles(interval, margin) {
        if !spans.is_empty() {
            ctx.charge_entities(1, "admit a spherical meridian piece")?;
        }
        spans.push(SphereLineSpan {
            geometry: PcurveGeometry::Line(piece),
            range: Some(if reversed { [end, start] } else { [start, end] }),
        });
    }
    if let [whole] = spans.as_mut_slice() {
        whole.range = None;
    }
    if reversed {
        spans.reverse();
    }
    Ok(spans)
}

#[cfg(test)]
pub(crate) fn derive_spherical_pcurves(
    ctx: &DecodeContext<'_>,
    arenas: BrepArenas<'_>,
    policy: &dyn EmittedProjectionHost,
    scope_role: XtScopeRole,
    key_prefix: &'static str,
) -> Result<SphericalPcurves, CodecError> {
    let lookup = BrepLookup::new(arenas);
    derive_spherical_pcurves_with_lookup(
        ctx,
        None,
        &lookup,
        arenas.coedges,
        policy,
        scope_role,
        key_prefix,
    )
}

pub(crate) fn derive_spherical_pcurves_with_lookup(
    ctx: &DecodeContext<'_>,
    solves: Option<&ReplaySolves>,
    lookup: &BrepLookup<'_>,
    coedges: &[IrCoedge],
    policy: &dyn EmittedProjectionHost,
    scope_role: XtScopeRole,
    key_prefix: &'static str,
) -> Result<SphericalPcurves, CodecError> {
    struct SphericalCandidate<'a> {
        bare: BareCoedge<'a>,
        sphere: &'a cadmpeg_ir::geometry::analytic::SphereSurface,
        circle: &'a cadmpeg_ir::geometry::analytic::CircleCurve,
    }
    let evaluate_candidate = |ctx: &DecodeContext<'_>, candidate: &SphericalCandidate<'_>| {
        let edge = candidate.bare.edge;
        let radius = candidate.sphere.radius().get().abs();
        let circle = SolvedCurveGeometry::Circle(*candidate.circle);
        let form = RevolvedForm::from(candidate.sphere);
        let Some(CurveImage { pcurve, departure }) = form.image(&circle, 0.0) else {
            return Ok(Vec::new());
        };
        let fit_tolerance = EPS_CIRCLE_RADIUS_MATCH + 64.0 * f64::EPSILON * radius;
        let about_axis = runs_along_parallel(&pcurve);
        let aligned = if about_axis {
            axes_align(departure.tilt)
        } else {
            departure.tilt < EPS_AXIS_ALIGNMENT
        };
        let fits = departure.of_circle(candidate.circle.radius().get()) <= fit_tolerance;
        if !(aligned && fits) {
            return Ok(Vec::new());
        }
        if about_axis {
            return Ok(vec![SphereLineSpan {
                geometry: pcurve,
                range: None,
            }]);
        }
        let angle = |vertex: Option<&VertexId>| {
            let point = lookup.vertex_points.get(vertex?)?.position().get();
            conic_angle_within(&circle, point, f64::INFINITY)
        };
        let vertex_angles = angle(edge.start()).zip(angle(edge.end()));
        let interval = meridian_interval(
            edge.param_range()
                .map(cadmpeg_ir::scalar::FiniteVector::get),
            vertex_angles.map(|(start, end)| [start, end]),
            edge.start().is_some() && edge.start() == edge.end(),
        );
        meridian_spans(
            ctx,
            &form,
            &circle,
            interval,
            fit_tolerance / radius,
            candidate.bare.coedge.sense == Sense::Reversed,
        )
    };
    let mut candidates = Vec::new();
    for bare in bare_coedges(lookup, coedges) {
        if let (
            Some(SolvedSurfaceGeometry::Sphere(sphere)),
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
        ) = (bare.surface.solved(), bare.curve)
        {
            candidates.push(SphericalCandidate {
                bare,
                sphere,
                circle,
            });
        }
    }
    let evaluated = if candidates.len() >= PARALLEL_SPHERICAL_MIN_CANDIDATES {
        ordered_on_workers(
            ctx,
            solves,
            MAX_DERIVED_PCURVE_WORKERS,
            &candidates,
            evaluate_candidate,
        )?
    } else {
        candidates
            .iter()
            .map(|candidate| evaluate_candidate(ctx, candidate))
            .collect::<Result<Vec<_>, _>>()?
    };
    let mut derived = Vec::new();
    for (candidate, pieces) in candidates.into_iter().zip(evaluated) {
        if pieces.is_empty() {
            continue;
        }
        let chained = pieces.len() > 1;
        for (piece, SphereLineSpan { geometry, range }) in pieces.into_iter().enumerate() {
            let key = candidate.bare.coedge.id.key();
            let key = if chained {
                format!("{key_prefix}{key}:{piece}")
            } else {
                format!("{key_prefix}{key}")
            };
            let metadata = PcurveMetadata::default();
            let pcurve = derived_pcurve(policy, scope_role, &key, geometry, metadata)?;
            derived.push((candidate.bare.index, pcurve, range));
        }
    }
    Ok(SphericalPcurves { derived })
}

#[derive(Debug)]
pub(crate) struct DerivedNurbsPcurve {
    pub(crate) coedge: usize,
    pub(crate) pcurve: Pcurve,
}

#[derive(Debug)]
pub(crate) struct DerivedPcurveUse {
    pub(crate) coedge: usize,
    pub(crate) uses: Vec<PcurveUse>,
}

pub(crate) fn stage_derived_pcurve_arenas(
    pcurves: &mut Vec<Pcurve>,
    annotations: &mut AnnotationBuilder,
    host: &mut dyn EdgeAdmission,
    coedge: usize,
    pcurve: Pcurve,
    parameter_range: Option<cadmpeg_ir::scalar::DirectedParameterRange>,
) -> Result<DerivedPcurveUse, CodecError> {
    annotations.exactness(&pcurve.id, Exactness::Derived);
    host.admit_entity()?;
    pcurves.push(pcurve.clone());
    Ok(DerivedPcurveUse {
        coedge,
        uses: vec![PcurveUse {
            parameter_range,
            ..PcurveUse::new(pcurve.id)
        }],
    })
}

#[must_use]
pub(crate) fn resolve_axis_candidates<T, const N: usize>(
    candidates: [InverseResolution<T>; N],
) -> InverseResolution<T> {
    let mut unique = None;
    for candidate in candidates {
        match candidate {
            InverseResolution::NoMatch => {}
            InverseResolution::Ambiguous => return InverseResolution::Ambiguous,
            InverseResolution::Unique(value) if unique.is_none() => unique = Some(value),
            InverseResolution::Unique(_) => return InverseResolution::Ambiguous,
        }
    }
    unique.map_or(InverseResolution::NoMatch, InverseResolution::Unique)
}

#[derive(Debug, Default)]
pub(crate) struct NurbsIsoparametricPcurves {
    pub(crate) derived: Vec<DerivedNurbsPcurve>,
    pub(crate) refusals: Vec<String>,
    pub(crate) off_surface_nurbs_pcurves: usize,
    pub(crate) ambiguous_pcurve_parameters: usize,
    pub(crate) approximations: Vec<ApproximationEvent>,
}

pub(crate) fn derive_nurbs_isoparametric_pcurves_with_lookup(
    ctx: &DecodeContext<'_>,
    solves: Option<&ReplaySolves>,
    lookup: &BrepLookup<'_>,
    coedges: &[IrCoedge],
    policy: &dyn EmittedProjectionHost,
    scope_role: XtScopeRole,
    key_prefixes: (&'static str, &'static str),
) -> Result<NurbsIsoparametricPcurves, CodecError> {
    struct NurbsCandidate<'a> {
        bare: BareCoedge<'a>,
        surface: &'a cadmpeg_ir::geometry::nurbs::NurbsSurface,
        carrier: &'a SolvedSurfaceGeometry,
        /// The curve of the edge, or the part of its chart that the edge runs over.
        curve: Cow<'a, CurveGeometry>,
        endpoints: Option<[cadmpeg_ir::math::Point3; 2]>,
        /// The largest fit tolerance of an admitted pcurve.
        bound: f64,
    }
    enum NurbsOutcome {
        Derived {
            geometry: PcurveGeometry,
            parameter_range: Option<[f64; 2]>,
            fit_tolerance: Option<f64>,
            cache: bool,
        },
        Refusal(cadmpeg_ir::geometry::nurbs::NurbsError),
        OffSurface,
        Ambiguous,
        Skip,
    }
    let (cache_key_prefix, isoparametric_key_prefix) = key_prefixes;
    let evaluate_candidate = |ctx: &DecodeContext<'_>, candidate: &NurbsCandidate<'_>| {
        let surface = candidate.surface;
        let _digest_scope = SurfaceDigestScope::for_surface(surface);
        let edge = candidate.bare.edge;
        let endpoints = candidate.endpoints;
        match candidate.curve.as_ref() {
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)) => {
                let Some(parameter_range) =
                    nurbs_edge_parameter_range(ctx, solves, edge, curve, endpoints)?
                else {
                    return Ok(NurbsOutcome::Skip);
                };
                let resolution = match ReplaySolves::edge_pcurve(
                    solves,
                    ctx,
                    surface,
                    curve,
                    parameter_range,
                    false,
                )? {
                    Ok(resolution) => resolution,
                    Err(error) => return Ok(NurbsOutcome::Refusal(error)),
                };
                match resolution {
                    nurbs::inverse::NurbsPcurveResolution::Exact(geometry) => {
                        Ok(NurbsOutcome::Derived {
                            geometry,
                            parameter_range: Some(parameter_range),
                            fit_tolerance: None,
                            cache: false,
                        })
                    }
                    nurbs::inverse::NurbsPcurveResolution::Cache {
                        geometry,
                        fit_tolerance,
                    } => {
                        let vertex_miss = match endpoints {
                            Some(vertices) => nurbs::inverse::pcurve_vertex_miss(
                                ctx,
                                surface,
                                &geometry,
                                parameter_range,
                                vertices,
                            )?,
                            None => None,
                        };
                        let fit_tolerance =
                            vertex_miss.map_or(fit_tolerance, |miss| fit_tolerance.max(miss));
                        if fit_tolerance > candidate.bound {
                            return Ok(NurbsOutcome::Skip);
                        }
                        Ok(NurbsOutcome::Derived {
                            geometry,
                            parameter_range: Some(parameter_range),
                            fit_tolerance: Some(fit_tolerance),
                            cache: true,
                        })
                    }
                    nurbs::inverse::NurbsPcurveResolution::OffSurface => {
                        Ok(NurbsOutcome::OffSurface)
                    }
                    nurbs::inverse::NurbsPcurveResolution::Ambiguous => Ok(NurbsOutcome::Ambiguous),
                    nurbs::inverse::NurbsPcurveResolution::NoMatch => Ok(NurbsOutcome::Skip),
                }
            }
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve)) => {
                let origin = line_curve.origin().get();
                let direction = *line_curve.direction().as_raw();
                let resolution = resolve_axis_candidates([
                    nurbs::inverse::ruled_surface_line_pcurve(
                        ctx,
                        surface,
                        cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis::U,
                        origin,
                        direction,
                    )?,
                    nurbs::inverse::ruled_surface_line_pcurve(
                        ctx,
                        surface,
                        cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis::V,
                        origin,
                        direction,
                    )?,
                ]);
                match resolution {
                    InverseResolution::Unique(geometry) => {
                        if let Some(vertices) = endpoints {
                            if !nurbs::inverse::line_pcurve_reproduces_vertices(
                                ctx, surface, &geometry, origin, direction, vertices,
                            )? {
                                return Ok(NurbsOutcome::Skip);
                            }
                        }
                        Ok(NurbsOutcome::Derived {
                            geometry,
                            parameter_range: None,
                            fit_tolerance: None,
                            cache: false,
                        })
                    }
                    InverseResolution::Ambiguous => Ok(NurbsOutcome::Ambiguous),
                    InverseResolution::NoMatch => Ok(NurbsOutcome::Skip),
                }
            }
            chart @ CurveGeometry::Procedural { .. } => {
                let (Some(range), Some(vertices)) = (edge.param_range(), endpoints) else {
                    return Ok(NurbsOutcome::Skip);
                };
                let range = range.get();
                let Some((geometry, departure)) = site::derive_refined_chart_pcurve(
                    ctx,
                    solves,
                    candidate.carrier,
                    chart,
                    range,
                    vertices,
                )?
                else {
                    return Ok(NurbsOutcome::Skip);
                };
                let miss =
                    nurbs::inverse::pcurve_vertex_miss(ctx, surface, &geometry, range, vertices)?;
                let fit_tolerance = miss.map_or(f64::INFINITY, |miss| miss.max(departure));
                if fit_tolerance > candidate.bound {
                    return Ok(NurbsOutcome::Skip);
                }
                Ok(NurbsOutcome::Derived {
                    geometry,
                    parameter_range: Some(range),
                    fit_tolerance: Some(fit_tolerance),
                    cache: true,
                })
            }
            _ => Ok(NurbsOutcome::Skip),
        }
    };
    let mut candidates = Vec::new();
    for bare in bare_coedges(lookup, coedges) {
        let SurfaceGeometry::Solved(carrier @ SolvedSurfaceGeometry::Nurbs(surface)) = bare.surface
        else {
            continue;
        };
        let position = |vertex: &VertexId| {
            let point = lookup.vertex_points.get(vertex)?;
            Some(point.position().get())
        };
        let endpoints = bare
            .edge
            .ends
            .as_ref()
            .and_then(|ends| Some([position(&ends.start)?, position(&ends.end)?]));
        let (curve, bound) = match bare.curve {
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_) | SolvedCurveGeometry::Line(_)) => {
                (Cow::Borrowed(bare.curve), f64::INFINITY)
            }
            // The edge runs over a part of an intersection chart. A pcurve that
            // leaves the edge by more than its tolerance is not its image.
            CurveGeometry::Procedural {
                cache: Some(SolvedCurveGeometry::Nurbs(chart)),
                ..
            } => {
                let bound = bare.edge.tolerance.map_or(
                    LINEAR_RESOLUTION_MM,
                    cadmpeg_ir::scalar::PositiveLength::get,
                );
                let (Some(range), Some(ends)) = (bare.edge.param_range(), endpoints) else {
                    continue;
                };
                if chart.degree() == 1 {
                    let Some(part) = chart_between(chart, range.get(), ends, bound) else {
                        continue;
                    };
                    let part = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(part));
                    (Cow::Owned(part), bound)
                } else {
                    (Cow::Borrowed(bare.curve), bound)
                }
            }
            _ => continue,
        };
        candidates.push(NurbsCandidate {
            bare,
            surface,
            carrier,
            curve,
            endpoints,
            bound,
        });
    }
    let outcomes = if candidates.len() >= PARALLEL_NURBS_MIN_CANDIDATES {
        ordered_on_workers(
            ctx,
            solves,
            MAX_DERIVED_PCURVE_WORKERS,
            &candidates,
            evaluate_candidate,
        )?
    } else {
        candidates
            .iter()
            .map(|candidate| evaluate_candidate(ctx, candidate))
            .collect::<Result<Vec<_>, _>>()?
    };
    let mut lane_refusals = LaneRefusals::new();
    let mut derived = Vec::new();
    let mut off_surface_nurbs_pcurves = 0_usize;
    let mut ambiguous_pcurve_parameters = 0_usize;
    let mut approximations = Vec::new();
    for (candidate, outcome) in candidates.into_iter().zip(outcomes) {
        let (geometry, parameter_range, fit_tolerance, cache) = match outcome {
            NurbsOutcome::Derived {
                geometry,
                parameter_range,
                fit_tolerance,
                cache,
            } => (geometry, parameter_range, fit_tolerance, cache),
            NurbsOutcome::Refusal(error) => {
                lane_refusals.note(
                    format_args!(
                        "isoparametric pcurve for edge {}",
                        candidate.bare.edge.id.as_str()
                    ),
                    &error,
                );
                continue;
            }
            NurbsOutcome::OffSurface => {
                off_surface_nurbs_pcurves += 1;
                continue;
            }
            NurbsOutcome::Ambiguous => {
                ambiguous_pcurve_parameters += 1;
                continue;
            }
            NurbsOutcome::Skip => continue,
        };
        let key = candidate.bare.coedge.id.key();
        let prefix = if cache {
            cache_key_prefix
        } else {
            isoparametric_key_prefix
        };
        let key = format!("{prefix}{key}");
        let parameter_range = match parameter_range.map(cadmpeg_ir::scalar::FiniteVector::new) {
            Some(None) => continue,
            Some(Some(range)) => Some(range),
            None => None,
        };
        if cache {
            if let Some(distance) = fit_tolerance {
                approximations.push(ApproximationEvent::InverseBoundary(distance));
            }
        }
        let Ok(fit_tolerance) = fit_tolerance
            .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new)
            .transpose()
        else {
            continue;
        };
        let metadata = PcurveMetadata::general(None, parameter_range, fit_tolerance);
        derived.push(DerivedNurbsPcurve {
            coedge: candidate.bare.index,
            pcurve: derived_pcurve(policy, scope_role, &key, geometry, metadata)?,
        });
    }
    Ok(NurbsIsoparametricPcurves {
        derived,
        refusals: lane_refusals.take_records(),
        off_surface_nurbs_pcurves,
        ambiguous_pcurve_parameters,
        approximations,
    })
}

pub(crate) mod nurbs;
mod sampled_minima;
pub mod seams;
mod section_order;
pub mod site;

#[cfg(test)]
mod tests;
