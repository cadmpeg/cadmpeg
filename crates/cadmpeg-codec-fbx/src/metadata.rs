// SPDX-License-Identifier: Apache-2.0
//! Autodesk FBX header, `GlobalSettings`, `Properties70`/`Properties60` lookup,
//! and source-metadata attribute helpers.

#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use std::collections::BTreeMap;

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::text::NonBlankString;

use crate::ast::{FbxDocument, FbxNode, FbxProperty};

/// Default FBX `UnitScaleFactor` in centimeters (1 FBX unit = 1 cm = 10 mm).
pub(crate) const DEFAULT_UNIT_SCALE_CM: f64 = 1.0;

#[derive(Debug, Default)]
pub(crate) struct HeaderInfo {
    pub(crate) header_version: Option<i64>,
    pub(crate) fbx_version: Option<i64>,
    pub(crate) creator: Option<String>,
    pub(crate) creation_time: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct GlobalSettingsInfo {
    pub(crate) unit_scale_cm: f64,
    pub(crate) unit_scale_invalid: bool,
    pub(crate) up_axis: (i32, i32),
    pub(crate) front_axis: (i32, i32),
    pub(crate) coord_axis: (i32, i32),
}

impl Default for GlobalSettingsInfo {
    fn default() -> Self {
        Self {
            unit_scale_cm: DEFAULT_UNIT_SCALE_CM,
            unit_scale_invalid: false,
            up_axis: (1, 1),
            front_axis: (2, 1),
            coord_axis: (0, 1),
        }
    }
}

pub(crate) fn declared_entries(
    doc: &FbxDocument,
    header: &HeaderInfo,
    globals: &GlobalSettingsInfo,
) -> Vec<(NonBlankString, String)> {
    let mut out = Vec::new();
    out.push((
        cadmpeg_core::nonblank_const!("encoding"),
        doc.dialect.label().to_owned(),
    ));
    if let Some(version) = header
        .fbx_version
        .or_else(|| doc.binary_version.map(i64::from))
    {
        out.push((
            cadmpeg_core::nonblank_const!("version"),
            version.to_string(),
        ));
    }
    if let Some(creator) = &header.creator {
        if !creator.trim().is_empty() {
            out.push((cadmpeg_core::nonblank_const!("creator"), creator.clone()));
        }
    }
    out.push((
        cadmpeg_core::nonblank_const!("unit_scale_cm"),
        format!("{}", globals.unit_scale_cm),
    ));
    out
}

pub(crate) fn build_attributes(
    doc: &FbxDocument,
    header: &HeaderInfo,
    globals: &GlobalSettingsInfo,
    geometry_count: usize,
    model_count: usize,
) -> BTreeMap<NonBlankString, String> {
    let mut attrs = BTreeMap::new();
    attrs.insert(
        cadmpeg_core::nonblank_const!("fbx.encoding"),
        doc.dialect.label().to_owned(),
    );
    if let Some(ver) = doc.binary_version {
        attrs.insert(
            cadmpeg_core::nonblank_const!("fbx.binary_version"),
            ver.to_string(),
        );
    }
    if let Some(ver) = header
        .fbx_version
        .or_else(|| doc.binary_version.map(i64::from))
    {
        attrs.insert(
            cadmpeg_core::nonblank_const!("fbx.version"),
            ver.to_string(),
        );
    }
    if let Some(hv) = header.header_version {
        attrs.insert(
            cadmpeg_core::nonblank_const!("fbx.header_version"),
            hv.to_string(),
        );
    }
    if let Some(creator) = &header.creator {
        if !creator.trim().is_empty() {
            attrs.insert(
                cadmpeg_core::nonblank_const!("fbx.creator"),
                creator.clone(),
            );
        }
    }
    if let Some(ts) = &header.creation_time {
        attrs.insert(
            cadmpeg_core::nonblank_const!("fbx.creation_time"),
            ts.clone(),
        );
    }
    attrs.insert(
        cadmpeg_core::nonblank_const!("fbx.unit_scale_factor_cm"),
        format!("{}", globals.unit_scale_cm),
    );
    attrs.insert(
        cadmpeg_core::nonblank_const!("fbx.up_axis"),
        format_axis(globals.up_axis),
    );
    attrs.insert(
        cadmpeg_core::nonblank_const!("fbx.front_axis"),
        format_axis(globals.front_axis),
    );
    attrs.insert(
        cadmpeg_core::nonblank_const!("fbx.coord_axis"),
        format_axis(globals.coord_axis),
    );
    attrs.insert(
        cadmpeg_core::nonblank_const!("fbx.node_count"),
        doc.total_node_count.to_string(),
    );
    attrs.insert(
        cadmpeg_core::nonblank_const!("fbx.geometry_count"),
        geometry_count.to_string(),
    );
    attrs.insert(
        cadmpeg_core::nonblank_const!("fbx.model_count"),
        model_count.to_string(),
    );
    let (raw_bytes, array_elements) = accumulate_payload_stats(&doc.nodes);
    if raw_bytes > 0 {
        attrs.insert(
            cadmpeg_core::nonblank_const!("fbx.raw_payload_bytes"),
            raw_bytes.to_string(),
        );
    }
    if array_elements > 0 {
        attrs.insert(
            cadmpeg_core::nonblank_const!("fbx.array_element_count"),
            array_elements.to_string(),
        );
    }
    attrs
}

fn accumulate_payload_stats(nodes: &[FbxNode]) -> (u64, u64) {
    let mut raw_bytes = 0_u64;
    let mut array_elements = 0_u64;
    let mut stack: Vec<&FbxNode> = nodes.iter().collect();
    while let Some(node) = stack.pop() {
        for prop in &node.properties {
            if let Some(len) = prop.raw_len() {
                if let Some(next) = raw_bytes.checked_add(u64_from_index(len)) {
                    raw_bytes = next;
                }
            }
            if let Some(count) = prop.array_len() {
                if let Some(next) = array_elements.checked_add(u64_from_index(count)) {
                    array_elements = next;
                }
            }
        }
        stack.extend(node.children.iter());
    }
    (raw_bytes, array_elements)
}

fn format_axis((axis, sign): (i32, i32)) -> String {
    let prefix = if sign < 0 { '-' } else { '+' };
    let letter = match axis {
        0 => 'X',
        1 => 'Y',
        2 => 'Z',
        _ => '?',
    };
    format!("{prefix}{letter}")
}

pub(crate) fn extract_header(doc: &FbxDocument) -> HeaderInfo {
    let mut info = HeaderInfo::default();
    let Some(hdr) = doc.nodes.iter().find(|n| n.name == "FBXHeaderExtension") else {
        return info;
    };
    if let Some(node) = hdr.child("FBXHeaderVersion") {
        info.header_version = node.properties.first().and_then(FbxProperty::as_i64);
    }
    if let Some(node) = hdr.child("FBXVersion") {
        info.fbx_version = node.properties.first().and_then(FbxProperty::as_i64);
    }
    if let Some(node) = hdr.child("Creator") {
        info.creator = node
            .properties
            .first()
            .and_then(FbxProperty::as_str)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
    }
    if let Some(ts) = hdr.child("CreationTimeStamp") {
        let field = |name: &str| {
            ts.child(name)
                .and_then(|n| n.properties.first())
                .and_then(FbxProperty::as_i64)
        };
        if let (Some(y), Some(mo), Some(d)) = (field("Year"), field("Month"), field("Day")) {
            let h = field("Hour").unwrap_or(0);
            let mi = field("Minute").unwrap_or(0);
            let s = field("Second").unwrap_or(0);
            info.creation_time = Some(format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}"));
        }
    }
    info
}

pub(crate) fn find_fbx_property<'a>(
    node: &'a FbxNode,
    target_name: &str,
) -> Option<&'a [FbxProperty]> {
    if let Some(p70) = node.child("Properties70") {
        for p in p70.children_named("P") {
            if p.properties.first().and_then(FbxProperty::as_str) == Some(target_name) {
                if let Some(rest) = p.properties.get(4..).filter(|rest| !rest.is_empty()) {
                    return Some(rest);
                }
            }
        }
    }
    if let Some(p60) = node.child("Properties60") {
        for p in p60.children_named("Property") {
            if p.properties.first().and_then(FbxProperty::as_str) == Some(target_name) {
                if let Some(rest) = p.properties.get(3..).filter(|rest| !rest.is_empty()) {
                    return Some(rest);
                }
            }
        }
    }
    None
}

pub(crate) fn find_vec3_property(node: &FbxNode, target_name: &str) -> Option<[f64; 3]> {
    let vals = find_fbx_property(node, target_name)?;
    Some([
        vals.first()?.as_f64()?,
        vals.get(1)?.as_f64()?,
        vals.get(2)?.as_f64()?,
    ])
}

pub(crate) fn find_i32_property(node: &FbxNode, target_name: &str) -> Option<i32> {
    let vals = find_fbx_property(node, target_name)?;
    vals.first()
        .and_then(FbxProperty::as_i64)
        .and_then(|v| i32::try_from(v).ok())
}

pub(crate) fn find_f64_property(node: &FbxNode, target_name: &str) -> Option<f64> {
    let vals = find_fbx_property(node, target_name)?;
    vals.first().and_then(FbxProperty::as_f64)
}

pub(crate) fn extract_global_settings(doc: &FbxDocument) -> GlobalSettingsInfo {
    let mut info = GlobalSettingsInfo::default();
    let Some(gs) = doc.nodes.iter().find(|n| n.name == "GlobalSettings") else {
        return info;
    };
    if let Some(scale) = find_f64_property(gs, "UnitScaleFactor") {
        if scale.is_finite() && scale > 0.0 {
            info.unit_scale_cm = scale;
        } else {
            info.unit_scale_invalid = true;
        }
    }
    if let Some(axis) = find_i32_property(gs, "UpAxis") {
        info.up_axis.0 = axis;
    }
    if let Some(sign) = find_i32_property(gs, "UpAxisSign") {
        info.up_axis.1 = sign;
    }
    if let Some(axis) = find_i32_property(gs, "FrontAxis") {
        info.front_axis.0 = axis;
    }
    if let Some(sign) = find_i32_property(gs, "FrontAxisSign") {
        info.front_axis.1 = sign;
    }
    if let Some(axis) = find_i32_property(gs, "CoordAxis") {
        info.coord_axis.0 = axis;
    }
    if let Some(sign) = find_i32_property(gs, "CoordAxisSign") {
        info.coord_axis.1 = sign;
    }
    info
}
