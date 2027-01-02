// SPDX-License-Identifier: Apache-2.0
//! Analytic and procedural 2D parameter-space curve (`Pcurve`) generation for
//! `IFCADVANCEDBREP` and CSG analytic B-rep faces.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::{PI, TAU};

use cadmpeg_ir::eval::analytic_surface_parameters_solved;
use cadmpeg_ir::geometry::nurbs::nurbs_domain_knots;
use cadmpeg_ir::geometry::pcurve::{
    HarmonicPcurve, LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs,
};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::PcurveId;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::numeric::planar::ellipse;
use cadmpeg_ir::topology::{PcurveUse, Sense};

use crate::geom_math::{cartesian_point_2d, direction_2d, dot, sub, Vec2, Vec3};
use crate::nurbs_eval::{
    bspline_basis, decode_ifc_nurbs_curve, eval_nurbs_curve_3d, eval_nurbs_surface_3d,
    find_knot_span, nurbs_curve_domain, CurveMeta,
};
use crate::parse::{EntityGraph, EntityRecord};

const UV_LINE_TOL: f64 = 1e-7;
const PCURVE_3D_TOL: f64 = 1e-3;
const POLE_RADIUS_TOL: f64 = 1e-9;
const MIN_PARAM_SPAN: f64 = 1e-12;
const MIN_DIR_LEN: f64 = 1e-12;
const MIN_DIR_LEN_SQ: f64 = 1e-24;
const GN_MAX_ITERS: usize = 24;
const GN_STEP_TOL_SQ: f64 = 1e-18;
const GN_FD_REL_STEP: f64 = 1e-5;
const GN_FD_MIN_STEP: f64 = 1e-9;
const GN_MIN_FD_SPAN: f64 = 1e-12;
const GN_DAMPING_LAMBDA: f64 = 1e-12;
const GN_MIN_DET: f64 = 1e-24;
const NURBS_GRID_STEPS: usize = 12;

/// Inputs describing one coedge sitting on a face surface for pcurve generation.
pub(crate) struct CoedgePcurveInput<'a> {
    pub(crate) pcurve_id: PcurveId,
    pub(crate) graph: &'a EntityGraph,
    pub(crate) length_to_mm: f64,
    pub(crate) surface: &'a SolvedSurfaceGeometry,
    pub(crate) meta: &'a CurveMeta,
    pub(crate) t_range: [f64; 2],
    pub(crate) p_start: Option<Vec3>,
    pub(crate) p_end: Option<Vec3>,
    pub(crate) sense: Sense,
    pub(crate) explicit_pcurve_rec: Option<&'a EntityRecord>,
}

/// Generates a validated CADIR `Pcurve` and `PcurveUse` for one coedge on a face surface.
///
/// If `explicit_pcurve_rec` is supplied (from an `IFCPCURVE` / `IFCSURFACECURVE` /
/// `IFCSEAMCURVE` bound to the face's surface), it is tried first and verified
/// against the 3D edge endpoints and midpoints.
pub(crate) fn build_pcurve_for_coedge(input: CoedgePcurveInput<'_>) -> Option<(Pcurve, PcurveUse)> {
    let CoedgePcurveInput {
        pcurve_id,
        graph,
        length_to_mm,
        surface,
        meta,
        t_range,
        p_start,
        p_end,
        sense,
        explicit_pcurve_rec,
    } = input;
    let [t0, t1] = t_range;
    if !t0.is_finite() || !t1.is_finite() || (t1 - t0).abs() <= MIN_PARAM_SPAN {
        return None;
    }

    let against = matches!(sense, Sense::Reversed);

    // 1. Try explicit IFCPCURVE 2D carrier if present.
    if let Some(pcurve_rec) = explicit_pcurve_rec {
        if let Some((geom, range)) = decode_explicit_pcurve(
            graph,
            pcurve_rec,
            length_to_mm,
            surface,
            meta,
            t_range,
            [p_start, p_end],
        ) {
            if let Ok(use_) = PcurveUse::over(pcurve_id.clone(), range, against) {
                return Some((
                    Pcurve {
                        id: pcurve_id,
                        geometry: geom,
                        metadata: PcurveMetadata::default(),
                    },
                    use_,
                ));
            }
        }
    }

    // 2. Analytic fast paths matching cadmpeg-ir's native surface parameterizations.
    if let Some((geom, range)) = try_analytic_pcurve(surface, meta, t_range, p_start, p_end) {
        if verify_pcurve_on_surface(surface, &geom, range, meta, t_range, p_start, p_end) {
            if let Ok(use_) = PcurveUse::over(pcurve_id.clone(), range, against) {
                return Some((
                    Pcurve {
                        id: pcurve_id,
                        geometry: geom,
                        metadata: PcurveMetadata::default(),
                    },
                    use_,
                ));
            }
        }
    }

    // 3. General projection + periodic UV unwrapping + clamped B-spline fit.
    for samples_count in [17usize, 33usize] {
        if let Some((geom, range)) =
            build_projected_pcurve(surface, meta, t_range, p_start, p_end, samples_count)
        {
            if verify_pcurve_on_surface(surface, &geom, range, meta, t_range, p_start, p_end) {
                if let Ok(use_) = PcurveUse::over(pcurve_id.clone(), range, against) {
                    return Some((
                        Pcurve {
                            id: pcurve_id,
                            geometry: geom,
                            metadata: PcurveMetadata::default(),
                        },
                        use_,
                    ));
                }
            }
        }
    }

    None
}

/// Looks up an explicit `IFCPCURVE` associated with `ifc_surface_id` on an
/// `IFCSURFACECURVE` or `IFCSEAMCURVE` (or a direct `IFCPCURVE`).
pub(crate) fn find_explicit_pcurve_for_surface(
    graph: &EntityGraph,
    edge_geom_id: u64,
    ifc_surface_id: u64,
) -> Option<&EntityRecord> {
    let rec = graph.get(edge_geom_id)?;
    match rec.type_name.as_str() {
        "IFCPCURVE" => (rec.ref_arg(0) == Some(ifc_surface_id)).then_some(rec),
        "IFCSURFACECURVE" | "IFCSEAMCURVE" => {
            let assoc = rec.list_arg(1)?;
            for item in assoc {
                let Some(pc_id) = item.as_ref_id() else {
                    continue;
                };
                let Some(pc_rec) = graph.get(pc_id) else {
                    continue;
                };
                if pc_rec.type_name == "IFCPCURVE" && pc_rec.ref_arg(0) == Some(ifc_surface_id) {
                    return Some(pc_rec);
                }
            }
            None
        }
        _ => None,
    }
}

/// Returns the preferred 3D curve entity ID if `edge_geom_id` wraps a
/// surface/seam curve (`IFCSURFACECURVE(Curve3D, AssociatedGeometry, MasterRepresentation)`).
pub(crate) fn unwrap_surface_curve_3d(graph: &EntityGraph, edge_geom_id: u64) -> Option<u64> {
    let rec = graph.get(edge_geom_id)?;
    match rec.type_name.as_str() {
        "IFCSURFACECURVE" | "IFCSEAMCURVE" => rec.ref_arg(0),
        _ => None,
    }
}

/// Evaluates a 3D point on a `CurveMeta` at parameter `t`.
pub(crate) fn eval_curve_meta_3d(meta: &CurveMeta, t: f64) -> Option<Vec3> {
    match meta {
        CurveMeta::Line { origin, unit_dir } => Some([
            origin[0] + unit_dir[0] * t,
            origin[1] + unit_dir[1] * t,
            origin[2] + unit_dir[2] * t,
        ]),
        CurveMeta::Circle {
            center,
            x_axis,
            y_axis,
            radius,
        } => {
            let (st, ct) = t.sin_cos();
            Some([
                center[0] + radius * (ct * x_axis[0] + st * y_axis[0]),
                center[1] + radius * (ct * x_axis[1] + st * y_axis[1]),
                center[2] + radius * (ct * x_axis[2] + st * y_axis[2]),
            ])
        }
        CurveMeta::Ellipse {
            center,
            x_axis,
            y_axis,
            rx,
            ry,
        } => {
            let [[x, y], _] = ellipse::offsets([*rx, *ry], t);
            Some([
                center[0] + x * x_axis[0] + y * y_axis[0],
                center[1] + x * x_axis[1] + y * y_axis[1],
                center[2] + x * x_axis[2] + y * y_axis[2],
            ])
        }
        CurveMeta::Nurbs(curve) => eval_nurbs_curve_3d(curve, t),
    }
}

/// Evaluates the 3D surface point `S(u, v)` matching `cadmpeg-ir`'s exact conventions.
pub(crate) fn eval_surface_3d(surface: &SolvedSurfaceGeometry, u: f64, v: f64) -> Option<Vec3> {
    match surface {
        SolvedSurfaceGeometry::Plane(plane) => {
            let o = plane.origin().get();
            let n = plane.frame().axis().as_raw();
            let ux = plane.frame().reference().as_raw();
            let vy = n.cross(*ux);
            Some([
                o.x + u * ux.x + v * vy.x,
                o.y + u * ux.y + v * vy.y,
                o.z + u * ux.z + v * vy.z,
            ])
        }
        SolvedSurfaceGeometry::Cylinder(cyl) => {
            let orig = cyl.origin().get();
            let axis = cyl.frame().axis().as_raw();
            let rx = cyl.frame().reference().as_raw();
            let ry = axis.cross(*rx);
            let rad = cyl.radius().get();
            let (su, cu) = u.sin_cos();
            Some([
                orig.x + rad * (cu * rx.x + su * ry.x) + v * axis.x,
                orig.y + rad * (cu * rx.y + su * ry.y) + v * axis.y,
                orig.z + rad * (cu * rx.z + su * ry.z) + v * axis.z,
            ])
        }
        SolvedSurfaceGeometry::Cone(cone) => {
            let o = cone.origin().get();
            let a = cone.frame().axis().as_raw();
            let rx = cone.frame().reference().as_raw();
            let ry = a.cross(*rx);
            let local_r = cone.radius().get() + v * cone.half_angle().get().tan();
            let ratio = cone.ratio().get();
            let (su, cu) = u.sin_cos();
            Some([
                o.x + local_r * (cu * rx.x + ratio * su * ry.x) + v * a.x,
                o.y + local_r * (cu * rx.y + ratio * su * ry.y) + v * a.y,
                o.z + local_r * (cu * rx.z + ratio * su * ry.z) + v * a.z,
            ])
        }
        SolvedSurfaceGeometry::Sphere(sphere) => {
            let center = sphere.center().get();
            let axis = sphere.frame().axis().as_raw();
            let rx = sphere.frame().reference().as_raw();
            let ry = axis.cross(*rx);
            let rad = sphere.radius().get();
            let (sv, cv) = v.sin_cos();
            let (su, cu) = u.sin_cos();
            Some([
                center.x + rad * (cv * (cu * rx.x + su * ry.x) + sv * axis.x),
                center.y + rad * (cv * (cu * rx.y + su * ry.y) + sv * axis.y),
                center.z + rad * (cv * (cu * rx.z + su * ry.z) + sv * axis.z),
            ])
        }
        SolvedSurfaceGeometry::Torus(torus) => {
            let c = torus.center().get();
            let a = torus.frame().axis().as_raw();
            let rx = torus.frame().reference().as_raw();
            let ry = a.cross(*rx);
            let maj = torus.major_radius().get();
            let min = torus.minor_radius().get();
            let (sv, cv) = v.sin_cos();
            let (su, cu) = u.sin_cos();
            let ring = maj + min * cv;
            Some([
                c.x + ring * (cu * rx.x + su * ry.x) + min * sv * a.x,
                c.y + ring * (cu * rx.y + su * ry.y) + min * sv * a.y,
                c.z + ring * (cu * rx.z + su * ry.z) + min * sv * a.z,
            ])
        }
        SolvedSurfaceGeometry::Nurbs(nurbs) => eval_nurbs_surface_3d(nurbs, u, v),
        _ => None,
    }
}

/// Projects a 3D point onto a solved surface, unwrapping periodic UV coordinates
/// smoothly relative to `prev_uv`.
pub(crate) fn project_point_to_surface(
    surface: &SolvedSurfaceGeometry,
    p: Vec3,
    prev_uv: Option<Vec2>,
) -> Option<Vec2> {
    let pt3 = Point3::new(p[0], p[1], p[2]);
    match surface {
        SolvedSurfaceGeometry::Plane(_) => {
            let uv = analytic_surface_parameters_solved(surface, pt3)?.get();
            Some([uv.u, uv.v])
        }
        SolvedSurfaceGeometry::Cylinder(_) => {
            let uv = analytic_surface_parameters_solved(surface, pt3)?.get();
            let u = match prev_uv {
                Some(prev) => unwrap_angle(uv.u, prev[0]),
                None => uv.u,
            };
            Some([u, uv.v])
        }
        SolvedSurfaceGeometry::Cone(cone) => {
            let orig = cone.origin().get();
            let axis = cone.frame().axis().as_raw();
            let rel = sub(p, [orig.x, orig.y, orig.z]);
            let v_coord = dot(rel, [axis.x, axis.y, axis.z]);
            let local_r = cone.radius().get() + v_coord * cone.half_angle().get().tan();
            if local_r.abs() <= POLE_RADIUS_TOL {
                // At the cone apex azimuth u is singular; preserve previous azimuth.
                return Some([prev_uv.map_or(0.0, |uv| uv[0]), v_coord]);
            }
            let uv = analytic_surface_parameters_solved(surface, pt3)?.get();
            let u_coord = match prev_uv {
                Some(prev) => unwrap_angle(uv.u, prev[0]),
                None => uv.u,
            };
            Some([u_coord, uv.v])
        }
        SolvedSurfaceGeometry::Sphere(sphere) => {
            let center = sphere.center().get();
            let axis = sphere.frame().axis().as_raw();
            let rel = sub(p, [center.x, center.y, center.z]);
            let z_coord = dot(rel, [axis.x, axis.y, axis.z]);
            let xy_sq = (dot(rel, rel) - z_coord * z_coord).max(0.0);
            if xy_sq.sqrt() <= POLE_RADIUS_TOL {
                let sign = if sphere.radius().get() < 0.0 {
                    -1.0
                } else {
                    1.0
                };
                let lat = if z_coord * sign >= 0.0 {
                    PI * 0.5
                } else {
                    -PI * 0.5
                };
                return Some([prev_uv.map_or(0.0, |uv| uv[0]), lat]);
            }
            let uv = analytic_surface_parameters_solved(surface, pt3)?.get();
            let u_coord = match prev_uv {
                Some(prev) => unwrap_angle(uv.u, prev[0]),
                None => uv.u,
            };
            Some([u_coord, uv.v])
        }
        SolvedSurfaceGeometry::Torus(_) => {
            let uv = analytic_surface_parameters_solved(surface, pt3)?.get();
            let (u, v) = match prev_uv {
                Some(prev) => (unwrap_angle(uv.u, prev[0]), unwrap_angle(uv.v, prev[1])),
                None => (uv.u, uv.v),
            };
            Some([u, v])
        }
        SolvedSurfaceGeometry::Nurbs(nurbs) => project_point_to_nurbs(nurbs, p, prev_uv),
        _ => None,
    }
}

fn project_point_to_nurbs(
    nurbs: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    target: Vec3,
    seed: Option<Vec2>,
) -> Option<Vec2> {
    let [u0, u1] = nurbs_domain_knots(
        nurbs.u_degree(),
        nurbs.u_knots().as_slice(),
        nurbs.pole_grid().u_count(),
    )?;
    let [v0, v1] = nurbs_domain_knots(
        nurbs.v_degree(),
        nurbs.v_knots().as_slice(),
        nurbs.pole_grid().v_count(),
    )?;
    let span_u = u1 - u0;
    let span_v = v1 - v0;
    if span_u <= 0.0 || span_v <= 0.0 {
        return None;
    }

    let mut best_uv = [0.5 * (u0 + u1), 0.5 * (v0 + v1)];
    let mut best_d2 = f64::INFINITY;

    if let Some(s) = seed {
        let su = s[0].clamp(u0, u1);
        let sv = s[1].clamp(v0, v1);
        if let Some(pt) = eval_nurbs_surface_3d(nurbs, su, sv) {
            let d = sub(pt, target);
            best_d2 = dot(d, d);
            best_uv = [su, sv];
        }
    }

    // Perform grid search if no warm seed or warm seed is not already very close.
    if best_d2 > 1e-4 {
        let steps_f = cadmpeg_core::convert::f64_from_i64(i64::try_from(NURBS_GRID_STEPS).ok()?)?;
        for iu in 0..=NURBS_GRID_STEPS {
            let fu = cadmpeg_core::convert::f64_from_i64(i64::try_from(iu).ok()?)? / steps_f;
            let u = u0 + span_u * fu;
            for iv in 0..=NURBS_GRID_STEPS {
                let fv = cadmpeg_core::convert::f64_from_i64(i64::try_from(iv).ok()?)? / steps_f;
                let v = v0 + span_v * fv;
                if let Some(pt) = eval_nurbs_surface_3d(nurbs, u, v) {
                    let d = sub(pt, target);
                    let d2 = dot(d, d);
                    if d2 < best_d2 {
                        best_d2 = d2;
                        best_uv = [u, v];
                    }
                }
            }
        }
    }

    // Damped Gauss-Newton refinement minimizing ||S(u, v) - target||^2.
    let du = (span_u * GN_FD_REL_STEP).max(GN_FD_MIN_STEP);
    let dv = (span_v * GN_FD_REL_STEP).max(GN_FD_MIN_STEP);
    let mut u = best_uv[0];
    let mut v = best_uv[1];
    for _ in 0..GN_MAX_ITERS {
        let Some(p) = eval_nurbs_surface_3d(nurbs, u, v) else {
            break;
        };
        let r = sub(p, target);
        let cur_d2 = dot(r, r);
        if cur_d2 <= GN_STEP_TOL_SQ {
            break;
        }
        let u_lo = (u - du).max(u0);
        let u_hi = (u + du).min(u1);
        let v_lo = (v - dv).max(v0);
        let v_hi = (v + dv).min(v1);
        let step_u = u_hi - u_lo;
        let step_v = v_hi - v_lo;
        if step_u <= GN_MIN_FD_SPAN || step_v <= GN_MIN_FD_SPAN {
            break;
        }
        let (Some(pu0), Some(pu1), Some(pv0), Some(pv1)) = (
            eval_nurbs_surface_3d(nurbs, u_lo, v),
            eval_nurbs_surface_3d(nurbs, u_hi, v),
            eval_nurbs_surface_3d(nurbs, u, v_lo),
            eval_nurbs_surface_3d(nurbs, u, v_hi),
        ) else {
            break;
        };
        let ju = [
            (pu1[0] - pu0[0]) / step_u,
            (pu1[1] - pu0[1]) / step_u,
            (pu1[2] - pu0[2]) / step_u,
        ];
        let jv = [
            (pv1[0] - pv0[0]) / step_v,
            (pv1[1] - pv0[1]) / step_v,
            (pv1[2] - pv0[2]) / step_v,
        ];
        // Normal equations (J^T J + lambda I) delta = -J^T r
        let a00 = dot(ju, ju) + GN_DAMPING_LAMBDA;
        let a01 = dot(ju, jv);
        let a11 = dot(jv, jv) + GN_DAMPING_LAMBDA;
        let b0 = -dot(ju, r);
        let b1 = -dot(jv, r);
        let det = a00 * a11 - a01 * a01;
        if det.abs() <= GN_MIN_DET {
            break;
        }
        let delta_u = (a11 * b0 - a01 * b1) / det;
        let delta_v = (-a01 * b0 + a00 * b1) / det;
        if !delta_u.is_finite() || !delta_v.is_finite() {
            break;
        }
        if delta_u * delta_u + delta_v * delta_v <= GN_STEP_TOL_SQ {
            break;
        }
        let mut alpha = 1.0;
        let mut improved = false;
        for _ in 0..8 {
            let nu = (u + alpha * delta_u).clamp(u0, u1);
            let nv = (v + alpha * delta_v).clamp(v0, v1);
            if let Some(np) = eval_nurbs_surface_3d(nurbs, nu, nv) {
                let nd = sub(np, target);
                let nd2 = dot(nd, nd);
                if nd2 < cur_d2 {
                    u = nu;
                    v = nv;
                    improved = true;
                    break;
                }
            }
            alpha *= 0.5;
        }
        if !improved {
            break;
        }
    }
    Some([u, v])
}

fn unwrap_angle(angle: f64, reference: f64) -> f64 {
    let mut delta = angle - reference;
    while delta > PI {
        delta -= TAU;
    }
    while delta < -PI {
        delta += TAU;
    }
    reference + delta
}

fn try_analytic_pcurve(
    surface: &SolvedSurfaceGeometry,
    meta: &CurveMeta,
    t_range: [f64; 2],
    p_start: Option<Vec3>,
    p_end: Option<Vec3>,
) -> Option<(PcurveGeometry, [f64; 2])> {
    let [t0, t1] = t_range;
    match (surface, meta) {
        (SolvedSurfaceGeometry::Plane(_), CurveMeta::Line { origin, unit_dir }) => {
            let uv0 = project_point_to_surface(surface, *origin, None)?;
            let p1 = [
                origin[0] + unit_dir[0],
                origin[1] + unit_dir[1],
                origin[2] + unit_dir[2],
            ];
            let uv1 = project_point_to_surface(surface, p1, Some(uv0))?;
            let dir = [uv1[0] - uv0[0], uv1[1] - uv0[1]];
            if dir[0] * dir[0] + dir[1] * dir[1] <= MIN_DIR_LEN_SQ {
                return None;
            }
            let line =
                LinePcurve::try_new(Point2::new(uv0[0], uv0[1]), Point2::new(dir[0], dir[1]))
                    .ok()?;
            Some((PcurveGeometry::Line(line), [t0, t1]))
        }
        (
            SolvedSurfaceGeometry::Plane(plane),
            CurveMeta::Circle {
                center,
                x_axis,
                y_axis,
                radius,
            },
        ) => {
            let o = plane.origin().get();
            let n = plane.frame().axis().as_raw();
            let ux = plane.frame().reference().as_raw();
            let vy = n.cross(*ux);
            let rel_c = sub(*center, [o.x, o.y, o.z]);
            let c_uv = Point2::new(
                dot(rel_c, [ux.x, ux.y, ux.z]),
                dot(rel_c, [vy.x, vy.y, vy.z]),
            );
            let cos_uv = Point2::new(
                *radius * dot(*x_axis, [ux.x, ux.y, ux.z]),
                *radius * dot(*x_axis, [vy.x, vy.y, vy.z]),
            );
            let sin_uv = Point2::new(
                *radius * dot(*y_axis, [ux.x, ux.y, ux.z]),
                *radius * dot(*y_axis, [vy.x, vy.y, vy.z]),
            );
            let harm = HarmonicPcurve::try_new(c_uv, cos_uv, sin_uv).ok()?;
            Some((PcurveGeometry::Harmonic(harm), [t0, t1]))
        }
        (
            SolvedSurfaceGeometry::Plane(plane),
            CurveMeta::Ellipse {
                center,
                x_axis,
                y_axis,
                rx,
                ry,
            },
        ) => {
            let o = plane.origin().get();
            let n = plane.frame().axis().as_raw();
            let ux = plane.frame().reference().as_raw();
            let vy = n.cross(*ux);
            let rel_c = sub(*center, [o.x, o.y, o.z]);
            let c_uv = Point2::new(
                dot(rel_c, [ux.x, ux.y, ux.z]),
                dot(rel_c, [vy.x, vy.y, vy.z]),
            );
            let cos_uv = Point2::new(
                *rx * dot(*x_axis, [ux.x, ux.y, ux.z]),
                *rx * dot(*x_axis, [vy.x, vy.y, vy.z]),
            );
            let sin_uv = Point2::new(
                *ry * dot(*y_axis, [ux.x, ux.y, ux.z]),
                *ry * dot(*y_axis, [vy.x, vy.y, vy.z]),
            );
            let harm = HarmonicPcurve::try_new(c_uv, cos_uv, sin_uv).ok()?;
            Some((PcurveGeometry::Harmonic(harm), [t0, t1]))
        }
        (
            SolvedSurfaceGeometry::Cylinder(_)
            | SolvedSurfaceGeometry::Cone(_)
            | SolvedSurfaceGeometry::Sphere(_)
            | SolvedSurfaceGeometry::Torus(_),
            CurveMeta::Line { .. } | CurveMeta::Circle { .. },
        ) => {
            // Try a fast exact straight line in UV space (handles rulings, meridians, and parallel circles).
            let ps = p_start.or_else(|| eval_curve_meta_3d(meta, t0))?;
            let pm = eval_curve_meta_3d(meta, 0.5 * (t0 + t1))?;
            let pe = p_end.or_else(|| eval_curve_meta_3d(meta, t1))?;
            let uv0 = project_point_to_surface(surface, ps, None)?;
            let uvm = project_point_to_surface(surface, pm, Some(uv0))?;
            let uv1 = project_point_to_surface(surface, pe, Some(uvm))?;
            let dir = [uv1[0] - uv0[0], uv1[1] - uv0[1]];
            if dir[0] * dir[0] + dir[1] * dir[1] <= MIN_DIR_LEN_SQ {
                return None;
            }
            let mid_lin = [uv0[0] + 0.5 * dir[0], uv0[1] + 0.5 * dir[1]];
            let err_u = (mid_lin[0] - uvm[0]).abs();
            let err_v = (mid_lin[1] - uvm[1]).abs();
            if err_u <= UV_LINE_TOL && err_v <= UV_LINE_TOL {
                let line =
                    LinePcurve::try_new(Point2::new(uv0[0], uv0[1]), Point2::new(dir[0], dir[1]))
                        .ok()?;
                return Some((PcurveGeometry::Line(line), [0.0, 1.0]));
            }
            None
        }
        _ => None,
    }
}

fn decode_explicit_pcurve(
    graph: &EntityGraph,
    pcurve_rec: &EntityRecord,
    length_to_mm: f64,
    surface: &SolvedSurfaceGeometry,
    meta: &CurveMeta,
    t_range: [f64; 2],
    endpoints: [Option<Vec3>; 2],
) -> Option<(PcurveGeometry, [f64; 2])> {
    let [p_start, p_end] = endpoints;
    // IFCPCURVE(BasisSurface, ReferenceCurve)
    let ref_curve_id = pcurve_rec.ref_arg(1)?;
    let crec = graph.get(ref_curve_id)?;
    let [t0, t1] = t_range;
    let scale_xy = match surface {
        SolvedSurfaceGeometry::Plane(_) => length_to_mm,
        _ => 1.0,
    };
    let (geom, range) = match crec.type_name.as_str() {
        "IFCLINE" => {
            let pnt_id = crec.ref_arg(0)?;
            let origin = cartesian_point_2d(graph, pnt_id, scale_xy)?;
            let vec_id = crec.ref_arg(1)?;
            let vrec = graph.get(vec_id)?;
            let dir_id = vrec.ref_arg(0)?;
            let raw_dir = direction_2d(graph, dir_id)?;
            let len = (raw_dir[0] * raw_dir[0] + raw_dir[1] * raw_dir[1]).sqrt();
            if len <= MIN_DIR_LEN {
                return None;
            }
            let d = [raw_dir[0] / len, raw_dir[1] / len];
            let line =
                LinePcurve::try_new(Point2::new(origin[0], origin[1]), Point2::new(d[0], d[1]))
                    .ok()?;
            // Determine parameter range matching start/end vertices.
            let ps = p_start.or_else(|| eval_curve_meta_3d(meta, t0))?;
            let pe = p_end.or_else(|| eval_curve_meta_3d(meta, t1))?;
            let uv0 = project_point_to_surface(surface, ps, None)?;
            let uv1 = project_point_to_surface(surface, pe, Some(uv0))?;
            let s0 = (uv0[0] - origin[0]) * d[0] + (uv0[1] - origin[1]) * d[1];
            let s1 = (uv1[0] - origin[0]) * d[0] + (uv1[1] - origin[1]) * d[1];
            (PcurveGeometry::Line(line), [s0, s1])
        }
        "IFCBSPLINECURVEWITHKNOTS" | "IFCRATIONALBSPLINECURVEWITHKNOTS" => {
            let nurbs3 = decode_ifc_nurbs_curve(graph, crec, scale_xy).ok()?;
            let [d0, d1] = nurbs_curve_domain(&nurbs3)?;
            let poles2: Vec<Point2> = nurbs3
                .pole_rows()
                .raw_points()
                .iter()
                .map(|p| Point2::new(p.x, p.y))
                .collect();
            let weights = nurbs3.pole_rows().weights();
            let pcn = PcurveNurbs::from_lanes(
                nurbs3.degree(),
                nurbs3.knots().clone(),
                poles2,
                weights,
                false,
            )
            .ok()?;
            (PcurveGeometry::Nurbs { nurbs: pcn }, [d0, d1])
        }
        _ => return None,
    };
    verify_pcurve_on_surface(surface, &geom, range, meta, t_range, p_start, p_end)
        .then_some((geom, range))
}

fn build_projected_pcurve(
    surface: &SolvedSurfaceGeometry,
    meta: &CurveMeta,
    t_range: [f64; 2],
    p_start: Option<Vec3>,
    p_end: Option<Vec3>,
    sample_count: usize,
) -> Option<(PcurveGeometry, [f64; 2])> {
    if sample_count < 2 {
        return None;
    }
    let [t0, t1] = t_range;
    let last_idx = sample_count.checked_sub(1)?;
    let denom = cadmpeg_core::convert::f64_from_i64(i64::try_from(last_idx).ok()?)?;

    let mut uvs: Vec<Vec2> = Vec::with_capacity(sample_count);
    let mut prev_uv: Option<Vec2> = None;
    for i in 0..sample_count {
        let frac = cadmpeg_core::convert::f64_from_i64(i64::try_from(i).ok()?)? / denom;
        let t = t0 + (t1 - t0) * frac;
        let pt = if i == 0 {
            p_start.or_else(|| eval_curve_meta_3d(meta, t))?
        } else if i == last_idx {
            p_end.or_else(|| eval_curve_meta_3d(meta, t))?
        } else {
            eval_curve_meta_3d(meta, t)?
        };
        let uv = project_point_to_surface(surface, pt, prev_uv)?;
        uvs.push(uv);
        prev_uv = Some(uv);
    }

    // If the first sample landed on a cone apex or sphere pole, inherit the second sample's azimuth.
    if is_singular_uv(surface, uvs[0]) && uvs.len() >= 2 && !is_singular_uv(surface, uvs[1]) {
        uvs[0][0] = uvs[1][0];
    }
    let last = uvs.len().checked_sub(1)?;
    if let Some(prev_last) = last.checked_sub(1) {
        if is_singular_uv(surface, uvs[last]) && !is_singular_uv(surface, uvs[prev_last]) {
            uvs[last][0] = uvs[prev_last][0];
        }
    }

    // Check if UV samples are collinear within tight tolerance.
    let uv0 = uvs[0];
    let uv1 = uvs[last];
    let dir = [uv1[0] - uv0[0], uv1[1] - uv0[1]];
    let dir_sq = dir[0] * dir[0] + dir[1] * dir[1];
    if dir_sq > MIN_DIR_LEN_SQ {
        let max_dev = uvs
            .iter()
            .enumerate()
            .map(|(i, uv)| {
                let frac = cadmpeg_core::convert::f64_from_i64(i64::try_from(i).unwrap_or(0))
                    .unwrap_or(0.0)
                    / denom;
                let ex = uv0[0] + frac * dir[0];
                let ey = uv0[1] + frac * dir[1];
                ((uv[0] - ex).powi(2) + (uv[1] - ey).powi(2)).sqrt()
            })
            .fold(0.0, f64::max);
        if max_dev <= UV_LINE_TOL {
            let line =
                LinePcurve::try_new(Point2::new(uv0[0], uv0[1]), Point2::new(dir[0], dir[1]))
                    .ok()?;
            return Some((PcurveGeometry::Line(line), [0.0, 1.0]));
        }
    }

    // Build a clamped interpolating cubic (or lower-degree) B-spline curve over [0.0, 1.0].
    let pcn = fit_interpolating_pcurve_nurbs(&uvs)?;
    Some((PcurveGeometry::Nurbs { nurbs: pcn }, [0.0, 1.0]))
}

fn is_singular_uv(surface: &SolvedSurfaceGeometry, uv: Vec2) -> bool {
    match surface {
        SolvedSurfaceGeometry::Cone(cone) => {
            let local_r = cone.radius().get() + uv[1] * cone.half_angle().get().tan();
            local_r.abs() <= POLE_RADIUS_TOL
        }
        SolvedSurfaceGeometry::Sphere(_) => (uv[1].abs() - PI * 0.5).abs() <= POLE_RADIUS_TOL,
        _ => false,
    }
}

/// Fits a clamped interpolating cubic B-spline through `pts` on uniform domain `[0.0, 1.0]`.
fn fit_interpolating_pcurve_nurbs(pts: &[Vec2]) -> Option<PcurveNurbs> {
    let n = pts.len();
    if n < 2 {
        return None;
    }
    if n < 4 {
        let degree = u32::try_from(n.checked_sub(1)?).ok()?;
        let mut knots = Vec::with_capacity(n.checked_mul(2)?);
        knots.extend(std::iter::repeat_n(0.0, n));
        knots.extend(std::iter::repeat_n(1.0, n));
        let poles: Vec<Point2> = pts.iter().map(|p| Point2::new(p[0], p[1])).collect();
        return PcurveNurbs::from_lanes(degree, knots, poles, None, false).ok();
    }

    let degree = 3usize;
    let last = n.checked_sub(1)?;
    let denom = cadmpeg_core::convert::f64_from_i64(i64::try_from(last).ok()?)?;
    let mut params = Vec::with_capacity(n);
    for i in 0..n {
        let f = cadmpeg_core::convert::f64_from_i64(i64::try_from(i).ok()?)? / denom;
        params.push(f);
    }

    // Averaged knot vector (Piegl & Tiller Eq. 9.8).
    let mut knots = Vec::with_capacity(n.checked_add(degree)?.checked_add(1)?);
    knots.extend(std::iter::repeat_n(0.0, degree.checked_add(1)?));
    let interior_count = n.checked_sub(degree)?.checked_sub(1)?;
    for j in 1..=interior_count {
        let s = params[j] + params[j.checked_add(1)?] + params[j.checked_add(2)?];
        knots.push(s / 3.0);
    }
    knots.extend(std::iter::repeat_n(1.0, degree.checked_add(1)?));

    // Assemble banded linear system N * P = pts (n <= 33).
    let mut mat = Vec::with_capacity(n);
    for _ in 0..n {
        let mut row = Vec::with_capacity(n);
        row.resize(n, 0.0f64);
        mat.push(row);
    }
    for (row_idx, &t) in params.iter().enumerate() {
        let span = find_knot_span(&knots, degree, n, t)?;
        let basis = bspline_basis(&knots, degree, span, t)?;
        for (j, &nj) in basis.iter().take(degree.checked_add(1)?).enumerate() {
            let col = span.checked_sub(degree)?.checked_add(j)?;
            if col < n {
                mat[row_idx][col] = nj;
            }
        }
    }

    let mut rhs_u: Vec<f64> = pts.iter().map(|p| p[0]).collect();
    let mut rhs_v: Vec<f64> = pts.iter().map(|p| p[1]).collect();
    solve_linear_system(&mut mat, &mut rhs_u, &mut rhs_v)?;

    let poles: Vec<Point2> = rhs_u
        .into_iter()
        .zip(rhs_v)
        .map(|(u, v)| Point2::new(u, v))
        .collect();
    PcurveNurbs::from_lanes(3, knots, poles, None, false).ok()
}

fn solve_linear_system(a: &mut [Vec<f64>], bu: &mut [f64], bv: &mut [f64]) -> Option<()> {
    let n = a.len();
    for k in 0..n {
        let mut pivot = k;
        let mut max_val = a[k][k].abs();
        for (r, row) in a.iter().enumerate().skip(k.checked_add(1)?) {
            let v = row[k].abs();
            if v > max_val {
                max_val = v;
                pivot = r;
            }
        }
        if max_val <= 1e-14 {
            return None;
        }
        if pivot != k {
            a.swap(k, pivot);
            bu.swap(k, pivot);
            bv.swap(k, pivot);
        }
        let (upper, lower) = a.split_at_mut(k.checked_add(1)?);
        let pivot_row = &upper[k];
        let diag = pivot_row[k];
        for (offset, row) in lower.iter_mut().enumerate() {
            let i = k.checked_add(1)?.checked_add(offset)?;
            let factor = row[k] / diag;
            if factor == 0.0 {
                continue;
            }
            for (cell, pivot_val) in row.iter_mut().zip(pivot_row.iter()).skip(k) {
                *cell -= factor * *pivot_val;
            }
            bu[i] -= factor * bu[k];
            bv[i] -= factor * bv[k];
        }
    }
    for i in (0..n).rev() {
        let mut su = bu[i];
        let mut sv = bv[i];
        for j in i.checked_add(1)?..n {
            su -= a[i][j] * bu[j];
            sv -= a[i][j] * bv[j];
        }
        let diag = a[i][i];
        if diag.abs() <= 1e-14 || !su.is_finite() || !sv.is_finite() {
            return None;
        }
        bu[i] = su / diag;
        bv[i] = sv / diag;
    }
    Some(())
}

fn eval_pcurve_2d(geom: &PcurveGeometry, s: f64) -> Option<Vec2> {
    match geom {
        PcurveGeometry::Line(line) => {
            let o = line.origin().get();
            let d = line.direction().as_raw();
            Some([o.u + s * d.u, o.v + s * d.v])
        }
        PcurveGeometry::Harmonic(h) => {
            let c = h.center().get();
            let rc = h.cosine().get();
            let rs = h.sine().get();
            let (ss, cs) = s.sin_cos();
            Some([c.u + cs * rc.u + ss * rs.u, c.v + cs * rc.v + ss * rs.v])
        }
        PcurveGeometry::Nurbs { nurbs } => {
            let degree = usize::try_from(nurbs.degree()).ok()?;
            let poles = nurbs.pole_rows();
            let count = poles.count();
            let knots = nurbs.knots().as_slice();
            let span = find_knot_span(knots, degree, count, s)?;
            let basis = bspline_basis(knots, degree, span, s)?;
            let weights = poles.weights();
            let pts = poles.raw_points();
            let mut nu = 0.0;
            let mut nv = 0.0;
            let mut den = 0.0;
            for (j, &nj) in basis.iter().take(degree.checked_add(1)?).enumerate() {
                let idx = span.checked_sub(degree)?.checked_add(j)?;
                let p = pts.get(idx)?;
                let w = weights
                    .as_ref()
                    .and_then(|ws| ws.get(idx))
                    .copied()
                    .unwrap_or(1.0);
                let coeff = nj * w;
                nu += coeff * p.u;
                nv += coeff * p.v;
                den += coeff;
            }
            if !den.is_finite() || den.abs() <= 1e-18 {
                return None;
            }
            Some([nu / den, nv / den])
        }
        _ => None,
    }
}

fn verify_pcurve_on_surface(
    surface: &SolvedSurfaceGeometry,
    geom: &PcurveGeometry,
    p_range: [f64; 2],
    meta: &CurveMeta,
    t_range: [f64; 2],
    p_start: Option<Vec3>,
    p_end: Option<Vec3>,
) -> bool {
    let checks = 9usize;
    let Some(denom) = cadmpeg_core::convert::f64_from_i64(i64::try_from(checks).unwrap_or(1))
    else {
        return false;
    };
    let [s0, s1] = p_range;
    let [t0, t1] = t_range;
    let tol = match surface {
        SolvedSurfaceGeometry::Nurbs(_) => PCURVE_3D_TOL * 5.0,
        _ => PCURVE_3D_TOL,
    };
    let uniform = (0..=checks).map(|i| {
        let frac = cadmpeg_core::convert::f64_from_i64(i64::try_from(i).ok()?)? / denom;
        Some((Some(i), frac))
    });
    // A spline turns at its knots, so a span between two uniform samples can hold the largest departure.
    let breaks = geom
        .breaks_between(s0.min(s1), s0.max(s1))
        .map(|knot| Some((None, (knot - s0) / (s1 - s0))));
    let distance = |i: Option<usize>, frac: f64| -> Option<f64> {
        let s = s0 + (s1 - s0) * frac;
        let t = t0 + (t1 - t0) * frac;
        let uv = eval_pcurve_2d(geom, s)?;
        let surf_p = eval_surface_3d(surface, uv[0], uv[1])?;
        let target_p = if i == Some(0) {
            p_start.or_else(|| eval_curve_meta_3d(meta, t))
        } else if i == Some(checks) {
            p_end.or_else(|| eval_curve_meta_3d(meta, t))
        } else {
            eval_curve_meta_3d(meta, t)
        };
        let diff = sub(surf_p, target_p?);
        Some(dot(diff, diff).sqrt())
    };
    for sample in uniform.chain(breaks) {
        let Some((i, frac)) = sample else {
            return false;
        };
        match distance(i, frac) {
            Some(distance) if distance > tol => return false,
            // A knot that cannot be measured leaves the other samples standing.
            None if i.is_some() => return false,
            _ => {}
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pcurve_spike_at_a_knot_between_the_samples_is_refused(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let surface =
            SolvedSurfaceGeometry::Plane(cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
            )?);
        let line = CurveMeta::Line {
            origin: [0.0, 0.0, 0.0],
            unit_dir: [1.0, 0.0, 0.0],
        };
        let spike = |height| -> Result<PcurveGeometry, Box<dyn std::error::Error>> {
            let [left, right] = [4.0 / 9.0, 5.0 / 9.0];
            Ok(PcurveGeometry::Nurbs {
                nurbs: PcurveNurbs::from_lanes(
                    1,
                    vec![0.0, 0.0, left, 0.5, right, 1.0, 1.0],
                    vec![
                        Point2::new(0.0, 0.0),
                        Point2::new(left, 0.0),
                        Point2::new(0.5, height),
                        Point2::new(right, 0.0),
                        Point2::new(1.0, 0.0),
                    ],
                    None,
                    false,
                )?,
            })
        };
        let accepted = |geom: &PcurveGeometry| {
            verify_pcurve_on_surface(&surface, geom, [0.0, 1.0], &line, [0.0, 1.0], None, None)
        };
        assert!(accepted(&spike(0.0)?));
        assert!(!accepted(&spike(0.5)?));
        Ok(())
    }
}
