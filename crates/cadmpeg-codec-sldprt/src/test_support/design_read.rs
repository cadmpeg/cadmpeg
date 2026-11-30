// SPDX-License-Identifier: Apache-2.0
//! What a decode read of a design, taken back from the arenas it filled.

use cadmpeg_ir::design::ids::SpatialSketchConstraintId;
use cadmpeg_ir::document::{CadIr, Model};
use cadmpeg_ir::sketches as arena;

use crate::design_read::relations::{
    SketchConstraint, SketchConstraintDefinitionInput as Kind, SketchCoordinateAxis, SketchLocus,
    SketchNativeOperand, SketchSameCoordinate,
};
use crate::design_read::sketches::{
    EllipseRadii, Sketch, SketchEntity, SketchEntityUse, SketchGeometry,
    SketchGeometryDefinition as Geometry, SketchGeometryKind, SketchPlacement,
};
use crate::design_read::spatial_sketches::{
    SpatialSketch, SpatialSketchConstraint, SpatialSketchConstraintDefinitionInput as SpatialKind,
    SpatialSketchEntity, SpatialSketchGeometryDefinition as SpatialGeometry,
};
use crate::design_read::DesignRead;

/// What the decode read of the design that `ir` states.
pub(crate) fn read_of(ir: &CadIr) -> DesignRead {
    read(&ir.model)
}

/// What the decode read that filled `model`.
pub(crate) fn read(model: &Model) -> DesignRead {
    DesignRead {
        sketches: model.sketches.iter().map(sketch).collect(),
        sketch_entities: model.sketch_entities.iter().map(entity).collect(),
        sketch_constraints: model.sketch_constraints.iter().map(constraint).collect(),
        spatial_sketches: model
            .spatial_sketches
            .iter()
            .map(|filled| SpatialSketch {
                id: filled.id.clone(),
                name: filled.name.clone(),
                configuration: filled.configuration.clone(),
                native_ref: filled.native_ref.clone(),
            })
            .collect(),
        spatial_sketch_entities: model
            .spatial_sketch_entities
            .iter()
            .map(spatial_entity)
            .collect(),
        spatial_sketch_constraints: model
            .spatial_sketch_constraints
            .iter()
            .map(spatial_constraint)
            .collect(),
        ..crate::arenas::parameters::values_read(model)
    }
}

pub(crate) fn sketch(filled: &arena::Sketch) -> Sketch {
    let profiles = filled
        .profiles
        .iter()
        .map(|chain| {
            chain
                .iter()
                .map(|usage| SketchEntityUse {
                    entity: usage.entity.clone(),
                    reversed: usage.reversed,
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    Sketch {
        id: filled.id.clone(),
        name: filled.name.clone(),
        configuration: filled.configuration.clone(),
        placement: match filled.placement.resolved() {
            Some((origin, normal, u_axis)) => {
                SketchPlacement::try_resolved(origin.get(), normal.get(), u_axis.get()).unwrap()
            }
            None => SketchPlacement::Unresolved {},
        },
        profiles: profiles.try_into().unwrap(),
        native_ref: filled.native_ref.clone(),
    }
}

pub(crate) fn entity(filled: &arena::SketchEntity) -> SketchEntity {
    let read = SketchEntity::new(
        filled.id().clone(),
        filled.sketch.clone(),
        geometry(&filled.geometry),
    )
    .with_projection_instance(filled.projection_instance().map(str::to_owned))
    .with_native_ref(filled.native_ref.clone())
    .with_geometry_ref(filled.geometry_ref.clone())
    .with_endpoint_refs(filled.endpoint_refs.clone())
    .with_center_ref(filled.center_ref.clone());
    if filled.construction_read() {
        read.with_read_construction(filled.construction)
    } else {
        read.with_construction(filled.construction)
    }
}

fn geometry(filled: &arena::SketchGeometry) -> SketchGeometry {
    use arena::SketchGeometryDefinition as Filled;
    SketchGeometry::from_parts(match filled.definition() {
        Filled::Point { position } => Geometry::Point {
            position: *position,
        },
        Filled::Line { start, end } => Geometry::Line {
            start: *start,
            end: *end,
        },
        Filled::Circle { center, radius } => Geometry::Circle {
            center: *center,
            radius: *radius,
        },
        Filled::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => Geometry::Arc {
            center: *center,
            radius: *radius,
            start_angle: *start_angle,
            end_angle: *end_angle,
        },
        Filled::Ellipse {
            center,
            major_angle,
            radii,
            bounds,
        } => Geometry::Ellipse {
            center: *center,
            major_angle: *major_angle,
            radii: EllipseRadii {
                major_radius: radii.major(),
                minor_radius: radii.minor(),
            },
            bounds: *bounds,
        },
        Filled::Nurbs { curve } => Geometry::Nurbs {
            curve: curve.clone(),
        },
        Filled::Native { native_kind } => Geometry::Native {
            native_kind: native_kind.clone(),
        },
        other => panic!("the decode fills no {other:?}"),
    })
    .unwrap()
}

/// `kind` with the numbers unchecked.
pub(crate) fn raw(kind: &SketchGeometryKind) -> Geometry {
    match kind {
        Geometry::Point { position } => Geometry::Point {
            position: position.get(),
        },
        Geometry::Line { start, end } => Geometry::Line {
            start: start.get(),
            end: end.get(),
        },
        Geometry::Circle { center, radius } => Geometry::Circle {
            center: center.get(),
            radius: (*radius).into(),
        },
        other => panic!("no raw form of {other:?}"),
    }
}

fn locus(filled: &arena::SketchLocus) -> SketchLocus {
    match filled {
        arena::SketchLocus::Entity(id) => SketchLocus::Entity(id.clone()),
        arena::SketchLocus::Start(id) => SketchLocus::Start(id.clone()),
        arena::SketchLocus::End(id) => SketchLocus::End(id.clone()),
        arena::SketchLocus::Center(id) => SketchLocus::Center(id.clone()),
    }
}

fn operands(filled: &[arena::SketchNativeOperand]) -> Vec<SketchNativeOperand> {
    filled
        .iter()
        .map(|operand| SketchNativeOperand {
            native_kind: operand.native_kind.clone(),
            object_index: operand.object_index,
            native_ref: operand.native_ref.clone(),
        })
        .collect()
}

pub(crate) fn constraint(filled: &arena::SketchConstraint) -> SketchConstraint {
    SketchConstraint {
        id: filled.id.clone(),
        sketch: filled.sketch.clone(),
        definition: definition(filled.definition.kind()).try_into().unwrap(),
        driving: filled.driving,
        native_ref: filled.native_ref.clone(),
    }
}

fn definition(filled: &arena::SketchConstraintDefinitionInput) -> Kind {
    use arena::SketchConstraintDefinitionInput as Filled;
    macro_rules! pair {
        ($kind:ident, $first:expr, $second:expr) => {
            Kind::$kind {
                first: $first.clone(),
                second: $second.clone(),
            }
        };
    }
    match filled {
        Filled::CoincidentLoci { loci } => Kind::CoincidentLoci {
            loci: loci.iter().map(locus).collect(),
        },
        Filled::SameCoordinate { relation } => Kind::SameCoordinate {
            relation: SketchSameCoordinate::try_new(
                locus(relation.first()),
                locus(relation.second()),
                match relation.axis() {
                    arena::SketchCoordinateAxis::U => SketchCoordinateAxis::U,
                    arena::SketchCoordinateAxis::V => SketchCoordinateAxis::V,
                },
            )
            .unwrap(),
        },
        Filled::PointOnObject { point, entity } => Kind::PointOnObject {
            point: locus(point),
            entity: entity.clone(),
        },
        Filled::Midpoint { point, entity } => Kind::Midpoint {
            point: locus(point),
            entity: entity.clone(),
        },
        Filled::AtIntersection {
            point,
            first,
            second,
        } => Kind::AtIntersection {
            point: locus(point),
            first: first.clone(),
            second: second.clone(),
        },
        Filled::Concentric { first, second } => pair!(Concentric, first, second),
        Filled::Coradial { first, second } => pair!(Coradial, first, second),
        Filled::Collinear { first, second } => pair!(Collinear, first, second),
        Filled::Parallel { first, second } => pair!(Parallel, first, second),
        Filled::Perpendicular { first, second } => pair!(Perpendicular, first, second),
        Filled::Tangent { first, second } => pair!(Tangent, first, second),
        Filled::Equal { first, second } => pair!(Equal, first, second),
        Filled::Symmetric {
            first,
            second,
            axis,
        } => Kind::Symmetric {
            first: locus(first),
            second: locus(second),
            axis: axis.clone(),
        },
        Filled::Horizontal { entity } => Kind::Horizontal {
            entity: entity.clone(),
        },
        Filled::Vertical { entity } => Kind::Vertical {
            entity: entity.clone(),
        },
        Filled::Fixed { entity } => Kind::Fixed {
            entity: entity.clone(),
        },
        Filled::ArcAngle { entity, angle } => Kind::ArcAngle {
            entity: entity.clone(),
            angle: *angle,
        },
        Filled::EllipseAngle { entity, angle } => Kind::EllipseAngle {
            entity: entity.clone(),
            angle: *angle,
        },
        Filled::Distance {
            entities,
            parameter,
        } => Kind::Distance {
            entities: entities.clone(),
            parameter: parameter.clone(),
        },
        Filled::DistanceLoci {
            first,
            second,
            parameter,
        } => Kind::DistanceLoci {
            first: locus(first),
            second: locus(second),
            parameter: parameter.clone(),
        },
        Filled::HorizontalDistance {
            first,
            second,
            parameter,
        } => Kind::HorizontalDistance {
            first: locus(first),
            second: locus(second),
            parameter: parameter.clone(),
        },
        Filled::VerticalDistance {
            first,
            second,
            parameter,
        } => Kind::VerticalDistance {
            first: locus(first),
            second: locus(second),
            parameter: parameter.clone(),
        },
        Filled::Angle {
            first,
            second,
            parameter,
        } => Kind::Angle {
            first: first.clone(),
            second: second.clone(),
            parameter: parameter.clone(),
        },
        Filled::Radius { entity, parameter } => Kind::Radius {
            entity: entity.clone(),
            parameter: parameter.clone(),
        },
        Filled::RepeatedRadius {
            entities,
            parameter,
        } => Kind::RepeatedRadius {
            entities: entities.clone(),
            parameter: parameter.clone(),
        },
        Filled::Diameter { entity, parameter } => Kind::Diameter {
            entity: entity.clone(),
            parameter: parameter.clone(),
        },
        Filled::RepeatedDiameter {
            entities,
            parameter,
        } => Kind::RepeatedDiameter {
            entities: entities.clone(),
            parameter: parameter.clone(),
        },
        Filled::Native {
            native_kind,
            native_flags,
            native_properties,
            entities,
            parameter,
            operands: filled,
            native_state: _,
        } => Kind::Native {
            native_kind: native_kind.clone(),
            native_flags: *native_flags,
            native_properties: native_properties.clone(),
            entities: entities.clone(),
            parameter: parameter.clone(),
            operands: operands(filled),
        },
        other => panic!("the decode fills no {other:?}"),
    }
}

fn spatial_entity(filled: &arena::SpatialSketchEntity) -> SpatialSketchEntity {
    use arena::SpatialSketchGeometryDefinition as Filled;
    let geometry = match filled.geometry.definition() {
        Filled::Point { position } => SpatialGeometry::Point {
            position: position.get(),
        },
        Filled::Line { start, end } => SpatialGeometry::Line {
            start: start.get(),
            end: end.get(),
        },
        other => panic!("the decode fills no {other:?}"),
    };
    SpatialSketchEntity::new(
        filled.id().clone(),
        filled.sketch.clone(),
        geometry.try_into().unwrap(),
    )
    .with_construction(filled.construction)
    .with_native_ref(filled.native_ref.clone())
    .with_geometry_ref(filled.geometry_ref.clone())
    .with_endpoint_refs(filled.endpoint_refs.clone())
}

fn spatial_constraint(filled: &arena::SpatialSketchConstraint) -> SpatialSketchConstraint {
    use arena::SpatialSketchConstraintDefinitionInput as Filled;
    let kind = match filled.definition.kind() {
        Filled::PointLineDistance {
            point,
            line,
            parameter,
        } => SpatialKind::PointLineDistance {
            point: point.clone(),
            line: line.clone(),
            parameter: parameter.clone(),
        },
        Filled::Native {
            native_kind,
            parameter,
            operands: filled,
            ..
        } => SpatialKind::Native {
            native_kind: native_kind.clone(),
            parameter: parameter.clone(),
            operands: operands(filled),
        },
        other => panic!("the decode fills no {other:?}"),
    };
    SpatialSketchConstraint {
        id: SpatialSketchConstraintId::mint(filled.id.as_str()).unwrap(),
        sketch: filled.sketch.clone(),
        definition: kind.try_into().unwrap(),
        native_ref: filled.native_ref.clone(),
    }
}
