// SPDX-License-Identifier: Apache-2.0
//! Recover 3D curve carriers for procedural `intcurve` edges that store no
//! inline B-spline cache.

use super::super::emit::{edge_tolerance, evaluated_vertex_tolerance};
use super::super::geometry::collect_carrier;
use crate::nurbs::proc_curve::{
    analytic_surface_isoline_along, conic_edge_arc, exact_line_nurbs, CachelessCurveSupports,
};
use crate::nurbs::reader::millimetres;
use crate::nurbs::reader::LEN_TO_MM;
use crate::sab::{Record, Token};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::EvaluationFailure;
use cadmpeg_ir::geometry::analytic::{ConeSurface, CylinderSurface, PlaneSurface, SphereSurface};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::Sense;

const EPS_ANALYTIC_PARALLEL: f64 = 1.0e-10;
const EPS_ARC_MATCH: f64 = 1.0e-3;
const EPS_DOMAIN_SLACK: f64 = 1.0e-7;
const EPS_CLOSED_LOOP: f64 = 1.0e-12;
const EPS_STEP_LEN_MIN: f64 = 1.0e-12;
const EPS_MARCH_RESIDUAL_MAX: f64 = 1.0e-2;
const MIN_ENDPOINT_TOL_MM: f64 = 1.0e-3;
const MARCH_MAX_STEPS: usize = 128;
const PCURVE_FIT_SAMPLES: usize = 33;

/// One edge use referencing an uncached curve record.
pub(super) struct EdgeUseContext {
    pub(super) start: Option<Point3>,
    pub(super) end: Option<Point3>,
    pub(super) raw_range: Option<[f64; 2]>,
    pub(super) sense: Sense,
    pub(super) tolerance: f64,
    pub(super) adjacent_surfaces: Vec<i64>,
    pub(super) coedge_pcurves: Vec<(i64, PcurveNurbs)>,
}

/// Outcome of attempting to recover a cacheless procedural `intcurve`.
pub(super) enum RecoveredCurve {
    /// Exact analytic curve (or exact pcurve isoline on an analytic surface),
    /// with zero geometric approximation beyond input tolerances.
    Exact(NurbsCurve),
    /// Fitted cubic B-spline approximation with maximum verified residual.
    Approximated {
        curve: NurbsCurve,
        max_residual: f64,
    },
}

/// Forward-parameter interval, endpoint positions, and matching tolerance.
#[derive(Clone, Copy)]
struct CurveSpan {
    domain: [f64; 2],
    p_lo: Point3,
    p_hi: Point3,
    tol: f64,
}

/// Center and conjugate semi-axes of a conic section.
#[derive(Clone, Copy)]
struct ConicBasis {
    center: Point3,
    major: Vector3,
    minor: Vector3,
}

/// Read an edge's vertex coordinates (in mm) and combined vertex/edge tolerance.
pub(super) fn edge_endpoints_and_tolerance<'r>(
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

/// Read an edge's native parameter bounds `(t_start, t_end)`.
pub(super) fn edge_raw_range(edge: &Record) -> Option<[f64; 2]> {
    match (edge.chunk(4), edge.chunk(6)) {
        (Some(Token::Double(a)), Some(Token::Double(b)))
            if a.is_finite() && b.is_finite() && a != b =>
        {
            Some([*a, *b])
        }
        _ => None,
    }
}

/// Attempt to recover a 3D `NurbsCurve` carrier for a cacheless procedural
/// `intcurve` shared by `uses`.
pub(super) fn recover_cacheless_intcurve(
    ctx: &DecodeContext<'_>,
    record_reversed: bool,
    embedded: Option<&CachelessCurveSupports>,
    surface_geo: &super::super::FastMap<i64, SurfaceGeometry>,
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
    // Parameter interval in forward-carrier parameterization (before
    // `emit_carrier_curve` negates reversed-edge carriers).
    let (forward_domain, p_lo, p_hi) =
        forward_domain_and_endpoints(range, primary.sense, start, end);
    let Some((forward_domain, p_lo, p_hi)) = Some((forward_domain, p_lo, p_hi))
        .filter(|(d, _, _)| d[0].is_finite() && d[1].is_finite() && d[0] < d[1])
    else {
        return Ok(None);
    };

    // Candidate surface pairs: first embedded supports from the intcurve record,
    // then pairs of distinct adjacent face surfaces on the primary edge.
    let mut surface_pairs: Vec<[&SurfaceGeometry; 2]> = Vec::new();
    if let Some(emb) = embedded {
        if let [Some(s0), Some(s1)] = [&emb.surfaces[0], &emb.surfaces[1]] {
            surface_pairs.push([s0, s1]);
        }
    }
    let adj_surfaces: Vec<&SurfaceGeometry> = primary
        .adjacent_surfaces
        .iter()
        .filter_map(|si| surface_geo.get(si))
        .collect();
    for i in 0..adj_surfaces.len() {
        for j in (i + 1)..adj_surfaces.len() {
            surface_pairs.push([adj_surfaces[i], adj_surfaces[j]]);
        }
    }

    // Collect candidate `(surface, pcurve, is_intcurve_pcurve)` sources for
    // exact isoline / midpoint disambiguation / pcurve fitting.
    let mut pcurve_sources: Vec<(&SurfaceGeometry, &PcurveNurbs, bool)> = Vec::new();
    if let Some(emb) = embedded {
        for slot in 0..2 {
            if let (Some(s), Some(pc)) = (&emb.surfaces[slot], &emb.pcurves[slot]) {
                pcurve_sources.push((s, pc, true));
            }
        }
    }
    for (fi, pc) in &primary.coedge_pcurves {
        if let Some(s) = surface_geo.get(fi) {
            pcurve_sources.push((s, pc, false));
        }
    }

    // Strategy 1A: single support + linear/isoline pcurve in the intcurve record.
    for &(surf, pcurve, from_intcurve) in &pcurve_sources {
        if let SurfaceGeometry::Solved(solved) = surf {
            if let Some(mut curve) = analytic_surface_isoline_along(solved, pcurve) {
                if (from_intcurve && record_reversed)
                    || (!from_intcurve && primary.sense == Sense::Reversed)
                {
                    curve.reverse_parameterization();
                }
                if verify_candidate(ctx, &curve, uses, &[], primary.tolerance)? {
                    return Ok(Some(RecoveredCurve::Exact(curve)));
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
    // Optional interior hint from a valid pcurve at midpoint `(t_lo + t_hi)/2`.
    let mid_hint = midpoint_hint(ctx, &pcurve_sources, span, record_reversed, primary.sense)?;

    // Strategy 1B: exact analytic surface-surface intersection.
    for &[s0, s1] in &surface_pairs {
        if let Some(curve) = exact_analytic_ssi(s0, s1, span, mid_hint) {
            if verify_candidate(ctx, &curve, uses, &[s0, s1], primary.tolerance)? {
                return Ok(Some(RecoveredCurve::Exact(curve)));
            }
        }
    }

    // Strategy 2: evaluate a matching support + pcurve (refined onto `s0 ∩ s1`
    // if a surface pair is available) and fit a cubic NURBS curve.
    for &(surf, pcurve, from_intcurve) in &pcurve_sources {
        if let Some((curve, residual)) = fit_from_pcurve(
            ctx,
            surf,
            pcurve,
            (from_intcurve && record_reversed)
                || (!from_intcurve && primary.sense == Sense::Reversed),
            surface_pairs.first().copied(),
            span,
        )? {
            if verify_candidate(
                ctx,
                &curve,
                uses,
                surface_pairs.first().map_or(&[][..], |p| &p[..]),
                primary.tolerance.max(residual),
            )? {
                return Ok(Some(RecoveredCurve::Approximated {
                    curve,
                    max_residual: residual,
                }));
            }
        }
    }

    // Strategy 3: general surface-surface intersection marching between `p_lo`
    // and `p_hi`.
    for &[s0, s1] in &surface_pairs {
        if let Some((curve, residual)) = march_surface_intersection(ctx, [s0, s1], span)? {
            if verify_candidate(
                ctx,
                &curve,
                uses,
                &[s0, s1],
                primary.tolerance.max(residual),
            )? {
                return Ok(Some(RecoveredCurve::Approximated {
                    curve,
                    max_residual: residual,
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
        let Some([k0, k1]) = cadmpeg_ir::eval::nurbs_pcurve_parameter_domain(
            pcurve.degree(),
            pcurve.knots(),
            pcurve.pole_rows().count(),
        )
        .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints) else {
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
) -> Option<NurbsCurve> {
    let (SurfaceGeometry::Solved(g0), SurfaceGeometry::Solved(g1)) = (s0, s1) else {
        return None;
    };
    match (g0, g1) {
        (SolvedSurfaceGeometry::Plane(a), SolvedSurfaceGeometry::Plane(b)) => {
            plane_plane_line(a, b, span.p_lo, span.p_hi, span.domain, span.tol)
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

fn plane_plane_line(
    a: &PlaneSurface,
    b: &PlaneSurface,
    p_lo: Point3,
    p_hi: Point3,
    domain: [f64; 2],
    tol: f64,
) -> Option<NurbsCurve> {
    let n1 = *a.frame().axis().as_raw();
    let n2 = *b.frame().axis().as_raw();
    let dir = n1.cross(n2);
    let len = dir.norm();
    if !len.is_finite() || len <= EPS_ANALYTIC_PARALLEL {
        return None;
    }
    let dir_unit = dir.scale(1.0 / len);
    let o1 = a.origin().get();
    let o2 = b.origin().get();
    let project = |p: Point3| {
        let d1 = Vector3::new(p.x - o1.x, p.y - o1.y, p.z - o1.z).dot(n1);
        let d2 = Vector3::new(p.x - o2.x, p.y - o2.y, p.z - o2.z).dot(n2);
        // Solve p' = p + alpha * n1 + beta * n2 so (p' - o1).n1 = 0 and (p' - o2).n2 = 0.
        let dot12 = n1.dot(n2);
        let denom = 1.0 - dot12 * dot12;
        if denom.abs() <= EPS_ANALYTIC_PARALLEL {
            return None;
        }
        let alpha = (-d1 + dot12 * d2) / denom;
        let beta = (dot12 * d1 - d2) / denom;
        let q = Point3::new(
            p.x + alpha * n1.x + beta * n2.x,
            p.y + alpha * n1.y + beta * n2.y,
            p.z + alpha * n1.z + beta * n2.z,
        );
        (q.distance(p) <= tol).then_some(q)
    };
    let q_lo = project(p_lo)?;
    let q_hi = project(p_hi)?;
    if dir_unit.norm() <= 0.0 {
        return None;
    }
    exact_line_nurbs(q_lo, q_hi, domain)
}

fn plane_cylinder_intersection(
    plane: &PlaneSurface,
    cyl: &CylinderSurface,
    span: CurveSpan,
    mid_hint: Option<Point3>,
) -> Option<NurbsCurve> {
    let n = *plane.frame().axis().as_raw();
    let o_p = plane.origin().get();
    let axis = *cyl.frame().axis().as_raw();
    let o_c = cyl.origin().get();
    let r = cyl.radius().get();
    let cos_a = n.dot(axis);
    let perp = Vector3::new(
        n.x - cos_a * axis.x,
        n.y - cos_a * axis.y,
        n.z - cos_a * axis.z,
    );
    let sin_a = perp.norm();
    let oc_op = Vector3::new(o_c.x - o_p.x, o_c.y - o_p.y, o_c.z - o_p.z);
    if sin_a <= EPS_ANALYTIC_PARALLEL {
        // Perpendicular plane ∩ cylinder -> circle.
        let z_plane = -oc_op.dot(n) / cos_a;
        let center = Point3::new(
            o_c.x + z_plane * axis.x,
            o_c.y + z_plane * axis.y,
            o_c.z + z_plane * axis.z,
        );
        let u_dir = *cyl.frame().reference().as_raw();
        let v_dir = axis.cross(u_dir);
        return conic_arc_from_endpoints(
            ConicBasis {
                center,
                major: u_dir.scale(r),
                minor: v_dir.scale(r),
            },
            span,
            mid_hint,
        );
    }
    if cos_a.abs() <= EPS_ANALYTIC_PARALLEL {
        // Parallel plane ∩ cylinder -> two rulings.
        let d = oc_op.dot(n);
        if d.abs() >= r {
            return None;
        }
        let offset_w = (r * r - d * d).sqrt();
        let perp_w = axis.cross(n);
        let candidates = [1.0, -1.0].map(|sign| {
            Point3::new(
                o_c.x - d * n.x + sign * offset_w * perp_w.x,
                o_c.y - d * n.y + sign * offset_w * perp_w.y,
                o_c.z - d * n.z + sign * offset_w * perp_w.z,
            )
        });
        for base in candidates {
            let proj = |p: Point3| {
                let t = Vector3::new(p.x - base.x, p.y - base.y, p.z - base.z).dot(axis);
                Point3::new(
                    base.x + t * axis.x,
                    base.y + t * axis.y,
                    base.z + t * axis.z,
                )
            };
            let q_lo = proj(span.p_lo);
            let q_hi = proj(span.p_hi);
            if q_lo.distance(span.p_lo) <= span.tol && q_hi.distance(span.p_hi) <= span.tol {
                return exact_line_nurbs(q_lo, q_hi, span.domain);
            }
        }
        return None;
    }
    // Oblique plane ∩ cylinder -> exact ellipse.
    let u_c = perp.scale(1.0 / sin_a);
    let v_c = axis.cross(u_c);
    let z0 = -oc_op.dot(n) / cos_a;
    let center = Point3::new(
        o_c.x + z0 * axis.x,
        o_c.y + z0 * axis.y,
        o_c.z + z0 * axis.z,
    );
    let slope = -r * sin_a / cos_a;
    let major = Vector3::new(
        r * u_c.x + slope * axis.x,
        r * u_c.y + slope * axis.y,
        r * u_c.z + slope * axis.z,
    );
    let minor = v_c.scale(r);
    conic_arc_from_endpoints(
        ConicBasis {
            center,
            major,
            minor,
        },
        span,
        mid_hint,
    )
}

fn plane_sphere_intersection(
    plane: &PlaneSurface,
    sphere: &SphereSurface,
    span: CurveSpan,
    mid_hint: Option<Point3>,
) -> Option<NurbsCurve> {
    let n = *plane.frame().axis().as_raw();
    let o_p = plane.origin().get();
    let center_s = sphere.center().get();
    let r = sphere.radius().get().abs();
    let d = Vector3::new(o_p.x - center_s.x, o_p.y - center_s.y, o_p.z - center_s.z).dot(n);
    if d.abs() >= r {
        return None;
    }
    let circle_r = (r * r - d * d).sqrt();
    let center = Point3::new(
        center_s.x + d * n.x,
        center_s.y + d * n.y,
        center_s.z + d * n.z,
    );
    let u_dir = cadmpeg_ir::geometry::derive_reference_direction(n);
    let v_dir = n.cross(u_dir);
    conic_arc_from_endpoints(
        ConicBasis {
            center,
            major: u_dir.scale(circle_r),
            minor: v_dir.scale(circle_r),
        },
        span,
        mid_hint,
    )
}

fn plane_cone_intersection(
    plane: &PlaneSurface,
    cone: &ConeSurface,
    span: CurveSpan,
    mid_hint: Option<Point3>,
) -> Option<NurbsCurve> {
    if (cone.ratio().get() - 1.0).abs() > EPS_ANALYTIC_PARALLEL {
        return None;
    }
    let half_angle = cone.half_angle().get();
    let tan_a = half_angle.tan();
    if !tan_a.is_finite() || tan_a <= EPS_ANALYTIC_PARALLEL {
        return None;
    }
    let n = *plane.frame().axis().as_raw();
    let o_p = plane.origin().get();
    let axis = *cone.frame().axis().as_raw();
    let o_c = cone.origin().get();
    let base_r = cone.radius().get();
    let cos_g = n.dot(axis);
    let perp = Vector3::new(
        n.x - cos_g * axis.x,
        n.y - cos_g * axis.y,
        n.z - cos_g * axis.z,
    );
    let sin_g = perp.norm();
    if sin_g <= EPS_ANALYTIC_PARALLEL {
        // Perpendicular plane ∩ circular cone -> circle.
        let z = Vector3::new(o_p.x - o_c.x, o_p.y - o_c.y, o_p.z - o_c.z).dot(axis);
        let r = base_r + z * tan_a;
        if r <= EPS_ANALYTIC_PARALLEL {
            return None;
        }
        let center = Point3::new(o_c.x + z * axis.x, o_c.y + z * axis.y, o_c.z + z * axis.z);
        let u_dir = *cone.frame().reference().as_raw();
        let v_dir = axis.cross(u_dir);
        return conic_arc_from_endpoints(
            ConicBasis {
                center,
                major: u_dir.scale(r),
                minor: v_dir.scale(r),
            },
            span,
            mid_hint,
        );
    }
    // Elliptical section iff |n . axis| > sin(half_angle).
    if cos_g.abs() <= half_angle.sin() + EPS_ANALYTIC_PARALLEL {
        return None;
    }
    let u_c = perp.scale(1.0 / sin_g);
    let v_c = axis.cross(u_c);
    let apex_offset = base_r / tan_a;
    let apex = Point3::new(
        o_c.x - apex_offset * axis.x,
        o_c.y - apex_offset * axis.y,
        o_c.z - apex_offset * axis.z,
    );
    let d = Vector3::new(o_p.x - apex.x, o_p.y - apex.y, o_p.z - apex.z).dot(n);
    let denom_plus = cos_g + tan_a * sin_g;
    let denom_minus = cos_g - tan_a * sin_g;
    if denom_plus.abs() <= EPS_ANALYTIC_PARALLEL || denom_minus.abs() <= EPS_ANALYTIC_PARALLEL {
        return None;
    }
    let z_plus = d / denom_plus;
    let z_minus = d / denom_minus;
    if z_plus * z_minus <= 0.0 {
        return None;
    }
    let p_plus = Point3::new(
        apex.x + z_plus * (axis.x + tan_a * u_c.x),
        apex.y + z_plus * (axis.y + tan_a * u_c.y),
        apex.z + z_plus * (axis.z + tan_a * u_c.z),
    );
    let p_minus = Point3::new(
        apex.x + z_minus * (axis.x - tan_a * u_c.x),
        apex.y + z_minus * (axis.y - tan_a * u_c.y),
        apex.z + z_minus * (axis.z - tan_a * u_c.z),
    );
    let center = Point3::new(
        p_plus.x.midpoint(p_minus.x),
        p_plus.y.midpoint(p_minus.y),
        p_plus.z.midpoint(p_minus.z),
    );
    let major = Vector3::new(
        0.5 * (p_plus.x - p_minus.x),
        0.5 * (p_plus.y - p_minus.y),
        0.5 * (p_plus.z - p_minus.z),
    );
    let r_plus = (z_plus * tan_a).abs();
    let r_minus = (z_minus * tan_a).abs();
    let b_semi = (r_plus * r_minus).sqrt();
    let minor = v_c.scale(b_semi);
    conic_arc_from_endpoints(
        ConicBasis {
            center,
            major,
            minor,
        },
        span,
        mid_hint,
    )
}

fn conic_arc_from_endpoints(
    basis: ConicBasis,
    span: CurveSpan,
    mid_hint: Option<Point3>,
) -> Option<NurbsCurve> {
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
    let delta = if (delta_pos - std::f64::consts::TAU).abs() < EPS_CLOSED_LOOP {
        // Closed full loop: pick positive sweep unless midpoint hint specifies negative.
        if let Some(mid) = mid_hint {
            let tm = angle_of(mid)?;
            let dm = (tm - theta0).rem_euclid(std::f64::consts::TAU);
            if dm > std::f64::consts::PI {
                -std::f64::consts::TAU
            } else {
                std::f64::consts::TAU
            }
        } else {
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
        } else if delta_pos <= std::f64::consts::PI {
            delta_pos
        } else {
            delta_neg
        }
    };
    conic_edge_arc([theta0, theta0 + delta], span.domain)?
        .curve(center, major, minor)
        .ok()
}

fn fit_from_pcurve(
    ctx: &DecodeContext<'_>,
    surf: &SurfaceGeometry,
    pcurve: &PcurveNurbs,
    negate_parameter: bool,
    pair: Option<[&SurfaceGeometry; 2]>,
    span: CurveSpan,
) -> Result<Option<(NurbsCurve, f64)>, CodecError> {
    let CurveSpan {
        domain: forward_domain,
        p_lo,
        p_hi,
        tol,
    } = span;
    let admission: EvaluationAdmission<'_, '_> = ctx.into();
    let Some([k0, k1]) = cadmpeg_ir::eval::nurbs_pcurve_parameter_domain(
        pcurve.degree(),
        pcurve.knots(),
        pcurve.pole_rows().count(),
    )
    .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints) else {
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
    for i in 0..PCURVE_FIT_SAMPLES {
        let frac = f64::from(u32::try_from(i).unwrap_or(0)) / denom;
        let t = forward_domain[0] + (forward_domain[1] - forward_domain[0]) * frac;
        let u = map_t(t).clamp(k0, k1);
        let uv = match cadmpeg_ir::eval::decode::pcurve_uv(admission, &pgeom, u) {
            Ok(uv) => uv.get(),
            Err(EvaluationFailure::ResourceLimit(limit)) => return Err(limit.into()),
            Err(_) => return Ok(None),
        };
        let mut pt = match cadmpeg_ir::eval::decode::surface_point(admission, surf, uv.u, uv.v) {
            Ok(pt) => pt.get(),
            Err(EvaluationFailure::ResourceLimit(limit)) => return Err(limit.into()),
            Err(_) => return Ok(None),
        };
        let mut tan = None;
        if let Some(supports) = pair {
            match cadmpeg_ir::eval::surface_intersection_point_near(admission, supports, pt) {
                Ok(Some((refined, t_vec))) => {
                    pt = refined;
                    tan = Some(t_vec);
                }
                Ok(None) => {}
                Err(EvaluationFailure::ResourceLimit(limit)) => return Err(limit.into()),
                Err(_) => {}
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
    let residual = measure_curve_residual(ctx, &curve, pair, &params, &points)?;
    Ok(residual.map(|r| (curve, r)))
}

fn march_surface_intersection(
    ctx: &DecodeContext<'_>,
    supports: [&SurfaceGeometry; 2],
    span: CurveSpan,
) -> Result<Option<(NurbsCurve, f64)>, CodecError> {
    let CurveSpan {
        domain: forward_domain,
        p_lo,
        p_hi,
        tol,
    } = span;
    let admission: EvaluationAdmission<'_, '_> = ctx.into();
    let chord = p_lo.distance(p_hi);
    if !chord.is_finite() || chord <= EPS_STEP_LEN_MIN {
        return Ok(None);
    }
    let Some((start_pt, start_tan)) =
        (match cadmpeg_ir::eval::surface_intersection_point_near(admission, supports, p_lo) {
            Ok(res) => res,
            Err(EvaluationFailure::ResourceLimit(limit)) => return Err(limit.into()),
            Err(_) => None,
        })
    else {
        return Ok(None);
    };
    let Some((end_pt, _)) =
        (match cadmpeg_ir::eval::surface_intersection_point_near(admission, supports, p_hi) {
            Ok(res) => res,
            Err(EvaluationFailure::ResourceLimit(limit)) => return Err(limit.into()),
            Err(_) => None,
        })
    else {
        return Ok(None);
    };
    if start_pt.distance(p_lo) > tol || end_pt.distance(p_hi) > tol {
        return Ok(None);
    }
    let chord_dir = Vector3::new(
        end_pt.x - start_pt.x,
        end_pt.y - start_pt.y,
        end_pt.z - start_pt.z,
    );
    let first_sign = if chord_dir.dot(start_tan) >= 0.0 {
        1.0
    } else {
        -1.0
    };
    let step_len = (chord / 24.0).max(tol * 2.0);
    for sign in [first_sign, -first_sign] {
        let mut pts = vec![start_pt];
        let mut tans = vec![Some(start_tan.scale(sign))];
        let mut arc = vec![0.0];
        let mut cur = start_pt;
        let mut cur_tan = start_tan.scale(sign);
        let mut total_len = 0.0;
        let mut reached = false;
        for _ in 0..MARCH_MAX_STEPS {
            let rem = cur.distance(end_pt);
            if rem <= step_len * 1.25 {
                let to_end = Vector3::new(end_pt.x - cur.x, end_pt.y - cur.y, end_pt.z - cur.z);
                if to_end.dot(cur_tan) > 0.0 || rem <= tol {
                    // Sample one midpoint before snapping to end_pt for smooth cubic tangents.
                    if rem > step_len * 0.5 {
                        let mid_seed = Point3::new(
                            cur.x.midpoint(end_pt.x),
                            cur.y.midpoint(end_pt.y),
                            cur.z.midpoint(end_pt.z),
                        );
                        if let Ok(Some((mid_pt, mid_tan))) =
                            cadmpeg_ir::eval::surface_intersection_point_near(
                                admission, supports, mid_seed,
                            )
                        {
                            let oriented = if mid_tan.dot(cur_tan) >= 0.0 {
                                mid_tan
                            } else {
                                mid_tan.scale(-1.0)
                            };
                            total_len += cur.distance(mid_pt);
                            pts.push(mid_pt);
                            tans.push(Some(oriented));
                            arc.push(total_len);
                            cur = mid_pt;
                        }
                    }
                    total_len += cur.distance(end_pt);
                    pts.push(end_pt);
                    tans.push(None);
                    arc.push(total_len);
                    reached = true;
                    break;
                }
            }
            let h = step_len.min(rem * 0.5).max(tol);
            let seed = Point3::new(
                cur.x + h * cur_tan.x,
                cur.y + h * cur_tan.y,
                cur.z + h * cur_tan.z,
            );
            let next = match cadmpeg_ir::eval::surface_intersection_point_near(
                admission, supports, seed,
            ) {
                Ok(res) => res,
                Err(EvaluationFailure::ResourceLimit(limit)) => return Err(limit.into()),
                Err(_) => None,
            };
            let Some((next_pt, next_tan)) = next else {
                break;
            };
            let step_d = cur.distance(next_pt);
            if step_d <= EPS_STEP_LEN_MIN {
                break;
            }
            let oriented = if next_tan.dot(cur_tan) >= 0.0 {
                next_tan
            } else {
                next_tan.scale(-1.0)
            };
            total_len += step_d;
            if total_len > chord * 4.0 {
                break;
            }
            pts.push(next_pt);
            tans.push(Some(oriented));
            arc.push(total_len);
            cur = next_pt;
            cur_tan = oriented;
        }
        if !reached || total_len <= EPS_STEP_LEN_MIN {
            continue;
        }
        let params: Vec<f64> = arc
            .iter()
            .map(|&s| forward_domain[0] + (forward_domain[1] - forward_domain[0]) * (s / total_len))
            .collect();
        let Some(curve) = build_cubic_hermite_nurbs(&params, &pts, &tans) else {
            continue;
        };
        let Some(residual) = measure_curve_residual(ctx, &curve, Some(supports), &params, &pts)?
        else {
            continue;
        };
        if residual <= tol.max(EPS_MARCH_RESIDUAL_MAX) {
            return Ok(Some((curve, residual)));
        }
    }
    Ok(None)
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
    // Compute parameter-space derivative vectors `dP/dt` at each node.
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
            let speed = raw.dot(unit_tan).max(raw.norm() * 0.5);
            unit_tan.scale(speed)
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
    supports: Option<[&SurfaceGeometry; 2]>,
    params: &[f64],
    nodes: &[Point3],
) -> Result<Option<f64>, CodecError> {
    let admission: EvaluationAdmission<'_, '_> = ctx.into();
    let solved = SolvedCurveGeometry::Nurbs(curve.clone());
    let mut max_err = 0.0_f64;
    for (pair, node_pair) in params.windows(2).zip(nodes.windows(2)) {
        let t_mid = pair[0].midpoint(pair[1]);
        let pt = match cadmpeg_ir::eval::decode::curve_point_solved(admission, &solved, t_mid) {
            Ok(pt) => pt.get(),
            Err(EvaluationFailure::ResourceLimit(limit)) => return Err(limit.into()),
            Err(_) => return Ok(None),
        };
        if let Some(supports) = supports {
            for surf in supports {
                let d = point_surface_distance(ctx, pt, surf)?;
                let Some(d) = d else { return Ok(None) };
                max_err = max_err.max(d);
            }
        } else {
            let expected_mid = Point3::new(
                node_pair[0].x.midpoint(node_pair[1].x),
                node_pair[0].y.midpoint(node_pair[1].y),
                node_pair[0].z.midpoint(node_pair[1].z),
            );
            max_err = max_err.max(pt.distance(expected_mid));
        }
    }
    Ok(Some(max_err))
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
    let admission: EvaluationAdmission<'_, '_> = ctx.into();
    let Some(solved) = surface.solved() else {
        return Ok(None);
    };
    if let Some(uv) = cadmpeg_ir::eval::analytic_surface_parameters_solved(solved, point) {
        let uv = uv.get();
        return match cadmpeg_ir::eval::decode::surface_point(admission, surface, uv.u, uv.v) {
            Ok(foot) => Ok(Some(foot.get().distance(point))),
            Err(EvaluationFailure::ResourceLimit(limit)) => Err(limit.into()),
            Err(_) => Ok(None),
        };
    }
    if let SolvedSurfaceGeometry::Nurbs(nurbs) = solved {
        return match cadmpeg_ir::eval::nurbs_surface_parameter_and_point_near_point(
            ctx, nurbs, point, None,
        ) {
            Ok(Some((_, foot))) => Ok(Some(foot.get().distance(point))),
            Ok(None) => Ok(None),
            Err(limit) => Err(limit.into()),
        };
    }
    Ok(None)
}
