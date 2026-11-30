// SPDX-License-Identifier: Apache-2.0
//! The modifiers of geometric tolerances and of datum references, and the
//! shape of a tolerance's unit area.
//!
//! An arm has the name of its ISO 10303-242 enumerator where there is one.

#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::Serialize;

use crate::design::names::NativeName;
use crate::scalar::{Length, PositiveLength};

/// A modifier of a geometric tolerance, as ISO 1101, ASME Y14.5, and AP242
/// name it.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ToleranceModifier {
    /// The zone applies in any cross section (ISO 1101 ACS).
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    AnyCrossSection,
    /// The toleranced feature is the least-squares associated feature.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    AssociatedLeastSquareFeature,
    /// The toleranced feature is the maximum inscribed associated feature.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    AssociatedMaximumInscribedFeature,
    /// The toleranced feature is the associated feature that AP242 names minimum inscribed.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    AssociatedMinimumInscribedFeature,
    /// The toleranced feature is the minimax associated feature.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    AssociatedMinmaxFeature,
    /// The toleranced feature is the tangent associated feature.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    AssociatedTangentFeature,
    /// The letter A in a circle.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    CircleA,
    /// One zone applies to several features (ISO 1101 CZ).
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    CommonZone,
    /// Several features are one continuous feature (ASME Y14.5 CF).
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    ContinuousFeatures,
    /// The toleranced feature is the derived feature.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    DerivedFeature,
    /// The tolerance applies to each element.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    EachElement,
    /// The tolerance applies to each radial element.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    EachRadialElement,
    /// The tolerance applies in the free state.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    FreeState,
    /// The tolerance applies to each feature individually.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Individually,
    /// The least material requirement or condition.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    LeastMaterialRequirement,
    /// The tolerance applies to line elements (ISO 1101 LE).
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    LineElement,
    /// The tolerance applies to the major diameter of a thread.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    MajorDiameter,
    /// The maximum material requirement or condition.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    MaximumMaterialRequirement,
    /// The tolerance applies to the minor diameter of a thread.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    MinorDiameter,
    /// The feature is not convex (NC).
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    NotConvex,
    /// The zone is offset, where `displacement` states no offset.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    OffsetZone,
    /// The toleranced value is the peak height.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    PeakHeight,
    /// The tolerance applies to the pitch diameter of a thread.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    PitchDiameter,
    /// The reciprocity requirement (ISO 2692).
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    ReciprocityRequirement,
    /// The reference feature is the least-squares feature outside the material.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    ReferenceLeastSquareFeatureWithExternalMaterialConstraint,
    /// The reference feature is the least-squares feature inside the material.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    ReferenceLeastSquareFeatureWithInternalMaterialConstraint,
    /// The reference feature is the least-squares feature.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    ReferenceLeastSquareFeatureWithoutConstraint,
    /// The reference feature is the maximum inscribed feature.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    ReferenceMaximumInscribedFeature,
    /// The reference feature is the minimax feature outside the material.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    ReferenceMinimaxFeatureWithExternalMaterialConstraint,
    /// The reference feature is the minimax feature inside the material.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    ReferenceMinimaxFeatureWithInternalMaterialConstraint,
    /// The reference feature is the minimax feature.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    ReferenceMinimaxFeatureWithoutConstraint,
    /// The reference feature is the minimum circumscribed feature.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    ReferenceMinimumCircumscribedFeature,
    /// The tolerance is a requirement of its own (ASME Y14.5 SEP REQT).
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    SeparateRequirement,
    /// Each feature has a zone of its own (ISO 1101 SZ).
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    SeparateZones,
    /// The toleranced value is the standard deviation.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    StandardDeviation,
    /// A tolerance applied by statistical process control.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    StatisticalTolerance,
    /// The AP242 modifier `stock`.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Stock,
    /// The tolerance applies to the tangent plane.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    TangentPlane,
    /// The toleranced value is the total range of deviations.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    TotalRangeDeviations,
    /// Several features are one united feature (ISO 1101 UF).
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    UnitedFeature,
    /// The zone may rotate by an angle that is not specified.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    UnspecifiedAngularToleranceZoneOffset,
    /// The zone may move by an offset that is not specified (ISO 1101 OZ).
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    UnspecifiedLinearToleranceZoneOffset,
    /// The toleranced value is the valley depth.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    ValleyDepth,
    /// The angle of the zone is variable (ISO 1101 VA).
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    VariableAngle,
    /// The tolerance applies all around the profile.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    AllAround,
    /// The tolerance applies over the whole surface of the part.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    AllOver,
    /// The form of the zone holds and its size does not (ASME Y14.5 dynamic profile).
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    DynamicProfile,
    /// The zone is projected from the feature, where `zones` states no
    /// projection.
    ProjectedZone {
        /// The length of the projection. Absent where the source states none.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_projection_length"
        )]
        length: Option<PositiveLength>,
    },
    /// The source's own name of another modifier.
    Native(NativeName),
}

/// A modifier of a datum reference, as ISO 5459, ASME Y14.5, and AP242 name
/// it.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DatumModifier {
    /// The datum is established in any cross section.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    AnyCrossSection,
    /// The datum is established in any longitudinal section.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    AnyLongitudinalSection,
    /// The boundary of the datum feature is at the basic size or location.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Basic,
    /// The datum is established by a contacting feature (ISO 5459 CF).
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    ContactingFeature,
    /// The datum constrains the translation along x.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    DegreeOfFreedomConstraintX,
    /// The datum constrains the translation along y.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    DegreeOfFreedomConstraintY,
    /// The datum constrains the translation along z.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    DegreeOfFreedomConstraintZ,
    /// The datum constrains the rotation about x.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    DegreeOfFreedomConstraintU,
    /// The datum constrains the rotation about y.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    DegreeOfFreedomConstraintV,
    /// The datum constrains the rotation about z.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    DegreeOfFreedomConstraintW,
    /// The distance between the features of a common datum is variable (ISO 5459 DV).
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    DistanceVariable,
    /// The datum is established in the free state.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    FreeState,
    /// The least material requirement or boundary.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    LeastMaterialRequirement,
    /// Only the line of the datum is used (ISO 5459 SL).
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Line,
    /// The datum is of the major diameter of a thread.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    MajorDiameter,
    /// The maximum material requirement or boundary.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    MaximumMaterialRequirement,
    /// The datum is of the minor diameter of a thread.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    MinorDiameter,
    /// The datum constrains orientation only (ISO 5459).
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Orientation,
    /// The datum is of the pitch diameter of a thread.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    PitchDiameter,
    /// Only the plane of the datum is used (ISO 5459 PL).
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Plane,
    /// Only the point of the datum is used (ISO 5459 PT).
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Point,
    /// The datum may translate (ASME Y14.5 translation).
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Translation,
    /// The boundary of the datum feature is a circle or a cylinder of this
    /// diameter.
    CircularOrCylindrical {
        /// The diameter.
        diameter: PositiveLength,
    },
    /// The boundary of the datum feature is at this distance.
    Distance {
        /// The distance.
        distance: Length,
    },
    /// The datum is established on the feature projected by this length.
    Projected {
        /// The length of the projection.
        length: PositiveLength,
    },
    /// The boundary of the datum feature is a sphere of this diameter.
    Spherical {
        /// The diameter.
        diameter: PositiveLength,
    },
    /// The source's own name of another modifier.
    Native(NativeName),
}

/// The shape of the area, taken anywhere on the feature, to which a geometric
/// tolerance applies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DefinedAreaUnit {
    /// A circle of the diameter that `defined_unit` states.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Circular,
    /// A part of a cylinder.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Cylindrical,
    /// A rectangle of the two lengths that the two units state.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Rectangular,
    /// A part of a sphere.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Spherical,
    /// A square of the side that `defined_unit` states.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Square,
    /// The source's own name of another shape.
    Native(NativeName),
}

rewrite_enum!(ToleranceModifier, []; {
    AnyCrossSection,
    AssociatedLeastSquareFeature,
    AssociatedMaximumInscribedFeature,
    AssociatedMinimumInscribedFeature,
    AssociatedMinmaxFeature,
    AssociatedTangentFeature,
    CircleA,
    CommonZone,
    ContinuousFeatures,
    DerivedFeature,
    EachElement,
    EachRadialElement,
    FreeState,
    Individually,
    LeastMaterialRequirement,
    LineElement,
    MajorDiameter,
    MaximumMaterialRequirement,
    MinorDiameter,
    NotConvex,
    OffsetZone,
    PeakHeight,
    PitchDiameter,
    ReciprocityRequirement,
    ReferenceLeastSquareFeatureWithExternalMaterialConstraint,
    ReferenceLeastSquareFeatureWithInternalMaterialConstraint,
    ReferenceLeastSquareFeatureWithoutConstraint,
    ReferenceMaximumInscribedFeature,
    ReferenceMinimaxFeatureWithExternalMaterialConstraint,
    ReferenceMinimaxFeatureWithInternalMaterialConstraint,
    ReferenceMinimaxFeatureWithoutConstraint,
    ReferenceMinimumCircumscribedFeature,
    SeparateRequirement,
    SeparateZones,
    StandardDeviation,
    StatisticalTolerance,
    Stock,
    TangentPlane,
    TotalRangeDeviations,
    UnitedFeature,
    UnspecifiedAngularToleranceZoneOffset,
    UnspecifiedLinearToleranceZoneOffset,
    ValleyDepth,
    VariableAngle,
    AllAround,
    AllOver,
    DynamicProfile,
    ProjectedZone {length},
    Native(field0),
});
rewrite_enum!(DatumModifier, []; {
    AnyCrossSection,
    AnyLongitudinalSection,
    Basic,
    ContactingFeature,
    DegreeOfFreedomConstraintX,
    DegreeOfFreedomConstraintY,
    DegreeOfFreedomConstraintZ,
    DegreeOfFreedomConstraintU,
    DegreeOfFreedomConstraintV,
    DegreeOfFreedomConstraintW,
    DistanceVariable,
    FreeState,
    LeastMaterialRequirement,
    Line,
    MajorDiameter,
    MaximumMaterialRequirement,
    MinorDiameter,
    Orientation,
    PitchDiameter,
    Plane,
    Point,
    Translation,
    CircularOrCylindrical {diameter},
    Distance {distance},
    Projected {length},
    Spherical {diameter},
    Native(field0),
});
rewrite_enum!(DefinedAreaUnit, []; {
    Circular,
    Cylindrical,
    Rectangular,
    Spherical,
    Square,
    Native(field0),
});

cadmpeg_core::named_optional_field!(deserialize_projection_length, PositiveLength, "length");
