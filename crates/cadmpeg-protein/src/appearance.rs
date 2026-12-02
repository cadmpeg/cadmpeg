// SPDX-License-Identifier: Apache-2.0
//! Neutral projection of Protein texture assets and material property names.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, BumpMap, TextureAssetId, TextureMap2d, TextureRef};
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};
use cadmpeg_ir::{AnnotationBuilder, Exactness};

#[derive(Clone, PartialEq)]
/// A decoded texture awaiting its appearance-property slot.
pub struct TextureAsset {
    /// Identity of the source texture asset.
    pub asset_guid: String,
    schema: String,
    paths: Vec<String>,
    urn: Option<String>,
    mapping: TextureMap2d,
    bump: Option<BumpMap>,
}

impl TextureAsset {
    /// Bind this texture to an appearance property.
    pub fn to_ref(&self, _ctx: &DecodeContext<'_>, slot: &str) -> Result<TextureRef, CodecError> {
        let asset_guid = NonBlankString::new(self.asset_guid.clone()).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "Protein asset {} states a blank GUID",
                self.asset_guid
            ))
        })?;
        Ok(TextureRef {
            asset_guid: TextureAssetId::Guid(asset_guid),
            slot: slot.to_owned(),
            schema: self.schema.clone(),
            paths: self.paths.clone(),
            urn: self.urn.clone(),
            mapping: self.mapping.clone(),
            bump: self.bump.clone(),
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

/// Result of projecting one record as a texture asset.
pub enum TextureAssetResult {
    /// The record describes another asset type.
    NotTexture,
    /// Every stated distance has a length unit.
    Usable(Box<TextureAsset>),
    /// The source states distance units with no length conversion.
    UnknownDistanceUnit {
        /// Number of stated distance properties with unknown units.
        count: usize,
    },
}

/// Project a bitmap or bump asset without constructing a scale from an unknown unit.
/// A stated float or distance that is not finite refuses the asset.
pub fn texture_asset(
    _ctx: &DecodeContext<'_>,
    record: &crate::DecodedRecord,
) -> Result<TextureAssetResult, CodecError> {
    if !matches!(
        record.schema.as_str(),
        "UnifiedBitmapSchema" | "BumpMapSchema"
    ) {
        return Ok(TextureAssetResult::NotTexture);
    }
    let mut distances = [None; 5];
    let mut unknown_count = 0_usize;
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
            Ok(Some(value)) => distances[index] = Some(value),
            Ok(None) => {}
            Err(DistanceError::UnknownUnit(_)) => unknown_count += 1,
            Err(DistanceError::NonFinite) => {
                return Err(CodecError::malformed(format_args!(
                    "Protein asset {} distance {suffix} is non-finite after millimetre conversion",
                    record.guid
                )));
            }
        }
    }
    if unknown_count != 0 {
        return Ok(TextureAssetResult::UnknownDistanceUnit {
            count: unknown_count,
        });
    }
    let source_paths = record.properties.iter().find_map(|(id, property)| {
        (id.ends_with("_Bitmap"))
            .then(|| property.value())
            .flatten()
            .and_then(|value| match value {
                crate::property::PropertyValue::TextureUri(paths) => Some(paths),
                _ => None,
            })
    });
    let paths = source_paths.cloned().unwrap_or_default();
    let source_urn = record.properties.iter().find_map(|(id, property)| {
        (id.ends_with("_Bitmap_urn"))
            .then(|| property.value())
            .flatten()
            .and_then(|value| match value {
                crate::property::PropertyValue::String(value) if !value.is_empty() => Some(value),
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
        // A finite angle in degrees is finite in radians: the factor is below one.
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
        coordinates: None,
    };
    let bump = if record.schema == "BumpMapSchema" {
        Some(BumpMap {
            normal_map: integer_property(record, "bumpmap_Type").map(|value| value == 1),
            depth: distances[4],
            normal_scale: property_with_suffix(record, "bumpmap_NormalScale")
                .and_then(crate::property::PropertyValue::float_value),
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
    Ok(TextureAssetResult::Usable(Box::new(texture)))
}

fn property_with_suffix<'a>(
    record: &'a crate::DecodedRecord,
    suffix: &str,
) -> Option<&'a crate::property::PropertyValue> {
    let qualified_suffix = format!("_{suffix}");
    record
        .properties
        .iter()
        .find(|(id, _)| *id == suffix || id.ends_with(&qualified_suffix))
        .and_then(|(_, property)| property.value())
}

/// Map Protein property names to the neutral material vocabulary.
pub fn neutral_property_name(id: &str) -> &str {
    match id {
        "generic_reflectivity_at_0deg" => "reflectivity_at_0deg",
        "generic_refraction_index" | "transparent_refraction_index" => "refraction_index",
        _ => id,
    }
}

/// Whether a schema describes physical rather than visual properties.
pub fn is_physical_schema(schema: &str) -> bool {
    schema == "PhysMatSchema" || schema.starts_with("Structural") || schema.starts_with("Thermal")
}

fn integer_property(record: &crate::DecodedRecord, suffix: &str) -> Option<u32> {
    match property_with_suffix(record, suffix)? {
        crate::property::PropertyValue::Integer(value) => Some(*value),
        _ => None,
    }
}

/// The float property the record states under `suffix`, admitted finite.
fn finite_float_property(record: &crate::DecodedRecord, suffix: &str) -> Option<FiniteReal> {
    property_with_suffix(record, suffix).and_then(crate::property::PropertyValue::float_value)
}

fn boolean_property(record: &crate::DecodedRecord, suffix: &str) -> Option<bool> {
    match property_with_suffix(record, suffix)? {
        crate::property::PropertyValue::Boolean(value) => Some(*value),
        _ => None,
    }
}

#[derive(Debug, PartialEq)]
enum DistanceError {
    UnknownUnit(u32),
    NonFinite,
}

fn distance_property(
    record: &crate::DecodedRecord,
    suffix: &str,
) -> Result<Option<Length>, DistanceError> {
    let Some(crate::property::PropertyValue::Distance { unit, value }) =
        property_with_suffix(record, suffix)
    else {
        return Ok(None);
    };
    let factor = match *unit {
        0x2016 => 25.4,
        0x200e => 1.0,
        0x200d => 10.0,
        unit => return Err(DistanceError::UnknownUnit(unit)),
    };
    Length::new(value.get() * factor)
        .map(Some)
        .ok_or(DistanceError::NonFinite)
}

#[cfg(test)]
mod tests;
