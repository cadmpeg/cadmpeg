// SPDX-License-Identifier: Apache-2.0
//! Neutral projection of Protein texture assets and material property names.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::collections::{insert_first, FirstStated};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, BumpMap, TextureAssetId, TextureMap2d, TextureRef};
use cadmpeg_ir::ids::AppearanceId;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use crate::property::PropertyValue;
use crate::DecodedRecord;

/// The appearances of one Protein library.
#[derive(Default)]
pub struct AppearanceCatalog {
    /// One appearance for each record that is not a texture, in record order.
    pub appearances: Vec<Appearance>,
    /// GUIDs that name textures that differ, sorted. An appearance refers to the
    /// first of them.
    pub ambiguous_textures: Vec<String>,
    /// GUIDs of the assets that state a transparency outside the unit
    /// interval. Their base colour keeps the alpha of its colour member.
    pub invalid_transparencies: Vec<String>,
    /// Records whose base colour has an alpha outside 0 to 1. The colour is
    /// kept opaque.
    pub refused_alphas: Vec<String>,
    /// Distances of textures whose unit has no length conversion. No
    /// appearance refers to these textures.
    pub untyped_distances: usize,
    /// Texture GUIDs whose properties contribute to `untyped_distances`, in record order.
    pub untyped_distance_textures: Vec<String>,
    /// The connections of appearances that give no texture, counted by the
    /// schema of the record that they name, or by `None` where no record
    /// has the GUID.
    pub unresolved_textures: BTreeMap<Option<String>, usize>,
}

impl AppearanceCatalog {
    /// One message for each cause that keeps connections from giving a texture.
    pub fn unresolved_texture_messages(&self) -> impl Iterator<Item = String> + '_ {
        self.unresolved_textures.iter().map(|(schema, count)| match schema {
            Some(schema) => format!(
                "{count} Protein texture connection(s) name an asset of schema {schema}, which is not read as a texture, and were omitted"
            ),
            None => format!(
                "{count} Protein texture connection(s) name no readable asset and were omitted"
            ),
        })
    }
}

/// Turns the records of a Protein library into appearances and connects each
/// appearance to its textures. `identity` gives the identity of an appearance
/// before it is built; it receives the key that `records` pairs with a record.
pub fn appearance_catalog<'r, K>(
    records: impl Iterator<Item = (K, &'r DecodedRecord)> + Clone,
    mut identity: impl FnMut(K, &DecodedRecord) -> Result<AppearanceId, CodecError>,
) -> Result<AppearanceCatalog, CodecError> {
    let mut catalog = AppearanceCatalog::default();
    let mut textures = HashMap::<&str, FirstStated<TextureAsset>>::new();
    let mut schemas = HashMap::<&str, &str>::new();
    for (_, record) in records.clone() {
        schemas.entry(&record.guid).or_insert(&record.schema);
        let texture = match texture_asset(record)? {
            TextureAssetResult::NotTexture => continue,
            TextureAssetResult::Usable {
                texture,
                untyped_distances,
            } => {
                if untyped_distances != 0 {
                    catalog.untyped_distances = catalog
                        .untyped_distances
                        .checked_add(untyped_distances)
                        .ok_or_else(|| {
                            CodecError::malformed("Protein untyped distance count overflow")
                        })?;
                    catalog.untyped_distance_textures.push(record.guid.clone());
                }
                *texture
            }
        };
        insert_first(&mut textures, record.guid.as_str(), texture);
    }
    catalog.ambiguous_textures = textures
        .iter()
        .filter(|(_, texture)| texture.contested)
        .map(|(guid, _)| (*guid).to_owned())
        .collect();
    catalog.ambiguous_textures.sort_unstable();
    for (key, record) in records.filter(|(_, record)| !is_texture_schema(&record.schema)) {
        let id = identity(key, record)?;
        let mut properties = BTreeMap::new();
        let mut connected = Vec::new();
        for (slot, property) in &record.properties {
            if let Some(value) = property.value().and_then(PropertyValue::float_value) {
                properties.insert(neutral_property_name(slot).to_owned(), value);
            }
            // The connections of a physical material name its aspects.
            if is_physical_schema(&record.schema) {
                continue;
            }
            for guid in property.connections() {
                match textures.get(guid.as_str()) {
                    Some(texture) => connected.push(texture.value.to_ref(slot)?),
                    None => {
                        let schema = schemas
                            .get(guid.as_str())
                            .map(|schema| (*schema).to_owned());
                        let unresolved = catalog.unresolved_textures.entry(schema).or_default();
                        *unresolved = unresolved.checked_add(1).ok_or_else(|| {
                            CodecError::malformed("Protein unresolved texture count overflow")
                        })?;
                    }
                }
            }
        }
        connected.sort_by(|left, right| {
            left.slot
                .cmp(&right.slot)
                .then_with(|| left.asset_guid.cmp(&right.asset_guid))
        });
        let mut base_color = base_color_property(record)
            .and_then(|id| color(record, id))
            .map(|(color, alpha_refused)| {
                if alpha_refused {
                    catalog.refused_alphas.push(record.guid.clone());
                }
                color
            });
        match transparency(record) {
            Ok(None) => {}
            Ok(Some(transparency)) => {
                base_color = base_color
                    .and_then(|color| color.with_alpha(transparency))
                    .map(Color::invert_alpha);
            }
            Err(InvalidTransparency) if base_color.is_some() => {
                catalog.invalid_transparencies.push(record.guid.clone());
            }
            Err(InvalidTransparency) => {}
        }
        catalog.appearances.push(Appearance {
            name: Some(record.base.clone()),
            asset_guid: Some(record.guid.clone()),
            library_id: library_id(&record.asset_lib_id),
            visual_guid: (!is_physical_schema(&record.schema)).then(|| record.guid.clone()),
            schema: Some(record.schema.clone()),
            base_color,
            properties: cadmpeg_core::text::named_entries(&id, properties)?,
            textures: connected,
            ..Appearance::new(id)
        });
    }
    Ok(catalog)
}

/// The library identifier of a record that names no library.
pub const NO_ASSET_LIB_ID: &str = "00000000-0000-0000-0000-000000000000";

/// The library that a record names: a library GUID or a library path.
#[must_use]
pub fn library_id(asset_lib_id: &str) -> Option<String> {
    (!asset_lib_id.is_empty() && asset_lib_id != NO_ASSET_LIB_ID).then(|| asset_lib_id.to_owned())
}

/// The property that supplies the neutral base colour of an asset. An enabled
/// common tint replaces the primary colour of the shader family; a disabled or
/// absent tint does not take part.
#[must_use]
pub fn base_color_property(record: &DecodedRecord) -> Option<&'static str> {
    if value(record, "common_Tint_toggle") == Some(&PropertyValue::Boolean(true)) {
        return Some("common_Tint_color");
    }
    Some(match record.schema.as_str() {
        "GenericSchema" => "generic_diffuse",
        "MetalSchema" => "metal_color",
        "MetallicPaintSchema" => "metallicpaint_base_color",
        "PlasticVinylSchema" => "plasticvinyl_color",
        "PrismLayeredSchema" => "layered_diffuse",
        "PrismMetalSchema" => "metal_f0",
        "PrismOpaqueSchema" => "opaque_albedo",
        "PrismTransparentSchema" => "transparent_color",
        _ if record.properties.contains_key("surface_albedo") => "surface_albedo",
        _ => return None,
    })
}

fn value<'r>(record: &'r DecodedRecord, id: &str) -> Option<&'r PropertyValue> {
    record.properties.get(id)?.value()
}

/// The colour, and whether its alpha is refused.
fn color(record: &DecodedRecord, id: &str) -> Option<(Color, bool)> {
    let PropertyValue::Color([r, g, b, a]) = value(record, id)? else {
        return None;
    };
    Color::with_alpha_or_opaque(r.get(), g.get(), b.get(), a.get())
}

struct InvalidTransparency;

fn transparency(record: &DecodedRecord) -> Result<Option<f64>, InvalidTransparency> {
    if record.schema != "GenericSchema" {
        return Ok(None);
    }
    let Some(property) = record.properties.get("generic_transparency") else {
        return Ok(None);
    };
    property
        .value()
        .and_then(PropertyValue::float_value)
        .map(FiniteReal::get)
        .filter(|transparency| (0.0..=1.0).contains(transparency))
        .map(Some)
        .ok_or(InvalidTransparency)
}

#[derive(PartialEq)]
struct TextureAsset {
    asset_guid: String,
    schema: String,
    paths: Vec<String>,
    urn: Option<String>,
    mapping: TextureMap2d,
    bump: Option<BumpMap>,
}

impl TextureAsset {
    fn to_ref(&self, slot: &str) -> Result<TextureRef, CodecError> {
        let asset_guid = NonBlankString::new(self.asset_guid.clone()).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "Protein asset {} states a blank GUID",
                self.asset_guid
            ))
        })?;
        Ok(TextureRef {
            paths: self.paths.clone(),
            urn: self.urn.clone(),
            bump: self.bump.clone(),
            ..TextureRef::new(
                TextureAssetId::Guid(asset_guid),
                slot.to_owned(),
                self.schema.clone(),
                self.mapping.clone(),
            )
        })
    }
}

/// Mark the texture mapping values of a Protein appearance inferred: that they
/// follow the order and sense of [`TextureMap2d`] is not established.
pub fn mark_mappings_inferred(
    annotations: &mut AnnotationBuilder,
    appearance: &Appearance,
) -> Result<(), CodecError> {
    for (ordinal, texture) in appearance.textures.iter().enumerate() {
        let mapping = &texture.mapping;
        for (field, stated) in [
            ("u_offset", mapping.u_offset.is_some()),
            ("v_offset", mapping.v_offset.is_some()),
            ("u_scale", mapping.u_scale.is_some()),
            ("v_scale", mapping.v_scale.is_some()),
            ("rotation", mapping.rotation.is_some()),
        ] {
            if stated {
                annotations.field_exactness(
                    &appearance.id,
                    format!("textures[{ordinal}].mapping.{field}"),
                    Exactness::Inferred,
                )?;
            }
        }
    }
    Ok(())
}

enum TextureAssetResult {
    NotTexture,
    Usable {
        texture: Box<TextureAsset>,
        /// The distances that the texture omits because their unit is unknown.
        untyped_distances: usize,
    },
}

fn texture_asset(record: &DecodedRecord) -> Result<TextureAssetResult, CodecError> {
    if !is_texture_schema(&record.schema) {
        return Ok(TextureAssetResult::NotTexture);
    }
    let mut distances = [None; 5];
    let mut unknown_units = [false; 5];
    for (index, suffix) in [
        "RealWorldOffsetX",
        "RealWorldOffsetY",
        "RealWorldScaleX",
        "RealWorldScaleY",
        "bumpmap_Depth",
    ]
    .into_iter()
    .enumerate()
    {
        if index == 4 && record.schema != "BumpMapSchema" {
            break;
        }
        match distance_property(record, suffix) {
            Ok(Some(value)) => {
                if let Some(slot) = distances.get_mut(index) {
                    *slot = Some(value);
                }
            }
            Ok(None) => {}
            Err(DistanceError::UnknownUnit(_)) => {
                if let Some(slot) = unknown_units.get_mut(index) {
                    *slot = true;
                }
            }
            Err(DistanceError::NonFinite) => {
                return Err(CodecError::malformed(format_args!(
                    "Protein asset {} distance {suffix} is non-finite after millimetre conversion",
                    record.guid
                )));
            }
        }
    }
    let untyped_distances = unknown_units.into_iter().filter(|&unknown| unknown).count();
    let source_paths = record.properties.iter().find_map(|(id, property)| {
        (id.ends_with("_Bitmap"))
            .then(|| property.value())
            .flatten()
            .and_then(|value| match value {
                PropertyValue::TextureUri(paths) => Some(paths),
                _ => None,
            })
    });
    let paths = source_paths.cloned().unwrap_or_default();
    let source_urn = record.properties.iter().find_map(|(id, property)| {
        (id.ends_with("_Bitmap_urn"))
            .then(|| property.value())
            .flatten()
            .and_then(|value| match value {
                PropertyValue::String(value) if !value.is_empty() => Some(value),
                _ => None,
            })
    });
    let urn = source_urn.cloned();
    let mapping = TextureMap2d {
        map_channel: integer_property(record, "MapChannel"),
        uvw_source: integer_property(record, "MapChannel_UVWSource_Advanced"),
        u_offset: finite_float_property(record, "UOffset"),
        v_offset: finite_float_property(record, "VOffset"),
        u_scale: finite_float_property(record, "UScale"),
        v_scale: finite_float_property(record, "VScale"),
        rotation: finite_float_property(record, "WAngle")
            .map(|degrees| {
                Angle::new(degrees.get().to_radians()).ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "Protein asset {} property WAngle is non-finite in radians",
                        record.guid
                    ))
                })
            })
            .transpose()?,
        repeat_u: boolean_property(record, "URepeat"),
        repeat_v: boolean_property(record, "VRepeat"),
        real_world_offset_x: distances[0],
        real_world_offset_y: distances[1],
        real_world_scale_x: distances[2],
        real_world_scale_y: distances[3],
        ..TextureMap2d::new()
    };
    let bump = if record.schema == "BumpMapSchema" {
        Some(BumpMap {
            normal_map: integer_property(record, "bumpmap_Type").map(|value| value == 1),
            depth: distances[4],
            normal_scale: property_with_suffix(record, "bumpmap_NormalScale")
                .and_then(PropertyValue::float_value),
            ..BumpMap::new()
        })
    } else {
        None
    };
    let texture = TextureAsset {
        asset_guid: record.guid.clone(),
        schema: record.schema.clone(),
        paths,
        urn,
        mapping,
        bump,
    };
    Ok(TextureAssetResult::Usable {
        texture: Box::new(texture),
        untyped_distances,
    })
}

fn property_with_suffix<'a>(record: &'a DecodedRecord, suffix: &str) -> Option<&'a PropertyValue> {
    let qualified_suffix = format!("_{suffix}");
    record
        .properties
        .iter()
        .find(|(id, _)| *id == suffix || id.ends_with(&qualified_suffix))
        .and_then(|(_, property)| property.value())
}

fn neutral_property_name(id: &str) -> &str {
    match id {
        "generic_reflectivity_at_0deg" => "reflectivity_at_0deg",
        "generic_refraction_index" | "transparent_refraction_index" => "refraction_index",
        _ => id,
    }
}

fn is_texture_schema(schema: &str) -> bool {
    matches!(schema, "UnifiedBitmapSchema" | "BumpMapSchema")
}

/// Whether a schema describes physical rather than visual properties.
pub fn is_physical_schema(schema: &str) -> bool {
    schema == "PhysMatSchema" || schema.starts_with("Structural") || schema.starts_with("Thermal")
}

fn integer_property(record: &DecodedRecord, suffix: &str) -> Option<u32> {
    match property_with_suffix(record, suffix)? {
        PropertyValue::Integer(value) => Some(*value),
        _ => None,
    }
}

fn finite_float_property(record: &DecodedRecord, suffix: &str) -> Option<FiniteReal> {
    property_with_suffix(record, suffix).and_then(PropertyValue::float_value)
}

fn boolean_property(record: &DecodedRecord, suffix: &str) -> Option<bool> {
    match property_with_suffix(record, suffix)? {
        PropertyValue::Boolean(value) => Some(*value),
        _ => None,
    }
}

#[derive(Debug, PartialEq)]
enum DistanceError {
    UnknownUnit(u32),
    NonFinite,
}

fn distance_property(
    record: &DecodedRecord,
    suffix: &str,
) -> Result<Option<Length>, DistanceError> {
    let Some(PropertyValue::Distance { unit, value }) = property_with_suffix(record, suffix) else {
        return Ok(None);
    };
    let factor = match *unit {
        0x2016 => cadmpeg_ir::design::units::UnitSymbol::In.canonical().0,
        0x200e => 1.0,
        0x200d => cadmpeg_ir::design::units::UnitSymbol::Cm.canonical().0,
        unit => return Err(DistanceError::UnknownUnit(unit)),
    };
    Length::new(value.get() * factor)
        .map(Some)
        .ok_or(DistanceError::NonFinite)
}

#[cfg(test)]
mod tests;
