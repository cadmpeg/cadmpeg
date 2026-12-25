// SPDX-License-Identifier: Apache-2.0
//! The pcurve relations that the closed form of their carriers proves.
//!
//! A pcurve line along which one parameter of an analytic surface is constant,
//! and a pcurve line or circle on a plane, have a model-space image that is a
//! line or a circle. The comparison of its carrier with the edge curve covers
//! every point of the edge, which a finite set of samples does not.

use cadmpeg_ir::geometry::isoline::Isoline;
use cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis;
use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};

use super::EPS_TOPOLOGY_READ_EXACT_GEOMETRY;

/// The image of a pcurve, with the sense of the pcurve.
enum Image {
    Line {
        direction: Vector3,
    },
    Circle {
        center: Point3,
        axis: Vector3,
        radius: f64,
    },
}

/// Whether the image of `pcurve` on `surface` is `curve` within `bound` and has
/// the sense of `curve`, over an edge whose two ends are on both.
pub(super) fn is_curve(
    surface: &SurfaceGeometry,
    pcurve: &PcurveGeometry,
    curve: &CurveGeometry,
    bound: f64,
) -> bool {
    let (SurfaceGeometry::Solved(surface), CurveGeometry::Solved(curve)) = (surface, curve) else {
        return false;
    };
    match (image(surface, pcurve), curve) {
        // Two segments whose ends are within the bound are within it.
        (Some(Image::Line { direction }), SolvedCurveGeometry::Line(line)) => {
            direction.dot(*line.direction().as_raw()) > 0.0
        }
        (
            Some(Image::Circle {
                center,
                axis,
                radius,
            }),
            SolvedCurveGeometry::Circle(circle),
        ) => {
            let tilt = (axis - *circle.frame().axis().as_raw()).norm();
            let apart = center.distance(circle.center().get())
                + (radius - circle.radius().get()).abs()
                + radius * tilt;
            tilt < 1.0 && apart <= bound
        }
        _ => false,
    }
}

fn image(surface: &SolvedSurfaceGeometry, pcurve: &PcurveGeometry) -> Option<Image> {
    match (surface, pcurve) {
        (SolvedSurfaceGeometry::Plane(plane), PcurveGeometry::Line(line)) => {
            let direction = line.direction().as_raw();
            Some(Image::Line {
                direction: plane.frame().reference().as_raw().scale(direction.u)
                    + plane.frame().binormal().as_raw().scale(direction.v),
            })
        }
        (SolvedSurfaceGeometry::Plane(plane), PcurveGeometry::Circle(circle)) => {
            let [x, y] = [circle.x_axis().get(), circle.y_axis().get()];
            let turn = x.u * y.v - x.v * y.u;
            let deviation = [
                x.u.hypot(x.v) - 1.0,
                y.u.hypot(y.v) - 1.0,
                x.u.mul_add(y.u, x.v * y.v),
            ];
            deviation
                .iter()
                .all(|deviation| deviation.abs() <= EPS_TOPOLOGY_READ_EXACT_GEOMETRY)
                .then(|| Image::Circle {
                    center: plane.point(circle.center().get()),
                    axis: plane.frame().axis().as_raw().scale(turn.signum()),
                    radius: circle.radius().get(),
                })
        }
        (surface, PcurveGeometry::Line(line)) => {
            let (fixed, at, along) = constant_parameter(line)?;
            match Isoline::of(surface, fixed, at)? {
                Isoline::Line { direction, .. } => Some(Image::Line {
                    direction: direction.as_raw().scale(along.signum()),
                }),
                Isoline::Conic {
                    center,
                    frame,
                    semiaxes: [first, second],
                } => (first == second).then(|| Image::Circle {
                    center,
                    axis: frame.axis().as_raw().scale(along.signum()),
                    radius: first.abs(),
                }),
            }
        }
        _ => None,
    }
}

/// The surface parameter that is constant along `line`, its value, and the
/// speed of the other parameter.
fn constant_parameter(line: &LinePcurve) -> Option<(SurfaceParameterAxis, f64, f64)> {
    let origin: Point2 = line.origin().get();
    let direction = line.direction().as_raw();
    let is_zero =
        |part: f64, other: f64| part.abs() <= EPS_TOPOLOGY_READ_EXACT_GEOMETRY * other.abs();
    if is_zero(direction.u, direction.v) {
        Some((SurfaceParameterAxis::U, origin.u, direction.v))
    } else if is_zero(direction.v, direction.u) {
        Some((SurfaceParameterAxis::V, origin.v, direction.u))
    } else {
        None
    }
}

#[cfg(test)]
mod tests;
