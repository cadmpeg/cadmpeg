// SPDX-License-Identifier: Apache-2.0
//! Converts typed compressed B-rep (`156`) and single-wire (`155`) bodies from
//! [`crate::read::geomz`] into normalized [`BodyInput`] values for CADIR lowering.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::convert::f64_from_index;
use std::collections::{HashMap, HashSet};

use cadmpeg_ir::geometry::nurbs::reverse_spline_lanes;
use cadmpeg_ir::topology::BodyKind;

use crate::model::geomz::{
    CompressedBrep, CompressedCurve, CompressedCurveEnds, CompressedCurveKind, CompressedFace,
    CompressedFaceKind, CompressedReadWarning, CompressedWire,
};
use crate::read::geomz::nurbs::{eval_iso_corner, extract_boundary_curve, knot_domain};

use super::compressed_geom::{
    build_ana_cylinder, hermite_to_curve, make_line_curve, orthonormal_frame, refine_plane,
    resolve_circle, vec_add, vec_cross, vec_dist, vec_dot, vec_len, vec_normalize, vec_scale,
    vec_sub, AnalyticSurface, ResolvedArc,
};
use super::input::{
    BodyInput, BodyLoss, CoedgeInput, CurveInput, CurveInputKind, CurveParam, EdgeInput, FaceInput,
    LoopInput, SurfaceInput, SurfaceInputKind, UvParam, VertexInput, WireEdgeInput,
};
use crate::model::geom::Surface as PlainSurface;
use crate::space::transform_3d_to_ir;

/// Returns the `(start, end)` positions for a curve whose endpoints are already known.
fn curve_endpoints(
    curve: &CompressedCurve,
    vertices: &[[f64; 3]],
    override_ends: Option<([f64; 3], [f64; 3])>,
) -> Option<([f64; 3], [f64; 3])> {
    if let Some(ends) = override_ends {
        return Some(ends);
    }
    match curve.ends {
        CompressedCurveEnds::Vertices { start, end } => {
            Some((*vertices.get(start)?, *vertices.get(end)?))
        }
        CompressedCurveEnds::Points { start, end } => Some((start, end)),
        CompressedCurveEnds::Omitted => None,
    }
}

/// Tolerance constants for compressed surface and edge reconstruction.
const OBLIQUE_DOT_EPS: f64 = 1e-6;
const AXIS_LINE_DENOM_EPS: f64 = 1e-12;
const CONE_APEX_REL_TOL: f64 = 1e-3;
const CONE_HEIGHT_EPS: f64 = 1e-12;
const SPHERE_AXIS_DENOM_EPS: f64 = 1e-9;
const SPHERE_CENTER_REL_TOL: f64 = 1e-9;
const ZERO_LEN_EPS: f64 = 1e-12;
const MIN_POINT_TOL: f64 = 1e-12;

/// Maps `sense_array[0..3]` and trim position `0..4` to patch boundary
/// `0 = Umin, 1 = Vmin, 2 = Umax, 3 = Vmax`.
fn iso_nurbs_side(sense: [bool; 3], idx: usize) -> u8 {
    let first = usize::from(sense[0])
        .checked_add(usize::from(sense[1]).checked_mul(2).unwrap_or(0))
        .unwrap_or(0);
    let step = if sense[2] { 1usize } else { 3usize };
    let val = first
        .checked_add(step.checked_mul(idx % 4).unwrap_or(0))
        .unwrap_or(0)
        % 4;
    u8::try_from(val).unwrap_or(0)
}

fn nurbs_surface_input(n: &crate::model::geomz::CompressedNurbsSurface) -> SurfaceInput {
    SurfaceInput {
        transform: None,
        uv_param: None,
        kind: SurfaceInputKind::Nurbs {
            degree_u: n.degree_u,
            degree_v: n.degree_v,
            knots_u: n.knots_u.clone(),
            knots_v: n.knots_v.clone(),
            poles_u_major: n.control_points.clone(),
            weights: n.weights.clone(),
            closed_u: n.closed_u,
            closed_v: n.closed_v,
        },
    }
}

fn curve_is_line(
    cid: usize,
    curves: &[CompressedCurve],
    resolved_ends: &[Option<([f64; 3], [f64; 3])>],
    vertices: &[[f64; 3]],
    deduced_arcs: &HashMap<usize, ResolvedArc>,
) -> Option<([f64; 3], [f64; 3])> {
    if deduced_arcs.contains_key(&cid) {
        return None;
    }
    let c = curves.get(cid)?;
    if !matches!(
        c.kind,
        CompressedCurveKind::Line | CompressedCurveKind::Implicit { .. }
    ) {
        return None;
    }
    if matches!(c.kind, CompressedCurveKind::Implicit { .. })
        && resolved_ends.get(cid).copied().flatten().is_none()
    {
        return None;
    }
    curve_endpoints(c, vertices, resolved_ends.get(cid).copied().flatten())
}

fn curve_as_arc(
    cid: usize,
    curves: &[CompressedCurve],
    resolved_ends: &[Option<([f64; 3], [f64; 3])>],
    resolved_arcs: &HashMap<usize, ResolvedArc>,
    vertices: &[[f64; 3]],
    body_tol: f64,
) -> Option<(ResolvedArc, [f64; 3], [f64; 3])> {
    if let Some(&arc) = resolved_arcs.get(&cid) {
        let ends = resolved_ends
            .get(cid)
            .copied()
            .flatten()
            .unwrap_or_else(|| (arc.eval(0.0), arc.eval(arc.sweep)));
        return Some((arc, ends.0, ends.1));
    }
    let c = curves.get(cid)?;
    if let CompressedCurveKind::Circle(circle) = c.kind {
        let (p0, p1) = curve_endpoints(c, vertices, resolved_ends.get(cid).copied().flatten())?;
        let arc = resolve_circle(circle, p0, p1, body_tol)?;
        return Some((arc, p0, p1));
    }
    None
}

/// Start and end of a straight segment.
type Segment = ([f64; 3], [f64; 3]);

fn line_and_arc(
    c0: usize,
    c1: usize,
    curves: &[CompressedCurve],
    resolved_ends: &[Option<([f64; 3], [f64; 3])>],
    resolved_arcs: &HashMap<usize, ResolvedArc>,
    vertices: &[[f64; 3]],
    body_tol: f64,
) -> Option<(Segment, ResolvedArc)> {
    if let (Some(line), Some((arc, _, _))) = (
        curve_is_line(c0, curves, resolved_ends, vertices, resolved_arcs),
        curve_as_arc(c1, curves, resolved_ends, resolved_arcs, vertices, body_tol),
    ) {
        return Some((line, arc));
    }
    if let (Some(line), Some((arc, _, _))) = (
        curve_is_line(c1, curves, resolved_ends, vertices, resolved_arcs),
        curve_as_arc(c0, curves, resolved_ends, resolved_arcs, vertices, body_tol),
    ) {
        return Some((line, arc));
    }
    None
}

fn collect_face_points(
    face: &CompressedFace,
    curves: &[CompressedCurve],
    resolved_ends: &[Option<([f64; 3], [f64; 3])>],
    vertices: &[[f64; 3]],
) -> Vec<[f64; 3]> {
    let mut pts = Vec::new();
    for l in &face.loops {
        for &cid in &l.curves {
            if let Some(c) = curves.get(cid) {
                if let Some((p0, p1)) =
                    curve_endpoints(c, vertices, resolved_ends.get(cid).copied().flatten())
                {
                    pts.push(p0);
                    pts.push(p1);
                }
            }
        }
    }
    pts
}

fn collect_face_arcs(
    face: &CompressedFace,
    curves: &[CompressedCurve],
    resolved_ends: &[Option<([f64; 3], [f64; 3])>],
    resolved_arcs: &HashMap<usize, ResolvedArc>,
    vertices: &[[f64; 3]],
    body_tol: f64,
) -> Vec<ResolvedArc> {
    let mut arcs = Vec::new();
    for l in &face.loops {
        for &cid in &l.curves {
            if let Some((arc, _, _)) = curve_as_arc(
                cid,
                curves,
                resolved_ends,
                resolved_arcs,
                vertices,
                body_tol,
            ) {
                arcs.push(arc);
            }
        }
    }
    arcs
}

/// Height of `p` along the unit `axis` from `origin`, and its distance from the
/// axis. The distance is a cross product: a difference of squares loses it when
/// `p` is far from `origin`.
fn axial(origin: [f64; 3], axis: [f64; 3], p: [f64; 3]) -> (f64, f64) {
    let d = vec_sub(p, origin);
    (vec_dot(d, axis), vec_len(vec_cross(d, axis)))
}

/// The stored cone has its apex at `apex` and goes through the outermost
/// boundary point. Some faces store a point on the axis that is not the apex of
/// the face. Where a boundary point is off the stored cone and one cone about
/// the same axis holds all of them, the face is that cone.
fn build_ana_cone(
    axis_point: [f64; 3],
    apex: [f64; 3],
    pts: &[[f64; 3]],
    body_tol: f64,
) -> Option<AnalyticSurface> {
    let axis = vec_normalize(vec_sub(axis_point, apex))?;
    let local: Vec<(f64, f64, [f64; 3])> = pts
        .iter()
        .map(|&p| {
            let (height, radius) = axial(axis_point, axis, p);
            (height, radius, p)
        })
        .collect();
    let holds = |apex_height: f64, tan_half: f64| {
        local.iter().all(|&(height, radius, _)| {
            (radius - (height - apex_height).abs() * tan_half).abs()
                <= body_tol * tan_half.hypot(1.0)
        })
    };

    let &(height, radius, furthest) = local.iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
    let mut apex_height = axial(axis_point, axis, apex).0;
    let mut tan_half = radius / (height - apex_height).abs();
    let mut apex = apex;
    if !holds(apex_height, tan_half) {
        let low = local.iter().min_by(|a, b| a.0.total_cmp(&b.0))?;
        let high = local.iter().max_by(|a, b| a.0.total_cmp(&b.0))?;
        if high.0 - low.0 > body_tol && (high.1 - low.1).abs() > body_tol {
            let slope = (high.1 - low.1) / (high.0 - low.0);
            let fitted = low.0 - low.1 / slope;
            if holds(fitted, slope.abs()) {
                apex_height = fitted;
                tan_half = slope.abs();
                apex = vec_add(axis_point, vec_scale(axis, fitted));
            }
        }
    }

    let side = height - apex_height;
    if !(radius > 0.0 && side.abs() > CONE_HEIGHT_EPS * radius.max(ZERO_LEN_EPS)) {
        return None;
    }
    let z_hint = if side >= 0.0 {
        axis
    } else {
        vec_scale(axis, -1.0)
    };
    let (apex, x, y, z) = orthonormal_frame(apex, z_hint, vec_sub(furthest, apex))?;
    Some(AnalyticSurface::Cone {
        apex,
        x,
        y,
        z,
        tan_half,
    })
}

/// The ring torus that has `meridian` in a plane through its axis and
/// `parallel` in a plane across it, when both arcs lie on it.
fn ring_torus_of_arcs(
    meridian: ResolvedArc,
    parallel: ResolvedArc,
    body_tol: f64,
) -> Option<AnalyticSurface> {
    let axis = parallel.normal();
    let to_core = vec_sub(meridian.center, parallel.center);
    let along = vec_dot(to_core, axis);
    let radial = vec_sub(to_core, vec_scale(axis, along));
    let major = vec_len(radial);
    let minor = meridian.radius;
    if !(major.is_finite() && minor > 0.0 && minor < major && along.abs() <= body_tol) {
        return None;
    }
    let center = vec_add(parallel.center, vec_scale(axis, along));
    let holds = |arc: ResolvedArc| {
        [0.0, 0.5, 1.0].into_iter().all(|t| {
            let (height, radius) = axial(center, axis, arc.eval(arc.sweep * t));
            ((radius - major).hypot(height) - minor).abs() <= body_tol
        })
    };
    if !(holds(meridian) && holds(parallel)) {
        return None;
    }
    let (center, x, y, z) = orthonormal_frame(center, axis, radial)?;
    Some(AnalyticSurface::Torus {
        center,
        x,
        y,
        z,
        major,
        minor,
    })
}

/// An iso side whose ends and middle are one point.
fn collapsed_side(
    surf: &AnalyticSurface,
    start: [f64; 3],
    end: [f64; 3],
    from: (f64, f64),
    to: (f64, f64),
    body_tol: f64,
) -> Option<CurveInput> {
    let middle = surf.eval(0.5 * (from.0 + to.0), 0.5 * (from.1 + to.1));
    (vec_dist(start, end) <= body_tol && vec_dist(start, middle) <= body_tol).then_some(
        CurveInput {
            transform: None,
            param: None,
            kind: CurveInputKind::Degenerate { point: start },
        },
    )
}

fn build_analytic_face_surface(
    face: &CompressedFace,
    curves: &[CompressedCurve],
    resolved_ends: &[Option<([f64; 3], [f64; 3])>],
    resolved_arcs: &HashMap<usize, ResolvedArc>,
    vertices: &[[f64; 3]],
    body_tol: f64,
) -> Option<AnalyticSurface> {
    let pts = collect_face_points(face, curves, resolved_ends, vertices);
    let arcs = collect_face_arcs(
        face,
        curves,
        resolved_ends,
        resolved_arcs,
        vertices,
        body_tol,
    );
    match face.kind {
        CompressedFaceKind::IsoPlane { nx, ny, positive_z }
        | CompressedFaceKind::AnaPlane { nx, ny, positive_z } => {
            refine_plane(nx, ny, positive_z, &pts, body_tol)
        }
        CompressedFaceKind::IsoCylinder => {
            let first_loop = face.loops.first()?;
            if first_loop.curves.len() < 2 {
                return None;
            }
            let Some((line, arc)) = line_and_arc(
                first_loop.curves[0],
                first_loop.curves[1],
                curves,
                resolved_ends,
                resolved_arcs,
                vertices,
                body_tol,
            ) else {
                // A cylinder has a straight side. Two arcs that span a ring
                // torus are the sides of that torus.
                let arc = |side: usize| {
                    let &cid = first_loop.curves.get(side)?;
                    curve_as_arc(
                        cid,
                        curves,
                        resolved_ends,
                        resolved_arcs,
                        vertices,
                        body_tol,
                    )
                };
                let ((first, ..), (second, ..)) = (arc(0)?, arc(1)?);
                return ring_torus_of_arcs(first, second, body_tol)
                    .or_else(|| ring_torus_of_arcs(second, first, body_tol));
            };
            let dir = vec_normalize(vec_sub(line.1, line.0))?;
            let normal = arc.normal();
            let cosine = vec_dot(dir, normal);
            if cosine.abs() <= OBLIQUE_DOT_EPS {
                return None;
            }
            let z = if cosine > 0.0 {
                dir
            } else {
                vec_scale(dir, -1.0)
            };
            let oblique =
                cosine.abs() < 1.0 - OBLIQUE_DOT_EPS && vec_dist(line.0, line.1) > 10.0 * body_tol;
            Some(AnalyticSurface::Cylinder {
                origin: arc.center,
                x: arc.u,
                y: arc.v,
                z,
                radius: arc.radius,
                oblique,
            })
        }
        CompressedFaceKind::IsoCone => {
            let first_loop = face.loops.first()?;
            if first_loop.curves.len() < 2 {
                return None;
            }
            let (line, arc) = line_and_arc(
                first_loop.curves[0],
                first_loop.curves[1],
                curves,
                resolved_ends,
                resolved_arcs,
                vertices,
                body_tol,
            )?;
            let normal = arc.normal();
            let along = vec_sub(line.1, line.0);
            let offset = vec_sub(line.0, arc.center);
            let dd = vec_dot(along, along);
            let dn = vec_dot(along, normal);
            let dw = vec_dot(along, offset);
            let nw = vec_dot(normal, offset);
            let denom = dd - dn * dn;
            if denom.abs() <= AXIS_LINE_DENOM_EPS * dd {
                return None;
            }
            let on_line_at = (dn * nw - dw) / denom;
            let on_axis_at = (dd * nw - dn * dw) / denom;
            let on_line = vec_add(line.0, vec_scale(along, on_line_at));
            let on_axis = vec_add(arc.center, vec_scale(normal, on_axis_at));
            let apex = vec_scale(vec_add(on_line, on_axis), 0.5);
            let reach = dd.sqrt() + arc.radius;
            if vec_dist(on_line, on_axis) > CONE_APEX_REL_TOL * reach {
                return None;
            }
            let height = vec_dot(vec_sub(arc.center, apex), normal);
            if height.abs() <= CONE_HEIGHT_EPS * reach {
                return None;
            }
            let z_hint = if height > 0.0 {
                normal
            } else {
                vec_scale(normal, -1.0)
            };
            let (apex, x, y, z) = orthonormal_frame(apex, z_hint, arc.u)?;
            Some(AnalyticSurface::Cone {
                apex,
                x,
                y,
                z,
                tan_half: arc.radius / height.abs(),
            })
        }
        CompressedFaceKind::IsoSphere => {
            let first_loop = face.loops.first()?;
            if first_loop.curves.len() < 2 {
                return None;
            }
            let (first, sa, _) = curve_as_arc(
                first_loop.curves[0],
                curves,
                resolved_ends,
                resolved_arcs,
                vertices,
                body_tol,
            )?;
            let (second, _, _) = curve_as_arc(
                first_loop.curves[1],
                curves,
                resolved_ends,
                resolved_arcs,
                vertices,
                body_tol,
            )?;
            let n1 = first.normal();
            let n2 = second.normal();
            let offset = vec_sub(first.center, second.center);
            let b12 = vec_dot(n1, n2);
            let d1 = vec_dot(n1, offset);
            let d2 = vec_dot(n2, offset);
            let denom = 1.0 - b12 * b12;
            let center = if denom.abs() > SPHERE_AXIS_DENOM_EPS {
                let first_at = (b12 * d2 - d1) / denom;
                let second_at = (d2 - b12 * d1) / denom;
                vec_scale(
                    vec_add(
                        vec_add(first.center, vec_scale(n1, first_at)),
                        vec_add(second.center, vec_scale(n2, second_at)),
                    ),
                    0.5,
                )
            } else if vec_len(offset) <= SPHERE_CENTER_REL_TOL * first.radius.max(ZERO_LEN_EPS) {
                first.center
            } else {
                return None;
            };
            let radius = vec_dist(sa, center);
            if !(radius.is_finite() && radius > 0.0) {
                return None;
            }
            let (axis, x_hint) = if first.radius <= second.radius {
                (n1, first.u)
            } else {
                (n2, second.u)
            };
            let (center, x, y, z) = orthonormal_frame(center, axis, x_hint)?;
            Some(AnalyticSurface::Sphere {
                center,
                x,
                y,
                z,
                radius,
            })
        }
        CompressedFaceKind::IsoTorus { first_is_major } => {
            let first_loop = face.loops.first()?;
            if first_loop.curves.len() < 2 {
                return None;
            }
            let (first, _, _) = curve_as_arc(
                first_loop.curves[0],
                curves,
                resolved_ends,
                resolved_arcs,
                vertices,
                body_tol,
            )?;
            let (second, _, _) = curve_as_arc(
                first_loop.curves[1],
                curves,
                resolved_ends,
                resolved_arcs,
                vertices,
                body_tol,
            )?;
            let (parallel, meridian) = if first_is_major {
                (first, second)
            } else {
                (second, first)
            };
            let axis = parallel.normal();
            let to_core = vec_sub(meridian.center, parallel.center);
            let along = vec_dot(to_core, axis);
            let radial = vec_sub(to_core, vec_scale(axis, along));
            let major = vec_len(radial);
            let minor = meridian.radius;
            if !(major.is_finite() && minor.is_finite() && major > 0.0 && minor > 0.0) {
                return None;
            }
            let x_hint = if major > ZERO_LEN_EPS {
                vec_scale(radial, 1.0 / major)
            } else {
                parallel.u
            };
            let center = vec_add(parallel.center, vec_scale(axis, along));
            let (center, x, y, z) = orthonormal_frame(center, axis, x_hint)?;
            Some(AnalyticSurface::Torus {
                center,
                x,
                y,
                z,
                major,
                minor,
            })
        }
        CompressedFaceKind::AnaCylinder {
            axis_point,
            axis_direction,
        } => build_ana_cylinder(axis_point, axis_direction, &pts, &arcs, body_tol),
        CompressedFaceKind::AnaSphere { center } => {
            if pts.is_empty() {
                return None;
            }
            let radius =
                pts.iter().map(|&p| vec_dist(p, center)).sum::<f64>() / f64_from_index(pts.len())?;
            if !(radius.is_finite() && radius > 0.0) {
                return None;
            }
            Some(AnalyticSurface::Sphere {
                center,
                x: [1.0, 0.0, 0.0],
                y: [0.0, 1.0, 0.0],
                z: [0.0, 0.0, 1.0],
                radius,
            })
        }
        CompressedFaceKind::AnaTorus {
            center,
            x_axis,
            y_axis,
            ..
        } => {
            let major = vec_len(x_axis);
            let minor = vec_len(y_axis);
            let z_raw = vec_cross(x_axis, y_axis);
            if !(major.is_finite() && minor.is_finite() && major > 0.0 && minor > 0.0) {
                return None;
            }
            let (center, x, y, z) = orthonormal_frame(center, z_raw, x_axis)?;
            Some(AnalyticSurface::Torus {
                center,
                x,
                y,
                z,
                major,
                minor,
            })
        }
        CompressedFaceKind::AnaCone { axis_point, apex } => {
            build_ana_cone(axis_point, apex, &pts, body_tol)
        }
        CompressedFaceKind::IsoNurbs { .. }
        | CompressedFaceKind::AnaNurbs { .. }
        | CompressedFaceKind::AnaGeneric { .. } => None,
    }
}

/// Samples intermediate positions of a curve between `start` and `end` for
/// walking `IsoFace` parameter space accurately along arcs.
fn sample_curve_for_walk(
    cid: usize,
    curves: &[CompressedCurve],
    resolved_ends: &[Option<([f64; 3], [f64; 3])>],
    resolved_arcs: &HashMap<usize, ResolvedArc>,
    vertices: &[[f64; 3]],
    body_tol: f64,
) -> Option<Vec<[f64; 3]>> {
    if let Some((arc, p0, p1)) = curve_as_arc(
        cid,
        curves,
        resolved_ends,
        resolved_arcs,
        vertices,
        body_tol,
    ) {
        let steps = 16u32;
        let mut pts = Vec::with_capacity(17);
        for i in 0..=steps {
            let t = f64::from(i) / f64::from(steps);
            pts.push(arc.eval(arc.sweep * t));
        }
        if let Some(first) = pts.first_mut() {
            *first = p0;
        }
        if let Some(last) = pts.last_mut() {
            *last = p1;
        }
        return Some(pts);
    }
    let c = curves.get(cid)?;
    let (p0, p1) = curve_endpoints(c, vertices, resolved_ends.get(cid).copied().flatten())?;
    Some(vec![p0, p1])
}

/// Lowers one compressed curve into a `CurveInput` using already-resolved
/// endpoints and deduced geometries.
/// What the curves of one compressed body are built from.
struct CurveSources<'a> {
    curves: &'a [CompressedCurve],
    vertices: &'a [[f64; 3]],
    body_tol: f64,
    resolved_ends: &'a [Option<([f64; 3], [f64; 3])>],
    deduced: &'a HashMap<usize, CurveInput>,
}

fn build_curve_input(
    cid: usize,
    sources: &CurveSources<'_>,
    out_curves: &mut Vec<CurveInput>,
    depth: usize,
    losses: &mut Vec<BodyLoss>,
) -> Option<usize> {
    if depth > 64 {
        losses.push(BodyLoss::CurveUnsupported(format!(
            "compressed composite curve #{cid} exceeded nesting cap"
        )));
        return None;
    }
    let &CurveSources {
        curves: brep_curves,
        vertices,
        body_tol,
        resolved_ends,
        deduced: deduced_curves,
    } = sources;
    if let Some(pre) = deduced_curves.get(&cid) {
        let idx = out_curves.len();
        out_curves.push(pre.clone());
        return Some(idx);
    }
    let c = brep_curves.get(cid)?;
    let ends = curve_endpoints(c, vertices, resolved_ends.get(cid).copied().flatten());
    let input = match &c.kind {
        CompressedCurveKind::Line => {
            let (p0, p1) = ends?;
            make_line_curve(p0, p1).unwrap_or(CurveInput {
                transform: None,
                param: None,
                kind: CurveInputKind::Degenerate { point: p0 },
            })
        }
        CompressedCurveKind::Circle(circ) => {
            let (p0, p1) = ends?;
            if let Some(arc) = resolve_circle(*circ, p0, p1, body_tol) {
                arc.curve_input()
            } else {
                losses.push(BodyLoss::CurveUnsupported(format!(
                    "compressed circle #{cid} is degenerate"
                )));
                return None;
            }
        }
        CompressedCurveKind::Hermite(h) => {
            let (p0, p1) = ends?;
            if let Some(nurbs) = hermite_to_curve(h, p0, p1) {
                nurbs
            } else {
                losses.push(BodyLoss::CurveUnsupported(format!(
                    "compressed Hermite curve #{cid} is invalid or degenerate"
                )));
                return None;
            }
        }
        CompressedCurveKind::Composite(comp) => {
            let mut segs = Vec::with_capacity(comp.members.len());
            for &m in &comp.members {
                if let Some(m_idx) =
                    build_curve_input(m, sources, out_curves, depth.checked_add(1)?, losses)
                {
                    segs.push((m_idx, true));
                } else {
                    losses.push(BodyLoss::CurveUnsupported(format!(
                        "compressed composite #{cid} skipped unreadable member #{m}"
                    )));
                }
            }
            if segs.is_empty() {
                return None;
            }
            CurveInput {
                transform: None,
                param: None,
                kind: CurveInputKind::Composite { segments: segs },
            }
        }
        CompressedCurveKind::Implicit {
            face_index,
            side_index,
        } => {
            losses.push(BodyLoss::CurveUnsupported(format!(
                "implicit curve #{cid} (face #{face_index} side {side_index}) could not be deduced"
            )));
            return None;
        }
        CompressedCurveKind::IsoBoundary {
            face_index,
            side_index,
        } => {
            losses.push(BodyLoss::CurveUnsupported(format!(
                "iso NURBS boundary curve #{cid} (face #{face_index} side {side_index}) could not be extracted"
            )));
            return None;
        }
    };
    let idx = out_curves.len();
    out_curves.push(input);
    Some(idx)
}

/// Direction of every trim curve use, per face, loop and position: a loop
/// follows a curve forward where the body stores it and backward where it
/// refers to a curve stored before.
fn traversal_senses(faces: &[CompressedFace], curves: &[CompressedCurve]) -> Vec<Vec<Vec<bool>>> {
    let mut stored = HashSet::new();
    faces
        .iter()
        .map(|face| {
            face.loops
                .iter()
                .map(|lp| {
                    let ruled: Vec<bool> =
                        lp.curves.iter().map(|&cid| stored.insert(cid)).collect();
                    let ends: Vec<Option<(usize, usize)>> = lp
                        .curves
                        .iter()
                        .map(|&cid| match curves.get(cid)?.ends {
                            CompressedCurveEnds::Vertices { start, end } => Some((start, end)),
                            _ => None,
                        })
                        .collect();
                    chained_senses(&ends, &ruled)
                })
                .collect()
        })
        .collect()
}

/// The directions that break the loop in the fewest places and, among those,
/// differ least from `ruled`. Two curves break it where both have known
/// vertices and the first does not end where the second starts.
fn chained_senses(ends: &[Option<(usize, usize)>], ruled: &[bool]) -> Vec<bool> {
    let breaks = |a: usize, a_fwd: bool, b: usize, b_fwd: bool| {
        let end = |k: usize| ends.get(k).copied().flatten();
        match (end(a), end(b)) {
            (Some((s0, e0)), Some((s1, e1))) => {
                usize::from((if a_fwd { e0 } else { s0 }) != (if b_fwd { s1 } else { e1 }))
            }
            _ => 0,
        }
    };
    let add =
        |a: (usize, usize), b: (usize, usize)| Some((a.0.checked_add(b.0)?, a.1.checked_add(b.1)?));
    let differs = |k: usize, fwd: bool| usize::from(ruled.get(k) != Some(&fwd));
    let Some(last) = ruled.len().checked_sub(1) else {
        return Vec::new();
    };
    let mut best: Option<((usize, usize), Vec<bool>)> = None;
    for first in [false, true] {
        // The cheapest way to each direction of the curve reached so far.
        let mut cost = [None; 2];
        cost[usize::from(first)] = Some((0, differs(0, first)));
        let mut back = vec![[false; 2]; ruled.len()];
        for (k, from) in back.iter_mut().enumerate().skip(1) {
            cost = [false, true].map(|fwd| {
                let previous = k.checked_sub(1)?;
                let (total, came) = [false, true]
                    .into_iter()
                    .filter_map(|p| {
                        let step = (breaks(previous, p, k, fwd), differs(k, fwd));
                        Some((add(cost[usize::from(p)]?, step)?, p))
                    })
                    .min()?;
                from[usize::from(fwd)] = came;
                Some(total)
            });
        }
        for end in [false, true] {
            let Some(total) = cost[usize::from(end)] else {
                continue;
            };
            let Some(total) = add(total, (breaks(last, end, 0, first), 0)) else {
                continue;
            };
            if best
                .as_ref()
                .is_some_and(|(cheapest, _)| *cheapest <= total)
            {
                continue;
            }
            let mut senses = vec![end; ruled.len()];
            let mut fwd = end;
            for k in (0..ruled.len()).rev() {
                if let Some(slot) = senses.get_mut(k) {
                    *slot = fwd;
                }
                fwd = back.get(k).is_some_and(|from| from[usize::from(fwd)]);
            }
            best = Some((total, senses));
        }
    }
    best.map_or_else(|| ruled.to_vec(), |(_, senses)| senses)
}

/// The vertices of the curve ends, from the loops alone: each curve of a loop
/// ends where the next one starts, so the ends that meet are one vertex.
struct Corners {
    /// Union-find parents over the curve ends; end `e` of curve `c` is `2c + e`.
    parent: Vec<usize>,
    /// Vertex of the class that each root stands for.
    vertex: Vec<Option<usize>>,
    /// Where the class that each root stands for lies, as the file states it.
    position: Vec<Option<[f64; 3]>>,
}

impl Corners {
    /// Traces the vertices and settles `senses` where a loop refers to a curve
    /// that stores no vertex: such a curve has no stored direction, so its
    /// neighbours in the loop give the direction.
    fn trace(brep: &CompressedBrep, senses: &mut [Vec<Vec<bool>>]) -> Self {
        let ends = || brep.curves.iter().flat_map(|_| [false, true]);
        let mut corners = Self {
            parent: (0..ends().count()).collect(),
            vertex: ends().map(|_| None).collect(),
            position: ends().map(|_| None).collect(),
        };
        for (cid, curve) in brep.curves.iter().enumerate() {
            if let CompressedCurveEnds::Vertices { start, end } = curve.ends {
                for (at_end, vertex) in [(false, start), (true, end)] {
                    corners.name(end_node(cid, at_end), vertex);
                    corners.place(end_node(cid, at_end), brep.vertices.get(vertex).copied());
                }
            }
        }
        let mut seen = HashSet::new();
        // Uses of an unstored curve after its first, per face and loop.
        let mut open = Vec::new();
        for (fi, (face, loops)) in brep.faces.iter().zip(senses.iter()).enumerate() {
            for (li, (lp, forward)) in face.loops.iter().zip(loops).enumerate() {
                let referred: Vec<bool> = lp
                    .curves
                    .iter()
                    .map(|&cid| {
                        !seen.insert(cid)
                            && !matches!(
                                brep.curves.get(cid).map(|c| c.ends),
                                Some(CompressedCurveEnds::Vertices { .. })
                            )
                    })
                    .collect();
                if let (Some(cv), Some(&cid), Some(&fwd)) =
                    (face.common_vertex, lp.curves.get(2), forward.get(2))
                {
                    corners.name(end_node(cid, fwd), cv);
                    corners.place(end_node(cid, fwd), brep.vertices.get(cv).copied());
                }
                // A patch states where each of its sides starts and ends.
                if let Some(patch) = patch_corners(face, brep) {
                    for (k, (&cid, &fwd)) in lp.curves.iter().zip(forward).enumerate().take(4) {
                        if referred.get(k) != Some(&false) {
                            continue;
                        }
                        for (at_end, corner) in [(!fwd, k), (fwd, next_corner(k))] {
                            let (position, vertex) = patch[corner % 4];
                            corners.place(end_node(cid, at_end), position);
                            if let Some(vertex) = vertex {
                                corners.name(end_node(cid, at_end), vertex);
                            }
                        }
                    }
                }
                let len = lp.curves.len();
                for (k, &use_is_open) in referred.iter().enumerate() {
                    let next = k
                        .checked_add(1)
                        .and_then(|n| n.checked_rem(len))
                        .unwrap_or(0);
                    if use_is_open {
                        open.push((fi, li, k));
                    } else if referred.get(next) == Some(&false) {
                        if let (Some(&cid), Some(&fwd), Some(&after), Some(&after_fwd)) = (
                            lp.curves.get(k),
                            forward.get(k),
                            lp.curves.get(next),
                            forward.get(next),
                        ) {
                            corners.join(end_node(cid, fwd), end_node(after, !after_fwd));
                        }
                    }
                }
            }
        }
        // A use that is not settled yet states no direction: its neighbour may
        // meet it at either of its ends.
        let mut unsettled: HashSet<(usize, usize, usize)> = open.iter().copied().collect();
        for (fi, li, k) in open {
            unsettled.remove(&(fi, li, k));
            let (Some(lp), Some(forward)) = (
                brep.faces.get(fi).and_then(|face| face.loops.get(li)),
                senses.get_mut(fi).and_then(|loops| loops.get_mut(li)),
            ) else {
                continue;
            };
            let len = lp.curves.len();
            let step = |by: usize| k.checked_add(by).and_then(|n| n.checked_rem(len));
            let (Some(before), Some(after)) = (len.checked_sub(1).and_then(step), step(1)) else {
                continue;
            };
            let (Some(&cid), Some(&previous), Some(&next)) = (
                lp.curves.get(k),
                lp.curves.get(before),
                lp.curves.get(after),
            ) else {
                continue;
            };
            let (Some(&ruled), Some(&previous_fwd), Some(&next_fwd)) =
                (forward.get(k), forward.get(before), forward.get(after))
            else {
                continue;
            };
            let arrives = end_node(previous, previous_fwd);
            let leaves = end_node(next, !next_fwd);
            let open_before = unsettled.contains(&(fi, li, before));
            let open_after = unsettled.contains(&(fi, li, after));
            let arriving = if open_before {
                [end_node(previous, false), end_node(previous, true)]
            } else {
                [arrives; 2]
            };
            let leaving = if open_after {
                [end_node(next, false), end_node(next, true)]
            } else {
                [leaves; 2]
            };
            // Where this use starts and ends, from the patch or the neighbours.
            let patch = brep
                .faces
                .get(fi)
                .and_then(|face| patch_corners(face, brep));
            let [from, to] = match patch {
                Some(patch) => [[patch[k % 4].0; 2], [patch[next_corner(k)].0; 2]],
                None => [
                    arriving.map(|node| corners.placed(node)),
                    leaving.map(|node| corners.placed(node)),
                ],
            };
            let ends = [false, true].map(|end| corners.placed(end_node(cid, end)));
            let apart = |fwd: bool| {
                let [first, last] = if fwd { ends } else { [ends[1], ends[0]] };
                let gap = |candidates: [Option<[f64; 3]>; 2], end: Option<[f64; 3]>| {
                    // One end without a position leaves the side unknown: the
                    // curves may meet at that end.
                    let (end, [a, b]) = (end?, candidates);
                    Some(vec_dist(a?, end).min(vec_dist(b?, end)))
                };
                match (gap(from, first), gap(to, last)) {
                    (None, None) => None,
                    (a, b) => Some(a.unwrap_or(0.0) + b.unwrap_or(0.0)),
                }
            };
            let fwd = match (apart(true), apart(false)) {
                (Some(with), Some(against)) if with != against => with < against,
                _ => {
                    let mut fits = |fwd: bool| {
                        [
                            (arriving, end_node(cid, !fwd)),
                            (leaving, end_node(cid, fwd)),
                        ]
                        .into_iter()
                        .filter(|&(nodes, own)| {
                            nodes.into_iter().any(|node| corners.meet(node, own))
                        })
                        .count()
                    };
                    let (with, against) = (fits(true), fits(false));
                    if with == against {
                        ruled
                    } else {
                        with > against
                    }
                }
            };
            if let Some(slot) = forward.get_mut(k) {
                *slot = fwd;
            }
            // The use of an unsettled neighbour joins the two, once its
            // direction is known.
            if !open_before {
                corners.join(arrives, end_node(cid, !fwd));
            }
            if !open_after {
                corners.join(end_node(cid, fwd), leaves);
            }
        }
        corners
    }

    fn place(&mut self, node: usize, position: Option<[f64; 3]>) {
        let root = self.root(node);
        if let Some(slot @ None) = self.position.get_mut(root) {
            *slot = position;
        }
    }

    fn placed(&mut self, node: usize) -> Option<[f64; 3]> {
        let root = self.root(node);
        self.position.get(root).copied().flatten()
    }

    /// Whether two curve ends are already known to be one vertex.
    fn meet(&mut self, a: usize, b: usize) -> bool {
        let (a, b) = (self.root(a), self.root(b));
        a == b
            || self
                .vertex
                .get(a)
                .copied()
                .flatten()
                .is_some_and(|v| self.vertex.get(b).copied().flatten() == Some(v))
    }

    fn root(&mut self, mut node: usize) -> usize {
        while let Some(&up) = self.parent.get(node) {
            if up == node {
                break;
            }
            let above = self.parent.get(up).copied().unwrap_or(up);
            if let Some(slot) = self.parent.get_mut(node) {
                *slot = above;
            }
            node = above;
        }
        node
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.root(a), self.root(b));
        if a == b {
            return;
        }
        let first = self.vertex.get(a).copied().flatten();
        let second = self.vertex.get(b).copied().flatten();
        // Two stored vertices stay two vertices.
        if first.is_some() && second.is_some() && first != second {
            return;
        }
        let vertex = first.or(second);
        let position = self
            .position
            .get(a)
            .copied()
            .flatten()
            .or_else(|| self.position.get(b).copied().flatten());
        if let Some(slot) = self.position.get_mut(a) {
            *slot = position;
        }
        if let Some(slot) = self.parent.get_mut(b) {
            *slot = a;
        }
        if let Some(slot) = self.vertex.get_mut(a) {
            *slot = vertex;
        }
    }

    fn name(&mut self, node: usize, vertex: usize) {
        let root = self.root(node);
        if let Some(slot @ None) = self.vertex.get_mut(root) {
            *slot = Some(vertex);
        }
    }

    /// The vertex at the start (`false`) or end (`true`) of a curve.
    fn at(&mut self, cid: usize, end: bool) -> Option<usize> {
        let root = self.root(end_node(cid, end));
        self.vertex.get(root).copied().flatten()
    }

    /// The vertex at a curve end, made at `position` if the loops name none.
    fn at_or_insert(
        &mut self,
        cid: usize,
        end: bool,
        position: [f64; 3],
        vertices: &mut Vec<VertexInput>,
    ) -> usize {
        if let Some(vertex) = self.at(cid, end) {
            return vertex;
        }
        let vertex = vertices.len();
        vertices.push(VertexInput {
            position,
            tolerance: None,
            spread_tolerance: None,
        });
        self.name(end_node(cid, end), vertex);
        vertex
    }

    /// Positions of both ends of a curve, where both are known.
    fn positions(&mut self, cid: usize, vertices: &[VertexInput]) -> Option<([f64; 3], [f64; 3])> {
        let start = self.at(cid, false)?;
        let end = self.at(cid, true)?;
        Some((vertices.get(start)?.position, vertices.get(end)?.position))
    }
}

/// Position and stored vertex of a patch corner.
type Corner = (Option<[f64; 3]>, Option<usize>);

/// Position and stored vertex of each corner of an `IsoNURBS` face. Corner `i`
/// joins side `i - 1` to side `i`.
fn patch_corners(face: &CompressedFace, brep: &CompressedBrep) -> Option<[Corner; 4]> {
    let CompressedFaceKind::IsoNurbs {
        sense,
        surface,
        loop_vertices,
    } = &face.kind
    else {
        return None;
    };
    Some([0usize, 1, 2, 3].map(|corner| {
        let vertex = loop_vertices.get(corner).copied().flatten();
        let position = vertex
            .and_then(|v| brep.vertices.get(v).copied())
            .or_else(|| {
                let before = iso_nurbs_side(*sense, next_corner(next_corner(next_corner(corner))));
                eval_iso_corner(surface, before, iso_nurbs_side(*sense, corner))
            });
        (position, vertex)
    }))
}

fn end_node(cid: usize, end: bool) -> usize {
    (cid << 1) | usize::from(end)
}

/// The patch corner after `k`, going round the four sides.
fn next_corner(k: usize) -> usize {
    match k % 4 {
        0 => 1,
        1 => 2,
        2 => 3,
        _ => 0,
    }
}

/// A side of an `IsoNURBS` face goes from one patch corner to the next. Where
/// the stored ends of its curve lie on the two corners, they give its direction.
fn patch_senses(brep: &CompressedBrep, senses: &mut [Vec<Vec<bool>>]) {
    for (face, loops) in brep.faces.iter().zip(senses) {
        let (Some(patch), Some(lp), Some(sides)) = (
            patch_corners(face, brep),
            face.loops.first(),
            loops.first_mut(),
        ) else {
            continue;
        };
        for (k, (&cid, forward)) in lp.curves.iter().zip(sides).take(4).enumerate() {
            let Some(CompressedCurveEnds::Vertices { start, end }) =
                brep.curves.get(cid).map(|curve| curve.ends)
            else {
                continue;
            };
            let (Some(&start), Some(&end), Some(from), Some(to)) = (
                brep.vertices.get(start),
                brep.vertices.get(end),
                patch[k % 4].0,
                patch[next_corner(k)].0,
            ) else {
                continue;
            };
            let meets = |a, b| vec_dist(a, b) <= brep.tolerance;
            let along = meets(start, from) && meets(end, to);
            let against = meets(end, from) && meets(start, to);
            if along != against {
                *forward = along;
            }
        }
    }
}

/// Which loops to walk backwards, per face and loop.
///
/// A loop whose orientation flag differs from the face flag is stored against
/// the face normal. The two uses of a shared edge then run opposite ways; where
/// the flags leave them equal, the loops that the fewest faces disagree with are
/// turned.
fn reversed_loops(brep: &CompressedBrep, senses: &[Vec<Vec<bool>>]) -> Vec<Vec<bool>> {
    let stated: Vec<bool> = brep
        .faces
        .iter()
        .flat_map(|face| {
            face.loops
                .iter()
                .map(|lp| lp.orientation_with_surface != face.orientation_surface_with_shell)
        })
        .collect();
    let mut uses: Vec<Vec<(usize, bool)>> = vec![Vec::new(); brep.curves.len()];
    let loops = brep
        .faces
        .iter()
        .zip(senses)
        .flat_map(|(face, forward)| face.loops.iter().zip(forward));
    for (id, ((lp, forward), &turned)) in loops.zip(&stated).enumerate() {
        for (&cid, &fwd) in lp.curves.iter().zip(forward) {
            if let Some(list) = uses.get_mut(cid) {
                list.push((id, fwd != turned));
            }
        }
    }

    // Union-find over the loops; `odd` says a loop turns against its parent.
    let mut parent: Vec<usize> = (0..stated.len()).collect();
    let mut odd = vec![false; stated.len()];
    let find = |parent: &mut [usize], odd: &mut [bool], mut node: usize| {
        let mut turned = false;
        while let Some(&up) = parent.get(node) {
            if up == node {
                break;
            }
            let Some(&above) = parent.get(up) else {
                break;
            };
            if above != up {
                let joined = odd.get(node).copied().unwrap_or(false)
                    != odd.get(up).copied().unwrap_or(false);
                if let (Some(slot), Some(flag)) = (parent.get_mut(node), odd.get_mut(node)) {
                    *slot = above;
                    *flag = joined;
                }
                continue;
            }
            turned = turned != odd.get(node).copied().unwrap_or(false);
            node = up;
        }
        (node, turned)
    };
    for pair in &uses {
        let &[(a, a_fwd), (b, b_fwd)] = pair.as_slice() else {
            continue;
        };
        let (ra, ta) = find(&mut parent, &mut odd, a);
        let (rb, tb) = find(&mut parent, &mut odd, b);
        if ra != rb {
            if let (Some(slot), Some(flag)) = (parent.get_mut(rb), odd.get_mut(rb)) {
                *slot = ra;
                *flag = (ta != tb) != (a_fwd == b_fwd);
            }
        }
    }

    // Each connected group keeps the direction that most of its loops state.
    let resolved: Vec<(usize, bool)> = (0..stated.len())
        .map(|id| find(&mut parent, &mut odd, id))
        .collect();
    let mut balance = vec![0_isize; stated.len()];
    for &(root, turned) in &resolved {
        if let Some(count) = balance.get_mut(root) {
            if let Some(next) = count.checked_add(if turned { -1 } else { 1 }) {
                *count = next;
            }
        }
    }
    let mut flat = resolved
        .iter()
        .zip(&stated)
        .map(|(&(root, turned), &flag)| {
            let group_turns = balance.get(root).is_some_and(|&count| count < 0);
            (flag != turned) != group_turns
        });
    brep.faces
        .iter()
        .map(|face| flat.by_ref().take(face.loops.len()).collect())
        .collect()
}

/// Converts a decoded [`CompressedBrep`] into a normalized [`BodyInput`] for
/// shared topology/surface/curve lowering into CADIR.
pub(super) fn compressed_brep_to_input(
    brep: &CompressedBrep,
    losses: &mut Vec<BodyLoss>,
) -> BodyInput {
    for w in &brep.warnings {
        match w {
            CompressedReadWarning::PseudoUniformKnots {
                face_index,
                axis,
                raw,
            } => losses.push(BodyLoss::SurfaceUnsupported(format!(
                "compressed face #{face_index} {axis}-knots use pseudo-uniform encoding (raw={raw:?}); reconstructed from boundary span ratios"
            ))),
            CompressedReadWarning::ZeroWeightBits { face_index } => {
                losses.push(BodyLoss::SurfaceUnsupported(format!(
                    "compressed rational face #{face_index} declared zero weight bits; treated as non-rational"
                )));
            }
            CompressedReadWarning::AnaTorusVertexLoopAmbiguous { face_index } => {
                losses.push(BodyLoss::TopologyMalformed(format!(
                    "compressed torus face #{face_index} has inline single-line loop exceeding point tolerance"
                )));
            }
            CompressedReadWarning::ShellOrderFlagsMismatch { shell_index } => {
                losses.push(BodyLoss::TopologyMalformed(format!(
                    "compressed shell #{shell_index} iso order flags do not match face storage"
                )));
            }
        }
    }

    let mut senses = traversal_senses(&brep.faces, &brep.curves);

    let mut body = BodyInput {
        kind_hint: None,
        name: brep
            .content_base
            .base
            .as_ref()
            .map(|b| b.name.clone())
            .filter(|s| !s.is_empty()),
        ..BodyInput::default()
    };

    for (vi, &pos) in brep.vertices.iter().enumerate() {
        let explicit = brep.vertex_tolerances.get(vi).copied().flatten();
        body.vertices.push(VertexInput {
            position: pos,
            tolerance: explicit,
            spread_tolerance: None,
        });
    }

    patch_senses(brep, &mut senses);
    let mut corners = Corners::trace(brep, &mut senses);
    let mut deduced_curves: HashMap<usize, CurveInput> = HashMap::new();
    let mut deduced_arcs: HashMap<usize, ResolvedArc> = HashMap::new();
    let mut analytic_surfaces: Vec<Option<AnalyticSurface>> = vec![None; brep.faces.len()];

    // Pass 1: the sides of the IsoNURBS faces, from the patch itself.
    for (fi, face) in brep.faces.iter().enumerate() {
        let CompressedFaceKind::IsoNurbs {
            sense,
            surface,
            loop_vertices,
        } = &face.kind
        else {
            continue;
        };
        let Some(lp) = face.loops.first() else {
            continue;
        };
        for (k, &cid) in lp.curves.iter().take(4).enumerate() {
            let forward = senses
                .get(fi)
                .and_then(|loops| loops.first())
                .and_then(|sides| sides.get(k))
                .copied()
                .unwrap_or(true);
            let next_k = k.checked_add(1).unwrap_or(0) % 4;
            // Corner `vi` joins side `vi - 1` to side `vi`.
            let Some(patch) = patch_corners(face, brep) else {
                continue;
            };
            let [from, to] = [patch[k % 4].0, patch[next_k].0];
            if let Some(vid) = loop_vertices.get(k).copied().flatten() {
                corners.name(end_node(cid, !forward), vid);
            }
            if let Some(vid) = loop_vertices.get(next_k).copied().flatten() {
                corners.name(end_node(cid, forward), vid);
            }
            let (Some(from), Some(to), Some(curve)) = (from, to, brep.curves.get(cid)) else {
                continue;
            };
            corners.at_or_insert(cid, !forward, from, &mut body.vertices);
            corners.at_or_insert(cid, forward, to, &mut body.vertices);
            if deduced_curves.contains_key(&cid) {
                continue;
            }
            let Some((start, end)) = corners.positions(cid, &body.vertices) else {
                continue;
            };
            match curve.kind {
                // Every side of the patch is its boundary curve, also a side
                // that a neighbor face stores as implicit.
                CompressedCurveKind::IsoBoundary { .. } | CompressedCurveKind::Implicit { .. } => {
                    let side = iso_nurbs_side(*sense, k);
                    let Some((degree, mut knots, mut poles, mut weights)) =
                        extract_boundary_curve(surface, side)
                    else {
                        continue;
                    };
                    let (Some(&first), Some(&last)) = (poles.first(), poles.last()) else {
                        continue;
                    };
                    if vec_dist(first, end) < vec_dist(first, start)
                        && vec_dist(last, start) < vec_dist(last, end)
                    {
                        if let (Some(&k0), Some(&k1)) = (knots.first(), knots.last()) {
                            reverse_spline_lanes(
                                &mut knots,
                                &mut poles,
                                weights.as_deref_mut(),
                                [k0, k1],
                            );
                        }
                    }
                    let order = usize::try_from(degree).unwrap_or(0);
                    let param =
                        knot_domain(&knots, order, poles.len()).map(|interval| CurveParam {
                            interval,
                            coeff_a: 1.0,
                            coeff_b: 0.0,
                        });
                    deduced_curves.insert(
                        cid,
                        CurveInput {
                            transform: None,
                            param,
                            kind: CurveInputKind::Nurbs {
                                degree,
                                knots,
                                poles,
                                weights,
                                closed: false,
                            },
                        },
                    );
                }
                _ => {}
            }
        }
    }

    let mut resolved_ends: Vec<Option<([f64; 3], [f64; 3])>> = (0..brep.curves.len())
        .map(|cid| {
            corners.positions(cid, &body.vertices).or_else(|| {
                brep.curves
                    .get(cid)
                    .and_then(|c| curve_endpoints(c, &brep.vertices, None))
            })
        })
        .collect();

    // Pass 2: rebuild analytic surfaces and deduce IsoFace implicit 3rd/4th curves
    // across up to two passes so faces referring to later faces' deduced edges resolve.
    for _pass in 0..2 {
        let mut progress = false;
        for (fi, face) in brep.faces.iter().enumerate() {
            if analytic_surfaces.get(fi).and_then(|s| s.as_ref()).is_none() {
                if let Some(surf) = build_analytic_face_surface(
                    face,
                    &brep.curves,
                    &resolved_ends,
                    &deduced_arcs,
                    &brep.vertices,
                    brep.tolerance,
                ) {
                    if matches!(face.kind, CompressedFaceKind::IsoCylinder)
                        && matches!(surf, AnalyticSurface::Torus { .. })
                    {
                        losses.push(BodyLoss::SurfaceUnsupported(format!(
                            "compressed face #{fi} is stored as a cylinder with two arc sides; read as the torus they span"
                        )));
                    }
                    if let Some(slot) = analytic_surfaces.get_mut(fi) {
                        *slot = Some(surf);
                        progress = true;
                    }
                }
            }
            if !face.kind.is_iso() || matches!(face.kind, CompressedFaceKind::IsoNurbs { .. }) {
                continue;
            }
            let Some(surf) = analytic_surfaces.get(fi).and_then(|s| s.as_ref()) else {
                continue;
            };
            let Some(lp) = face.loops.first() else {
                continue;
            };
            if lp.curves.len() != 4 {
                continue;
            }
            // The walk starts from the corners between the stored sides, so
            // their directions follow the vertices traced by now.
            let ends: Vec<Option<(usize, usize)>> = lp
                .curves
                .iter()
                .map(|&cid| Some((corners.at(cid, false)?, corners.at(cid, true)?)))
                .collect();
            if let Some(sides) = senses.get_mut(fi).and_then(|loops| loops.first_mut()) {
                *sides = chained_senses(&ends, sides);
            }
            let forward = |side: usize| {
                senses
                    .get(fi)
                    .and_then(|loops| loops.first())
                    .and_then(|sides| sides.get(side))
                    .copied()
                    .unwrap_or(true)
            };
            let c2 = lp.curves[2];
            let c3 = lp.curves[3];
            let third_open = matches!(
                brep.curves.get(c2).map(|c| &c.kind),
                Some(CompressedCurveKind::Implicit { .. })
            ) && !deduced_curves.contains_key(&c2);
            let fourth_open = matches!(
                brep.curves.get(c3).map(|c| &c.kind),
                Some(CompressedCurveKind::Implicit { .. })
            ) && !deduced_curves.contains_key(&c3);
            if !third_open && !fourth_open {
                continue;
            }
            let (Some(s1), Some(s2)) = (
                sample_curve_for_walk(
                    lp.curves[0],
                    &brep.curves,
                    &resolved_ends,
                    &deduced_arcs,
                    &brep.vertices,
                    brep.tolerance,
                ),
                sample_curve_for_walk(
                    lp.curves[1],
                    &brep.curves,
                    &resolved_ends,
                    &deduced_arcs,
                    &brep.vertices,
                    brep.tolerance,
                ),
            ) else {
                continue;
            };
            let (Some(&s1_first), Some(&s1_last), Some(&s2_first), Some(&s2_last)) =
                (s1.first(), s1.last(), s2.first(), s2.last())
            else {
                continue;
            };
            let first_fwd = forward(0);
            let a = if first_fwd { s1_first } else { s1_last };
            let second_fwd = forward(1);
            let c_pt = if second_fwd { s2_last } else { s2_first };
            let Some((ua, va)) = surf.invert(a, 0.0, 0.0) else {
                continue;
            };
            let mut ub = ua;
            let mut vb = va;
            let n1 = s1.len();
            for step in 1..n1 {
                let idx = if first_fwd {
                    step
                } else if let Some(v) = n1.checked_sub(1).and_then(|m| m.checked_sub(step)) {
                    v
                } else {
                    continue;
                };
                if let Some(&pt) = s1.get(idx) {
                    if let Some((nu, nv)) = surf.invert(pt, ub, vb) {
                        ub = nu;
                        vb = nv;
                    }
                }
            }
            let mut uc = ub;
            let mut vc = vb;
            let n2 = s2.len();
            for step in 1..n2 {
                let idx = if second_fwd {
                    step
                } else if let Some(v) = n2.checked_sub(1).and_then(|m| m.checked_sub(step)) {
                    v
                } else {
                    continue;
                };
                if let Some(&pt) = s2.get(idx) {
                    if let Some((nu, nv)) = surf.invert(pt, uc, vc) {
                        uc = nu;
                        vc = nv;
                    }
                }
            }
            let du1 = ub - ua;
            let dv1 = vb - va;
            let du2 = uc - ub;
            let dv2 = vc - vb;
            let ud = uc - du1;
            let vd = vc - dv1;
            // The fourth corner closes the parameter rectangle where no loop
            // names it.
            let d_pt = face
                .common_vertex
                .and_then(|cv| brep.vertices.get(cv).copied())
                .or_else(|| {
                    let vertex = corners.at(c2, forward(2))?;
                    body.vertices.get(vertex).map(|v| v.position)
                })
                .unwrap_or_else(|| surf.eval(ud, vd));
            if let Some(cv) = face.common_vertex {
                corners.name(end_node(c2, forward(2)), cv);
            }
            corners.at_or_insert(c2, !forward(2), c_pt, &mut body.vertices);
            let vd_idx = corners.at_or_insert(c2, forward(2), d_pt, &mut body.vertices);
            corners.at_or_insert(c3, forward(3), a, &mut body.vertices);
            corners.name(end_node(c3, !forward(3)), vd_idx);
            if third_open {
                let (start, end, from, to) = if forward(2) {
                    (c_pt, d_pt, (uc, vc), (ud, vd))
                } else {
                    (d_pt, c_pt, (ud, vd), (uc, vc))
                };
                let side = surf
                    .iso_curve(start, end, from.0, from.1, to.0, to.1)
                    .or_else(|| collapsed_side(surf, start, end, from, to, brep.tolerance));
                if let Some(ci) = side {
                    if let CurveInputKind::Circle { radius } = ci.kind {
                        if let Some(t) = ci.transform {
                            let sweep = ci.param.map_or(0.0, |p| p.interval[1] - p.interval[0]);
                            deduced_arcs.insert(
                                c2,
                                ResolvedArc {
                                    center: [t[0][3], t[1][3], t[2][3]],
                                    u: [t[0][0], t[1][0], t[2][0]],
                                    v: [t[0][1], t[1][1], t[2][1]],
                                    radius,
                                    sweep,
                                },
                            );
                        }
                    }
                    deduced_curves.insert(c2, ci);
                    if let Some(slot) = resolved_ends.get_mut(c2) {
                        *slot = Some((start, end));
                    }
                    progress = true;
                }
            }
            if fourth_open {
                let near = (ud, vd);
                let far = (ud - du2, vd - dv2);
                let (start, end, from, to) = if forward(3) {
                    (d_pt, a, near, far)
                } else {
                    (a, d_pt, far, near)
                };
                let side = surf
                    .iso_curve(start, end, from.0, from.1, to.0, to.1)
                    .or_else(|| collapsed_side(surf, start, end, from, to, brep.tolerance));
                if let Some(ci) = side {
                    if let CurveInputKind::Circle { radius } = ci.kind {
                        if let Some(t) = ci.transform {
                            let sweep = ci.param.map_or(0.0, |p| p.interval[1] - p.interval[0]);
                            deduced_arcs.insert(
                                c3,
                                ResolvedArc {
                                    center: [t[0][3], t[1][3], t[2][3]],
                                    u: [t[0][0], t[1][0], t[2][0]],
                                    v: [t[0][1], t[1][1], t[2][1]],
                                    radius,
                                    sweep,
                                },
                            );
                        }
                    }
                    deduced_curves.insert(c3, ci);
                    if let Some(slot) = resolved_ends.get_mut(c3) {
                        *slot = Some((start, end));
                    }
                    progress = true;
                }
            }
        }
        if !progress {
            break;
        }
    }

    // The sides of a plane that no walk settled are straight.
    for face in &brep.faces {
        if !matches!(face.kind, CompressedFaceKind::IsoPlane { .. }) {
            continue;
        }
        for &cid in face.loops.iter().flat_map(|lp| &lp.curves) {
            if deduced_curves.contains_key(&cid)
                || !matches!(
                    brep.curves.get(cid).map(|c| &c.kind),
                    Some(CompressedCurveKind::Implicit { .. })
                )
            {
                continue;
            }
            if let Some((start, end)) = corners.positions(cid, &body.vertices) {
                if let Some(line) = make_line_curve(start, end) {
                    deduced_curves.insert(cid, line);
                    if let Some(slot) = resolved_ends.get_mut(cid) {
                        *slot = Some((start, end));
                    }
                }
            }
        }
    }

    // Pass 3: lower every referenced compressed curve into one shared `EdgeInput`.
    let mut curve_to_edge: HashMap<usize, usize> = HashMap::new();
    let mut referenced_curves: HashSet<usize> = HashSet::new();
    for face in &brep.faces {
        for lp in &face.loops {
            for &cid in &lp.curves {
                referenced_curves.insert(cid);
            }
        }
    }
    let pt_tol = (brep.tolerance / 100.0).max(MIN_POINT_TOL);
    let mut sorted_cids: Vec<usize> = referenced_curves.into_iter().collect();
    sorted_cids.sort_unstable();
    for cid in sorted_cids {
        let curve_idx = build_curve_input(
            cid,
            &CurveSources {
                curves: &brep.curves,
                vertices: &brep.vertices,
                body_tol: brep.tolerance,
                resolved_ends: &resolved_ends,
                deduced: &deduced_curves,
            },
            &mut body.curves,
            0,
            losses,
        );
        // A curve with no loop partner and no stored ends has its own ends.
        let stored = match brep.curves.get(cid).map(|c| c.ends) {
            Some(CompressedCurveEnds::Vertices { start, end }) => Some([start, end]),
            _ => None,
        };
        let [sv, ev] = [false, true].map(|end| {
            stored
                .map(|ends| ends[usize::from(end)])
                .or_else(|| corners.at(cid, end))
                .or_else(|| {
                    let (p0, p1) = resolved_ends.get(cid).copied().flatten()?;
                    let position = if end { p1 } else { p0 };
                    Some(corners.at_or_insert(cid, end, position, &mut body.vertices))
                })
        });
        let is_full_circle = matches!(
            brep.curves.get(cid).map(|c| &c.kind),
            Some(CompressedCurveKind::Circle(
                crate::model::geomz::CompressedCircle::ParticularFull { .. }
            ))
        );
        let degenerate = !is_full_circle
            && matches!(
                brep.curves.get(cid).map(|c| &c.kind),
                Some(CompressedCurveKind::Line)
            )
            && match (sv, ev) {
                (Some(a), Some(b)) => match (body.vertices.get(a), body.vertices.get(b)) {
                    (Some(va), Some(vb)) => vec_dist(va.position, vb.position) < pt_tol,
                    _ => false,
                },
                _ => false,
            };
        let trim = curve_idx
            .and_then(|ci| body.curves.get(ci))
            .and_then(|c| c.param.map(|p| p.interval));
        let edge_idx = body.edges.len();
        body.edges.push(EdgeInput {
            curve: curve_idx,
            trim,
            start_vertex: sv,
            end_vertex: ev,
            tolerance: Some(brep.tolerance),
            degenerate,
        });
        curve_to_edge.insert(cid, edge_idx);
    }

    // Pass 4: record connex/shell grouping.
    for (cx_idx, connex) in brep.connexes.iter().enumerate() {
        for _shell in &connex.shells {
            body.shell_closed.push(None);
            body.shell_connex.push(cx_idx);
        }
    }

    // Pass 5: emit faces and loops with consistent coedge orientations. Every
    // edge now has its vertices, so every loop is chained over them.
    let senses: Vec<Vec<Vec<bool>>> = brep
        .faces
        .iter()
        .zip(senses)
        .map(|(face, loops)| {
            face.loops
                .iter()
                .zip(loops)
                .map(|(lp, ruled)| {
                    let ends: Vec<Option<(usize, usize)>> = lp
                        .curves
                        .iter()
                        .map(|cid| {
                            let edge = body.edges.get(*curve_to_edge.get(cid)?)?;
                            Some((edge.start_vertex?, edge.end_vertex?))
                        })
                        .collect();
                    chained_senses(&ends, &ruled)
                })
                .collect()
        })
        .collect();
    let reversed = reversed_loops(brep, &senses);
    // Faces are numbered by their place in the body, as meshes and styles count
    // them: connex by connex and shell by shell in the shell's face order. A
    // shell stores its isoparametric faces first, so this is not storage order.
    let ordered = brep
        .connexes
        .iter()
        .flat_map(|connex| &connex.shells)
        .flat_map(|shell| shell.shell_order.as_ref().unwrap_or(&shell.face_indices));
    for &fi in ordered {
        let Some(face) = brep.faces.get(fi) else {
            continue;
        };
        let surface_idx = match &face.kind {
            CompressedFaceKind::IsoNurbs { surface, .. }
            | CompressedFaceKind::AnaNurbs { surface } => {
                let sidx = body.surfaces.len();
                body.surfaces.push(nurbs_surface_input(surface));
                Some(sidx)
            }
            CompressedFaceKind::AnaGeneric { surface } => {
                convert_generic_surface(surface, fi, losses).map(|si| {
                    let sidx = body.surfaces.len();
                    body.surfaces.push(si);
                    sidx
                })
            }
            _ => analytic_surfaces
                .get(fi)
                .and_then(|s| s.as_ref())
                .map(|surf| {
                    let sidx = body.surfaces.len();
                    let si = surf.to_surface_input(&mut body.curves);
                    body.surfaces.push(si);
                    sidx
                }),
        };
        // A face without a surface is not built, and keeps its number.
        if surface_idx.is_none() {
            body.faces.push(FaceInput {
                shell_index: face.shell_index,
                ..FaceInput::default()
            });
            continue;
        }

        let mut loops_out = Vec::with_capacity(face.loops.len());
        for (li, lp) in face.loops.iter().enumerate() {
            // Single degenerate line loop represents a pole/apex vertex loop.
            if lp.curves.len() == 1 {
                let cid = lp.curves[0];
                if let Some(&eid) = curve_to_edge.get(&cid) {
                    if body.edges.get(eid).is_some_and(|e| e.degenerate) {
                        if let Some(sv) = body.edges.get(eid).and_then(|e| e.start_vertex) {
                            loops_out.push(LoopInput {
                                vertex_only: Some(sv),
                                coedges: Vec::new(),
                            });
                            continue;
                        }
                    }
                }
            }
            let turn = reversed
                .get(fi)
                .and_then(|loops| loops.get(li))
                .copied()
                .unwrap_or(false);
            let mut coedges: Vec<CoedgeInput> = lp
                .curves
                .iter()
                .enumerate()
                .filter_map(|(k, cid)| {
                    Some(CoedgeInput {
                        edge_index: *curve_to_edge.get(cid)?,
                        same_sense: senses
                            .get(fi)
                            .and_then(|loops| loops.get(li))
                            .and_then(|sides| sides.get(k))
                            .copied()
                            .unwrap_or(true)
                            != turn,
                        pcurve: None,
                    })
                })
                .collect();
            if turn {
                coedges.reverse();
            }
            loops_out.push(LoopInput {
                vertex_only: None,
                coedges,
            });
        }
        let outer_loop = (loops_out.len() == 1).then_some(0);
        body.faces.push(FaceInput {
            shell_index: face.shell_index,
            surface: surface_idx,
            same_sense: face.orientation_surface_with_shell,
            tolerance: Some(brep.tolerance),
            name: None,
            trim: None,
            outer_loop,
            lists_loops: !face.loops.is_empty(),
            loops: loops_out,
        });
    }

    body
}

fn convert_generic_surface(
    raw: &PlainSurface,
    face_index: usize,
    losses: &mut Vec<BodyLoss>,
) -> Option<SurfaceInput> {
    let tx_of = |t: &crate::model::common::Transform3d| {
        transform_3d_to_ir(t, 1.0)
            .ok()
            .map(cadmpeg_ir::transform::Transform::affine_rows)
    };
    let uv_of = |u: &crate::model::common::UvParameterization| UvParam {
        swap_uv: u.swap_uv,
        domain: [u.domain.min, u.domain.max],
        u_coeff_a: u.u_coeff_a,
        v_coeff_a: u.v_coeff_a,
        u_coeff_b: u.u_coeff_b,
        v_coeff_b: u.v_coeff_b,
    };
    match raw {
        PlainSurface::Plane(p) => Some(SurfaceInput {
            transform: tx_of(&p.transform),
            uv_param: Some(UvParam {
                swap_uv: false,
                domain: [p.domain.min, p.domain.max],
                u_coeff_a: p.u_coeff_a,
                v_coeff_a: p.v_coeff_a,
                u_coeff_b: p.u_coeff_b,
                v_coeff_b: p.v_coeff_b,
            }),
            kind: SurfaceInputKind::Plane,
        }),
        PlainSurface::Cylinder {
            transform,
            uv,
            radius,
            ..
        } => Some(SurfaceInput {
            transform: transform.as_ref().and_then(tx_of),
            uv_param: Some(uv_of(uv)),
            kind: SurfaceInputKind::Cylinder { radius: *radius },
        }),
        PlainSurface::Cone {
            transform,
            uv,
            bottom_radius,
            semi_angle,
            ..
        } => Some(SurfaceInput {
            transform: transform.as_ref().and_then(tx_of),
            uv_param: Some(uv_of(uv)),
            kind: SurfaceInputKind::Cone {
                radius_at_origin: *bottom_radius,
                semi_angle: *semi_angle,
            },
        }),
        PlainSurface::Sphere {
            transform,
            uv,
            radius,
            ..
        } => Some(SurfaceInput {
            transform: transform.as_ref().and_then(tx_of),
            uv_param: Some(uv_of(uv)),
            kind: SurfaceInputKind::Sphere { radius: *radius },
        }),
        PlainSurface::Torus {
            transform,
            uv,
            major_radius,
            minor_radius,
            ..
        } => Some(SurfaceInput {
            transform: transform.as_ref().and_then(tx_of),
            uv_param: Some(uv_of(uv)),
            kind: SurfaceInputKind::Torus {
                major_radius: *major_radius,
                minor_radius: *minor_radius,
            },
        }),
        PlainSurface::Nurbs {
            is_rational,
            degree_u,
            degree_v,
            control_points,
            knots_u,
            knots_v,
            ..
        } => {
            let mut poles_u_major = Vec::with_capacity(control_points.len());
            let mut weights = if *is_rational {
                Some(Vec::with_capacity(control_points.len()))
            } else {
                None
            };
            for p in control_points {
                if *is_rational {
                    let w = p[3];
                    if !w.is_finite() || w == 0.0 {
                        losses.push(BodyLoss::SurfaceUnsupported(format!(
                            "compressed generic NURBS face #{face_index} has invalid weight {w}"
                        )));
                        return None;
                    }
                    poles_u_major.push([p[0] / w, p[1] / w, p[2] / w]);
                    if let Some(ws) = &mut weights {
                        ws.push(w);
                    }
                } else {
                    poles_u_major.push([p[0], p[1], p[2]]);
                }
            }
            Some(SurfaceInput {
                transform: None,
                uv_param: None,
                kind: SurfaceInputKind::Nurbs {
                    degree_u: *degree_u,
                    degree_v: *degree_v,
                    knots_u: knots_u.clone(),
                    knots_v: knots_v.clone(),
                    poles_u_major,
                    weights,
                    closed_u: false,
                    closed_v: false,
                },
            })
        }
        other => {
            losses.push(BodyLoss::SurfaceUnsupported(format!(
                "compressed generic face #{face_index} procedural surface ({other:?}) not yet lowered"
            )));
            None
        }
    }
}

/// Converts a decoded [`CompressedWire`] into a normalized wire [`BodyInput`].
pub(super) fn compressed_wire_to_input(
    wire: &CompressedWire,
    losses: &mut Vec<BodyLoss>,
) -> BodyInput {
    let mut body = BodyInput {
        kind_hint: Some(BodyKind::Wire),
        name: wire
            .content_base
            .base
            .as_ref()
            .map(|b| b.name.clone())
            .filter(|s| !s.is_empty()),
        ..BodyInput::default()
    };
    let resolved_ends: Vec<Option<([f64; 3], [f64; 3])>> = wire
        .curves
        .iter()
        .map(|c| curve_endpoints(c, &[], None))
        .collect();
    let deduced = HashMap::new();
    let push_wire_curve = |cid: usize, body: &mut BodyInput, losses: &mut Vec<BodyLoss>| {
        let Some(ci) = build_curve_input(
            cid,
            &CurveSources {
                curves: &wire.curves,
                vertices: &[],
                body_tol: wire.tolerance,
                resolved_ends: &resolved_ends,
                deduced: &deduced,
            },
            &mut body.curves,
            0,
            losses,
        ) else {
            return;
        };
        let (sv, ev) = if let Some((p0, p1)) = resolved_ends.get(cid).copied().flatten() {
            let s = body.vertices.len();
            body.vertices.push(VertexInput {
                position: p0,
                tolerance: None,
                spread_tolerance: None,
            });
            let e = body.vertices.len();
            body.vertices.push(VertexInput {
                position: p1,
                tolerance: None,
                spread_tolerance: None,
            });
            (Some(s), Some(e))
        } else {
            (None, None)
        };
        let trim = body
            .curves
            .get(ci)
            .and_then(|c| c.param.map(|p| p.interval));
        body.wire_edges.push(WireEdgeInput {
            curve: Some(ci),
            trim,
            start_vertex: sv,
            end_vertex: ev,
            tolerance: Some(wire.tolerance),
        });
    };

    if let Some(CompressedCurve {
        kind: CompressedCurveKind::Composite(comp),
        ..
    }) = wire.curves.get(wire.root_curve)
    {
        for &m in &comp.members {
            push_wire_curve(m, &mut body, losses);
        }
    } else {
        push_wire_curve(wire.root_curve, &mut body, losses);
    }
    body
}

#[cfg(test)]
mod tests {
    use super::{
        build_ana_cone, chained_senses, collapsed_side, compressed_brep_to_input, patch_senses,
        ring_torus_of_arcs, traversal_senses, AnalyticSurface, Corners, ResolvedArc,
    };
    use crate::bodies::input::CurveInputKind;
    use crate::model::geom::BaseTopology;
    use crate::model::geomz::{
        CompressedBrep, CompressedConnex, CompressedCurve, CompressedCurveEnds,
        CompressedCurveKind, CompressedFace, CompressedFaceKind, CompressedLoop,
        CompressedNurbsSurface, CompressedShell, KnotForm,
    };

    /// One `IsoNURBS` face, an arch over `u` and straight along `v`, with four
    /// implicit sides.
    fn arch_patch() -> CompressedBrep {
        let control_points: Vec<[f64; 3]> = [(0.0, 0.0), (1.0, 1.0), (2.0, 0.0)]
            .into_iter()
            .flat_map(|(x, z)| [[x, 0.0, z], [x, 1.0, z]])
            .collect();
        let at = |i: usize| Some(control_points[i]);
        let surface = CompressedNurbsSurface {
            degree_u: 2,
            degree_v: 1,
            mult_u: vec![3, 3],
            mult_v: vec![2, 2],
            count_u: 3,
            count_v: 2,
            closed_u: false,
            closed_v: false,
            corners: [[at(0), at(1)], [at(4), at(5)]],
            control_points,
            knots_u: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            knots_v: vec![0.0, 0.0, 1.0, 1.0],
            knot_form_u: KnotForm::Uniform,
            knot_form_v: KnotForm::Uniform,
            weights: None,
            zero_weight_bits: false,
        };
        let base = BaseTopology {
            base: None,
            cad_id: None,
        };
        CompressedBrep {
            content_base: base.clone(),
            bbox_behavior: 0,
            tolerance: 1e-4,
            ref_bits: 4,
            iso_vertex_refs: 0,
            iso_edge_refs: 0,
            vertices: Vec::new(),
            vertex_tolerances: Vec::new(),
            curves: (0..4u8)
                .map(|side_index| CompressedCurve {
                    kind: CompressedCurveKind::Implicit {
                        face_index: 0,
                        side_index,
                    },
                    ends: CompressedCurveEnds::Omitted,
                })
                .collect(),
            faces: vec![CompressedFace {
                kind: CompressedFaceKind::IsoNurbs {
                    sense: [false; 3],
                    surface: Box::new(surface),
                    loop_vertices: [None; 4],
                },
                shell_index: 0,
                orientation_surface_with_shell: true,
                is_trimmed: true,
                loops: vec![CompressedLoop {
                    orientation_with_surface: true,
                    curves: vec![0, 1, 2, 3],
                }],
                common_vertex: None,
            }],
            face_base_topos: vec![base],
            connexes: vec![CompressedConnex {
                shells: vec![CompressedShell {
                    single_face: true,
                    face_indices: vec![0],
                    is_iso_flags: vec![true],
                    shell_order: Some(vec![0]),
                }],
            }],
            warnings: Vec::new(),
        }
    }

    #[test]
    fn stored_ends_on_the_patch_corners_give_the_direction_of_a_side() {
        let mut brep = arch_patch();
        // The ends of side 0 are stored from the second corner to the first.
        brep.vertices = vec![[0.0, 1.0, 0.0], [0.0, 0.0, 0.0]];
        brep.curves[0] = CompressedCurve {
            kind: CompressedCurveKind::Line,
            ends: CompressedCurveEnds::Vertices { start: 0, end: 1 },
        };
        let mut senses = vec![vec![vec![true; 4]]];

        patch_senses(&brep, &mut senses);

        assert_eq!(senses, vec![vec![vec![false, true, true, true]]]);
    }

    #[test]
    fn implicit_side_of_an_iso_patch_is_the_patch_boundary() {
        let input = compressed_brep_to_input(&arch_patch(), &mut Vec::new());

        let mut degrees: Vec<u32> = input
            .curves
            .iter()
            .map(|curve| match curve.kind {
                CurveInputKind::Nurbs { degree, .. } => degree,
                _ => 0,
            })
            .collect();
        degrees.sort_unstable();
        assert_eq!(degrees, vec![1, 1, 2, 2]);
    }

    #[test]
    fn known_ends_settle_directions_beside_a_curve_without_ends() {
        // The second curve runs against its stored direction; the third has none.
        let ends = [Some((0, 1)), Some((2, 1)), None];

        assert_eq!(chained_senses(&ends, &[true; 3]), vec![true, false, true]);
    }

    /// One plane face per loop. A curve is a line between two of `vertices`,
    /// or stores no end.
    fn plane_loops(
        vertices: &[[f64; 3]],
        lines: &[Option<(usize, usize)>],
        loops: &[&[usize]],
    ) -> CompressedBrep {
        let mut brep = arch_patch();
        let open = brep.curves[0].clone();
        brep.vertices = vertices.to_vec();
        brep.curves = lines
            .iter()
            .map(|line| match *line {
                Some((start, end)) => CompressedCurve {
                    kind: CompressedCurveKind::Line,
                    ends: CompressedCurveEnds::Vertices { start, end },
                },
                None => open.clone(),
            })
            .collect();
        brep.faces = loops
            .iter()
            .map(|curves| CompressedFace {
                kind: CompressedFaceKind::AnaPlane {
                    nx: 0.0,
                    ny: 0.0,
                    positive_z: true,
                },
                loops: vec![CompressedLoop {
                    orientation_with_surface: true,
                    curves: curves.to_vec(),
                }],
                ..brep.faces[0].clone()
            })
            .collect();
        brep
    }

    fn traced_senses(brep: &CompressedBrep, face: usize) -> Vec<bool> {
        let mut senses = traversal_senses(&brep.faces, &brep.curves);
        Corners::trace(brep, &mut senses);
        senses[face][0].clone()
    }

    #[test]
    fn adjacent_curves_without_ends_meet_at_their_shared_vertex() {
        // The first two faces store curve 0 from vertex 0 to vertex 1 and curve
        // 1 from vertex 0 to vertex 2. The third face refers to both, so it
        // goes along curve 0 to vertex 0 and on along curve 1. Vertex 1 is
        // nearer to vertex 2 than vertex 0 is.
        let brep = plane_loops(
            &[
                [0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [4.0, 1.0, 0.0],
                [-1.0, 1.0, 0.0],
                [4.0, -1.0, 0.0],
            ],
            &[
                None,
                None,
                Some((1, 3)),
                Some((3, 0)),
                Some((2, 4)),
                Some((4, 0)),
                None,
                None,
            ],
            &[&[0, 2, 3], &[1, 4, 5], &[0, 1, 6, 7]],
        );

        assert_eq!(traced_senses(&brep, 2)[..2], [false, true]);
    }

    #[test]
    fn a_neighbour_with_one_placed_end_gives_no_direction() {
        // The first three faces place both ends of curve 3 and only the end of
        // curves 0 and 6. The last face refers to all three and goes along each
        // from its end to its start.
        let brep = plane_loops(
            &[
                [5.0, 4.0, 1.0],
                [9.0, 0.0, 5.0],
                [9.0, 1.0, 6.0],
                [2.0, 9.0, 10.0],
                [1.0, 5.0, 9.0],
                [8.0, 9.0, 9.0],
            ],
            &[
                None,
                Some((0, 3)),
                None,
                None,
                Some((1, 4)),
                Some((4, 2)),
                None,
                Some((2, 5)),
                None,
            ],
            &[&[0, 1, 2], &[3, 4, 5], &[6, 7, 8], &[0, 3, 6]],
        );

        assert_eq!(traced_senses(&brep, 3), [false, false, false]);
    }

    #[test]
    fn a_curve_without_ends_does_not_join_the_next_one_before_it_has_a_direction() {
        // Curve 1 is stored from vertex 0 to an end that names no vertex. The
        // last face goes along curve 0 to vertex 0 and on along curve 1, whose
        // direction is not yet known when curve 0 gets its own.
        let brep = plane_loops(
            &[
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 1.0, 0.0],
            ],
            &[
                None,
                None,
                Some((1, 3)),
                Some((3, 0)),
                Some((2, 0)),
                None,
                None,
            ],
            &[&[0, 2, 3], &[4, 1, 5], &[0, 1, 6]],
        );

        assert_eq!(traced_senses(&brep, 2)[..2], [false, true]);
    }

    #[test]
    fn a_curve_without_ends_meets_either_end_of_the_previous_one() {
        // Curve 0 is stored from an end that names no vertex to vertex 0, and
        // curve 1 from vertex 0 to vertex 2. The last face starts with curve 1
        // and ends with curve 0, both from start to end.
        let brep = plane_loops(
            &[
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 1.0, 0.0],
                [0.0, 2.0, 0.0],
            ],
            &[
                None,
                None,
                Some((0, 3)),
                None,
                Some((2, 4)),
                Some((4, 0)),
                None,
            ],
            &[&[0, 2, 3], &[1, 4, 5], &[1, 6, 0]],
        );

        assert_eq!(traced_senses(&brep, 2), [true, true, true]);
    }

    #[test]
    fn two_arcs_of_a_ring_torus_give_the_torus() {
        let meridian = ResolvedArc {
            center: [5.0, 0.0, 0.0],
            u: [1.0, 0.0, 0.0],
            v: [0.0, 0.0, 1.0],
            radius: 1.0,
            sweep: 1.0,
        };
        let parallel = ResolvedArc {
            center: [0.0, 0.0, 0.0],
            u: [1.0, 0.0, 0.0],
            v: [0.0, 1.0, 0.0],
            radius: 6.0,
            sweep: 1.0,
        };

        match ring_torus_of_arcs(meridian, parallel, 1e-6) {
            Some(AnalyticSurface::Torus { major, minor, .. }) => {
                assert!((major - 5.0).abs() < 1e-12 && (minor - 1.0).abs() < 1e-12);
            }
            _ => panic!("torus"),
        }
        assert!(ring_torus_of_arcs(parallel, meridian, 1e-6).is_none());
    }

    #[test]
    fn iso_side_of_no_length_is_a_point() {
        let plane = AnalyticSurface::Plane {
            origin: [0.0; 3],
            x: [1.0, 0.0, 0.0],
            y: [0.0, 1.0, 0.0],
            z: [0.0, 0.0, 1.0],
        };
        let at = [1.0, 2.0, 0.0];
        let side = collapsed_side(&plane, at, at, (1.0, 2.0), (1.0, 2.0), 1e-4);

        assert!(matches!(
            side.map(|c| c.kind),
            Some(CurveInputKind::Degenerate { point }) if point == at
        ));
        assert!(collapsed_side(&plane, at, at, (1.0, 2.0), (3.0, 2.0), 1e-4).is_none());
    }

    fn cone(axis_point: [f64; 3], apex: [f64; 3], pts: &[[f64; 3]]) -> ([f64; 3], f64) {
        match build_ana_cone(axis_point, apex, pts, 1e-4) {
            Some(AnalyticSurface::Cone { apex, tan_half, .. }) => (apex, tan_half),
            _ => panic!("cone"),
        }
    }

    #[test]
    fn cone_goes_through_its_boundary_when_the_stored_point_is_not_its_apex() {
        let tan = 3.0_f64.sqrt();
        let pts = [[3.0, 0.0, 0.0], [0.0, 3.0 + tan * 0.5, 0.5]];
        // The stored point is the mirror image of the apex in the first circle.
        let (apex, tan_half) = cone([0.0, 0.0, 0.0], [0.0, 0.0, 3.0 / tan], &pts);

        assert!((tan_half - tan).abs() < 1e-9);
        assert!((apex[2] + 3.0 / tan).abs() < 1e-9);
        assert!(apex[0].abs() < 1e-12 && apex[1].abs() < 1e-12);
    }

    #[test]
    fn cone_keeps_its_angle_when_the_apex_is_far_away() {
        let axis = [0.6, 0.8, 0.0];
        let distance = 1.8e9;
        let radius = 7.88;
        let apex = axis.map(|c| -distance * c);
        let pts = [
            [0.0, 0.0, radius],
            [
                axis[0] * 8.0,
                axis[1] * 8.0,
                radius * (1.0 + 8.0 / distance),
            ],
        ];
        let (_, tan_half) = cone([0.0, 0.0, 0.0], apex, &pts);

        assert!((tan_half * distance / radius - 1.0).abs() < 1e-6);
    }
}
