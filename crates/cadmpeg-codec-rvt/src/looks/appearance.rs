// SPDX-License-Identifier: Apache-2.0
//! Appearance-asset property-tree decoder and external texture extractor.

use crate::model::{
    AppearanceAssetEntry, AppearancePropValue, AppearanceTextureEntry, ElementSummary, RvtModel,
};
use crate::params::units;
use crate::reader::ObjectGraph;
use crate::value::FieldValue;

// resource-cap: MAX_ASSET_DEPTH = 2
const MAX_ASSET_DEPTH: usize = 16;
// resource-cap: MAX_ASSET_NODES = 2
const MAX_ASSET_NODES: usize = 4_096;

/// One decoded asset node inside an `AppearanceAsset`.
#[derive(Debug, Clone)]
struct AssetNode {
    name: String,
    props: Vec<(String, Option<AppearancePropValue>, Vec<AssetNode>)>,
}

/// Handles an `AppearanceAssetElem` record.
pub(crate) fn handle_appearance_asset(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    model: &mut RvtModel,
) {
    let Some(aa_idx) = graph
        .objects
        .iter()
        .position(|o| o.class_name.as_ref() == "AppearanceAsset")
    else {
        return;
    };
    let aa_fields = &graph.objects[aa_idx].fields;
    let name = aa_fields
        .str_field("m_Name")
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let Some(root_asset) = aa_fields.get("m_Asset").and_then(FieldValue::as_obj) else {
        return;
    };

    let mut remaining = MAX_ASSET_NODES;
    let Some(tree) = read_asset_node(graph, aa_idx, root_asset, MAX_ASSET_DEPTH, &mut remaining)
    else {
        return;
    };

    let mut entry = AppearanceAssetEntry {
        id: elem.id,
        name,
        root_schema: tree.name.clone(),
        ..AppearanceAssetEntry::default()
    };

    // Flatten scalar properties of the root asset and extract textures.
    for (prop_name, value, connected) in &tree.props {
        if let Some(val) = value {
            entry.properties.insert(prop_name.clone(), val.clone());
            if prop_name == "BaseSchema" {
                if let AppearancePropValue::Text(schema) = val {
                    if !schema.is_empty() {
                        entry.base_schema = Some(schema.clone());
                    }
                }
            }
        }
        for child in connected {
            collect_textures(prop_name, child, &mut entry.textures);
        }
    }

    derive_pbr_summary(&mut entry);
    model.appearance_assets.insert(elem.id, entry);
}

fn read_asset_node(
    graph: &ObjectGraph,
    owner_idx: usize,
    asset: &crate::value::ObjData,
    depth: usize,
    remaining: &mut usize,
) -> Option<AssetNode> {
    *remaining = remaining.checked_sub(1)?;
    let next_depth = depth.checked_sub(1)?;
    let name = asset.str_field("m_sName")?.to_owned();
    let prop_ptrs = asset.array_field("m_aAProperties")?;
    let mut props = Vec::with_capacity(prop_ptrs.len().min(256));

    for ptr_val in prop_ptrs {
        let Some(ptr) = ptr_val.as_ptr() else {
            continue;
        };
        if ptr.is_null() {
            continue;
        }
        let Some(prop_idx) = graph.follow(owner_idx, ptr) else {
            continue;
        };
        let prop_obj = &graph.objects[prop_idx].fields;
        let Some(prop_name) = prop_obj.str_field("m_sName") else {
            continue;
        };
        let value = decode_prop_value(prop_obj);
        let mut connected = Vec::new();
        if let Some(conn_arr) = prop_obj.array_field("m_aConnected") {
            for conn_ptr_val in conn_arr {
                let Some(cptr) = conn_ptr_val.as_ptr() else {
                    continue;
                };
                if cptr.is_null() {
                    continue;
                }
                if let Some(child_idx) = graph.follow(prop_idx, cptr) {
                    let child_fields = &graph.objects[child_idx].fields;
                    if let Some(child) =
                        read_asset_node(graph, child_idx, child_fields, next_depth, remaining)
                    {
                        connected.push(child);
                    }
                }
            }
        }
        props.push((prop_name.to_owned(), value, connected));
    }
    Some(AssetNode { name, props })
}

fn decode_prop_value(prop: &crate::value::ObjData) -> Option<AppearancePropValue> {
    let val = prop.get("m_value")?;
    let unit = prop
        .get("m_unitTypeId")
        .and_then(|u| u.get("m_typeId").or(Some(u)))
        .and_then(FieldValue::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| prop.i64_field("m_unit").map(|n| n.to_string()));
    if let Some(unit) = unit {
        let num = val.as_f64()?;
        let mm = units::asset_length_to_mm(num, &unit);
        return Some(AppearancePropValue::Length { mm });
    }
    match val {
        FieldValue::Bool(b) => Some(AppearancePropValue::Bool(*b)),
        FieldValue::F32(v) => Some(AppearancePropValue::Float(f64::from(*v))),
        FieldValue::F64(v) => Some(AppearancePropValue::Float(*v)),
        FieldValue::I16(_) | FieldValue::I32(_) | FieldValue::U32(_) | FieldValue::I64(_) => {
            val.as_i64().map(AppearancePropValue::Int)
        }
        FieldValue::Str(s) => Some(AppearancePropValue::Text(s.to_string())),
        FieldValue::Array(items) => {
            let nums: Option<Vec<f64>> = items.iter().map(FieldValue::as_f64).collect();
            nums.map(AppearancePropValue::Numbers)
        }
        _ => None,
    }
}

fn collect_textures(slot: &str, node: &AssetNode, out: &mut Vec<AppearanceTextureEntry>) {
    if let Some(tex) = extract_texture(slot, node) {
        out.push(tex);
    }
    for (prop_name, _, children) in &node.props {
        for child in children {
            collect_textures(prop_name, child, out);
        }
    }
}

fn extract_texture(slot: &str, node: &AssetNode) -> Option<AppearanceTextureEntry> {
    let find = |key: &str| {
        node.props
            .iter()
            .find(|(k, _, _)| k == key)
            .and_then(|(_, v, _)| v.as_ref())
    };
    let bitmap_raw =
        ["unifiedbitmap_Bitmap", "bumpmap_Bitmap"]
            .iter()
            .find_map(|k| match find(k)? {
                AppearancePropValue::Text(s) => Some(s.as_str()),
                _ => None,
            })?;
    let paths: Vec<String> = bitmap_raw
        .split('|')
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    if paths.is_empty() {
        return None;
    }

    let setting = |suffix: &str| {
        ["texture_", "unifiedbitmap_"]
            .iter()
            .find_map(|prefix| find(&format!("{prefix}{suffix}")))
    };
    let mut unread_distances = 0_usize;
    let mut length = |value: Option<&AppearancePropValue>| match value? {
        AppearancePropValue::Length { mm } => {
            if mm.is_none() {
                unread_distances = unread_distances.checked_add(1).unwrap_or(unread_distances);
            }
            *mm
        }
        _ => None,
    };
    let scale_mm = (
        length(setting("RealWorldScaleX")),
        length(setting("RealWorldScaleY")),
    );
    let offset_mm = (
        length(setting("RealWorldOffsetX")),
        length(setting("RealWorldOffsetY")),
    );
    let bump_depth_mm = length(find("bumpmap_Depth"));
    let flag = |suffix: &str| match setting(suffix)? {
        AppearancePropValue::Bool(b) => Some(*b),
        _ => None,
    };
    let angle_deg = match setting("WAngle") {
        Some(AppearancePropValue::Float(v)) => Some(*v),
        Some(AppearancePropValue::Int(v)) => i32::try_from(*v).ok().map(f64::from),
        _ => None,
    };
    let bump_amount = match find("bumpmap_Amount").or_else(|| find("generic_bump_amount")) {
        Some(AppearancePropValue::Float(v)) => Some(*v),
        _ => None,
    };
    let is_bump = slot.to_ascii_lowercase().contains("bump")
        || slot.to_ascii_lowercase().contains("normal")
        || node.name.eq_ignore_ascii_case("BumpMapSchema");

    Some(AppearanceTextureEntry {
        slot: slot.to_owned(),
        schema: node.name.clone(),
        paths,
        scale_mm,
        offset_mm,
        rotation_deg: angle_deg,
        repeat_uv: flag("URepeat").zip(flag("VRepeat")),
        is_bump,
        bump_depth_mm,
        bump_amount,
        unread_distances,
    })
}

fn derive_pbr_summary(entry: &mut AppearanceAssetEntry) {
    let get_color = |keys: &[&str]| -> Option<[f64; 4]> {
        for key in keys {
            if let Some(AppearancePropValue::Numbers(nums)) = entry.properties.get(*key) {
                if nums.len() >= 3 && nums.iter().take(4).all(|v| v.is_finite()) {
                    let a = nums.get(3).copied().unwrap_or(1.0);
                    return Some([nums[0], nums[1], nums[2], a]);
                }
            }
        }
        None
    };
    let get_float = |keys: &[&str]| -> Option<f64> {
        for key in keys {
            match entry.properties.get(*key) {
                Some(AppearancePropValue::Float(v)) if v.is_finite() => return Some(*v),
                _ => {}
            }
        }
        None
    };
    let get_bool = |keys: &[&str]| -> Option<bool> {
        for key in keys {
            if let Some(AppearancePropValue::Bool(b)) = entry.properties.get(*key) {
                return Some(*b);
            }
        }
        None
    };

    entry.base_color_rgba = get_color(&[
        "generic_diffuse",
        "opaque_albedo",
        "surface_albedo",
        "metal_color",
        "glazing_transmittance_color",
        "wallpaint_color",
        "ceramic_color",
        "plasticvinyl_color",
        "concrete_color",
    ]);
    entry.metallic = get_bool(&["generic_is_metal"])
        .map(|m| if m { 1.0 } else { 0.0 })
        .or_else(|| {
            let schema = entry.base_schema.as_deref().unwrap_or(&entry.root_schema);
            schema.to_ascii_lowercase().contains("metal").then_some(1.0)
        });
    entry.roughness = get_float(&["surface_roughness", "opaque_roughness"])
        .or_else(|| get_float(&["generic_glossiness", "opaque_glossiness"]).map(|g| 1.0 - g));
    entry.transparency = get_float(&["generic_transparency", "glazing_transmittance"]);
    entry.ior = get_float(&["generic_refraction_index", "transparent_ior", "opaque_f0"]);
    entry.bump_amount = get_float(&["generic_bump_amount", "bump_amount"]);
}

#[cfg(test)]
mod tests;
