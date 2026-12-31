// SPDX-License-Identifier: Apache-2.0
//! Evaluation of native surfaces, edge curves, and pcurves in the
//! parameterisations of §8.4 to §8.16.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::TAU;

use cadmpeg_ir::eval::SpanBasis;
use cadmpeg_ir::math::array::{add, distance, norm, scale, sub};
use cadmpeg_ir::numeric::minimum;
use cadmpeg_ir::numeric::planar::ellipse;

use super::model::{BsplineCurve, BsplineSurface, CurveGeometry, SurfaceGeometry, Vec2, Vec3};

const NEAREST_SAMPLES: u32 = 16;
const NEAREST_REFINEMENT_STEPS: u32 = 24;
/// Most curve evaluations of one [`nearest_distance`] search, which refines at
/// both ends of a closed curve.
pub(crate) const NEAREST_POINT_WORK: u32 = NEAREST_SAMPLES + 1 + 2 * (2 + NEAREST_REFINEMENT_STEPS);

fn combine(terms: &[(f64, Vec3)]) -> Vec3 {
    terms.iter().fold([0.0; 3], |sum, (weight, vector)| {
        add(sum, scale(*vector, *weight))
    })
}

fn basis(knots: &[f64], order: usize, t: f64) -> Option<SpanBasis> {
    let [low, high] = knot_domain(knots, order)?;
    if !(low.is_finite() && high.is_finite()) {
        return None;
    }
    SpanBasis::at(
        knots,
        knots.len().checked_sub(order)?,
        t.clamp(low.min(high), high.max(low)),
    )
}

pub(crate) fn knot_domain(knots: &[f64], order: usize) -> Option<Vec2> {
    let pole_count = knots.len().checked_sub(order)?;
    Some([*knots.get(order.checked_sub(1)?)?, *knots.get(pole_count)?])
}

pub(crate) fn bspline_curve_point<const N: usize>(
    curve: &BsplineCurve<N>,
    t: f64,
) -> Option<[f64; N]> {
    let basis = basis(&curve.knots, curve.order, t)?;
    let weighted = basis.blend(|index| curve.weighted.get(index).copied())?;
    let [weight] = basis.blend(|index| Some([*curve.weights.get(index)?]))?;
    (weight != 0.0 && weight.is_finite()).then(|| scale(weighted, weight.recip()))
}

fn wrap(knots: &[f64], order: usize, periodic: bool, t: f64) -> Option<f64> {
    if !periodic {
        return Some(t);
    }
    let [low, high] = knot_domain(knots, order)?;
    let period = high - low;
    Some(if period > 0.0 {
        low + f64::rem_euclid(t - low, period)
    } else {
        t
    })
}

pub(crate) fn bspline_surface_point(surface: &BsplineSurface, uv: Vec2) -> Option<Vec3> {
    let [u_periodic, v_periodic] = surface.periodic;
    let u_at = wrap(&surface.u_knots, surface.u_order, u_periodic, uv[0])?;
    let v_at = wrap(&surface.v_knots, surface.v_order, v_periodic, uv[1])?;
    let u_basis = basis(&surface.u_knots, surface.u_order, u_at)?;
    let v_basis = basis(&surface.v_knots, surface.v_order, v_at)?;
    let [weighted @ .., weight] = u_basis.blend(|u| {
        let row = u.checked_mul(surface.v_count)?;
        v_basis.blend(|v| surface.poles.get(row.checked_add(v)?).copied())
    })?;
    (weight != 0.0 && weight.is_finite()).then(|| scale(weighted, weight.recip()))
}

pub(crate) fn surface_point(surface: &SurfaceGeometry, uv: Vec2) -> Option<Vec3> {
    let [u, v] = uv;
    let (cos_u, sin_u) = (u.cos(), u.sin());
    match surface {
        SurfaceGeometry::Plane {
            origin,
            u_axis,
            v_axis,
            ..
        } => Some(add(*origin, combine(&[(u, *u_axis), (v, *v_axis)]))),
        SurfaceGeometry::Cylinder { origin, x, y, axis } => Some(add(
            *origin,
            combine(&[(cos_u, *x), (sin_u, *y), (v, *axis)]),
        )),
        SurfaceGeometry::Cone {
            origin,
            x,
            y,
            axis,
            a,
            b,
        } => {
            let radius = a + b * v;
            Some(add(
                *origin,
                combine(&[(v, *axis), (radius * cos_u, *x), (radius * sin_u, *y)]),
            ))
        }
        SurfaceGeometry::Sphere { center, x, y, z } => Some(add(
            *center,
            combine(&[(v.cos() * cos_u, *x), (v.cos() * sin_u, *y), (v.sin(), *z)]),
        )),
        SurfaceGeometry::Torus(torus) => {
            let minor_radius = norm(torus.minor_cos);
            Some(add(
                torus.origin,
                combine(&[
                    (cos_u, torus.major_cos),
                    (sin_u, torus.major_sin),
                    (v.cos() * cos_u, torus.minor_cos),
                    (-v.cos() * minor_radius * sin_u, torus.minor_sin),
                    (v.sin(), torus.minor_axial),
                ]),
            ))
        }
        SurfaceGeometry::Bspline(surface) => bspline_surface_point(surface, uv),
        SurfaceGeometry::Undefined { .. } => None,
    }
}

/// Natural parameter interval of a curve (§8.15, §8.16). A polyline is
/// parameterised by point index.
pub(crate) fn curve_interval<const N: usize>(curve: &CurveGeometry<N>) -> Option<Vec2> {
    match curve {
        CurveGeometry::Circle(conic) | CurveGeometry::Ellipse(conic) => {
            Some(conic.range.unwrap_or([0.0, TAU]))
        }
        CurveGeometry::Line { .. } => Some([0.0, 1.0]),
        CurveGeometry::Point(_) => Some([0.0, 0.0]),
        CurveGeometry::Bspline(curve) => curve
            .range
            .or_else(|| knot_domain(&curve.knots, curve.order)),
        CurveGeometry::Polyline(points) => {
            let last = points.len().checked_sub(1)?;
            Some([0.0, cadmpeg_core::convert::f64_from_index(last)?])
        }
        CurveGeometry::Composite(_) | CurveGeometry::Undefined { .. } => None,
    }
}

pub(crate) fn curve_point<const N: usize>(curve: &CurveGeometry<N>, t: f64) -> Option<[f64; N]> {
    if !t.is_finite() {
        return None;
    }
    match curve {
        CurveGeometry::Circle(conic) | CurveGeometry::Ellipse(conic) => {
            // The axes of a stored conic carry its radii.
            let [[x, y], _] = ellipse::offsets([1.0, 1.0], t);
            Some(add(conic.center, add(scale(conic.x, x), scale(conic.y, y))))
        }
        CurveGeometry::Line { origin, direction } => Some(add(*origin, scale(*direction, t))),
        CurveGeometry::Point(point) => Some(*point),
        CurveGeometry::Bspline(curve) => bspline_curve_point(curve, t),
        CurveGeometry::Polyline(points) => {
            let last = points.len().checked_sub(1)?;
            let clamped = t.clamp(0.0, cadmpeg_core::convert::f64_from_index(last)?);
            let index = cadmpeg_core::convert::truncate_f64_to_usize(clamped.floor())?.min(last);
            let next = if index < last {
                index.checked_add(1)?
            } else {
                last
            };
            let fraction = clamped - cadmpeg_core::convert::f64_from_index(index)?;
            let start = *points.get(index)?;
            Some(add(start, scale(sub(*points.get(next)?, start), fraction)))
        }
        CurveGeometry::Composite(_) | CurveGeometry::Undefined { .. } => None,
    }
}

pub(crate) fn curve_ends<const N: usize>(curve: &CurveGeometry<N>) -> Option<[[f64; N]; 2]> {
    let [start, end] = curve_interval(curve)?;
    let ends = [curve_point(curve, start)?, curve_point(curve, end)?];
    ends.iter()
        .flatten()
        .all(|value| value.is_finite())
        .then_some(ends)
}

/// Most curve evaluations of one [`nearest_distance`] search over `interval`,
/// scaled by the distinct knot spans of a B-spline.
pub(crate) fn nearest_point_work<const N: usize>(
    curve: &CurveGeometry<N>,
    interval: Vec2,
) -> Option<usize> {
    let base = usize::try_from(NEAREST_POINT_WORK).ok()?;
    let spans = match curve {
        CurveGeometry::Bspline(bspline) => {
            let [low, high] = if interval[0] <= interval[1] {
                interval
            } else {
                [interval[1], interval[0]]
            };
            let mut count = 1_usize;
            let mut prev = low;
            for knot in bspline
                .knots
                .iter()
                .copied()
                .filter(|knot| *knot > low && *knot < high)
            {
                if knot > prev {
                    count = count.checked_add(1)?;
                    prev = knot;
                }
            }
            count
        }
        _ => 1,
    };
    base.checked_mul(spans)
}

/// Distance from `point` to `curve` over `interval`: the nearest of
/// [`NEAREST_SAMPLES`] samples (per knot span on B-splines), refined by a
/// golden-section search in the sample intervals next to it. Unevaluable
/// parameters are skipped.
pub(crate) fn nearest_distance<const N: usize>(
    curve: &CurveGeometry<N>,
    interval: Vec2,
    point: [f64; N],
) -> Option<f64> {
    let gap = |t: f64| -> Result<f64, std::convert::Infallible> {
        Ok(curve_point(curve, t).map_or(f64::INFINITY, |at| distance(at, point)))
    };
    let knots = match curve {
        CurveGeometry::Bspline(bspline) => bspline.knots.as_slice(),
        _ => &[],
    };
    let Ok(found) = minimum::sampled_spans(
        interval,
        knots,
        NEAREST_SAMPLES,
        NEAREST_REFINEMENT_STEPS,
        f64::NEG_INFINITY,
        gap,
    );
    found.map(|nearest| nearest.value)
}

#[cfg(test)]
mod tests;
