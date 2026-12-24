// SPDX-License-Identifier: Apache-2.0
//! Circles through points of a plane.
//!
//! Both forms measure the points from one of them and scale them by a power of
//! two, so that a small circle far from the origin keeps its digits.

use crate::math::portable::Portable;
use crate::math::{power_of_two_bound, power_of_two_product, Point2};
use crate::units::FinitePoint2;

/// The share of rounding in the products of coordinates below which points
/// count as collinear.
const EPS_COLLINEAR: f64 = 64.0 * f64::EPSILON;

/// The center and the radius of the circle through three points. `None` where
/// they are collinear or two of them are equal.
#[must_use]
pub fn through(a: Point2, b: Point2, c: Point2) -> Option<(FinitePoint2, f64)> {
    let chart = Chart::over(a, &[b, c])?;
    let [[bu, bv], [cu, cv]] = [b, c].map(|point| chart.local(point));
    let cross = bu.mul_add(cv, -(bv * cu));
    if cross.abs() <= EPS_COLLINEAR * bu.portable_hypot(bv) * cu.portable_hypot(cv) {
        return None;
    }
    let (b2, c2) = (bu.mul_add(bu, bv * bv), cu.mul_add(cu, cv * cv));
    let center = [
        0.5 * cv.mul_add(b2, -(bv * c2)) / cross,
        0.5 * bu.mul_add(c2, -(cu * b2)) / cross,
    ];
    chart.circle(center, center[0].portable_hypot(center[1]))
}

/// The center and the radius of the circle `|p|² = 2 c·p + d` with the least
/// sum of squared residuals over `points`. `None` where they are collinear.
///
/// The circle need not hold the points: the caller tests how far they are.
#[must_use]
pub fn fitted(points: &[Point2]) -> Option<(FinitePoint2, f64)> {
    let chart = Chart::over(*points.first()?, points)?;
    let (mut mean, mut count) = ([0.0; 2], 0.0);
    for point in points {
        let [u, v] = chart.local(*point);
        mean = [mean[0] + u, mean[1] + v];
        count += 1.0;
    }
    let mean = mean.map(|sum| sum / count);
    let [mut uu, mut uv, mut vv, mut u_square, mut v_square] = [0.0; 5];
    for point in points {
        let [u, v] = chart.local(*point);
        let (u, v) = (u - mean[0], v - mean[1]);
        let square = u.mul_add(u, v * v);
        uu += u * u;
        uv += u * v;
        vv += v * v;
        u_square += u * square;
        v_square += v * square;
    }
    let determinant = uu.mul_add(vv, -(uv * uv));
    if determinant <= EPS_COLLINEAR * (uu + vv) * (uu + vv) {
        return None;
    }
    let [u, v] = [
        0.5 * vv.mul_add(u_square, -(uv * v_square)) / determinant,
        0.5 * uu.mul_add(v_square, -(uv * u_square)) / determinant,
    ];
    let radius = (u.mul_add(u, v * v) + (uu + vv) / count).sqrt();
    chart.circle([mean[0] + u, mean[1] + v], radius)
}

/// Coordinates from one point of a set, with the largest between 0.5 and 1.
struct Chart {
    origin: Point2,
    exponent: i32,
}

impl Chart {
    /// `None` where no point differs from `origin` or a coordinate is not
    /// finite.
    fn over(origin: Point2, points: &[Point2]) -> Option<Self> {
        let extent = points.iter().fold(0.0_f64, |extent, point| {
            extent
                .max((point.u - origin.u).abs())
                .max((point.v - origin.v).abs())
        });
        Some(Self {
            origin,
            exponent: power_of_two_bound(extent)?,
        })
    }

    fn local(&self, point: Point2) -> [f64; 2] {
        [point.u - self.origin.u, point.v - self.origin.v]
            .map(|offset| power_of_two_product(offset, -self.exponent))
    }

    fn circle(&self, center: [f64; 2], radius: f64) -> Option<(FinitePoint2, f64)> {
        let [u, v, radius] =
            [center[0], center[1], radius].map(|value| power_of_two_product(value, self.exponent));
        (radius.is_finite() && radius > 0.0).then_some((
            FinitePoint2::new(Point2::new(self.origin.u + u, self.origin.v + v))?,
            radius,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{fitted, through};
    use crate::math::Point2;
    use crate::units::FinitePoint2;

    fn on_circle(center: Point2, radius: f64, angle: f64) -> Point2 {
        Point2::new(
            radius.mul_add(angle.cos(), center.u),
            radius.mul_add(angle.sin(), center.v),
        )
    }

    fn assert_circle(found: Option<(FinitePoint2, f64)>, center: Point2, radius: f64, near: f64) {
        let (found, found_radius) = found.expect("circle");
        let found = found.get();
        assert!(
            (found.u - center.u).hypot(found.v - center.v) <= near
                && (found_radius - radius).abs() <= near,
            "{found:?} {found_radius}"
        );
    }

    #[test]
    fn a_small_circle_far_from_the_origin_keeps_its_radius() {
        let center = Point2::new(1000.0, -3000.0);
        for radius in [0.01, 0.1, 5.0] {
            let points = [0.2, 1.1, 2.9, 4.0].map(|angle| on_circle(center, radius, angle));
            let [a, b, c, _] = points;
            assert_circle(through(a, b, c), center, radius, 1e-11);
            assert_circle(fitted(&points), center, radius, 1e-11);
        }
    }

    #[test]
    fn exact_points_state_an_exact_circle_at_every_scale() {
        for exponent in [-300, 0, 300] {
            let scale = 2.0_f64.powi(exponent);
            let point = |u: f64, v: f64| Point2::new(u * scale, v * scale);
            let points = [
                point(0.0, 0.0),
                point(-5.0, 5.0),
                point(-4.0, 2.0),
                point(3.0, 1.0),
            ];
            let circle = Some((
                FinitePoint2::new(point(0.0, 5.0)).expect("center"),
                5.0 * scale,
            ));
            assert_eq!(through(points[0], points[1], points[3]), circle);
            assert_eq!(fitted(&points), circle);
        }
    }

    #[test]
    fn a_fit_takes_the_mean_of_points_off_the_circle() {
        let points = [
            Point2::new(1.1, 0.0),
            Point2::new(-1.1, 0.0),
            Point2::new(0.0, 0.9),
            Point2::new(0.0, -0.9),
        ];
        let radius = (0.5_f64 * (1.21 + 0.81)).sqrt();
        assert_circle(fitted(&points), Point2::new(0.0, 0.0), radius, 1e-15);
    }

    #[test]
    fn collinear_and_repeated_points_have_no_circle() {
        let point = |t: f64| Point2::new(0.1 + 0.3 * t, 7.0 - 0.7 * t);
        assert_eq!(through(point(0.0), point(1.0), point(3.0)), None);
        assert_eq!(fitted(&[0.0, 1.0, 3.0, 4.5].map(point)), None);
        assert_eq!(through(point(0.0), point(1.0), Point2::new(0.1, 7.0)), None);
        assert_eq!(fitted(&[point(0.0), point(0.0)]), None);
        assert_eq!(fitted(&[]), None);
    }
}
