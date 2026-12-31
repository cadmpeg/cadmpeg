// SPDX-License-Identifier: Apache-2.0
//! Cable routes.

use cadmpeg_core::text::NonBlankString;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::ids::CableRouteId;
use super::options::NativeOptions;
use super::selection::OccurrencePath;
use crate::ids::{Identity, ProductDefinitionId};
use crate::scalar::PositiveLength;
use crate::scalar::{FinitePoint3, UnitVector3};

/// A cable, wire, or hose led through points of placed parts. It follows the
/// parts as they move.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct CableRoute {
    /// The route's identity.
    pub id: CableRouteId,
    /// The product definition whose scope holds the route.
    pub scope: ProductDefinitionId,
    /// The route's name.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_name"
    )]
    pub name: Option<NonBlankString>,
    /// The cable's cross-section.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_section"
    )]
    pub section: Option<CableSection>,
    /// The points the cable passes, from its first end to its last.
    pub anchors: Vec<RouteAnchor>,
    /// The cable's length between each two consecutive anchors. Empty where
    /// the route is a path and holds no length.
    pub span_lengths: Vec<PositiveLength>,
    /// The shape the user accepted for the placement the parts then had.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_installed"
    )]
    pub installed: Option<InstalledCable>,
    /// Source options whose effect is not established.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub native_options: NativeOptions,
    /// Source options that select how the source computes or shows the
    /// result.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub source_settings: NativeOptions,
    /// The source's own reference to the record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_native_ref"
    )]
    pub native_ref: Option<Identity>,
}

arena_record!(CableRoute, DesignCableRoute, id);

/// The cross-section of a cable.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum CableSection {
    /// A round cable.
    Round {
        /// The outside diameter.
        diameter: PositiveLength,
    },
    /// A flat cable, which bends over its face.
    Ribbon {
        /// The width across the face.
        width: PositiveLength,
        /// The thickness through the face.
        thickness: PositiveLength,
    },
}

/// One point of a cable route. Its coordinates are those of the definition
/// that `path` reaches from the scope's definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct RouteAnchor {
    /// The placed part that carries the point, outermost occurrence first.
    /// Empty for the scope's own definition.
    pub path: OccurrencePath,
    /// The point.
    pub point: FinitePoint3,
    /// The smallest bend radius at the point.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_bend_radius"
    )]
    pub bend_radius: Option<PositiveLength>,
    /// Whether the cable may pass the corner at its bend radius and not
    /// through the point.
    pub rounded: bool,
    /// Whether the cable slides through the point, so that length moves
    /// between the spans beside it.
    pub sliding: bool,
    /// The cable's direction at the point, from the first anchor towards
    /// the last.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_direction"
    )]
    pub direction: Option<UnitVector3>,
    /// The normal of a ribbon's face at the point.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_face_normal"
    )]
    pub face_normal: Option<UnitVector3>,
    /// Source options whose effect is not established.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub native_options: NativeOptions,
}

/// A cable's shape in the coordinates of the scope's definition, at one
/// placement of the parts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct InstalledCable {
    /// The centreline between each two consecutive anchors.
    pub spans: Vec<CableSpan>,
    /// Where each anchor then was.
    pub anchors: Vec<FinitePoint3>,
    /// The direction that each anchor then stated. Empty where none did.
    pub directions: Vec<Option<UnitVector3>>,
}

/// The centreline of one span of a cable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct CableSpan {
    /// The span's length.
    pub length: PositiveLength,
    /// The points of the centreline.
    pub points: Vec<FinitePoint3>,
}

cadmpeg_core::named_optional_field!(deserialize_bend_radius<T>, T, "bend_radius");
cadmpeg_core::named_optional_field!(deserialize_direction<T>, T, "direction");
cadmpeg_core::named_optional_field!(deserialize_face_normal<T>, T, "face_normal");
cadmpeg_core::named_optional_field!(deserialize_installed<T>, T, "installed");
cadmpeg_core::named_optional_field!(deserialize_name<T>, T, "name");
cadmpeg_core::named_optional_field!(deserialize_native_ref<T>, T, "native_ref");
cadmpeg_core::named_optional_field!(deserialize_section<T>, T, "section");
