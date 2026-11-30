// SPDX-License-Identifier: Apache-2.0
//! Product-manufacturing information independent of design history.

use std::collections::BTreeSet;
use std::num::NonZeroU32;

use cadmpeg_derive::DeserializeName;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::de::Deserializer;
use serde::{Deserialize, Serialize};

use crate::assets::AssetId;
use crate::design::dimension::Dimension;
use crate::design::names::NativeName;
use crate::design::options::NativeOptions;
use crate::design::parameter::Tolerance;
use crate::drawings::DrawingId;
use crate::features::geometry::FinitePoint3;
use crate::features::FeatureId;
use crate::ids::{
    BodyId, CurveId, EdgeId, FaceId, OccurrenceId, PmiId, PointId, ProductDefinitionId, SubdId,
    SurfaceId, VertexId,
};
use crate::references::InstanceTarget;
use crate::scalar::{Angle, Length, NonNegativeLength, PositiveLength};
use crate::tessellation::TessellationId;
use crate::transform::Transform;
use crate::units::{FiniteVector, NonzeroVector};

pub mod display;
pub mod zones;

use display::{LineDirections, NumberFormat};
use zones::ToleranceZone;

/// A model object qualified by an annotation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum PmiTarget {
    /// Entire shape body.
    Body {
        /// Qualified body.
        body: BodyId,
    },
    /// Topological face.
    Face {
        /// Qualified face.
        face: FaceId,
    },
    /// Topological edge.
    Edge {
        /// Qualified edge.
        edge: EdgeId,
    },
    /// Topological vertex.
    Vertex {
        /// Qualified vertex.
        vertex: VertexId,
    },
    /// Geometric point.
    Point {
        /// Qualified point.
        point: PointId,
    },
    /// Geometric curve carrier.
    Curve {
        /// Qualified curve.
        curve: CurveId,
    },
    /// Product prototype.
    Product {
        /// Qualified product.
        product: ProductDefinitionId,
    },
    /// Placed product occurrence.
    Occurrence {
        /// Qualified occurrence.
        occurrence: OccurrenceId,
    },
    /// Surface carrier.
    Surface {
        /// Qualified surface.
        surface: SurfaceId,
    },
    /// Subdivision surface.
    Subd {
        /// Qualified subdivision surface.
        subd: SubdId,
    },
    /// A mesh.
    Tessellation {
        /// Qualified mesh.
        tessellation: TessellationId,
    },
    /// A dimension, which states no path and no state.
    Annotation {
        /// Qualified dimension.
        annotation: PmiId,
    },
    /// A feature. Absent when `design` is out of scope.
    Feature {
        /// Qualified feature.
        feature: FeatureId,
    },
    /// A view, or one element of it.
    ViewElement {
        /// The view.
        view: DrawingId,
        /// One element of the view. Absent names the view as a whole.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_view_element"
        )]
        element: Option<ViewElementRef>,
    },
    /// An object of a document that was not read.
    External {
        /// The document.
        document: cadmpeg_core::text::NonBlankString,
        /// The object's token in that document.
        object: cadmpeg_core::text::NonBlankString,
    },
    /// A target known by the source's name only.
    Unresolved {
        /// The source's name for the target.
        native: NativeName,
    },
}

/// One element of a view that an annotation targets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum ViewElementRef {
    /// The curve at this index of the view's `curves`.
    Curve(u32),
    /// A part of the view known by the source's name only.
    Native(NativeName),
}

impl PmiTarget {
    /// A target known by the source's text name.
    #[must_use]
    pub fn unresolved(
        codec: cadmpeg_core::text::CodecId,
        name: cadmpeg_core::text::NonBlankString,
    ) -> Self {
        Self::Unresolved {
            native: NativeName {
                codec,
                value: crate::design::names::NativeNameValue::Text(name),
            },
        }
    }

    /// The source's text name of an unresolved target.
    #[must_use]
    pub fn unresolved_text(&self) -> Option<&str> {
        let Self::Unresolved { native } = self else {
            return None;
        };
        match &native.value {
            crate::design::names::NativeNameValue::Text(text) => Some(text.as_str()),
            crate::design::names::NativeNameValue::Integers(_)
            | crate::design::names::NativeNameValue::Bytes(_) => None,
        }
    }
}

/// Numeric semantic-PMI quantity in canonical units.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PmiValue {
    /// Numeric value in millimeters, square millimeters, radians, or a unitless
    /// ratio, as selected by `quantity`.
    #[serde(deserialize_with = "deserialize_pmi_value")]
    pub value: crate::scalar::FiniteReal,
    /// Physical quantity and canonical unit of `value`.
    pub quantity: PmiQuantity,
}

crate::units::named_field!(deserialize_pmi_value, crate::scalar::FiniteReal, "value");

impl PmiValue {
    /// Build a semantic quantity from an admitted finite value.
    #[must_use]
    pub const fn from_parts(value: crate::scalar::FiniteReal, quantity: PmiQuantity) -> Self {
        Self { value, quantity }
    }

    /// Construct a finite semantic quantity.
    pub fn new(value: f64, quantity: PmiQuantity) -> Option<Self> {
        Some(Self::from_parts(
            crate::scalar::FiniteReal::new(value)?,
            quantity,
        ))
    }
}

/// A nonnegative finite geometric-tolerance magnitude.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(transparent)]
pub struct PmiMagnitude(PmiValue);

impl PmiMagnitude {
    /// Build a tolerance from an admitted nonnegative value and its quantity.
    #[must_use]
    pub fn from_parts(value: crate::scalar::NonNegativeReal, quantity: PmiQuantity) -> Self {
        Self(PmiValue::from_parts(value.into(), quantity))
    }

    /// Construct a nonnegative tolerance magnitude.
    pub fn new(value: PmiValue) -> Option<Self> {
        crate::scalar::NonNegativeReal::try_from(value.value)
            .ok()
            .map(|magnitude| Self::from_parts(magnitude, value.quantity))
    }

    /// Return the finite semantic quantity.
    pub const fn get(self) -> PmiValue {
        self.0
    }
}

impl<'de> Deserialize<'de> for PmiMagnitude {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::new(crate::units::deserialize_named(deserializer, "magnitude")?)
            .ok_or_else(|| serde::de::Error::custom("magnitude must be nonnegative"))
    }
}

/// Physical quantity carried by a PMI value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum PmiQuantity {
    /// Length in millimeters.
    Length,
    /// Angle in radians.
    Angle,
    /// Dimensionless ratio.
    Ratio,
    /// Area in square millimeters.
    Area,
}

/// Semantic dimensional characteristic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum PmiDimensionKind {
    /// Size of one shape aspect.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Size,
    /// Relative location of two shape aspects.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Location,
    /// A location measured from an origin to a target. The first side is the
    /// origin.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    DirectedLocation,
    /// A straight distance whose source does not classify it as size or location.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Linear,
    /// The coordinate of the target from the origin of the dimension along
    /// `along`.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Ordinate,
    /// The span of the targets along `along`.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Extent,
    /// Angular size.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    AngularSize,
    /// Angular location.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    AngularLocation,
    /// An angle whose source does not classify it as size or location.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Angular,
    /// Diameter.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Diameter,
    /// Radius.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Radius,
    /// Diameter of a spherical feature.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    SphericalDiameter,
    /// Radius of a spherical feature.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    SphericalRadius,
    /// Length along `path`. Empty where the annotation's targets are the curve.
    CurveLength {
        /// The curve the length follows.
        path: Vec<InstanceTarget<PmiTarget>>,
    },
    /// An area. `holes_excluded` states whether holes are left out of it.
    Area {
        /// Whether holes are left out of the area.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_holes_excluded"
        )]
        holes_excluded: Option<bool>,
    },
    /// Source-defined dimensional subtype: a bare lower-case name, or `codec:name`.
    Other(cadmpeg_core::text::NonBlankString),
}

/// Whether a dimension measures model geometry or its projection in a view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum MeasuredIn {
    /// Model geometry.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Model,
    /// Geometry projected in this view.
    View(crate::drawings::DrawingId),
    /// Lengths on this sheet.
    Sheet(crate::drawings::DrawingId),
}

/// The direction along which a dimension measures.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum MeasuredAlong {
    /// The sheet's horizontal axis.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    SheetX,
    /// The sheet's vertical axis.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    SheetY,
    /// A direction in model coordinates.
    Direction(NonzeroVector<3>),
}

/// The selected angle between the operands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum AngleSelection {
    /// The smaller angle.
    Small,
    /// The larger angle.
    Large,
    /// Equal angles.
    Equal,
}

impl PmiDimensionKind {
    /// The quantity of a dimension of this kind: `None` for `Other`, whose
    /// quantity is its nominal's.
    #[must_use]
    pub fn quantity(&self) -> Option<PmiQuantity> {
        match self {
            Self::Angular | Self::AngularSize | Self::AngularLocation => Some(PmiQuantity::Angle),
            Self::Area { .. } => Some(PmiQuantity::Area),
            Self::Size
            | Self::Location
            | Self::DirectedLocation
            | Self::Linear
            | Self::Ordinate
            | Self::Extent
            | Self::Diameter
            | Self::Radius
            | Self::SphericalDiameter
            | Self::SphericalRadius
            | Self::CurveLength { .. } => Some(PmiQuantity::Length),
            Self::Other(_) => None,
        }
    }

    /// Whether this kind is an angle.
    #[must_use]
    pub fn is_angular(&self) -> bool {
        matches!(
            self,
            Self::Angular | Self::AngularSize | Self::AngularLocation
        )
    }

    /// Whether `first_side` may divide this kind's targets.
    #[must_use]
    pub fn admits_first_side(&self) -> bool {
        matches!(
            self,
            Self::Location
                | Self::DirectedLocation
                | Self::AngularLocation
                | Self::Linear
                | Self::Angular
                | Self::CurveLength { .. }
        )
    }

    /// Whether an `Other` text names one of the typed kinds.
    #[must_use]
    pub fn other_names_a_typed_kind(&self) -> bool {
        match self {
            Self::Other(text) => dimension_kind_named(text.as_str()).is_some(),
            _ => false,
        }
    }
}

/// The typed kind `text` names, compared with spaces, hyphens, and
/// underscores ignored and without regard to ASCII case. `curve length`
/// is a curve length with an empty path; `area` excludes nothing stated.
pub(crate) fn dimension_kind_named(text: &str) -> Option<PmiDimensionKind> {
    let folded: String = text
        .chars()
        .filter(|c| !c.is_ascii_whitespace() && *c != '_' && *c != '-')
        .flat_map(char::to_lowercase)
        .collect();
    Some(match folded.as_str() {
        "size" => PmiDimensionKind::Size,
        "location" => PmiDimensionKind::Location,
        "directedlocation" => PmiDimensionKind::DirectedLocation,
        "linear" => PmiDimensionKind::Linear,
        "ordinate" => PmiDimensionKind::Ordinate,
        "extent" => PmiDimensionKind::Extent,
        "angularsize" => PmiDimensionKind::AngularSize,
        "angularlocation" => PmiDimensionKind::AngularLocation,
        "angular" => PmiDimensionKind::Angular,
        "diameter" => PmiDimensionKind::Diameter,
        "radius" => PmiDimensionKind::Radius,
        "sphericaldiameter" => PmiDimensionKind::SphericalDiameter,
        "sphericalradius" => PmiDimensionKind::SphericalRadius,
        "curvelength" => PmiDimensionKind::CurveLength { path: Vec::new() },
        "area" => PmiDimensionKind::Area {
            holes_excluded: None,
        },
        _ => return None,
    })
}

/// A qualifier of a dimension, as ASME Y14.5 defines it.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, cadmpeg_derive::DeserializeTagged,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum DimensionModifier {
    /// A dimension given for information only.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Reference,
    /// A tolerance applied by statistical process control.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Statistical,
    /// A radius with no flats or reversals within its tolerance zone.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    ControlledRadius,
    /// The size of the feature also limits its form: no part of it lies
    /// outside the envelope of perfect form at maximum material size (ISO 8015).
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Envelope,
    /// The size of the feature does not limit its form (ISO 8015).
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Independency,
    /// The source's text of another modifier.
    Other(cadmpeg_core::text::NonBlankString),
}

impl DimensionModifier {
    /// The modifier that `text` names, compared without regard to ASCII case.
    /// STEP names `Reference` `auxiliary` and `Envelope` `envelope requirement`.
    #[must_use]
    pub fn named(text: &str) -> Option<Self> {
        Some(match text.to_ascii_lowercase().as_str() {
            "reference" | "auxiliary" => Self::Reference,
            "statistical" => Self::Statistical,
            "controlled radius" => Self::ControlledRadius,
            "envelope" | "envelope requirement" => Self::Envelope,
            "independency" => Self::Independency,
            _ => return None,
        })
    }

    /// Whether an `Other` text names one of the typed modifiers, compared
    /// without regard to ASCII case (part 10).
    #[must_use]
    pub fn other_names_a_typed_modifier(&self) -> bool {
        match self {
            Self::Other(text) => Self::named(text.as_str()).is_some(),
            _ => false,
        }
    }
}

/// The wire form of a [`DimensionModifier`] as read: an `Other` text may be
/// blank.
#[derive(cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
enum DimensionModifierRead {
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Reference,
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Statistical,
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    ControlledRadius,
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Envelope,
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Independency,
    Other(String),
}

/// Reads a dimension's modifiers into their set. A modifier stated twice is
/// one modifier, the stated order is not kept, and an `Other` with a blank
/// text qualifies nothing and is dropped, so the set (§2.5, §8) is built from
/// any list of modifiers.
fn deserialize_modifiers<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeSet<DimensionModifier>, D::Error> {
    let modifiers = Vec::<DimensionModifierRead>::deserialize(deserializer)?;
    Ok(modifiers
        .into_iter()
        .filter_map(|modifier| match modifier {
            DimensionModifierRead::Reference => Some(DimensionModifier::Reference),
            DimensionModifierRead::Statistical => Some(DimensionModifier::Statistical),
            DimensionModifierRead::ControlledRadius => Some(DimensionModifier::ControlledRadius),
            DimensionModifierRead::Envelope => Some(DimensionModifier::Envelope),
            DimensionModifierRead::Independency => Some(DimensionModifier::Independency),
            DimensionModifierRead::Other(text) => {
                cadmpeg_core::text::NonBlankString::new(text).map(DimensionModifier::Other)
            }
        })
        .collect())
}

/// Geometric form of a datum target feature, with its size. The placement of
/// the target gives its center and axes.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum DatumTargetForm {
    /// Point target.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Point,
    /// Line target.
    Line {
        /// Its length along the x axis of the placement.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_target_length"
        )]
        length: Option<PositiveLength>,
    },
    /// Rectangular target.
    Rectangle {
        /// Its length along the x axis of the placement.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_target_length"
        )]
        length: Option<PositiveLength>,
        /// Its width along the y axis of the placement.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_target_width"
        )]
        width: Option<PositiveLength>,
    },
    /// Circular target, the area in a circle.
    Circle {
        /// The diameter of the circle.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_target_diameter"
        )]
        diameter: Option<PositiveLength>,
    },
    /// Circular-curve target, the circle without its area.
    CircularCurve {
        /// The diameter of the circle.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_target_diameter"
        )]
        diameter: Option<PositiveLength>,
    },
    /// A region given explicitly by the faces `basis` names.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Area,
    /// A region given explicitly by the curves `basis` names.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Curve,
    /// Source-defined target form.
    Other(cadmpeg_core::text::NonBlankString),
}

/// A datum target that moves.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Movable {
    /// The direction in which it moves, in the coordinates of the context
    /// definition of the datum target. Absent where the source states none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_movement"
    )]
    pub direction: Option<NonzeroVector<3>>,
}

/// Semantic geometric-tolerance characteristic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum GeometricToleranceKind {
    /// Straightness.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Straightness,
    /// Flatness.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Flatness,
    /// Roundness or circularity.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Roundness,
    /// Cylindricity.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Cylindricity,
    /// Coaxiality.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Coaxiality,
    /// Profile of a line.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    LineProfile,
    /// Profile of a surface.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    SurfaceProfile,
    /// Angularity.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Angularity,
    /// Perpendicularity.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Perpendicularity,
    /// Parallelism.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Parallelism,
    /// Position.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Position,
    /// Concentricity.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Concentricity,
    /// Symmetry.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Symmetry,
    /// Circular runout.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    CircularRunout,
    /// Total runout.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    TotalRunout,
    /// Source-defined tolerance subtype.
    Other(cadmpeg_core::text::NonBlankString),
}

/// One datum in an ordered datum system.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DatumReference {
    /// Referenced datum annotation.
    pub datum: PmiId,
    /// Precedence within the datum system, starting at one.
    pub precedence: NonZeroU32,
    /// Identity of a common-datum group within this datum system. References
    /// with the same precedence and group form one simultaneous compartment.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_common_group"
    )]
    pub common_group: Option<u32>,
    /// Datum-reference modifiers: AP242 names, `name:value`, or `codec:name`.
    pub modifiers: Vec<String>,
}

/// Ordered datum references with consistent precedence compartments.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "Vec<DatumReference>", into = "Vec<DatumReference>")]
pub struct DatumReferences(Vec<DatumReference>);

impl DatumReferences {
    /// Return the ordered datum references.
    #[must_use]
    pub fn as_slice(&self) -> &[DatumReference] {
        &self.0
    }
}

impl From<DatumReferences> for Vec<DatumReference> {
    fn from(value: DatumReferences) -> Self {
        value.0
    }
}

impl TryFrom<Vec<DatumReference>> for DatumReferences {
    type Error = String;

    fn try_from(references: Vec<DatumReference>) -> Result<Self, Self::Error> {
        let mut compartments = std::collections::BTreeMap::<_, (usize, Option<u32>)>::new();
        let mut common_groups = std::collections::BTreeMap::new();
        for reference in &references {
            let (count, group) = compartments
                .entry(reference.precedence)
                .or_insert((0, reference.common_group));
            if *group != reference.common_group {
                return Err(
                    "references: a precedence compartment must use one common_group".into(),
                );
            }
            *count += 1;
            if let Some(group) = reference.common_group {
                if common_groups
                    .insert(group, reference.precedence)
                    .is_some_and(|precedence| precedence != reference.precedence)
                {
                    return Err("references: common_group spans precedence compartments".into());
                }
            }
        }
        if compartments
            .values()
            .any(|(count, group)| *count == 1 && group.is_some() || *count > 1 && group.is_none())
        {
            return Err("references: one datum must have no common_group and multiple datums must share a common_group".into());
        }
        Ok(Self(references))
    }
}

/// A limits-and-fits designation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LimitsAndFits {
    /// The fundamental deviation's letter, stored in capitals.
    pub form_variance: cadmpeg_core::text::NonBlankString,
    /// The feature the designation applies to.
    pub zone: FitZone,
    /// The tolerance grade.
    pub grade: cadmpeg_core::text::NonBlankString,
    /// The standard whose table defines the designation, where the source
    /// names one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_fit_source"
    )]
    pub source: Option<FitStandard>,
}

/// The feature a limits-and-fits designation applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum FitZone {
    /// A hole.
    Hole,
    /// A shaft.
    Shaft,
}

/// The standard whose table defines a limits-and-fits designation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum FitStandard {
    /// ISO 286.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Iso286,
    /// ANSI B4.1.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    AnsiB41,
    /// Any other standard's name, as the source spells it.
    Native(cadmpeg_core::text::NonBlankString),
}

/// A semantic dimension: its kind, its nominal, its tolerance, the key a
/// general tolerance by decimal places looks it up by, and its modifiers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PmiDimension {
    /// The dimensional characteristic, which gives the dimension's quantity.
    pub dimension: PmiDimensionKind,
    /// A literal nominal, or the design parameter that drives the
    /// annotation.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_nominal"
    )]
    pub nominal: Option<Dimension<PmiValue>>,
    /// The tolerance, in the canonical unit of the dimension's quantity.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_tolerance"
    )]
    pub tolerance: Option<Tolerance>,
    /// The key a general tolerance by decimal places looks the dimension up
    /// by; not the places it displays.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_decimals"
    )]
    pub decimals: Option<u8>,
    /// The qualifiers, a set: each is stated once and their order carries no
    /// meaning.
    #[serde(
        serialize_with = "cadmpeg_core::distinct_keys::set::serialize",
        deserialize_with = "deserialize_modifiers"
    )]
    #[cfg_attr(feature = "schema", schemars(with = "BTreeSet<DimensionModifier>"))]
    pub modifiers: BTreeSet<DimensionModifier>,
    /// The model, view, or sheet in which the dimension measures.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_measured"
    )]
    pub measured: Option<MeasuredIn>,
    /// The direction along which it measures.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_along"
    )]
    pub along: Option<MeasuredAlong>,
    /// The selected angle, where the source states one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_angle_selection"
    )]
    pub angle_selection: Option<AngleSelection>,
    /// The number of initial targets on the first side, where the side of each
    /// target is stated.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_first_side"
    )]
    pub first_side: Option<NonZeroU32>,
}

impl PmiDimension {
    /// A dimension of `dimension` with no nominal, tolerance, decimals, or
    /// modifier.
    #[must_use]
    pub const fn new(dimension: PmiDimensionKind) -> Self {
        Self {
            dimension,
            nominal: None,
            tolerance: None,
            decimals: None,
            modifiers: BTreeSet::new(),
            measured: None,
            along: None,
            angle_selection: None,
            first_side: None,
        }
    }

    /// The literal nominal, where the nominal is stated and binds no
    /// parameter.
    #[must_use]
    pub fn literal_nominal(&self) -> Option<PmiValue> {
        match &self.nominal {
            Some(Dimension::Literal(value)) => Some(*value),
            _ => None,
        }
    }

    /// The dimension's quantity: its kind's, or for `Other` its literal
    /// nominal's.
    #[must_use]
    pub fn quantity(&self) -> Option<PmiQuantity> {
        self.dimension
            .quantity()
            .or_else(|| self.literal_nominal().map(|value| value.quantity))
    }

    /// Whether a literal nominal's quantity disagrees with the kind.
    /// `Other` takes its nominal's quantity.
    #[must_use]
    pub fn nominal_disagrees_with_kind(&self) -> bool {
        match (self.dimension.quantity(), self.literal_nominal()) {
            (Some(expected), Some(nominal)) => nominal.quantity != expected,
            _ => false,
        }
    }
}

/// The characters and placement of one shown annotation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Presentation {
    /// What the presentation shows.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_form"
    )]
    pub form: Option<PresentationForm>,
    /// The characters shown, lines separated by LF. On a dimension, this text
    /// stands in place of the formatted number.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_text"
    )]
    pub text: Option<String>,
    /// Where the presentation is drawn.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_placement"
    )]
    pub placement: Option<Placement>,
    /// The point of the text, the symbol, or the image that lies at the
    /// placement's `at`. Absent when the source states none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_anchor"
    )]
    pub anchor: Option<TextAnchor>,
    /// The stored size and family of the text, where the presentation states one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_text_style"
    )]
    pub text_style: Option<TextStyle>,
    /// Semantic annotations this presentation depicts.
    pub semantics: Vec<PmiId>,
    /// Drawn strokes, in model space.
    pub curves: Vec<CurveId>,
    /// Images and other assets the presentation shows.
    pub assets: Vec<AssetId>,
}

impl Presentation {
    /// A presentation that shows `text` at `placement` and depicts `semantics`.
    #[must_use]
    pub fn new(text: Option<String>, placement: Option<Placement>, semantics: Vec<PmiId>) -> Self {
        Self {
            form: None,
            text,
            placement,
            anchor: None,
            text_style: None,
            semantics,
            curves: Vec::new(),
            assets: Vec::new(),
        }
    }

    /// The transform of a plane placement.
    #[must_use]
    pub fn at_transform(&self) -> Option<&Transform> {
        match &self.placement {
            Some(Placement::Plane { plane, .. }) => Some(plane),
            _ => None,
        }
    }
}

/// What a presentation shows.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PresentationForm {
    /// A note.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Note,
    /// A symbol.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Symbol,
    /// An image.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Image,
    /// The display of a dimension.
    Dimension(DimensionDisplay),
    /// A balloon.
    Balloon {
        /// The point the balloon indicates, in the placement's frame.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_tip"
        )]
        tip: Option<FiniteVector<2>>,
    },
    /// A leader, from its tip.
    Leader {
        /// The leader's path, from the tip, in the placement's frame.
        path: Vec<FiniteVector<2>>,
    },
    /// A center mark.
    CenterMark {
        /// The mark's radius, in the placement's frame.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_center_radius"
        )]
        radius: Option<NonNegativeLength>,
    },
}

/// How a dimension is drawn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
// `DimensionDisplay` is already the parameter display enum's schema name.
#[cfg_attr(feature = "schema", schemars(rename = "PmiDimensionDisplay"))]
#[serde(deny_unknown_fields)]
pub struct DimensionDisplay {
    /// The format of the number. Its `decimals` is the places shown.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_number_format"
    )]
    pub number_format: Option<NumberFormat>,
    /// Whether the display shows the negative of the value.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_negated"
    )]
    pub negated: Option<bool>,
    /// The directions of the dimension line and the extension lines.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_line_directions"
    )]
    pub line_directions: Option<LineDirections>,
    /// Where the extension lines start, in the placement's frame. At most two.
    pub anchors: Vec<FiniteVector<2>>,
    /// A point of the dimension line or arc, in the placement's frame.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_line_at"
    )]
    pub line_at: Option<FiniteVector<2>>,
}

/// Where a presentation is drawn.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum Placement {
    /// A point in model space, with no stated orientation.
    Point(FinitePoint3),
    /// The annotation's plane, in model space. `plane` is a proper rigid
    /// transform.
    Plane {
        /// The plane's placement.
        plane: Transform,
        /// The point in the plane at which the source places what the
        /// presentation shows.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_at"
        )]
        at: Option<FiniteVector<2>>,
        /// The rotation from the plane's x axis, counterclockwise about its z
        /// axis.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_rotation"
        )]
        rotation: Option<Angle>,
    },
    /// A point on a sheet, view, group, or clip.
    Drawing {
        /// The drawing the point lies on.
        on: DrawingId,
        /// The point at which the source places what the presentation
        /// shows, in that drawing's sheet frame.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_at"
        )]
        at: Option<FiniteVector<2>>,
        /// The rotation from the axes of that drawing's sheet frame.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_rotation"
        )]
        rotation: Option<Angle>,
    },
    /// An offset from another presentation. The frame of this presentation
    /// is the frame in which that one's `at` is, and that one's `rotation`
    /// turns neither the offset nor this presentation.
    Annotation {
        /// The presentation this one is offset from.
        on: PmiId,
        /// The offset from that presentation's `at`, along the axes of the
        /// frame. Where that presentation states no `at`, the offset is from
        /// a point that is not stated.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_at"
        )]
        at: Option<FiniteVector<2>>,
        /// The rotation from the axes of the frame.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_rotation"
        )]
        rotation: Option<Angle>,
    },
}

impl Placement {
    /// A plane placement with no point in the plane and no rotation.
    #[must_use]
    pub fn plane(plane: Transform) -> Self {
        Self::Plane {
            plane,
            at: None,
            rotation: None,
        }
    }
}

/// A point of a text, of a symbol, or of an image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct TextAnchor {
    /// The point along the lines.
    pub horizontal: HorizontalAnchor,
    /// The point across the lines.
    pub vertical: VerticalAnchor,
}

impl TextAnchor {
    /// The centre.
    pub const CENTER: Self = Self {
        horizontal: HorizontalAnchor::Center,
        vertical: VerticalAnchor::Middle,
    };
}

/// A point along the lines of a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum HorizontalAnchor {
    /// The left end.
    Left,
    /// The centre.
    Center,
    /// The right end.
    Right,
}

/// A point across the lines of a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum VerticalAnchor {
    /// The top.
    Top,
    /// The middle of the height.
    Middle,
    /// The baseline of the first line.
    Baseline,
    /// The bottom.
    Bottom,
}

/// The stored size and family of a presentation's text.
///
/// States a height or a font family. A style that states neither does not read.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(extend("minProperties" = 1)))]
#[serde(deny_unknown_fields)]
pub struct TextStyle {
    /// The height of a capital letter: on a drawing in sheet millimetres,
    /// and elsewhere in millimetres of the model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<PositiveLength>,
    /// Stored font family name, without a font substitution.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
}

impl TextStyle {
    /// Whether no size and no family are stated.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.height.is_none() && self.font_family.is_none()
    }
}

/// The read form of a text style. A style that states neither a height nor a font does not read.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TextStyleWire {
    #[serde(default, deserialize_with = "deserialize_text_height")]
    height: Option<PositiveLength>,
    #[serde(default, deserialize_with = "deserialize_font_family")]
    font_family: Option<String>,
}

impl<'de> Deserialize<'de> for TextStyle {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = TextStyleWire::deserialize(deserializer)?;
        if wire.height.is_none() && wire.font_family.is_none() {
            return Err(serde::de::Error::custom(
                "text style states neither a height nor a font",
            ));
        }
        Ok(Self {
            height: wire.height,
            font_family: wire.font_family,
        })
    }
}

/// Semantic or presentation PMI payload.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PmiDefinition {
    /// Datum identification attached to a datum feature.
    Datum {
        /// Datum identifier shown in the feature-control frame.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_identification"
        )]
        identification: Option<cadmpeg_core::text::NonBlankString>,
    },
    /// Ordered collection of datum references.
    DatumSystem {
        /// Ordered datum references.
        references: DatumReferences,
    },
    /// Datum target feature and its geometric form.
    DatumTarget {
        /// Geometric form of the target feature.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_target_form"
        )]
        form: Option<DatumTargetForm>,
        /// Target identifier shown with the datum target.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_identification"
        )]
        identification: Option<cadmpeg_core::text::NonBlankString>,
        /// The datum that the target establishes, with other targets or alone.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_target_datum"
        )]
        datum: Option<PmiId>,
        /// The center of the target and its axes, in the coordinates of the
        /// context definition: a proper rigid transform. The z axis is normal
        /// to the surface. The axes of a point carry no meaning. The context
        /// definition is the one that the targets name, or the only one of the
        /// document.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_target_placement"
        )]
        placement: Option<Transform>,
        /// That the target moves. Absent where the source does not state it.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_target_movable"
        )]
        movable: Option<Movable>,
        /// The faces, edges, curves, or points that give the region of the
        /// target. The annotation's targets are the feature on which it lies.
        basis: Vec<InstanceTarget<PmiTarget>>,
    },
    /// Geometric tolerance, zone units, modifiers, and optional datum system.
    GeometricTolerance {
        /// Tolerance characteristic.
        tolerance: GeometricToleranceKind,
        /// Tolerance-zone magnitude.
        magnitude: PmiMagnitude,
        /// Explicit tolerance-zone unit size.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_defined_unit"
        )]
        defined_unit: Option<PmiValue>,
        /// AP242 area-unit shape name, or `codec:name` for another source value.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_defined_area_unit"
        )]
        defined_area_unit: Option<String>,
        /// Second unit for rectangular, cylindrical, or spherical zones.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_defined_area_second_unit"
        )]
        defined_area_second_unit: Option<PmiValue>,
        /// Referenced datum-system annotation.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_datum_system"
        )]
        datum_system: Option<PmiId>,
        /// AP242 tolerance modifier names, `all_around`, or `codec:name`.
        modifiers: Vec<String>,
        /// The offset of an unequally disposed zone from the true profile,
        /// positive toward the outside of the material.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_displacement"
        )]
        displacement: Option<Length>,
        /// The largest value a tolerance with a material-condition modifier
        /// may take.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_maximum_upper"
        )]
        maximum_upper: Option<PositiveLength>,
        /// The segment above this one in a composite tolerance frame.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_composite_of"
        )]
        composite_of: Option<PmiId>,
        /// The forms of the tolerance zone, in source order.
        zones: Vec<ToleranceZone>,
    },
    /// Size or location dimension with optional plus/minus limits.
    Dimension(PmiDimension),
    /// Graphical annotation retained independently of semantic PMI.
    Presentation(Presentation),
}

/// One document-level PMI annotation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PmiAnnotation {
    /// Stable annotation identity.
    pub id: PmiId,
    /// Display or source name.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_name"
    )]
    pub name: Option<String>,
    /// Whether the source explicitly displays this annotation occurrence.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_visible"
    )]
    pub visible: Option<bool>,
    /// Qualified model objects, each in the placed instance and the state
    /// that hold it.
    pub targets: Vec<InstanceTarget<PmiTarget>>,
    /// The source links this annotation to members that are not stated.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_unstated"
    )]
    pub unstated: Option<crate::topology::Unstated>,
    /// Semantic or graphical payload.
    pub definition: PmiDefinition,
    /// The native record that supplies the annotation.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_native_ref"
    )]
    pub native_ref: Option<String>,
    /// Source facts whose meaning is not established, and typed facts whose
    /// carrier is unread.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub native_options: NativeOptions,
    /// Source facts with no design meaning.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub source_settings: NativeOptions,
}

impl PmiAnnotation {
    /// An annotation with no name, visibility, native record, or native
    /// values.
    #[must_use]
    pub fn new(
        id: PmiId,
        targets: Vec<InstanceTarget<PmiTarget>>,
        definition: PmiDefinition,
    ) -> Self {
        Self {
            id,
            name: None,
            visible: None,
            targets,
            unstated: None,
            definition,
            native_ref: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        }
    }
}

#[cfg(test)]
mod tests;

// Each optional key below names itself in whatever it refuses.
cadmpeg_core::named_optional_field!(deserialize_common_group, u32, "common_group");
cadmpeg_core::named_optional_field!(deserialize_defined_unit, PmiValue, "defined_unit");
cadmpeg_core::named_optional_field!(deserialize_defined_area_unit, String, "defined_area_unit");
cadmpeg_core::named_optional_field!(
    deserialize_defined_area_second_unit,
    PmiValue,
    "defined_area_second_unit"
);
cadmpeg_core::named_optional_field!(deserialize_datum_system, PmiId, "datum_system");
cadmpeg_core::named_optional_field!(deserialize_displacement, Length, "displacement");
cadmpeg_core::named_optional_field!(deserialize_maximum_upper, PositiveLength, "maximum_upper");
cadmpeg_core::named_optional_field!(deserialize_composite_of, PmiId, "composite_of");
cadmpeg_core::named_optional_field!(
    deserialize_identification,
    cadmpeg_core::text::NonBlankString,
    "identification"
);
cadmpeg_core::named_optional_field!(deserialize_target_form, DatumTargetForm, "form");
cadmpeg_core::named_optional_field!(deserialize_target_length, PositiveLength, "length");
cadmpeg_core::named_optional_field!(deserialize_target_width, PositiveLength, "width");
cadmpeg_core::named_optional_field!(deserialize_target_diameter, PositiveLength, "diameter");
cadmpeg_core::named_optional_field!(deserialize_target_datum, PmiId, "datum");
cadmpeg_core::named_optional_field!(deserialize_target_placement, Transform, "placement");
cadmpeg_core::named_optional_field!(deserialize_target_movable, Movable, "movable");
cadmpeg_core::named_optional_field!(deserialize_movement, NonzeroVector<3>, "direction");
cadmpeg_core::named_optional_field!(deserialize_unstated, crate::topology::Unstated, "unstated");
cadmpeg_core::named_optional_field!(deserialize_measured, MeasuredIn, "measured");
cadmpeg_core::named_optional_field!(deserialize_along, MeasuredAlong, "along");
cadmpeg_core::named_optional_field!(
    deserialize_angle_selection,
    AngleSelection,
    "angle_selection"
);
cadmpeg_core::named_optional_field!(deserialize_first_side, NonZeroU32, "first_side");
cadmpeg_core::named_optional_field!(deserialize_nominal, Dimension<PmiValue>, "nominal");
cadmpeg_core::named_optional_field!(deserialize_tolerance, Tolerance, "tolerance");
cadmpeg_core::named_optional_field!(deserialize_decimals, u8, "decimals");
cadmpeg_core::named_optional_field!(deserialize_fit_source, FitStandard, "source");
cadmpeg_core::named_optional_field!(deserialize_native_ref, String, "native_ref");
cadmpeg_core::named_optional_field!(deserialize_text, String, "text");
cadmpeg_core::named_optional_field!(deserialize_placement, Placement, "placement");
cadmpeg_core::named_optional_field!(deserialize_name, String, "name");
cadmpeg_core::named_optional_field!(deserialize_visible, bool, "visible");
cadmpeg_core::named_optional_field!(deserialize_view_element, ViewElementRef, "element");
cadmpeg_core::named_optional_field!(deserialize_holes_excluded, bool, "holes_excluded");
cadmpeg_core::named_optional_field!(deserialize_form, PresentationForm, "form");
cadmpeg_core::named_optional_field!(deserialize_anchor, TextAnchor, "anchor");
cadmpeg_core::named_optional_field!(deserialize_text_style, TextStyle, "text_style");
cadmpeg_core::named_optional_field!(deserialize_number_format, NumberFormat, "number_format");
cadmpeg_core::named_optional_field!(deserialize_negated, bool, "negated");
cadmpeg_core::named_optional_field!(
    deserialize_line_directions,
    LineDirections,
    "line_directions"
);
cadmpeg_core::named_optional_field!(deserialize_line_at, FiniteVector<2>, "line_at");
cadmpeg_core::named_optional_field!(deserialize_tip, FiniteVector<2>, "tip");
cadmpeg_core::named_optional_field!(deserialize_center_radius, NonNegativeLength, "radius");
cadmpeg_core::named_optional_field!(deserialize_at, FiniteVector<2>, "at");
cadmpeg_core::named_optional_field!(deserialize_rotation, Angle, "rotation");
cadmpeg_core::named_optional_field!(deserialize_text_height, PositiveLength, "height");
cadmpeg_core::named_optional_field!(deserialize_font_family, String, "font_family");

mod identity_rewrite;

mod serialization;
