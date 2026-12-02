// SPDX-License-Identifier: Apache-2.0
//! The copies of sections and their relations.

use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::sketches::{
    EllipseRadii, NativeOperandField, Sketch, SketchConstraint, SketchConstraintDefinition,
    SketchConstraintDefinitionInput, SketchCoordinateAxis, SketchDistancePair, SketchEntity,
    SketchEntityUse, SketchGeometry, SketchGeometryDefinition, SketchLocus, SketchNativeOperand,
    SketchPlacement, SketchProfiles, SketchSameCoordinate,
};

use crate::decode::section::relation::{
    LocusPair, SectionLocus, SectionRelation, SectionRelationKind,
};
use crate::decode::section::{Section, SectionGeometry};
use crate::decode::sketch::axis::SectionAxis;

impl Section {
    /// The sketch arena's copy of the section.
    pub(super) fn arena_sketch(&self) -> Result<Sketch, CodecError> {
        let placement = match self.frame {
            Some(frame) => SketchPlacement::try_resolved(
                frame.origin.get(),
                frame.normal.get(),
                frame.u_axis.get(),
            )
            .map_err(CodecError::malformed)?,
            None => SketchPlacement::Unresolved {},
        };
        let mut profiles = Vec::new();
        for profile in &self.profiles {
            profiles.push(
                profile
                    .iter()
                    .map(|usage| SketchEntityUse {
                        entity: usage.entity.clone(),
                        reversed: usage.reversed,
                    })
                    .collect(),
            );
        }
        Ok(Sketch {
            id: self.id.clone(),
            name: None,
            configuration: None,
            visible: None,
            placement,
            profiles: SketchProfiles::try_from(profiles).map_err(CodecError::malformed)?,
            native_ref: self.native_ref.clone(),
        })
    }

    /// The sketch entity arena's copies of the section's curves.
    pub(super) fn arena_entities(&self) -> Result<Vec<SketchEntity>, CodecError> {
        let mut entities = Vec::new();
        for curve in &self.curves {
            entities.push(
                SketchEntity::new(
                    curve.stored.id.clone(),
                    self.id.clone(),
                    arena_geometry(&curve.millimetres).map_err(CodecError::malformed)?,
                )
                .with_construction(curve.stored.construction)
                .with_native_ref(curve.stored.native_ref.clone())
                .with_geometry_ref(curve.stored.geometry_ref.clone())
                .with_endpoint_refs(curve.stored.endpoint_refs.clone()),
            );
        }
        Ok(entities)
    }
}

pub(in crate::decode) fn arena_geometry(
    geometry: &SectionGeometry,
) -> Result<SketchGeometry, &'static str> {
    use SketchGeometryDefinition as Definition;
    SketchGeometry::try_from(match geometry {
        SectionGeometry::Point { position } => Definition::Point {
            position: position.get(),
        },
        SectionGeometry::Line { start, end } => Definition::Line {
            start: start.get(),
            end: end.get(),
        },
        SectionGeometry::ReferenceLine { origin, direction } => Definition::ReferenceLine {
            origin: origin.get(),
            direction: **direction,
        },
        SectionGeometry::Circle { center, radius } => Definition::Circle {
            center: center.get(),
            radius: Length::from(*radius),
        },
        SectionGeometry::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => Definition::Arc {
            center: center.get(),
            radius: Length::from(*radius),
            start_angle: *start_angle,
            end_angle: *end_angle,
        },
        SectionGeometry::Ellipse {
            center,
            major_angle,
            radii,
            bounds,
        } => Definition::Ellipse {
            center: center.get(),
            major_angle: *major_angle,
            radii: EllipseRadii {
                major_radius: Length::from(radii.major()),
                minor_radius: Length::from(radii.minor()),
            },
            bounds: *bounds,
        },
        SectionGeometry::Nurbs { curve } => Definition::Nurbs {
            curve: curve.clone(),
        },
        SectionGeometry::Native { native_kind } => Definition::Native {
            native_kind: native_kind.clone(),
        },
    })
}

impl SectionLocus {
    fn arena(&self) -> SketchLocus {
        match self {
            Self::Entity(entity) => SketchLocus::Entity(entity.clone()),
            Self::Start(entity) => SketchLocus::Start(entity.clone()),
            Self::End(entity) => SketchLocus::End(entity.clone()),
            Self::Center(entity) => SketchLocus::Center(entity.clone()),
        }
    }
}

impl SectionRelationKind {
    pub(in crate::decode) fn arena(
        &self,
        native_ref: Option<&String>,
    ) -> Result<SketchConstraintDefinition, CodecError> {
        use SketchConstraintDefinitionInput as Input;
        let axis = |axis: SectionAxis| match axis {
            SectionAxis::U => SketchCoordinateAxis::U,
            SectionAxis::V => SketchCoordinateAxis::V,
        };
        SketchConstraintDefinition::try_from(match self.clone() {
            Self::CoincidentLoci { loci } => Input::CoincidentLoci {
                loci: loci.iter().map(SectionLocus::arena).collect(),
            },
            Self::SameCoordinate { relation } => Input::SameCoordinate {
                relation: SketchSameCoordinate::try_new(
                    relation.first().arena(),
                    relation.second().arena(),
                    axis(relation.axis()),
                )
                .map_err(CodecError::malformed)?,
            },
            Self::PointOnObject { point, entity } => Input::PointOnObject {
                point: point.arena(),
                entity,
            },
            Self::Midpoint { point, entity } => Input::Midpoint {
                point: point.arena(),
                entity,
            },
            Self::PointCoordinateValues { point, values } => Input::PointCoordinateValues {
                point: point.arena(),
                values,
            },
            Self::MidpointCoordinate {
                first,
                second,
                axis: along,
                value,
            } => Input::MidpointCoordinate {
                first: first.arena(),
                second: second.arena(),
                axis: axis(along),
                value,
            },
            Self::ProjectedCopy { source, result } => Input::ProjectedCopy { source, result },
            Self::Concentric { first, second } => Input::Concentric { first, second },
            Self::Collinear { first, second } => Input::Collinear { first, second },
            Self::Symmetric {
                first,
                second,
                axis,
            } => Input::Symmetric {
                first: first.arena(),
                second: second.arena(),
                axis,
            },
            Self::PointSymmetric {
                first,
                second,
                center,
            } => Input::PointSymmetric {
                first: first.arena(),
                second: second.arena(),
                center: center.arena(),
            },
            Self::Horizontal { entity } => Input::Horizontal { entity },
            Self::Vertical { entity } => Input::Vertical { entity },
            Self::Parallel { first, second } => Input::Parallel { first, second },
            Self::Perpendicular { first, second } => Input::Perpendicular { first, second },
            Self::Tangent { first, second } => Input::Tangent { first, second },
            Self::TangentLoci { first, second } => Input::TangentLoci {
                first: first.arena(),
                second: second.arena(),
            },
            Self::Equal { first, second } => Input::Equal { first, second },
            Self::Fixed { entity } => Input::Fixed { entity },
            Self::ArcAngle { entity, angle } => Input::ArcAngle { entity, angle },
            Self::Distance {
                entities,
                parameter,
            } => Input::Distance {
                entities,
                parameter,
            },
            Self::DistanceLoci {
                first,
                second,
                parameter,
            } => Input::DistanceLoci {
                first: first.arena(),
                second: second.arena(),
                parameter,
            },
            Self::DistanceLociValue {
                first,
                second,
                distance,
                parameter,
            } => Input::DistanceLociValue {
                first: first.arena(),
                second: second.arena(),
                distance,
                parameter,
            },
            Self::PolarDistance {
                first,
                second,
                distance,
                angle,
                distance_parameter,
            } => Input::PolarDistance {
                first: first.arena(),
                second: second.arena(),
                distance,
                angle,
                distance_parameter,
            },
            Self::AngleDifference {
                first,
                second,
                difference,
                value,
            } => Input::AngleDifference {
                first,
                second,
                difference,
                value,
            },
            Self::ScalarEquality { first, second } => Input::ScalarEquality { first, second },
            Self::EqualDistance { first, second } => {
                let pair = |pair: &LocusPair| SketchDistancePair {
                    first: pair.first.arena(),
                    second: pair.second.arena(),
                };
                Input::EqualDistance {
                    first: pair(&first),
                    second: pair(&second),
                }
            }
            Self::HorizontalDistance {
                first,
                second,
                parameter,
            } => Input::HorizontalDistance {
                first: first.arena(),
                second: second.arena(),
                parameter,
            },
            Self::VerticalDistance {
                first,
                second,
                parameter,
            } => Input::VerticalDistance {
                first: first.arena(),
                second: second.arena(),
                parameter,
            },
            Self::Angle {
                first,
                second,
                parameter,
            } => Input::Angle {
                first,
                second,
                parameter,
            },
            Self::Radius { entity, parameter } => Input::Radius { entity, parameter },
            Self::Diameter { entity, parameter } => Input::Diameter { entity, parameter },
            Self::Native {
                native_kind,
                native_state,
                native_flags,
                native_properties,
                entities,
                parameter,
                operands,
            } => Input::Native {
                native_kind,
                native_state,
                native_flags,
                native_properties,
                entities,
                parameter,
                operands: operands
                    .into_iter()
                    .map(|operand| SketchNativeOperand {
                        native_kind: operand.native_kind,
                        field: operand.field.map(|field| NativeOperandField {
                            name: field.name,
                            role: field.role,
                        }),
                        object_index: Some(operand.object_index),
                        native_ref: native_ref.cloned(),
                    })
                    .collect(),
            },
        })
        .map_err(CodecError::malformed)
    }
}

impl SectionRelation {
    /// The constraint arena's copy of the relation.
    pub(super) fn arena(&self, section: &Section) -> Result<SketchConstraint, CodecError> {
        Ok(SketchConstraint {
            id: self.id.clone(),
            sketch: section.id.clone(),
            definition: self.kind.arena(section.native_ref.as_ref())?,
            name: None,
            driving: None,
            active: self.active,
            virtual_space: None,
            visible: None,
            orientation: None,
            label_distance: None,
            label_position: None,
            metadata: None,
            native_ref: section.native_ref.clone(),
        })
    }
}
