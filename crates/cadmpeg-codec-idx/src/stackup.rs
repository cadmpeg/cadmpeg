// SPDX-License-Identifier: Apache-2.0
//! Structured extraction of `LAYER_STACKUP` and `BEND_AREA` metadata (`IDX-01`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::xml::{EdmdItem, EdmdShapeElement, EdmdUserProperty};

/// Classified `LAYER_STACKUP` attributes extracted from an `EDMDItem` or
/// `EDMDShapeElement`.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct StackupLayerMeta {
    pub(crate) layer_name: Option<String>,
    pub(crate) layer_type: Option<String>,
    pub(crate) layer_order: Option<String>,
    pub(crate) material: Option<String>,
    pub(crate) dielectric_thickness_mm: Option<f64>,
    pub(crate) copper_thickness_mm: Option<f64>,
    pub(crate) total_thickness_mm: Option<f64>,
    pub(crate) copper_weight: Option<String>,
}

/// Classified `BEND_AREA` attributes extracted from an `EDMDItem` or
/// `EDMDShapeElement`.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct BendAreaMeta {
    pub(crate) bend_radius_mm: Option<f64>,
    pub(crate) bend_angle_deg: Option<f64>,
    pub(crate) bend_inner_side: Option<String>,
    pub(crate) bend_outer_side: Option<String>,
    pub(crate) bend_side: Option<String>,
    pub(crate) neutral_factor: Option<f64>,
}

/// Returns `true` if `geometry_type` classifies a `LAYER_STACKUP` item.
pub(crate) fn is_layer_stackup(geometry_type: Option<&str>) -> bool {
    geometry_type.is_some_and(|gt| {
        let up = gt.to_ascii_uppercase();
        up == "LAYER_STACKUP" || up.contains("STACKUP")
    })
}

/// Returns `true` if `geometry_type` classifies a `BEND_AREA` item.
pub(crate) fn is_bend_area(geometry_type: Option<&str>) -> bool {
    geometry_type.is_some_and(|gt| {
        let up = gt.to_ascii_uppercase();
        up == "BEND_AREA" || up.contains("BEND_AREA") || up == "BEND"
    })
}

/// Extracts structured stackup attributes from a slice of user properties.
pub(crate) fn extract_stackup_meta(props: &[EdmdUserProperty]) -> StackupLayerMeta {
    let mut meta = StackupLayerMeta::default();
    for prop in props {
        let key = normalize_key(&prop.key);
        match key.as_str() {
            "LAYER_NAME" | "STACKUP_LAYER_NAME" => {
                if meta.layer_name.is_none() && !prop.value.is_empty() {
                    meta.layer_name = Some(prop.value.clone());
                }
            }
            "LAYER_TYPE" | "TYPE" | "MATERIAL_TYPE" | "STACKUP_TYPE" => {
                if meta.layer_type.is_none() && !prop.value.is_empty() {
                    meta.layer_type = Some(prop.value.clone());
                }
            }
            "LAYER_ORDER" | "LAYER_INDEX" | "ORDER" | "INDEX" | "LAYER_NUMBER" | "SEQUENCE" => {
                if meta.layer_order.is_none() && !prop.value.is_empty() {
                    meta.layer_order = Some(prop.value.clone());
                }
            }
            "MATERIAL" | "DIELECTRIC_MATERIAL" | "SUBSTRATE_MATERIAL" => {
                if meta.material.is_none() && !prop.value.is_empty() {
                    meta.material = Some(prop.value.clone());
                }
            }
            "DIELECTRIC_THICKNESS"
            | "CORE_THICKNESS"
            | "PREPREG_THICKNESS"
            | "SUBSTRATE_THICKNESS" => {
                if meta.dielectric_thickness_mm.is_none() {
                    meta.dielectric_thickness_mm = prop.as_length_mm();
                }
            }
            "COPPER_THICKNESS" | "CU_THICKNESS" | "FOIL_THICKNESS" | "CONDUCTOR_THICKNESS" => {
                if meta.copper_thickness_mm.is_none() {
                    meta.copper_thickness_mm = prop.as_length_mm();
                }
            }
            "THICKNESS" | "LAYER_THICKNESS" | "TOTAL_THICKNESS" => {
                if meta.total_thickness_mm.is_none() {
                    meta.total_thickness_mm = prop.as_length_mm();
                }
            }
            "COPPER_WEIGHT" | "CU_WEIGHT" | "WEIGHT" | "FOIL_WEIGHT"
                if meta.copper_weight.is_none() && !prop.value.is_empty() =>
            {
                meta.copper_weight = Some(prop.value.clone());
            }
            _ => {}
        }
    }
    meta
}

/// Extracts structured stackup attributes across an `EDMDItem` and its shape
/// elements, preferring explicit item-level values when both are set.
pub(crate) fn extract_item_stackup_meta(item: &EdmdItem) -> StackupLayerMeta {
    let mut meta = extract_stackup_meta(&item.properties);
    if meta.layer_name.is_none() {
        meta.layer_name.clone_from(&item.name);
    }
    for shape in &item.inline_shapes {
        merge_stackup_meta(&mut meta, &extract_shape_stackup_meta(shape));
    }
    meta
}

pub(crate) fn extract_shape_stackup_meta(shape: &EdmdShapeElement) -> StackupLayerMeta {
    let mut meta = extract_stackup_meta(&shape.properties);
    if meta.layer_name.is_none() {
        meta.layer_name.clone_from(&shape.name);
    }
    if meta.layer_type.is_none() {
        meta.layer_type.clone_from(&shape.shape_element_type);
    }
    meta
}

fn merge_stackup_meta(dst: &mut StackupLayerMeta, src: &StackupLayerMeta) {
    if dst.layer_name.is_none() {
        dst.layer_name.clone_from(&src.layer_name);
    }
    if dst.layer_type.is_none() {
        dst.layer_type.clone_from(&src.layer_type);
    }
    if dst.layer_order.is_none() {
        dst.layer_order.clone_from(&src.layer_order);
    }
    if dst.material.is_none() {
        dst.material.clone_from(&src.material);
    }
    if dst.dielectric_thickness_mm.is_none() {
        dst.dielectric_thickness_mm = src.dielectric_thickness_mm;
    }
    if dst.copper_thickness_mm.is_none() {
        dst.copper_thickness_mm = src.copper_thickness_mm;
    }
    if dst.total_thickness_mm.is_none() {
        dst.total_thickness_mm = src.total_thickness_mm;
    }
    if dst.copper_weight.is_none() {
        dst.copper_weight.clone_from(&src.copper_weight);
    }
}

/// Extracts structured rigid-flex bend attributes from a slice of user
/// properties.
pub(crate) fn extract_bend_meta(props: &[EdmdUserProperty]) -> BendAreaMeta {
    let mut meta = BendAreaMeta::default();
    for prop in props {
        let key = normalize_key(&prop.key);
        match key.as_str() {
            "BEND_RADIUS" | "INNER_RADIUS" | "RADIUS" => {
                if meta.bend_radius_mm.is_none() {
                    meta.bend_radius_mm = prop.as_length_mm();
                }
            }
            "BEND_ANGLE" | "ANGLE" => {
                if meta.bend_angle_deg.is_none() {
                    meta.bend_angle_deg = prop.as_f64();
                }
            }
            "BEND_INNER_SIDE" | "INNER_SIDE" => {
                if meta.bend_inner_side.is_none() && !prop.value.is_empty() {
                    meta.bend_inner_side = Some(prop.value.clone());
                }
            }
            "BEND_OUTER_SIDE" | "OUTER_SIDE" => {
                if meta.bend_outer_side.is_none() && !prop.value.is_empty() {
                    meta.bend_outer_side = Some(prop.value.clone());
                }
            }
            "BEND_SIDE" | "SIDE" => {
                if meta.bend_side.is_none() && !prop.value.is_empty() {
                    meta.bend_side = Some(prop.value.clone());
                }
            }
            "NEUTRAL_FACTOR" | "K_FACTOR" | "NEUTRAL_AXIS_FACTOR"
                if meta.neutral_factor.is_none() =>
            {
                meta.neutral_factor = prop.as_f64();
            }
            _ => {}
        }
    }
    meta
}

/// Returns a canonical uppercase underscore-delimited key for matching across
/// exporter naming styles (e.g. `bendRadius`, `Bend-Radius`, `BEND_RADIUS`).
fn normalize_key(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_lower = false;
    let mut prev_sep = true;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            if ch.is_ascii_uppercase() && prev_lower && !prev_sep {
                out.push('_');
            }
            out.push(ch.to_ascii_uppercase());
            prev_lower = ch.is_ascii_lowercase() || ch.is_ascii_digit();
            prev_sep = false;
        } else if !prev_sep {
            out.push('_');
            prev_lower = false;
            prev_sep = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    out
}
