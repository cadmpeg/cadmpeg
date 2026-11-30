// SPDX-License-Identifier: Apache-2.0
//! The relations a section's solver rows state between its entities.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::ParameterId;
use cadmpeg_ir::scalar::{Angle, Length, PositiveAngle, PositiveReal};
use cadmpeg_ir::sketches::{
    NativeOperandField, SketchConstraint, SketchConstraintDefinition,
    SketchConstraintDefinitionInput, SketchConstraintId, SketchCoordinateAxis, SketchDistancePair,
    SketchEntityId, SketchLocus, SketchNativeOperand, SketchSameCoordinate,
};

use super::Section;
use crate::decode::sketch::axis::SectionAxis;

/// A displacement no longer than this has no direction.
const EPS_DISPLACEMENT: f64 = 1.0e-12;

/// A section entity, or one end or the centre of one.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::decode) enum SectionLocus {
    Entity(SketchEntityId),
    Start(SketchEntityId),
    End(SketchEntityId),
    Center(SketchEntityId),
}

impl SectionLocus {
    pub(in crate::decode) const fn entity(&self) -> &SketchEntityId {
        match self {
            Self::Entity(entity)
            | Self::Start(entity)
            | Self::End(entity)
            | Self::Center(entity) => entity,
        }
    }

    fn arena(&self) -> SketchLocus {
        match self {
            Self::Entity(entity) => SketchLocus::Entity(entity.clone()),
            Self::Start(entity) => SketchLocus::Start(entity.clone()),
            Self::End(entity) => SketchLocus::End(entity.clone()),
            Self::Center(entity) => SketchLocus::Center(entity.clone()),
        }
    }
}

/// Two distinct loci that share one section coordinate.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::decode) struct SameCoordinate {
    first: SectionLocus,
    second: SectionLocus,
    axis: SectionAxis,
}

impl SameCoordinate {
    pub(in crate::decode) fn try_new(
        first: SectionLocus,
        second: SectionLocus,
        axis: SectionAxis,
    ) -> Result<Self, &'static str> {
        if first == second {
            return Err("a shared coordinate requires distinct loci");
        }
        Ok(Self {
            first,
            second,
            axis,
        })
    }

    pub(in crate::decode) const fn first(&self) -> &SectionLocus {
        &self.first
    }

    pub(in crate::decode) const fn second(&self) -> &SectionLocus {
        &self.second
    }

    pub(in crate::decode) const fn axis(&self) -> SectionAxis {
        self.axis
    }
}

/// Two loci whose separation a relation compares.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::decode) struct LocusPair {
    pub(in crate::decode) first: SectionLocus,
    pub(in crate::decode) second: SectionLocus,
}

/// The row field that holds an operand's index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::decode) struct OperandField {
    pub(in crate::decode) name: NonBlankString,
    /// The sense code beside the index.
    pub(in crate::decode) role: Option<u32>,
}

/// One index a relation row stores.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::decode) struct NativeOperand {
    pub(in crate::decode) native_kind: NonBlankString,
    pub(in crate::decode) field: Option<OperandField>,
    pub(in crate::decode) object_index: u32,
}

/// What a relation row states. A length is in the file's unit until
/// [`SectionRelation::read`] converts it.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::decode) enum SectionRelationKind {
    CoincidentLoci {
        loci: [SectionLocus; 2],
    },
    SameCoordinate {
        relation: SameCoordinate,
    },
    PointOnObject {
        point: SectionLocus,
        entity: SketchEntityId,
    },
    Midpoint {
        point: SectionLocus,
        entity: SketchEntityId,
    },
    PointCoordinateValues {
        point: SectionLocus,
        values: [Length; 2],
    },
    MidpointCoordinate {
        first: SectionLocus,
        second: SectionLocus,
        axis: SectionAxis,
        value: Length,
    },
    ProjectedCopy {
        source: SketchEntityId,
        result: SketchEntityId,
    },
    Concentric {
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Collinear {
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Symmetric {
        first: SectionLocus,
        second: SectionLocus,
        axis: SketchEntityId,
    },
    PointSymmetric {
        first: SectionLocus,
        second: SectionLocus,
        center: SectionLocus,
    },
    Horizontal {
        entity: SketchEntityId,
    },
    Vertical {
        entity: SketchEntityId,
    },
    Parallel {
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Perpendicular {
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Tangent {
        first: SketchEntityId,
        second: SketchEntityId,
    },
    TangentLoci {
        first: SectionLocus,
        second: SectionLocus,
    },
    Equal {
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Fixed {
        entity: SketchEntityId,
    },
    ArcAngle {
        entity: SketchEntityId,
        angle: PositiveAngle,
    },
    Distance {
        entities: Vec<SketchEntityId>,
        parameter: ParameterId,
    },
    DistanceLoci {
        first: SectionLocus,
        second: SectionLocus,
        parameter: ParameterId,
    },
    DistanceLociValue {
        first: SectionLocus,
        second: SectionLocus,
        distance: Length,
        parameter: Option<ParameterId>,
    },
    PolarDistance {
        first: SectionLocus,
        second: SectionLocus,
        distance: Length,
        /// Absent when the displacement has no direction.
        angle: Option<Angle>,
        distance_parameter: Option<ParameterId>,
    },
    AngleDifference {
        first: u32,
        second: u32,
        difference: u32,
        value: Angle,
    },
    ScalarEquality {
        first: u32,
        second: u32,
    },
    EqualDistance {
        first: LocusPair,
        second: LocusPair,
    },
    HorizontalDistance {
        first: SectionLocus,
        second: SectionLocus,
        parameter: ParameterId,
    },
    VerticalDistance {
        first: SectionLocus,
        second: SectionLocus,
        parameter: ParameterId,
    },
    Angle {
        first: SketchEntityId,
        second: SketchEntityId,
        parameter: ParameterId,
    },
    Radius {
        entity: SketchEntityId,
        parameter: ParameterId,
    },
    Diameter {
        entity: SketchEntityId,
        parameter: ParameterId,
    },
    /// A row the decoder frames and does not read as a relation.
    Native {
        native_kind: NonBlankString,
        native_state: Option<u64>,
        native_flags: Option<u64>,
        native_properties: BTreeMap<String, String>,
        entities: Vec<SketchEntityId>,
        parameter: Option<ParameterId>,
        operands: Vec<NativeOperand>,
    },
}

impl SectionRelationKind {
    /// Whether the operands and values state the relation.
    pub(in crate::decode) fn is_stated(&self) -> bool {
        match self {
            Self::ProjectedCopy { source, result } => source != result,
            Self::Distance { entities, .. } => !entities.is_empty(),
            Self::DistanceLociValue { distance, .. } => distance.get() >= 0.0,
            Self::PolarDistance {
                distance, angle, ..
            } => distance.get() >= 0.0 && angle.is_some() == (distance.get() > EPS_DISPLACEMENT),
            Self::AngleDifference { value, .. } => {
                (0.0..=std::f64::consts::PI).contains(&value.get())
            }
            Self::ScalarEquality { first, second } => first != second,
            Self::Native {
                entities, operands, ..
            } => !entities.is_empty() || !operands.is_empty(),
            _ => true,
        }
    }

    /// The loci the relation holds between.
    pub(in crate::decode) fn loci(&self) -> Vec<&SectionLocus> {
        match self {
            Self::CoincidentLoci { loci } => loci.iter().collect(),
            Self::SameCoordinate { relation } => vec![&relation.first, &relation.second],
            Self::PointOnObject { point, .. }
            | Self::Midpoint { point, .. }
            | Self::PointCoordinateValues { point, .. } => vec![point],
            Self::MidpointCoordinate { first, second, .. }
            | Self::Symmetric { first, second, .. }
            | Self::TangentLoci { first, second }
            | Self::DistanceLoci { first, second, .. }
            | Self::DistanceLociValue { first, second, .. }
            | Self::PolarDistance { first, second, .. }
            | Self::HorizontalDistance { first, second, .. }
            | Self::VerticalDistance { first, second, .. } => vec![first, second],
            Self::PointSymmetric {
                first,
                second,
                center,
            } => vec![first, second, center],
            Self::EqualDistance { first, second } => {
                vec![&first.first, &first.second, &second.first, &second.second]
            }
            Self::ProjectedCopy { .. }
            | Self::Concentric { .. }
            | Self::Collinear { .. }
            | Self::Horizontal { .. }
            | Self::Vertical { .. }
            | Self::Parallel { .. }
            | Self::Perpendicular { .. }
            | Self::Tangent { .. }
            | Self::Equal { .. }
            | Self::Fixed { .. }
            | Self::ArcAngle { .. }
            | Self::Distance { .. }
            | Self::AngleDifference { .. }
            | Self::ScalarEquality { .. }
            | Self::Angle { .. }
            | Self::Radius { .. }
            | Self::Diameter { .. }
            | Self::Native { .. } => Vec::new(),
        }
    }

    /// The whole entities the relation holds between.
    pub(in crate::decode) fn entities(&self) -> Vec<&SketchEntityId> {
        match self {
            Self::PointOnObject { entity, .. }
            | Self::Midpoint { entity, .. }
            | Self::Symmetric { axis: entity, .. }
            | Self::Horizontal { entity }
            | Self::Vertical { entity }
            | Self::Fixed { entity }
            | Self::ArcAngle { entity, .. }
            | Self::Radius { entity, .. }
            | Self::Diameter { entity, .. } => vec![entity],
            Self::ProjectedCopy {
                source: first,
                result: second,
            }
            | Self::Concentric { first, second }
            | Self::Collinear { first, second }
            | Self::Parallel { first, second }
            | Self::Perpendicular { first, second }
            | Self::Tangent { first, second }
            | Self::Equal { first, second }
            | Self::Angle { first, second, .. } => vec![first, second],
            Self::Distance { entities, .. } | Self::Native { entities, .. } => {
                entities.iter().collect()
            }
            Self::CoincidentLoci { .. }
            | Self::SameCoordinate { .. }
            | Self::PointCoordinateValues { .. }
            | Self::MidpointCoordinate { .. }
            | Self::PointSymmetric { .. }
            | Self::TangentLoci { .. }
            | Self::DistanceLoci { .. }
            | Self::DistanceLociValue { .. }
            | Self::PolarDistance { .. }
            | Self::AngleDifference { .. }
            | Self::ScalarEquality { .. }
            | Self::EqualDistance { .. }
            | Self::HorizontalDistance { .. }
            | Self::VerticalDistance { .. } => Vec::new(),
        }
    }

    /// The parameter without which the relation states no value.
    pub(in crate::decode) const fn required_parameter(&self) -> Option<&ParameterId> {
        match self {
            Self::Distance { parameter, .. }
            | Self::DistanceLoci { parameter, .. }
            | Self::HorizontalDistance { parameter, .. }
            | Self::VerticalDistance { parameter, .. }
            | Self::Angle { parameter, .. }
            | Self::Radius { parameter, .. }
            | Self::Diameter { parameter, .. } => Some(parameter),
            _ => None,
        }
    }

    /// The parameter slot of a relation that stands without it.
    pub(in crate::decode) const fn optional_parameter(
        &mut self,
    ) -> Option<&mut Option<ParameterId>> {
        match self {
            Self::DistanceLociValue { parameter, .. }
            | Self::PolarDistance {
                distance_parameter: parameter,
                ..
            }
            | Self::Native { parameter, .. } => Some(parameter),
            _ => None,
        }
    }

    fn scale(&mut self, scale: PositiveReal) -> Result<(), CodecError> {
        let lengths = match self {
            Self::PointCoordinateValues { values, .. } => values.as_mut_slice(),
            Self::MidpointCoordinate { value, .. } => std::slice::from_mut(value),
            Self::DistanceLociValue { distance, .. } | Self::PolarDistance { distance, .. } => {
                std::slice::from_mut(distance)
            }
            _ => return Ok(()),
        };
        for length in lengths {
            *length = Length::new(length.get() * scale.get()).ok_or_else(|| {
                CodecError::NotImplemented("Creo scaled length must be finite".into())
            })?;
        }
        Ok(())
    }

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
                    relation.first.arena(),
                    relation.second.arena(),
                    axis(relation.axis),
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

/// One relation of a section.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::decode) struct SectionRelation {
    pub(in crate::decode) id: SketchConstraintId,
    pub(in crate::decode) kind: SectionRelationKind,
    /// The state the solver row stores; absent where the row stores none.
    pub(in crate::decode) active: Option<bool>,
}

impl SectionRelation {
    /// The relation, where its operands and values state one.
    pub(in crate::decode) fn new(
        id: SketchConstraintId,
        kind: SectionRelationKind,
        active: Option<bool>,
    ) -> Option<Self> {
        kind.is_stated().then_some(Self { id, kind, active })
    }

    /// The relation with its lengths in millimetres.
    pub(in crate::decode) fn read(
        mut stored: Self,
        length_scale_mm: Option<PositiveReal>,
    ) -> Result<Self, CodecError> {
        if let Some(scale) = length_scale_mm {
            stored.kind.scale(scale)?;
        }
        Ok(stored)
    }

    /// The constraint arena's copy of the relation.
    pub(in crate::decode) fn arena(
        &self,
        section: &Section,
    ) -> Result<SketchConstraint, CodecError> {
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

#[cfg(test)]
mod tests {
    use super::{LocusPair, SectionLocus, SectionRelation, SectionRelationKind};
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::scalar::{Angle, Length, PositiveReal};
    use cadmpeg_ir::sketches::{SketchConstraintId, SketchEntityId};

    fn entity(index: u32) -> SketchEntityId {
        SketchEntityId::mint(format!("creo:test:sketch_entity#{index}")).expect("identity grammar")
    }

    fn length(value: f64) -> Length {
        Length::new(value).expect("finite length")
    }

    fn relation(kind: SectionRelationKind) -> Option<SectionRelation> {
        SectionRelation::new(
            SketchConstraintId::mint("creo:test:sketch_constraint#1").expect("identity grammar"),
            kind,
            None,
        )
    }

    fn distance(value: f64) -> SectionRelationKind {
        SectionRelationKind::DistanceLociValue {
            first: SectionLocus::Start(entity(1)),
            second: SectionLocus::End(entity(1)),
            distance: length(value),
            parameter: None,
        }
    }

    #[test]
    fn a_relation_is_in_millimetres_after_the_read() {
        let inch = PositiveReal::new(25.4);
        let stored = relation(distance(2.0)).expect("stated distance");
        assert_eq!(
            SectionRelation::read(stored.clone(), inch)
                .expect("representable distance")
                .kind,
            distance(50.8)
        );
        assert_eq!(
            SectionRelation::read(stored.clone(), None).expect("unscaled distance"),
            stored
        );
    }

    #[test]
    fn a_length_outside_the_millimetre_range_refuses_the_relation() {
        let stored = relation(distance(f64::MAX)).expect("stated distance");
        assert!(matches!(
            SectionRelation::read(stored, PositiveReal::new(25.4)),
            Err(CodecError::NotImplemented(_))
        ));
    }

    #[test]
    fn a_kind_without_its_operands_or_value_states_no_relation() {
        let polar = |distance, angle: Option<f64>| SectionRelationKind::PolarDistance {
            first: SectionLocus::Start(entity(1)),
            second: SectionLocus::Start(entity(2)),
            distance: length(distance),
            angle: angle.map(|angle| Angle::new(angle).expect("finite angle")),
            distance_parameter: None,
        };
        assert!(relation(distance(-1.0)).is_none());
        assert!(relation(polar(1.0, None)).is_none());
        assert!(relation(polar(0.0, Some(0.5))).is_none());
        assert!(relation(polar(0.0, None)).is_some());
        assert!(relation(SectionRelationKind::ScalarEquality {
            first: 4,
            second: 4
        })
        .is_none());
        assert!(relation(SectionRelationKind::ProjectedCopy {
            source: entity(1),
            result: entity(1),
        })
        .is_none());
    }

    #[test]
    fn an_equal_distance_holds_between_four_loci() {
        let pair = |first, second| LocusPair {
            first: SectionLocus::Entity(entity(first)),
            second: SectionLocus::Entity(entity(second)),
        };
        let kind = SectionRelationKind::EqualDistance {
            first: pair(1, 2),
            second: pair(3, 4),
        };
        assert_eq!(
            kind.loci(),
            [1, 2, 3, 4]
                .map(|index| SectionLocus::Entity(entity(index)))
                .iter()
                .collect::<Vec<_>>()
        );
    }
}
