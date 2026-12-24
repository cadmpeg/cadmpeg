// SPDX-License-Identifier: Apache-2.0
//! The generic B-rep projection chain.
//!
//! The module starts with the pure helpers the host chain read before it built
//! its B-rep: the shell-component split, the typed ownership hierarchy
//! projection, the sheet-dummy edge recovery, and the sequence sorts. Later
//! sub-stages grow the chain here; the host keeps its policy, context, and
//! accounting.

use std::collections::HashMap;
type FastMap<K, V> = std::collections::HashMap<K, V, cadmpeg_ir::index::FastBuildHasher>;

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::{AnnotationBuilder, Annotations, StreamHandle};
use cadmpeg_ir::geometry::pcurve::Pcurve;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    CoedgeId, CurveId, EdgeId, FaceId, Identity, IdentityKey, IdentityKeyTail, LoopId, PcurveId,
    PointId, SurfaceId, VertexId,
};
use cadmpeg_ir::topology::{
    Body, Coedge as IrCoedge, Edge, Face, FaceLoops, Loop, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::topology::{Loop as IrLoop, LoopBoundary as IrLoopBoundary, PcurveUse};
use cadmpeg_ir::unknown::UnknownRecord;
use cadmpeg_ir::Exactness;

use crate::xt::emitted::carrier::LINEAR_RESOLUTION_MM;
use crate::xt::emitted::evaluate;
use crate::xt::emitted::lane_refusal::LaneRefusals;
use crate::xt::emitted::replay_solves::ReplaySolves;
use crate::xt::identity::{XtIdentityKind, XtScopeRole};
use crate::xt::policy::{EmittedProjectionHost, IdentityCandidate, XtKeySources, XtProjectionSite};
use cadmpeg_ir::eval::nurbs_curve_parameter_domain;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::units::FinitePoint3;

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
}

/// Mint one identity at `site` from the candidate record the projection staged.
///
/// The policy states the scope, the kind text, and which candidate value is the
/// key. A site-local identity appends the policy's tail through
/// [`EmittedProjectionHost::identity_tail`].
///
/// # Errors
///
/// Returns [`CodecError::Malformed`] when the scope or the key does not admit,
/// or when the policy selects a key source the candidate record does not
/// supply.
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

/// Poles a NURBS cache samples per span when it inverts an edge end.
pub(crate) const NURBS_CACHE_SAMPLES_PER_SPAN: usize = 8;

/// An angular range moved by whole turns so it starts within `[0, τ)`, the
/// canonical phase of a circle or ellipse. A trim may store an arc on any
/// equivalent branch, such as one ending at the seam from below as
/// `[-1.47, 0]`; whole turns name the same points.
pub(crate) fn periodic_phase([start, end]: [f64; 2]) -> [f64; 2] {
    let tau = std::f64::consts::TAU;
    let mut phase = start.rem_euclid(tau);
    // `rem_euclid` can round a value just below zero up to exactly `τ`.
    if phase >= tau {
        phase = 0.0;
    }
    let shift = phase - start;
    [phase, end + shift]
}

/// The looser of two acceptance tolerances.
///
/// Two independently derived bounds gate the same acceptance, and the
/// acceptance holds when either of them does, so the looser bound is the gate.
/// This is not a floor under a value: both arguments are tolerances.
pub(crate) fn looser_tolerance(left: f64, right: f64) -> f64 {
    if left >= right {
        left
    } else {
        right
    }
}

/// The parameter and value of a unimodal objective's minimum inside
/// `[left, right]`.
pub(crate) fn golden_section_minimum<F>(
    mut left: f64,
    mut right: f64,
    objective: &mut F,
) -> Result<Option<(f64, f64)>, cadmpeg_core::CodecError>
where
    F: FnMut(f64) -> Result<Option<f64>, cadmpeg_core::CodecError>,
{
    let ratio = (5.0_f64.sqrt() - 1.0) / 2.0;
    let Some(a) = cadmpeg_ir::math::interpolate(left, right, 1.0 - ratio) else {
        return Ok(None);
    };
    let Some(b) = cadmpeg_ir::math::interpolate(left, right, ratio) else {
        return Ok(None);
    };
    let mut a = a.get();
    let mut b = b.get();
    let Some(mut da) = objective(a)? else {
        return Ok(None);
    };
    let Some(mut db) = objective(b)? else {
        return Ok(None);
    };
    for _ in 0..80 {
        if da <= db {
            right = b;
            b = a;
            db = da;
            let Some(next) = cadmpeg_ir::math::interpolate(left, right, 1.0 - ratio) else {
                return Ok(None);
            };
            a = next.get();
            let Some(next) = objective(a)? else {
                return Ok(None);
            };
            da = next;
        } else {
            left = a;
            a = b;
            da = db;
            let Some(next) = cadmpeg_ir::math::interpolate(left, right, ratio) else {
                return Ok(None);
            };
            b = next.get();
            let Some(next) = objective(b)? else {
                return Ok(None);
            };
            db = next;
        }
    }
    let Some(parameter) = cadmpeg_ir::math::interpolate(left, right, 0.5) else {
        return Ok(None);
    };
    let parameter = parameter.get();
    Ok(objective(parameter)?.map(|distance| (parameter, distance)))
}

/// The angle of `point` on a circle or ellipse carrier in `[0, 2π)`, when
/// `point` lies within `allowance` of the carrier.
pub(crate) fn carrier_angle(
    geometry: &CurveGeometry,
    point: cadmpeg_ir::math::Point3,
    allowance: f64,
) -> Option<f64> {
    let (center, frame, major, minor) = match geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) => (
            circle.center().get(),
            circle.frame(),
            circle.radius().get(),
            circle.radius().get(),
        ),
        CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)) => (
            ellipse.center().get(),
            ellipse.frame(),
            ellipse.major_radius().get(),
            ellipse.minor_radius().get(),
        ),
        _ => return None,
    };
    let reference = *frame.reference().as_raw();
    let binormal = *frame.binormal().as_raw();
    let offset = point.vector_from(center);
    let x = offset.dot(reference) / major;
    let y = offset.dot(binormal) / minor;
    let radius = x.hypot(y);
    if radius.is_nan() || radius <= 0.0 {
        return None;
    }
    let nearest = center
        .translated(reference, major * x / radius)
        .translated(binormal, minor * y / radius);
    (point.distance(nearest) <= allowance).then(|| periodic_phase([y.atan2(x); 2])[0])
}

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
    let tau = std::f64::consts::TAU;
    let (start_angle, end_angle) = (
        carrier_angle(geometry, start, allowances[0])?,
        carrier_angle(geometry, end, allowances[1])?,
    );
    if closed {
        return Some(([start_angle, start_angle + tau], marker_reversed));
    }
    if start.distance(end) <= LINEAR_RESOLUTION_MM {
        return None;
    }
    Some(if marker_reversed {
        (
            [
                end_angle,
                end_angle + (start_angle - end_angle).rem_euclid(tau),
            ],
            true,
        )
    } else {
        (
            [
                start_angle,
                start_angle + (end_angle - start_angle).rem_euclid(tau),
            ],
            false,
        )
    })
}

/// The range of an edge on a polynomial NURBS carrier from the nearest curve
/// parameter of each vertex within `allowance`, whether it reverses, and the
/// larger vertex distance from the carrier. Each vertex has one run of spans
/// within the allowance.
///
/// # Errors
///
/// Returns [`cadmpeg_core::CodecError`] when a bounded curve evaluation refuses
/// to continue.
#[cfg(test)]
pub(crate) fn nurbs_vertex_range(
    ctx: &DecodeContext<'_>,
    geometry: &CurveGeometry,
    endpoints: [cadmpeg_ir::math::Point3; 2],
    allowance: f64,
) -> Result<Option<([f64; 2], bool, f64)>, cadmpeg_core::CodecError> {
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) = geometry else {
        return Ok(None);
    };
    nurbs_vertex_range_ref(ctx, nurbs, endpoints, allowance)
}

/// Locate the unique parameter span between `endpoints` on `nurbs` without
/// cloning the curve carrier, returning `None` if an endpoint fails to resolve
/// within `allowance`.
///
/// # Errors
///
/// Returns [`cadmpeg_core::CodecError`] when a bounded curve evaluation refuses
/// to continue.
pub(crate) fn nurbs_vertex_range_ref(
    ctx: &DecodeContext<'_>,
    nurbs: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    endpoints: [cadmpeg_ir::math::Point3; 2],
    allowance: f64,
) -> Result<Option<([f64; 2], bool, f64)>, cadmpeg_core::CodecError> {
    let cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial { points } = nurbs.pole_rows() else {
        return Ok(None);
    };
    let closed = matches!(
        (points.first(), points.last()),
        (Some(first), Some(last)) if first.get() == last.get()
    );
    let Some(domain) = nurbs_curve_parameter_domain(nurbs) else {
        return Ok(None);
    };
    let [low, high] = domain.endpoints();
    let mut breaks: Vec<f64> = nurbs.knots().as_slice().to_vec();
    breaks.retain(|knot| (low..=high).contains(knot));
    breaks.dedup();
    let Some(samples) = f64_from_index(NURBS_CACHE_SAMPLES_PER_SPAN) else {
        return Ok(None);
    };
    let mut parameters = [0.0; 2];
    let mut gap: f64 = 0.0;
    for (slot, target) in endpoints.into_iter().enumerate() {
        let mut distance = |parameter: f64| {
            evaluate::nurbs_curve_point(ctx, nurbs, parameter)
                .map(|point| point.map(|point| point.get().distance(target)))
        };
        // The closest approach of each span, in span order.
        let mut spans = Vec::with_capacity(breaks.len());
        for pair in breaks.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let step = (b - a) / samples;
            let mut nearest = (f64::INFINITY, a);
            for index in 0..=NURBS_CACHE_SAMPLES_PER_SPAN {
                let Some(position) = f64_from_index(index) else {
                    return Ok(None);
                };
                let parameter = a + step * position;
                if let Some(sampled) = distance(parameter)? {
                    if sampled < nearest.0 {
                        nearest = (sampled, parameter);
                    }
                }
            }
            let bracket = [(nearest.1 - step).max(a), (nearest.1 + step).min(b)];
            spans.push(
                golden_section_minimum(bracket[0], bracket[1], &mut distance)?
                    .filter(|&(_, refined)| refined <= nearest.0)
                    .map_or((nearest.1, nearest.0), |found| found),
            );
        }
        let within = spans
            .iter()
            .map(|&(_, span_gap)| span_gap <= allowance)
            .collect::<Vec<_>>();
        let starts = (0..within.len())
            .filter(|&index| within[index] && (index == 0 || !within[index - 1]))
            .count();
        let wraps = closed && within.len() > 1 && within[0] && within[within.len() - 1];
        let runs = if wraps && starts > 1 {
            starts - 1
        } else {
            starts
        };
        if runs != 1 {
            return Ok(None);
        }
        let Some((nearest, &(parameter, span_gap))) = spans
            .iter()
            .enumerate()
            .filter(|(_, &(_, span_gap))| span_gap <= allowance)
            .min_by(|left, right| left.1 .1.total_cmp(&right.1 .1))
        else {
            return Ok(None);
        };
        // At the seam of a closed chart the vertex has two parameters.
        if wraps && starts > 1 && (nearest == 0 || nearest + 1 == spans.len()) {
            return Ok(None);
        }
        parameters[slot] = parameter;
        gap = gap.max(span_gap);
    }
    let [start, end] = parameters;
    Ok(match start.partial_cmp(&end) {
        Some(std::cmp::Ordering::Less) => Some(([start, end], false, gap)),
        Some(std::cmp::Ordering::Greater) => Some(([end, start], true, gap)),
        _ => None,
    })
}

/// The outcome of inverting a model-space point to a curve parameter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum InverseResolution<T> {
    /// No parameter lies within tolerance.
    NoMatch,
    /// Exactly one parameter lies within tolerance.
    Unique(T),
    /// More than one parameter lies within tolerance.
    Ambiguous,
}

/// Samples one knot span takes when a curve inverts a model point.
pub(crate) const INVERSE_SAMPLE_COUNT: usize = 32;

/// Parameter distance under which two inverted candidates name one point.
pub(crate) const INVERSE_PARAMETER_TOLERANCE: f64 = 1.0e-10;

/// Absolute inverse distance admitted for a point set with no coordinate
/// scale, millimetres.
pub(crate) const INVERSE_ABSOLUTE_TOLERANCE_MM: f64 = 1.0e-6;

/// Inverse distance admitted relative to the point set's coordinate scale.
pub(crate) const INVERSE_RELATIVE_TOLERANCE: f64 = 8.0 * f64::EPSILON;

/// Find one representative for every sampled local minimum of an objective on
/// each nonzero knot span. Endpoints are always retained, so a candidate at a
/// knot is not lost when adjacent spans share it.
pub(crate) fn sampled_parameter_minima<F>(
    knots: &[f64],
    domain: [f64; 2],
    objective: F,
) -> Result<Option<Vec<(f64, f64)>>, cadmpeg_core::CodecError>
where
    F: FnMut(f64) -> Result<Option<f64>, cadmpeg_core::CodecError>,
{
    sampled_minima::sampled_parameter_minima_in(knots, domain, objective, |_| true)
}

/// The unique parameter among `candidates` within `tolerance` of the
/// target, refusing an ambiguous set.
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

/// The parameter a NURBS curve passes nearest `target`, within the
/// coordinate-scaled inverse tolerance.
pub(crate) fn nurbs_parameter_at_point(
    ctx: &DecodeContext<'_>,
    nurbs: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    target: cadmpeg_ir::math::Point3,
) -> Result<InverseResolution<f64>, cadmpeg_core::CodecError> {
    let key = || {
        let mut key = super::replay_solves::CompactInputKey::default();
        key.add([target.x.to_bits(), target.y.to_bits(), target.z.to_bits()].into_iter())?;
        key.nurbs_curve(nurbs)?;
        Some(key)
    };
    super::inverse_cache::curve(key, || {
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
    let squared_distance = |parameter: f64| {
        let Some(point) = evaluate::nurbs_curve_point(ctx, nurbs, parameter)? else {
            return Ok(None);
        };
        Ok(Some(
            (point.x - target.x).powi(2)
                + (point.y - target.y).powi(2)
                + (point.z - target.z).powi(2),
        ))
    };
    let Some(domain) = nurbs_curve_parameter_domain(nurbs)
        .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
    else {
        return Ok(InverseResolution::NoMatch);
    };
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
    let keep_span = |span: usize| {
        !prune
            || !super::pole_hull::curve_span_box(nurbs, span)
                .is_some_and(|hull| hull.excludes(target, tolerance))
    };
    let Some(candidates) = sampled_minima::sampled_parameter_minima_in(
        nurbs.knots(),
        domain,
        squared_distance,
        keep_span,
    )?
    else {
        return Ok(InverseResolution::NoMatch);
    };
    Ok(unique_inverse_parameter(candidates, tolerance, domain))
}

/// The parameter range of a NURBS edge, from its stored range or from its
/// endpoint projections, inside the curve domain.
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

/// The largest absolute coordinate the point set states, or `None` when it
/// states none.
///
/// This is the model's own coordinate scale, not a bound on it: a
/// sub-millimetre model states a sub-millimetre scale, and an empty point set
/// states no scale at all.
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

/// The inverse distance admitted for `points`: the absolute bound against the
/// coordinate-scaled relative one.
pub(crate) fn inverse_coordinate_tolerance(
    points: impl IntoIterator<Item = cadmpeg_ir::math::Point3>,
) -> f64 {
    // The absolute inverse-projection tolerance against the coordinate-scaled
    // relative one. A point set that states no coordinate scale states only the
    // absolute bound.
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

/// The B-rep arenas that one derived pass reads.
#[derive(Clone, Copy)]
pub struct BrepArenas<'a> {
    /// The emitted faces.
    pub(crate) faces: &'a [Face],
    /// The emitted surfaces.
    pub(crate) surfaces: &'a [Surface],
    /// The emitted loops.
    pub(crate) loops: &'a [IrLoop],
    /// The emitted coedges.
    pub(crate) coedges: &'a [IrCoedge],
    /// The emitted edges.
    pub(crate) edges: &'a [Edge],
    /// The emitted curves.
    pub(crate) curves: &'a [Curve],
    /// The emitted points.
    pub(crate) points: &'a [Point],
    /// The emitted vertices.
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

/// Shared lookup tables built once across all derived boundary-pcurve passes.
pub(crate) struct BrepLookup<'a> {
    loop_faces: FastMap<&'a LoopId, &'a FaceId>,
    faces: FastMap<&'a FaceId, &'a Face>,
    surfaces: FastMap<&'a SurfaceId, &'a Surface>,
    edges: FastMap<&'a EdgeId, &'a Edge>,
    curves: FastMap<&'a CurveId, &'a Curve>,
    points: FastMap<&'a PointId, &'a Point>,
    vertices: FastMap<&'a VertexId, &'a Vertex>,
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
        let loop_faces = loops
            .iter()
            .map(|lp| (&lp.id, &lp.face))
            .collect::<FastMap<_, _>>();
        let faces = faces
            .iter()
            .map(|face| (&face.id, face))
            .collect::<FastMap<_, _>>();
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
        let vertices = vertices
            .iter()
            .map(|vertex| (&vertex.id, vertex))
            .collect::<FastMap<_, _>>();
        let vertex_points = vertices
            .values()
            .filter_map(|vertex| points.get(&vertex.point).map(|point| (&vertex.id, *point)))
            .collect::<FastMap<_, _>>();
        Self {
            loop_faces,
            faces,
            surfaces,
            edges,
            curves,
            points,
            vertices,
            vertex_points,
        }
    }
}

/// Maximum worker threads for derived boundary-pcurve passes.
// resource-cap: MAX_DERIVED_PCURVE_WORKERS = N
const MAX_DERIVED_PCURVE_WORKERS: usize = 12;

/// Minimum candidate count before [`derive_cylindrical_pcurves_with_lookup`]
/// fans out across workers.
const PARALLEL_CYLINDRICAL_MIN_CANDIDATES: usize = 32;

/// Minimum candidate count before [`derive_spherical_pcurves_with_lookup`]
/// fans out across workers.
const PARALLEL_SPHERICAL_MIN_CANDIDATES: usize = 16;

/// Minimum candidate count before
/// [`derive_nurbs_isoparametric_pcurves_with_lookup`] fans out across workers.
const PARALLEL_NURBS_MIN_CANDIDATES: usize = 4;

fn ordered_derive<I: Sync, T: Send>(
    ctx: &DecodeContext<'_>,
    solves: Option<&ReplaySolves>,
    inputs: &[I],
    evaluate: impl Fn(&DecodeContext<'_>, &I) -> Result<T, CodecError> + Sync,
) -> Result<Vec<T>, CodecError> {
    ordered_on_workers(ctx, solves, MAX_DERIVED_PCURVE_WORKERS, inputs, evaluate)
}

/// The results of `evaluate` over `inputs` in input order, on at most
/// `max_workers` threads. Commits the longest accepted prefix of the forked
/// evaluations, then repeats the first refused one and its suffix in serial
/// order.
fn ordered_on_workers<I: Sync, T: Send>(
    ctx: &DecodeContext<'_>,
    solves: Option<&ReplaySolves>,
    max_workers: usize,
    inputs: &[I],
    evaluate: impl Fn(&DecodeContext<'_>, &I) -> Result<T, CodecError> + Sync,
) -> Result<Vec<T>, CodecError> {
    let workers = cadmpeg_core::parallelism()
        .min(max_workers)
        .min(inputs.len());
    let mut results = Vec::new();
    if workers > 1 {
        let permit = solves.map(|shared| shared.blend_workers(workers));
        let workers = permit.as_ref().map_or(workers, |lease| lease.count);
        if workers > 1 {
            let shared = crate::xt::carrier::geometry_work::projections::Projections::current();
            results = ctx.fork_prefix(workers, inputs, |ctx, input| {
                crate::xt::carrier::geometry_work::projections::Projections::scoped(
                    shared.as_ref(),
                    || evaluate(ctx, input),
                )
                .ok()
            });
        }
    }
    for input in inputs.iter().skip(results.len()) {
        results.push(evaluate(ctx, input)?);
    }
    Ok(results)
}

/// Tolerance in radians for a circle or ellipse edge range that spans a full
/// turn.
const PERIODIC_FULL_TURN_TOLERANCE: f64 = 1.0e-9;

/// The full-turn edge ranges one phasing pass moves.
#[derive(Debug, Default)]
pub(crate) struct FullTurnRanges {
    /// The edges whose carrier range the phase moves, with the new carrier.
    pub(crate) moved: Vec<(cadmpeg_ir::ids::EdgeId, cadmpeg_ir::topology::EdgeCarrier)>,
    /// The edges whose `carrier.param_range` the move derives.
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
    let tau = std::f64::consts::TAU;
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
        let stated = edge.param_range().map(cadmpeg_ir::units::FiniteVector::get);
        if stated.is_some_and(|[start, end]| {
            ((end - start).abs() - tau).abs() > PERIODIC_FULL_TURN_TOLERANCE
        }) {
            continue;
        }
        let Some(curve_id) = edge.curve() else {
            continue;
        };
        let (Some(geometry), Some(&(point, bound))) = (
            curves.get(curve_id),
            edge.start().and_then(|vertex| vertex_points.get(vertex)),
        ) else {
            continue;
        };
        let Some(phase) = points
            .get(point)
            .and_then(|point| carrier_angle(geometry, *point, bound))
        else {
            continue;
        };
        if stated.is_some_and(|[start, end]| {
            (phase - start.min(end)).abs() <= PERIODIC_FULL_TURN_TOLERANCE
        }) {
            continue;
        }
        if let Ok(carrier) = cadmpeg_ir::topology::EdgeCarrier::new(
            Some(curve_id.clone()),
            Some([phase, phase + tau]),
        ) {
            ranges.moved.push((edge.id.clone(), carrier));
            ranges.derived.push(edge.id.clone());
        }
    }
    ranges
}

/// Alignment within which two unit axes count as parallel.
pub(crate) const EPS_AXIS_ALIGNMENT: f64 = 1.0e-9;

/// Nonzero lower bound for a projected direction's length.
pub(crate) const EPS_NORMAL_NONZERO: f64 = 1.0e-12;
/// Distance from a plane within which a curve lies on it.
pub(crate) const EPS_PLANAR_DISTANCE: f64 = 1.0e-6;
/// Residual within which a direction counts as lying in a plane.
pub(crate) const EPS_GEOMETRY_RESIDUAL: f64 = 1.0e-9;

/// The planar pcurves one derived pass attaches to coedges.
#[derive(Debug, Default)]
pub(crate) struct PlanarPcurves {
    /// The derived pcurve of each coedge, with the coedge's arena ordinal.
    pub(crate) derived: Vec<(usize, Pcurve)>,
}

/// Derive the planar pcurve of each coedge whose face lies on a plane.
///
/// A line, circle, or ellipse that lies in the plane projects into the plane's
/// own `uv` parameters; a curve off the plane or misaligned with it is left
/// without a derived pcurve.
///
/// # Errors
///
/// Returns [`CodecError::Malformed`] when a minted pcurve identity does not
/// admit.
pub(crate) fn derive_planar_pcurves_with_lookup(
    lookup: &BrepLookup<'_>,
    coedges: &[IrCoedge],
    policy: &dyn EmittedProjectionHost,
    scope_role: XtScopeRole,
) -> Result<PlanarPcurves, CodecError> {
    let BrepLookup {
        loop_faces,
        faces,
        surfaces,
        edges,
        curves,
        ..
    } = lookup;
    let mut derived = Vec::new();
    for (index, coedge) in coedges.iter().enumerate() {
        let Some(face_id) = loop_faces.get(&coedge.owner_loop) else {
            continue;
        };
        let Some(face) = faces.get(face_id) else {
            continue;
        };
        let Some(surface) = surfaces.get(&face.surface) else {
            continue;
        };
        if !matches!(
            surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
        ) {
            continue;
        }
        let Some(SolvedSurfaceGeometry::Plane(plane_surface)) = surface.geometry.solved() else {
            continue;
        };
        let origin = plane_surface.origin().get();
        let normal = *plane_surface.frame().axis().as_raw();
        let u_reference = *plane_surface.frame().reference().as_raw();
        let v_reference = cadmpeg_ir::math::Vector3::new(
            normal.y * u_reference.z - normal.z * u_reference.y,
            normal.z * u_reference.x - normal.x * u_reference.z,
            normal.x * u_reference.y - normal.y * u_reference.x,
        );
        let Some(edge) = edges.get(&coedge.edge) else {
            continue;
        };
        let Some(curve) = edge.curve().and_then(|id| curves.get(id).copied()) else {
            continue;
        };
        let uv = |point: cadmpeg_ir::math::Point3| {
            let d = [point.x - origin.x, point.y - origin.y, point.z - origin.z];
            cadmpeg_ir::math::Point2::new(
                d[0] * u_reference.x + d[1] * u_reference.y + d[2] * u_reference.z,
                d[0] * v_reference.x + d[1] * v_reference.y + d[2] * v_reference.z,
            )
        };
        let project_direction = |direction: cadmpeg_ir::math::Vector3| {
            let projected = cadmpeg_ir::math::Point2::new(
                direction.x * u_reference.x
                    + direction.y * u_reference.y
                    + direction.z * u_reference.z,
                direction.x * v_reference.x
                    + direction.y * v_reference.y
                    + direction.z * v_reference.z,
            );
            let norm = (projected.u * projected.u + projected.v * projected.v).sqrt();
            (norm > EPS_NORMAL_NONZERO)
                .then(|| cadmpeg_ir::math::Point2::new(projected.u / norm, projected.v / norm))
        };
        let plane_distance = |point: cadmpeg_ir::math::Point3| {
            (point.x - origin.x) * normal.x
                + (point.y - origin.y) * normal.y
                + (point.z - origin.z) * normal.z
        };
        let geometry = match &curve.geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve)) => {
                let curve_origin = line_curve.origin().get();
                let direction = *line_curve.direction().as_raw();
                if plane_distance(curve_origin).abs() > EPS_PLANAR_DISTANCE
                    || (direction.x * normal.x + direction.y * normal.y + direction.z * normal.z)
                        .abs()
                        > EPS_GEOMETRY_RESIDUAL
                {
                    continue;
                }
                let Some(direction) = project_direction(direction) else {
                    continue;
                };
                PcurveGeometry::Line(
                    match cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                        uv(curve_origin),
                        direction,
                    ) {
                        Ok(payload) => payload,
                        Err(_) => continue,
                    },
                )
            }
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) => {
                let center = circle_curve.center().get();
                let axis = circle_curve.frame().axis().as_raw();
                let ref_direction = circle_curve.frame().reference().as_raw();
                let radius = circle_curve.radius().get();
                let axis_dot = axis.x * normal.x + axis.y * normal.y + axis.z * normal.z;
                if axis_dot.abs() < 1.0 - EPS_AXIS_ALIGNMENT
                    || plane_distance(center).abs() > EPS_PLANAR_DISTANCE
                {
                    continue;
                }
                let Some(ref_direction) = project_direction(*ref_direction) else {
                    continue;
                };
                PcurveGeometry::Circle(
                    match cadmpeg_ir::geometry::pcurve::CirclePcurve::try_new(
                        uv(center),
                        ref_direction,
                        if axis_dot < 0.0 {
                            cadmpeg_ir::math::Point2::new(ref_direction.v, -ref_direction.u)
                        } else {
                            cadmpeg_ir::math::Point2::new(-ref_direction.v, ref_direction.u)
                        },
                        radius,
                    ) {
                        Ok(payload) => payload,
                        Err(_) => continue,
                    },
                )
            }
            CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse_curve)) => {
                let center = ellipse_curve.center().get();
                let axis = ellipse_curve.frame().axis().as_raw();
                let major_direction = ellipse_curve.frame().reference().as_raw();
                let major_radius = ellipse_curve.major_radius().get();
                let minor_radius = ellipse_curve.minor_radius().get();
                let axis_dot = axis.x * normal.x + axis.y * normal.y + axis.z * normal.z;
                if axis_dot.abs() < 1.0 - EPS_AXIS_ALIGNMENT
                    || plane_distance(center).abs() > EPS_PLANAR_DISTANCE
                {
                    continue;
                }
                let Some(major_direction) = project_direction(*major_direction) else {
                    continue;
                };
                PcurveGeometry::Ellipse(match cadmpeg_ir::geometry::pcurve::EllipsePcurve::try_new(
                    uv(center),
                    major_direction,
                    if axis_dot < 0.0 {
                        cadmpeg_ir::math::Point2::new(major_direction.v, -major_direction.u)
                    } else {
                        cadmpeg_ir::math::Point2::new(-major_direction.v, major_direction.u)
                    },
                    major_radius,
                    minor_radius,
                ) {
                    Ok(payload) => payload,
                    Err(_) => continue,
                })
            }
            _ => continue,
        };
        let key = coedge.id.key();
        let id: PcurveId = mint(
            policy,
            scope_role,
            XtIdentityKind::Pcurve,
            XtProjectionSite::Pcurve,
            &IdentityCandidate {
                composite: Some(key.as_str()),
                ..IdentityCandidate::default()
            },
        )?;
        derived.push((
            index,
            Pcurve {
                id,
                geometry,
                metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::default(),
            },
        ));
    }
    Ok(PlanarPcurves { derived })
}

/// Circle radius match within which a cylindrical pcurve admits.
pub(crate) const EPS_CIRCLE_RADIUS_MATCH: f64 = 1.0e-6;
/// Absolute radius tolerance for a cylindrical or spherical pcurve.
pub(crate) const EPS_RADIUS_ABSOLUTE: f64 = 1.0e-6;
/// Relative radius tolerance for a cylindrical or spherical pcurve.
pub(crate) const EPS_RADIUS_RELATIVE: f64 = 1.0e-9;

/// The cylindrical pcurves one derived pass attaches to coedges.
#[derive(Debug, Default)]
pub(crate) struct CylindricalPcurves {
    /// The derived pcurve of each coedge, with the coedge's arena ordinal.
    pub(crate) derived: Vec<(usize, Pcurve)>,
    /// The refusal records the pass met, in edge order.
    pub(crate) refusals: Vec<String>,
    /// Coedges whose NURBS parameter inverse was ambiguous.
    pub(crate) ambiguous_pcurve_parameters: usize,
    /// The approximate pcurves the pass derived.
    pub(crate) approximations: Vec<ApproximationEvent>,
}

/// Derive the cylindrical pcurve of each coedge whose face lies on a cylinder.
///
/// A circle or ellipse coaxial with the cylinder, a line parallel to its axis,
/// or a B-spline of constant radius projects into the cylinder's own `uv`
/// parameters.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal and returns
/// [`CodecError::Malformed`] when a minted pcurve identity does not admit.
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
        &lookup,
        arenas.coedges,
        policy,
        scope_role,
        key_prefix,
    )
}

pub(crate) fn derive_cylindrical_pcurves_with_lookup(
    ctx: &DecodeContext<'_>,
    lookup: &BrepLookup<'_>,
    coedges: &[IrCoedge],
    policy: &dyn EmittedProjectionHost,
    scope_role: XtScopeRole,
    key_prefix: &'static str,
) -> Result<CylindricalPcurves, CodecError> {
    struct CylindricalCandidate<'a> {
        index: usize,
        coedge: &'a IrCoedge,
        cylinder: &'a cadmpeg_ir::geometry::analytic::CylinderSurface,
        edge: &'a Edge,
        curve: &'a Curve,
    }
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
    let BrepLookup {
        loop_faces,
        faces,
        surfaces,
        edges,
        curves,
        vertex_points,
        ..
    } = lookup;
    let mut refusals = Vec::new();
    let mut ambiguous_pcurve_parameters = 0_usize;
    let mut approximations = Vec::new();
    let position = |vertex_id: &VertexId| {
        vertex_points
            .get(vertex_id)
            .map(|point| point.position().get())
    };
    let evaluate_candidate = |ctx: &DecodeContext<'_>, candidate: &CylindricalCandidate<'_>| {
        let cylinder_surface = candidate.cylinder;
        let edge = candidate.edge;
        let curve = candidate.curve;
        let origin = cylinder_surface.origin().get();
        let axis = cylinder_surface.frame().axis().as_raw();
        let u_reference = cylinder_surface.frame().reference().as_raw();
        let radius = cylinder_surface.radius().get();
        let cross = cadmpeg_ir::math::Vector3::new(
            axis.y * u_reference.z - axis.z * u_reference.y,
            axis.z * u_reference.x - axis.x * u_reference.z,
            axis.x * u_reference.y - axis.y * u_reference.x,
        );
        let dot = |a: [f64; 3], b: cadmpeg_ir::math::Vector3| a[0] * b.x + a[1] * b.y + a[2] * b.z;
        let mut parameter_range = None;
        let mut fit_tolerance = None;
        let geometry = match &curve.geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve))
                if {
                    let circle_axis = circle_curve.frame().axis().as_raw();
                    let circle_radius = circle_curve.radius().get();
                    (circle_radius.abs() - radius.abs()).abs() < EPS_CIRCLE_RADIUS_MATCH
                        && (circle_axis.x * axis.x
                            + circle_axis.y * axis.y
                            + circle_axis.z * axis.z)
                            .abs()
                            > 1.0 - EPS_AXIS_ALIGNMENT
                } =>
            {
                let center = circle_curve.center().get();
                let circle_axis = circle_curve.frame().axis().as_raw();
                let circle_reference = circle_curve.frame().reference().as_raw();
                let d = [
                    center.x - origin.x,
                    center.y - origin.y,
                    center.z - origin.z,
                ];
                let axial = dot(d, *axis);
                let radial = [
                    d[0] - axial * axis.x,
                    d[1] - axial * axis.y,
                    d[2] - axial * axis.z,
                ];
                if dot(
                    radial,
                    cadmpeg_ir::math::Vector3::new(radial[0], radial[1], radial[2]),
                )
                .sqrt()
                    > EPS_PLANAR_DISTANCE
                {
                    return Ok(CylindricalOutcome::Skip);
                }
                let Some((phase, sense)) =
                    circle_azimuth_parameter(*axis, *u_reference, *circle_axis, *circle_reference)
                else {
                    return Ok(CylindricalOutcome::Skip);
                };
                let departure = tilted_circle_line_departure(
                    *axis,
                    *circle_axis,
                    circle_curve.radius().get(),
                    radius,
                    radial,
                ) + evaluate::rounding_scale(cadmpeg_ir::math::Point3::new(
                    center.x.abs() + radius.abs(),
                    center.y.abs() + radius.abs(),
                    center.z.abs() + radius.abs(),
                ));
                if departure > crate::xt::emitted::carrier::LINEAR_RESOLUTION_MM {
                    fit_tolerance = Some(departure);
                }
                let Ok(payload) = cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                    cadmpeg_ir::math::Point2::new(phase, axial),
                    cadmpeg_ir::math::Point2::new(sense, 0.0),
                ) else {
                    return Ok(CylindricalOutcome::Skip);
                };
                PcurveGeometry::Line(payload)
            }
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve)) => {
                let curve_origin = line_curve.origin().get();
                let direction = *line_curve.direction().as_raw();
                let axial_rate = dot([direction.x, direction.y, direction.z], *axis);
                let transverse = [
                    direction.x - axial_rate * axis.x,
                    direction.y - axial_rate * axis.y,
                    direction.z - axial_rate * axis.z,
                ];
                if dot(
                    transverse,
                    cadmpeg_ir::math::Vector3::new(transverse[0], transverse[1], transverse[2]),
                ) > 2.0 * EPS_AXIS_ALIGNMENT
                {
                    return Ok(CylindricalOutcome::Skip);
                }
                let d = [
                    curve_origin.x - origin.x,
                    curve_origin.y - origin.y,
                    curve_origin.z - origin.z,
                ];
                let v = dot(d, *axis);
                let radial = [d[0] - v * axis.x, d[1] - v * axis.y, d[2] - v * axis.z];
                let radial_distance = dot(
                    radial,
                    cadmpeg_ir::math::Vector3::new(radial[0], radial[1], radial[2]),
                )
                .sqrt();
                let tolerance = EPS_RADIUS_ABSOLUTE.max(radius.abs() * EPS_RADIUS_RELATIVE);
                if (radial_distance - radius.abs()).abs() > tolerance {
                    return Ok(CylindricalOutcome::Skip);
                }
                let u = dot(radial, cross).atan2(dot(radial, *u_reference));
                let Ok(payload) = cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                    cadmpeg_ir::math::Point2::new(u, v),
                    cadmpeg_ir::math::Point2::new(0.0, axial_rate),
                ) else {
                    return Ok(CylindricalOutcome::Skip);
                };
                PcurveGeometry::Line(payload)
            }
            CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse_curve)) => {
                let center = ellipse_curve.center().get();
                let ellipse_axis = ellipse_curve.frame().axis().as_raw();
                let major_direction = ellipse_curve.frame().reference().as_raw();
                let major_radius = ellipse_curve.major_radius().get();
                let minor_radius = ellipse_curve.minor_radius().get();
                let minor_direction = cadmpeg_ir::math::Vector3::new(
                    ellipse_axis.y * major_direction.z - ellipse_axis.z * major_direction.y,
                    ellipse_axis.z * major_direction.x - ellipse_axis.x * major_direction.z,
                    ellipse_axis.x * major_direction.y - ellipse_axis.y * major_direction.x,
                );
                let relative = [
                    center.x - origin.x,
                    center.y - origin.y,
                    center.z - origin.z,
                ];
                let major = [
                    major_radius * major_direction.x,
                    major_radius * major_direction.y,
                    major_radius * major_direction.z,
                ];
                let minor = [
                    minor_radius * minor_direction.x,
                    minor_radius * minor_direction.y,
                    minor_radius * minor_direction.z,
                ];
                let radial_center = cadmpeg_ir::math::Point2::new(
                    dot(relative, *u_reference),
                    dot(relative, cross),
                );
                let radial_cos =
                    cadmpeg_ir::math::Point2::new(dot(major, *u_reference), dot(major, cross));
                let radial_sin =
                    cadmpeg_ir::math::Point2::new(dot(minor, *u_reference), dot(minor, cross));
                let norm = |value: cadmpeg_ir::math::Point2| value.u.hypot(value.v);
                let product = |a: cadmpeg_ir::math::Point2, b: cadmpeg_ir::math::Point2| {
                    a.u * b.u + a.v * b.v
                };
                let tolerance = EPS_RADIUS_ABSOLUTE.max(radius.abs() * EPS_RADIUS_RELATIVE);
                if norm(radial_center) > tolerance
                    || (norm(radial_cos) - radius.abs()).abs() > tolerance
                    || (norm(radial_sin) - radius.abs()).abs() > tolerance
                    || product(radial_cos, radial_sin).abs() > tolerance * radius.abs()
                {
                    return Ok(CylindricalOutcome::Skip);
                }
                let Ok(payload) = cadmpeg_ir::geometry::pcurve::PolarHarmonicPcurve::try_new(
                    radial_center,
                    radial_cos,
                    radial_sin,
                    dot(relative, *axis),
                    dot(major, *axis),
                    dot(minor, *axis),
                ) else {
                    return Ok(CylindricalOutcome::Skip);
                };
                PcurveGeometry::PolarHarmonic(payload)
            }
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => {
                let project = |point: cadmpeg_ir::math::Point3| {
                    let relative = [point.x - origin.x, point.y - origin.y, point.z - origin.z];
                    cadmpeg_ir::math::Point2::new(dot(relative, *u_reference), dot(relative, cross))
                };
                let mut radial_control_points = Vec::new();
                let curve_weights = match nurbs.pole_rows() {
                    cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial { points } => {
                        radial_control_points
                            .extend(points.iter().map(|point| project(point.get())));
                        None
                    }
                    cadmpeg_ir::geometry::nurbs::NurbsPoles3::Rational { points } => {
                        radial_control_points
                            .extend(points.iter().map(|pole| project(pole.point.get())));
                        let mut weights = Vec::new();
                        weights.extend(points.iter().map(|pole| pole.weight.get()));
                        Some(weights)
                    }
                };
                if !quadratic_nurbs_has_constant_radius(
                    &radial_control_points,
                    curve_weights.as_deref(),
                    nurbs.knots(),
                    cylinder_surface.radius(),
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
                        (InverseResolution::Ambiguous, _) | (_, InverseResolution::Ambiguous) => {
                            return Ok(CylindricalOutcome::Ambiguous);
                        }
                        _ => return Ok(CylindricalOutcome::Skip),
                    }
                };
                let mut poles = Vec::new();
                for (index, radial) in radial_control_points.iter().enumerate() {
                    let Some(point) = nurbs.pole_rows().point_at(index) else {
                        continue;
                    };
                    poles.push(cadmpeg_ir::geometry::pcurve::PolarNurbsPole {
                        radial: *radial,
                        axial: dot(
                            [point.x - origin.x, point.y - origin.y, point.z - origin.z],
                            *axis,
                        ),
                    });
                }
                let knots = nurbs.knots().clone();
                let weights = if let cadmpeg_ir::geometry::nurbs::NurbsPoles3::Rational { points } =
                    nurbs.pole_rows()
                {
                    let mut weights = Vec::new();
                    weights.extend(points.iter().map(|pole| pole.weight));
                    Some(weights)
                } else {
                    None
                };
                let polar = match cadmpeg_ir::geometry::pcurve::PolarPcurveNurbs::from_checked_lanes(
                    nurbs.degree(),
                    knots,
                    poles,
                    weights,
                    nurbs.periodic(),
                ) {
                    Ok(polar) => polar,
                    Err(error) => {
                        return Ok(CylindricalOutcome::Refusal(format!(
                            "cylindrical pcurve for edge {}: {error}",
                            edge.id
                        )));
                    }
                };
                PcurveGeometry::PolarNurbs { nurbs: polar }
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
    for (index, coedge) in coedges.iter().enumerate() {
        if !coedge.pcurves.is_empty() {
            continue;
        }
        let Some(face_id) = loop_faces.get(&coedge.owner_loop) else {
            continue;
        };
        let Some(face) = faces.get(face_id) else {
            continue;
        };
        let Some(surface) = surfaces.get(&face.surface) else {
            continue;
        };
        let Some(SolvedSurfaceGeometry::Cylinder(cylinder)) = surface.geometry.solved() else {
            continue;
        };
        let Some(edge) = edges.get(&coedge.edge) else {
            continue;
        };
        let Some(curve) = edge.curve().and_then(|id| curves.get(id).copied()) else {
            continue;
        };
        if matches!(
            curve.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_))
        ) && edge.param_range().is_none()
        {
            nurbs_without_range += 1;
        }
        candidates.push(CylindricalCandidate {
            index,
            coedge,
            cylinder,
            edge,
            curve,
        });
    }
    let outcomes =
        if candidates.len() >= PARALLEL_CYLINDRICAL_MIN_CANDIDATES || nurbs_without_range >= 4 {
            ordered_derive(ctx, None, &candidates, evaluate_candidate)?
        } else {
            candidates
                .iter()
                .map(|candidate| evaluate_candidate(ctx, candidate))
                .collect::<Result<Vec<_>, _>>()?
        };
    let mut derived = Vec::new();
    for (candidate, outcome) in candidates.into_iter().zip(outcomes) {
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
        let key = format!("{key_prefix}{}", candidate.coedge.id.key());
        let id: PcurveId = mint(
            policy,
            scope_role,
            XtIdentityKind::Pcurve,
            XtProjectionSite::Pcurve,
            &IdentityCandidate {
                composite: Some(&key),
                ..IdentityCandidate::default()
            },
        )?;
        let parameter_range = match parameter_range.map(cadmpeg_ir::units::FiniteVector::new) {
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
        derived.push((
            candidate.index,
            Pcurve {
                id,
                geometry,
                metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
                    None,
                    parameter_range,
                    fit_tolerance,
                ),
            },
        ));
    }
    Ok(CylindricalPcurves {
        derived,
        refusals,
        ambiguous_pcurve_parameters,
        approximations,
    })
}

/// The largest distance between a circle of radius `circle_radius`, whose
/// axis `circle_axis` lies within [`EPS_AXIS_ALIGNMENT`] of the axis `axis`
/// of a cylinder of radius `cylinder_radius`, and the constant-height line of
/// the cylinder through its centre, whose radial offset from the cylinder axis
/// is `radial`. The tilt moves each circle point by at most the chord of the
/// tilt angle on the circle; the radius mismatch and the centre offset add
/// their lengths. The caller adds the rounding of the evaluated points.
#[must_use]
pub(crate) fn tilted_circle_line_departure(
    axis: cadmpeg_ir::math::Vector3,
    circle_axis: cadmpeg_ir::math::Vector3,
    circle_radius: f64,
    cylinder_radius: f64,
    radial: [f64; 3],
) -> f64 {
    let tilt = axis
        .cross(circle_axis)
        .norm()
        .atan2(axis.dot(circle_axis).abs());
    let chord = 2.0 * circle_radius.abs() * (tilt / 2.0).sin();
    let mismatch = (circle_radius.abs() - cylinder_radius.abs()).abs();
    let offset = (radial[0] * radial[0] + radial[1] * radial[1] + radial[2] * radial[2]).sqrt();
    chord + mismatch + offset
}

/// Whether a quadratic B-spline's homogeneous identity proves a constant
/// radius from the cylinder's axis.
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
    let mut runs = 0usize;
    let mut previous = 0.0;
    let mut count = 0usize;
    for knot in knots {
        if !knot.is_finite() {
            return false;
        }
        if runs == 0 {
            previous = *knot;
            count = 1;
            runs = 1;
        } else if *knot == previous {
            count += 1;
        } else {
            if *knot <= previous || count != if runs == 1 { 3 } else { 2 } {
                return false;
            }
            previous = *knot;
            count = 1;
            runs += 1;
        }
    }
    if runs < 2 || count != 3 || runs - 1 != (radial_control_points.len() - 1) / 2 {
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

/// The azimuth and sense of one circle on a cylinder: the surface's stored
/// parameter of its reference direction, and the sign of the axis alignment.
#[must_use]
pub(crate) fn circle_azimuth_parameter(
    surface_axis: cadmpeg_ir::math::Vector3,
    surface_reference: cadmpeg_ir::math::Vector3,
    circle_axis: cadmpeg_ir::math::Vector3,
    circle_reference: cadmpeg_ir::math::Vector3,
) -> Option<(f64, f64)> {
    let axis_dot = surface_axis.x * circle_axis.x
        + surface_axis.y * circle_axis.y
        + surface_axis.z * circle_axis.z;
    if axis_dot.abs() < 1.0 - EPS_AXIS_ALIGNMENT {
        return None;
    }
    let surface_tangent = cadmpeg_ir::math::Vector3::new(
        surface_axis.y * surface_reference.z - surface_axis.z * surface_reference.y,
        surface_axis.z * surface_reference.x - surface_axis.x * surface_reference.z,
        surface_axis.x * surface_reference.y - surface_axis.y * surface_reference.x,
    );
    let phase = (circle_reference.x * surface_tangent.x
        + circle_reference.y * surface_tangent.y
        + circle_reference.z * surface_tangent.z)
        .atan2(
            circle_reference.x * surface_reference.x
                + circle_reference.y * surface_reference.y
                + circle_reference.z * surface_reference.z,
        );
    Some((phase, axis_dot.signum()))
}

/// The revolved-circle pcurves one derived pass attaches to coedges.
#[derive(Debug, Default)]
pub(crate) struct RevolvedCirclePcurves {
    /// The derived pcurve of each coedge, with the coedge's arena ordinal.
    pub(crate) derived: Vec<(usize, Pcurve)>,
}

/// Derive the revolved-circle pcurve of each coedge whose face lies on a cone
/// or torus.
///
/// A circle coaxial with the surface becomes a line in the surface's `uv`
/// parameters, at the azimuth of its frame and at its axial station. A
/// self-intersecting torus has two sheets, and the station is the latitude of
/// the sheet the circle lies on.
///
/// # Errors
///
/// Returns [`CodecError::Malformed`] when a minted pcurve identity does not
/// admit.
#[cfg(test)]
pub(crate) fn derive_revolved_circle_pcurves(
    arenas: BrepArenas<'_>,
    policy: &dyn EmittedProjectionHost,
    scope_role: XtScopeRole,
    key_prefix: &'static str,
) -> Result<RevolvedCirclePcurves, CodecError> {
    let lookup = BrepLookup::new(arenas);
    derive_revolved_circle_pcurves_with_lookup(
        &lookup,
        arenas.coedges,
        policy,
        scope_role,
        key_prefix,
    )
}

pub(crate) fn derive_revolved_circle_pcurves_with_lookup(
    lookup: &BrepLookup<'_>,
    coedges: &[IrCoedge],
    policy: &dyn EmittedProjectionHost,
    scope_role: XtScopeRole,
    key_prefix: &'static str,
) -> Result<RevolvedCirclePcurves, CodecError> {
    let BrepLookup {
        loop_faces,
        faces,
        surfaces,
        edges,
        curves,
        ..
    } = lookup;
    let dot = |a: [f64; 3], b: cadmpeg_ir::math::Vector3| a[0] * b.x + a[1] * b.y + a[2] * b.z;
    let mut derived = Vec::new();
    for (index, coedge) in coedges.iter().enumerate() {
        if !coedge.pcurves.is_empty() {
            continue;
        }
        let Some(surface) = loop_faces
            .get(&coedge.owner_loop)
            .and_then(|face_id| faces.get(face_id))
            .and_then(|face| surfaces.get(&face.surface))
        else {
            continue;
        };
        let Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve))) = edges
            .get(&coedge.edge)
            .and_then(|edge| edge.curve())
            .and_then(|curve_id| curves.get(curve_id))
            .map(|curve| &curve.geometry)
        else {
            continue;
        };
        let circle_center = circle_curve.center().get();
        let circle_axis = circle_curve.frame().axis().as_raw();
        let circle_reference = circle_curve.frame().reference().as_raw();
        let circle_radius = circle_curve.radius().get();
        let (surface_axis, surface_reference, v, phase_shift) = match &surface.geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface))
                if {
                    let ratio = cone_surface.ratio().get();
                    (ratio - 1.0).abs() < EPS_NORMAL_NONZERO
                } =>
            {
                let origin = cone_surface.origin().get();
                let axis = cone_surface.frame().axis().as_raw();
                let ref_direction = cone_surface.frame().reference().as_raw();
                let radius = cone_surface.radius().get();
                let half_angle = cone_surface.half_angle().get();
                let d = [
                    circle_center.x - origin.x,
                    circle_center.y - origin.y,
                    circle_center.z - origin.z,
                ];
                let v = dot(d, *axis);
                let radial = [d[0] - v * axis.x, d[1] - v * axis.y, d[2] - v * axis.z];
                let expected_radius = radius + v * half_angle.tan();
                if dot(
                    radial,
                    cadmpeg_ir::math::Vector3::new(radial[0], radial[1], radial[2]),
                )
                .sqrt()
                    > EPS_PLANAR_DISTANCE
                    || (circle_radius.abs() - expected_radius.abs()).abs() > EPS_CIRCLE_RADIUS_MATCH
                {
                    continue;
                }
                (*axis, *ref_direction, v, 0.0)
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface)) => {
                let center = torus_surface.center().get();
                let axis = torus_surface.frame().axis().as_raw();
                let ref_direction = torus_surface.frame().reference().as_raw();
                let major_radius = torus_surface.major_radius().get();
                let minor_radius = torus_surface.minor_radius().get();
                let d = [
                    circle_center.x - center.x,
                    circle_center.y - center.y,
                    circle_center.z - center.z,
                ];
                let height = dot(d, *axis);
                let radial = [
                    d[0] - height * axis.x,
                    d[1] - height * axis.y,
                    d[2] - height * axis.z,
                ];
                if dot(
                    radial,
                    cadmpeg_ir::math::Vector3::new(radial[0], radial[1], radial[2]),
                )
                .sqrt()
                    > EPS_PLANAR_DISTANCE
                {
                    continue;
                }
                // A torus whose minor radius is at least its major radius is
                // self-intersecting, and its point set is two sheets: the
                // outer `(d - R)^2 + h^2 = r^2` and the inner
                // `(d + R)^2 + h^2 = r^2`, for a point `d` from the axis and
                // `h` along it. A coaxial circle lies on one sheet, and its
                // latitude is that sheet's. A negative ring radius states the
                // inner sheet's point at the opposite azimuth, so the inner
                // sheet shifts the phase by half a turn.
                let circle_radius = circle_radius.abs();
                let radius = minor_radius.abs();
                let tolerance = EPS_RADIUS_ABSOLUTE.max(radius * EPS_RADIUS_RELATIVE);
                let outer = (circle_radius - major_radius).hypot(height);
                let (offset, shift) = if (outer - radius).abs() <= tolerance {
                    (circle_radius - major_radius, 0.0)
                } else if ((-circle_radius - major_radius).hypot(height) - radius).abs()
                    <= tolerance
                {
                    (-circle_radius - major_radius, std::f64::consts::PI)
                } else {
                    continue;
                };
                // A reversed parameter frame gives at `(u, v)` the point the
                // table gives at `(u + pi, pi - v)`, so the table's latitude
                // is mirrored and its phase moves by half a turn.
                let (offset, shift) = if torus_surface.parameter_frame_reversed() {
                    (-offset, std::f64::consts::PI - shift)
                } else {
                    (offset, shift)
                };
                (*axis, *ref_direction, height.atan2(offset), shift)
            }
            _ => continue,
        };
        let Some((phase, sense)) = circle_azimuth_parameter(
            surface_axis,
            surface_reference,
            *circle_axis,
            *circle_reference,
        ) else {
            continue;
        };
        let key = format!("{key_prefix}{}", coedge.id.key());
        let id: PcurveId = mint(
            policy,
            scope_role,
            XtIdentityKind::Pcurve,
            XtProjectionSite::Pcurve,
            &IdentityCandidate {
                composite: Some(&key),
                ..IdentityCandidate::default()
            },
        )?;
        derived.push((
            index,
            Pcurve {
                id,
                geometry: PcurveGeometry::Line(
                    match cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                        cadmpeg_ir::math::Point2::new(phase + phase_shift, v),
                        cadmpeg_ir::math::Point2::new(sense, 0.0),
                    ) {
                        Ok(payload) => payload,
                        Err(_) => continue,
                    },
                ),
                metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::default(),
            },
        ));
    }
    Ok(RevolvedCirclePcurves { derived })
}

/// The admitted poles of one B-spline surface, in row-major order.
pub(crate) fn admitted_surface_poles(
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
) -> impl Iterator<Item = FinitePoint3> + '_ {
    (0..surface.u_count())
        .flat_map(move |u| (0..surface.v_count()).filter_map(move |v| surface.pole(u, v)))
}

/// Answer the sphere latitude of a circle whose plane is normal to the sphere
/// axis, or refuse a plane the sphere does not carry.
///
/// `height` is the signed axial distance from the sphere center to the circle
/// plane, so a circle on the sphere has `height.abs() <= radius.abs()` and the
/// latitude is `asin(height / radius)`. The radius match that precedes this
/// compares the circle radius against `sqrt(radius^2 - height^2)`, which
/// saturates at zero, so a small circle passes that match at any height beyond
/// the pole. The height is therefore stated here against the same distance
/// tolerance, and only the excess that tolerance admits is mapped onto the
/// pole. A larger height states a circle on another sphere.
fn sphere_latitude(height: f64, radius: f64) -> Option<f64> {
    let pole = radius.abs() + EPS_CIRCLE_RADIUS_MATCH;
    if !(-pole..=pole).contains(&height) {
        return None;
    }
    let sine = height / radius;
    if sine < -1.0 {
        return Some(-std::f64::consts::FRAC_PI_2);
    }
    if sine > 1.0 {
        return Some(std::f64::consts::FRAC_PI_2);
    }
    Some(sine.asin())
}

/// The spherical pcurves one derived pass attaches to coedges.
#[derive(Debug, Default)]
pub(crate) struct SphericalPcurves {
    /// The derived pcurve of each coedge, with the coedge's arena ordinal and
    /// the piece's parameter range when the image is chained.
    pub(crate) derived: Vec<(usize, Pcurve, Option<[f64; 2]>)>,
}

/// One straight span of a circle's image in a sphere's parameter plane.
pub(crate) struct SphereLineSpan {
    pub(crate) origin: cadmpeg_ir::math::Point2,
    pub(crate) direction: cadmpeg_ir::math::Point2,
    pub(crate) range: Option<[f64; 2]>,
}

/// The circle parameters inside `[start, end]` where a meridian with latitude
/// `phase + t` reaches a sphere pole, `margin` clear of the interval's ends.
pub(crate) fn meridian_poles(
    [start, end]: [f64; 2],
    phase: f64,
    margin: f64,
) -> impl Iterator<Item = f64> {
    let (pi, half) = (std::f64::consts::PI, std::f64::consts::FRAC_PI_2);
    let first = ((start + phase - half) / pi).ceil();
    std::iter::successors(Some(first), |&step| {
        Some(step + 1.0).filter(|next| *next > step)
    })
    .map(move |step| step * pi + half - phase)
    .take_while(move |pole| *pole < end - margin)
    .filter(move |pole| *pole > start + margin)
}

/// The parameter interval of a great-circle edge: its stored range, else the
/// sweep from its start vertex angle to its end vertex angle, a whole turn when
/// the edge closes on one vertex.
pub(crate) fn meridian_interval(
    range: Option<[f64; 2]>,
    vertex_angles: Option<[f64; 2]>,
    closed: bool,
) -> Option<[f64; 2]> {
    let tau = std::f64::consts::TAU;
    range.or_else(|| {
        let [start, end] = vertex_angles?;
        let sweep = (end - start).rem_euclid(tau);
        let sweep = if sweep == 0.0 && closed { tau } else { sweep };
        Some([start, start + sweep])
    })
}

/// The chart lines of a meridian over `interval`, one per piece between the
/// interior poles, in the direction the coedge runs.
pub(crate) fn meridian_spans(
    ctx: &DecodeContext<'_>,
    longitude: f64,
    phase: f64,
    interval: Option<[f64; 2]>,
    margin: f64,
    reversed: bool,
) -> Result<Vec<SphereLineSpan>, CodecError> {
    let mut bounds = Vec::new();
    if let Some(interval) = interval {
        bounds.push(interval[0]);
        for pole in meridian_poles(interval, phase, margin) {
            ctx.charge_entities(1, "admit a spherical meridian piece")?;
            bounds.push(pole);
        }
        bounds.push(interval[1]);
    }
    if bounds.len() <= 2 {
        let middle = interval.map(|[start, end]| start.midpoint(end));
        let (origin, direction) = meridian_line(longitude, phase, middle);
        return Ok(vec![SphereLineSpan {
            origin,
            direction,
            range: None,
        }]);
    }
    let mut spans: Vec<SphereLineSpan> = bounds
        .windows(2)
        .map(|pair| {
            let (origin, direction) =
                meridian_line(longitude, phase, Some(pair[0].midpoint(pair[1])));
            SphereLineSpan {
                origin,
                direction,
                range: Some(if reversed {
                    [pair[1], pair[0]]
                } else {
                    [pair[0], pair[1]]
                }),
            }
        })
        .collect();
    if reversed {
        spans.reverse();
    }
    Ok(spans)
}

/// The line of a meridian with latitude `phase + t`. It shifts by whole turns
/// so `middle` is within half a turn of the equator. Beyond a pole, it uses the
/// opposite meridian, where latitude falls.
pub(crate) fn meridian_line(
    longitude: f64,
    phase: f64,
    middle: Option<f64>,
) -> (cadmpeg_ir::math::Point2, cadmpeg_ir::math::Point2) {
    let pi = std::f64::consts::PI;
    let phase = middle.map_or(phase, |middle| {
        let tau = std::f64::consts::TAU;
        phase - ((phase + middle) / tau).round() * tau
    });
    match middle.map(|middle| phase + middle) {
        Some(latitude) if latitude.abs() > std::f64::consts::FRAC_PI_2 => (
            cadmpeg_ir::math::Point2::new(
                longitude - pi.copysign(longitude),
                pi.copysign(latitude) - phase,
            ),
            cadmpeg_ir::math::Point2::new(0.0, -1.0),
        ),
        _ => (
            cadmpeg_ir::math::Point2::new(longitude, phase),
            cadmpeg_ir::math::Point2::new(0.0, 1.0),
        ),
    }
}

/// Derive the spherical pcurve of each coedge whose face lies on a sphere.
///
/// A circle on a sphere becomes a line in the sphere's `uv` parameters: its
/// axial plane gives the latitude, its equatorial plane the longitude, and
/// both frame axes are checked against the sampled curve before the pcurve is
/// kept.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal and returns
/// [`CodecError::Malformed`] when a minted pcurve identity does not admit.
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
        &lookup,
        arenas.coedges,
        policy,
        scope_role,
        key_prefix,
    )
}

pub(crate) fn derive_spherical_pcurves_with_lookup(
    ctx: &DecodeContext<'_>,
    lookup: &BrepLookup<'_>,
    coedges: &[IrCoedge],
    policy: &dyn EmittedProjectionHost,
    scope_role: XtScopeRole,
    key_prefix: &'static str,
) -> Result<SphericalPcurves, CodecError> {
    struct SphericalCandidate<'a> {
        index: usize,
        coedge: &'a IrCoedge,
        surface: &'a Surface,
        sphere: &'a cadmpeg_ir::geometry::analytic::SphereSurface,
        edge: &'a Edge,
        circle: &'a cadmpeg_ir::geometry::analytic::CircleCurve,
    }
    let BrepLookup {
        loop_faces,
        faces,
        surfaces,
        edges,
        curves,
        vertex_points,
        ..
    } = lookup;
    let evaluate_candidate = |ctx: &DecodeContext<'_>, candidate: &SphericalCandidate<'_>| {
        let sphere_surface = candidate.sphere;
        let circle_curve = candidate.circle;
        let coedge = candidate.coedge;
        let edge = candidate.edge;
        let surface = candidate.surface;
        let sphere_center = sphere_surface.center().get();
        let v_reference = *sphere_surface.frame().axis().as_raw();
        let u_reference = *sphere_surface.frame().reference().as_raw();
        let radius = sphere_surface.radius().get();
        let center = circle_curve.center().get();
        let axis = *circle_curve.frame().axis().as_raw();
        let circle_radius = circle_curve.radius().get();
        let axis_dot = axis.dot(v_reference);
        let reference = *circle_curve.frame().reference().as_raw();
        let tangent = v_reference.cross(u_reference);
        let offset = center.vector_from(sphere_center);
        // Allow rounding of the frame projections as well as the existing
        // absolute carrier fit tolerance; never form squared radii.
        let fit_tolerance = EPS_CIRCLE_RADIUS_MATCH + 64.0 * f64::EPSILON * radius;
        let spans: Vec<SphereLineSpan> = if axis_dot.abs() > 1.0 - EPS_AXIS_ALIGNMENT {
            let height = offset.dot(v_reference);
            let transverse = cadmpeg_ir::math::Vector3::new(
                offset.x - height * v_reference.x,
                offset.y - height * v_reference.y,
                offset.z - height * v_reference.z,
            );
            let Some(latitude) = sphere_latitude(height, radius) else {
                return Ok(Vec::new());
            };
            let sine = (height / radius).clamp(-1.0, 1.0);
            let section_radius = radius * ((1.0 - sine.abs()) * (1.0 + sine.abs())).sqrt();
            if transverse.norm() > fit_tolerance
                || (section_radius - circle_radius).abs() > fit_tolerance
            {
                return Ok(Vec::new());
            }
            let phase = reference.dot(tangent).atan2(reference.dot(u_reference));
            vec![SphereLineSpan {
                origin: cadmpeg_ir::math::Point2::new(phase, latitude),
                direction: cadmpeg_ir::math::Point2::new(axis_dot.signum(), 0.0),
                range: None,
            }]
        } else if axis_dot.abs() < EPS_AXIS_ALIGNMENT
            && (circle_radius - radius).abs() <= fit_tolerance
            && offset.norm() <= fit_tolerance
        {
            // With equator = sphere_axis × circle_axis, increasing latitude
            // follows the circle's positive orientation. Its reference fixes
            // the initial latitude, including a reference at either pole.
            let Some(equator) = sphere_surface
                .frame()
                .axis()
                .finite_cross(*circle_curve.frame().axis())
                .unit_nonzero()
            else {
                return Ok(Vec::new());
            };
            let longitude = equator.dot(tangent).atan2(equator.dot(u_reference));
            let phase = reference.dot(v_reference).atan2(reference.dot(equator));
            let circle = CurveGeometry::Solved(SolvedCurveGeometry::Circle(*circle_curve));
            let angle = |vertex: Option<&VertexId>| {
                let point = vertex_points.get(vertex?)?.position().get();
                carrier_angle(&circle, point, f64::INFINITY)
            };
            let vertex_angles = angle(edge.start()).zip(angle(edge.end()));
            let interval = meridian_interval(
                edge.param_range().map(cadmpeg_ir::units::FiniteVector::get),
                vertex_angles.map(|(start, end)| [start, end]),
                edge.start().is_some() && edge.start() == edge.end(),
            );
            meridian_spans(
                ctx,
                longitude,
                phase,
                interval,
                fit_tolerance / radius,
                coedge.sense == Sense::Reversed,
            )?
        } else {
            return Ok(Vec::new());
        };
        let mut pieces = Vec::with_capacity(spans.len());
        for span in &spans {
            let Ok(line) =
                cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(span.origin, span.direction)
            else {
                pieces.clear();
                break;
            };
            let geometry = PcurveGeometry::Line(line);
            // Verify both frame axes and their opposite points before assigning a
            // derived support relation. Near-aligned frames still need a physical fit.
            let mut fits = true;
            for parameter in [
                0.0,
                std::f64::consts::FRAC_PI_2,
                std::f64::consts::PI,
                -std::f64::consts::FRAC_PI_2,
            ] {
                let Some(uv) =
                    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::pcurve_uv(ctx, &geometry, parameter),
                    )?)?
                else {
                    fits = false;
                    break;
                };
                let Some(lifted) = evaluate::surface_point(ctx, &surface.geometry, uv.u, uv.v)?
                else {
                    fits = false;
                    break;
                };
                let Some(curve_point) =
                    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::curve_point(
                            ctx,
                            &CurveGeometry::Solved(SolvedCurveGeometry::Circle(*circle_curve)),
                            parameter,
                        ),
                    )?)?
                else {
                    fits = false;
                    break;
                };
                if lifted.distance(curve_point.get()) > fit_tolerance {
                    fits = false;
                    break;
                }
            }
            if !fits {
                pieces.clear();
                break;
            }
            pieces.push((geometry, span.range));
        }
        Ok(pieces)
    };
    let mut candidates = Vec::new();
    for (index, coedge) in coedges.iter().enumerate() {
        if !coedge.pcurves.is_empty() {
            continue;
        }
        let Some(face_id) = loop_faces.get(&coedge.owner_loop) else {
            continue;
        };
        let Some(face) = faces.get(face_id) else {
            continue;
        };
        let Some(surface) = surfaces.get(&face.surface) else {
            continue;
        };
        let Some(SolvedSurfaceGeometry::Sphere(sphere)) = surface.geometry.solved() else {
            continue;
        };
        let Some(edge) = edges.get(&coedge.edge) else {
            continue;
        };
        let Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle))) = edge
            .curve()
            .and_then(|id| curves.get(id).copied())
            .map(|curve| &curve.geometry)
        else {
            continue;
        };
        candidates.push(SphericalCandidate {
            index,
            coedge,
            surface,
            sphere,
            edge,
            circle,
        });
    }
    let evaluated = if candidates.len() >= PARALLEL_SPHERICAL_MIN_CANDIDATES {
        ordered_derive(ctx, None, &candidates, evaluate_candidate)?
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
        for (piece, (geometry, range)) in pieces.into_iter().enumerate() {
            let key = if chained {
                format!("{key_prefix}{}:{piece}", candidate.coedge.id.key())
            } else {
                format!("{key_prefix}{}", candidate.coedge.id.key())
            };
            let id: PcurveId = mint(
                policy,
                scope_role,
                XtIdentityKind::Pcurve,
                XtProjectionSite::Pcurve,
                &IdentityCandidate {
                    composite: Some(&key),
                    ..IdentityCandidate::default()
                },
            )?;
            derived.push((
                candidate.index,
                Pcurve {
                    id,
                    geometry,
                    metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::default(),
                },
                range,
            ));
        }
    }
    Ok(SphericalPcurves { derived })
}

/// One derived NURBS-isoparametric pcurve.
#[derive(Debug)]
pub(crate) struct DerivedNurbsPcurve {
    /// The coedge's arena ordinal.
    pub(crate) coedge: usize,
    /// The derived pcurve record.
    pub(crate) pcurve: Pcurve,
}

/// One coedge's replacement use list after a staged derived pcurve.
#[derive(Debug)]
pub(crate) struct DerivedPcurveUse {
    /// The coedge's ordinal in the coedge arena.
    pub(crate) coedge: usize,
    /// The replacement pcurve uses.
    pub(crate) uses: Vec<PcurveUse>,
}

/// Stage one derived pcurve record, which no stored record states, admitting
/// it through the host, and return the coedge use replacement the host
/// applies in place.
///
/// # Errors
///
/// Propagates the host's admission refusal.
pub(crate) fn stage_derived_pcurve_arenas(
    pcurves: &mut Vec<Pcurve>,
    annotations: &mut AnnotationBuilder,
    host: &mut dyn EdgeAdmission,
    coedge: usize,
    pcurve: Pcurve,
    parameter_range: Option<cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange>,
) -> Result<DerivedPcurveUse, CodecError> {
    annotations.exactness(&pcurve.id, Exactness::Derived);
    host.admit_entity()?;
    pcurves.push(pcurve.clone());
    Ok(DerivedPcurveUse {
        coedge,
        uses: vec![PcurveUse {
            pcurve: pcurve.id,
            isoparametric: None,
            parameter_range,
        }],
    })
}

/// The one candidate an axis inverse resolves to, when exactly one exists.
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

/// The NURBS-isoparametric pcurves one derived pass attaches to coedges.
#[derive(Debug, Default)]
pub(crate) struct NurbsIsoparametricPcurves {
    /// The derived pcurve of each coedge, with the coedge's arena ordinal and
    /// its cache flag.
    pub(crate) derived: Vec<DerivedNurbsPcurve>,
    /// The lane-refusal records the pass met, in refusal order.
    pub(crate) refusals: Vec<String>,
    /// Coedges whose NURBS curve is off its surface.
    pub(crate) off_surface_nurbs_pcurves: usize,
    /// Coedges whose NURBS parameter inverse was ambiguous.
    pub(crate) ambiguous_pcurve_parameters: usize,
    /// Approximate carriers the pass counted.
    pub(crate) approximations: Vec<ApproximationEvent>,
}

/// Derive the isoparametric pcurve of each coedge on a NURBS face.
///
/// A NURBS edge curve is exact when it is an isoparametric image, else a
/// fitted cache; a line derives along the surface's ruled axis. `solves`
/// shares the derivations with the other decodes of the site.
///
/// # Errors
///
/// Propagates the host's resource refusal and returns
/// [`CodecError::Malformed`] when a minted pcurve identity does not admit.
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
        index: usize,
        coedge: &'a IrCoedge,
        surface: &'a cadmpeg_ir::geometry::nurbs::NurbsSurface,
        edge: &'a Edge,
        curve: &'a CurveGeometry,
        endpoints: Option<[cadmpeg_ir::math::Point3; 2]>,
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
    let BrepLookup {
        loop_faces,
        faces,
        surfaces,
        edges,
        curves,
        vertices,
        points,
        ..
    } = lookup;
    let evaluate_candidate = |ctx: &DecodeContext<'_>, candidate: &NurbsCandidate<'_>| {
        let surface = candidate.surface;
        let edge = candidate.edge;
        let endpoints = candidate.endpoints;
        match candidate.curve {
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
                        // The tolerance also covers the edge vertices, which
                        // the reader measures the pcurve ends against.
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
            _ => Ok(NurbsOutcome::Skip),
        }
    };
    let mut candidates = Vec::new();
    for (index, coedge) in coedges.iter().enumerate() {
        if !coedge.pcurves.is_empty() {
            continue;
        }
        let Some(face_id) = loop_faces.get(&coedge.owner_loop) else {
            continue;
        };
        let Some(face) = faces.get(face_id) else {
            continue;
        };
        let Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface))) =
            surfaces.get(&face.surface).map(|item| &item.geometry)
        else {
            continue;
        };
        let Some(edge) = edges.get(&coedge.edge) else {
            continue;
        };
        let Some(curve) = edge
            .curve()
            .and_then(|id| curves.get(id).copied())
            .map(|item| &item.geometry)
        else {
            continue;
        };
        if !matches!(
            curve,
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_) | SolvedCurveGeometry::Line(_))
        ) {
            continue;
        }
        let endpoints = edge.ends.as_ref().map(|ends| {
            [&ends.start, &ends.end].map(|vertex_id| {
                let vertex = vertices.get(&vertex_id)?;
                Some(points.get(&vertex.point)?.position().get())
            })
        });
        let endpoints = match endpoints {
            Some([Some(start), Some(end)]) => Some([start, end]),
            _ => None,
        };
        candidates.push(NurbsCandidate {
            index,
            coedge,
            surface,
            edge,
            curve,
            endpoints,
        });
    }
    let outcomes = if candidates.len() >= PARALLEL_NURBS_MIN_CANDIDATES {
        ordered_derive(ctx, solves, &candidates, evaluate_candidate)?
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
                        candidate.edge.id.as_str()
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
        let key = candidate.coedge.id.key();
        let prefix = if cache {
            cache_key_prefix
        } else {
            isoparametric_key_prefix
        };
        let key = format!("{prefix}{key}");
        let id: PcurveId = mint(
            policy,
            scope_role,
            XtIdentityKind::Pcurve,
            XtProjectionSite::Pcurve,
            &IdentityCandidate {
                composite: Some(&key),
                ..IdentityCandidate::default()
            },
        )?;
        let parameter_range = match parameter_range.map(cadmpeg_ir::units::FiniteVector::new) {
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
        derived.push(DerivedNurbsPcurve {
            coedge: candidate.index,
            pcurve: Pcurve {
                id,
                geometry,
                metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
                    None,
                    parameter_range,
                    fit_tolerance,
                ),
            },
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

pub mod nurbs;
mod sampled_minima;
pub mod seams;
pub mod site;

#[cfg(test)]
mod tests;
