// SPDX-License-Identifier: Apache-2.0
//! The parameter interval of an edge whose source states none.

use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::numeric::planar::ellipse;
use cadmpeg_ir::scalar::OrthonormalFrame3;

/// The angle of `point` on the conic of `frame` and radii `major`, `minor`,
/// when the point lies on the conic within `tolerance`.
fn conic_angle(
    center: Point3,
    frame: &OrthonormalFrame3,
    major: f64,
    minor: f64,
    point: Point3,
    tolerance: f64,
) -> Option<f64> {
    let offset = point.vector_from(center);
    let reference = *frame.reference().as_raw();
    let second = *frame.binormal().as_raw();
    let axial = offset.dot(*frame.axis().as_raw());
    let angle = (offset.dot(second) / minor).atan2(offset.dot(reference) / major);
    let [[x, y], _] = ellipse::offsets([major, minor], angle);
    let on_conic = center.translated(reference, x).translated(second, y);
    (axial.abs() <= tolerance && on_conic.distance(point) <= tolerance).then_some(angle)
}

/// The parameter interval of an edge that runs from `start` to `end` in the
/// parameter direction of its carrier, when both ends lie on the carrier
/// within `tolerance`. Equal ends on a closed conic give one full turn.
pub(super) fn interval_from_ends(
    geometry: &SolvedCurveGeometry,
    start: Point3,
    end: Point3,
    tolerance: f64,
) -> Option<[f64; 2]> {
    let conic = |center: Point3, frame: &OrthonormalFrame3, major: f64, minor: f64| {
        let first = conic_angle(center, frame, major, minor, start, tolerance)?;
        let mut last = conic_angle(center, frame, major, minor, end, tolerance)?;
        if start.distance(end) <= tolerance {
            last = first + std::f64::consts::TAU;
        }
        while last <= first {
            last += std::f64::consts::TAU;
        }
        Some([first, last])
    };
    match geometry {
        SolvedCurveGeometry::Line(line) => {
            let origin = line.origin().get();
            let direction = Vector3::from(line.direction());
            let parameter = |point: Point3| {
                let t = point.vector_from(origin).dot(direction);
                (origin.translated(direction, t).distance(point) <= tolerance).then_some(t)
            };
            let [first, last] = [parameter(start)?, parameter(end)?];
            (last - first > tolerance).then_some([first, last])
        }
        SolvedCurveGeometry::Circle(circle) => {
            let radius = circle.radius().get();
            conic(circle.center().get(), circle.frame(), radius, radius)
        }
        SolvedCurveGeometry::Ellipse(ellipse) => conic(
            ellipse.center().get(),
            ellipse.frame(),
            ellipse.major_radius().get(),
            ellipse.minor_radius().get(),
        ),
        SolvedCurveGeometry::Nurbs(curve) if !curve.periodic() => {
            let knots = curve.knots().as_slice();
            let points = curve.control_points();
            let (first, last) = (knots.first()?, knots.last()?);
            let clamped_at = |point: Option<&cadmpeg_ir::scalar::FinitePoint3>, end: Point3| {
                point.is_some_and(|p| p.get().distance(end) <= tolerance)
            };
            (first < last && clamped_at(points.first(), start) && clamped_at(points.last(), end))
                .then_some([*first, *last])
        }
        _ => None,
    }
}
