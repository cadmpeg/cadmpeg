// SPDX-License-Identifier: Apache-2.0
//! Solved caches of subset curves on the subset's local parameter.

use crate::math::portable::Portable;
use std::f64::consts::PI;

use super::SubsetCurveConstruction;
use crate::geometry::analytic::{
    CircleCurve, EllipseCurve, HyperbolaCurve, LineCurve, ParabolaCurve,
};
use crate::geometry::{PlacedCurve, SolvedCurveGeometry};
use crate::math::{Point3, Vector3};
use crate::scalar::FiniteReal;
use crate::scalar::OrthonormalFrame3;

impl SubsetCurveConstruction {
    /// The source geometry reparameterized onto this subset's local
    /// parameter: the point at `s` is the source point at `start + s` with
    /// a true sense and at `end - s` with a false sense. `None` when no
    /// carrier of the source's kind has that parameterization.
    #[must_use]
    pub fn local_cache(&self, source: &SolvedCurveGeometry) -> Option<SolvedCurveGeometry> {
        let [start, end] = self.parameter_range.endpoints();
        local_geometry(source, start, end, self.sense)
    }
}

fn local_geometry(
    source: &SolvedCurveGeometry,
    start: f64,
    end: f64,
    sense: bool,
) -> Option<SolvedCurveGeometry> {
    let origin = if sense { start } else { end };
    match source {
        SolvedCurveGeometry::Line(line) => {
            let direction = *line.direction().as_raw();
            let point = line.origin().get();
            let origin_point = Point3::new(
                point.x + origin * direction.x,
                point.y + origin * direction.y,
                point.z + origin * direction.z,
            );
            let direction = if sense {
                line.direction()
            } else {
                line.direction().negated()
            };
            LineCurve::try_new(origin_point, *direction.as_raw())
                .ok()
                .map(SolvedCurveGeometry::Line)
        }
        SolvedCurveGeometry::Circle(circle) => {
            let frame = rotated_frame(circle.frame(), origin, sense)?;
            Some(SolvedCurveGeometry::Circle(CircleCurve::new(
                circle.center(),
                frame,
                circle.radius(),
            )))
        }
        SolvedCurveGeometry::Ellipse(ellipse) => {
            let half_turns = (origin / PI).round();
            if half_turns * PI == origin {
                let frame = rotated_frame(ellipse.frame(), origin, sense)?;
                return EllipseCurve::try_from_parts(
                    ellipse.center(),
                    frame,
                    ellipse.major_radius(),
                    ellipse.minor_radius(),
                )
                .ok()
                .map(SolvedCurveGeometry::Ellipse);
            }
            phased_ellipse(ellipse, origin, sense)
        }
        SolvedCurveGeometry::Parabola(parabola) => phased_parabola(parabola, origin, sense),
        SolvedCurveGeometry::Hyperbola(hyperbola) => phased_hyperbola(hyperbola, origin, sense),
        SolvedCurveGeometry::Nurbs(nurbs) => {
            let mut nurbs = nurbs.clone();
            if sense {
                nurbs
                    .edit_knots(|knots| knots.iter_mut().for_each(|knot| *knot -= start))
                    .ok()?;
            } else {
                nurbs.reverse_parameterization_in_range(FiniteReal::ZERO, FiniteReal::new(end)?)?;
            }
            Some(SolvedCurveGeometry::Nurbs(nurbs))
        }
        SolvedCurveGeometry::Transformed(placed) => {
            let basis = local_geometry(placed.basis(), start, end, sense)?;
            PlacedCurve::try_new(Box::new(basis), *placed.transform())
                .ok()
                .map(SolvedCurveGeometry::Transformed)
        }
        _ => None,
    }
}

fn phased_ellipse(ellipse: &EllipseCurve, angle: f64, sense: bool) -> Option<SolvedCurveGeometry> {
    let (major, minor) = (ellipse.major_radius().get(), ellipse.minor_radius().get());
    let (sin, cos) = angle.portable_sin_cos();
    let turn = if sense { 1.0 } else { -1.0 };
    placed_conic(
        SolvedCurveGeometry::Circle(unit_conic(|o, z, x| CircleCurve::try_new(o, z, x, 1.0))?),
        ellipse.frame(),
        [
            [major * cos, minor * sin],
            [-turn * major * sin, turn * minor * cos],
        ],
        ellipse.center().get(),
    )
}

fn phased_parabola(
    parabola: &ParabolaCurve,
    origin: f64,
    sense: bool,
) -> Option<SolvedCurveGeometry> {
    let frame = parabola.frame();
    if origin == 0.0 {
        return Some(SolvedCurveGeometry::Parabola(ParabolaCurve::new(
            parabola.vertex(),
            rotated_frame(frame, 0.0, sense)?,
            parabola.focal_distance(),
        )));
    }
    let focal = parabola.focal_distance().get();
    let turn = if sense { 1.0 } else { -1.0 };
    let along = focal * origin;
    let moved = combine(frame, [along * origin, 2.0 * along]);
    placed_conic(
        SolvedCurveGeometry::Parabola(unit_conic(|o, z, x| ParabolaCurve::try_new(o, z, x, 1.0))?),
        frame,
        [[focal, 0.0], [turn * along, turn * focal]],
        parabola.vertex().get().translated(moved, 1.0),
    )
}

fn phased_hyperbola(
    hyperbola: &HyperbolaCurve,
    origin: f64,
    sense: bool,
) -> Option<SolvedCurveGeometry> {
    let frame = hyperbola.frame();
    if origin == 0.0 {
        return Some(SolvedCurveGeometry::Hyperbola(HyperbolaCurve::new(
            hyperbola.center(),
            rotated_frame(frame, 0.0, sense)?,
            hyperbola.major_radius(),
            hyperbola.minor_radius(),
        )));
    }
    let (major, minor) = (
        hyperbola.major_radius().get(),
        hyperbola.minor_radius().get(),
    );
    let (sinh, cosh) = (origin.portable_sinh(), origin.portable_cosh());
    let turn = if sense { 1.0 } else { -1.0 };
    let unit = unit_conic(|o, z, x| HyperbolaCurve::try_new(o, z, x, 1.0, 1.0))?;
    placed_conic(
        SolvedCurveGeometry::Hyperbola(unit),
        frame,
        [
            [major * cosh, minor * sinh],
            [turn * major * sinh, turn * minor * cosh],
        ],
        hyperbola.center().get(),
    )
}

/// The vector with the components `[a, b]` along the reference direction and
/// the binormal of `frame`.
fn combine(frame: &OrthonormalFrame3, [a, b]: [f64; 2]) -> Vector3 {
    let (x, y) = (*frame.reference().as_raw(), *frame.binormal().as_raw());
    Vector3::new(a * x.x + b * y.x, a * x.y + b * y.y, a * x.z + b * y.z)
}

fn unit_conic<T>(
    build: impl FnOnce(Point3, Vector3, Vector3) -> Result<T, &'static str>,
) -> Option<T> {
    build(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .ok()
}

/// The unit conic `unit` with its axes placed on the vectors `axes`, each in
/// the plane of `frame`, and its origin on `origin`.
fn placed_conic(
    unit: SolvedCurveGeometry,
    frame: &OrthonormalFrame3,
    axes: [[f64; 2]; 2],
    origin: Point3,
) -> Option<SolvedCurveGeometry> {
    let [first, second] = axes.map(|axis| combine(frame, axis));
    let axis = *frame.axis().as_raw();
    let transform = crate::transform::Transform::affine([
        [first.x, second.x, axis.x, origin.x],
        [first.y, second.y, axis.y, origin.y],
        [first.z, second.z, axis.z, origin.z],
    ])?;
    PlacedCurve::try_new(Box::new(unit), transform)
        .ok()
        .map(SolvedCurveGeometry::Transformed)
}

fn rotated_frame(frame: &OrthonormalFrame3, angle: f64, sense: bool) -> Option<OrthonormalFrame3> {
    let (sin, cos) = angle.portable_sin_cos();
    let reference = combine(frame, [cos, sin]);
    let axis = if sense {
        *frame.axis()
    } else {
        frame.axis().negated()
    };
    OrthonormalFrame3::new(*axis.as_raw(), reference)
}

#[cfg(test)]
mod tests;
