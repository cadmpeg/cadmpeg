// SPDX-License-Identifier: Apache-2.0
//! Geometric reconstruction and precision restoration helpers for compressed
//! PRC faces, curves, and deduced isoparametric edges.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::convert::f64_from_index;
use std::f64::consts::{PI, TAU};

use crate::bodies::input::{
    Affine3, CurveInput, CurveInputKind, CurveParam, SurfaceInput, SurfaceInputKind,
};
use crate::model::geomz::{CompressedCircle, CompressedHermite};

pub(super) fn vec_add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub(super) fn vec_sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(super) fn vec_scale(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

pub(super) fn vec_dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(super) fn vec_cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub(super) fn vec_len_sq(a: [f64; 3]) -> f64 {
    vec_dot(a, a)
}

pub(super) fn vec_len(a: [f64; 3]) -> f64 {
    vec_len_sq(a).sqrt()
}

pub(super) fn vec_dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    vec_len(vec_sub(a, b))
}

/// Minimum Euclidean length for vector normalization.
const NORM_EPS: f64 = 1e-15;
/// Minimum squared cross-product magnitude for three-point circle fitting.
const CROSS_SQ_EPS: f64 = 1e-30;
/// Relative radial deviation threshold detecting non-semicircle `ParticularHalf` arcs.
const HALF_CIRCLE_REL_TOL: f64 = 1e-3;
/// Minimum sine magnitude separating distinct general-circle endpoints.
const ARC_SIN_EPS: f64 = 1e-12;
/// Minimum axial projection cosine for inverting an oblique cylinder.
const LEAN_EPS: f64 = 1e-12;
/// Parameter difference below which a curve counts as constant-`u`.
const ISO_CONST_U_EPS: f64 = 1e-6;
/// Minimum spread improvement required to replace a quantized cylinder axis.
const SPREAD_IMPROVE_EPS: f64 = 1e-12;

pub(super) fn vec_normalize(a: [f64; 3]) -> Option<[f64; 3]> {
    let l = vec_len(a);
    (l.is_finite() && l > NORM_EPS).then_some(vec_scale(a, 1.0 / l))
}

pub(super) fn vec_avg(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        0.5 * (a[0] + b[0]),
        0.5 * (a[1] + b[1]),
        0.5 * (a[2] + b[2]),
    ]
}

/// Builds a rigid right-handed `Affine3` from `(origin, x, y, z)` basis columns.
pub(super) fn frame_to_affine3(origin: [f64; 3], x: [f64; 3], y: [f64; 3], z: [f64; 3]) -> Affine3 {
    [
        [x[0], y[0], z[0], origin[0]],
        [x[1], y[1], z[1], origin[1]],
        [x[2], y[2], z[2], origin[2]],
    ]
}

/// Origin and the three axes.
pub(super) type Frame = ([f64; 3], [f64; 3], [f64; 3], [f64; 3]);

/// Orthonormal right-handed frame with third axis along `z` and first axis
/// projected from `x_hint` (falling back to a coordinate axis if parallel).
pub(super) fn orthonormal_frame(
    origin: [f64; 3],
    z_raw: [f64; 3],
    x_hint: [f64; 3],
) -> Option<Frame> {
    let z = vec_normalize(z_raw)?;
    let proj = vec_sub(x_hint, vec_scale(z, vec_dot(x_hint, z)));
    let x = if let Some(u) = vec_normalize(proj) {
        u
    } else {
        let fallback = if z[0].abs() < 0.6 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let p = vec_sub(fallback, vec_scale(z, vec_dot(fallback, z)));
        vec_normalize(p)?
    };
    let y = vec_normalize(vec_cross(z, x))?;
    Some((origin, x, y, z))
}

/// Resolved circular arc in 3D space: `p(t) = center + r * (cos(t)*u + sin(t)*v)`
/// for `t` in `[0.0, sweep]`.
#[derive(Debug, Clone, Copy)]
pub(super) struct ResolvedArc {
    pub(super) center: [f64; 3],
    pub(super) u: [f64; 3],
    pub(super) v: [f64; 3],
    pub(super) radius: f64,
    pub(super) sweep: f64,
}

impl ResolvedArc {
    pub(super) fn normal(&self) -> [f64; 3] {
        vec_normalize(vec_cross(self.u, self.v)).unwrap_or([0.0, 0.0, 1.0])
    }

    pub(super) fn eval(&self, angle: f64) -> [f64; 3] {
        let c = angle.cos();
        let s = angle.sin();
        vec_add(
            self.center,
            vec_scale(
                vec_add(vec_scale(self.u, c), vec_scale(self.v, s)),
                self.radius,
            ),
        )
    }

    pub(super) fn curve_input(&self) -> CurveInput {
        let n = self.normal();
        CurveInput {
            transform: Some(frame_to_affine3(self.center, self.u, self.v, n)),
            param: Some(CurveParam {
                interval: if self.sweep >= 0.0 {
                    [0.0, self.sweep]
                } else {
                    [self.sweep, 0.0]
                },
                coeff_a: 1.0,
                coeff_b: 0.0,
            }),
            kind: CurveInputKind::Circle {
                radius: self.radius,
            },
        }
    }
}

/// Fits the unique circle passing from `a` through `b` to `c`.
pub(super) fn fit_arc_three_points(
    start: [f64; 3],
    middle: [f64; 3],
    end: [f64; 3],
) -> Option<ResolvedArc> {
    let ab = vec_sub(middle, start);
    let ac = vec_sub(end, start);
    let normal = vec_cross(ab, ac);
    let normal_sq = vec_len_sq(normal);
    if !(normal_sq.is_finite() && normal_sq > CROSS_SQ_EPS) {
        return None;
    }
    let t1 = vec_scale(vec_cross(normal, ab), vec_len_sq(ac));
    let t2 = vec_scale(vec_cross(ac, normal), vec_len_sq(ab));
    let center = vec_add(start, vec_scale(vec_add(t1, t2), 0.5 / normal_sq));
    let radius = vec_dist(start, center);
    if !(radius.is_finite() && radius > 0.0) {
        return None;
    }
    let u = vec_normalize(vec_sub(start, center))?;
    let unit_normal = vec_scale(normal, 1.0 / normal_sq.sqrt());
    let v = vec_normalize(vec_cross(unit_normal, u))?;
    let to_end = vec_sub(end, center);
    let mut sweep = vec_dot(to_end, v).atan2(vec_dot(to_end, u));
    if sweep < 0.0 {
        sweep += TAU;
    }
    Some(ResolvedArc {
        center,
        u,
        v,
        radius,
        sweep,
    })
}

/// Reconstructs a [`ResolvedArc`] from a compressed circle record and its endpoints.
pub(super) fn resolve_circle(
    circle: CompressedCircle,
    start: [f64; 3],
    end: [f64; 3],
    body_tol: f64,
) -> Option<ResolvedArc> {
    match circle {
        CompressedCircle::ParticularFull { center, normal } => {
            let n = vec_normalize(normal)?;
            let rel = vec_sub(start, center);
            let radial = vec_sub(rel, vec_scale(n, vec_dot(rel, n)));
            let radius = vec_len(radial);
            if !(radius.is_finite() && radius > 0.0) {
                return None;
            }
            let u = vec_scale(radial, 1.0 / radius);
            let v = vec_normalize(vec_cross(n, u))?;
            Some(ResolvedArc {
                center,
                u,
                v,
                radius,
                sweep: TAU,
            })
        }
        CompressedCircle::ParticularHalf { middle } => {
            let center = vec_avg(start, end);
            let radius = 0.5 * vec_dist(start, end);
            if !(radius.is_finite() && radius > 0.0) {
                return None;
            }
            let off = (vec_dist(middle, center) - radius).abs();
            // A small fraction of ParticularHalf arcs are non-half-circles; fit through 3 points.
            if off > (HALF_CIRCLE_REL_TOL * radius).max(10.0 * body_tol) {
                return fit_arc_three_points(start, middle, end);
            }
            let u = vec_normalize(vec_sub(start, center))?;
            let to_mid = vec_sub(middle, center);
            let perp = vec_sub(to_mid, vec_scale(u, vec_dot(to_mid, u)));
            let v = vec_normalize(perp)?;
            Some(ResolvedArc {
                center,
                u,
                v,
                radius,
                sweep: PI,
            })
        }
        CompressedCircle::General {
            center,
            over_half_turn,
        } => {
            let to_start = vec_sub(start, center);
            let to_end = vec_sub(end, center);
            let ra = vec_len(to_start);
            let rb = vec_len(to_end);
            if !(ra.is_finite() && rb.is_finite() && ra > 0.0 && rb > 0.0) {
                return None;
            }
            let u = vec_scale(to_start, 1.0 / ra);
            let end_dir = vec_scale(to_end, 1.0 / rb);
            let n_raw = vec_cross(u, end_dir);
            let sin = vec_len(n_raw);
            if !(sin.is_finite() && sin > ARC_SIN_EPS) {
                return None;
            }
            let theta = sin.atan2(vec_dot(u, end_dir));
            let n = vec_scale(n_raw, 1.0 / sin);
            let v = vec_normalize(vec_cross(n, u))?;
            let radius = 0.5 * (ra + rb);
            if over_half_turn {
                // Reverse plane normal so `[0.0, TAU - theta]` runs from `start` to `end` the long way.
                Some(ResolvedArc {
                    center,
                    u,
                    v: vec_scale(v, -1.0),
                    radius,
                    sweep: TAU - theta,
                })
            } else {
                Some(ResolvedArc {
                    center,
                    u,
                    v,
                    radius,
                    sweep: theta,
                })
            }
        }
    }
}

/// Builds a bounded line `CurveInput` parameterized by arc length from `start` to `end`.
pub(super) fn make_line_curve(start: [f64; 3], end: [f64; 3]) -> Option<CurveInput> {
    let delta = vec_sub(end, start);
    let len = vec_len(delta);
    if !(len.is_finite() && len > 0.0) {
        return None;
    }
    let x = vec_scale(delta, 1.0 / len);
    let helper = if x[0].abs() < 0.6 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let z = vec_normalize(vec_cross(x, helper))?;
    let y = vec_normalize(vec_cross(z, x))?;
    Some(CurveInput {
        transform: Some(frame_to_affine3(start, x, y, z)),
        param: Some(CurveParam {
            interval: [0.0, len],
            coeff_a: 1.0,
            coeff_b: 0.0,
        }),
        kind: CurveInputKind::Line,
    })
}

/// Converts a compressed cubic Hermite curve into an exact clamped degree-3
/// piecewise Bezier B-spline (`CurveInputKind::Nurbs`) with multiplicity-3
/// interior knots.
pub(super) fn hermite_to_curve(
    hermite: &CompressedHermite,
    start: [f64; 3],
    end: [f64; 3],
) -> Option<CurveInput> {
    let n = hermite.tangents.len();
    let segs = n.checked_sub(1)?;
    if hermite.inner_deltas.len() != n.checked_sub(2)? {
        return None;
    }
    let mut pts = Vec::with_capacity(n);
    pts.push(start);
    let mut cur = start;
    for &dp in &hermite.inner_deltas {
        cur = vec_add(cur, dp);
        pts.push(cur);
    }
    pts.push(end);

    let pole_cap = segs.checked_mul(3)?.checked_add(1)?;
    let knot_cap = segs.checked_mul(3)?.checked_add(5)?;
    let mut poles: Vec<[f64; 3]> = Vec::with_capacity(pole_cap);
    let mut knots: Vec<f64> = Vec::with_capacity(knot_cap);
    knots.extend([0.0, 0.0, 0.0, 0.0]);
    let mut acc_t = 0.0f64;
    let mut valid_segs = 0usize;

    for i in 0..segs {
        let next_i = i.checked_add(1)?;
        let p0 = *pts.get(i)?;
        let p3 = *pts.get(next_i)?;
        let chord = vec_sub(p3, p0);
        let len = vec_len(chord);
        if !(len.is_finite() && len > 0.0) {
            continue;
        }
        let fallback_dir = vec_scale(chord, 1.0 / len);
        let d0 = vec_normalize(*hermite.tangents.get(i)?).unwrap_or(fallback_dir);
        let d1 = vec_normalize(*hermite.tangents.get(next_i)?).unwrap_or(fallback_dir);
        let b1 = vec_add(p0, vec_scale(d0, len / 3.0));
        let b2 = vec_sub(p3, vec_scale(d1, len / 3.0));
        if poles.is_empty() {
            poles.push(p0);
        }
        poles.push(b1);
        poles.push(b2);
        poles.push(p3);
        acc_t += len;
        valid_segs = valid_segs.checked_add(1)?;
        if next_i < segs {
            knots.extend([acc_t, acc_t, acc_t]);
        }
    }
    if valid_segs == 0 || poles.len() < 4 {
        return None;
    }
    let final_t = acc_t;
    // Trim trailing interior triple knot if the final raw segment was degenerate.
    let target_knots = poles.len().checked_add(4)?;
    let valid_knots = valid_segs.checked_mul(3)?.checked_add(1)?;
    while knots.len() > target_knots.checked_sub(3)? && knots.len() > valid_knots {
        knots.pop();
    }
    while knots.len() < target_knots {
        knots.push(final_t);
    }
    knots.truncate(target_knots);

    Some(CurveInput {
        transform: None,
        param: Some(CurveParam {
            interval: [0.0, final_t],
            coeff_a: 1.0,
            coeff_b: 0.0,
        }),
        kind: CurveInputKind::Nurbs {
            degree: 3,
            knots,
            poles,
            weights: None,
            closed: false,
        },
    })
}

/// Analytic surface reconstructed from a compressed face (used both to emit
/// `SurfaceInput` and to deduce missing `IsoFace` constant-parameter curves).
#[derive(Debug, Clone)]
pub(super) enum AnalyticSurface {
    Plane {
        origin: [f64; 3],
        x: [f64; 3],
        y: [f64; 3],
        z: [f64; 3],
    },
    Cylinder {
        origin: [f64; 3],
        x: [f64; 3],
        y: [f64; 3],
        z: [f64; 3],
        radius: f64,
        oblique: bool,
    },
    Cone {
        apex: [f64; 3],
        x: [f64; 3],
        y: [f64; 3],
        z: [f64; 3],
        tan_half: f64,
    },
    Sphere {
        center: [f64; 3],
        x: [f64; 3],
        y: [f64; 3],
        z: [f64; 3],
        radius: f64,
    },
    Torus {
        center: [f64; 3],
        x: [f64; 3],
        y: [f64; 3],
        z: [f64; 3],
        major: f64,
        minor: f64,
    },
}

impl AnalyticSurface {
    pub(super) fn eval(&self, u: f64, v: f64) -> [f64; 3] {
        let cu = u.cos();
        let su = u.sin();
        match *self {
            Self::Plane { origin, x, y, .. } => {
                vec_add(origin, vec_add(vec_scale(x, u), vec_scale(y, v)))
            }
            Self::Cylinder {
                origin,
                x,
                y,
                z,
                radius,
                ..
            } => {
                let radial = vec_add(vec_scale(x, cu), vec_scale(y, su));
                vec_add(origin, vec_add(vec_scale(radial, radius), vec_scale(z, v)))
            }
            Self::Cone {
                apex,
                x,
                y,
                z,
                tan_half,
            } => {
                let radial = vec_add(vec_scale(x, cu), vec_scale(y, su));
                vec_add(
                    apex,
                    vec_add(vec_scale(z, v), vec_scale(radial, v * tan_half)),
                )
            }
            Self::Sphere {
                center,
                x,
                y,
                z,
                radius,
            } => {
                let cv = v.cos();
                let sv = v.sin();
                let radial = vec_add(vec_scale(x, cu), vec_scale(y, su));
                vec_add(
                    center,
                    vec_scale(vec_add(vec_scale(radial, cv), vec_scale(z, sv)), radius),
                )
            }
            Self::Torus {
                center,
                x,
                y,
                z,
                major,
                minor,
            } => {
                let cv = v.cos();
                let sv = v.sin();
                let rho = major + minor * cv;
                let radial = vec_add(vec_scale(x, cu), vec_scale(y, su));
                vec_add(
                    center,
                    vec_add(vec_scale(radial, rho), vec_scale(z, minor * sv)),
                )
            }
        }
    }

    pub(super) fn invert(&self, p: [f64; 3], hint_u: f64, hint_v: f64) -> Option<(f64, f64)> {
        let wrap = |angle: f64, hint: f64| -> f64 {
            let mut d = (angle - hint) % TAU;
            if d > PI {
                d -= TAU;
            } else if d < -PI {
                d += TAU;
            }
            hint + d
        };
        let near_angle = |angle: f64, hint: f64, qx: f64, qy: f64| -> f64 {
            if qx == 0.0 && qy == 0.0 {
                hint
            } else {
                wrap(angle, hint)
            }
        };
        match *self {
            Self::Plane { origin, x, y, .. } => {
                let d = vec_sub(p, origin);
                Some((vec_dot(d, x), vec_dot(d, y)))
            }
            Self::Cylinder {
                origin, x, y, z, ..
            } => {
                let d = vec_sub(p, origin);
                let plane_n = vec_cross(x, y);
                let lean = vec_dot(z, plane_n);
                if lean.abs() <= LEAN_EPS {
                    return None;
                }
                let v = vec_dot(d, plane_n) / lean;
                let across = vec_sub(d, vec_scale(z, v));
                let qx = vec_dot(across, x);
                let qy = vec_dot(across, y);
                Some((near_angle(qy.atan2(qx), hint_u, qx, qy), v))
            }
            Self::Cone {
                apex,
                x,
                y,
                z,
                tan_half,
            } => {
                let d = vec_sub(p, apex);
                let qx = vec_dot(d, x);
                let qy = vec_dot(d, y);
                let v = vec_dot(d, z);
                let ang = if v * tan_half < 0.0 {
                    (-qy).atan2(-qx)
                } else {
                    qy.atan2(qx)
                };
                Some((near_angle(ang, hint_u, qx, qy), v))
            }
            Self::Sphere {
                center, x, y, z, ..
            } => {
                let d = vec_sub(p, center);
                let qx = vec_dot(d, x);
                let qy = vec_dot(d, y);
                let qz = vec_dot(d, z);
                let rho = (qx * qx + qy * qy).sqrt();
                let u = near_angle(qy.atan2(qx), hint_u, qx, qy);
                let v = qz.atan2(rho);
                (u.is_finite() && v.is_finite()).then_some((u, v))
            }
            Self::Torus {
                center,
                x,
                y,
                z,
                major,
                ..
            } => {
                let d = vec_sub(p, center);
                let qx = vec_dot(d, x);
                let qy = vec_dot(d, y);
                let qz = vec_dot(d, z);
                let rho = (qx * qx + qy * qy).sqrt();
                let u = near_angle(qy.atan2(qx), hint_u, qx, qy);
                let v = wrap(qz.atan2(rho - major), hint_v);
                (u.is_finite() && v.is_finite()).then_some((u, v))
            }
        }
    }

    /// Converts this analytic surface into a normalized `SurfaceInput`.
    /// Oblique cylinders emit an exact `Extrusion` surface (with the base
    /// circle pushed into `curves_out`).
    pub(super) fn to_surface_input(&self, curves_out: &mut Vec<CurveInput>) -> SurfaceInput {
        match *self {
            Self::Plane { origin, x, y, z } => SurfaceInput {
                transform: Some(frame_to_affine3(origin, x, y, z)),
                uv_param: None,
                kind: SurfaceInputKind::Plane,
            },
            Self::Cylinder {
                origin,
                x,
                y,
                z,
                radius,
                oblique,
            } => {
                if oblique {
                    let normal = vec_normalize(vec_cross(x, y)).unwrap_or(z);
                    let base_idx = curves_out.len();
                    curves_out.push(CurveInput {
                        transform: Some(frame_to_affine3(origin, x, y, normal)),
                        param: Some(CurveParam {
                            interval: [0.0, TAU],
                            coeff_a: 1.0,
                            coeff_b: 0.0,
                        }),
                        kind: CurveInputKind::Circle { radius },
                    });
                    SurfaceInput {
                        transform: None,
                        uv_param: None,
                        kind: SurfaceInputKind::Extrusion {
                            base_curve: base_idx,
                            sweep_vector: z,
                        },
                    }
                } else {
                    SurfaceInput {
                        transform: Some(frame_to_affine3(origin, x, y, z)),
                        uv_param: None,
                        kind: SurfaceInputKind::Cylinder { radius },
                    }
                }
            }
            Self::Cone {
                apex,
                x,
                y,
                z,
                tan_half,
            } => SurfaceInput {
                transform: Some(frame_to_affine3(apex, x, y, z)),
                uv_param: None,
                kind: SurfaceInputKind::Cone {
                    radius_at_origin: 0.0,
                    semi_angle: tan_half.atan(),
                },
            },
            Self::Sphere {
                center,
                x,
                y,
                z,
                radius,
            } => SurfaceInput {
                transform: Some(frame_to_affine3(center, x, y, z)),
                uv_param: None,
                kind: SurfaceInputKind::Sphere { radius },
            },
            Self::Torus {
                center,
                x,
                y,
                z,
                major,
                minor,
            } => SurfaceInput {
                transform: Some(frame_to_affine3(center, x, y, z)),
                uv_param: None,
                kind: SurfaceInputKind::Torus {
                    major_radius: major,
                    minor_radius: minor,
                },
            },
        }
    }

    /// Reconstructs an exact constant-parameter curve between `(u0, v0)` and
    /// `(u1, v1)` on this analytic surface, matching `start` and `end`.
    pub(super) fn iso_curve(
        &self,
        start: [f64; 3],
        end: [f64; 3],
        u0: f64,
        v0: f64,
        u1: f64,
        v1: f64,
    ) -> Option<CurveInput> {
        let mid_uv = (0.5 * (u0 + u1), 0.5 * (v0 + v1));
        match *self {
            Self::Plane { .. } => make_line_curve(start, end),
            Self::Cylinder {
                origin,
                x,
                y,
                z,
                radius,
                ..
            } => {
                if (u1 - u0).abs() <= ISO_CONST_U_EPS {
                    make_line_curve(start, end)
                } else {
                    let c = vec_add(origin, vec_scale(z, v0));
                    let n = vec_normalize(vec_cross(x, y)).unwrap_or(z);
                    let u_dir = vec_normalize(vec_sub(start, c))?;
                    let sweep = u1 - u0;
                    let v_base = vec_normalize(vec_cross(n, u_dir))?;
                    let (v_dir, abs_sweep) = if sweep >= 0.0 {
                        (v_base, sweep)
                    } else {
                        (vec_scale(v_base, -1.0), -sweep)
                    };
                    Some(
                        ResolvedArc {
                            center: c,
                            u: u_dir,
                            v: v_dir,
                            radius,
                            sweep: abs_sweep,
                        }
                        .curve_input(),
                    )
                }
            }
            Self::Cone { .. } => {
                if (u1 - u0).abs() <= ISO_CONST_U_EPS {
                    make_line_curve(start, end)
                } else {
                    let mid = self.eval(mid_uv.0, mid_uv.1);
                    fit_arc_three_points(start, mid, end)
                        .map(|arc| arc.curve_input())
                        .or_else(|| make_line_curve(start, end))
                }
            }
            Self::Sphere { .. } | Self::Torus { .. } => {
                let mid = self.eval(mid_uv.0, mid_uv.1);
                fit_arc_three_points(start, mid, end)
                    .map(|arc| arc.curve_input())
                    .or_else(|| make_line_curve(start, end))
            }
        }
    }
}

/// Evaluates whether a compressed curve lies on an axis of a plane, cylinder,
/// cone, or sphere to refine quantized surface parameters without drifting
/// outside `tol`.
pub(super) fn refine_plane(
    nx: f64,
    ny: f64,
    positive_z: bool,
    points: &[[f64; 3]],
    tol: f64,
) -> Option<AnalyticSurface> {
    if points.is_empty() {
        return None;
    }
    let nz_sq = (1.0 - nx * nx - ny * ny).max(0.0);
    let nz = if positive_z {
        nz_sq.sqrt()
    } else {
        -nz_sq.sqrt()
    };
    let stored_n = vec_normalize([nx, ny, nz])?;
    let mut centroid = [0.0; 3];
    for &p in points {
        centroid = vec_add(centroid, p);
    }
    centroid = vec_scale(centroid, 1.0 / f64_from_index(points.len())?);
    let mut normal = stored_n;
    // If the stored normal leaves significant plane error and three vertices
    // form a well-conditioned triangle, check whether the fitted normal cuts residual.
    let stored_err = points
        .iter()
        .map(|&p| vec_dot(vec_sub(p, centroid), stored_n).abs())
        .fold(0.0f64, f64::max);
    if stored_err > 0.25 * tol && points.len() >= 3 {
        let p0 = points[0];
        let mut best_n = None;
        let mut best_area = 0.0f64;
        for i in 1..points.len().min(16) {
            let Some(next_i) = i.checked_add(1) else {
                break;
            };
            for j in next_i..points.len().min(16) {
                let c = vec_cross(vec_sub(points[i], p0), vec_sub(points[j], p0));
                let a = vec_len(c);
                if a > best_area {
                    best_area = a;
                    best_n = Some(vec_scale(c, 1.0 / a));
                }
            }
        }
        if let Some(mut cand) = best_n {
            if vec_dot(cand, stored_n) < 0.0 {
                cand = vec_scale(cand, -1.0);
            }
            if vec_dot(cand, stored_n) > 0.999 {
                let cand_err = points
                    .iter()
                    .map(|&p| vec_dot(vec_sub(p, centroid), cand).abs())
                    .fold(0.0f64, f64::max);
                if cand_err < stored_err * 0.5 {
                    normal = cand;
                }
            }
        }
    }
    let (origin, x, y, z) = orthonormal_frame(centroid, normal, [1.0, 0.0, 0.0])?;
    Some(AnalyticSurface::Plane { origin, x, y, z })
}

/// Refines an `AnaCylinder` using circular boundary arcs when their normals
/// agree with the quantized axis and lower radial spread.
pub(super) fn build_ana_cylinder(
    axis_point: [f64; 3],
    axis_direction: [f64; 3],
    points: &[[f64; 3]],
    arcs: &[ResolvedArc],
    tol: f64,
) -> Option<AnalyticSurface> {
    if points.is_empty() {
        return None;
    }
    let stored_z = vec_normalize(axis_direction)?;
    let count = f64_from_index(points.len())?;
    let spread = |origin: [f64; 3], z: [f64; 3]| -> (f64, f64) {
        let mut sum = 0.0;
        let mut rmin = f64::INFINITY;
        let mut rmax = 0.0f64;
        for &p in points {
            let d = vec_sub(p, origin);
            let perp = vec_sub(d, vec_scale(z, vec_dot(d, z)));
            let r = vec_len(perp);
            sum += r;
            rmin = rmin.min(r);
            rmax = rmax.max(r);
        }
        (sum / count, rmax - rmin)
    };
    let (mut radius, mut best_spread) = spread(axis_point, stored_z);
    let mut best_origin = axis_point;
    let mut best_z = stored_z;

    for arc in arcs {
        let mut an = arc.normal();
        let dot = vec_dot(an, stored_z);
        if dot.abs() < 0.999 {
            continue;
        }
        if dot < 0.0 {
            an = vec_scale(an, -1.0);
        }
        let (cand_r, cand_spread) = spread(arc.center, an);
        if cand_spread + SPREAD_IMPROVE_EPS < best_spread && cand_spread <= tol.max(best_spread) {
            best_origin = arc.center;
            best_z = an;
            radius = cand_r;
            best_spread = cand_spread;
        }
    }
    if !(radius.is_finite() && radius > 0.0) {
        return None;
    }
    let x_hint = vec_sub(points[0], best_origin);
    let (origin, x, y, z) = orthonormal_frame(best_origin, best_z, x_hint)?;
    Some(AnalyticSurface::Cylinder {
        origin,
        x,
        y,
        z,
        radius,
        oblique: false,
    })
}
