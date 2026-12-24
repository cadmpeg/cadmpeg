// SPDX-License-Identifier: Apache-2.0
//! The evaluated geometry of a sketch against the relation or the dimension
//! that a record states.

use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::Planar;
use cadmpeg_ir::design::sketch_measure::{Residual, Shape, Straight, Tolerance};
use cadmpeg_ir::design::stated_relation::{CurvePoint, StatedRelation};
use cadmpeg_ir::math::{Point2, Vector3};

use super::transforms::sketch_entity_locus_points;
use super::SKETCH_POINT_TOLERANCE;
use crate::design_read::sketches::{SketchEntity, SketchGeometryDefinition};

/// The position of `point` of the curve `entity`, or of `entity` where it is
/// itself a point.
pub(super) fn position(entity: &SketchEntity, point: Option<CurvePoint>) -> Option<Point2> {
    sketch_entity_locus_points(entity)
        .into_iter()
        .flatten()
        .find_map(|(at, role)| (role == point).then_some(at))
}

/// `point` in the plane of its sketch.
pub(super) fn planar(point: Point2) -> Vector3 {
    Vector3::new(point.u, point.v, 0.0)
}

/// The carrier of the line from `start` to `end`, `None` where the two are one
/// point.
pub(super) fn carrier(start: Point2, end: Point2) -> Option<Straight> {
    Straight::segment(planar(start), planar(end)).filter(|line| {
        line.length
            .is_some_and(|length| length > SKETCH_POINT_TOLERANCE)
    })
}

/// The carrier of `entity`, where it is a line.
pub(super) fn line(entity: &SketchEntity) -> Option<Straight> {
    match entity.geometry.definition() {
        SketchGeometryDefinition::Line { start, end } => carrier(start.get(), end.get()),
        _ => None,
    }
}

/// The distance between two parallel lines.
pub(super) fn line_distance(first: Straight, second: Straight) -> Option<f64> {
    (first.sine(second) <= SKETCH_POINT_TOLERANCE).then(|| first.distance(second.through))
}

/// The evaluated shape of `entity`, or of its point `point`.
pub(super) fn shape(entity: &SketchEntity, point: Option<CurvePoint>) -> Option<Shape> {
    if point.is_some() {
        return position(entity, point).map(|at| Shape::Point(planar(at)));
    }
    match entity.geometry.definition() {
        SketchGeometryDefinition::Point { position } => {
            Some(Shape::point([position.u, position.v]))
        }
        SketchGeometryDefinition::Line { .. } => line(entity).map(Shape::Line),
        SketchGeometryDefinition::Circle { center, radius } => {
            Some(Shape::circle([center.u, center.v], radius.get(), None))
        }
        SketchGeometryDefinition::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => {
            let arc = Some([start_angle.get(), end_angle.get()]);
            Some(Shape::circle([center.u, center.v], radius.get(), arc))
        }
        SketchGeometryDefinition::Ellipse {
            center,
            major_angle,
            radii,
            ..
        } => {
            let (sin, cos) = major_angle.get().sin_cos();
            let radii = [radii.major().get(), radii.minor().get()];
            Some(Shape::ellipse([center.u, center.v], [cos, sin], radii))
        }
        SketchGeometryDefinition::Nurbs { .. } | SketchGeometryDefinition::Native { .. } => None,
    }
}

/// The largest coordinate or radius of the places of `relation`, at least
/// 1 mm. `entity` finds the entities.
pub(super) fn reach<'e>(
    relation: &StatedRelation<'_, Planar>,
    entity: impl Fn(&SketchEntityId) -> Option<&'e SketchEntity>,
) -> f64 {
    let shapes = relation
        .places()
        .into_iter()
        .filter_map(|(id, point)| shape(entity(id)?, point));
    shapes.map(Shape::reach).fold(1.0, f64::max)
}

/// How far the evaluated geometry is from `relation` with `value`, `None`
/// where it does not decide it. `entity` finds the entities.
pub(super) fn residual<'e>(
    relation: &StatedRelation<'_, Planar>,
    value: Option<f64>,
    entity: impl Fn(&SketchEntityId) -> Option<&'e SketchEntity>,
    tolerance: &impl Tolerance,
) -> Option<Residual> {
    relation.residual(|(id, point)| shape(entity(id)?, point), value, tolerance)
}

/// Whether the evaluated geometry contradicts `relation` with `value`: it
/// misses it, or an operand is of a class that the relation does not take. A
/// relation with an entity that `entity` does not find is not contradicted.
pub(super) fn contradicts<'e>(
    relation: &StatedRelation<'_, Planar>,
    value: Option<f64>,
    entity: impl Fn(&SketchEntityId) -> Option<&'e SketchEntity>,
    tolerance: &impl Tolerance,
) -> bool {
    if let Some(residual) = residual(relation, value, &entity, tolerance) {
        return !residual.holds();
    }
    matches!(
        relation,
        StatedRelation::Horizontal(_, None)
            | StatedRelation::Vertical(_, None)
            | StatedRelation::Parallel(_)
            | StatedRelation::Perpendicular(_)
            | StatedRelation::Tangent(_)
            | StatedRelation::Equal(_)
            | StatedRelation::Collinear(_)
            | StatedRelation::Concentric(_)
            | StatedRelation::Coradial(_)
            | StatedRelation::Radial { .. }
    ) && relation.places().iter().all(|(id, _)| entity(id).is_some())
}

#[cfg(test)]
mod tests;
