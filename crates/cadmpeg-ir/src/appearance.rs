// SPDX-License-Identifier: Apache-2.0
//! Material and visual-appearance assets plus topology bindings.

use crate::design::configuration::AppearancePrecedence;
use std::collections::BTreeMap;

#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ids::{AppearanceBindingId, AppearanceId, BodyId, EdgeId, FaceId, Identity, VertexId};
use crate::references::InstanceTarget;
use crate::scalar::{Angle, FiniteReal, Length};
use crate::topology::Color;
use cadmpeg_core::text::NonBlankString;

/// A decoded appearance/material asset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct Appearance {
    /// Stable arena id.
    pub id: AppearanceId,
    /// Display/preset name stored in the source, when present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_name"
    )]
    pub name: Option<String>,
    /// Asset GUID stored in the Protein record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_asset_guid"
    )]
    pub asset_guid: Option<String>,
    /// External library holding the preset named by `name`: a GUID for a shipped
    /// library, a path for a user library.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_library_id"
    )]
    pub library_id: Option<String>,
    /// Visual asset GUID stored in the source, when present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_visual_guid"
    )]
    pub visual_guid: Option<String>,
    /// Physical-material token stored in the source, when present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_physical_token"
    )]
    pub physical_token: Option<String>,
    /// Source schema family, such as `GenericSchema` or `PrismOpaqueSchema`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_schema"
    )]
    pub schema: Option<String>,
    /// Source material classification, when stored in the asset catalog.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_category"
    )]
    pub category: Option<String>,
    /// Resolved diffuse/albedo color.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_base_color"
    )]
    pub base_color: Option<Color>,
    /// Additional byte-decoded shader scalars keyed by schema property name.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    #[cfg_attr(feature = "schema", schemars(with = "BTreeMap<NonBlankString, f64>"))]
    pub properties: BTreeMap<NonBlankString, FiniteReal>,
    /// Texture assets connected to shader input slots.
    pub textures: Vec<TextureRef>,
}

entity_schema!(Appearance, Appearance);

impl Appearance {
    /// Stores `{channel}.{r,g,b[,a]}` scalars in `properties` for each present
    /// finite value in `components` without overwriting existing entries.
    /// Returns `false` if any present component fails to insert (non-finite or
    /// blank channel name).
    pub fn set_channel(
        properties: &mut BTreeMap<NonBlankString, FiniteReal>,
        channel: &str,
        components: &[Option<f64>],
    ) -> bool {
        let mut ok = true;
        for (suffix, value) in ["r", "g", "b", "a"].into_iter().zip(components) {
            let Some(value) = *value else {
                continue;
            };
            match (
                NonBlankString::new(format!("{channel}.{suffix}")),
                FiniteReal::new(value),
            ) {
                (Some(key), Some(real)) => {
                    properties.entry(key).or_insert(real);
                }
                _ => ok = false,
            }
        }
        ok
    }
}

impl Appearance {
    /// The appearance `id` that states nothing yet.
    #[must_use]
    pub fn new(id: AppearanceId) -> Self {
        Self {
            id,
            name: None,
            asset_guid: None,
            library_id: None,
            visual_guid: None,
            physical_token: None,
            schema: None,
            category: None,
            base_color: None,
            properties: BTreeMap::new(),
            textures: Vec::new(),
        }
    }

    /// The appearance `id` of a source that states a color alone, under the
    /// name `schema` of the source's form of it.
    #[must_use]
    pub fn of_color(id: AppearanceId, schema: impl Into<String>, color: Color) -> Self {
        Self {
            schema: Some(schema.into()),
            base_color: Some(color),
            ..Self::new(id)
        }
    }
}

/// The source identity of one texture asset.
///
/// A GUID and a document asset id are different facts. The arm says which
/// one the file stated.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, cadmpeg_derive::DeserializeTagged,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::Identities)]
pub enum TextureAssetId {
    /// The source texture asset's GUID.
    Guid(NonBlankString),
    /// The id of the texture's record in the document's assets.
    Asset(crate::assets::AssetId),
}

/// One texture asset connected to an appearance shader slot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct TextureRef {
    /// Source texture asset GUID, or the id of its record in the document assets.
    pub asset_guid: TextureAssetId,
    /// Shader property receiving this texture, such as `generic_diffuse`.
    pub slot: String,
    /// Texture schema family, such as `UnifiedBitmapSchema`.
    pub schema: String,
    /// Ordered library resource paths stored by the texture asset.
    pub paths: Vec<String>,
    /// External asset-library URN, when present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_urn"
    )]
    pub urn: Option<String>,
    /// Two-dimensional texture-coordinate mapping.
    pub mapping: TextureMap2d,
    /// Bump/normal interpretation for a bump texture.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_bump"
    )]
    pub bump: Option<BumpMap>,
}

/// Projects the 2×2 linear map with columns `u_col` and `v_col` onto
/// `R(rotation) · diag(u_scale, v_scale)` using area-preserving QR
/// decomposition (`v_scale = det / u_scale`).
///
/// Returns `([u_scale, v_scale], rotation_radians, exact)` where `exact` is
/// true when the columns are orthogonal within `shear_tolerance` relative to
/// their lengths (or either column is zero).
#[must_use]
pub fn decompose_uv_linear(
    u_col: [f64; 2],
    v_col: [f64; 2],
    shear_tolerance: f64,
) -> ([f64; 2], f64, bool) {
    use crate::math::portable::Portable;

    let [u0, u1] = u_col;
    let [v0, v1] = v_col;
    let u_scale = u0.portable_hypot(u1);
    let v_mag = v0.portable_hypot(v1);
    let det = u0 * v1 - u1 * v0;
    let v_scale = if u_scale == 0.0 { 0.0 } else { det / u_scale };
    let rotation = u1.portable_atan2(u0);
    let dot = u0 * v0 + u1 * v1;
    let exact = u_scale == 0.0 || v_mag == 0.0 || dot.abs() <= shear_tolerance * u_scale * v_mag;
    ([u_scale, v_scale], rotation, exact)
}

/// Neutral two-dimensional texture-coordinate mapping.
///
/// A texture is read at `offset + R(rotation) · (scale ⊙ (u, v))`, where
/// `(u, v)` are the texture coordinates and `R` rotates them counterclockwise.
/// A control that is absent is not stated.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct TextureMap2d {
    /// Source mapping channel.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_map_channel"
    )]
    pub map_channel: Option<u32>,
    /// Source UVW mapping mode.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_uvw_source"
    )]
    pub uvw_source: Option<u32>,
    /// U-coordinate offset.
    #[cfg_attr(feature = "schema", schemars(with = "Option<f64>"))]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_u_offset"
    )]
    pub u_offset: Option<FiniteReal>,
    /// V-coordinate offset.
    #[cfg_attr(feature = "schema", schemars(with = "Option<f64>"))]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_v_offset"
    )]
    pub v_offset: Option<FiniteReal>,
    /// U-coordinate scale.
    #[cfg_attr(feature = "schema", schemars(with = "Option<f64>"))]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_u_scale"
    )]
    pub u_scale: Option<FiniteReal>,
    /// V-coordinate scale.
    #[cfg_attr(feature = "schema", schemars(with = "Option<f64>"))]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_v_scale"
    )]
    pub v_scale: Option<FiniteReal>,
    /// Counterclockwise rotation of the coordinates in radians.
    #[cfg_attr(feature = "schema", schemars(with = "Option<f64>"))]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_rotation"
    )]
    pub rotation: Option<Angle>,
    /// Whether the texture repeats along U.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_repeat_u"
    )]
    pub repeat_u: Option<bool>,
    /// Whether the texture repeats along V.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_repeat_v"
    )]
    pub repeat_v: Option<bool>,
    /// Real-world X offset in millimetres.
    #[cfg_attr(feature = "schema", schemars(with = "Option<f64>"))]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_real_world_offset_x"
    )]
    pub real_world_offset_x: Option<Length>,
    /// Real-world Y offset in millimetres.
    #[cfg_attr(feature = "schema", schemars(with = "Option<f64>"))]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_real_world_offset_y"
    )]
    pub real_world_offset_y: Option<Length>,
    /// Real-world X scale in millimetres.
    #[cfg_attr(feature = "schema", schemars(with = "Option<f64>"))]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_real_world_scale_x"
    )]
    pub real_world_scale_x: Option<Length>,
    /// Real-world Y scale in millimetres.
    #[cfg_attr(feature = "schema", schemars(with = "Option<f64>"))]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_real_world_scale_y"
    )]
    pub real_world_scale_y: Option<Length>,
    /// The tessellation texture-coordinate set the mapping reads, by name;
    /// `None` reads the source's default set.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_coordinates"
    )]
    pub coordinates: Option<NonBlankString>,
}

/// Bump-map interpretation and amplitudes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct BumpMap {
    /// Whether the bitmap stores tangent-space normals instead of heights.
    /// Absent when the source does not state which.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_normal_map"
    )]
    pub normal_map: Option<bool>,
    /// Height-map depth in millimetres.
    #[cfg_attr(feature = "schema", schemars(with = "Option<f64>"))]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_depth"
    )]
    pub depth: Option<Length>,
    /// Unitless normal-map amplitude.
    #[cfg_attr(feature = "schema", schemars(with = "Option<f64>"))]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_normal_scale"
    )]
    pub normal_scale: Option<FiniteReal>,
}

/// A topology entity which receives an appearance.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, cadmpeg_derive::DeserializeTagged,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum AppearanceTarget {
    /// Whole-body appearance.
    Body(BodyId),
    /// Appearance of an occurrence.
    Occurrence(crate::ids::OccurrenceId),
    /// Appearance of a product definition as a whole, below what the
    /// definition states on its entities.
    Definition(crate::ids::ProductDefinitionId),
    /// Per-face appearance override.
    Face(FaceId),
    /// Per-edge line appearance.
    Edge(EdgeId),
    /// Per-vertex point appearance.
    Vertex(VertexId),
    /// Standalone surface geometry appearance.
    Surface(crate::ids::SurfaceId),
    /// Standalone curve geometry appearance.
    Curve(crate::ids::CurveId),
    /// Standalone point geometry appearance.
    Point(crate::ids::PointId),
    /// Tessellated geometry appearance.
    Tessellation(crate::ids::TessellationId),
    /// Appearance of one triangle group of a tessellation.
    TriangleGroup {
        /// The tessellation.
        tessellation: crate::ids::TessellationId,
        /// The `source_id` of the group.
        group: String,
    },
    /// Appearance of a neutral record that no other arm names: the field
    /// name of its arena in the model, the design, or the topology, and its
    /// id.
    Record {
        /// The arena's field name.
        arena: NonBlankString,
        /// The record's id.
        id: crate::ids::Identity,
    },
    /// An object the source assigns the appearance to that the decoder did
    /// not join to a record of the document. The binding's
    /// `source_entity_id` or `native_ref` states what the decoder read of it.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Unresolved,
}

impl AppearanceTarget {
    /// The id of the record the target names, or `None` where it is
    /// unresolved.
    #[must_use]
    pub fn record_id(&self) -> Option<&str> {
        match self {
            Self::Body(id) => Some(id.as_str()),
            Self::Occurrence(id) => Some(id.as_str()),
            Self::Definition(id) => Some(id.as_str()),
            Self::Face(id) => Some(id.as_str()),
            Self::Edge(id) => Some(id.as_str()),
            Self::Vertex(id) => Some(id.as_str()),
            Self::Surface(id) => Some(id.as_str()),
            Self::Curve(id) => Some(id.as_str()),
            Self::Point(id) => Some(id.as_str()),
            Self::Tessellation(id)
            | Self::TriangleGroup {
                tessellation: id, ..
            } => Some(id.as_str()),
            Self::Record { id, .. } => Some(id.as_str()),
            Self::Unresolved => None,
        }
    }
}

/// An explicit appearance assignment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct AppearanceBinding {
    /// Globally unique deterministic assignment identity.
    pub id: AppearanceBindingId,
    /// The assigned entity, in the placed instance and the state that hold
    /// it.
    pub target: InstanceTarget<AppearanceTarget>,
    /// Referenced appearance asset.
    pub appearance: AppearanceId,
    /// How the binding stands against what the definitions inside the one
    /// that states it state for the entities under its target.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_precedence"
    )]
    pub precedence: Option<AppearancePrecedence>,
    /// The source's own identity of the object the appearance is assigned to.
    /// It is not the id of a native record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_entity_id"
    )]
    pub source_entity_id: Option<String>,
    /// Whether this presentation binding is visible; `None` means that the
    /// source does not provide an explicit binding-level visibility value.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_visible"
    )]
    pub visible: Option<bool>,
    /// ACT change-version channel GUIDs for this assigned entity.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub channels: BTreeMap<NonBlankString, String>,
    /// The native record this binding was projected from.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_native_ref"
    )]
    pub native_ref: Option<Identity>,
}

entity_schema!(AppearanceBinding, AppearanceBinding);

impl AppearanceBinding {
    /// The assignment `id` of `appearance` to `target` that states nothing
    /// else.
    #[must_use]
    pub fn new(
        id: AppearanceBindingId,
        target: impl Into<InstanceTarget<AppearanceTarget>>,
        appearance: AppearanceId,
    ) -> Self {
        Self {
            id,
            target: target.into(),
            appearance,
            precedence: None,
            source_entity_id: None,
            visible: None,
            channels: BTreeMap::new(),
            native_ref: None,
        }
    }
}

impl crate::nodes::Entity for AppearanceTarget {
    fn topology(&self) -> Option<(&str, &str)> {
        match self {
            Self::Body(id) => Some(("bodies", id.as_str())),
            Self::Face(id) => Some(("faces", id.as_str())),
            Self::Edge(id) => Some(("edges", id.as_str())),
            Self::Vertex(id) => Some(("vertices", id.as_str())),
            Self::Surface(id) => Some(("surfaces", id.as_str())),
            Self::Curve(id) => Some(("curves", id.as_str())),
            Self::Point(id) => Some(("points", id.as_str())),
            Self::Record { arena, id } => Some((arena.as_str(), id.as_str())),
            Self::Occurrence(_)
            | Self::Definition(_)
            | Self::Tessellation(_)
            | Self::TriangleGroup { .. }
            | Self::Unresolved => None,
        }
    }
}

#[cfg(test)]
mod tests;

cadmpeg_core::named_optional_field!(deserialize_name, String, "name");
cadmpeg_core::named_optional_field!(deserialize_asset_guid, String, "asset_guid");
cadmpeg_core::named_optional_field!(deserialize_library_id, String, "library_id");
cadmpeg_core::named_optional_field!(deserialize_visual_guid, String, "visual_guid");
cadmpeg_core::named_optional_field!(deserialize_physical_token, String, "physical_token");
cadmpeg_core::named_optional_field!(deserialize_schema, String, "schema");
cadmpeg_core::named_optional_field!(deserialize_category, String, "category");
cadmpeg_core::named_optional_field!(deserialize_base_color, Color, "base_color");
cadmpeg_core::named_optional_field!(deserialize_urn, String, "urn");
cadmpeg_core::named_optional_field!(deserialize_bump, BumpMap, "bump");
cadmpeg_core::named_optional_field!(deserialize_normal_map, bool, "normal_map");
cadmpeg_core::named_optional_field!(deserialize_coordinates, NonBlankString, "coordinates");
cadmpeg_core::named_optional_field!(deserialize_precedence, AppearancePrecedence, "precedence");
cadmpeg_core::named_optional_field!(deserialize_source_entity_id, String, "source_entity_id");
cadmpeg_core::named_optional_field!(deserialize_visible, bool, "visible");
cadmpeg_core::named_optional_field!(deserialize_native_ref, Identity, "native_ref");

cadmpeg_core::named_optional_field!(deserialize_u_offset, FiniteReal, "u_offset");
cadmpeg_core::named_optional_field!(deserialize_v_offset, FiniteReal, "v_offset");
cadmpeg_core::named_optional_field!(deserialize_u_scale, FiniteReal, "u_scale");
cadmpeg_core::named_optional_field!(deserialize_v_scale, FiniteReal, "v_scale");
cadmpeg_core::named_optional_field!(deserialize_rotation, Angle, "rotation");
cadmpeg_core::named_optional_field!(deserialize_repeat_u, bool, "repeat_u");
cadmpeg_core::named_optional_field!(deserialize_repeat_v, bool, "repeat_v");
cadmpeg_core::named_optional_field!(deserialize_map_channel, u32, "map_channel");
cadmpeg_core::named_optional_field!(deserialize_uvw_source, u32, "uvw_source");
cadmpeg_core::named_optional_field!(
    deserialize_real_world_offset_x,
    Length,
    "real_world_offset_x"
);
cadmpeg_core::named_optional_field!(
    deserialize_real_world_offset_y,
    Length,
    "real_world_offset_y"
);
cadmpeg_core::named_optional_field!(deserialize_real_world_scale_x, Length, "real_world_scale_x");
cadmpeg_core::named_optional_field!(deserialize_real_world_scale_y, Length, "real_world_scale_y");
cadmpeg_core::named_optional_field!(deserialize_depth, Length, "depth");
cadmpeg_core::named_optional_field!(deserialize_normal_scale, FiniteReal, "normal_scale");
