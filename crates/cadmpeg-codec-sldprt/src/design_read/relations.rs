// SPDX-License-Identifier: Apache-2.0
//! The relations and dimensions of the planar sketches of a part, as their
//! records state them.

use std::collections::{BTreeMap, HashSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::scalar::PositiveAngle;

/// A relation or a dimension of a planar sketch.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchConstraint {
    pub(crate) id: SketchConstraintId,
    pub(crate) sketch: SketchId,
    pub(crate) definition: SketchConstraintDefinition,
    /// Whether a dimension drives the geometry it measures.
    pub(crate) driving: Option<bool>,
    /// The id of the record that states the relation.
    pub(crate) native_ref: Option<String>,
}

/// An entity, or a point of one.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum SketchLocus {
    Entity(SketchEntityId),
    Start(SketchEntityId),
    End(SketchEntityId),
    Center(SketchEntityId),
}

impl SketchLocus {
    /// The entity, or the entity whose point the locus is.
    pub(crate) fn entity(&self) -> &SketchEntityId {
        match self {
            Self::Entity(id) | Self::Start(id) | Self::End(id) | Self::Center(id) => id,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SketchCoordinateAxis {
    U,
    V,
}

/// An operand of a relation that states its native kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SketchNativeOperand {
    pub(crate) native_kind: NonBlankString,
    pub(crate) object_index: Option<u32>,
    /// The id of the record the operand names.
    pub(crate) native_ref: Option<String>,
}

/// Two distinct loci with one coordinate in common.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchSameCoordinate {
    first: SketchLocus,
    second: SketchLocus,
    axis: SketchCoordinateAxis,
}

impl SketchSameCoordinate {
    pub(crate) fn try_new(
        first: SketchLocus,
        second: SketchLocus,
        axis: SketchCoordinateAxis,
    ) -> Result<Self, &'static str> {
        if first == second {
            return Err("first and second require distinct loci");
        }
        Ok(Self {
            first,
            second,
            axis,
        })
    }

    pub(crate) fn first(&self) -> &SketchLocus {
        &self.first
    }

    pub(crate) fn second(&self) -> &SketchLocus {
        &self.second
    }

    pub(crate) fn axis(&self) -> SketchCoordinateAxis {
        self.axis
    }
}

/// What a relation says of its operands.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SketchConstraintDefinitionInput {
    CoincidentLoci {
        loci: Vec<SketchLocus>,
    },
    SameCoordinate {
        relation: SketchSameCoordinate,
    },
    PointOnObject {
        point: SketchLocus,
        entity: SketchEntityId,
    },
    Midpoint {
        point: SketchLocus,
        entity: SketchEntityId,
    },
    AtIntersection {
        point: SketchLocus,
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Concentric {
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Coradial {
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
    EllipseAngle {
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
    RepeatedRadius {
        entities: Vec<SketchEntityId>,
        parameter: ParameterId,
    },
    Diameter {
        entity: SketchEntityId,
        parameter: ParameterId,
    },
    RepeatedDiameter {
        entities: Vec<SketchEntityId>,
        parameter: ParameterId,
    },
    /// A relation whose record kind, or whose operands, have no other form.
    Native {
        native_kind: NonBlankString,
        native_flags: Option<u64>,
        native_properties: BTreeMap<String, String>,
        entities: Vec<SketchEntityId>,
        parameter: Option<ParameterId>,
        operands: Vec<SketchNativeOperand>,
    },
}

/// What a relation names.
pub(crate) enum Named<'k> {
    Entity(&'k SketchEntityId),
    Locus(&'k SketchLocus),
}

impl SketchConstraintDefinitionInput {
    /// The entities and the loci that the relation names.
    pub(crate) fn named(&self) -> Vec<Named<'_>> {
        use Named::{Entity, Locus};
        match self {
            Self::CoincidentLoci { loci } => loci.iter().map(Locus).collect(),
            Self::SameCoordinate { relation } => {
                vec![Locus(relation.first()), Locus(relation.second())]
            }
            Self::PointOnObject { point, entity } | Self::Midpoint { point, entity } => {
                vec![Locus(point), Entity(entity)]
            }
            Self::AtIntersection {
                point,
                first,
                second,
            } => vec![Locus(point), Entity(first), Entity(second)],
            Self::Symmetric {
                first,
                second,
                axis,
            } => vec![Locus(first), Locus(second), Entity(axis)],
            Self::DistanceLoci { first, second, .. }
            | Self::HorizontalDistance { first, second, .. }
            | Self::VerticalDistance { first, second, .. } => vec![Locus(first), Locus(second)],
            Self::Concentric { first, second }
            | Self::Coradial { first, second }
            | Self::Collinear { first, second }
            | Self::Parallel { first, second }
            | Self::Perpendicular { first, second }
            | Self::Tangent { first, second }
            | Self::Equal { first, second }
            | Self::Angle { first, second, .. } => vec![Entity(first), Entity(second)],
            Self::Horizontal { entity }
            | Self::Vertical { entity }
            | Self::Fixed { entity }
            | Self::ArcAngle { entity, .. }
            | Self::EllipseAngle { entity, .. }
            | Self::Radius { entity, .. }
            | Self::Diameter { entity, .. } => vec![Entity(entity)],
            Self::Native { entities, .. }
            | Self::Distance { entities, .. }
            | Self::RepeatedRadius { entities, .. }
            | Self::RepeatedDiameter { entities, .. } => entities.iter().map(Entity).collect(),
        }
    }
}

/// A definition that names as many distinct operands as its form needs.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchConstraintDefinition(SketchConstraintDefinitionInput);

impl SketchConstraintDefinition {
    pub(crate) fn kind(&self) -> &SketchConstraintDefinitionInput {
        &self.0
    }
}

impl TryFrom<SketchConstraintDefinitionInput> for SketchConstraintDefinition {
    type Error = &'static str;

    fn try_from(kind: SketchConstraintDefinitionInput) -> Result<Self, Self::Error> {
        use SketchConstraintDefinitionInput as Kind;
        let valid = match &kind {
            Kind::CoincidentLoci { loci } => loci.len() >= 2,
            Kind::Distance { entities, .. } => !entities.is_empty(),
            Kind::RepeatedRadius { entities, .. } | Kind::RepeatedDiameter { entities, .. } => {
                entities.len() >= 2
                    && entities.iter().collect::<HashSet<_>>().len() == entities.len()
            }
            Kind::Native {
                entities, operands, ..
            } => !entities.is_empty() || !operands.is_empty(),
            _ => true,
        };
        if !valid {
            return Err("a sketch relation must name its operands");
        }
        Ok(Self(kind))
    }
}
