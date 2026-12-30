// SPDX-License-Identifier: Apache-2.0
//! Unstamped ACIS 6.0 `pipesur` surface evaluation into an exact-in-`u`
//! rational quadratic, cubic-Hermite-in-`v` [`NurbsSurface`].
//!
//! Layout (`sat/legacy_subtypes.rs`):
//! `pipesur <radius> <spine> [<rail>] <opt u0> <opt u1> <none tail>`
//! where `<none tail>` carries explicit `[u0, u1]` and `[v0, v1]` parameter
//! bounds. When both a nonzero finite signed radius and an explicit rail curve are
//! present, the surface is:
//! `S(u, v) = C(v) + |r| * (cos(u) * n(v) + sign(r) * sin(u) * (T(v) × n(v)))`,
//! with `T(v) = unit(C'(v))` and `n(v) = unit(perp(R(v) - C(v), T(v)))`.

use crate::nurbs::proc_curve::{take_bounded_base_curve, BaseCurve};
use crate::nurbs::toks::{self, Cur, SubtypeTable};
use crate::sab::Token;
use crate::units::LEN_TO_MM;
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, NonZeroReal};

// resource-cap: MAX_U_SPAN_RAD = 1
const MAX_U_SPAN_RAD: f64 = std::f64::consts::FRAC_PI_8 * 0.5;
// resource-cap: MAX_U_SPANS = 1
const MAX_U_SPANS: usize = 32;
const INITIAL_V_SPANS: usize = 16;
// resource-cap: MAX_V_SPANS = 1
const MAX_V_SPANS: usize = 128;
const PIPE_FIT_TOL_MM: f64 = 1.0e-4;
const PIPE_MAX_ERROR_MM: f64 = 1.0e-2;
const MIN_FIT_TOL_MM: f64 = 1.0e-9;
const MIN_TANGENT_NORM: f64 = 1.0e-12;
const MIN_RADIAL_NORM: f64 = 1.0e-9;
const MIN_WEIGHT_NORM: f64 = 1.0e-18;
const MIN_ARC_WEIGHT: f64 = 1.0e-6;
const DERIV_STEP_REL: f64 = 1.0e-6;
const MIN_DERIV_STEP: f64 = 1.0e-9;
const DOMAIN_CLAMP_EPS: f64 = 1.0e-6;
const FULL_TURN_SLACK: f64 = 1.0e-6;

/// Decode an unstamped `pipesur` scope with an explicit rail curve and `none`
/// tail bounds into a rational [`NurbsSurface`].
pub(super) fn unstamped_pipe_surface(toks: &[Token], table: &SubtypeTable) -> Option<NurbsSurface> {
    let (_, _, scope) = toks::find_owned_subtype_scope(toks, &["pipesur", "pipe_spl_sur"])?;
    let mut cur = Cur::at(scope.tokens(), 2);

    let signed_radius = cur.take_f64()? * LEN_TO_MM;
    if !signed_radius.is_finite() || signed_radius == 0.0 {
        return None;
    }
    let radius = signed_radius.abs();
    let binormal_sign = if signed_radius < 0.0 { -1.0 } else { 1.0 };

    let (spine_base, spine_bounds) = take_bounded_base_curve(&mut cur)?;
    // A rail curve is mandatory so we never guess a cross-section frame.
    let (rail_base, rail_bounds) = take_bounded_base_curve(&mut cur)?;

    let u_opt = cur.take_optional_range()?;
    // Only the cacheless `none` tail (enum 2) carries the explicit bounds we need.
    if cur.take_enum()? != 2 {
        return None;
    }
    let u_tail = cur.take_optional_range()?;
    let v_tail = cur.take_optional_range()?;
    for _ in 0..4 {
        cur.take_enum()?;
    }
    cur.take_float_arrays::<6>()?;
    if !cur.at_scope_end() {
        return None;
    }

    let u0 = u_tail[0].or(u_opt[0])?;
    let u1 = u_tail[1].or(u_opt[1])?;
    let v0 = v_tail[0].or(spine_bounds[0])?;
    let v1 = v_tail[1].or(spine_bounds[1])?;
    if !([u0, u1, v0, v1].iter().all(|v| v.is_finite()))
        || u0 >= u1
        || v0 >= v1
        || (u1 - u0) > std::f64::consts::TAU + FULL_TURN_SLACK
    {
        return None;
    }

    let spine = PreparedCurve::from_base(spine_base, spine_bounds, table)?;
    let rail = PreparedCurve::from_base(rail_base, rail_bounds, table)?;

    // Reject if the requested v domain extends materially outside either curve's domain.
    spine.validate_domain([v0, v1])?;
    rail.validate_domain([v0, v1])?;

    build_pipe_surface(radius, binormal_sign, [u0, u1], [v0, v1], &spine, &rail)
}

enum PreparedCurve {
    Line {
        origin: Vector3,
        direction: Vector3,
    },
    Conic {
        center: Vector3,
        major: Vector3,
        minor: Vector3,
    },
    Nurbs {
        curve: NurbsCurve,
        domain: [f64; 2],
    },
}

impl PreparedCurve {
    fn from_base(
        base: BaseCurve<'_>,
        bounds: [Option<f64>; 2],
        table: &SubtypeTable,
    ) -> Option<Self> {
        match base {
            BaseCurve::Line(line) => {
                let (origin, direction) = line.origin_and_direction_mm()?;
                Some(Self::Line { origin, direction })
            }
            BaseCurve::Conic(conic) => {
                let (center, major, minor) = conic.frame_mm()?;
                Some(Self::Conic {
                    center,
                    major,
                    minor,
                })
            }
            BaseCurve::Block(_) | BaseCurve::Scope { .. } => {
                let curve = base.nurbs(bounds, table)?;
                let knots = curve.knots().as_slice();
                let deg = usize::try_from(curve.degree()).ok()?;
                let n = curve.pole_count();
                let lo = *knots.get(deg)?;
                let hi = *knots.get(n)?;
                if !lo.is_finite() || !hi.is_finite() || lo >= hi {
                    return None;
                }
                Some(Self::Nurbs {
                    curve,
                    domain: [lo, hi],
                })
            }
            BaseCurve::Point(_) => None,
        }
    }

    fn validate_domain(&self, [v0, v1]: [f64; 2]) -> Option<()> {
        if let Self::Nurbs { domain, .. } = self {
            let slack = DOMAIN_CLAMP_EPS * (domain[1] - domain[0]).abs().max(1.0);
            if v0 < domain[0] - slack || v1 > domain[1] + slack {
                return None;
            }
        }
        Some(())
    }

    fn eval_pos_der(&self, t: f64) -> Option<(Vector3, Vector3)> {
        match self {
            Self::Line { origin, direction } => Some((*origin + direction.scale(t), *direction)),
            Self::Conic {
                center,
                major,
                minor,
            } => {
                let (s, c) = t.sin_cos();
                let pos = *center + major.scale(c) + minor.scale(s);
                let der = major.scale(-s) + minor.scale(c);
                Some((pos, der))
            }
            Self::Nurbs { curve, domain } => {
                let clamped = t.clamp(domain[0], domain[1]);
                eval_nurbs_pos_der(curve, clamped)
            }
        }
    }
}

/// Evaluate a degree-`d` polynomial or rational [`NurbsCurve`] and its first
/// derivative at `t` using de Boor's algorithm in homogeneous coordinates.
fn eval_nurbs_pos_der(curve: &NurbsCurve, t: f64) -> Option<(Vector3, Vector3)> {
    let degree = usize::try_from(curve.degree()).ok()?;
    let knots = curve.knots().as_slice();
    let n = curve.pole_count();
    if degree == 0 || degree > 20 || n <= degree || knots.len() != n + degree + 1 {
        return None;
    }
    let span = find_knot_span(knots, n, degree, t);
    let points = curve.control_points();
    let weights = curve.weights();

    // Load local homogeneous poles [w*x, w*y, w*z, w] for span - degree ..= span.
    let mut work = [[0.0_f64; 4]; 21];
    for (j, slot) in work.iter_mut().enumerate().take(degree + 1) {
        let idx = span - degree + j;
        let p = points.get(idx)?.get();
        let w = match &weights {
            Some(ws) => ws.get(idx)?.get(),
            None => 1.0,
        };
        *slot = [p.x * w, p.y * w, p.z * w, w];
    }

    // One-step derivative poles for degree - 1 B-spline on knots[1..len-1].
    let mut dwork = [[0.0_f64; 4]; 20];
    let deg_f = f64::from(u32::try_from(degree).ok()?);
    for j in 0..degree {
        let idx = span - degree + j;
        let denom = knots[idx + degree + 1] - knots[idx + 1];
        if denom.abs() > 0.0 {
            let scale = deg_f / denom;
            dwork[j] = [
                (work[j + 1][0] - work[j][0]) * scale,
                (work[j + 1][1] - work[j][1]) * scale,
                (work[j + 1][2] - work[j][2]) * scale,
                (work[j + 1][3] - work[j][3]) * scale,
            ];
        }
    }

    // De Boor evaluation for position (degree).
    for r in 1..=degree {
        for j in (r..=degree).rev() {
            let i = span - degree + j;
            let left = knots[i];
            let right = knots[i + degree + 1 - r];
            let denom = right - left;
            let alpha = if denom.abs() > 0.0 {
                (t - left) / denom
            } else {
                0.0
            };
            work[j] = blend_h(work[j - 1], work[j], alpha);
        }
    }
    let pos_h = work[degree];

    // De Boor evaluation for first derivative (degree - 1).
    let ddeg = degree - 1;
    for r in 1..=ddeg {
        for j in (r..=ddeg).rev() {
            let i = span - ddeg + j;
            let left = knots[i];
            let right = knots[i + ddeg + 1 - r];
            let denom = right - left;
            let alpha = if denom.abs() > 0.0 {
                (t - left) / denom
            } else {
                0.0
            };
            dwork[j] = blend_h(dwork[j - 1], dwork[j], alpha);
        }
    }
    let der_h = dwork[ddeg];

    let w = pos_h[3];
    if !w.is_finite() || w.abs() <= MIN_WEIGHT_NORM {
        return None;
    }
    let pos = Vector3::new(pos_h[0] / w, pos_h[1] / w, pos_h[2] / w);
    let der = Vector3::new(
        (der_h[0] - pos.x * der_h[3]) / w,
        (der_h[1] - pos.y * der_h[3]) / w,
        (der_h[2] - pos.z * der_h[3]) / w,
    );
    if ![pos.x, pos.y, pos.z, der.x, der.y, der.z]
        .iter()
        .all(|v| v.is_finite())
    {
        return None;
    }
    Some((pos, der))
}

fn blend_h(left: [f64; 4], right: [f64; 4], alpha: f64) -> [f64; 4] {
    let inv = 1.0 - alpha;
    [
        inv * left[0] + alpha * right[0],
        inv * left[1] + alpha * right[1],
        inv * left[2] + alpha * right[2],
        inv * left[3] + alpha * right[3],
    ]
}

fn find_knot_span(knots: &[f64], n: usize, degree: usize, t: f64) -> usize {
    if t >= knots[n] {
        return n - 1;
    }
    if t <= knots[degree] {
        return degree;
    }
    let mut lo = degree;
    let mut hi = n;
    while lo < hi {
        let mid = usize::midpoint(lo, hi);
        if knots[mid + 1] <= t {
            lo = mid + 1;
        } else if t < knots[mid] {
            hi = mid;
        } else {
            return mid;
        }
    }
    lo
}

struct PipeFrame {
    center: Vector3,
    normal: Vector3,
    binormal: Vector3,
}

impl PipeFrame {
    fn at(v: f64, binormal_sign: f64, spine: &PreparedCurve, rail: &PreparedCurve) -> Option<Self> {
        let (center, raw_tan) = spine.eval_pos_der(v)?;
        let tan_len = raw_tan.norm();
        if !tan_len.is_finite() || tan_len <= MIN_TANGENT_NORM {
            return None;
        }
        let tangent = raw_tan.scale(1.0 / tan_len);
        let (rail_pos, _) = rail.eval_pos_der(v)?;
        let delta = rail_pos - center;
        let perp = delta - tangent.scale(delta.dot(tangent));
        let perp_len = perp.norm();
        if !perp_len.is_finite() || perp_len <= MIN_RADIAL_NORM {
            return None;
        }
        let normal = perp.scale(1.0 / perp_len);
        // Verified against native pipesur pcurves: b = sign(r) * (T × n).
        let binormal = tangent.cross(normal).scale(binormal_sign);
        Some(Self {
            center,
            normal,
            binormal,
        })
    }

    fn point(&self, radius: f64, u: f64) -> Vector3 {
        let (s, c) = u.sin_cos();
        self.center + (self.normal.scale(c) + self.binormal.scale(s)).scale(radius)
    }

    fn scaled_pole(&self, radius: f64, u: f64, weight: f64) -> Vector3 {
        let (s, c) = u.sin_cos();
        self.center + (self.normal.scale(c) + self.binormal.scale(s)).scale(radius / weight)
    }
}

/// Evaluate the `u`-axis pole positions and their `v`-derivatives at `v`.
fn pipe_poles_and_der(
    v: f64,
    v_bounds: [f64; 2],
    radius: f64,
    binormal_sign: f64,
    u_specs: &[(f64, f64)],
    spine: &PreparedCurve,
    rail: &PreparedCurve,
) -> Option<(Vec<Vector3>, Vec<Vector3>)> {
    let frame = PipeFrame::at(v, binormal_sign, spine, rail)?;
    let span = v_bounds[1] - v_bounds[0];
    let h = (DERIV_STEP_REL * span).max(MIN_DERIV_STEP);
    let (v_lo, v_hi, denom) = if v - h >= v_bounds[0] && v + h <= v_bounds[1] {
        (v - h, v + h, 2.0 * h)
    } else if v + h <= v_bounds[1] {
        (v, v + h, h)
    } else {
        (v - h, v, h)
    };
    let f_lo = PipeFrame::at(v_lo, binormal_sign, spine, rail)?;
    let f_hi = PipeFrame::at(v_hi, binormal_sign, spine, rail)?;
    let mut poles = Vec::with_capacity(u_specs.len());
    let mut ders = Vec::with_capacity(u_specs.len());
    for &(u, w) in u_specs {
        poles.push(frame.scaled_pole(radius, u, w));
        let p_lo = f_lo.scaled_pole(radius, u, w);
        let p_hi = f_hi.scaled_pole(radius, u, w);
        ders.push((p_hi - p_lo).scale(1.0 / denom));
    }
    Some((poles, ders))
}

/// Evaluate a rational quadratic B-spline curve over `u` with precomputed
/// arc parameters at parameter `u` from its column poles.
fn eval_u_arc(u: f64, u_knots: &[f64], u_weights: &[f64], poles: &[Vector3]) -> Vector3 {
    let n = poles.len();
    let deg = 2;
    let span = find_knot_span(u_knots, n, deg, u);
    let mut work = [[0.0_f64; 4]; 3];
    for (j, slot) in work.iter_mut().enumerate().take(deg + 1) {
        let idx = span - deg + j;
        let w = u_weights[idx];
        let p = poles[idx];
        *slot = [p.x * w, p.y * w, p.z * w, w];
    }
    for r in 1..=deg {
        for j in (r..=deg).rev() {
            let i = span - deg + j;
            let left = u_knots[i];
            let right = u_knots[i + deg + 1 - r];
            let denom = right - left;
            let alpha = if denom.abs() > 0.0 {
                (u - left) / denom
            } else {
                0.0
            };
            work[j] = blend_h(work[j - 1], work[j], alpha);
        }
    }
    let w = work[deg][3];
    Vector3::new(work[deg][0] / w, work[deg][1] / w, work[deg][2] / w)
}

fn eval_cubic_bezier(p: [Vector3; 4], s: f64) -> Vector3 {
    let t = 1.0 - s;
    let b0 = t * t * t;
    let b1 = 3.0 * s * t * t;
    let b2 = 3.0 * s * s * t;
    let b3 = s * s * s;
    p[0].scale(b0) + p[1].scale(b1) + p[2].scale(b2) + p[3].scale(b3)
}

fn build_pipe_surface(
    radius: f64,
    binormal_sign: f64,
    [u0, u1]: [f64; 2],
    [v0, v1]: [f64; 2],
    spine: &PreparedCurve,
    rail: &PreparedCurve,
) -> Option<NurbsSurface> {
    let u_span = u1 - u0;
    let mut k = 1usize;
    while k < MAX_U_SPANS && f64::from(u32::try_from(k).ok()?) * MAX_U_SPAN_RAD < u_span {
        k += 1;
    }
    let d_alpha = u_span / f64::from(u32::try_from(k).ok()?);
    let w_mid = (0.5 * d_alpha).cos();
    if !w_mid.is_finite() || w_mid <= MIN_ARC_WEIGHT {
        return None;
    }

    // Exact rational quadratic circular arc control specs: (angle, weight).
    let n_u = 2 * k + 1;
    let mut u_specs = Vec::with_capacity(n_u);
    let mut u_weights = Vec::with_capacity(n_u);
    for i in 0..k {
        let a0 = u0 + d_alpha * f64::from(u32::try_from(i).ok()?);
        let am = a0 + 0.5 * d_alpha;
        u_specs.push((a0, 1.0));
        u_weights.push(1.0);
        u_specs.push((am, w_mid));
        u_weights.push(w_mid);
    }
    u_specs.push((u1, 1.0));
    u_weights.push(1.0);

    let mut u_knots = Vec::with_capacity(2 * k + 4);
    u_knots.extend([u0, u0, u0]);
    for i in 1..k {
        let ui = u0 + d_alpha * f64::from(u32::try_from(i).ok()?);
        u_knots.push(ui);
        u_knots.push(ui);
    }
    u_knots.extend([u1, u1, u1]);

    // Initial v stations.
    let initial_spans = match spine {
        PreparedCurve::Line { .. } if matches!(rail, PreparedCurve::Line { .. }) => 1,
        _ => INITIAL_V_SPANS,
    };
    let mut v_stations = Vec::with_capacity(initial_spans + 1);
    let denom = f64::from(u32::try_from(initial_spans).ok()?);
    for i in 0..=initial_spans {
        let frac = f64::from(u32::try_from(i).ok()?) / denom;
        v_stations.push(v0 + (v1 - v0) * frac);
    }

    // Test angles at span midpoints: every arc pole plus quarter-span points
    // so the reported fit tolerance also bounds the linear-u parameterization error.
    let mut test_angles: Vec<f64> = Vec::with_capacity(n_u + 2 * k);
    for &(a, _) in &u_specs {
        test_angles.push(a);
    }
    for i in 0..k {
        let a0 = u0 + d_alpha * f64::from(u32::try_from(i).ok()?);
        test_angles.push(a0 + 0.25 * d_alpha);
        test_angles.push(a0 + 0.75 * d_alpha);
    }

    // Adaptive midpoint refinement along v until error <= PIPE_FIT_TOL_MM.
    let mut max_err;
    let final_samples = loop {
        let mut samples = Vec::with_capacity(v_stations.len());
        for &v in &v_stations {
            samples.push(pipe_poles_and_der(
                v,
                [v0, v1],
                radius,
                binormal_sign,
                &u_specs,
                spine,
                rail,
            )?);
        }

        let mut split_indices = Vec::new();
        max_err = 0.0_f64;
        for s_idx in 0..v_stations.len() - 1 {
            let va = v_stations[s_idx];
            let vb = v_stations[s_idx + 1];
            let dv = vb - va;
            let vm = 0.5 * (va + vb);
            let exact_frame = PipeFrame::at(vm, binormal_sign, spine, rail)?;
            let (p_a, d_a) = &samples[s_idx];
            let (p_b, d_b) = &samples[s_idx + 1];
            let mut mid_poles = Vec::with_capacity(n_u);
            for u_i in 0..n_u {
                let c0 = p_a[u_i];
                let c1 = p_a[u_i] + d_a[u_i].scale(dv / 3.0);
                let c2 = p_b[u_i] - d_b[u_i].scale(dv / 3.0);
                let c3 = p_b[u_i];
                mid_poles.push(eval_cubic_bezier([c0, c1, c2, c3], 0.5));
            }
            let mut span_err = 0.0_f64;
            for &u in &test_angles {
                let approx = eval_u_arc(u, &u_knots, &u_weights, &mid_poles);
                let exact = exact_frame.point(radius, u);
                let err = (approx - exact).norm();
                if !err.is_finite() {
                    return None;
                }
                span_err = span_err.max(err);
            }
            max_err = max_err.max(span_err);
            if span_err > PIPE_FIT_TOL_MM {
                split_indices.push(s_idx);
            }
        }

        if split_indices.is_empty() || v_stations.len() > MAX_V_SPANS {
            break samples;
        }
        let available = MAX_V_SPANS - (v_stations.len() - 1);
        split_indices.truncate(available);
        let mut next_stations = Vec::with_capacity(v_stations.len() + split_indices.len());
        let mut split_iter = split_indices.into_iter().peekable();
        for s_idx in 0..v_stations.len() - 1 {
            next_stations.push(v_stations[s_idx]);
            if split_iter.peek() == Some(&s_idx) {
                split_iter.next();
                next_stations.push(0.5 * (v_stations[s_idx] + v_stations[s_idx + 1]));
            }
        }
        next_stations.push(*v_stations.last()?);
        v_stations = next_stations;
    };

    if !max_err.is_finite() || max_err > PIPE_MAX_ERROR_MM {
        return None;
    }

    let n_spans = v_stations.len() - 1;
    let samples = final_samples;

    // Build clamped degree-3 knot vector with multiplicity 3 at interior joints
    // (piecewise cubic Hermite/Bezier).
    let mut v_knots = Vec::with_capacity(3 * n_spans + 5);
    v_knots.extend([v0, v0, v0, v0]);
    for &v in &v_stations[1..n_spans] {
        v_knots.extend([v, v, v]);
    }
    v_knots.extend([v1, v1, v1, v1]);

    let n_v = 3 * n_spans + 1;
    let mut rows = Vec::with_capacity(n_u);
    let mut weight_rows = Vec::with_capacity(n_u);
    for (u_i, &u_weight) in u_weights.iter().enumerate().take(n_u) {
        let mut row = Vec::with_capacity(n_v);
        let mut w_row = Vec::with_capacity(n_v);
        let w = NonZeroReal::new(u_weight)?;
        row.push(FinitePoint3::new(Point3::new(
            samples[0].0[u_i].x,
            samples[0].0[u_i].y,
            samples[0].0[u_i].z,
        ))?);
        w_row.push(w);
        for s_idx in 0..n_spans {
            let dv = v_stations[s_idx + 1] - v_stations[s_idx];
            let p0 = samples[s_idx].0[u_i];
            let d0 = samples[s_idx].1[u_i];
            let p3 = samples[s_idx + 1].0[u_i];
            let d3 = samples[s_idx + 1].1[u_i];
            let p1 = p0 + d0.scale(dv / 3.0);
            let p2 = p3 - d3.scale(dv / 3.0);
            for pt in [p1, p2, p3] {
                row.push(FinitePoint3::new(Point3::new(pt.x, pt.y, pt.z))?);
                w_row.push(w);
            }
        }
        rows.push(row);
        weight_rows.push(w_row);
    }

    let grid = NurbsPoleGrid::from_checked_lanes(rows, Some(weight_rows)).ok()?;
    let mut surface = NurbsSurface::new(
        NurbsSurfaceAxis::new(2, u_knots, false),
        NurbsSurfaceAxis::new(3, v_knots, false),
        grid,
        false,
    )
    .ok()?;
    surface.set_cache_fit_tolerance(FitTolerance::try_new(max_err.max(MIN_FIT_TOL_MM)).ok());
    Some(surface)
}
