// SPDX-License-Identifier: Apache-2.0
//! The sketch, entity, and constraint copies of a sketch read.

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::scalar::{Length, PositiveLength};
use cadmpeg_ir::sketches::SketchGeometryDefinition as Definition;
use cadmpeg_ir::sketches::{
    EllipseRadii, NativeOperandField, Sketch, SketchConstraint, SketchConstraintDefinition,
    SketchConstraintDefinitionInput, SketchCoordinateAxis, SketchDistancePair, SketchEntity,
    SketchEntityId, SketchEntityUse, SketchGeometry, SketchLocus, SketchNativeOperand,
    SketchPlacement, SketchSameCoordinate,
};
use cadmpeg_ir::units::FinitePoint2;

use crate::sketch::read::{
    CoordinateAxis, CurveUse, NativeOperand, PendingConstraint, ReadCurve, ReadEntity, ReadSketch,
    RelationDecision, SketchAxes,
};

/// The arena geometry copied from `curve`.
pub(crate) fn arena_geometry(curve: &ReadCurve) -> Option<SketchGeometry> {
    let Some(planar) = &curve.planar else {
        return Some(SketchGeometry::native(curve.native_kind.clone()?));
    };
    let point = |value: FinitePoint2| value.get();
    let length = |value: PositiveLength| Length::new(value.get());
    Some(match planar {
        PlanarCurve::Point(position) => SketchGeometry::try_from(Definition::Point {
            position: point(*position),
        })
        .ok()?,
        PlanarCurve::Line { start, end } => SketchGeometry::try_from(Definition::Line {
            start: point(*start),
            end: point(*end),
        })
        .ok()?,
        PlanarCurve::Circle { center, radius } => SketchGeometry::try_from(Definition::Circle {
            center: point(*center),
            radius: length(*radius)?,
        })
        .ok()?,
        PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        } => SketchGeometry::try_from(Definition::Arc {
            center: point(*center),
            radius: length(*radius)?,
            start_angle: *start,
            end_angle: *end,
        })
        .ok()?,
        PlanarCurve::Ellipse {
            center,
            radii,
            range,
            ..
        } => SketchGeometry::try_from(Definition::Ellipse {
            center: point(*center),
            major_angle: curve.ellipse_angle?,
            radii: EllipseRadii {
                major_radius: length(radii[0])?,
                minor_radius: length(radii[1])?,
            },
            bounds: *range,
        })
        .ok()?,
        PlanarCurve::Nurbs(nurbs) => SketchGeometry::nurbs(nurbs.clone()),
        PlanarCurve::InfiniteLine { .. }
        | PlanarCurve::Parabola { .. }
        | PlanarCurve::Hyperbola { .. }
        | PlanarCurve::Spatial(_) => return None,
    })
}

/// The arena entity copied from `read`.
pub(crate) fn arena_entity(read: &ReadEntity) -> Option<SketchEntity> {
    Some(
        SketchEntity::new(
            read.id.clone(),
            read.sketch.clone(),
            arena_geometry(&read.curve)?,
        )
        .with_construction(read.construction)
        .with_native_ref(read.native_ref.clone())
        .with_endpoint_refs(read.endpoint_refs.clone()),
    )
}

/// The arena sketch copied from `read`, with the loops `added` after its own.
pub(crate) fn arena_sketch(
    read: &ReadSketch,
    added: &[Vec<CurveUse>],
) -> Result<Sketch, CodecError> {
    let SketchAxes {
        origin,
        normal,
        u_axis,
    } = read.axes;
    Ok(Sketch {
        id: read.id.clone(),
        name: read.name.clone(),
        configuration: None,
        visible: None,
        placement: SketchPlacement::try_resolved(origin.get(), normal.get(), u_axis.get())
            .map_err(CodecError::malformed)?,
        profiles: read
            .profiles
            .iter()
            .chain(added)
            .map(|uses| {
                uses.iter()
                    .map(|of| SketchEntityUse {
                        entity: of.entity.clone(),
                        reversed: of.reversed,
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
            .try_into()
            .map_err(CodecError::malformed)?,
        native_ref: read.native_ref.clone(),
    })
}

/// The arena constraint copied from `read`.
pub(crate) fn arena_constraint(read: &PendingConstraint) -> Option<SketchConstraint> {
    Some(SketchConstraint {
        id: read.id.clone(),
        sketch: read.sketch.clone(),
        definition: SketchConstraintDefinition::try_from(kind_of(&read.decision)?).ok()?,
        name: None,
        driving: None,
        active: None,
        virtual_space: None,
        visible: None,
        orientation: read.orientation,
        label_distance: None,
        label_position: None,
        metadata: None,
        native_ref: Some(read.native_ref.clone()),
    })
}

fn kind_of(decision: &RelationDecision) -> Option<SketchConstraintDefinitionInput> {
    let locus = |id: &SketchEntityId| SketchLocus::Entity(id.clone());
    Some(match decision {
        RelationDecision::Coincident(members) => SketchConstraintDefinitionInput::Coincident {
            entities: members.to_vec(),
        },
        RelationDecision::Parallel([first, second]) => SketchConstraintDefinitionInput::Parallel {
            first: first.clone(),
            second: second.clone(),
        },
        RelationDecision::Perpendicular([first, second]) => {
            SketchConstraintDefinitionInput::Perpendicular {
                first: first.clone(),
                second: second.clone(),
            }
        }
        RelationDecision::Tangent([first, second]) => SketchConstraintDefinitionInput::Tangent {
            first: first.clone(),
            second: second.clone(),
        },
        RelationDecision::Horizontal(entity) => SketchConstraintDefinitionInput::Horizontal {
            entity: entity.clone(),
        },
        RelationDecision::Vertical(entity) => SketchConstraintDefinitionInput::Vertical {
            entity: entity.clone(),
        },
        RelationDecision::HorizontalDistance {
            first,
            second,
            parameter,
        } => SketchConstraintDefinitionInput::HorizontalDistance {
            first: locus(first),
            second: locus(second),
            parameter: parameter.clone(),
        },
        RelationDecision::VerticalDistance {
            first,
            second,
            parameter,
        } => SketchConstraintDefinitionInput::VerticalDistance {
            first: locus(first),
            second: locus(second),
            parameter: parameter.clone(),
        },
        RelationDecision::Radius { entity, parameter } => SketchConstraintDefinitionInput::Radius {
            entity: entity.clone(),
            parameter: parameter.clone(),
        },
        RelationDecision::Diameter { entity, parameter } => {
            SketchConstraintDefinitionInput::Diameter {
                entity: entity.clone(),
                parameter: parameter.clone(),
            }
        }
        RelationDecision::Equal([first, second]) => SketchConstraintDefinitionInput::Equal {
            first: first.clone(),
            second: second.clone(),
        },
        RelationDecision::Distance {
            first,
            second,
            parameter,
        } => SketchConstraintDefinitionInput::DistanceLoci {
            first: locus(first),
            second: locus(second),
            parameter: parameter.clone(),
        },
        RelationDecision::Fixed(entity) => SketchConstraintDefinitionInput::Fixed {
            entity: entity.clone(),
        },
        RelationDecision::SameCoordinate {
            first,
            second,
            axis,
        } => SketchConstraintDefinitionInput::SameCoordinate {
            relation: SketchSameCoordinate::try_new(
                locus(first),
                locus(second),
                match axis {
                    CoordinateAxis::U => SketchCoordinateAxis::U,
                    CoordinateAxis::V => SketchCoordinateAxis::V,
                },
            )
            .ok()?,
        },
        RelationDecision::Collinear([first, second]) => {
            SketchConstraintDefinitionInput::Collinear {
                first: first.clone(),
                second: second.clone(),
            }
        }
        RelationDecision::EqualDistance { first, second } => {
            SketchConstraintDefinitionInput::EqualDistance {
                first: SketchDistancePair {
                    first: locus(&first[0]),
                    second: locus(&first[1]),
                },
                second: SketchDistancePair {
                    first: locus(&second[0]),
                    second: locus(&second[1]),
                },
            }
        }
        RelationDecision::Symmetric {
            first,
            second,
            axis,
        } => SketchConstraintDefinitionInput::Symmetric {
            first: locus(first),
            second: locus(second),
            axis: axis.clone(),
        },
        RelationDecision::Midpoint { point, of } => SketchConstraintDefinitionInput::Midpoint {
            point: locus(point),
            entity: of.clone(),
        },
        RelationDecision::Native {
            native_kind,
            native_state,
            native_flags,
            entities,
            parameter,
            operands,
        } => SketchConstraintDefinitionInput::Native {
            native_kind: native_kind.clone(),
            native_state: *native_state,
            native_flags: *native_flags,
            native_properties: BTreeMap::new(),
            entities: entities.clone(),
            parameter: parameter.clone(),
            operands: operands.iter().map(arena_operand).collect(),
        },
    })
}

/// The arena operand copied from the record operand.
pub(crate) fn arena_operand(operand: &NativeOperand) -> SketchNativeOperand {
    SketchNativeOperand {
        native_kind: operand.kind.clone(),
        field: Some(NativeOperandField {
            name: operand.field.clone(),
            role: None,
        }),
        object_index: Some(operand.index),
        native_ref: operand.record.clone(),
    }
}
