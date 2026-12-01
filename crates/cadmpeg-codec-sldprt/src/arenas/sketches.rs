// SPDX-License-Identifier: Apache-2.0
//! The sketches of the model.

use cadmpeg_ir::document::Model;
use cadmpeg_ir::sketches as arena;

use crate::design_read::relations::{
    SketchConstraint, SketchConstraintDefinitionInput as Kind, SketchCoordinateAxis, SketchLocus,
    SketchNativeOperand,
};
use crate::design_read::sketches::{
    Sketch, SketchEntity, SketchGeometryDefinition as Geometry, SketchGeometryKind, SketchPlacement,
};
use crate::design_read::spatial_sketches::{
    SpatialSketchConstraint, SpatialSketchConstraintDefinitionInput as SpatialKind,
    SpatialSketchEntity, SpatialSketchGeometryDefinition as SpatialGeometry,
};
use crate::design_read::DesignRead;

/// Fills the sketches of `model` from `read`.
pub(crate) fn fill(model: &mut Model, read: &DesignRead) {
    model.sketches = read.sketches.iter().filter_map(sketch).collect();
    model.sketch_entities = read.sketch_entities.iter().filter_map(entity).collect();
    model.sketch_constraints = read
        .sketch_constraints
        .iter()
        .filter_map(constraint)
        .collect();
    model.spatial_sketches = read
        .spatial_sketches
        .iter()
        .map(|read| arena::SpatialSketch {
            id: read.id.clone(),
            name: read.name.clone(),
            configuration: read.configuration.clone(),
            visible: None,
            profiles: Vec::new(),
            native_ref: read.native_ref.clone(),
        })
        .collect();
    model.spatial_sketch_entities = read
        .spatial_sketch_entities
        .iter()
        .filter_map(spatial_entity)
        .collect();
    model.spatial_sketch_constraints = read
        .spatial_sketch_constraints
        .iter()
        .filter_map(spatial_constraint)
        .collect();
}

fn sketch(read: &Sketch) -> Option<arena::Sketch> {
    let profiles = read
        .profiles
        .iter()
        .map(|chain| {
            let chain = chain.iter().map(|usage| arena::SketchEntityUse {
                entity: usage.entity.clone(),
                reversed: usage.reversed,
            });
            chain.collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    Some(arena::Sketch {
        id: read.id.clone(),
        name: read.name.clone(),
        configuration: read.configuration.clone(),
        visible: None,
        placement: match read.placement {
            SketchPlacement::Unresolved {} => arena::SketchPlacement::Unresolved {},
            SketchPlacement::Resolved { .. } => {
                let (origin, normal, u_axis) = read.resolved_placement()?;
                arena::SketchPlacement::try_resolved(origin.get(), normal.get(), u_axis.get())
                    .ok()?
            }
        },
        profiles: profiles.try_into().ok()?,
        native_ref: read.native_ref.clone(),
    })
}

fn entity(read: &SketchEntity) -> Option<arena::SketchEntity> {
    let stated = arena::SketchEntity::new(
        read.id().clone(),
        read.sketch.clone(),
        geometry(read.geometry.definition())?,
    )
    .with_projection_instance(read.projection_instance().map(str::to_owned))
    .with_native_ref(read.native_ref.clone())
    .with_geometry_ref(read.geometry_ref.clone())
    .with_endpoint_refs(read.endpoint_refs.clone())
    .with_center_ref(read.center_ref.clone());
    Some(if read.construction_read() {
        stated.with_read_construction(read.construction)
    } else {
        stated.with_construction(read.construction)
    })
}

fn geometry(read: &SketchGeometryKind) -> Option<arena::SketchGeometry> {
    use arena::SketchGeometryDefinition as Definition;
    arena::SketchGeometry::from_parts(match read {
        Geometry::Point { position } => Definition::Point {
            position: *position,
        },
        Geometry::Line { start, end } => Definition::Line {
            start: *start,
            end: *end,
        },
        Geometry::Circle { center, radius } => Definition::Circle {
            center: *center,
            radius: *radius,
        },
        Geometry::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => Definition::Arc {
            center: *center,
            radius: *radius,
            start_angle: *start_angle,
            end_angle: *end_angle,
        },
        Geometry::Ellipse {
            center,
            major_angle,
            radii,
            bounds,
        } => Definition::Ellipse {
            center: *center,
            major_angle: *major_angle,
            radii: arena::EllipseRadii {
                major_radius: radii.major(),
                minor_radius: radii.minor(),
            },
            bounds: *bounds,
        },
        Geometry::Nurbs { curve } => Definition::Nurbs {
            curve: curve.clone(),
        },
        Geometry::Native { native_kind } => Definition::Native {
            native_kind: native_kind.clone(),
        },
    })
    .ok()
}

fn locus(read: &SketchLocus) -> arena::SketchLocus {
    match read {
        SketchLocus::Entity(id) => arena::SketchLocus::Entity(id.clone()),
        SketchLocus::Start(id) => arena::SketchLocus::Start(id.clone()),
        SketchLocus::End(id) => arena::SketchLocus::End(id.clone()),
        SketchLocus::Center(id) => arena::SketchLocus::Center(id.clone()),
    }
}

fn operands(read: &[SketchNativeOperand]) -> Vec<arena::SketchNativeOperand> {
    read.iter()
        .map(|operand| arena::SketchNativeOperand {
            native_kind: operand.native_kind.clone(),
            field: None,
            object_index: operand.object_index,
            native_ref: operand.native_ref.clone(),
        })
        .collect()
}

fn constraint(read: &SketchConstraint) -> Option<arena::SketchConstraint> {
    Some(arena::SketchConstraint {
        id: read.id.clone(),
        sketch: read.sketch.clone(),
        definition: definition(read.definition.kind())?.try_into().ok()?,
        name: None,
        driving: read.driving,
        active: None,
        virtual_space: None,
        visible: None,
        orientation: None,
        label_distance: None,
        label_position: None,
        metadata: None,
        native_ref: read.native_ref.clone(),
    })
}

fn definition(read: &Kind) -> Option<arena::SketchConstraintDefinitionInput> {
    use arena::SketchConstraintDefinitionInput as Definition;
    let pair = |first: &arena::SketchEntityId, second: &arena::SketchEntityId| {
        (first.clone(), second.clone())
    };
    Some(match read {
        Kind::CoincidentLoci { loci } => Definition::CoincidentLoci {
            loci: loci.iter().map(locus).collect(),
        },
        Kind::SameCoordinate { relation } => Definition::SameCoordinate {
            relation: arena::SketchSameCoordinate::try_new(
                locus(relation.first()),
                locus(relation.second()),
                match relation.axis() {
                    SketchCoordinateAxis::U => arena::SketchCoordinateAxis::U,
                    SketchCoordinateAxis::V => arena::SketchCoordinateAxis::V,
                },
            )
            .ok()?,
        },
        Kind::PointOnObject { point, entity } => Definition::PointOnObject {
            point: locus(point),
            entity: entity.clone(),
        },
        Kind::Midpoint { point, entity } => Definition::Midpoint {
            point: locus(point),
            entity: entity.clone(),
        },
        Kind::AtIntersection {
            point,
            first,
            second,
        } => Definition::AtIntersection {
            point: locus(point),
            first: first.clone(),
            second: second.clone(),
        },
        Kind::Concentric { first, second } => {
            let (first, second) = pair(first, second);
            Definition::Concentric { first, second }
        }
        Kind::Coradial { first, second } => {
            let (first, second) = pair(first, second);
            Definition::Coradial { first, second }
        }
        Kind::Collinear { first, second } => {
            let (first, second) = pair(first, second);
            Definition::Collinear { first, second }
        }
        Kind::Symmetric {
            first,
            second,
            axis,
        } => Definition::Symmetric {
            first: locus(first),
            second: locus(second),
            axis: axis.clone(),
        },
        Kind::Horizontal { entity } => Definition::Horizontal {
            entity: entity.clone(),
        },
        Kind::Vertical { entity } => Definition::Vertical {
            entity: entity.clone(),
        },
        Kind::Parallel { first, second } => {
            let (first, second) = pair(first, second);
            Definition::Parallel { first, second }
        }
        Kind::Perpendicular { first, second } => {
            let (first, second) = pair(first, second);
            Definition::Perpendicular { first, second }
        }
        Kind::Tangent { first, second } => {
            let (first, second) = pair(first, second);
            Definition::Tangent { first, second }
        }
        Kind::Equal { first, second } => {
            let (first, second) = pair(first, second);
            Definition::Equal { first, second }
        }
        Kind::Fixed { entity } => Definition::Fixed {
            entity: entity.clone(),
        },
        Kind::ArcAngle { entity, angle } => Definition::ArcAngle {
            entity: entity.clone(),
            angle: *angle,
        },
        Kind::EllipseAngle { entity, angle } => Definition::EllipseAngle {
            entity: entity.clone(),
            angle: *angle,
        },
        Kind::Distance {
            entities,
            parameter,
        } => Definition::Distance {
            entities: entities.clone(),
            parameter: parameter.clone(),
        },
        Kind::DistanceLoci {
            first,
            second,
            parameter,
        } => Definition::DistanceLoci {
            first: locus(first),
            second: locus(second),
            parameter: parameter.clone(),
        },
        Kind::HorizontalDistance {
            first,
            second,
            parameter,
        } => Definition::HorizontalDistance {
            first: locus(first),
            second: locus(second),
            parameter: parameter.clone(),
        },
        Kind::VerticalDistance {
            first,
            second,
            parameter,
        } => Definition::VerticalDistance {
            first: locus(first),
            second: locus(second),
            parameter: parameter.clone(),
        },
        Kind::Angle {
            first,
            second,
            parameter,
        } => Definition::Angle {
            first: first.clone(),
            second: second.clone(),
            parameter: parameter.clone(),
        },
        Kind::Radius { entity, parameter } => Definition::Radius {
            entity: entity.clone(),
            parameter: parameter.clone(),
        },
        Kind::RepeatedRadius {
            entities,
            parameter,
        } => Definition::RepeatedRadius {
            entities: entities.clone(),
            parameter: parameter.clone(),
        },
        Kind::Diameter { entity, parameter } => Definition::Diameter {
            entity: entity.clone(),
            parameter: parameter.clone(),
        },
        Kind::RepeatedDiameter {
            entities,
            parameter,
        } => Definition::RepeatedDiameter {
            entities: entities.clone(),
            parameter: parameter.clone(),
        },
        Kind::Native {
            native_kind,
            native_flags,
            native_properties,
            entities,
            parameter,
            operands: read,
        } => Definition::Native {
            native_kind: native_kind.clone(),
            native_state: None,
            native_flags: *native_flags,
            native_properties: native_properties.clone(),
            entities: entities.clone(),
            parameter: parameter.clone(),
            operands: operands(read),
        },
    })
}

fn spatial_entity(read: &SpatialSketchEntity) -> Option<arena::SpatialSketchEntity> {
    let geometry = arena::SpatialSketchGeometry::try_from(match read.geometry.definition() {
        SpatialGeometry::Point { position } => arena::SpatialSketchGeometryDefinition::Point {
            position: position.get(),
        },
        SpatialGeometry::Line { start, end } => arena::SpatialSketchGeometryDefinition::Line {
            start: start.get(),
            end: end.get(),
        },
    });
    Some(
        arena::SpatialSketchEntity::new(read.id().clone(), read.sketch.clone(), geometry.ok()?)
            .with_construction(read.construction)
            .with_native_ref(read.native_ref.clone())
            .with_geometry_ref(read.geometry_ref.clone())
            .with_endpoint_refs(read.endpoint_refs.clone()),
    )
}

fn spatial_constraint(read: &SpatialSketchConstraint) -> Option<arena::SpatialSketchConstraint> {
    use arena::SpatialSketchConstraintDefinitionInput as Definition;
    let definition = match read.definition.kind() {
        SpatialKind::PointLineDistance {
            point,
            line,
            parameter,
        } => Definition::PointLineDistance {
            point: point.clone(),
            line: line.clone(),
            parameter: parameter.clone(),
        },
        SpatialKind::Native {
            native_kind,
            parameter,
            operands: read,
        } => Definition::Native {
            native_kind: native_kind.clone(),
            native_state: None,
            parameter: parameter.clone(),
            operands: operands(read),
        },
    };
    Some(arena::SpatialSketchConstraint {
        id: arena::SketchConstraintId::mint(read.id.as_str()).ok()?,
        sketch: read.sketch.clone(),
        definition: definition.try_into().ok()?,
        native_ref: read.native_ref.clone(),
    })
}
