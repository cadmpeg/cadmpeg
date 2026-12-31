// SPDX-License-Identifier: Apache-2.0
//! Named views that a source saves: cameras and section planes.
//!
//! Coordinates are millimetres. A view states no display style: visibility and
//! appearance have records of their own.

#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ids::{Identity, ProductDefinitionId, SavedViewId};
use crate::scalar::{FinitePoint3, UnitVector3};
use crate::scalar::{InteriorAngle, PositiveLength};

/// A named view that the source keeps: a camera, a section, or both.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct SavedView {
    /// Globally unique view identity.
    pub id: SavedViewId,
    /// The product definition whose coordinates the view uses. `None` for
    /// the document's own.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_definition"
    )]
    pub definition: Option<ProductDefinitionId>,
    /// Name stored in the source.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_name"
    )]
    pub name: Option<String>,
    /// Whether the view is the one that the source opens or returns to.
    pub home: bool,
    /// The camera. `None` leaves the camera as it is.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_camera"
    )]
    pub camera: Option<ViewCamera>,
    /// The section. `None` leaves the section as it is.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_section"
    )]
    pub section: Option<ViewSection>,
    /// Format-native record supplying the view.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_native_ref"
    )]
    pub native_ref: Option<Identity>,
}

entity_schema!(SavedView, SavedView);

/// A camera at a point, looking at another.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct ViewCamera {
    /// Position of the eye in millimetres.
    pub eye: FinitePoint3,
    /// Point that the camera looks at, and that it orbits.
    pub target: FinitePoint3,
    /// Upward direction of the image, normal to the line of sight.
    pub up: UnitVector3,
    /// Projection.
    pub projection: ViewProjection,
}

/// The projection of a camera.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum ViewProjection {
    /// A perspective projection.
    Perspective {
        /// Angle that the height of the image subtends, in radians.
        field_of_view: InteriorAngle,
    },
    /// A parallel projection.
    Orthographic {
        /// Height of the image in model millimetres.
        height: PositiveLength,
    },
}

/// Cutting planes that hide part of the model in a view. They change no
/// geometry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct ViewSection {
    /// Planes, each of which hides its own part.
    pub planes: Vec<SectionPlane>,
    /// Whether the cut faces are hatched.
    pub hatched: bool,
}

/// One cutting plane of a view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct SectionPlane {
    /// Point on the plane.
    pub origin: FinitePoint3,
    /// Unit normal, which points to the hidden side.
    pub normal: UnitVector3,
    /// Whether the plane cuts.
    pub active: bool,
    /// Thickness of the slab about the plane that stays visible, with both
    /// sides hidden. `None` hides only the side that the normal points to.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_thickness"
    )]
    pub thickness: Option<PositiveLength>,
}

cadmpeg_core::named_optional_field!(deserialize_camera<T>, T, "camera");
cadmpeg_core::named_optional_field!(deserialize_definition<T>, T, "definition");
cadmpeg_core::named_optional_field!(deserialize_name<T>, T, "name");
cadmpeg_core::named_optional_field!(deserialize_native_ref<T>, T, "native_ref");
cadmpeg_core::named_optional_field!(deserialize_section<T>, T, "section");
cadmpeg_core::named_optional_field!(deserialize_thickness<T>, T, "thickness");
