// SPDX-License-Identifier: Apache-2.0
//! Charrot–Gregory transfinite evaluation of native vertex-blend surfaces
//! (`ProceduralSurfaceDefinition::VertexBlend`) without a solved spline cache.
//!
//! A vertex-blend surface stores a closed cyclic sequence of `M >= 3` boundary
//! records (`circle`, `pcurve`, `plane`, `exact`, or `deg`). This module maps
//! the closed loop onto a regular `M`-gon centered at `(0.5, 0.5)` inside the
//! canonical parameter square `[0, 1] x [0, 1]`, and evaluates the patch with
//! Charrot–Gregory rational corner blending over Hermite side ribbons so that:
//! - every boundary curve is interpolated accurately along its polygon edge,
//! - the surface normal agrees with the adjacent support/fillet normal along
//!   every boundary edge (`G¹` continuity), and
//! - the mapping is smooth and non-singular across the polygon interior and
//!   boundary edges.

use std::f64::consts::TAU;

use super::admission::EvaluationAdmission;
use super::model_surface_point::{model_surface_jet, SurfaceOrder};
use super::{
    admit_lanes, admit_point, model_curve_differential_by_id, pcurve_point_and_tangent,
    EvaluationFailure, SurfaceFirstOrder, UNREACHED_POINT,
};
use crate::geometry::blends::{VertexBlendBoundary, VertexBlendBoundaryGeometry};
use crate::geometry::nurbs::{nurbs_curve_parameter_domain, nurbs_pcurve_parameter_domain};
use crate::geometry::pcurve::PcurveGeometry;
use crate::geometry::surface_payloads::VertexBlendSurfacePayload;
use crate::geometry::{CurveGeometry, SolvedCurveGeometry};
use crate::index::ModelIndex;
use crate::math::portable::Portable;
use crate::math::{Point3, Vector3};
use crate::scalar::{FinitePoint3, FiniteReal, FiniteVector3};

/// Center of the canonical regular `M`-gon inside `[0, 1]^2`.
pub const DOMAIN_CENTER: [f64; 2] = [0.5, 0.5];
/// Circumradius of the canonical regular `M`-gon inside `[0, 1]^2`.
pub const DOMAIN_RADIUS: f64 = 0.45;

/// Margin outside the polygon accepted during finite-difference and Newton
/// foot-finding steps so boundary queries converge smoothly.
const OUTSIDE_MARGIN: f64 = 0.08;
/// Tolerance for treating a parameter point as lying on or inside the polygon.
const DOMAIN_EDGE_TOL: f64 = 1.0e-9;
/// Finite-difference step in canonical `(u, v)` space for first partials.
const PARTIAL_STEP: f64 = 1.0e-6;
/// Finite-difference step along a ribbon curve parameter for Gregory twists.
const TWIST_STEP: f64 = 1.0e-4;
/// Relative tolerance for checking boundary loop closure.
const CLOSURE_REL_TOL: f64 = 1.0e-3;
/// Absolute floor for boundary loop closure tolerance.
const CLOSURE_ABS_TOL: f64 = 1.0e-4;
/// Minimum vector norm treated as non-degenerate.
const MIN_NORM: f64 = 1.0e-12;
/// Samples per boundary curve when locating the closest canonical edge point.
const SEED_EDGE_SAMPLES: u32 = 16;
/// Golden-section refinement iterations on each candidate boundary curve.
const SEED_REFINE_STEPS: u32 = 24;
/// Golden ratio conjugate `(sqrt(5) - 1) / 2`.
const INV_PHI: f64 = 0.618_033_988_749_894_9;
/// Multiplier around the closest coarse edge distance for refining candidates.
const SEED_CANDIDATE_FACTOR: f64 = 4.0;

type RawBoundary<'ir> = &'ir VertexBlendBoundary<FiniteReal, FiniteVector3, FinitePoint3>;

struct BoundarySample {
    point: Point3,
    tangent: Vector3,
    normal: Option<Vector3>,
}

struct Polygon {
    vertices: Vec<[f64; 2]>,
    inward_normals: Vec<[f64; 2]>,
}

impl Polygon {
    fn regular(sides: usize) -> Option<Self> {
        let count_u32 = u32::try_from(sides).ok()?;
        if sides < 3 {
            return None;
        }
        let count = f64::from(count_u32);
        let mut vertices = Vec::with_capacity(sides);
        for i in 0..count_u32 {
            let angle = TAU * f64::from(i) / count;
            vertices.push([
                DOMAIN_CENTER[0] + DOMAIN_RADIUS * angle.portable_cos(),
                DOMAIN_CENTER[1] + DOMAIN_RADIUS * angle.portable_sin(),
            ]);
        }
        let inward_normals = (0..sides)
            .map(|i| {
                let a = vertices[i];
                let b = vertices[(i + 1) % sides];
                let dx = b[0] - a[0];
                let dy = b[1] - a[1];
                let len = dx.portable_hypot(dy);
                [-dy / len, dx / len]
            })
            .collect();
        Some(Self {
            vertices,
            inward_normals,
        })
    }

    fn signed_distances(&self, u: f64, v: f64) -> Vec<f64> {
        self.vertices
            .iter()
            .zip(&self.inward_normals)
            .map(|(q, n)| (u - q[0]) * n[0] + (v - q[1]) * n[1])
            .collect()
    }
}

/// Returns whether `(u, v)` lies on or inside the canonical regular `sides`-gon
/// for a vertex-blend surface.
#[must_use]
pub fn inside_domain(sides: usize, [u, v]: [f64; 2]) -> bool {
    if !u.is_finite() || !v.is_finite() {
        return false;
    }
    let Some(poly) = Polygon::regular(sides) else {
        return false;
    };
    poly.signed_distances(u, v)
        .into_iter()
        .all(|d| d >= -DOMAIN_EDGE_TOL)
}

/// Returns the bounding-box diagonal across sampled points of a vertex-blend
/// boundary loop, or `None` if the loop cannot be evaluated.
pub fn bounds_diagonal(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'_>,
    payload: &VertexBlendSurfacePayload,
) -> Result<Option<f64>, cadmpeg_core::decode::ResourceLimit> {
    let boundaries = &payload.construction().boundaries;
    if boundaries.len() < 3 {
        return Ok(None);
    }
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    let mut seen = false;
    for boundary in boundaries {
        for s in [0.0, 0.25, 0.5, 0.75, 1.0] {
            match eval_boundary_raw(admission, index, boundary, s) {
                Ok(sample) => {
                    let p = sample.point;
                    for (axis, value) in [p.x, p.y, p.z].into_iter().enumerate() {
                        low[axis] = low[axis].min(value);
                        high[axis] = high[axis].max(value);
                    }
                    seen = true;
                }
                Err(EvaluationFailure::ResourceLimit(limit)) => return Err(limit),
                Err(EvaluationFailure::WorkExhausted) => return Ok(None),
                Err(EvaluationFailure::NoValue | EvaluationFailure::NonFinite(_)) => {}
            }
        }
    }
    if !seen {
        return Ok(None);
    }
    let diag = (0..3)
        .map(|axis| (high[axis] - low[axis]).powi(2))
        .sum::<f64>()
        .sqrt();
    Ok((diag.is_finite() && diag > 0.0).then_some(diag))
}

fn curve_interval(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'_>,
    curve_id: &crate::ids::CurveId,
    endpoints: &[Option<FiniteReal>; 2],
    fallback_params: Option<&[FiniteReal; 2]>,
) -> Result<[f64; 2], EvaluationFailure<Point3>> {
    if let Some([a, b]) = fallback_params {
        let (a, b) = (a.get(), b.get());
        if a.is_finite() && b.is_finite() && (b - a).abs() > 0.0 {
            return Ok([a, b]);
        }
    }
    if let [Some(a), Some(b)] = endpoints {
        let (a, b) = (a.get(), b.get());
        if a.is_finite() && b.is_finite() && (b - a).abs() > 0.0 {
            return Ok([a, b]);
        }
    }
    let curve = index
        .curves(curve_id.as_str(), admission)
        .map_err(EvaluationFailure::from)?
        .ok_or(EvaluationFailure::NoValue)?;
    match &curve.geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => {
            nurbs_curve_parameter_domain(nurbs)
                .map(crate::scalar::IncreasingParameterInterval::endpoints)
                .ok_or(EvaluationFailure::NoValue)
        }
        _ => Err(EvaluationFailure::NoValue),
    }
}

/// Evaluate a 3D curve at normalized parameter `s` in `[0, 1]`, returning the
/// point and derivative with respect to `s`.
fn eval_curve_at(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'_>,
    curve_id: &crate::ids::CurveId,
    range: [f64; 2],
    s: f64,
) -> Result<(Point3, Vector3), EvaluationFailure<Point3>> {
    let s = s.clamp(0.0, 1.0);
    let span = range[1] - range[0];
    let t = if s <= 0.0 {
        range[0]
    } else if s >= 1.0 {
        range[1]
    } else {
        (range[0] + s * span).clamp(range[0].min(range[1]), range[0].max(range[1]))
    };
    let diff = model_curve_differential_by_id(admission, index, curve_id, t)?;
    let tangent = diff
        .tangent
        .map_or_else(|_| Vector3::new(0.0, 0.0, 0.0), |v| v.get().scale(span));
    Ok((diff.point.get(), tangent))
}

fn pcurve_range(pcurve: &PcurveGeometry) -> Option<[f64; 2]> {
    match pcurve {
        PcurveGeometry::Nurbs { nurbs } => {
            nurbs_pcurve_parameter_domain(nurbs.degree(), nurbs.knots(), nurbs.pole_rows().count())
                .map(crate::scalar::IncreasingParameterInterval::endpoints)
        }
        PcurveGeometry::PolarNurbs { nurbs } => {
            nurbs_pcurve_parameter_domain(nurbs.degree(), nurbs.knots(), nurbs.pole_rows().count())
                .map(crate::scalar::IncreasingParameterInterval::endpoints)
        }
        PcurveGeometry::Trimmed(trimmed) => {
            let [start, end] = trimmed.parameter_range().finite_endpoints();
            let (a, b) = (start.get(), end.get());
            if a.is_finite() && b.is_finite() && (b - a).abs() > 0.0 {
                Some([a, b])
            } else {
                pcurve_range(trimmed.basis())
            }
        }
        _ => None,
    }
}

fn eval_boundary_raw(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'_>,
    boundary: RawBoundary<'_>,
    s: f64,
) -> Result<BoundarySample, EvaluationFailure<Point3>> {
    let s = s.clamp(0.0, 1.0);
    match &boundary.geometry {
        VertexBlendBoundaryGeometry::Circle {
            curve,
            curve_endpoints,
            parameters,
            ..
        } => {
            let range = curve_interval(admission, index, curve, curve_endpoints, Some(parameters))?;
            let (point, tangent) = eval_curve_at(admission, index, curve, range, s)?;
            let magic = boundary.magic.get();
            let normal = magic.unit().and_then(|m| {
                let n = tangent.cross(m);
                let len = n.norm();
                (len > MIN_NORM).then(|| n.scale(1.0 / len))
            });
            Ok(BoundarySample {
                point,
                tangent,
                normal,
            })
        }
        VertexBlendBoundaryGeometry::Plane {
            normal,
            parameters,
            curve,
            curve_endpoints,
        } => {
            let range = curve_interval(admission, index, curve, curve_endpoints, Some(parameters))?;
            let (point, tangent) = eval_curve_at(admission, index, curve, range, s)?;
            Ok(BoundarySample {
                point,
                tangent,
                normal: normal.get().unit(),
            })
        }
        VertexBlendBoundaryGeometry::Pcurve {
            surface, pcurve, ..
        } => {
            let pcurve = pcurve.as_ref().ok_or(EvaluationFailure::NoValue)?;
            let range = pcurve_range(pcurve).ok_or(EvaluationFailure::NoValue)?;
            let span = range[1] - range[0];
            let t = if s <= 0.0 {
                range[0]
            } else if s >= 1.0 {
                range[1]
            } else {
                (range[0] + s * span).clamp(range[0].min(range[1]), range[0].max(range[1]))
            };
            let pt = pcurve_point_and_tangent(admission, pcurve, t);
            let uv = pt.point.map_err(|f| f.map(|_| UNREACHED_POINT))?;
            let duv = pt
                .tangent
                .map(crate::scalar::FinitePoint2::get)
                .map_err(|f| f.map(|_| UNREACHED_POINT))?;
            let jet = model_surface_jet::<false>(
                admission,
                index,
                surface,
                uv.u,
                uv.v,
                SurfaceOrder::First,
                None,
            )?;
            let [su, sv] = jet.first.map_err(|f| jet.at_point(f))?;
            let (su, sv) = (su.get(), sv.get());
            let tangent = su.scale(duv.u * span) + sv.scale(duv.v * span);
            let normal = su.cross(sv).unit();
            Ok(BoundarySample {
                point: jet.point.get(),
                tangent,
                normal,
            })
        }
        VertexBlendBoundaryGeometry::Exact {
            curve,
            curve_endpoints,
            offset_curve,
            offset_curve_endpoints,
        } => {
            let range0 = curve_interval(admission, index, curve, curve_endpoints, None)?;
            let range1 =
                curve_interval(admission, index, offset_curve, offset_curve_endpoints, None)?;
            let (point, tangent) = eval_curve_at(admission, index, curve, range0, s)?;
            let (offset_point, _) = eval_curve_at(admission, index, offset_curve, range1, s)?;
            let normal = offset_point.vector_from(point).unit();
            Ok(BoundarySample {
                point,
                tangent,
                normal,
            })
        }
        VertexBlendBoundaryGeometry::Degenerate { location, normals } => {
            let n0 = normals[0].get();
            let n1 = normals[1].get();
            let interp = n0.scale(1.0 - s) + n1.scale(s);
            Ok(BoundarySample {
                point: location.get(),
                tangent: Vector3::new(0.0, 0.0, 0.0),
                normal: interp.unit(),
            })
        }
    }
}

struct CornerRibbonCache {
    di0: Vector3,
    dim1: Vector3,
    d_di0: Vector3,
    d_dim1: Vector3,
}

struct OrientedLoop {
    reversed: Vec<bool>,
    normal_signs: Vec<f64>,
    corner_points: Vec<Point3>,
    corner_tangents_start: Vec<Vector3>,
    corner_tangents_end: Vec<Vector3>,
    corner_normals_start: Vec<Vector3>,
    corner_normals_end: Vec<Vector3>,
    corner_ribbons: Vec<CornerRibbonCache>,
}

fn eval_oriented(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'_>,
    boundary: RawBoundary<'_>,
    reversed: bool,
    s: f64,
) -> Result<BoundarySample, EvaluationFailure<Point3>> {
    let raw_s = if reversed { 1.0 - s } else { s };
    let mut sample = eval_boundary_raw(admission, index, boundary, raw_s)?;
    if reversed {
        sample.tangent = sample.tangent.scale(-1.0);
    }
    Ok(sample)
}

fn chain_loop_orientation(
    starts: &[BoundarySample],
    ends: &[BoundarySample],
) -> Option<(f64, Vec<bool>)> {
    let m = starts.len();
    let mut best_rev: Option<(f64, Vec<bool>)> = None;
    for flip0 in [false, true] {
        let mut rev = Vec::with_capacity(m);
        rev.push(flip0);
        let mut cur_end = if flip0 {
            starts[0].point
        } else {
            ends[0].point
        };
        let mut max_gap = 0.0_f64;
        for i in 1..m {
            let d_fwd = cur_end.distance(starts[i].point);
            let d_rev = cur_end.distance(ends[i].point);
            if d_rev < d_fwd {
                rev.push(true);
                max_gap = max_gap.max(d_rev);
                cur_end = starts[i].point;
            } else {
                rev.push(false);
                max_gap = max_gap.max(d_fwd);
                cur_end = ends[i].point;
            }
        }
        let close_to = if flip0 {
            ends[0].point
        } else {
            starts[0].point
        };
        max_gap = max_gap.max(cur_end.distance(close_to));
        if best_rev.as_ref().is_none_or(|(best, _)| max_gap < *best) {
            best_rev = Some((max_gap, rev));
        }
    }
    best_rev
}

/// Returns the canonical `(u, v)` parameter point on the vertex-blend boundary
/// polygon closest to `target`, together with its 3D distance.
pub fn boundary_seed(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'_>,
    payload: &VertexBlendSurfacePayload,
    target: Point3,
) -> Result<Option<([f64; 2], f64)>, cadmpeg_core::decode::ResourceLimit> {
    let boundaries = &payload.construction().boundaries;
    let m = boundaries.len();
    let Some(poly) = Polygon::regular(m) else {
        return Ok(None);
    };
    let mut starts = Vec::with_capacity(m);
    let mut ends = Vec::with_capacity(m);
    for b in boundaries {
        match eval_boundary_raw(admission, index, b, 0.0) {
            Ok(s) => starts.push(s),
            Err(EvaluationFailure::ResourceLimit(limit)) => return Err(limit),
            Err(_) => return Ok(None),
        }
        match eval_boundary_raw(admission, index, b, 1.0) {
            Ok(e) => ends.push(e),
            Err(EvaluationFailure::ResourceLimit(limit)) => return Err(limit),
            Err(_) => return Ok(None),
        }
    }
    let Some((_, reversed)) = chain_loop_orientation(&starts, &ends) else {
        return Ok(None);
    };
    let eval_pt =
        |i: usize, s: f64| match eval_oriented(admission, index, &boundaries[i], reversed[i], s) {
            Ok(sample) => Ok(Some(sample.point)),
            Err(EvaluationFailure::ResourceLimit(limit)) => Err(limit),
            Err(
                EvaluationFailure::WorkExhausted
                | EvaluationFailure::NoValue
                | EvaluationFailure::NonFinite(_),
            ) => Ok(None),
        };
    let inv_steps = 1.0 / f64::from(SEED_EDGE_SAMPLES);
    let mut edge_best = Vec::with_capacity(m);
    let mut global_best = f64::INFINITY;
    for edge in 0..m {
        let mut best_d = f64::INFINITY;
        let mut best_s = 0.0_f64;
        for step in 0..=SEED_EDGE_SAMPLES {
            let param = f64::from(step) * inv_steps;
            if let Some(point) = eval_pt(edge, param)? {
                let dist = point.distance(target);
                if dist < best_d {
                    best_d = dist;
                    best_s = param;
                }
            }
        }
        global_best = global_best.min(best_d);
        edge_best.push((best_d, best_s));
    }
    if !global_best.is_finite() {
        return Ok(None);
    }
    let threshold = (global_best * SEED_CANDIDATE_FACTOR).max(CLOSURE_ABS_TOL);
    let mut winner: Option<(f64, usize, f64)> = None;
    for (edge, &(coarse_d, coarse_s)) in edge_best.iter().enumerate() {
        if coarse_d > threshold {
            continue;
        }
        let mut low = (coarse_s - inv_steps).max(0.0);
        let mut high = (coarse_s + inv_steps).min(1.0);
        let mut mid_lo = high - INV_PHI * (high - low);
        let mut mid_hi = low + INV_PHI * (high - low);
        let mut f_lo = eval_pt(edge, mid_lo)?.map_or(f64::INFINITY, |pt| pt.distance(target));
        let mut f_hi = eval_pt(edge, mid_hi)?.map_or(f64::INFINITY, |pt| pt.distance(target));
        for _ in 0..SEED_REFINE_STEPS {
            if f_lo < f_hi {
                high = mid_hi;
                mid_hi = mid_lo;
                f_hi = f_lo;
                mid_lo = high - INV_PHI * (high - low);
                f_lo = eval_pt(edge, mid_lo)?.map_or(f64::INFINITY, |pt| pt.distance(target));
            } else {
                low = mid_lo;
                mid_lo = mid_hi;
                f_lo = f_hi;
                mid_hi = low + INV_PHI * (high - low);
                f_hi = eval_pt(edge, mid_hi)?.map_or(f64::INFINITY, |pt| pt.distance(target));
            }
        }
        let (mut best_s, mut best_d) = (coarse_s, coarse_d);
        if f_lo < best_d {
            best_d = f_lo;
            best_s = mid_lo;
        }
        if f_hi < best_d {
            best_d = f_hi;
            best_s = mid_hi;
        }
        if best_d.is_finite() && winner.is_none_or(|(prev, _, _)| best_d < prev) {
            winner = Some((best_d, edge, best_s));
        }
    }
    let Some((dist, edge, param)) = winner else {
        return Ok(None);
    };
    let p0 = poly.vertices[edge];
    let p1 = poly.vertices[(edge + 1) % m];
    Ok(Some((
        [
            p0[0] + param * (p1[0] - p0[0]),
            p0[1] + param * (p1[1] - p0[1]),
        ],
        dist,
    )))
}

fn resolve_loop(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'_>,
    boundaries: &[VertexBlendBoundary<FiniteReal, FiniteVector3, FinitePoint3>],
) -> Result<OrientedLoop, EvaluationFailure<Point3>> {
    let m = boundaries.len();
    if m < 3 {
        return Err(EvaluationFailure::NoValue);
    }
    let mut starts = Vec::with_capacity(m);
    let mut ends = Vec::with_capacity(m);
    for b in boundaries {
        starts.push(eval_boundary_raw(admission, index, b, 0.0)?);
        ends.push(eval_boundary_raw(admission, index, b, 1.0)?);
    }
    let (max_gap, reversed) =
        chain_loop_orientation(&starts, &ends).ok_or(EvaluationFailure::NoValue)?;

    // Compute scale from corner bounding box to validate loop closure.
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    let mut corner_points = Vec::with_capacity(m);
    let mut corner_tangents_start = Vec::with_capacity(m);
    let mut corner_tangents_end = Vec::with_capacity(m);
    let mut raw_normals_start = Vec::with_capacity(m);
    let mut raw_normals_end = Vec::with_capacity(m);

    for i in 0..m {
        let (st, en) = if reversed[i] {
            (&ends[i], &starts[i])
        } else {
            (&starts[i], &ends[i])
        };
        let p = st.point;
        for (axis, value) in [p.x, p.y, p.z].into_iter().enumerate() {
            low[axis] = low[axis].min(value);
            high[axis] = high[axis].max(value);
        }
        corner_points.push(p);
        let sign = if reversed[i] { -1.0 } else { 1.0 };
        corner_tangents_start.push(st.tangent.scale(sign));
        corner_tangents_end.push(en.tangent.scale(sign));
        raw_normals_start.push(st.normal);
        raw_normals_end.push(en.normal);
    }
    let diag = (0..3)
        .map(|axis| (high[axis] - low[axis]).powi(2))
        .sum::<f64>()
        .sqrt();
    let closure_tol = (diag * CLOSURE_REL_TOL).max(CLOSURE_ABS_TOL);
    if !max_gap.is_finite() || max_gap > closure_tol {
        return Err(EvaluationFailure::NoValue);
    }

    // Align boundary normal signs consistently around the loop using corner
    // tangent cross products (first anchor) and then propagating across corners.
    let mut normal_signs = Vec::with_capacity(m);
    normal_signs.extend(std::iter::repeat_n(1.0_f64, boundaries.len()));
    let mut anchor = None;
    for i in 0..m {
        let im = (i + m - 1) % m;
        let t_out = corner_tangents_start[i];
        let t_in = corner_tangents_end[im].scale(-1.0);
        let ref_n = t_out.cross(t_in);
        if let Some(n) = raw_normals_start[i] {
            if ref_n.norm() > MIN_NORM {
                normal_signs[i] = if n.dot(ref_n) >= 0.0 { 1.0 } else { -1.0 };
                anchor = Some(i);
                break;
            }
        }
    }
    if let Some(start) = anchor {
        for offset in 1..m {
            let i = (start + offset) % m;
            let im = (i + m - 1) % m;
            if let (Some(prev_n), Some(cur_n)) = (raw_normals_end[im], raw_normals_start[i]) {
                let prev = prev_n.scale(normal_signs[im]);
                normal_signs[i] = if prev.dot(cur_n) >= 0.0 { 1.0 } else { -1.0 };
            } else {
                let t_out = corner_tangents_start[i];
                let t_in = corner_tangents_end[im].scale(-1.0);
                let ref_n = t_out.cross(t_in);
                if let Some(n) = raw_normals_start[i] {
                    if ref_n.norm() > MIN_NORM {
                        normal_signs[i] = if n.dot(ref_n) >= 0.0 { 1.0 } else { -1.0 };
                    }
                }
            }
        }
    }

    // Fill any missing normals (e.g., circle with zero magic) from adjacent corners.
    let mut corner_normals_start = Vec::with_capacity(m);
    let mut corner_normals_end = Vec::with_capacity(m);
    for i in 0..m {
        let im = (i + m - 1) % m;
        let ip = (i + 1) % m;
        let fallback_start = raw_normals_end[im]
            .map(|n| n.scale(normal_signs[im]))
            .or_else(|| {
                corner_tangents_start[i]
                    .cross(corner_tangents_end[im].scale(-1.0))
                    .unit()
            })
            .unwrap_or_else(|| Vector3::new(0.0, 0.0, 1.0));
        let fallback_end = raw_normals_start[ip]
            .map(|n| n.scale(normal_signs[ip]))
            .or_else(|| {
                corner_tangents_start[ip]
                    .cross(corner_tangents_end[i].scale(-1.0))
                    .unit()
            })
            .unwrap_or(fallback_start);
        corner_normals_start
            .push(raw_normals_start[i].map_or(fallback_start, |n| n.scale(normal_signs[i])));
        corner_normals_end
            .push(raw_normals_end[i].map_or(fallback_end, |n| n.scale(normal_signs[i])));
    }

    let mut lp = OrientedLoop {
        reversed,
        normal_signs,
        corner_points,
        corner_tangents_start,
        corner_tangents_end,
        corner_normals_start,
        corner_normals_end,
        corner_ribbons: Vec::with_capacity(m),
    };
    let mut ribbons = Vec::with_capacity(m);
    for i in 0..m {
        let im = (i + m - 1) % m;
        let di0 = ribbon_cross_derivative(admission, index, boundaries, &lp, i, 0.0)?;
        let dim1 = ribbon_cross_derivative(admission, index, boundaries, &lp, im, 1.0)?;
        let di_eps = ribbon_cross_derivative(admission, index, boundaries, &lp, i, TWIST_STEP)?;
        let dim_eps =
            ribbon_cross_derivative(admission, index, boundaries, &lp, im, 1.0 - TWIST_STEP)?;
        let d_di0 = (di_eps - di0).scale(1.0 / TWIST_STEP);
        let d_dim1 = (dim1 - dim_eps).scale(-1.0 / TWIST_STEP);
        ribbons.push(CornerRibbonCache {
            di0,
            dim1,
            d_di0,
            d_dim1,
        });
    }
    lp.corner_ribbons = ribbons;
    Ok(lp)
}

fn boundary_normal(sample: &BoundarySample, lp: &OrientedLoop, i: usize, s: f64) -> Vector3 {
    if let Some(n) = sample.normal {
        return n.scale(lp.normal_signs[i]);
    }
    let n0 = lp.corner_normals_start[i];
    let n1 = lp.corner_normals_end[i];
    (n0.scale(1.0 - s) + n1.scale(s)).unit().unwrap_or(n0)
}

fn ribbon_cross_derivative(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'_>,
    boundaries: &[VertexBlendBoundary<FiniteReal, FiniteVector3, FinitePoint3>],
    lp: &OrientedLoop,
    i: usize,
    s: f64,
) -> Result<Vector3, EvaluationFailure<Point3>> {
    let count = boundaries.len();
    let im = (i + count - 1) % count;
    let ip = (i + 1) % count;
    let s = s.clamp(0.0, 1.0);
    let sample = eval_oriented(admission, index, &boundaries[i], lp.reversed[i], s)?;
    let normal = boundary_normal(&sample, lp, i, s);
    let d0 = lp.corner_tangents_end[im].scale(-1.0);
    let d1 = lp.corner_tangents_start[ip];
    let Some(tan) = sample.tangent.unit() else {
        // Degenerate boundary: linearly interpolate adjacent inward tangents.
        return Ok(d0.scale(1.0 - s) + d1.scale(s));
    };
    let mut conormal = normal.cross(tan);
    let b_norm = conormal.norm();
    if b_norm <= MIN_NORM {
        return Ok(d0.scale(1.0 - s) + d1.scale(s));
    }
    conormal = conormal.scale(1.0 / b_norm);
    // Pick the inward conormal direction matching the corner tangents.
    if d0.dot(conormal) + d1.dot(conormal) < 0.0 {
        conormal = conormal.scale(-1.0);
    }
    let a0 = d0.dot(conormal);
    let a1 = d1.dot(conormal);
    let t0 = d0.dot(tan);
    let t1 = d1.dot(tan);
    let normal_comp = (1.0 - s) * a0 + s * a1;
    let tangent_comp = (1.0 - s) * t0 + s * t1;
    Ok(conormal.scale(normal_comp) + tan.scale(tangent_comp))
}

fn eval_patch_raw(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'_>,
    boundaries: &[VertexBlendBoundary<FiniteReal, FiniteVector3, FinitePoint3>],
    lp: &OrientedLoop,
    poly: &Polygon,
    u: f64,
    v: f64,
) -> Result<Point3, EvaluationFailure<Point3>> {
    let count = boundaries.len();
    let dists = poly.signed_distances(u, v);
    if dists.iter().any(|&dk| dk < -OUTSIDE_MARGIN) {
        return Err(EvaluationFailure::NoValue);
    }
    // Charrot–Gregory rational corner weights using non-negative distances so
    // weights remain C¹-smooth across every boundary edge.
    let dc: Vec<f64> = dists.iter().map(|&dk| dk.max(0.0)).collect();
    let mut raw = Vec::with_capacity(count);
    for corner in 0..count {
        let prev = (corner + count - 1) % count;
        let mut wi = 1.0_f64;
        for (side, &dk) in dc.iter().enumerate() {
            if side != corner && side != prev {
                wi *= dk * dk;
            }
        }
        raw.push(wi);
    }
    let sum_w: f64 = raw.iter().sum();
    if !(sum_w.is_finite() && sum_w > 0.0) {
        return Err(EvaluationFailure::NoValue);
    }

    // Side parameters s_i = d_{i-1} / (d_{i-1} + d_{i+1}); allow tiny signed
    // excursions across edges for smooth numerical differentiation.
    let mut s_raw = Vec::with_capacity(count);
    for edge in 0..count {
        let prev = (edge + count - 1) % count;
        let next = (edge + 1) % count;
        let denom = dc[prev] + dc[next];
        s_raw.push(if denom > 0.0 {
            dists[prev] / denom
        } else {
            0.0
        });
    }

    let mut out = [0.0_f64; 3];
    for (corner, &wi) in raw.iter().enumerate() {
        let weight = wi / sum_w;
        if weight == 0.0 {
            continue;
        }
        let prev = (corner + count - 1) % count;
        let ui_lin = s_raw[corner];
        let vi_lin = 1.0 - s_raw[prev];
        let ui = ui_lin.clamp(0.0, 1.0);
        let vi = vi_lin.clamp(0.0, 1.0);

        let ci = eval_oriented(
            admission,
            index,
            &boundaries[corner],
            lp.reversed[corner],
            ui,
        )?
        .point;
        let cim = eval_oriented(
            admission,
            index,
            &boundaries[prev],
            lp.reversed[prev],
            1.0 - vi,
        )?
        .point;
        let di = ribbon_cross_derivative(admission, index, boundaries, lp, corner, ui)?;
        let dim = ribbon_cross_derivative(admission, index, boundaries, lp, prev, 1.0 - vi)?;

        let pi = lp.corner_points[corner];
        let rc = &lp.corner_ribbons[corner];

        let denom = ui + vi;
        let twist = if denom > MIN_NORM {
            (rc.d_di0.scale(vi) + rc.d_dim1.scale(ui)).scale(1.0 / denom)
        } else {
            (rc.d_di0 + rc.d_dim1).scale(0.5)
        };

        // K_i = R_i + R_{i-1} - Q_i
        let ri = ci.translated(di, vi_lin);
        let rim = cim.translated(dim, ui_lin);
        let qi = pi
            .translated(rc.dim1, ui_lin)
            .translated(rc.di0, vi_lin)
            .translated(twist, ui_lin * vi_lin);
        out[0] += weight * (ri.x + rim.x - qi.x);
        out[1] += weight * (ri.y + rim.y - qi.y);
        out[2] += weight * (ri.z + rim.z - qi.z);
    }
    Ok(Point3::new(out[0], out[1], out[2]))
}

/// Evaluate the point on a vertex-blend surface at canonical `(u, v)`.
pub(super) fn surface_point(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'_>,
    payload: &VertexBlendSurfacePayload,
    u: f64,
    v: f64,
) -> Result<FinitePoint3, EvaluationFailure<Point3>> {
    if !u.is_finite() || !v.is_finite() {
        return Err(EvaluationFailure::NoValue);
    }
    let boundaries = &payload.construction().boundaries;
    let lp = resolve_loop(admission, index, boundaries)?;
    let poly = Polygon::regular(boundaries.len()).ok_or(EvaluationFailure::NoValue)?;
    admit_point(eval_patch_raw(
        admission, index, boundaries, &lp, &poly, u, v,
    )?)
}

/// Evaluate the point and first partial derivatives on a vertex-blend surface
/// at canonical `(u, v)`.
pub(super) fn surface_first_order(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'_>,
    payload: &VertexBlendSurfacePayload,
    u: f64,
    v: f64,
) -> Result<SurfaceFirstOrder, EvaluationFailure<Point3>> {
    if !u.is_finite() || !v.is_finite() {
        return Err(EvaluationFailure::NoValue);
    }
    let boundaries = &payload.construction().boundaries;
    let lp = resolve_loop(admission, index, boundaries)?;
    let poly = Polygon::regular(boundaries.len()).ok_or(EvaluationFailure::NoValue)?;
    let eval_at =
        |pu: f64, pv: f64| eval_patch_raw(admission, index, boundaries, &lp, &poly, pu, pv);
    let point = admit_point(eval_at(u, v)?)?;

    let is_inside = |pu: f64, pv: f64| {
        poly.signed_distances(pu, pv)
            .into_iter()
            .all(|d| d >= -DOMAIN_EDGE_TOL)
    };
    let solve_inward_basis =
        |e1: [f64; 2], e2: [f64; 2]| -> Result<[Vector3; 2], EvaluationFailure<Point3>> {
            let p1 = eval_at(u + PARTIAL_STEP * e1[0], v + PARTIAL_STEP * e1[1])?;
            let p2 = eval_at(u + PARTIAL_STEP * e2[0], v + PARTIAL_STEP * e2[1])?;
            let g1 = p1.vector_from(point.get()).scale(1.0 / PARTIAL_STEP);
            let g2 = p2.vector_from(point.get()).scale(1.0 / PARTIAL_STEP);
            let det = e1[0] * e2[1] - e1[1] * e2[0];
            if !det.is_finite() || det.abs() <= MIN_NORM {
                return Err(EvaluationFailure::NoValue);
            }
            let inv = 1.0 / det;
            let du = g1.scale(e2[1] * inv) + g2.scale(-e1[1] * inv);
            let dv = g1.scale(-e2[0] * inv) + g2.scale(e1[0] * inv);
            Ok([du, dv])
        };
    let axis_partial = |step_u: f64, step_v: f64| {
        let lo = eval_at(u - step_u, v - step_v);
        let hi = eval_at(u + step_u, v + step_v);
        match (lo, hi) {
            (Ok(a), Ok(b)) => Ok(b.vector_from(a).scale(0.5 / PARTIAL_STEP)),
            (
                Err(e @ (EvaluationFailure::ResourceLimit(_) | EvaluationFailure::WorkExhausted)),
                _,
            )
            | (
                _,
                Err(e @ (EvaluationFailure::ResourceLimit(_) | EvaluationFailure::WorkExhausted)),
            ) => Err(e),
            (Ok(a), Err(_)) => Ok(point.get().vector_from(a).scale(1.0 / PARTIAL_STEP)),
            (Err(_), Ok(b)) => Ok(b.vector_from(point.get()).scale(1.0 / PARTIAL_STEP)),
            (Err(e), Err(_)) => Err(e),
        }
    };

    let d_here = poly.signed_distances(u, v);
    let side_count = poly.vertices.len();
    let all_far_inside = d_here.iter().all(|&dk| dk >= PARTIAL_STEP);
    let on_or_in_poly = d_here.iter().all(|&dk| dk >= -DOMAIN_EDGE_TOL);

    let [du, dv] = if all_far_inside {
        [
            axis_partial(PARTIAL_STEP, 0.0)?,
            axis_partial(0.0, PARTIAL_STEP)?,
        ]
    } else if on_or_in_poly {
        let near: Vec<usize> = d_here
            .iter()
            .enumerate()
            .filter_map(|(k, &dk)| (dk < PARTIAL_STEP).then_some(k))
            .collect();
        if near.len() >= 2 {
            // Near a corner: step along the two incident polygon edges so both
            // probes remain strictly inside the polygon.
            let mut corner = None;
            for idx in 0..side_count {
                let prev = (idx + side_count - 1) % side_count;
                if d_here[idx] < PARTIAL_STEP && d_here[prev] < PARTIAL_STEP {
                    corner = Some(idx);
                    break;
                }
            }
            if let Some(idx) = corner {
                let prev = (idx + side_count - 1) % side_count;
                let next = (idx + 1) % side_count;
                let unit2 = |start: [f64; 2], end: [f64; 2]| {
                    let dx = end[0] - start[0];
                    let dy = end[1] - start[1];
                    let len = dx.portable_hypot(dy);
                    [dx / len, dy / len]
                };
                let e1 = unit2(poly.vertices[idx], poly.vertices[next]);
                let e2 = unit2(poly.vertices[idx], poly.vertices[prev]);
                if is_inside(u + PARTIAL_STEP * e1[0], v + PARTIAL_STEP * e1[1])
                    && is_inside(u + PARTIAL_STEP * e2[0], v + PARTIAL_STEP * e2[1])
                {
                    solve_inward_basis(e1, e2)?
                } else {
                    let to_center = [DOMAIN_CENTER[0] - u, DOMAIN_CENTER[1] - v];
                    let len = to_center[0].portable_hypot(to_center[1]);
                    let e_in = [to_center[0] / len, to_center[1] / len];
                    let e_tan = [-e_in[1], e_in[0]];
                    solve_inward_basis(e_tan, e_in)?
                }
            } else {
                let to_center = [DOMAIN_CENTER[0] - u, DOMAIN_CENTER[1] - v];
                let len = to_center[0].portable_hypot(to_center[1]);
                let e_in = [to_center[0] / len, to_center[1] / len];
                let e_tan = [-e_in[1], e_in[0]];
                solve_inward_basis(e_tan, e_in)?
            }
        } else if let Some(&edge) = near.first() {
            // Near a single edge: step inward along the edge normal and along
            // the edge tangent so derivatives never cross the boundary crease.
            let inw = poly.inward_normals[edge];
            let tan = [inw[1], -inw[0]];
            let p_in = eval_at(u + PARTIAL_STEP * inw[0], v + PARTIAL_STEP * inw[1])?;
            let g_in = p_in.vector_from(point.get()).scale(1.0 / PARTIAL_STEP);
            let lo_ok = is_inside(u - PARTIAL_STEP * tan[0], v - PARTIAL_STEP * tan[1]);
            let hi_ok = is_inside(u + PARTIAL_STEP * tan[0], v + PARTIAL_STEP * tan[1]);
            let g_tan = match (lo_ok, hi_ok) {
                (true, true) => {
                    let lo_pt = eval_at(u - PARTIAL_STEP * tan[0], v - PARTIAL_STEP * tan[1])?;
                    let hi_pt = eval_at(u + PARTIAL_STEP * tan[0], v + PARTIAL_STEP * tan[1])?;
                    hi_pt.vector_from(lo_pt).scale(0.5 / PARTIAL_STEP)
                }
                (true, false) => {
                    let lo_pt = eval_at(u - PARTIAL_STEP * tan[0], v - PARTIAL_STEP * tan[1])?;
                    point.get().vector_from(lo_pt).scale(1.0 / PARTIAL_STEP)
                }
                (false, true) => {
                    let hi_pt = eval_at(u + PARTIAL_STEP * tan[0], v + PARTIAL_STEP * tan[1])?;
                    hi_pt.vector_from(point.get()).scale(1.0 / PARTIAL_STEP)
                }
                (false, false) => return Err(EvaluationFailure::NoValue),
            };
            let du = g_tan.scale(tan[0]) + g_in.scale(inw[0]);
            let dv = g_tan.scale(tan[1]) + g_in.scale(inw[1]);
            [du, dv]
        } else {
            [
                axis_partial(PARTIAL_STEP, 0.0)?,
                axis_partial(0.0, PARTIAL_STEP)?,
            ]
        }
    } else {
        [
            axis_partial(PARTIAL_STEP, 0.0)?,
            axis_partial(0.0, PARTIAL_STEP)?,
        ]
    };
    let first = admit_lanes([du, dv]);
    Ok(SurfaceFirstOrder { point, first })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::blends::{
        VertexBlendBoundary, VertexBlendBoundaryGeometry, VertexBlendConstruction,
        VertexBlendTwists,
    };
    use crate::geometry::legacy_cache::FitTolerance;
    use crate::geometry::nurbs::NurbsCurve;
    use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use crate::geometry::{
        Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, Surface, SurfaceGeometry,
    };
    use crate::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
    use crate::CadIr;

    fn add_line_curve(ir: &mut CadIr, id: &str, a: Point3, b: Point3) -> CurveId {
        let cid = CurveId::mint(format!("test:model:curve#{id}")).unwrap();
        let nurbs = NurbsCurve::from_lanes(1, vec![0.0, 0.0, 1.0, 1.0], vec![a, b], None, false)
            .expect("line nurbs");
        ir.geometry.curves.push(Curve::new(
            cid.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
        ));
        cid
    }

    fn make_planar_quad_model(reverse_edge: Option<usize>) -> (CadIr, SurfaceId) {
        let mut ir = CadIr::empty();
        let pts = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(2.0, 2.0, 0.0),
            Point3::new(0.0, 2.0, 0.0),
        ];
        let mut boundaries = Vec::new();
        for i in 0..4 {
            let (p0, p1) = if reverse_edge == Some(i) {
                (pts[(i + 1) % 4], pts[i])
            } else {
                (pts[i], pts[(i + 1) % 4])
            };
            let cid = add_line_curve(&mut ir, &format!("c{i}"), p0, p1);
            boundaries.push(VertexBlendBoundary {
                boundary_type: true,
                magic: Vector3::new(0.0, 0.0, 1.0),
                u_smoothing: false,
                v_smoothing: false,
                fullness: 1.0,
                geometry: VertexBlendBoundaryGeometry::Plane {
                    normal: Vector3::new(0.0, 0.0, 1.0),
                    parameters: [0.0, 1.0],
                    curve: cid,
                    curve_endpoints: [None, None],
                },
            });
        }
        let pid = ProceduralSurfaceId::mint("test:model:surface-construction#vbl").unwrap();
        let sid = SurfaceId::mint("test:model:surface#vbl").unwrap();
        let payload = VertexBlendSurfacePayload::try_new(VertexBlendConstruction {
            revision: None,
            boundaries,
            ..VertexBlendConstruction::new(4, FitTolerance::try_new(0.01).unwrap())
        })
        .expect("payload");
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            pid.clone(),
            ProceduralSurfaceDefinition::VertexBlend(payload),
            None,
        ));
        ir.geometry.surfaces.push(Surface::new(
            sid.clone(),
            SurfaceGeometry::Procedural {
                construction: pid,
                cache: None,
            },
        ));
        (ir, sid)
    }

    #[test]
    fn planar_quad_interpolates_edges_and_normals_including_reversed_edge() {
        for rev in [None, Some(2)] {
            let (ir, sid) = make_planar_quad_model(rev);
            let index = ModelIndex::new_model_only(&ir);
            let eval = crate::eval::ModelSurfaceEvaluator::new(&index, &sid).unwrap();
            let poly = Polygon::regular(4).unwrap();
            for edge in 0..4 {
                for param in [0.0, 0.25, 0.5, 0.75, 1.0] {
                    let start = poly.vertices[edge];
                    let end = poly.vertices[(edge + 1) % 4];
                    let u_val = start[0] + param * (end[0] - start[0]);
                    let v_val = start[1] + param * (end[1] - start[1]);
                    let partials = eval
                        .partials(EvaluationAdmission::Standard, u_val, v_val)
                        .expect("partials")
                        .into_raw();
                    assert!(partials.point.z.abs() < 1.0e-10, "z={}", partials.point.z);
                    let normal = partials.du.cross(partials.dv).unit().expect("unit normal");
                    assert!(normal.z.abs() > 1.0 - 1.0e-8, "normal={normal:?}");
                }
            }
            let mid = eval
                .point(EvaluationAdmission::Standard, 0.5, 0.5)
                .expect("point")
                .get();
            assert!((mid.x - 1.0).abs() < 1.0e-6);
            assert!((mid.y - 1.0).abs() < 1.0e-6);
            assert!(mid.z.abs() < 1.0e-6);
        }
    }

    #[test]
    fn three_sided_exact_and_circle_boundaries_evaluate_smoothly() {
        let mut ir = CadIr::empty();
        let p0 = Point3::new(0.0, 0.0, 0.0);
        let p1 = Point3::new(1.0, 0.0, 0.0);
        let p2 = Point3::new(0.0, 1.0, 0.0);
        let n = Vector3::new(0.0, 0.0, 1.0);
        let c0 = add_line_curve(&mut ir, "c0", p0, p1);
        let c1 = add_line_curve(&mut ir, "c1", p1, p2);
        let c1_off = add_line_curve(&mut ir, "c1_off", p1 + n, p2 + n);
        let c2 = add_line_curve(&mut ir, "c2", p2, p0);
        let boundaries = vec![
            VertexBlendBoundary {
                boundary_type: true,
                magic: n,
                u_smoothing: false,
                v_smoothing: false,
                fullness: 1.0,
                geometry: VertexBlendBoundaryGeometry::Plane {
                    normal: n,
                    parameters: [0.0, 1.0],
                    curve: c0,
                    curve_endpoints: [None, None],
                },
            },
            VertexBlendBoundary {
                boundary_type: true,
                magic: n,
                u_smoothing: false,
                v_smoothing: false,
                fullness: 1.0,
                geometry: VertexBlendBoundaryGeometry::Exact {
                    curve: c1,
                    curve_endpoints: [Some(0.0), Some(1.0)],
                    offset_curve: c1_off,
                    offset_curve_endpoints: [Some(0.0), Some(1.0)],
                },
            },
            VertexBlendBoundary {
                boundary_type: false,
                magic: n,
                u_smoothing: false,
                v_smoothing: false,
                fullness: 1.0,
                geometry: VertexBlendBoundaryGeometry::Circle {
                    curve: c2,
                    curve_endpoints: [Some(0.0), Some(1.0)],
                    twists: VertexBlendTwists::None {},
                    parameters: [0.0, 1.0],
                    sense: true,
                },
            },
        ];
        let pid = ProceduralSurfaceId::mint("test:model:surface-construction#vbl3").unwrap();
        let sid = SurfaceId::mint("test:model:surface#vbl3").unwrap();
        let payload = VertexBlendSurfacePayload::try_new(VertexBlendConstruction {
            revision: None,
            boundaries,
            ..VertexBlendConstruction::new(3, FitTolerance::try_new(0.01).unwrap())
        })
        .expect("payload");
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            pid.clone(),
            ProceduralSurfaceDefinition::VertexBlend(payload),
            None,
        ));
        ir.geometry.surfaces.push(Surface::new(
            sid.clone(),
            SurfaceGeometry::Procedural {
                construction: pid,
                cache: None,
            },
        ));
        let index = ModelIndex::new_model_only(&ir);
        let eval = crate::eval::ModelSurfaceEvaluator::new(&index, &sid).unwrap();
        let center = eval
            .partials(EvaluationAdmission::Standard, 0.5, 0.5)
            .expect("partials")
            .into_raw();
        let cn = center.du.cross(center.dv).unit().expect("unit normal");
        assert!(cn.z.abs() > 1.0 - 1.0e-6);
    }

    #[test]
    fn open_boundary_loop_fails_closed() {
        let mut ir = CadIr::empty();
        let c0 = add_line_curve(
            &mut ir,
            "c0",
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
        );
        let c1 = add_line_curve(
            &mut ir,
            "c1",
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(1.0, 1.0, 0.0),
        );
        let c2 = add_line_curve(
            &mut ir,
            "c2",
            Point3::new(5.0, 5.0, 0.0),
            Point3::new(0.0, 0.0, 0.0),
        );
        let n = Vector3::new(0.0, 0.0, 1.0);
        let boundaries = [c0, c1, c2]
            .into_iter()
            .map(|curve| VertexBlendBoundary {
                boundary_type: true,
                magic: n,
                u_smoothing: false,
                v_smoothing: false,
                fullness: 1.0,
                geometry: VertexBlendBoundaryGeometry::Plane {
                    normal: n,
                    parameters: [0.0, 1.0],
                    curve,
                    curve_endpoints: [None, None],
                },
            })
            .collect();
        let pid = ProceduralSurfaceId::mint("test:model:surface-construction#vbl_open").unwrap();
        let sid = SurfaceId::mint("test:model:surface#vbl_open").unwrap();
        let payload = VertexBlendSurfacePayload::try_new(VertexBlendConstruction {
            revision: None,
            boundaries,
            ..VertexBlendConstruction::new(3, FitTolerance::try_new(0.01).unwrap())
        })
        .expect("payload");
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            pid.clone(),
            ProceduralSurfaceDefinition::VertexBlend(payload),
            None,
        ));
        ir.geometry.surfaces.push(Surface::new(
            sid.clone(),
            SurfaceGeometry::Procedural {
                construction: pid,
                cache: None,
            },
        ));
        let index = ModelIndex::new_model_only(&ir);
        let eval = crate::eval::ModelSurfaceEvaluator::new(&index, &sid).unwrap();
        assert!(matches!(
            eval.point(EvaluationAdmission::Standard, 0.5, 0.5),
            Err(EvaluationFailure::NoValue)
        ));
    }
}
