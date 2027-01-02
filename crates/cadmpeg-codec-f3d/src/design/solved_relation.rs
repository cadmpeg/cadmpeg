// SPDX-License-Identifier: Apache-2.0
//! Whether the solved points and curves of a sketch hold a relation, in the
//! plane or in space.

use crate::design::dimensions::measure::length_tolerance;
use crate::design::geometry::point_on_sketch_curve;
use crate::design::sketches::{
    SketchConstraintDefinition, SketchEntity, SketchGeometry, SpatialSketchConstraintDefinition,
    SpatialSketchEntity, SpatialSketchGeometry,
};
use cadmpeg_f3d_native::records::sketch_relations::SketchConstraintKind;
use cadmpeg_ir::design::ops::sketch::{Operand, Planar, PlanarCurve, SketchRelation};
use cadmpeg_ir::design::sketch_measure::{
    direction_allowance, Residual, Shape, Straight, Tolerance,
};
use cadmpeg_ir::design::stated_relation::SketchLocus;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::numeric::planar::segment::PlanarSegment;
use cadmpeg_ir::numeric::planar::{circle_touch, line_circle_touch, same_circle};

/// Sine of the angle between parallel normals.
const EPS_PARALLEL_NORMALS: f64 = 1.0e-9;

/// Positions are one within the length tolerance of their coordinates.
struct Positions(f64);

impl Tolerance for Positions {
    fn length(&self, size: f64) -> f64 {
        length_tolerance(size, self.0)
    }

    /// A segment holds a direction while its ends keep their positions.
    fn angle(&self, spread: f64) -> f64 {
        if spread > 0.0 {
            direction_allowance(length_tolerance(2.0 / spread, self.0), spread)
        } else {
            0.0
        }
    }

    /// The shorter segment gives the allowance.
    fn angle_between(&self, first: f64, second: f64) -> f64 {
        self.angle(first.max(second))
    }

    fn swing(&self, within: f64, spread: f64) -> f64 {
        direction_allowance(within, spread)
    }
}

/// Whether the segment `line` runs along the unit vector `direction` within
/// what `linear_tolerance` allows its ends.
pub(super) fn runs_along(line: Vector3, direction: Vector3, linear_tolerance: f64) -> bool {
    let origin = Vector3::new(0.0, 0.0, 0.0);
    let axis = Straight::new(origin, direction);
    Straight::segment(origin, line).is_some_and(|line| {
        line.at_angle(axis, 0.0, &Positions(linear_tolerance))
            .holds()
    })
}

/// Whether the solved shapes have `relation` within `linear_tolerance`.
pub(super) fn solved_holds(
    relation: &SketchRelation<Planar>,
    shape: impl Fn(&Operand<Planar>) -> Option<Shape>,
    linear_tolerance: f64,
) -> bool {
    relation
        .residual(shape, None, &Positions(linear_tolerance))
        .is_some_and(Residual::holds)
}

/// Whether `first` and `second` mirror each other in `about` within
/// `linear_tolerance`.
pub(super) fn shapes_mirror(
    first: Shape,
    second: Shape,
    about: Shape,
    linear_tolerance: f64,
) -> bool {
    first
        .mirrors(second, about, &Positions(linear_tolerance))
        .is_some_and(Residual::holds)
}

/// Whether two points, or a point and the carrier of a line or a circle, meet.
pub(super) fn shapes_meet(first: Shape, second: Shape, linear_tolerance: f64) -> bool {
    first
        .meets(second, &Positions(linear_tolerance))
        .is_some_and(Residual::holds)
}

pub(crate) fn points_close(first: Point2, second: Point2, linear_tolerance: f64) -> bool {
    let place = |point: Point2| Vector3::new(point.u, point.v, 0.0);
    shapes_meet(
        Shape::Point(place(first)),
        Shape::Point(place(second)),
        linear_tolerance,
    )
}

pub(super) fn spatial_points_close(first: Point3, second: Point3, linear_tolerance: f64) -> bool {
    let place = |point: Point3| Vector3::new(point.x, point.y, point.z);
    shapes_meet(
        Shape::Point(place(first)),
        Shape::Point(place(second)),
        linear_tolerance,
    )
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
    length_tolerance(point.u.abs().max(point.v.abs()).max(radius), 0.0)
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
    let shape = |entity: &SketchEntity| entity.geometry.curve().and_then(Shape::of_planar);
    let Some(residual) = shape(first)
        .zip(shape(second))
        .and_then(|(first, second)| first.tangent(second, &Positions(linear_tolerance)))
        .filter(|residual| residual.holds())
    else {
        return false;
    };
    // The shared measure decides the touch. The contact locates its point.
    let round = |geometry: &SketchGeometry| {
        round(geometry)
            .map(|(center, radius, contact)| (center, radius, contact.max(residual.off())))
    };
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
