// SPDX-License-Identifier: Apache-2.0
//! Parameter curves that are circles, ellipses, or affine replicas of a
//! line, conic or NURBS, stated exactly as NURBS curves in the plane z = 0.

use std::f64::consts::FRAC_PI_2;

use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::FiniteVector;

/// The longest sweep of one rational quadratic arc.
const ARC_SWEEP: f64 = FRAC_PI_2;

/// The fraction by which a stated sweep may exceed a whole number of
/// quarter turns and still be that number: the rounding of a turn written
/// with twelve significant digits.
const ONE_TURN_ALLOWANCE: f64 = 1.0e-9;

/// `geometry` over `range`, mapped by `place`, as a NURBS curve in the plane
/// z = 0. The curve starts and ends where `geometry` does at the ends of
/// `range` and traces the same points between them; a circle or an ellipse
/// is a chain of rational quadratic arcs, each at most a quarter turn, whose
/// parameter agrees with the angle at their joints.
pub(super) fn lifted(
    id: &str,
    geometry: &PcurveGeometry,
    range: FiniteVector<2>,
    place: &dyn Fn(Point2) -> Point2,
) -> Result<NurbsCurve, CodecError> {
    let malformed = |error: cadmpeg_ir::geometry::nurbs::NurbsError| {
        CodecError::malformed(format_args!("pcurve {id}: {error}"))
    };
    let lift = |point: Point2| {
        let point = place(point);
        Point3::new(point.u, point.v, 0.0)
    };
    let [start, end] = range.finite_components().map(FiniteReal::get);
    match geometry {
        PcurveGeometry::Nurbs { nurbs } => nurbs.lift(lift).map_err(malformed),
        PcurveGeometry::Line(line) => {
            let origin = line.origin().as_raw();
            let direction = line.direction().as_raw();
            let at = |parameter: f64| {
                Point2::new(
                    origin.u + parameter * direction.u,
                    origin.v + parameter * direction.v,
                )
            };
            NurbsCurve::from_lanes(
                1,
                vec![start, start, end, end],
                vec![lift(at(start)), lift(at(end))],
                None,
                false,
            )
            .map_err(malformed)
        }
        PcurveGeometry::Circle(circle) => {
            let radius = circle.radius().get();
            conic(
                id,
                circle.center().get(),
                scaled(circle.x_axis().get(), radius),
                scaled(circle.y_axis().get(), radius),
                [start, end],
                &lift,
            )
        }
        PcurveGeometry::Ellipse(ellipse) => conic(
            id,
            ellipse.center().get(),
            scaled(ellipse.x_axis().get(), ellipse.major_radius().get()),
            scaled(ellipse.y_axis().get(), ellipse.minor_radius().get()),
            [start, end],
            &lift,
        ),
        PcurveGeometry::Transformed(placed) => {
            let transform = *placed.transform();
            lifted(id, placed.basis(), range, &|point| {
                place(transform.apply_point(point))
            })
        }
        _ => Err(CodecError::NotImplemented(format!(
            "IGES semantic writer only encodes NURBS, line, circle, and ellipse pcurves and \
             their placements ({id})"
        ))),
    }
}

fn scaled(axis: Point2, factor: f64) -> Point2 {
    Point2::new(axis.u * factor, axis.v * factor)
}

/// The conic `center + cos t · along + sin t · across` over `[start, end]`
/// as rational quadratic arcs of equal sweep, each lifted by `lift`.
fn conic(
    id: &str,
    center: Point2,
    along: Point2,
    across: Point2,
    [start, end]: [f64; 2],
    lift: &dyn Fn(Point2) -> Point3,
) -> Result<NurbsCurve, CodecError> {
    let sweep = end - start;
    let arcs = (1_u8..=4)
        .map(f64::from)
        .find(|arcs| sweep > 0.0 && sweep <= ARC_SWEEP * arcs * (1.0 + ONE_TURN_ALLOWANCE))
        .ok_or_else(|| {
            CodecError::NotImplemented(format!(
                "IGES pcurve {id} range [{start}, {end}] is not a turn or less"
            ))
        })?;
    let step = sweep / arcs;
    let at = |angle: f64, distance: f64| {
        let (sine, cosine) = angle.sin_cos();
        lift(Point2::new(
            center.u + distance * (cosine * along.u + sine * across.u),
            center.v + distance * (cosine * along.v + sine * across.v),
        ))
    };
    let shoulder = (step / 2.0).cos();
    let mut points = vec![at(start, 1.0)];
    let mut weights = vec![1.0];
    let mut knots = vec![start; 3];
    let mut from = start;
    let mut remaining = arcs;
    while remaining > 0.0 {
        remaining -= 1.0;
        let to = if remaining > 0.0 { from + step } else { end };
        points.push(at(from + (to - from) / 2.0, 1.0 / shoulder));
        weights.push(shoulder);
        points.push(at(to, 1.0));
        weights.push(1.0);
        knots.extend(if remaining > 0.0 {
            vec![to; 2]
        } else {
            vec![end; 3]
        });
        from = to;
    }
    NurbsCurve::from_lanes(2, knots, points, Some(weights), false)
        .map_err(|error| CodecError::malformed(format_args!("pcurve {id}: {error}")))
}

#[cfg(test)]
mod tests;
