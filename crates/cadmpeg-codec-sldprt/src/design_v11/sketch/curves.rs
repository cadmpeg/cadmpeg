// SPDX-License-Identifier: Apache-2.0
//! The curve a sketch entity states, its ends, and the frame of a sketch.

use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::units::UnitVector2;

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
    FrameValue::from_normal_and_u_axis(origin, normal, u_axis)
}

/// The ends of the curve of `geometry`, where it has two.
pub(super) fn ends(geometry: &SketchGeometry) -> Option<[[f64; 2]; 2]> {
    let ends = planar_curve(geometry)?.ends()?;
    Some(ends.map(|end| [end.u, end.v]))
}
