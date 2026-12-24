// SPDX-License-Identifier: Apache-2.0
//! The relations a section's solver rows state between its entities.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId};
use cadmpeg_ir::design::ops::sketch::{DistanceAxis, Planar, RadialMeasure};
use cadmpeg_ir::design::stated_relation::{Place, SketchLocus, StatedRelation};
use cadmpeg_ir::scalar::{Angle, Length, PositiveAngle, PositiveReal};

use crate::decode::sketch::axis::SectionAxis;

/// A displacement no longer than this has no direction.
const EPS_DISPLACEMENT: f64 = 1.0e-12;

/// Two distinct loci that share one section coordinate.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::decode) struct SameCoordinate {
    first: SketchLocus,
    second: SketchLocus,
    axis: SectionAxis,
}

impl SameCoordinate {
    pub(in crate::decode) fn try_new(
        first: SketchLocus,
        second: SketchLocus,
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

    pub(in crate::decode) const fn first(&self) -> &SketchLocus {
        &self.first
    }

    pub(in crate::decode) const fn second(&self) -> &SketchLocus {
        &self.second
    }

    pub(in crate::decode) const fn axis(&self) -> SectionAxis {
        self.axis
    }
}

/// Two loci whose separation a relation compares.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::decode) struct LocusPair {
    pub(in crate::decode) first: SketchLocus,
    pub(in crate::decode) second: SketchLocus,
}

/// What a relation row states. A length is in the file's unit until
/// [`SectionRelation::read`] converts it.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::decode) enum SectionRelationKind {
    CoincidentLoci {
        loci: [SketchLocus; 2],
    },
    SameCoordinate {
        relation: SameCoordinate,
    },
    PointOnObject {
        point: SketchLocus,
        entity: SketchEntityId,
    },
    Midpoint {
        point: SketchLocus,
        entity: SketchEntityId,
    },
    PointCoordinateValues {
        point: SketchLocus,
        values: [Length; 2],
    },
    MidpointCoordinate {
        first: SketchLocus,
        second: SketchLocus,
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
        first: SketchLocus,
        second: SketchLocus,
        axis: SketchEntityId,
    },
    PointSymmetric {
        first: SketchLocus,
        second: SketchLocus,
        center: SketchLocus,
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
        first: SketchLocus,
        second: SketchLocus,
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
        first: SketchLocus,
        second: SketchLocus,
        parameter: ParameterId,
    },
    DistanceLociValue {
        first: SketchLocus,
        second: SketchLocus,
        distance: Length,
        parameter: Option<ParameterId>,
    },
    PolarDistance {
        first: SketchLocus,
        second: SketchLocus,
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
        first: SketchLocus,
        second: SketchLocus,
        parameter: ParameterId,
    },
    VerticalDistance {
        first: SketchLocus,
        second: SketchLocus,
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
        entities: Vec<SketchEntityId>,
        parameter: Option<ParameterId>,
        /// Whether the row stores an index of a record it relates.
        indexed: bool,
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
                entities, indexed, ..
            } => !entities.is_empty() || *indexed,
            _ => true,
        }
    }

    /// The decoded name of the relation, and what it states.
    pub(in crate::decode) fn stated(&self) -> (&str, StatedRelation<'_, Planar>) {
        use StatedRelation as Stated;
        fn pair<'a>(
            first: &'a SketchEntityId,
            second: &'a SketchEntityId,
        ) -> [Place<'a, SketchEntityId>; 2] {
            [(first, None), (second, None)]
        }
        fn distance<'a>(
            between: [Place<'a, SketchEntityId>; 2],
            along: DistanceAxis<Planar>,
        ) -> StatedRelation<'a, Planar> {
            StatedRelation::Distance {
                between,
                along,
                doubled: false,
            }
        }
        match self {
            Self::CoincidentLoci { loci } => (
                "coincident_loci",
                Stated::Coincident(loci.iter().map(SketchLocus::place).collect()),
            ),
            Self::SameCoordinate { relation } => {
                let (first, second) = (relation.first.place(), Some(relation.second.place()));
                (
                    "same_coordinate",
                    match relation.axis {
                        SectionAxis::U => Stated::Vertical(first, second),
                        SectionAxis::V => Stated::Horizontal(first, second),
                    },
                )
            }
            Self::PointOnObject { point, entity } => (
                "point_on_object",
                Stated::Coincident(vec![point.place(), (entity, None)]),
            ),
            Self::Midpoint { point, entity: of } => (
                "midpoint",
                Stated::Midpoint {
                    point: point.place(),
                    of,
                },
            ),
            Self::PointCoordinateValues { point, .. } => (
                "point_coordinate_values",
                Stated::Other(vec![point.place()]),
            ),
            Self::MidpointCoordinate { first, second, .. } => (
                "midpoint_coordinate",
                Stated::Other(vec![first.place(), second.place()]),
            ),
            Self::ProjectedCopy { source, result } => (
                "projected_copy",
                Stated::Other(pair(source, result).to_vec()),
            ),
            Self::Concentric { first, second } => {
                ("concentric", Stated::Concentric(pair(first, second)))
            }
            Self::Collinear { first, second } => {
                ("collinear", Stated::Collinear(pair(first, second)))
            }
            Self::Symmetric {
                first,
                second,
                axis,
            } => (
                "symmetric",
                Stated::Symmetric {
                    members: [first.place(), second.place()],
                    about: (axis, None),
                },
            ),
            Self::PointSymmetric {
                first,
                second,
                center,
            } => (
                "point_symmetric",
                Stated::Symmetric {
                    members: [first.place(), second.place()],
                    about: center.place(),
                },
            ),
            Self::Horizontal { entity } => ("horizontal", Stated::Horizontal((entity, None), None)),
            Self::Vertical { entity } => ("vertical", Stated::Vertical((entity, None), None)),
            Self::Parallel { first, second } => ("parallel", Stated::Parallel(pair(first, second))),
            Self::Perpendicular { first, second } => {
                ("perpendicular", Stated::Perpendicular(pair(first, second)))
            }
            Self::Tangent { first, second } => ("tangent", Stated::Tangent(pair(first, second))),
            Self::TangentLoci { first, second } => (
                "tangent_loci",
                Stated::Tangent([first.place(), second.place()]),
            ),
            Self::Equal { first, second } => ("equal", Stated::Equal(pair(first, second))),
            Self::Fixed { entity } => ("fixed", Stated::Fixed((entity, None))),
            Self::ArcAngle { entity, .. } => ("arc_angle", Stated::Sweep(entity)),
            Self::Distance { entities, .. } => (
                "distance",
                match entities.as_slice() {
                    [first, second] => distance(pair(first, second), DistanceAxis::Aligned),
                    entities => Stated::Other(entities.iter().map(|id| (id, None)).collect()),
                },
            ),
            Self::DistanceLoci { first, second, .. } => (
                "distance_loci",
                distance([first.place(), second.place()], DistanceAxis::Aligned),
            ),
            Self::DistanceLociValue { first, second, .. } => (
                "distance_loci_value",
                distance([first.place(), second.place()], DistanceAxis::Aligned),
            ),
            Self::PolarDistance { first, second, .. } => (
                "polar_distance",
                Stated::Other(vec![first.place(), second.place()]),
            ),
            Self::AngleDifference { .. } => ("angle_difference", Stated::Other(Vec::new())),
            Self::ScalarEquality { .. } => ("scalar_equality", Stated::Other(Vec::new())),
            Self::EqualDistance { first, second } => (
                "equal_distance",
                Stated::EqualDistance(
                    [first, second].map(|pair| [pair.first.place(), pair.second.place()]),
                ),
            ),
            Self::HorizontalDistance { first, second, .. } => (
                "horizontal_distance",
                distance([first.place(), second.place()], DistanceAxis::Horizontal),
            ),
            Self::VerticalDistance { first, second, .. } => (
                "vertical_distance",
                distance([first.place(), second.place()], DistanceAxis::Vertical),
            ),
            Self::Angle { first, second, .. } => ("angle", Stated::Angle(pair(first, second))),
            Self::Radius { entity, .. } => (
                "radius",
                Stated::Radial {
                    of: vec![entity],
                    measure: RadialMeasure::Radius,
                },
            ),
            Self::Diameter { entity, .. } => (
                "diameter",
                Stated::Radial {
                    of: vec![entity],
                    measure: RadialMeasure::Diameter,
                },
            ),
            Self::Native {
                native_kind,
                entities,
                ..
            } => (
                native_kind.as_str(),
                Stated::Other(entities.iter().map(|id| (id, None)).collect()),
            ),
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

    /// The parameter of the relation's first value.
    pub(in crate::decode) const fn parameter(&self) -> Option<&ParameterId> {
        match self {
            Self::DistanceLociValue { parameter, .. }
            | Self::PolarDistance {
                distance_parameter: parameter,
                ..
            }
            | Self::Native { parameter, .. } => parameter.as_ref(),
            _ => self.required_parameter(),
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
}

#[cfg(test)]
mod tests {
    use super::{LocusPair, SectionRelation, SectionRelationKind, SketchLocus};
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId};
    use cadmpeg_ir::scalar::{Angle, Length, PositiveReal};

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
            first: SketchLocus::Start(entity(1)),
            second: SketchLocus::End(entity(1)),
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
            first: SketchLocus::Start(entity(1)),
            second: SketchLocus::Start(entity(2)),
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
            first: SketchLocus::Entity(entity(first)),
            second: SketchLocus::Entity(entity(second)),
        };
        let kind = SectionRelationKind::EqualDistance {
            first: pair(1, 2),
            second: pair(3, 4),
        };
        let entities = [1, 2, 3, 4].map(entity);
        let (_, stated) = kind.stated();
        assert_eq!(
            stated.places(),
            entities
                .iter()
                .map(|entity| (entity, None))
                .collect::<Vec<_>>()
        );
    }
}
