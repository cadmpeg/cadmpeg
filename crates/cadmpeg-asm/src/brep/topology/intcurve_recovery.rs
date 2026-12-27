// SPDX-License-Identifier: Apache-2.0
//! Recover 3D curve carriers for procedural `intcurve` edges that store no
//! inline B-spline cache.

use super::super::count_kind;
use super::super::emit::{edge_tolerance, evaluated_vertex_tolerance};
use super::super::geometry::collect_carrier;
use super::super::stats::{Stats, INTERSECTION_WAY_ASSUMED};
use crate::nurbs::proc_curve::{
    analytic_surface_isoline_along, conic_edge_arc, exact_line_nurbs, CachelessCurveSupports,
};
use crate::sab::{Record, Token};
use crate::units::millimetres;
use crate::units::LEN_TO_MM;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::EvaluationFailure;
use cadmpeg_ir::geometry::analytic::{ConeSurface, CylinderSurface, PlaneSurface, SphereSurface};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::section::{
    plane_cone, plane_cylinder, plane_plane, plane_sphere, CylinderSection, CylinderSectionLimits,
};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::Sense;

const EPS_ANALYTIC_PARALLEL: f64 = 1.0e-10;
const EPS_TANGENT_CONTACT: f64 = 1.0e-9;
const EPS_ARC_MATCH: f64 = 1.0e-3;
const EPS_DOMAIN_SLACK: f64 = 1.0e-7;
const EPS_CLOSED_LOOP: f64 = 1.0e-12;
const EPS_STEP_LEN_MIN: f64 = 1.0e-12;
const EPS_MARCH_RESIDUAL_MAX: f64 = 1.0e-2;
const MIN_ENDPOINT_TOL_MM: f64 = 1.0e-3;
const MARCH_MAX_STEPS: usize = 256;
/// Length of a march, in chords of its span, after which the step may grow.
const MARCH_EVEN_CHORDS: f64 = 4.0;
/// Turns of the tangent over one step below which the step grows and above
/// which it shrinks.
const MARCH_STEP_TURNS: [f64; 2] = [0.1, 0.2];
/// Distance from its start, in millimetres, at which a march has left the model.
const MARCH_REACH_MM: f64 = 1.0e5;
const PCURVE_FIT_SAMPLES: usize = 33;

pub(crate) struct EdgeUseContext {
    pub(crate) start: Option<Point3>,
    pub(crate) end: Option<Point3>,
    pub(crate) raw_range: Option<[f64; 2]>,
    pub(crate) sense: Sense,
    pub(crate) tolerance: f64,
    pub(crate) adjacent_surfaces: Vec<i64>,
    pub(crate) coedge_pcurves: Vec<(i64, PcurveNurbs)>,
}

pub(crate) struct RecoveredCurve {
    pub(crate) curve: NurbsCurve,
    /// The largest distance of a fitted curve from the intersection.
    pub(crate) max_residual: Option<f64>,
    way: WayRound,
}

impl RecoveredCurve {
    fn exact((curve, way): (NurbsCurve, WayRound)) -> Self {
        Self {
            curve,
            max_residual: None,
            way,
        }
    }

    pub(crate) fn count_in(&self, stats: &mut Stats) {
        stats.nurbs_curves += 1;
        if self.way == WayRound::Assumed {
            count_kind(&mut stats.other_record_kinds, INTERSECTION_WAY_ASSUMED);
        }
    }
}

/// Which of the two ways round a closed intersection an edge takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WayRound {
    /// The file tells, or there is only one way.
    Stated,
    /// The shorter way, because nothing tells.
    Assumed,
}

#[derive(Clone, Copy)]
struct CurveSpan {
    domain: [f64; 2],
    p_lo: Point3,
    p_hi: Point3,
    tol: f64,
}

impl CurveSpan {
    fn middle(&self) -> Point3 {
        Point3::new(
            self.p_lo.x.midpoint(self.p_hi.x),
            self.p_lo.y.midpoint(self.p_hi.y),
            self.p_lo.z.midpoint(self.p_hi.z),
        )
    }
}

#[derive(Clone, Copy)]
struct ConicBasis {
    center: Point3,
    major: Vector3,
    minor: Vector3,
}

impl ConicBasis {
    /// The ellipse in the plane with the unit `normal` that has `radii[0]`
    /// along the unit direction `major` and runs counterclockwise about `axis`.
    fn about(
        axis: Vector3,
        center: Point3,
        normal: Vector3,
        major: Vector3,
        radii: [f64; 2],
    ) -> Self {
        Self {
            center,
            major: major.scale(radii[0]),
            minor: normal
                .cross(major)
                .scale(radii[1].copysign(normal.dot(axis))),
        }
    }
}

pub(in crate::brep) fn edge_endpoints_and_tolerance<'r>(
    edge: &Record,
    mut lookup: impl FnMut(i64) -> Option<&'r Record>,
) -> (Option<Point3>, Option<Point3>, f64) {
    let mut tol = edge_tolerance(edge)
        .filter(|v| v.is_finite() && *v > 0.0)
        .map_or(MIN_ENDPOINT_TOL_MM, |v| v * LEN_TO_MM);
    let mut vertex_point = |slot: usize, tol: &mut f64| -> Option<Point3> {
        let vi = edge.ref_at(slot)?;
        let v = lookup(vi)?;
        if let Some(vt) = evaluated_vertex_tolerance(v).filter(|x| x.is_finite() && *x > 0.0) {
            *tol = (*tol).max(vt * LEN_TO_MM);
        }
        let pi = super::super::geometry::vertex_point_ref(v)?;
        let p = lookup(pi)?;
        let c = collect_carrier(p);
        c.first_position().map(millimetres)
    };
    let start = vertex_point(3, &mut tol);
    let end = vertex_point(5, &mut tol);
    (start, end, tol.max(MIN_ENDPOINT_TOL_MM))
}

pub(in crate::brep) fn edge_raw_range(edge: &Record) -> Option<[f64; 2]> {
    match (edge.chunk(4), edge.chunk(6)) {
        (Some(Token::Double(a)), Some(Token::Double(b)))
            if a.is_finite() && b.is_finite() && a != b =>
        {
            Some([*a, *b])
        }
        _ => None,
    }
}

/// Restartable deterministic iterator over surface pairs for 6-stage `intcurve`
/// recovery: embedded `[s0, s1]` first, then distinct adjacent surface pairs
/// `(i, j)` with `0 <= i < j < adj_surfaces.len()`, with zero `O(d²)` `Vec` allocation.
#[derive(Clone)]
struct SurfacePairIter<'a> {
    embedded: Option<[&'a SurfaceGeometry; 2]>,
    emitted_embedded: bool,
    adj: &'a [&'a SurfaceGeometry],
    i: usize,
    j: usize,
}

impl<'a> SurfacePairIter<'a> {
    fn new(embedded: Option<&'a CachelessCurveSupports>, adj: &'a [&'a SurfaceGeometry]) -> Self {
        let embedded = embedded.and_then(|emb| match [&emb.surfaces[0], &emb.surfaces[1]] {
            [Some(s0), Some(s1)] => Some([s0, s1]),
            _ => None,
        });
        Self {
            embedded,
            emitted_embedded: false,
            adj,
            i: 0,
            j: 1,
        }
    }

    fn first_pair(&self) -> Option<[&'a SurfaceGeometry; 2]> {
        let mut copy = self.clone();
        copy.emitted_embedded = false;
        copy.i = 0;
        copy.j = 1;
        copy.next()
    }
}

impl<'a> Iterator for SurfacePairIter<'a> {
    type Item = [&'a SurfaceGeometry; 2];

    fn next(&mut self) -> Option<Self::Item> {
        if !self.emitted_embedded {
            self.emitted_embedded = true;
            if let Some(pair) = self.embedded {
                return Some(pair);
            }
        }
        while self.i < self.adj.len() {
            if self.j < self.adj.len() {
                let pair = [self.adj[self.i], self.adj[self.j]];
                self.j += 1;
                return Some(pair);
            }
            self.i += 1;
            self.j = self.i + 1;
        }
        None
    }
}

pub(super) fn recover_cacheless_intcurve(
    ctx: &DecodeContext<'_>,
    record_reversed: bool,
    embedded: Option<&CachelessCurveSupports>,
    surface_geo: &crate::fast_hash::FastMap<i64, SurfaceGeometry>,
    uses: &[EdgeUseContext],
) -> Result<Option<RecoveredCurve>, CodecError> {
    recover_cacheless_intcurve_with(
        ctx,
        record_reversed,
        embedded,
        |si| surface_geo.get(&si),
        uses,
    )
}

pub(in crate::brep) fn recover_cacheless_intcurve_with<'e, 's: 'e>(
    ctx: &DecodeContext<'_>,
    record_reversed: bool,
    embedded: Option<&'e CachelessCurveSupports>,
    surface_lookup: impl Fn(i64) -> Option<&'s SurfaceGeometry>,
    uses: &[EdgeUseContext],
) -> Result<Option<RecoveredCurve>, CodecError> {
    let Some(primary) = uses.first() else {
        return Ok(None);
    };
    let Some(range) = primary
        .raw_range
        .or_else(|| embedded.and_then(|e| e.parameter_range))
    else {
        return Ok(None);
    };
    let (Some(start), Some(end)) = (primary.start, primary.end) else {
        return Ok(None);
    };
    let (forward_domain, p_lo, p_hi) =
        forward_domain_and_endpoints(range, primary.sense, start, end);
    let Some((forward_domain, p_lo, p_hi)) = Some((forward_domain, p_lo, p_hi))
        .filter(|(d, _, _)| d[0].is_finite() && d[1].is_finite() && d[0] < d[1])
    else {
        return Ok(None);
    };

    let adj_surfaces: Vec<&'e SurfaceGeometry> = primary
        .adjacent_surfaces
        .iter()
        .filter_map(|&si| surface_lookup(si))
        .collect();
    let pairs = SurfacePairIter::new(embedded, &adj_surfaces);

    let mut pcurve_sources: Vec<(&'e SurfaceGeometry, &PcurveNurbs, bool)> = Vec::new();
    if let Some(emb) = embedded {
        for slot in 0..2 {
            if let (Some(s), Some(pc)) = (&emb.surfaces[slot], &emb.pcurves[slot]) {
                pcurve_sources.push((s, pc, true));
            }
        }
    }
    for (fi, pc) in &primary.coedge_pcurves {
        if let Some(s) = surface_lookup(*fi) {
            pcurve_sources.push((s, pc, false));
        }
    }

    for &(surf, pcurve, from_intcurve) in &pcurve_sources {
        if let SurfaceGeometry::Solved(solved) = surf {
            if let Some(mut curve) = analytic_surface_isoline_along(solved, pcurve) {
                if (from_intcurve && record_reversed)
                    || (!from_intcurve && primary.sense == Sense::Reversed)
                {
                    curve.reverse_parameterization();
                }
                if verify_candidate(ctx, &curve, uses, &[], primary.tolerance)? {
                    return Ok(Some(RecoveredCurve::exact((curve, WayRound::Stated))));
                }
            }
        }
    }

    let span = CurveSpan {
        domain: forward_domain,
        p_lo,
        p_hi,
        tol: primary.tolerance,
    };
    let mid_hint = midpoint_hint(ctx, &pcurve_sources, span, record_reversed, primary.sense)?;

    for [s0, s1] in pairs.clone() {
        if let Some(found) = exact_analytic_ssi(s0, s1, span, mid_hint) {
            if verify_candidate(ctx, &found.0, uses, &[s0, s1], primary.tolerance)? {
                return Ok(Some(RecoveredCurve::exact(found)));
            }
        }
    }

    let first_pair = pairs.first_pair();
    for &(surf, pcurve, from_intcurve) in &pcurve_sources {
        if let Some((curve, residual)) = fit_from_pcurve(
            ctx,
            surf,
            pcurve,
            (from_intcurve && record_reversed)
                || (!from_intcurve && primary.sense == Sense::Reversed),
            first_pair,
            span,
        )? {
            if verify_candidate(
                ctx,
                &curve,
                uses,
                first_pair.as_ref().map_or(&[][..], |p| &p[..]),
                primary.tolerance.max(residual),
            )? {
                return Ok(Some(RecoveredCurve {
                    curve,
                    max_residual: Some(residual),
                    way: WayRound::Stated,
                }));
            }
        }
    }

    for [s0, s1] in pairs {
        if let Some((curve, residual, way)) =
            march_surface_intersection(ctx, [s0, s1], span, mid_hint)?
        {
            if verify_candidate(
                ctx,
                &curve,
                uses,
                &[s0, s1],
                primary.tolerance.max(residual),
            )? {
                return Ok(Some(RecoveredCurve {
                    curve,
                    max_residual: Some(residual),
                    way,
                }));
            }
        }
    }

    Ok(None)
}

fn forward_domain_and_endpoints(
    range: [f64; 2],
    sense: Sense,
    start: Point3,
    end: Point3,
) -> ([f64; 2], Point3, Point3) {
    let [a, b] = match sense {
        Sense::Forward => range,
        Sense::Reversed => [-range[0], -range[1]],
    };
    if a <= b {
        ([a, b], start, end)
    } else {
        ([b, a], end, start)
    }
}

fn midpoint_hint(
    ctx: &DecodeContext<'_>,
    pcurve_sources: &[(&SurfaceGeometry, &PcurveNurbs, bool)],
    span: CurveSpan,
    record_reversed: bool,
    edge_sense: Sense,
) -> Result<Option<Point3>, CodecError> {
    let admission: EvaluationAdmission<'_, '_> = ctx.into();
    let t_mid = span.domain[0].midpoint(span.domain[1]);
    for &(surf, pcurve, from_intcurve) in pcurve_sources {
        let Some([k0, k1]) = cadmpeg_ir::geometry::nurbs::nurbs_pcurve_parameter_domain(
            pcurve.degree(),
            pcurve.knots(),
            pcurve.pole_rows().count(),
        )
        .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints) else {
            continue;
        };
        let map_t = |t: f64| {
            if (from_intcurve && record_reversed)
                || (!from_intcurve && edge_sense == Sense::Reversed)
            {
                -t
            } else {
                t
            }
        };
        let u0 = map_t(span.domain[0]);
        let u1 = map_t(span.domain[1]);
        let um = map_t(t_mid);
        let slack = EPS_DOMAIN_SLACK * (k1 - k0).abs().max(1.0);
        if u0.min(u1) < k0 - slack || u0.max(u1) > k1 + slack {
            continue;
        }
        let eval_at = |u: f64| -> Result<Option<Point3>, CodecError> {
            let pgeom = PcurveGeometry::Nurbs {
                nurbs: pcurve.clone(),
            };
            let uv = match cadmpeg_ir::eval::decode::pcurve_uv(admission, &pgeom, u.clamp(k0, k1)) {
                Ok(uv) => uv.get(),
                Err(EvaluationFailure::ResourceLimit(limit)) => return Err(limit.into()),
                Err(_) => return Ok(None),
            };
            match cadmpeg_ir::eval::decode::surface_point(admission, surf, uv.u, uv.v) {
                Ok(pt) => Ok(Some(pt.get())),
                Err(EvaluationFailure::ResourceLimit(limit)) => Err(limit.into()),
                Err(_) => Ok(None),
            }
        };
        let (Some(q0), Some(q1), Some(qm)) = (eval_at(u0)?, eval_at(u1)?, eval_at(um)?) else {
            continue;
        };
        if q0.distance(span.p_lo) <= span.tol && q1.distance(span.p_hi) <= span.tol {
            return Ok(Some(qm));
        }
    }
    Ok(None)
}

fn exact_analytic_ssi(
    s0: &SurfaceGeometry,
    s1: &SurfaceGeometry,
    span: CurveSpan,
    mid_hint: Option<Point3>,
) -> Option<(NurbsCurve, WayRound)> {
    let (SurfaceGeometry::Solved(g0), SurfaceGeometry::Solved(g1)) = (s0, s1) else {
        return None;
    };
    match (g0, g1) {
        (SolvedSurfaceGeometry::Plane(a), SolvedSurfaceGeometry::Plane(b)) => {
            Some((plane_plane_intersection(a, b, span)?, WayRound::Stated))
        }
        (SolvedSurfaceGeometry::Plane(p), SolvedSurfaceGeometry::Cylinder(c))
        | (SolvedSurfaceGeometry::Cylinder(c), SolvedSurfaceGeometry::Plane(p)) => {
            plane_cylinder_intersection(p, c, span, mid_hint)
        }
        (SolvedSurfaceGeometry::Plane(p), SolvedSurfaceGeometry::Sphere(s))
        | (SolvedSurfaceGeometry::Sphere(s), SolvedSurfaceGeometry::Plane(p)) => {
            plane_sphere_intersection(p, s, span, mid_hint)
        }
        (SolvedSurfaceGeometry::Plane(p), SolvedSurfaceGeometry::Cone(c))
        | (SolvedSurfaceGeometry::Cone(c), SolvedSurfaceGeometry::Plane(p)) => {
            plane_cone_intersection(p, c, span, mid_hint)
        }
        _ => None,
    }
}

fn plane_plane_intersection(
    a: &PlaneSurface,
    b: &PlaneSurface,
    span: CurveSpan,
) -> Option<NurbsCurve> {
    // From the start of the span, where the line of two almost parallel planes
    // is best known.
    let from_start = |plane: &PlaneSurface| {
        let origin = plane.origin().get().vector_from(span.p_lo);
        (
            Point3::new(origin.x, origin.y, origin.z),
            *plane.frame().axis(),
        )
    };
    let line = plane_plane(from_start(a), from_start(b), EPS_ANALYTIC_PARALLEL)?;
    let origin = line.origin().get();
    line_over_span(
        span.p_lo + Vector3::new(origin.x, origin.y, origin.z),
        *line.direction().as_raw(),
        span,
    )
}

/// The segment of the line through `base` along the unit `direction` between
/// the feet of the ends of `span`; `None` where an end is off the line.
fn line_over_span(base: Point3, direction: Vector3, span: CurveSpan) -> Option<NurbsCurve> {
    let [start, end] = [span.p_lo, span.p_hi]
        .map(|point| base.translated(direction, point.vector_from(base).dot(direction)));
    (start.distance(span.p_lo) <= span.tol && end.distance(span.p_hi) <= span.tol)
        .then(|| exact_line_nurbs(start, end, span.domain))
        .flatten()
}

fn plane_cylinder_intersection(
    plane: &PlaneSurface,
    cyl: &CylinderSurface,
    span: CurveSpan,
    mid_hint: Option<Point3>,
) -> Option<(NurbsCurve, WayRound)> {
    let normal = *plane.frame().axis();
    let axis = *cyl.frame().axis();
    let radius = cyl.radius().get();
    let limits = CylinderSectionLimits {
        parallel: EPS_ANALYTIC_PARALLEL,
        perpendicular: EPS_ANALYTIC_PARALLEL,
        contact: EPS_TANGENT_CONTACT,
    };
    let (center, major, major_radius) = match plane_cylinder(
        (plane.origin().get(), normal),
        (cyl.origin().get(), axis),
        radius,
        limits,
    )? {
        CylinderSection::Rulings { middle, across } => {
            return [1.0, -1.0].into_iter().find_map(|side| {
                let base = middle.translated(across, side);
                Some((
                    line_over_span(base, *axis.as_raw(), span)?,
                    WayRound::Stated,
                ))
            });
        }
        CylinderSection::Circle { center } => (center, *cyl.frame().reference(), radius),
        CylinderSection::Ellipse {
            center,
            major_direction,
            major_radius,
        } => (center, major_direction, major_radius),
    };
    let basis = ConicBasis::about(
        *axis.as_raw(),
        center,
        *normal.as_raw(),
        *major.as_raw(),
        [major_radius, radius],
    );
    conic_arc_from_endpoints(basis, span, mid_hint)
}

fn plane_sphere_intersection(
    plane: &PlaneSurface,
    sphere: &SphereSurface,
    span: CurveSpan,
    mid_hint: Option<Point3>,
) -> Option<(NurbsCurve, WayRound)> {
    let normal = *plane.frame().axis();
    let (center, radius) = plane_sphere(
        (plane.origin().get(), normal),
        sphere.center().get(),
        sphere.radius().get(),
    )?;
    let basis = ConicBasis::about(
        *normal.as_raw(),
        center,
        *normal.as_raw(),
        *normal.derived_reference().as_raw(),
        [radius; 2],
    );
    conic_arc_from_endpoints(basis, span, mid_hint)
}

fn plane_cone_intersection(
    plane: &PlaneSurface,
    cone: &ConeSurface,
    span: CurveSpan,
    mid_hint: Option<Point3>,
) -> Option<(NurbsCurve, WayRound)> {
    let section = plane_cone(
        (plane.origin().get(), *plane.frame().axis()),
        cone,
        EPS_ANALYTIC_PARALLEL,
    )?;
    let (center, frame, radii) = match &section {
        SolvedCurveGeometry::Circle(circle) => {
            (circle.center(), circle.frame(), [circle.radius().get(); 2])
        }
        SolvedCurveGeometry::Ellipse(ellipse) => (
            ellipse.center(),
            ellipse.frame(),
            [ellipse.major_radius(), ellipse.minor_radius()].map(PositiveLength::get),
        ),
        _ => return None,
    };
    let basis = ConicBasis::about(
        *cone.frame().axis().as_raw(),
        center.get(),
        *frame.axis().as_raw(),
        *frame.reference().as_raw(),
        radii,
    );
    conic_arc_from_endpoints(basis, span, mid_hint)
}

fn conic_arc_from_endpoints(
    basis: ConicBasis,
    span: CurveSpan,
    mid_hint: Option<Point3>,
) -> Option<(NurbsCurve, WayRound)> {
    let ConicBasis {
        center,
        major,
        minor,
    } = basis;
    let major_sq = major.dot(major);
    let minor_sq = minor.dot(minor);
    if major_sq <= 1.0e-24 || minor_sq <= 1.0e-24 {
        return None;
    }
    let angle_of = |p: Point3| -> Option<f64> {
        let rel = Vector3::new(p.x - center.x, p.y - center.y, p.z - center.z);
        let x = rel.dot(major) / major_sq;
        let y = rel.dot(minor) / minor_sq;
        let eval_pt = Point3::new(
            center.x + x * major.x + y * minor.x,
            center.y + x * major.y + y * minor.y,
            center.z + x * major.z + y * minor.z,
        );
        if eval_pt.distance(p) > span.tol {
            return None;
        }
        let r = x.hypot(y);
        if (r - 1.0).abs() * major_sq.sqrt().max(minor_sq.sqrt()) > span.tol {
            return None;
        }
        Some(y.atan2(x))
    };
    let theta0 = angle_of(span.p_lo)?;
    let theta1_raw = angle_of(span.p_hi)?;
    let mut delta_pos = (theta1_raw - theta0).rem_euclid(std::f64::consts::TAU);
    if delta_pos < EPS_CLOSED_LOOP {
        delta_pos = std::f64::consts::TAU;
    }
    let delta_neg = delta_pos - std::f64::consts::TAU;
    let mut way = WayRound::Stated;
    let delta = if (delta_pos - std::f64::consts::TAU).abs() < EPS_CLOSED_LOOP {
        if let Some(mid) = mid_hint {
            let tm = angle_of(mid)?;
            let dm = (tm - theta0).rem_euclid(std::f64::consts::TAU);
            if dm > std::f64::consts::PI {
                -std::f64::consts::TAU
            } else {
                std::f64::consts::TAU
            }
        } else {
            way = WayRound::Assumed;
            std::f64::consts::TAU
        }
    } else if let Some(mid) = mid_hint {
        let eval_mid = |d: f64| {
            let a = theta0 + 0.5 * d;
            let (s, c) = a.sin_cos();
            Point3::new(
                center.x + c * major.x + s * minor.x,
                center.y + c * major.y + s * minor.y,
                center.z + c * major.z + s * minor.z,
            )
        };
        if eval_mid(delta_pos).distance(mid) <= eval_mid(delta_neg).distance(mid) {
            delta_pos
        } else {
            delta_neg
        }
    } else {
        let span_len = (span.domain[1] - span.domain[0]).abs();
        if (delta_pos - span_len).abs() <= EPS_ARC_MATCH
            && (delta_neg.abs() - span_len).abs() > EPS_ARC_MATCH
        {
            delta_pos
        } else if (delta_neg.abs() - span_len).abs() <= EPS_ARC_MATCH
            && (delta_pos - span_len).abs() > EPS_ARC_MATCH
        {
            delta_neg
        } else {
            way = WayRound::Assumed;
            if delta_pos <= std::f64::consts::PI {
                delta_pos
            } else {
                delta_neg
            }
        }
    };
    let arc = conic_edge_arc([theta0, theta0 + delta], span.domain)?;
    Some((arc.curve(center, major, minor).ok()?, way))
}

fn fit_from_pcurve(
    ctx: &DecodeContext<'_>,
    surf: &SurfaceGeometry,
    pcurve: &PcurveNurbs,
    negate_parameter: bool,
    pair: Option<[&SurfaceGeometry; 2]>,
    span: CurveSpan,
) -> Result<Option<(NurbsCurve, f64)>, CodecError> {
    let beside = span.middle();
    let CurveSpan {
        domain: forward_domain,
        p_lo,
        p_hi,
        tol,
    } = span;
    let admission: EvaluationAdmission<'_, '_> = ctx.into();
    let Some([k0, k1]) = cadmpeg_ir::geometry::nurbs::nurbs_pcurve_parameter_domain(
        pcurve.degree(),
        pcurve.knots(),
        pcurve.pole_rows().count(),
    )
    .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints) else {
        return Ok(None);
    };
    let map_t = |t: f64| if negate_parameter { -t } else { t };
    let u0 = map_t(forward_domain[0]);
    let u1 = map_t(forward_domain[1]);
    let slack = EPS_DOMAIN_SLACK * (k1 - k0).abs().max(1.0);
    if u0.min(u1) < k0 - slack || u0.max(u1) > k1 + slack {
        return Ok(None);
    }
    let pgeom = PcurveGeometry::Nurbs {
        nurbs: pcurve.clone(),
    };
    let mut params = Vec::with_capacity(PCURVE_FIT_SAMPLES);
    let mut points = Vec::with_capacity(PCURVE_FIT_SAMPLES);
    let mut tangents: Vec<Option<Vector3>> = Vec::with_capacity(PCURVE_FIT_SAMPLES);
    let denom = f64::from(u32::try_from(PCURVE_FIT_SAMPLES - 1).unwrap_or(1));
    let on_support = |t: f64| -> Result<Option<Point3>, CodecError> {
        let u = map_t(t).clamp(k0, k1);
        let uv = match cadmpeg_ir::eval::decode::pcurve_uv(admission, &pgeom, u) {
            Ok(uv) => uv.get(),
            Err(EvaluationFailure::ResourceLimit(limit)) => return Err(limit.into()),
            Err(_) => return Ok(None),
        };
        match cadmpeg_ir::eval::decode::surface_point(admission, surf, uv.u, uv.v) {
            Ok(pt) => Ok(Some(pt.get())),
            Err(EvaluationFailure::ResourceLimit(limit)) => Err(limit.into()),
            Err(_) => Ok(None),
        }
    };
    for i in 0..PCURVE_FIT_SAMPLES {
        let frac = f64::from(u32::try_from(i).unwrap_or(0)) / denom;
        let t = forward_domain[0] + (forward_domain[1] - forward_domain[0]) * frac;
        let Some(mut pt) = on_support(t)? else {
            return Ok(None);
        };
        let mut tan = None;
        if let Some(supports) = pair {
            if let Some((refined, along)) = intersection_near(ctx, supports, pt, beside)? {
                pt = refined;
                tan = Some(along);
            }
        }
        params.push(t);
        points.push(pt);
        tangents.push(tan);
    }
    if points[0].distance(p_lo) > tol || points[points.len() - 1].distance(p_hi) > tol {
        return Ok(None);
    }
    points[0] = p_lo;
    if let Some(last) = points.last_mut() {
        *last = p_hi;
    }
    let Some(curve) = build_cubic_hermite_nurbs(&params, &points, &tangents) else {
        return Ok(None);
    };
    let residual = measure_curve_residual(ctx, &curve, &params, |t, pt| {
        let aside = on_support(t)?.map(|expected| pt.distance(expected));
        let Some(supports) = pair else {
            return Ok(aside);
        };
        if let Some((nearest, _)) = intersection_near(ctx, supports, pt, beside)? {
            return Ok(Some(pt.distance(nearest)));
        }
        let off = farthest_support_distance(ctx, pt, supports)?;
        Ok(aside.zip(off).map(|(aside, off)| aside.max(off)))
    })?;
    Ok(residual.map(|r| (curve, r)))
}

/// The point and unit tangent on the intersection of `supports` nearest `seed`.
fn intersection_near(
    ctx: &DecodeContext<'_>,
    supports: [&SurfaceGeometry; 2],
    seed: Point3,
    beside: Point3,
) -> Result<Option<(Point3, Vector3)>, CodecError> {
    match cadmpeg_ir::eval::surface_intersection_point_near(ctx.into(), supports, seed, beside) {
        Ok(near) => Ok(near),
        Err(EvaluationFailure::ResourceLimit(limit)) => Err(limit.into()),
        Err(_) => Ok(None),
    }
}

/// The points of a march along an intersection, with the arc length to each.
struct Way {
    points: Vec<Point3>,
    tangents: Vec<Option<Vector3>>,
    lengths: Vec<f64>,
    at: (Point3, Vector3),
    length: f64,
    turn: f64,
}

impl Way {
    fn from_start(at: (Point3, Vector3)) -> Self {
        Self {
            points: vec![at.0],
            tangents: vec![Some(at.1)],
            lengths: vec![0.0],
            at,
            length: 0.0,
            turn: 0.0,
        }
    }

    fn extend(&mut self, (point, tangent): (Point3, Vector3)) {
        let (from, along) = self.at;
        let along_next = tangent.scale(1.0_f64.copysign(tangent.dot(along)));
        let turn = along.cross(along_next).norm().atan2(along.dot(along_next));
        self.turn += turn;
        self.length += from.distance(point) * (1.0 + turn * turn / 24.0);
        self.at = (point, along_next);
        self.points.push(point);
        self.tangents.push(Some(along_next));
        self.lengths.push(self.length);
    }

    fn passes(&self, sample: Point3) -> bool {
        self.points.windows(2).any(|pair| {
            pair[0].distance(sample) + sample.distance(pair[1]) <= 1.25 * pair[0].distance(pair[1])
        })
    }

    /// Whether a parameter interval of the length `range` is the arc length in
    /// native units or the angle of this way.
    fn spans(&self, range: f64) -> bool {
        (self.length / LEN_TO_MM - range).abs() <= EPS_ARC_MATCH * range
            || (self.turn - range).abs() <= EPS_ARC_MATCH
    }
}

enum March {
    Arrived(Way),
    /// The intersection stops before the end of the span.
    Ended,
    Undecided,
}

/// Follow the intersection from `start` along its tangent until `end`.
fn march_way(
    near: impl Fn(Point3) -> Result<Option<(Point3, Vector3)>, CodecError>,
    start: (Point3, Vector3),
    end: (Point3, Vector3),
    tol: f64,
) -> Result<March, CodecError> {
    let chord = start.0.distance(end.0);
    let even_step = (chord / 24.0).max(tol * 2.0);
    let mut step = even_step;
    let mut way = Way::from_start(start);
    for _ in 0..MARCH_MAX_STEPS {
        let (point, tangent) = way.at;
        let to_end = end.0.vector_from(point);
        let rem = to_end.norm();
        if rem <= step * 1.25 && (to_end.dot(tangent) > 0.0 || (rem <= tol && way.points.len() > 1))
        {
            if rem > step * 0.5 {
                if let Some(middle) = near(point.translated(to_end, 0.5))? {
                    way.extend(middle);
                }
            }
            way.extend(end);
            return Ok(March::Arrived(way));
        }
        let ahead = point.translated(tangent, step.min(rem * 0.5).max(tol));
        let next = near(ahead)?.filter(|next| point.distance(next.0) > EPS_STEP_LEN_MIN);
        let Some(next) = next else {
            if step <= even_step {
                return Ok(March::Ended);
            }
            step = (step * 0.5).max(even_step);
            continue;
        };
        let turned = way.turn;
        way.extend(next);
        if next.0.distance(start.0) > MARCH_REACH_MM {
            return Ok(March::Ended);
        }
        if way.length > chord * MARCH_EVEN_CHORDS {
            let turned = way.turn - turned;
            if turned < MARCH_STEP_TURNS[0] {
                step *= 1.5;
            } else if turned > MARCH_STEP_TURNS[1] {
                step = (step * 0.5).max(even_step);
            }
        }
    }
    Ok(March::Undecided)
}

/// The curve of the intersection of `supports` over `span`. A closed
/// intersection leads from one end to the other in two ways: `mid_hint`, or else
/// the length of the parameter interval, tells which one the edge has. Where
/// neither does, the edge has the shorter one.
fn march_surface_intersection(
    ctx: &DecodeContext<'_>,
    supports: [&SurfaceGeometry; 2],
    span: CurveSpan,
    mid_hint: Option<Point3>,
) -> Result<Option<(NurbsCurve, f64, WayRound)>, CodecError> {
    let CurveSpan {
        domain,
        p_lo,
        p_hi,
        tol,
    } = span;
    let near = |seed| intersection_near(ctx, supports, seed, span.middle());
    let (Some(start), Some(end)) = (near(p_lo)?, near(p_hi)?) else {
        return Ok(None);
    };
    let chord = end.0.vector_from(start.0);
    if start.0.distance(p_lo) > tol
        || end.0.distance(p_hi) > tol
        || !chord.norm().is_finite()
        || chord.norm() <= EPS_STEP_LEN_MIN
    {
        return Ok(None);
    }
    let toward_end = start.1.scale(1.0_f64.copysign(chord.dot(start.1)));
    let mut arrived = Vec::with_capacity(2);
    let mut other_ways_end = true;
    for along in [toward_end, toward_end.scale(-1.0)] {
        match march_way(near, (start.0, along), end, tol)? {
            March::Arrived(way) => {
                arrived.push(way);
                if mid_hint.is_some_and(|sample| arrived[arrived.len() - 1].passes(sample)) {
                    break;
                }
            }
            March::Ended => {}
            March::Undecided => other_ways_end = false,
        }
    }
    let range = domain[1] - domain[0];
    let stated = |way: &Way| mid_hint.map_or_else(|| way.spans(range), |sample| way.passes(sample));
    let is_only_way = arrived.len() == 1 && other_ways_end && mid_hint.is_none();
    let mut stated_ways = arrived.iter().filter(|way| stated(way));
    let (way, round) = if let (Some(way), None) = (stated_ways.next(), stated_ways.next()) {
        (way, WayRound::Stated)
    } else {
        let shorter = arrived
            .iter()
            .min_by(|first, second| first.length.total_cmp(&second.length));
        let Some(way) = shorter else {
            return Ok(None);
        };
        let round = if is_only_way {
            WayRound::Stated
        } else {
            WayRound::Assumed
        };
        (way, round)
    };
    let params: Vec<f64> = way
        .lengths
        .iter()
        .map(|&length| domain[0] + range * (length / way.length))
        .collect();
    let Some(curve) = build_cubic_hermite_nurbs(&params, &way.points, &way.tangents) else {
        return Ok(None);
    };
    let residual = measure_curve_residual(ctx, &curve, &params, |_, point| {
        Ok(near(point)?.map(|(nearest, _)| point.distance(nearest)))
    })?;
    Ok(residual
        .filter(|residual| *residual <= tol.max(EPS_MARCH_RESIDUAL_MAX))
        .map(|residual| (curve, residual, round)))
}

fn build_cubic_hermite_nurbs(
    params: &[f64],
    points: &[Point3],
    tangents: &[Option<Vector3>],
) -> Option<NurbsCurve> {
    let n = points.len();
    if n < 2 || params.len() != n || tangents.len() != n {
        return None;
    }
    if n == 2 {
        return exact_line_nurbs(points[0], points[1], [params[0], params[1]]);
    }
    let mut derivs = Vec::with_capacity(n);
    for i in 0..n {
        let raw = if i == 0 {
            let h = params[1] - params[0];
            if h <= 0.0 {
                return None;
            }
            Vector3::new(
                (points[1].x - points[0].x) / h,
                (points[1].y - points[0].y) / h,
                (points[1].z - points[0].z) / h,
            )
        } else if i + 1 == n {
            let h = params[n - 1] - params[n - 2];
            if h <= 0.0 {
                return None;
            }
            Vector3::new(
                (points[n - 1].x - points[n - 2].x) / h,
                (points[n - 1].y - points[n - 2].y) / h,
                (points[n - 1].z - points[n - 2].z) / h,
            )
        } else {
            let h0 = params[i] - params[i - 1];
            let h1 = params[i + 1] - params[i];
            if h0 <= 0.0 || h1 <= 0.0 {
                return None;
            }
            let d0 = Vector3::new(
                (points[i].x - points[i - 1].x) / h0,
                (points[i].y - points[i - 1].y) / h0,
                (points[i].z - points[i - 1].z) / h0,
            );
            let d1 = Vector3::new(
                (points[i + 1].x - points[i].x) / h1,
                (points[i + 1].y - points[i].y) / h1,
                (points[i + 1].z - points[i].z) / h1,
            );
            let w0 = h1 / (h0 + h1);
            let w1 = h0 / (h0 + h1);
            Vector3::new(
                w0 * d0.x + w1 * d1.x,
                w0 * d0.y + w1 * d1.y,
                w0 * d0.z + w1 * d1.z,
            )
        };
        let d = if let Some(unit_tan) = tangents[i] {
            let along = raw.dot(unit_tan);
            let speed = along.abs().max(raw.norm() * 0.5);
            unit_tan.scale(speed.copysign(along))
        } else {
            raw
        };
        derivs.push(d);
    }
    let m = n - 1;
    let mut poles = Vec::with_capacity(3 * m + 1);
    let mut knots = Vec::with_capacity(3 * m + 5);
    knots.extend_from_slice(&[params[0], params[0], params[0], params[0]]);
    poles.push(points[0]);
    for i in 0..m {
        let h = params[i + 1] - params[i];
        if !h.is_finite() || h <= 0.0 {
            return None;
        }
        let s = h / 3.0;
        poles.push(Point3::new(
            points[i].x + s * derivs[i].x,
            points[i].y + s * derivs[i].y,
            points[i].z + s * derivs[i].z,
        ));
        poles.push(Point3::new(
            points[i + 1].x - s * derivs[i + 1].x,
            points[i + 1].y - s * derivs[i + 1].y,
            points[i + 1].z - s * derivs[i + 1].z,
        ));
        poles.push(points[i + 1]);
        let mult = if i + 1 == m { 4 } else { 3 };
        for _ in 0..mult {
            knots.push(params[i + 1]);
        }
    }
    NurbsCurve::new(3, knots, NurbsPoles3::Polynomial { points: poles }, false).ok()
}

fn measure_curve_residual(
    ctx: &DecodeContext<'_>,
    curve: &NurbsCurve,
    params: &[f64],
    distance: impl Fn(f64, Point3) -> Result<Option<f64>, CodecError>,
) -> Result<Option<f64>, CodecError> {
    let admission: EvaluationAdmission<'_, '_> = ctx.into();
    let solved = SolvedCurveGeometry::Nurbs(curve.clone());
    let mut max_err = 0.0_f64;
    for pair in params.windows(2) {
        let t_mid = pair[0].midpoint(pair[1]);
        let pt = match cadmpeg_ir::eval::decode::curve_point_solved(admission, &solved, t_mid) {
            Ok(pt) => pt.get(),
            Err(EvaluationFailure::ResourceLimit(limit)) => return Err(limit.into()),
            Err(_) => return Ok(None),
        };
        let Some(d) = distance(t_mid, pt)? else {
            return Ok(None);
        };
        max_err = max_err.max(d);
    }
    Ok(Some(max_err))
}

fn farthest_support_distance(
    ctx: &DecodeContext<'_>,
    point: Point3,
    supports: [&SurfaceGeometry; 2],
) -> Result<Option<f64>, CodecError> {
    let mut farthest = 0.0_f64;
    for surface in supports {
        let Some(d) = point_surface_distance(ctx, point, surface)? else {
            return Ok(None);
        };
        farthest = farthest.max(d);
    }
    Ok(Some(farthest))
}

fn verify_candidate(
    ctx: &DecodeContext<'_>,
    curve: &NurbsCurve,
    uses: &[EdgeUseContext],
    surfaces: &[&SurfaceGeometry],
    tol: f64,
) -> Result<bool, CodecError> {
    let admission: EvaluationAdmission<'_, '_> = ctx.into();
    let mut reversed = curve.clone();
    reversed.reverse_parameterization();
    let solved_fwd = SolvedCurveGeometry::Nurbs(curve.clone());
    let solved_rev = SolvedCurveGeometry::Nurbs(reversed);
    for u in uses {
        let (Some(range), Some(start), Some(end)) = (u.raw_range, u.start, u.end) else {
            return Ok(false);
        };
        let solved = match u.sense {
            Sense::Forward => &solved_fwd,
            Sense::Reversed => &solved_rev,
        };
        let eval_pt = |t: f64| -> Result<Option<Point3>, CodecError> {
            match cadmpeg_ir::eval::decode::curve_point_solved(admission, solved, t) {
                Ok(pt) => Ok(Some(pt.get())),
                Err(EvaluationFailure::ResourceLimit(limit)) => Err(limit.into()),
                Err(_) => Ok(None),
            }
        };
        let (Some(at_start), Some(at_end)) = (eval_pt(range[0])?, eval_pt(range[1])?) else {
            return Ok(false);
        };
        if at_start.distance(start) > tol || at_end.distance(end) > tol {
            return Ok(false);
        }
        if !surfaces.is_empty() {
            for frac in [0.25, 0.5, 0.75] {
                let t = range[0] + (range[1] - range[0]) * frac;
                let Some(mid) = eval_pt(t)? else {
                    return Ok(false);
                };
                for &surf in surfaces {
                    let Some(d) = point_surface_distance(ctx, mid, surf)? else {
                        return Ok(false);
                    };
                    if d > tol {
                        return Ok(false);
                    }
                }
            }
        }
    }
    Ok(true)
}

fn point_surface_distance(
    ctx: &DecodeContext<'_>,
    point: Point3,
    surface: &SurfaceGeometry,
) -> Result<Option<f64>, CodecError> {
    let Some(solved) = surface.solved() else {
        return Ok(None);
    };
    let SolvedSurfaceGeometry::Nurbs(nurbs) = solved else {
        return Ok(solved.signed_distance(point).map(f64::abs));
    };
    let foot =
        cadmpeg_ir::eval::nurbs_surface_parameter_and_point_near_point(ctx, nurbs, point, None)?;
    Ok(foot.map(|(_, foot)| foot.get().distance(point)))
}

#[cfg(test)]
mod tests {
    use super::{
        build_cubic_hermite_nurbs, farthest_support_distance, intersection_near,
        march_surface_intersection, plane_plane_intersection, plane_sphere_intersection, CurveSpan,
        WayRound,
    };
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
    use cadmpeg_ir::geometry::analytic::{PlaneSurface, SphereSurface, TorusSurface};
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
    use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};
    use std::f64::consts::{FRAC_PI_2, PI, TAU};

    /// Planes a few arc seconds apart still have an exact line, here far from
    /// the origin of the coordinates.
    #[test]
    fn two_planes_that_are_almost_parallel_give_their_line() {
        let at = |y| Point3::new(400.0, y, 7.0);
        let plane = |tilt: f64| {
            let normal = Vector3::new(tilt.sin(), 0.0, tilt.cos());
            PlaneSurface::try_new(at(-50.0), normal, Vector3::new(0.0, 1.0, 0.0)).unwrap()
        };
        let span = CurveSpan {
            domain: [0.0, 1.0],
            p_lo: at(2.0),
            p_hi: at(9.0),
            tol: 1.0e-3,
        };
        let line = plane_plane_intersection(&plane(0.0), &plane(5.0e-6), span).unwrap();
        for (pole, y) in line.control_points().into_iter().zip([2.0, 9.0]) {
            assert!(pole.get().distance(at(y)) < 1.0e-6);
        }
        assert!(plane_plane_intersection(&plane(0.0), &plane(0.0), span).is_none());
    }

    #[test]
    fn a_fitted_curve_does_not_depend_on_the_side_of_the_tangents() {
        let params = [0.0, 0.5, 1.0, 1.5];
        let points = params.map(|t: f64| Point3::new(t.cos(), t.sin(), 0.0));
        let along = params.map(|t| Some(Vector3::new(-t.sin(), t.cos(), 0.0)));
        let against = along.map(|tangent| tangent.map(|tangent| tangent.scale(-1.0)));
        let forward = build_cubic_hermite_nurbs(&params, &points, &along).expect("fitted curve");
        let backward = build_cubic_hermite_nurbs(&params, &points, &against).expect("fitted curve");
        assert_eq!(forward, backward);
    }

    fn with_context<T>(body: impl FnOnce(&DecodeContext<'_>) -> T) -> T {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        body(&DecodeContext::new(&arena, &policy, DecodeDepth::Design))
    }

    /// A ring with the radii 10 and 2 on the plane `z = 0`.
    fn ring() -> SurfaceGeometry {
        let up = Vector3::new(0.0, 0.0, 1.0);
        let along = Vector3::new(1.0, 0.0, 0.0);
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
            TorusSurface::try_new(Point3::new(0.0, 0.0, 2.0), up, along, 10.0, 2.0).unwrap(),
        ))
    }

    fn floor(height: f64) -> SurfaceGeometry {
        let up = Vector3::new(0.0, 0.0, 1.0);
        let along = Vector3::new(1.0, 0.0, 0.0);
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(Point3::new(0.0, 0.0, height), up, along).unwrap(),
        ))
    }

    /// A flat patch over `x` and over `y` from -20 to 20.
    fn patch(x: [f64; 2], height: f64) -> SurfaceGeometry {
        let y = [-20.0, 20.0];
        let axis = |over: [f64; 2]| {
            NurbsSurfaceAxis::new(1, vec![over[0], over[0], over[1], over[1]], false)
        };
        let rows = x.map(|x| y.map(|y| Point3::new(x, y, height)).to_vec());
        let poles = NurbsPoleGrid::Polynomial {
            rows: rows.to_vec(),
        };
        let patch = NurbsSurface::new(axis(x), axis(y), poles, false).unwrap();
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(patch))
    }

    /// Radius of the outer circle in which the ring meets the plane at `height`.
    fn circle_radius(height: f64) -> f64 {
        10.0 + (4.0 - (height - 2.0).powi(2)).sqrt()
    }

    /// Marches from `ends[0]` to `ends[1]` on that circle. Gives the angle of the
    /// middle of the curve, after a check of the curve against the circle, and
    /// what tells the way.
    fn marched_middle(
        base: &SurfaceGeometry,
        height: f64,
        ends: [f64; 2],
        range: f64,
        middle: Option<f64>,
    ) -> (f64, WayRound) {
        let radius = circle_radius(height);
        let on = |angle: f64| Point3::new(radius * angle.cos(), radius * angle.sin(), height);
        let span = CurveSpan {
            domain: [0.0, range],
            p_lo: on(ends[0]),
            p_hi: on(ends[1]),
            tol: 1.0e-3,
        };
        with_context(|ctx| {
            let supports = [base, &ring()];
            let marched = march_surface_intersection(ctx, supports, span, middle.map(on)).unwrap();
            let (curve, residual, way) = marched.unwrap();
            let solved = SolvedCurveGeometry::Nurbs(curve);
            let at = |step: u32| {
                let parameter = range * f64::from(step) / 400.0;
                cadmpeg_ir::eval::decode::curve_point_solved(ctx, &solved, parameter)
                    .unwrap()
                    .get()
            };
            let aside = (0..=400)
                .map(|step| (at(step).x.hypot(at(step).y) - radius).abs())
                .fold(0.0, f64::max);
            assert!(
                aside <= residual + 1.0e-4,
                "{aside} mm off, {residual} stated"
            );
            let middle = at(200).y.atan2(at(200).x).rem_euclid(TAU);
            (middle, way)
        })
    }

    const TOUCHING: f64 = 0.0;
    const CROSSING: f64 = 1.0;

    fn assert_middle(found: (f64, WayRound), middle: f64, way: WayRound) {
        assert!(
            (found.0 - middle).abs() < 1.0e-3,
            "{} is not {middle}",
            found.0
        );
        assert_eq!(found.1, way);
    }

    #[test]
    fn a_march_round_a_closed_intersection_takes_the_way_of_the_middle_sample() {
        for height in [TOUCHING, CROSSING] {
            for turn in [FRAC_PI_2, PI, 1.5 * PI] {
                let middle = 0.5 * turn;
                let found = marched_middle(&floor(height), height, [0.0, turn], 1.0, Some(middle));
                assert_middle(found, middle, WayRound::Stated);
            }
        }
    }

    #[test]
    fn a_march_round_a_closed_intersection_takes_the_way_of_the_parameter_interval() {
        for height in [TOUCHING, CROSSING] {
            for turn in [FRAC_PI_2, 1.5 * PI] {
                let centimetres = turn * circle_radius(height) / 10.0;
                for range in [turn, centimetres] {
                    let found = marched_middle(&floor(height), height, [0.0, turn], range, None);
                    assert_middle(found, 0.5 * turn, WayRound::Stated);
                }
            }
        }
    }

    #[test]
    fn a_march_round_a_closed_intersection_assumes_the_shorter_way_where_nothing_tells() {
        for height in [TOUCHING, CROSSING] {
            for (turn, range, middle) in [
                (0.02, 5.0, 0.01),
                (FRAC_PI_2, 1.0, 0.25 * PI),
                (1.5 * PI, 1.0, 1.75 * PI),
            ] {
                let found = marched_middle(&floor(height), height, [0.0, turn], range, None);
                assert_middle(found, middle, WayRound::Assumed);
            }
            let (_, way) = marched_middle(&floor(height), height, [0.0, PI], PI, None);
            assert_eq!(way, WayRound::Assumed);
            let elsewhere = Some(0.75 * PI);
            let found = marched_middle(
                &patch([-1.0, 20.0], height),
                height,
                [0.0, 1.0],
                9.0,
                elsewhere,
            );
            assert_middle(found, 0.5, WayRound::Assumed);
        }
    }

    #[test]
    fn a_march_takes_the_only_way_that_stays_on_both_surfaces() {
        let third = PI / 3.0;
        for height in [TOUCHING, CROSSING] {
            let left = patch([-20.0, 7.0], height);
            let far = marched_middle(&left, height, [third, 5.0 * third], 1.0, None);
            assert_middle(far, PI, WayRound::Stated);
            let right = patch([-7.0, 20.0], height);
            let near = marched_middle(&right, height, [0.0, third], 1.0, None);
            assert_middle(near, 0.5 * third, WayRound::Stated);
        }
    }

    #[test]
    fn a_circular_section_assumes_the_shorter_arc_where_nothing_tells() {
        let up = Vector3::new(0.0, 0.0, 1.0);
        let along = Vector3::new(1.0, 0.0, 0.0);
        let center = Point3::new(0.0, 0.0, 0.0);
        let plane = PlaneSurface::try_new(center, up, along).unwrap();
        let sphere = SphereSurface::try_new(center, up, along, 10.0).unwrap();
        let on = |angle: f64| Point3::new(10.0 * angle.cos(), 10.0 * angle.sin(), 0.0);
        for (turn, range, sample, middle, way) in [
            (1.5 * PI, 1.5 * PI, None, 0.75 * PI, WayRound::Stated),
            (1.5 * PI, 1.0, Some(0.75 * PI), 0.75 * PI, WayRound::Stated),
            (1.5 * PI, 1.0, None, 1.75 * PI, WayRound::Assumed),
            (FRAC_PI_2, 1.0, None, 0.25 * PI, WayRound::Assumed),
            (TAU, TAU, None, PI, WayRound::Assumed),
        ] {
            let span = CurveSpan {
                domain: [0.0, range],
                p_lo: on(0.0),
                p_hi: if turn == TAU { on(0.0) } else { on(turn) },
                tol: 1.0e-3,
            };
            let (curve, found) =
                plane_sphere_intersection(&plane, &sphere, span, sample.map(on)).unwrap();
            assert_eq!(found, way, "{turn} {range}");
            let solved = SolvedCurveGeometry::Nurbs(curve);
            let at = with_context(|ctx| {
                cadmpeg_ir::eval::decode::curve_point_solved(ctx, &solved, 0.5 * range)
                    .unwrap()
                    .get()
            });
            assert!(at.distance(on(middle)) < 1.0e-6, "{turn} {range}: {at:?}");
        }
    }

    #[test]
    fn a_point_beside_a_contact_is_as_far_from_it_as_it_is_aside() {
        let supports = [&floor(0.0), &ring()];
        let beside = Point3::new(10.02, 0.0, 0.0);
        with_context(|ctx| {
            let (contact, _) = intersection_near(ctx, supports, beside, beside)
                .unwrap()
                .unwrap();
            assert!((contact.distance(beside) - 0.02).abs() < 1.0e-4);
            let off = farthest_support_distance(ctx, beside, supports)
                .unwrap()
                .unwrap();
            assert!(off < 2.0e-4);
        });
    }
}
