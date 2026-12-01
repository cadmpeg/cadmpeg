// SPDX-License-Identifier: Apache-2.0
//! The curves, relations and dimensions that a design sketch states of a
//! decoded sketch record of its identity, as the comparison of the two reads
//! them.

use crate::design::dimension::Dimension;
use crate::design::ops::sketch::{
    AngleOperands, DistanceAxis, Operand, Planar, PlanarCurve, RadialMeasure, SketchRelation,
};
use crate::design::units::Quantity;
use crate::features::ParameterId;
use crate::math::portable::Portable;
use crate::sketches::{
    SketchConstraintDefinitionInput as Kind, SketchCoordinateAxis, SketchEntityId, SketchGeometry,
    SketchGeometryDefinition, SketchLocus,
};
use crate::units::UnitVector2;

/// The planar curve of a decoded sketch geometry, where the geometry is a
/// point, a line, a circle, an arc, an ellipse, a hyperbola, a parabola, or
/// a NURBS curve whose directions have a length.
pub(super) fn planar_curve(geometry: &SketchGeometry) -> Option<PlanarCurve> {
    Some(match geometry.definition() {
        SketchGeometryDefinition::Point { position } => PlanarCurve::Point(*position),
        SketchGeometryDefinition::Line { start, end } => PlanarCurve::Line {
            start: *start,
            end: *end,
        },
        SketchGeometryDefinition::ReferenceLine { origin, direction } => {
            let [u, v] = [direction.get().u, direction.get().v];
            let length = u.portable_hypot(v);
            PlanarCurve::InfiniteLine {
                through: *origin,
                direction: UnitVector2::new([u / length, v / length])?,
            }
        }
        SketchGeometryDefinition::Circle { center, radius } => PlanarCurve::Circle {
            center: *center,
            radius: *radius,
        },
        SketchGeometryDefinition::Arc {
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
        SketchGeometryDefinition::Ellipse {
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
        SketchGeometryDefinition::Hyperbola {
            center,
            major_angle,
            major_radius,
            minor_radius,
            bounds,
        } => {
            let (sin, cos) = major_angle.get().portable_sin_cos();
            PlanarCurve::Hyperbola {
                center: *center,
                major: UnitVector2::new([cos, sin])?,
                radii: [*major_radius, *minor_radius],
                range: *bounds,
            }
        }
        SketchGeometryDefinition::Parabola {
            vertex,
            axis_angle,
            focal_length,
            bounds,
        } => {
            let (sin, cos) = axis_angle.get().portable_sin_cos();
            PlanarCurve::Parabola {
                vertex: *vertex,
                axis: UnitVector2::new([cos, sin])?,
                focal: *focal_length,
                range: *bounds,
            }
        }
        SketchGeometryDefinition::Nurbs { curve } => PlanarCurve::Nurbs(curve.clone()),
        SketchGeometryDefinition::Text { .. }
        | SketchGeometryDefinition::ExternalReference { .. }
        | SketchGeometryDefinition::Native { .. } => return None,
    })
}

/// The points a decoded sketch names by a locus.
pub(super) trait Loci {
    /// The operand of the point that `locus` names, where the sketch states
    /// that point as an entity.
    fn operand(&self, locus: &SketchLocus) -> Option<Operand<Planar>>;

    /// The position of the point that `locus` names.
    fn position(&self, locus: &SketchLocus) -> Option<[f64; 2]>;

    /// The operand of the entity `id`.
    fn entity(&self, id: &SketchEntityId) -> Operand<Planar> {
        Operand::Entity(id.clone())
    }
}

/// The geometric relation that `kind` states, where its operands are
/// entities or points that `loci` states.
pub(super) fn geometric(kind: &Kind, loci: &impl Loci) -> Option<SketchRelation<Planar>> {
    let entity = |id: &SketchEntityId| loci.entity(id);
    Some(match kind {
        Kind::Coincident { entities } if entities.len() == 2 => SketchRelation::Coincident {
            a: entity(&entities[0]),
            b: entity(&entities[1]),
        },
        Kind::CoincidentLoci { loci: pair } if pair.len() == 2 => SketchRelation::Coincident {
            a: loci.operand(&pair[0])?,
            b: loci.operand(&pair[1])?,
        },
        Kind::PointOnObject { point, entity: id } => SketchRelation::Coincident {
            a: loci.operand(point)?,
            b: entity(id),
        },
        Kind::Midpoint { point, entity: id } => match loci.operand(point)? {
            Operand::Entity(point) => SketchRelation::Midpoint {
                point,
                of: entity(id),
            },
            _ => return None,
        },
        Kind::Concentric { first, second } => SketchRelation::Concentric {
            a: entity(first),
            b: entity(second),
        },
        Kind::Collinear { first, second } => SketchRelation::Collinear {
            a: entity(first),
            b: entity(second),
        },
        Kind::Parallel { first, second } => SketchRelation::Parallel {
            a: entity(first),
            b: entity(second),
        },
        Kind::Perpendicular { first, second } => SketchRelation::Perpendicular {
            a: entity(first),
            b: entity(second),
        },
        Kind::Tangent { first, second } => SketchRelation::Tangent {
            a: entity(first),
            b: entity(second),
            contact: None,
        },
        Kind::Curvature { first, second } => SketchRelation::Curvature {
            a: entity(first),
            b: entity(second),
            contact: None,
        },
        Kind::SameCoordinate { relation } => {
            let a = loci.operand(relation.first())?;
            let b = Some(loci.operand(relation.second())?);
            match relation.axis() {
                SketchCoordinateAxis::U => SketchRelation::Vertical { a, b },
                SketchCoordinateAxis::V => SketchRelation::Horizontal { a, b },
            }
        }
        Kind::Horizontal { entity: id } => SketchRelation::Horizontal {
            a: entity(id),
            b: None,
        },
        Kind::Vertical { entity: id } => SketchRelation::Vertical {
            a: entity(id),
            b: None,
        },
        Kind::Equal { first, second } => SketchRelation::Equal {
            members: vec![entity(first), entity(second)],
        },
        Kind::Fixed { entity: id } => SketchRelation::Fixed { of: entity(id) },
        Kind::Symmetric {
            first,
            second,
            axis,
        } => SketchRelation::Symmetric {
            a: loci.operand(first)?,
            b: loci.operand(second)?,
            about: entity(axis),
        },
        _ => return None,
    })
}

/// The parameter that the dimension `kind` binds and the quantity it
/// measures, where `kind` is a distance, a radius, a diameter, or an angle.
pub(super) fn dimension_parameter(kind: &Kind) -> Option<(&ParameterId, Quantity)> {
    Some(match kind {
        Kind::Distance { parameter, .. }
        | Kind::DistanceLoci { parameter, .. }
        | Kind::HorizontalDistance { parameter, .. }
        | Kind::VerticalDistance { parameter, .. }
        | Kind::Radius { parameter, .. }
        | Kind::Diameter { parameter, .. } => (parameter, Quantity::LENGTH),
        Kind::Angle { parameter, .. } => (parameter, Quantity::ANGLE),
        _ => return None,
    })
}

/// The dimension relation of `kind` that binds `parameter`. A horizontal or
/// vertical distance orders its points so the value is the non-negative
/// difference (§6.1).
pub(super) fn dimension(
    kind: &Kind,
    parameter: &ParameterId,
    loci: &impl Loci,
) -> Option<SketchRelation<Planar>> {
    let along = |first: &SketchLocus, second: &SketchLocus, axis: usize, along| {
        let (a, b) = (loci.position(first)?, loci.position(second)?);
        let (a_operand, b_operand) = (loci.operand(first)?, loci.operand(second)?);
        let (a_operand, b_operand) = if b[axis] >= a[axis] {
            (a_operand, b_operand)
        } else {
            (b_operand, a_operand)
        };
        Some(SketchRelation::Distance {
            a: a_operand,
            b: b_operand,
            along: Some(along),
            doubled: None,
            value: Dimension::Parameter(parameter.clone()),
        })
    };
    Some(match kind {
        Kind::DistanceLoci { first, second, .. } => SketchRelation::Distance {
            a: loci.operand(first)?,
            b: loci.operand(second)?,
            along: Some(DistanceAxis::Aligned),
            doubled: None,
            value: Dimension::Parameter(parameter.clone()),
        },
        Kind::Distance { entities, .. } if entities.len() == 2 => SketchRelation::Distance {
            a: loci.entity(&entities[0]),
            b: loci.entity(&entities[1]),
            along: Some(DistanceAxis::Aligned),
            doubled: None,
            value: Dimension::Parameter(parameter.clone()),
        },
        Kind::HorizontalDistance { first, second, .. } => {
            along(first, second, 0, DistanceAxis::Horizontal)?
        }
        Kind::VerticalDistance { first, second, .. } => {
            along(first, second, 1, DistanceAxis::Vertical)?
        }
        Kind::Radius { entity, .. } => SketchRelation::Radial {
            of: entity.clone(),
            measure: RadialMeasure::Radius,
            value: Dimension::Parameter(parameter.clone()),
        },
        Kind::Diameter { entity, .. } => SketchRelation::Radial {
            of: entity.clone(),
            measure: RadialMeasure::Diameter,
            value: Dimension::Parameter(parameter.clone()),
        },
        Kind::Angle { first, second, .. } => SketchRelation::Angle {
            between: AngleOperands::Between([loci.entity(first), loci.entity(second)]),
            sector: None,
            value: Dimension::Parameter(parameter.clone()),
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
