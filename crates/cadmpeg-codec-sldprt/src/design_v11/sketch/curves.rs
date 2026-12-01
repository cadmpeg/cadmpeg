// SPDX-License-Identifier: Apache-2.0
//! The curve a sketch entity states, its frame, and the points of a curve.

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::units::{FinitePoint2, UnitVector2, UnitVector3};

use super::points::Place;
use crate::design_read::sketches::{
    SketchGeometry, SketchGeometryDefinition as Geometry, SketchPlacement,
};

/// The curve of `geometry`, where the record's geometry is read.
pub(super) fn planar_curve(geometry: &SketchGeometry) -> Option<PlanarCurve> {
    Some(match geometry.definition() {
        Geometry::Point { position } => PlanarCurve::Point(*position),
        Geometry::Line { start, end } => PlanarCurve::Line {
            start: *start,
            end: *end,
        },
        Geometry::Circle { center, radius } => PlanarCurve::Circle {
            center: *center,
            radius: *radius,
        },
        Geometry::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => PlanarCurve::Arc {
            center: *center,
            radius: *radius,
            start: *start_angle,
            end: *end_angle,
        },
        Geometry::Ellipse {
            center,
            major_angle,
            radii,
            bounds,
        } => {
            let (sin, cos) = major_angle.get().portable_sin_cos();
            PlanarCurve::Ellipse {
                center: *center,
                major: UnitVector2::new([cos, sin])?,
                radii: [radii.major(), radii.minor()],
                range: *bounds,
            }
        }
        Geometry::Nurbs { curve } => PlanarCurve::Nurbs(curve.clone()),
        Geometry::Native { .. } => return None,
    })
}

/// The frame of `placement`, right-handed and of unit axes.
pub(super) fn frame(placement: SketchPlacement) -> Option<FrameValue> {
    let (origin, normal, u_axis) = placement.resolved()?;
    let z_axis = UnitVector3::normalized_nonzero(normal)?;
    let x_axis = UnitVector3::normalized_nonzero(u_axis)?;
    Some(FrameValue {
        origin,
        x_axis,
        y_axis: UnitVector3::normalized(z_axis.as_raw().cross(*x_axis.as_raw()))?,
        z_axis,
    })
}

/// The position of the point `place` of the curve `geometry`, where the
/// curve has that point.
pub(super) fn position(
    ctx: &DecodeContext<'_>,
    geometry: &SketchGeometry,
    place: Place,
) -> Result<Option<FinitePoint2>, ResourceLimit> {
    let curve = match (geometry.definition(), place) {
        (Geometry::Nurbs { curve }, Place::Start | Place::End) => curve,
        (
            Geometry::Circle { center, .. }
            | Geometry::Arc { center, .. }
            | Geometry::Ellipse { center, .. },
            Place::Center,
        ) => return Ok(Some(*center)),
        (_, Place::Center) => return Ok(None),
        (_, Place::Start) => return Ok(conic_ends(geometry).and_then(|[start, _]| finite(start))),
        (_, Place::End) => return Ok(conic_ends(geometry).and_then(|[_, end]| finite(end))),
    };
    let poles = curve.pole_rows();
    let knots = curve.knots().as_slice();
    let domain =
        cadmpeg_ir::eval::nurbs_pcurve_parameter_domain(curve.degree(), knots, poles.count());
    let Some([start, end]) =
        domain.map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
    else {
        return Ok(None);
    };
    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::nurbs_pcurve_uv(
        ctx,
        curve.degree(),
        knots,
        &poles.raw_points(),
        poles.weights().as_deref(),
        if place == Place::Start { start } else { end },
    ))
}

fn finite([u, v]: [f64; 2]) -> Option<FinitePoint2> {
    FinitePoint2::new(Point2 { u, v })
}

/// The ends of a line or of a bounded conic.
fn conic_ends(geometry: &SketchGeometry) -> Option<[[f64; 2]; 2]> {
    match geometry.definition() {
        Geometry::Line { start, end } => Some([[start.u, start.v], [end.u, end.v]]),
        Geometry::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => Some([start_angle, end_angle].map(|angle| {
            let (sin, cos) = angle.get().portable_sin_cos();
            [center.u + radius.get() * cos, center.v + radius.get() * sin]
        })),
        Geometry::Ellipse {
            center,
            major_angle,
            radii,
            bounds: Some(bounds),
        } => {
            let (major_sin, major_cos) = major_angle.get().portable_sin_cos();
            Some(bounds.map(|angle| {
                let (sin, cos) = angle.get().portable_sin_cos();
                let along = radii.major().get() * cos;
                let across = radii.minor().get() * sin;
                [
                    center.u + along * major_cos - across * major_sin,
                    center.v + along * major_sin + across * major_cos,
                ]
            }))
        }
        _ => None,
    }
}

/// The ends of a line, of a bounded conic, or of a NURBS curve that its end
/// poles interpolate.
pub(super) fn ends(geometry: &SketchGeometry) -> Option<[[f64; 2]; 2]> {
    match geometry.definition() {
        Geometry::Nurbs { curve } => clamped_ends(curve),
        _ => conic_ends(geometry),
    }
}

fn clamped_ends(curve: &PcurveNurbs) -> Option<[[f64; 2]; 2]> {
    let knots = curve.knots().as_slice();
    let degree = usize::try_from(curve.degree()).ok()?;
    let last = knots.len().checked_sub(degree.checked_add(1)?)?;
    if curve.periodic() || knots.first() != knots.get(degree) || knots.last() != knots.get(last) {
        return None;
    }
    let [start, end] = match curve.pole_rows() {
        PcurveNurbsPoles::Polynomial { points } => [points.first()?, points.last()?],
        PcurveNurbsPoles::Rational { points } => [&points.first()?.point, &points.last()?.point],
    };
    Some([[start.u, start.v], [end.u, end.v]])
}
