// SPDX-License-Identifier: Apache-2.0
//! Whether the solved points and curves of a sketch hold a relation, in the
//! plane or in space.

use crate::design::geometry::point_on_sketch_curve;
use crate::design::sketches::{
    SketchConstraintDefinition, SketchEntity, SketchGeometry, SpatialSketchConstraintDefinition,
    SpatialSketchEntity, SpatialSketchGeometry,
};
use cadmpeg_f3d_native::records::sketch_relations::SketchConstraintKind;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::stated_relation::SketchLocus;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::numeric::planar::segment::PlanarSegment;
use cadmpeg_ir::numeric::planar::{circle_touch, line_circle_touch, same_circle};

/// Distance between equal positions, relative to one plus the largest
/// coordinate or radius.
const EPS_POSITION: f64 = 1.0e-9;
/// Sine of the angle between parallel normals.
const EPS_PARALLEL_NORMALS: f64 = 1.0e-9;

/// The angle, in radians, within which two solved lines are parallel.
const EPS_SOLVED_RELATION_PARALLEL: f64 = 1.0e-9;

/// The distance within which two positions with coordinates up to `size` are
/// equal.

fn position_tolerance(size: f64, linear_tolerance: f64) -> f64 {
    linear_tolerance.max(EPS_POSITION * (1.0 + size))
}

pub(crate) fn points_close(first: Point2, second: Point2, linear_tolerance: f64) -> bool {
    let size = [first.u, first.v, second.u, second.v]
        .into_iter()
        .fold(0.0_f64, |size, value| size.max(value.abs()));
    (first.u - second.u).hypot(first.v - second.v) <= position_tolerance(size, linear_tolerance)
}

/// The tolerance of [`points_close`] for the measures of a solved sketch.
pub(crate) struct SolvedCoordinates {
    pub(crate) linear_tolerance: f64,
}

impl cadmpeg_ir::design::sketch_measure::Tolerance for SolvedCoordinates {
    fn length(&self, size: f64) -> f64 {
        position_tolerance(size, self.linear_tolerance)
    }

    fn angle(&self, spread: f64) -> f64 {
        self.linear_tolerance
            .mul_add(spread, EPS_SOLVED_RELATION_PARALLEL)
    }
}

pub(super) fn spatial_points_close(first: Point3, second: Point3, linear_tolerance: f64) -> bool {
    let size = [first.x, first.y, first.z, second.x, second.y, second.z]
        .into_iter()
        .fold(0.0_f64, |size, value| size.max(value.abs()));
    first.vector_from(second).norm() <= position_tolerance(size, linear_tolerance)
}

/// The distance from `geometry` that the rounding of its radius and of the
/// coordinates of `point` can give a point on it.
pub(super) fn coordinate_resolution(point: Point2, geometry: &SketchGeometry) -> f64 {
    let radius = match geometry {
        SketchGeometry::Curve(
            PlanarCurve::Circle { radius, .. }
            | PlanarCurve::Arc { radius, .. }
            | PlanarCurve::Ellipse {
                radii: [radius, _], ..
            },
        ) => radius.get(),
        _ => 0.0,
    };
    position_tolerance(point.u.abs().max(point.v.abs()).max(radius), 0.0)
}

/// Bounded curves whose midpoint a relation bit can name.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MidpointCarrier {
    Line,
    LineOrArc,
}

/// The midpoint relation of a point and a curve in either order, where the
/// point lies halfway along the curve.
pub(super) fn midpoint_relation(
    entities: &[&SketchEntity],
    carrier: MidpointCarrier,
    linear_tolerance: f64,
) -> Option<SketchConstraintDefinition> {
    let [first, second] = entities else {
        return None;
    };
    let (curve, point, position) = match (&first.geometry, &second.geometry) {
        (_, SketchGeometry::Curve(PlanarCurve::Point(position))) => (*first, *second, position),
        (SketchGeometry::Curve(PlanarCurve::Point(position)), _) => (*second, *first, position),
        _ => return None,
    };
    let segment = curve.geometry.segment()?;
    if carrier == MidpointCarrier::Line && !matches!(segment, PlanarSegment::Line { .. }) {
        return None;
    }
    points_close(position.get(), segment.middle(), linear_tolerance).then(|| {
        SketchConstraintDefinition::Midpoint {
            point: SketchLocus::Entity(point.id().clone()),
            entity: curve.id().clone(),
        }
    })
}

/// Whether a line and a circle, or two circles, touch at a point of both. An
/// arc has only the points of its sweep, and a line those of its carrier. Two
/// arcs of one circle touch where they meet or overlap.
pub(super) fn tangent(first: &SketchEntity, second: &SketchEntity, linear_tolerance: f64) -> bool {
    let round = |geometry: &SketchGeometry| match geometry.curve() {
        Some(PlanarCurve::Circle { center, radius } | PlanarCurve::Arc { center, radius, .. }) => {
            let contact = linear_tolerance.max(coordinate_resolution(center.get(), geometry));
            Some((center.get(), radius.get(), contact))
        }
        _ => None,
    };
    if first.id() == second.id() {
        return false;
    }
    match (&first.geometry, &second.geometry) {
        (SketchGeometry::Curve(PlanarCurve::Line { start, end }), circle)
        | (circle, SketchGeometry::Curve(PlanarCurve::Line { start, end })) => round(circle)
            .is_some_and(|(center, radius, contact)| {
                line_circle_touch(start.get(), end.get(), center, radius, contact)
                    .is_some_and(|(_, touch)| point_on_sketch_curve(touch.get(), circle, contact))
            }),
        (first, second) => {
            let (
                Some((first_center, first_radius, first_contact)),
                Some((center, radius, contact)),
            ) = (round(first), round(second))
            else {
                return false;
            };
            let contact = contact.max(first_contact);
            if same_circle((first_center, first_radius), (center, radius), contact) {
                return [[first, second], [second, first]]
                    .into_iter()
                    .any(|[arc, other]| {
                        arc.curve().and_then(PlanarCurve::ends).is_none_or(|ends| {
                            ends.iter()
                                .any(|end| point_on_sketch_curve(end.get(), other, contact))
                        })
                    });
            }
            circle_touch(first_center, first_radius, center, radius, contact).is_some_and(|touch| {
                [first, second]
                    .iter()
                    .all(|circle| point_on_sketch_curve(touch.get(), circle, contact))
            })
        }
    }
}

/// The relation of two coincident points, or of two circles with one center
/// in parallel planes.
pub(super) fn spatial_relation(
    kind: SketchConstraintKind,
    first: &SpatialSketchEntity,
    second: &SpatialSketchEntity,
    linear_tolerance: f64,
) -> Option<SpatialSketchConstraintDefinition> {
    use SpatialSketchGeometry as Geometry;
    let close =
        |first: Point3, second: Point3| spatial_points_close(first, second, linear_tolerance);
    match (kind, &first.geometry, &second.geometry) {
        (
            SketchConstraintKind::Coincident,
            Geometry::Point { position: a },
            Geometry::Point { position: b },
        ) if close(a.get(), b.get()) => Some(SpatialSketchConstraintDefinition::Coincident {
            first: first.id().clone(),
            second: second.id().clone(),
        }),
        (
            SketchConstraintKind::Concentric,
            Geometry::Circle {
                center: first_center,
                normal: first_normal,
                ..
            }
            | Geometry::Arc {
                center: first_center,
                normal: first_normal,
                ..
            },
            Geometry::Circle {
                center: second_center,
                normal: second_normal,
                ..
            }
            | Geometry::Arc {
                center: second_center,
                normal: second_normal,
                ..
            },
        ) if close(first_center.get(), second_center.get())
            && first_normal.as_raw().cross(*second_normal.as_raw()).norm()
                <= EPS_PARALLEL_NORMALS =>
        {
            Some(SpatialSketchConstraintDefinition::Concentric {
                first: first.id().clone(),
                second: second.id().clone(),
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
