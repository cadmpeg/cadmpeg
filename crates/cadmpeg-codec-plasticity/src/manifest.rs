// SPDX-License-Identifier: Apache-2.0
//! Plasticity JSON manifest schema and bounded parsing.
#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::units::{UnitSymbol, UnitSystem};
use serde::Deserialize;
use serde_json::Value as JsonValue;

// resource-cap: MAX_MANIFEST_BYTES = 1
pub(crate) const MAX_MANIFEST_BYTES: usize = 64 * 1024 * 1024;

/// Top-level JSON chunk manifest stored at the start of a `.plasticity` file.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Manifest {
    pub(crate) asset: Option<AssetInfo>,
    pub(crate) filename: Option<String>,
    pub(crate) document: Option<String>,
    pub(crate) meta: Option<DocumentMeta>,
    pub(crate) grid: Option<GridInfo>,
    pub(crate) units: Option<UnitsInfo>,
    pub(crate) snapping: Option<SnappingInfo>,
    pub(crate) viewports: Vec<JsonValue>,
    pub(crate) nodes: Vec<SceneNode>,
    pub(crate) items: Vec<SceneItem>,
    pub(crate) meshes: Vec<JsonValue>,
    pub(crate) groups: Vec<SceneGroup>,
    pub(crate) measurements: Vec<JsonValue>,
    pub(crate) empties: Vec<JsonValue>,
    pub(crate) images: Vec<JsonValue>,
    pub(crate) objects: Vec<JsonValue>,
    pub(crate) materials: Vec<MaterialRecord>,
    pub(crate) construction_planes: Vec<JsonValue>,
    pub(crate) buffer_views: Vec<BufferView>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct AssetInfo {
    pub(crate) version: Option<JsonValue>,
    pub(crate) generator: Option<String>,
}

impl AssetInfo {
    pub(crate) fn version_string(&self) -> Option<String> {
        match self.version.as_ref()? {
            JsonValue::String(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
            JsonValue::Number(n) => Some(n.to_string()),
            _ => None,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct DocumentMeta {
    pub(crate) revision: Option<String>,
    pub(crate) parent_revisions: Vec<String>,
    pub(crate) created_at: Option<String>,
    pub(crate) updated_at: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct GridInfo {
    pub(crate) unit: Option<f64>,
    pub(crate) every: Option<f64>,
    pub(crate) size: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct UnitsInfo {
    pub(crate) length: Option<String>,
    pub(crate) angle: Option<String>,
    pub(crate) mass: Option<String>,
}

impl UnitsInfo {
    pub(crate) fn to_unit_system(&self) -> Option<UnitSystem> {
        let length = parse_length_unit(self.length.as_deref()?)?;
        let angle = self.angle.as_deref().and_then(parse_angle_unit);
        let mass = self.mass.as_deref().and_then(parse_mass_unit);
        Some(UnitSystem {
            angle,
            mass,
            ..UnitSystem::new(length)
        })
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct SnappingInfo {
    pub(crate) snap_to_grid: Option<bool>,
    pub(crate) snap_to_objects: Option<bool>,
    pub(crate) snap2d: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct SceneNode {
    pub(crate) item: Option<usize>,
    pub(crate) group: Option<usize>,
    pub(crate) name: Option<String>,
    pub(crate) id: Option<String>,
    pub(crate) hidden: Option<bool>,
    pub(crate) material: Option<usize>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct SceneGroup {
    pub(crate) children: Vec<usize>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct SceneItem {
    pub(crate) buffer_view: Option<usize>,
    pub(crate) lods: Vec<JsonValue>,
    pub(crate) stable_id: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct MaterialRecord {
    pub(crate) id: Option<u64>,
    pub(crate) name: Option<String>,
    #[serde(rename = "type")]
    pub(crate) kind: Option<String>,
    pub(crate) pbr_metallic_roughness: Option<PbrMetallicRoughness>,
    pub(crate) clearcoat_factor: Option<f64>,
    pub(crate) clearcoat_roughness_factor: Option<f64>,
    pub(crate) ior: Option<f64>,
    pub(crate) density: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct PbrMetallicRoughness {
    #[serde(rename = "baseColorFactor")]
    pub(crate) base_color: Option<[f64; 4]>,
    #[serde(rename = "metallicFactor")]
    pub(crate) metallic: Option<f64>,
    #[serde(rename = "roughnessFactor")]
    pub(crate) roughness: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct BufferView {
    pub(crate) buffer: usize,
    pub(crate) byte_offset: usize,
    pub(crate) byte_length: usize,
    #[serde(rename = "type")]
    pub(crate) kind: Option<String>,
    pub(crate) normalized: Option<bool>,
}

impl Manifest {
    pub(crate) fn parse(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<Self, ManifestError> {
        let cap = usize::try_from(ctx.per_expand_allowance())
            .unwrap_or(MAX_MANIFEST_BYTES)
            .min(MAX_MANIFEST_BYTES);
        if bytes.len() > cap {
            return Err(ManifestError::TooLarge {
                len: bytes.len(),
                cap,
            });
        }
        let text = std::str::from_utf8(bytes)
            .map_err(|err| ManifestError::InvalidJson(err.to_string()))?;
        let manifest: Self = serde_json::from_str(text)
            .map_err(|err| ManifestError::InvalidJson(err.to_string()))?;
        let count = manifest
            .nodes
            .len()
            .checked_add(manifest.items.len())
            .and_then(|n| n.checked_add(manifest.groups.len()))
            .and_then(|n| n.checked_add(manifest.materials.len()))
            .and_then(|n| n.checked_add(manifest.buffer_views.len()))
            .ok_or_else(|| {
                ManifestError::Codec(CodecError::malformed(
                    "Plasticity JSON manifest record count overflow",
                ))
            })?;
        ctx.charge_entities(
            cadmpeg_core::decode::u64_from_index(count),
            "parse Plasticity JSON manifest records",
        )
        .map_err(ManifestError::Codec)?;
        Ok(manifest)
    }
}

#[derive(Debug)]
pub(crate) enum ManifestError {
    TooLarge { len: usize, cap: usize },
    InvalidJson(String),
    Codec(CodecError),
}

fn parse_length_unit(raw: &str) -> Option<UnitSymbol> {
    match raw.to_ascii_lowercase().as_str() {
        "nanometer" | "nanometre" | "nm" => Some(UnitSymbol::Nm),
        "micrometer" | "micrometre" | "um" => Some(UnitSymbol::Um),
        "millimeter" | "millimetre" | "mm" => Some(UnitSymbol::Mm),
        "centimeter" | "centimetre" | "cm" => Some(UnitSymbol::Cm),
        "meter" | "metre" | "m" => Some(UnitSymbol::M),
        "kilometer" | "kilometre" | "km" => Some(UnitSymbol::Km),
        "inch" | "in" => Some(UnitSymbol::In),
        "foot" | "ft" => Some(UnitSymbol::Ft),
        "yard" | "yd" => Some(UnitSymbol::Yd),
        "mile" | "mi" => Some(UnitSymbol::Mi),
        _ => None,
    }
}

fn parse_angle_unit(raw: &str) -> Option<UnitSymbol> {
    match raw.to_ascii_lowercase().as_str() {
        "degree" | "deg" => Some(UnitSymbol::Deg),
        "radian" | "rad" => Some(UnitSymbol::Rad),
        "gradian" | "grad" => Some(UnitSymbol::Grad),
        _ => None,
    }
}

fn parse_mass_unit(raw: &str) -> Option<UnitSymbol> {
    match raw.to_ascii_lowercase().as_str() {
        "gram" | "g" => Some(UnitSymbol::G),
        "kilogram" | "kg" => Some(UnitSymbol::Kg),
        "pound" | "lb" => Some(UnitSymbol::Lb),
        _ => None,
    }
}
