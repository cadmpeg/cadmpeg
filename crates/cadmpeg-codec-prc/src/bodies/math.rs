// SPDX-License-Identifier: Apache-2.0
//! Affine transform, frame, and parameterization helpers for PRC body lowering.

use cadmpeg_ir::geometry::revolved::apex_height;
use std::collections::BTreeSet;

use cadmpeg_ir::math::Point2;
use cadmpeg_ir::transform::{Transform, Transform2};

use super::curves::{ellipse_of, MAX_CARRIER_DEPTH};
use super::input::{
    Affine2, Affine3, CurveInput, CurveInputKind, CurveParam, SurfaceInput, SurfaceInputKind,
    UvParam,
};
use super::surfaces::MAX_SURFACE_DEPTH;
use cadmpeg_core::CodecError;

/// Distance from the sentinel at which a domain bound still reads as open.
const SENTINEL_TOLERANCE: f64 = 1.0e-6;
/// Excess over a full turn that rounding leaves in an angle range.
pub(crate) const TURN_TOLERANCE: f64 = 1.0e-9;
/// Smallest half-angle tangent that places a cone apex.
const MIN_CONE_SLOPE: f64 = 1.0e-12;

/// Sentinel used in PRC domains to denote an unbounded parameter extent.
pub(crate) const DOMAIN_INFINITY_SENTINEL: f64 = 12_345.0;

/// Returns `true` when `value` matches the PRC unbounded-domain sentinel magnitude.
/// `a + b` as an index or ordinal.
pub(crate) fn index_sum(a: usize, b: usize) -> Result<usize, CodecError> {
    a.checked_add(b)
        .ok_or_else(|| CodecError::malformed("prc brep index overflow"))
}

#[must_use]
pub(crate) fn is_domain_sentinel(value: f64) -> bool {
    !value.is_finite() || (value.abs() - DOMAIN_INFINITY_SENTINEL).abs() <= SENTINEL_TOLERANCE
}

/// Identity 3x4 affine matrix.
#[must_use]
pub(crate) const fn identity_affine3() -> Affine3 {
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]
}

/// Scales the translation column of `affine` by `scale`.
#[must_use]
pub(crate) fn scale_affine3_translation(mut affine: Affine3, scale: f64) -> Affine3 {
    affine[0][3] *= scale;
    affine[1][3] *= scale;
    affine[2][3] *= scale;
    affine
}

/// Applies `affine` to a 3D point.
#[must_use]
pub(crate) fn apply_affine3_point(affine: Affine3, p: [f64; 3]) -> [f64; 3] {
    [
        affine[0][0] * p[0] + affine[0][1] * p[1] + affine[0][2] * p[2] + affine[0][3],
        affine[1][0] * p[0] + affine[1][1] * p[1] + affine[1][2] * p[2] + affine[1][3],
        affine[2][0] * p[0] + affine[2][1] * p[1] + affine[2][2] * p[2] + affine[2][3],
    ]
}

/// Applies the linear 3x3 part of `affine` to a direction vector.
#[must_use]
pub(crate) fn apply_affine3_vector(affine: Affine3, v: [f64; 3]) -> [f64; 3] {
    [
        affine[0][0] * v[0] + affine[0][1] * v[1] + affine[0][2] * v[2],
        affine[1][0] * v[0] + affine[1][1] * v[1] + affine[1][2] * v[2],
        affine[2][0] * v[0] + affine[2][1] * v[1] + affine[2][2] * v[2],
    ]
}

/// Returns `true` when `affine` equals the identity within `tol`.
#[must_use]
pub(crate) fn is_identity_affine3(affine: Affine3, tol: f64) -> bool {
    let id = identity_affine3();
    for r in 0..3 {
        for c in 0..4 {
            if !affine[r][c].is_finite() || (affine[r][c] - id[r][c]).abs() > tol {
                return false;
            }
        }
    }
    true
}

/// Converts a finite `Affine3` into a CADIR `Transform`.
#[must_use]
pub(crate) fn to_ir_transform(affine: Affine3) -> Option<Transform> {
    Transform::affine(affine)
}

/// Converts a finite `Affine2` into a CADIR `Transform2`.
#[must_use]
pub(crate) fn to_ir_transform2(affine: Affine2) -> Option<Transform2> {
    Transform2::affine(affine)
}

/// Builds a 3x4 affine matrix from column-major 3x3 entries and a translation vector
/// (PRC `MATH_FCT_3D_Linear`).
#[must_use]
pub(crate) const fn affine3_from_col_major(m: [f64; 9], t: [f64; 3]) -> Affine3 {
    [
        [m[0], m[3], m[6], t[0]],
        [m[1], m[4], m[7], t[1]],
        [m[2], m[5], m[8], t[2]],
    ]
}

/// Computes `s = coeff_a * t + coeff_b` for a PRC `Parameterization`.
#[must_use]
pub(crate) fn map_curve_param(param: Option<CurveParam>, t: f64) -> f64 {
    match param {
        Some(p) if p.coeff_a.is_finite() && p.coeff_b.is_finite() && p.coeff_a != 0.0 => {
            p.coeff_a * t + p.coeff_b
        }
        _ => t,
    }
}

/// Maps a curve parameter range `[t0, t1]` through `param`, returning sorted finite bounds.
#[must_use]
pub(crate) fn map_curve_interval(
    param: Option<CurveParam>,
    trim: Option<[f64; 2]>,
) -> Option<[f64; 2]> {
    let raw = trim.or_else(|| param.map(|p| p.interval))?;
    let a = map_curve_param(param, raw[0]);
    let b = map_curve_param(param, raw[1]);
    if !a.is_finite() || !b.is_finite() {
        return None;
    }
    if a <= b {
        Some([a, b])
    } else {
        Some([b, a])
    }
}

/// The identity 2x3 affine matrix.
pub(crate) const IDENTITY_AFFINE2: Affine2 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];

/// Composes `outer` after `inner`.
#[must_use]
pub(crate) fn compose_affine2(outer: Affine2, inner: Affine2) -> Affine2 {
    let row = |r: [f64; 3]| {
        [
            r[0] * inner[0][0] + r[1] * inner[1][0],
            r[0] * inner[0][1] + r[1] * inner[1][1],
            r[0] * inner[0][2] + r[1] * inner[1][2] + r[2],
        ]
    };
    [row(outer[0]), row(outer[1])]
}

/// The point that `affine` takes to `point`. `affine` scales, moves and exchanges
/// the axes.
#[must_use]
pub(crate) fn invert_affine2(affine: Affine2, point: [f64; 2]) -> [f64; 2] {
    let [first, second] = affine;
    let det = first[0] * second[1] - first[1] * second[0];
    let moved = [point[0] - first[2], point[1] - second[2]];
    [
        (second[1] * moved[0] - first[1] * moved[1]) / det,
        (first[0] * moved[1] - second[0] * moved[0]) / det,
    ]
}

/// Applies `affine` to a 2D point.
#[must_use]
pub(crate) fn apply_affine2(affine: Affine2, p: [f64; 2]) -> Point2 {
    Point2::new(
        affine[0][0] * p[0] + affine[0][1] * p[1] + affine[0][2],
        affine[1][0] * p[0] + affine[1][1] * p[1] + affine[1][2],
    )
}

/// The map from a surface's declared PRC parameters to its implicit ones:
/// `a * p + b` on each declared value, the first by the `u` pair and the second
/// by the `v` pair, then the axis exchange.
#[must_use]
pub(crate) fn implicit_uv_map(uv_param: Option<UvParam>) -> Affine2 {
    let Some(uv) = uv_param else {
        return IDENTITY_AFFINE2;
    };
    let coefficient = |a: f64| if a.is_finite() && a != 0.0 { a } else { 1.0 };
    let offset = |b: f64| if b.is_finite() { b } else { 0.0 };
    let exchange = if uv.swap_uv {
        [[0.0, 1.0, 0.0], [1.0, 0.0, 0.0]]
    } else {
        IDENTITY_AFFINE2
    };
    compose_affine2(
        exchange,
        [
            [coefficient(uv.u_coeff_a), 0.0, offset(uv.u_coeff_b)],
            [0.0, coefficient(uv.v_coeff_a), offset(uv.v_coeff_b)],
        ],
    )
}

/// The height a cone of negative radius is moved by, so that the CADIR cone
/// has radius zero at its origin.
#[must_use]
pub(crate) fn cone_origin_shift(radius: f64, semi_angle: f64) -> f64 {
    let slope = semi_angle.tan();
    apex_height(radius, slope)
        .filter(|_| radius < 0.0 && slope.abs() > MIN_CONE_SLOPE)
        .unwrap_or(0.0)
}

/// The surface that the copies and offsets of a surface are made from.
pub(crate) struct BaseSurface<'a> {
    pub(crate) surface: &'a SurfaceInput,
    /// Takes the declared parameters of the copy to the implicit ones of `surface`.
    pub(crate) implicit: Affine2,
    /// The domain that the first surface to state one gives the copy.
    pub(crate) domain: Option<[[f64; 2]; 2]>,
}

/// Looks under the copies and offsets of surface `index`. Each of them runs in
/// the declared parameters of the surface it is made from, after its own map.
#[must_use]
pub(crate) fn base_surface(surfaces: &[SurfaceInput], index: usize) -> Option<BaseSurface<'_>> {
    let mut surface = surfaces.get(index)?;
    let mut implicit = IDENTITY_AFFINE2;
    let mut domain = None;
    for _ in 0..=MAX_SURFACE_DEPTH {
        implicit = compose_affine2(implicit_uv_map(surface.uv_param), implicit);
        domain = domain.or(surface.uv_param.map(|uv| uv.domain));
        let under = match &surface.kind {
            SurfaceInputKind::Offset { base, .. }
            | SurfaceInputKind::Transformed {
                base,
                nonlinear: false,
                ..
            } => surfaces.get(*base),
            _ => None,
        };
        let Some(under) = under else {
            break;
        };
        surface = under;
    }
    Some(BaseSurface {
        surface,
        implicit,
        domain,
    })
}

/// The declared PRC parameter `t` of curve `index` as a parameter of its CADIR
/// carrier, with the curve that the copies and offsets of `index` are made
/// from. Each of them runs in the declared parameter of the curve it is made
/// from, after its own map.
#[must_use]
pub(crate) fn on_carrier(
    curves: &[CurveInput],
    index: usize,
    t: f64,
    scale: f64,
) -> Option<(f64, &CurveInput)> {
    let mut curve = curves.get(index)?;
    let mut t = t;
    for _ in 0..=MAX_CARRIER_DEPTH {
        t = map_curve_param(curve.param, t);
        let under = match &curve.kind {
            CurveInputKind::Offset { base, .. }
            | CurveInputKind::Transformed {
                base,
                nonlinear: false,
                ..
            } => curves.get(*base),
            _ => None,
        };
        let Some(under) = under else {
            break;
        };
        curve = under;
    }
    let t = match &curve.kind {
        // A CADIR line runs in millimetres.
        CurveInputKind::Line => t * scale,
        // A CADIR ellipse starts on its major axis.
        CurveInputKind::Ellipse { rx, ry } => {
            ellipse_of([*rx, *ry]).map_or(t, |(_, shift)| t + shift)
        }
        _ => t,
    };
    Some((t, curve))
}

/// The map `t -> a * t + b` of [`on_carrier`], as `[a, b]`.
fn curve_carrier_map(curves: &[CurveInput], index: usize, scale: f64) -> [f64; 2] {
    let at = |t| on_carrier(curves, index, t, scale).map(|(carrier, _)| carrier);
    match (at(0.0), at(1.0)) {
        (Some(zero), Some(one)) => [one - zero, zero],
        _ => [1.0, 0.0],
    }
}

/// Whether `map` mirrors the parameter plane.
fn mirrors(map: Affine2) -> bool {
    map[0][0] * map[1][1] - map[0][1] * map[1][0] < 0.0
}

/// Whether the normal of the CADIR carrier of surface `index` is opposite to
/// the PRC surface normal, which is that of its declared `u` and `v`. `None`
/// for a ruled surface whose two curves run opposite ways.
#[must_use]
pub(crate) fn carrier_reverses_normal(
    surfaces: &[SurfaceInput],
    curves: &[CurveInput],
    index: usize,
) -> Option<bool> {
    if let Some(map) = carrier_uv_map(surfaces, curves, index, 1.0) {
        return Some(mirrors(map));
    }
    // Only a ruled surface has no one map. Its carrier exchanges `u` and `v`.
    let base = base_surface(surfaces, index)?;
    let SurfaceInputKind::Ruled { first, second } = &base.surface.kind else {
        return None;
    };
    let backwards = |curve| curve_carrier_map(curves, curve, 1.0)[0] < 0.0;
    let first = backwards(*first);
    (first == backwards(*second)).then(|| first == mirrors(base.implicit))
}

/// Curve `index` and the curves that it is a copy or an offset of.
fn curve_chain(curves: &[CurveInput], index: usize) -> impl Iterator<Item = &CurveInput> {
    std::iter::successors(curves.get(index), |curve| match &curve.kind {
        CurveInputKind::Offset { base, .. }
        | CurveInputKind::Transformed {
            base,
            nonlinear: false,
            ..
        } => curves.get(*base),
        _ => None,
    })
    .take(MAX_CARRIER_DEPTH + 1)
}

/// Whether the coefficients of `curve` move its parameter.
fn has_coefficients(curve: &CurveInput) -> bool {
    [0.0, 1.0]
        .iter()
        .any(|&t| map_curve_param(curve.param, t).to_bits() != t.to_bits())
}

/// Whether the coefficients of `curve` turn its parameter round.
fn turns_parameter(curve: &CurveInput) -> bool {
    map_curve_param(curve.param, 1.0) < map_curve_param(curve.param, 0.0)
}

/// Whether curve `index` is a copy or an offset of a curve whose parameters are
/// not its implicit ones, so that the parameters the copy runs in are assumed.
#[must_use]
pub(crate) fn curve_copy_is_assumed(curves: &[CurveInput], index: usize) -> bool {
    curve_chain(curves, index).skip(1).any(has_coefficients)
}

/// Whether [`carrier_uv_map`] for surface `index` rests on a reading that the
/// stored data does not settle.
#[must_use]
pub(crate) fn surface_map_is_assumed(
    surfaces: &[SurfaceInput],
    curves: &[CurveInput],
    index: usize,
) -> bool {
    let mut surface = surfaces.get(index);
    for _ in 0..=MAX_SURFACE_DEPTH {
        let Some(
            SurfaceInputKind::Offset { base, .. }
            | SurfaceInputKind::Transformed {
                base,
                nonlinear: false,
                ..
            },
        ) = surface.map(|surface| &surface.kind)
        else {
            break;
        };
        surface = surfaces.get(*base);
        if surface.is_some_and(|under| implicit_uv_map(under.uv_param) != IDENTITY_AFFINE2) {
            return true;
        }
    }
    match surface.map(|surface| &surface.kind) {
        Some(SurfaceInputKind::Extrusion { base_curve, .. }) => {
            curve_chain(curves, *base_curve).any(has_coefficients)
        }
        // The order of the two curves is assumed, with any coefficients.
        Some(SurfaceInputKind::Ruled { .. } | SurfaceInputKind::FromCurves { .. }) => true,
        Some(SurfaceInputKind::Revolution { base_curve, .. }) => {
            curve_copy_is_assumed(curves, *base_curve)
        }
        _ => false,
    }
}

/// Whether the side of surface `index`, which its normal and its offsets take,
/// rests on a reading that the stored data does not settle.
#[must_use]
pub(crate) fn surface_side_is_assumed(
    surfaces: &[SurfaceInput],
    curves: &[CurveInput],
    index: usize,
) -> bool {
    // A blend takes its side from its supports, which may refer back to it.
    let mut pending = vec![index];
    let mut seen = BTreeSet::new();
    while let Some(index) = pending.pop() {
        if !seen.insert(index) {
            continue;
        }
        let mut surface = surfaces.get(index);
        for _ in 0..=MAX_SURFACE_DEPTH {
            match surface.map(|surface| &surface.kind) {
                Some(SurfaceInputKind::Offset { base, .. }) => {
                    if carrier_reverses_normal(surfaces, curves, *base) != Some(false) {
                        return true;
                    }
                    surface = surfaces.get(*base);
                }
                Some(SurfaceInputKind::Transformed {
                    base,
                    nonlinear: false,
                    ..
                }) => {
                    surface = surfaces.get(*base);
                    if surface.is_some_and(|under| mirrors(implicit_uv_map(under.uv_param))) {
                        return true;
                    }
                }
                _ => break,
            }
        }
        let assumed = match surface.map(|surface| &surface.kind) {
            Some(SurfaceInputKind::Extrusion { base_curve, .. }) => {
                curve_chain(curves, *base_curve).any(turns_parameter)
            }
            // Either curve may come first.
            Some(SurfaceInputKind::Ruled { .. } | SurfaceInputKind::FromCurves { .. }) => true,
            Some(SurfaceInputKind::Revolution { base_curve, .. }) => {
                curve_chain(curves, *base_curve)
                    .skip(1)
                    .any(turns_parameter)
            }
            Some(SurfaceInputKind::RollingBall { supports, .. }) => {
                pending.extend(supports.iter().flatten().map(|support| support.surface));
                false
            }
            _ => false,
        };
        if assumed {
            return true;
        }
    }
    false
}

/// The map from the declared PRC parameters of surface `index` to the
/// parameters of its CADIR carrier, whose lengths are millimetres. A surface
/// swept from curves runs in the parameters of their carriers. `None` for a
/// ruled surface whose two curves run in different carrier parameters, so that
/// no one map takes its parameters to both.
#[must_use]
pub(crate) fn carrier_uv_map(
    surfaces: &[SurfaceInput],
    curves: &[CurveInput],
    index: usize,
    scale: f64,
) -> Option<Affine2> {
    let Some(base) = base_surface(surfaces, index) else {
        return Some(IDENTITY_AFFINE2);
    };
    let curve = |index| curve_carrier_map(curves, index, scale);
    let carrier = match &base.surface.kind {
        SurfaceInputKind::Plane => [[scale, 0.0, 0.0], [0.0, scale, 0.0]],
        SurfaceInputKind::Cylinder { .. } => [[1.0, 0.0, 0.0], [0.0, scale, 0.0]],
        SurfaceInputKind::Cone {
            radius_at_origin,
            semi_angle,
        } => {
            let shift = cone_origin_shift(*radius_at_origin * scale, *semi_angle);
            [[1.0, 0.0, 0.0], [0.0, scale, -shift]]
        }
        SurfaceInputKind::Extrusion { base_curve, .. } => {
            let [a, b] = curve(*base_curve);
            [[a, 0.0, b], [0.0, 1.0, 0.0]]
        }
        SurfaceInputKind::Revolution { base_curve, .. } => {
            let [a, b] = curve(*base_curve);
            [[1.0, 0.0, 0.0], [0.0, a, b]]
        }
        SurfaceInputKind::Ruled { first, second } => {
            let [a, b] = curve(*first);
            let [c, d] = curve(*second);
            if a.to_bits() != c.to_bits() || b.to_bits() != d.to_bits() {
                return None;
            }
            // PRC runs `u` across from the first curve to the second and `v`
            // along them; the neutral ruled surface runs the other way round.
            [[0.0, a, b], [1.0, 0.0, 0.0]]
        }
        SurfaceInputKind::FromCurves { first, second, .. } => {
            let ([a, b], [c, d]) = (curve(*first), curve(*second));
            [[a, 0.0, b], [0.0, c, d]]
        }
        SurfaceInputKind::Blend03 { v_span, .. } if v_span.is_finite() && *v_span > 0.0 => {
            [[1.0, 0.0, 0.0], [0.0, v_span.recip(), 0.0]]
        }
        _ => IDENTITY_AFFINE2,
    };
    Some(compose_affine2(carrier, base.implicit))
}

/// Scales a 3D point by `scale`.
#[must_use]
pub(crate) fn scale_point3(p: [f64; 3], scale: f64) -> [f64; 3] {
    [p[0] * scale, p[1] * scale, p[2] * scale]
}

/// Euclidean distance between two 3D points.
#[must_use]
pub(crate) fn dist3(a: [f64; 3], b: [f64; 3]) -> f64 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    (dx * dx + dy * dy + dz * dz).sqrt()
}

/// Normalizes a 3D vector, returning `None` when degenerate or non-finite.
#[must_use]
pub(crate) fn normalize3(v: [f64; 3]) -> Option<[f64; 3]> {
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if !n.is_finite() || n <= 1.0e-15 {
        return None;
    }
    Some([v[0] / n, v[1] / n, v[2] / n])
}
