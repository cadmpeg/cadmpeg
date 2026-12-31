// SPDX-License-Identifier: Apache-2.0
//! Circles through points of a plane.
//!
//! Both forms measure the points from one of them and scale them by a power of
//! two, so that a small circle far from the origin keeps its digits.

use crate::math::portable::Portable;
use crate::math::{power_of_two_product, Point2, Point3};
use crate::scalar::power_of_two_bound;
use crate::scalar::{FinitePoint2, FinitePoint3, UnitVector3};
use std::f64::consts::TAU;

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

/// The center, the unit normal and the radius of the circle through three
/// points of space. The normal is that of the turn from `a` over `b` to `c`.
/// `None` where they are collinear or two of them are equal.
#[must_use]
pub fn through_3d(a: Point3, b: Point3, c: Point3) -> Option<(FinitePoint3, UnitVector3, f64)> {
    let [ab, ac] = [b.vector_from(a), c.vector_from(a)];
    let (along, length) = UnitVector3::normalized_with_length(ab)?;
    // `normalized` takes a chord under an epsilon as no direction.
    let (chord, _) = UnitVector3::normalized_with_length(ac)?;
    let normal = UnitVector3::normalized(along.as_raw().cross(*chord.as_raw()))?;
    let (along, across) = (*along.as_raw(), normal.as_raw().cross(*along.as_raw()));
    let (center, radius) = through(
        Point2::new(0.0, 0.0),
        Point2::new(length.get(), 0.0),
        Point2::new(ac.dot(along), ac.dot(across)),
    )?;
    let center = center.get();
    let center = a.translated(along, center.u).translated(across, center.v);
    Some((FinitePoint3::new(center)?, normal, radius))
}

/// The angle of `start` about `center`, and the signed angle below a full turn
/// that leads from `start` over `middle` to `end`, positive counterclockwise.
#[must_use]
pub fn sweep_through(center: Point2, start: Point2, middle: Point2, end: Point2) -> (f64, f64) {
    let angle = |point: Point2| (point.v - center.v).portable_atan2(point.u - center.u);
    let first = angle(start);
    (first, sweep_over(first, angle(middle), angle(end)))
}

/// The signed sweep of the arc that runs from the angle `start` over the angle
/// `middle` to the angle `end`: positive toward increasing angles, and a whole
/// turn backward where `start` and `end` are one angle.
#[must_use]
pub fn sweep_over(start: f64, middle: f64, end: f64) -> f64 {
    let turn = |angle: f64| f64::rem_euclid(angle - start, TAU);
    let counterclockwise = turn(end);
    if turn(middle) < counterclockwise {
        counterclockwise
    } else {
        counterclockwise - TAU
    }
}

/// The center, the radius, the angle of `start` and the signed sweep of the
/// arc from `start` over `middle` to `end`. `None` as for [`through`].
#[must_use]
pub fn arc(start: Point2, middle: Point2, end: Point2) -> Option<(FinitePoint2, f64, f64, f64)> {
    let (center, radius) = through(start, middle, end)?;
    let (first, sweep) = sweep_through(center.get(), start, middle, end);
    Some((center, radius, first, sweep))
}

/// The center, the unit normal, the radius and the sweep of the arc of space
/// from `start` over `middle` to `end`. The sweep runs counterclockwise about
/// the normal, which is that of the turn over the three points. `None` as for
/// [`through_3d`].
#[must_use]
pub fn arc_3d(
    start: Point3,
    middle: Point3,
    end: Point3,
) -> Option<(FinitePoint3, UnitVector3, f64, f64)> {
    let (center, normal, radius) = through_3d(start, middle, end)?;
    let first = start.vector_from(center.get());
    let last = end.vector_from(center.get());
    let across = normal.as_raw().cross(first);
    let sweep = f64::rem_euclid(last.dot(across).portable_atan2(last.dot(first)), TAU);
    Some((center, normal, radius, sweep))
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

struct Chart {
    origin: Point2,
    exponent: i32,
}

impl Chart {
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
    use super::{arc, arc_3d, fitted, through, through_3d};
    use crate::math::{Point2, Point3, Vector3};
    use crate::scalar::FinitePoint2;

    #[test]
    fn an_arc_through_three_points_runs_over_the_middle_one() {
        let unit = |angle| on_circle(Point2::new(0.0, 0.0), 1.0, angle);
        let (_, _, first, sweep) = arc(unit(0.0), unit(-2.0), unit(-4.0)).expect("an arc");
        assert!(
            first.abs() < 1.0e-12 && (sweep + 4.0).abs() < 1.0e-12,
            "{sweep}"
        );
        let (_, _, _, sweep) = arc(unit(0.0), unit(2.0), unit(4.0)).expect("an arc");
        assert!((sweep - 4.0).abs() < 1.0e-12, "{sweep}");
        let point = |point: Point2| Point3::new(point.u, point.v, 3.0);
        let (_, normal, _, sweep) =
            arc_3d(point(unit(0.0)), point(unit(-2.0)), point(unit(-4.0))).expect("an arc");
        assert!((normal.as_raw().z + 1.0).abs() < 1.0e-12);
        assert!((sweep - 4.0).abs() < 1.0e-12, "{sweep}");
    }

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

    #[test]
    fn a_circle_of_space_keeps_its_center_normal_and_radius_at_every_scale() {
        for scale in [1.0, 1.0e70, 1.0e-70] {
            let at = |u: f64, v: f64| Point3::new(3.0 * scale + u * scale, 2.0 * scale, v * scale);
            let (center, normal, radius) = through_3d(at(5.0, 0.0), at(0.0, 5.0), at(-5.0, 0.0))
                .unwrap_or_else(|| panic!("no circle at scale {scale}"));
            assert!(center.get().distance(at(0.0, 0.0)) <= 1e-12 * scale);
            assert_eq!(*normal.as_raw(), Vector3::new(0.0, -1.0, 0.0));
            assert!((radius / scale - 5.0).abs() <= 1e-12);
        }
        let on_line = |t: f64| Point3::new(t, 1.0e-15 * t * (2.0 - t), 0.0);
        assert_eq!(through_3d(on_line(0.0), on_line(1.0), on_line(2.0)), None);
        let start = Point3::new(1.0, 2.0, 3.0);
        assert_eq!(through_3d(start, start, Point3::new(2.0, 2.0, 3.0)), None);
    }
}
