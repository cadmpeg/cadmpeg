// SPDX-License-Identifier: Apache-2.0
//! W3C SVG 2D affine transforms and exact conic/arc transformation.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::TAU;

use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::scalar::covers_full_turn;

use crate::units::{is_svg_whitespace, split_number_prefix, PreserveAspectRatio, ViewBox};

/// Maximum number of transform functions allowed in a single `transform` attribute.
// resource-cap: MAX_TRANSFORM_OPS = 2
const MAX_TRANSFORM_OPS: usize = 256;

/// Minimum non-degenerate matrix determinant magnitude.
const MIN_DET: f64 = 1e-18;
/// Minimum non-degenerate radius or length in millimeters.
pub(crate) const MIN_CURVE_EXTENT: f64 = 1e-9;
/// Relative tolerance for treating an ellipse with nearly equal semi-axes as a circle.
const CIRCLE_RATIO_TOL: f64 = 1e-9;
/// Angular tolerance for detecting a full 360-degree arc.
const FULL_TURN_EPS: f64 = 1e-9;
/// Minimum cosine magnitude accepted for `skewX` / `skewY`.
const MIN_SKEW_COS: f64 = 1e-12;

/// 2D affine matrix `[[a, c, e], [b, d, f], [0, 0, 1]]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Affine2 {
    pub(crate) a: f64,
    pub(crate) b: f64,
    pub(crate) c: f64,
    pub(crate) d: f64,
    pub(crate) e: f64,
    pub(crate) f: f64,
}

impl Affine2 {
    pub(crate) const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    /// Reflection across the X axis (`(x, y) -> (x, -y)`) converting SVG Y-down
    /// screen coordinates into right-handed CAD XY sketch coordinates.
    pub(crate) const FLIP_Y: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: -1.0,
        e: 0.0,
        f: 0.0,
    };

    pub(crate) const fn translate(tx: f64, ty: f64) -> Self {
        Self {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: tx,
            f: ty,
        }
    }

    pub(crate) const fn scale(sx: f64, sy: f64) -> Self {
        Self {
            a: sx,
            b: 0.0,
            c: 0.0,
            d: sy,
            e: 0.0,
            f: 0.0,
        }
    }

    pub(crate) fn rotate_deg(angle_deg: f64, center: Option<[f64; 2]>) -> Self {
        let (sin, cos) = angle_deg.to_radians().portable_sin_cos();
        let rot = Self {
            a: cos,
            b: sin,
            c: -sin,
            d: cos,
            e: 0.0,
            f: 0.0,
        };
        match center {
            Some([cx, cy]) => Self::translate(cx, cy)
                .concat(rot)
                .concat(Self::translate(-cx, -cy)),
            None => rot,
        }
    }

    pub(crate) fn skew_x_deg(angle_deg: f64) -> Option<Self> {
        let (sin, cos) = angle_deg.to_radians().portable_sin_cos();
        if cos.abs() < MIN_SKEW_COS {
            return None;
        }
        let tan = sin / cos;
        tan.is_finite().then_some(Self {
            a: 1.0,
            b: 0.0,
            c: tan,
            d: 1.0,
            e: 0.0,
            f: 0.0,
        })
    }

    pub(crate) fn skew_y_deg(angle_deg: f64) -> Option<Self> {
        let (sin, cos) = angle_deg.to_radians().portable_sin_cos();
        if cos.abs() < MIN_SKEW_COS {
            return None;
        }
        let tan = sin / cos;
        tan.is_finite().then_some(Self {
            a: 1.0,
            b: tan,
            c: 0.0,
            d: 1.0,
            e: 0.0,
            f: 0.0,
        })
    }

    /// Matrix product `self * next` (applies `next` first, then `self`).
    pub(crate) fn concat(self, next: Self) -> Self {
        Self {
            a: self.a * next.a + self.c * next.b,
            b: self.b * next.a + self.d * next.b,
            c: self.a * next.c + self.c * next.d,
            d: self.b * next.c + self.d * next.d,
            e: self.a * next.e + self.c * next.f + self.e,
            f: self.b * next.e + self.d * next.f + self.f,
        }
    }

    pub(crate) fn is_finite(self) -> bool {
        self.a.is_finite()
            && self.b.is_finite()
            && self.c.is_finite()
            && self.d.is_finite()
            && self.e.is_finite()
            && self.f.is_finite()
    }

    pub(crate) fn determinant(self) -> f64 {
        self.a * self.d - self.b * self.c
    }

    pub(crate) fn is_invertible(self) -> bool {
        self.is_finite() && self.determinant().abs() > MIN_DET
    }

    pub(crate) fn apply_point(self, p: [f64; 2]) -> Option<[f64; 2]> {
        let x = self.a * p[0] + self.c * p[1] + self.e;
        let y = self.b * p[0] + self.d * p[1] + self.f;
        (x.is_finite() && y.is_finite()).then_some([x, y])
    }

    pub(crate) fn apply_vec(self, v: [f64; 2]) -> Option<[f64; 2]> {
        let x = self.a * v[0] + self.c * v[1];
        let y = self.b * v[0] + self.d * v[1];
        (x.is_finite() && y.is_finite()).then_some([x, y])
    }

    /// Computes the W3C SVG viewport transform mapping `view_box` into a target
    /// rectangle `(vp_x, vp_y, vp_w, vp_h)` under `preserve_aspect_ratio`.
    pub(crate) fn from_view_box(
        vp_x: f64,
        vp_y: f64,
        vp_w: f64,
        vp_h: f64,
        view_box: ViewBox,
        aspect: PreserveAspectRatio,
    ) -> Option<Self> {
        if view_box.width <= 0.0 || view_box.height <= 0.0 || vp_w <= 0.0 || vp_h <= 0.0 {
            return None;
        }
        let sx = vp_w / view_box.width;
        let sy = vp_h / view_box.height;
        let (scale_x, scale_y, tx, ty) = match aspect {
            PreserveAspectRatio::None => (
                sx,
                sy,
                vp_x - view_box.min_x * sx,
                vp_y - view_box.min_y * sy,
            ),
            PreserveAspectRatio::Align { x, y, slice } => {
                let s = if slice { sx.max(sy) } else { sx.min(sy) };
                let extra_x = vp_w - view_box.width * s;
                let extra_y = vp_h - view_box.height * s;
                (
                    s,
                    s,
                    vp_x - view_box.min_x * s + x.factor() * extra_x,
                    vp_y - view_box.min_y * s + y.factor() * extra_y,
                )
            }
        };
        let matrix = Self {
            a: scale_x,
            b: 0.0,
            c: 0.0,
            d: scale_y,
            e: tx,
            f: ty,
        };
        matrix.is_finite().then_some(matrix)
    }
}

/// Parses a W3C SVG `transform` attribute list into a composed [`Affine2`].
pub(crate) fn parse_transform_list(raw: &str) -> Result<Affine2, &'static str> {
    let mut cursor = raw.trim_matches(is_svg_whitespace);
    let mut acc = Affine2::IDENTITY;
    let mut ops = 0usize;

    while !cursor.is_empty() {
        if ops >= MAX_TRANSFORM_OPS {
            return Err("transform list exceeds maximum operation count");
        }
        if ops > 0 {
            if let Some(after_comma) = cursor.strip_prefix(',') {
                cursor = after_comma.trim_start_matches(is_svg_whitespace);
                if cursor.is_empty() {
                    return Err("trailing comma in transform list");
                }
            }
        }
        let open_paren = cursor
            .find('(')
            .ok_or("expected '(' in transform function")?;
        let name = cursor
            .get(..open_paren)
            .ok_or("invalid transform function name")?
            .trim_matches(is_svg_whitespace);
        let after_open = cursor
            .get(
                open_paren
                    .checked_add(1)
                    .ok_or("transform offset overflow")?..,
            )
            .ok_or("truncated transform arguments")?;
        let close_paren = after_open
            .find(')')
            .ok_or("unterminated '(' in transform function")?;
        let args_str = after_open
            .get(..close_paren)
            .ok_or("invalid transform argument slice")?;
        let args = parse_arg_list(args_str)?;

        let step = match name {
            "matrix" => match *args.as_slice() {
                [m00, m10, m01, m11, tx, ty] => Affine2 {
                    a: m00,
                    b: m10,
                    c: m01,
                    d: m11,
                    e: tx,
                    f: ty,
                },
                _ => return Err("matrix() requires 6 arguments"),
            },
            "translate" => match *args.as_slice() {
                [tx] => Affine2::translate(tx, 0.0),
                [tx, ty] => Affine2::translate(tx, ty),
                _ => return Err("translate() requires 1 or 2 arguments"),
            },
            "scale" => match *args.as_slice() {
                [sx] => Affine2::scale(sx, sx),
                [sx, sy] => Affine2::scale(sx, sy),
                _ => return Err("scale() requires 1 or 2 arguments"),
            },
            "rotate" => match *args.as_slice() {
                [angle] => Affine2::rotate_deg(angle, None),
                [angle, cx, cy] => Affine2::rotate_deg(angle, Some([cx, cy])),
                _ => return Err("rotate() requires 1 or 3 arguments"),
            },
            "skewX" => match *args.as_slice() {
                [angle] => Affine2::skew_x_deg(angle).ok_or("skewX() angle is singular")?,
                _ => return Err("skewX() requires 1 argument"),
            },
            "skewY" => match *args.as_slice() {
                [angle] => Affine2::skew_y_deg(angle).ok_or("skewY() angle is singular")?,
                _ => return Err("skewY() requires 1 argument"),
            },
            _ => return Err("unknown SVG transform function"),
        };

        acc = acc.concat(step);
        if !acc.is_finite() {
            return Err("non-finite transform composition");
        }
        ops = ops.checked_add(1).ok_or("transform count overflow")?;
        cursor = after_open
            .get(
                close_paren
                    .checked_add(1)
                    .ok_or("transform offset overflow")?..,
            )
            .unwrap_or("")
            .trim_start_matches(is_svg_whitespace);
    }

    Ok(acc)
}

fn parse_arg_list(raw: &str) -> Result<Vec<f64>, &'static str> {
    let mut cursor = raw.trim_matches(is_svg_whitespace);
    let mut out = Vec::new();
    while !cursor.is_empty() {
        if out.len() >= 6 {
            return Err("too many transform arguments");
        }
        if !out.is_empty() {
            if let Some(after_comma) = cursor.strip_prefix(',') {
                cursor = after_comma.trim_start_matches(is_svg_whitespace);
                if cursor.is_empty() {
                    return Err("trailing comma in transform arguments");
                }
            }
        }
        let (num_str, rest) =
            split_number_prefix(cursor).ok_or("invalid numeric argument in transform")?;
        let val: f64 = num_str
            .parse()
            .map_err(|_| "unparseable numeric argument in transform")?;
        if !val.is_finite() {
            return Err("non-finite numeric argument in transform");
        }
        out.push(val);
        cursor = rest.trim_start_matches(is_svg_whitespace);
    }
    Ok(out)
}

/// Exact image of a circle, ellipse, or elliptical arc under a 2D affine map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum TransformedConic {
    Circle {
        center: [f64; 2],
        radius: f64,
    },
    Arc {
        center: [f64; 2],
        radius: f64,
        /// Counterclockwise start angle from `+X` in radians.
        start: f64,
        /// Counterclockwise end angle from `+X` in radians.
        end: f64,
        /// Whether the source curve ran opposite to the CADIR CCW arc direction.
        reversed: bool,
    },
    Ellipse {
        center: [f64; 2],
        /// Unit major-axis direction.
        major: [f64; 2],
        /// `[major_radius, minor_radius]` with `major_radius >= minor_radius > 0`.
        radii: [f64; 2],
        /// Counterclockwise parameter range `[start, end]`, or `None` for a full ellipse.
        range: Option<[f64; 2]>,
        /// Whether the source curve ran opposite to the CADIR CCW ellipse direction.
        reversed: bool,
    },
    Line {
        start: [f64; 2],
        end: [f64; 2],
    },
    Degenerate,
}

/// Transforms an SVG ellipse or elliptical arc under `matrix`.
///
/// The input ellipse is parameterized as:
/// `p(theta) = center + rx * cos(theta) * e_phi + ry * sin(theta) * e_phi_perp`
/// where `e_phi = (cos(phi), sin(phi))` and `e_phi_perp = (-sin(phi), cos(phi))`.
/// When `arc_angles` is `Some((theta1, delta_theta))`, only the arc from `theta1`
/// to `theta1 + delta_theta` is transformed.
pub(crate) fn transform_conic(
    matrix: Affine2,
    center: [f64; 2],
    rx: f64,
    ry: f64,
    x_axis_rotation_rad: f64,
    arc_angles: Option<(f64, f64)>,
) -> TransformedConic {
    if !rx.is_finite() || !ry.is_finite() || rx <= 0.0 || ry <= 0.0 {
        return TransformedConic::Degenerate;
    }
    let Some(c_prime) = matrix.apply_point(center) else {
        return TransformedConic::Degenerate;
    };
    let (sin_phi, cos_phi) = x_axis_rotation_rad.portable_sin_cos();
    let u = [rx * cos_phi, rx * sin_phi];
    let v = [-ry * sin_phi, ry * cos_phi];
    let (Some(up), Some(vp)) = (matrix.apply_vec(u), matrix.apply_vec(v)) else {
        return TransformedConic::Degenerate;
    };

    // Orthogonalize `[up, vp]` via exact 2x2 SVD right-singular angle `t0`.
    let alpha = up[0] * up[0] + up[1] * up[1];
    let beta = vp[0] * vp[0] + vp[1] * vp[1];
    let gamma = up[0] * vp[0] + up[1] * vp[1];
    let t0 = 0.5 * (2.0 * gamma).portable_atan2(alpha - beta);
    let (sin_t0, cos_t0) = t0.portable_sin_cos();
    let e1 = [
        up[0] * cos_t0 + vp[0] * sin_t0,
        up[1] * cos_t0 + vp[1] * sin_t0,
    ];
    let e2 = [
        -up[0] * sin_t0 + vp[0] * cos_t0,
        -up[1] * sin_t0 + vp[1] * cos_t0,
    ];
    let r1 = e1[0].portable_hypot(e1[1]);
    let r2 = e2[0].portable_hypot(e2[1]);
    if !r1.is_finite() || !r2.is_finite() {
        return TransformedConic::Degenerate;
    }

    let (major_vec, major_r, minor_r) = if r1 >= r2 { (e1, r1, r2) } else { (e2, r2, r1) };

    if major_r <= MIN_CURVE_EXTENT {
        return TransformedConic::Degenerate;
    }
    if minor_r <= MIN_CURVE_EXTENT {
        if let Some((theta1, delta_theta)) = arc_angles {
            let p_start = eval_transformed_ellipse(c_prime, up, vp, theta1);
            let p_end = eval_transformed_ellipse(c_prime, up, vp, theta1 + delta_theta);
            let dist = (p_end[0] - p_start[0]).portable_hypot(p_end[1] - p_start[1]);
            if dist > MIN_CURVE_EXTENT {
                return TransformedConic::Line {
                    start: p_start,
                    end: p_end,
                };
            }
        }
        return TransformedConic::Degenerate;
    }

    let is_circle = (major_r - minor_r) <= CIRCLE_RATIO_TOL * major_r;
    let major_unit = [major_vec[0] / major_r, major_vec[1] / major_r];
    let minor_ccw = [-major_unit[1], major_unit[0]];

    match arc_angles {
        None => {
            if is_circle {
                TransformedConic::Circle {
                    center: c_prime,
                    radius: 0.5 * (major_r + minor_r),
                }
            } else {
                TransformedConic::Ellipse {
                    center: c_prime,
                    major: major_unit,
                    radii: [major_r, minor_r],
                    range: None,
                    reversed: false,
                }
            }
        }
        Some((theta1, delta_theta)) => {
            if covers_full_turn(delta_theta, FULL_TURN_EPS) {
                return if is_circle {
                    TransformedConic::Circle {
                        center: c_prime,
                        radius: 0.5 * (major_r + minor_r),
                    }
                } else {
                    TransformedConic::Ellipse {
                        center: c_prime,
                        major: major_unit,
                        radii: [major_r, minor_r],
                        range: None,
                        reversed: false,
                    }
                };
            }

            let p_start = eval_transformed_ellipse(c_prime, up, vp, theta1);
            let p_mid = eval_transformed_ellipse(c_prime, up, vp, theta1 + 0.5 * delta_theta);
            let p_end = eval_transformed_ellipse(c_prime, up, vp, theta1 + delta_theta);

            if is_circle {
                let radius = 0.5 * (major_r + minor_r);
                let a_start = (p_start[1] - c_prime[1]).portable_atan2(p_start[0] - c_prime[0]);
                let a_mid = (p_mid[1] - c_prime[1]).portable_atan2(p_mid[0] - c_prime[0]);
                let a_end = (p_end[1] - c_prime[1]).portable_atan2(p_end[0] - c_prime[0]);
                let (start, end, reversed) = orient_ccw_range(a_start, a_mid, a_end);
                TransformedConic::Arc {
                    center: c_prime,
                    radius,
                    start,
                    end,
                    reversed,
                }
            } else {
                let psi = |p: [f64; 2]| {
                    let dx = p[0] - c_prime[0];
                    let dy = p[1] - c_prime[1];
                    let x_local = (dx * major_unit[0] + dy * major_unit[1]) / major_r;
                    let y_local = (dx * minor_ccw[0] + dy * minor_ccw[1]) / minor_r;
                    y_local.portable_atan2(x_local)
                };
                let a_start = psi(p_start);
                let a_mid = psi(p_mid);
                let a_end = psi(p_end);
                let (start, end, reversed) = orient_ccw_range(a_start, a_mid, a_end);
                TransformedConic::Ellipse {
                    center: c_prime,
                    major: major_unit,
                    radii: [major_r, minor_r],
                    range: Some([start, end]),
                    reversed,
                }
            }
        }
    }
}

fn eval_transformed_ellipse(c: [f64; 2], up: [f64; 2], vp: [f64; 2], theta: f64) -> [f64; 2] {
    let (sin_t, cos_t) = theta.portable_sin_cos();
    [
        c[0] + up[0] * cos_t + vp[0] * sin_t,
        c[1] + up[1] * cos_t + vp[1] * sin_t,
    ]
}

fn orient_ccw_range(start: f64, mid: f64, end: f64) -> (f64, f64, bool) {
    let d_mid = f64::rem_euclid(mid - start, TAU);
    let d_end = f64::rem_euclid(end - start, TAU);
    if d_mid <= d_end {
        (start, end, false)
    } else {
        (end, start, true)
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::FRAC_PI_2;

    use super::{parse_transform_list, transform_conic, Affine2, TransformedConic};

    const EPS: f64 = 1e-9;

    #[test]
    fn parses_all_six_svg_transform_functions_and_composition() {
        let m = parse_transform_list(
            "translate(10, 20) rotate(90) scale(2, 3) skewX(0) skewY(0) matrix(1 0 0 1 5 -5)",
        )
        .expect("valid transform list");
        // Apply right to left to (0, 0):
        // matrix -> (5, -5)
        // scale(2,3) -> (10, -15)
        // rotate(90) -> (15, 10)
        // translate(10, 20) -> (25, 30)
        let p = m.apply_point([0.0, 0.0]).expect("finite");
        assert!((p[0] - 25.0).abs() < EPS, "{p:?}");
        assert!((p[1] - 30.0).abs() < EPS, "{p:?}");

        let rot_about = parse_transform_list("rotate(90 10 10)").expect("rotate with pivot");
        let q = rot_about.apply_point([20.0, 10.0]).expect("finite");
        assert!((q[0] - 10.0).abs() < EPS, "{q:?}");
        assert!((q[1] - 20.0).abs() < EPS, "{q:?}");

        let skew = parse_transform_list("skewX(45)").expect("skewX");
        let s = skew.apply_point([0.0, 10.0]).expect("finite");
        assert!((s[0] - 10.0).abs() < EPS, "{s:?}");
        assert!((s[1] - 10.0).abs() < EPS, "{s:?}");

        assert!(parse_transform_list("skewX(90)").is_err());
        assert!(parse_transform_list("bogus(1)").is_err());
        assert!(parse_transform_list("translate(1, 2, 3)").is_err());
    }

    #[test]
    fn transforms_circle_under_non_uniform_scale_and_y_flip_arc() {
        let scaled = Affine2::scale(3.0, 2.0);
        let conic = transform_conic(scaled, [1.0, 2.0], 5.0, 5.0, 0.0, None);
        let TransformedConic::Ellipse {
            center,
            radii,
            range,
            ..
        } = conic
        else {
            panic!("expected ellipse, got {conic:?}");
        };
        assert!((center[0] - 3.0).abs() < EPS);
        assert!((center[1] - 4.0).abs() < EPS);
        assert!((radii[0] - 15.0).abs() < EPS);
        assert!((radii[1] - 10.0).abs() < EPS);
        assert!(range.is_none());

        // SVG positive sweep from 0 to +90 deg goes from (10, 0) to (0, 10).
        // Under FLIP_Y, it goes from (10, 0) to (0, -10), which is CW in CAD XY!
        // Therefore CADIR stores the CCW arc from -pi/2 to 0 with reversed = true.
        let arc = transform_conic(
            Affine2::FLIP_Y,
            [0.0, 0.0],
            10.0,
            10.0,
            0.0,
            Some((0.0, FRAC_PI_2)),
        );
        let TransformedConic::Arc {
            center,
            radius,
            start,
            end,
            reversed,
        } = arc
        else {
            panic!("expected arc, got {arc:?}");
        };
        assert!(reversed);
        assert!((center[0]).abs() < EPS && (center[1]).abs() < EPS);
        assert!((radius - 10.0).abs() < EPS);
        assert!((start + FRAC_PI_2).abs() < EPS, "start={start}");
        assert!(end.abs() < EPS, "end={end}");
    }
}
