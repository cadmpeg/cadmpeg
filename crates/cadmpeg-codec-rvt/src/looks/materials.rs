// SPDX-License-Identifier: Apache-2.0
//! Material, fill/line pattern, and structural/thermal property-set decoders.

use crate::model::{
    CompoundLayerEntry, ElementSummary, FillPatternEntry, LinePatternEntry, MaterialEntry,
    PropertySetEntry, RvtModel, TypeMaterialEntry,
};
use crate::params::{colorref_to_rgb, units};
use crate::reader::ObjectGraph;
use crate::value::{format_guid, FieldValue};

/// Revit GUID identifying the shared structural `PropertySetElement` slot
/// inside `Material.m_assetMap.m_sharedAssetIdMap`.
const STRUCTURAL_ASSET_GUID: &str = "edc9f62d-48e4-4a9e-abb9-22c8664c012c";
/// Revit GUID identifying the shared thermal `PropertySetElement` slot inside
/// `Material.m_assetMap.m_sharedAssetIdMap`.
const THERMAL_ASSET_GUID: &str = "164800ec-0722-4b26-a235-04ffc53660d5";

fn opt_pos_id(val: Option<&FieldValue>) -> Option<u64> {
    val.and_then(FieldValue::elem_id_pos)
}

fn opt_color(val: Option<&FieldValue>) -> Option<[u8; 3]> {
    val?.as_u64().and_then(colorref_to_rgb)
}

/// Handles a `MaterialElem` record and captures all graphic, pattern, class,
/// appearance, structural, and thermal references.
pub(crate) fn handle_material_elem(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    model: &mut RvtModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let mat_idx = root
        .field("m_pMaterial")
        .and_then(FieldValue::as_ptr)
        .and_then(|ptr| graph.follow(0, ptr));
    let mat_obj = mat_idx
        .and_then(|idx| graph.objects.get(idx))
        .map_or(&root.fields, |obj| &obj.fields);

    let name = mat_obj
        .str_field("m_name")
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| elem.name.clone());
    let color_rgb = opt_color(mat_obj.get("m_color"));
    let transparency = mat_obj.f64_field("m_transparency");
    let shininess = mat_obj.f64_field("m_shininess").or_else(|| {
        mat_obj
            .i64_field("m_shininess")
            .and_then(|v| i32::try_from(v).ok().map(f64::from))
    });
    let smoothness = mat_obj.f64_field("m_smoothness");
    let material_class = mat_obj
        .str_field("m_sMaterialClass")
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let material_category = mat_obj
        .str_field("m_sCategory")
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let keywords = mat_obj
        .str_field("m_keywords")
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let glow = mat_obj.bool_field("m_glow");
    let use_render_appearance = mat_obj.bool_field("m_bUseRenderAppearance");

    let appearance_asset_id = opt_pos_id(mat_obj.get("m_appearanceAssetId"));
    let mut structural_pset_id = opt_pos_id(mat_obj.get("m_structuralPropertySetId"))
        .or_else(|| opt_pos_id(mat_obj.get("m_phyParamSetElemId")));
    let mut thermal_pset_id = None;

    if let Some(asset_map) = mat_obj.get("m_assetMap").and_then(FieldValue::as_obj) {
        if let Some(shared) = asset_map.array_field("m_sharedAssetIdMap") {
            for pair in shared {
                let Some(pair_obj) = pair.as_obj() else {
                    continue;
                };
                let Some(guid_raw) = pair_obj
                    .get("first")
                    .and_then(|v| v.get("m_value").or(Some(v)))
                    .and_then(FieldValue::as_guid_deep)
                else {
                    continue;
                };
                let guid = format_guid(guid_raw);
                let target_id = opt_pos_id(pair_obj.get("second"));
                if guid == STRUCTURAL_ASSET_GUID && target_id.is_some() {
                    structural_pset_id = target_id;
                } else if guid == THERMAL_ASSET_GUID && target_id.is_some() {
                    thermal_pset_id = target_id;
                }
            }
        }
    }

    let surface_pattern_id = opt_pos_id(mat_obj.get("m_surfacePatternId"));
    let surface_pattern_color = opt_color(mat_obj.get("m_surfacePatternColor"));
    let surface_bg_pattern_id = opt_pos_id(mat_obj.get("m_surfaceBackgroundPatternId"));
    let surface_bg_pattern_color = opt_color(mat_obj.get("m_surfaceBackgroundPatternColor"));
    let cut_pattern_id = opt_pos_id(mat_obj.get("m_cutPatternId"));
    let cut_pattern_color = opt_color(mat_obj.get("m_cutPatternColor"));
    let cut_bg_pattern_id = opt_pos_id(mat_obj.get("m_cutBackgroundPatternId"));
    let cut_bg_pattern_color = opt_color(mat_obj.get("m_cutBackgroundPatternColor"));

    model.materials.insert(
        elem.id,
        MaterialEntry {
            id: elem.id,
            name,
            color_rgb,
            transparency,
            shininess,
            smoothness,
            material_class,
            material_category,
            keywords,
            glow,
            use_render_appearance,
            appearance_asset_id,
            structural_pset_id,
            thermal_pset_id,
            surface_pattern_id,
            surface_pattern_color,
            surface_bg_pattern_id,
            surface_bg_pattern_color,
            cut_pattern_id,
            cut_pattern_color,
            cut_bg_pattern_id,
            cut_bg_pattern_color,
        },
    );
}

/// Handles a `PropertySetElement` record holding structural (`type = 1`) or
/// thermal (`type = 2`) physical material properties.
pub(crate) fn handle_property_set(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    model: &mut RvtModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let pset_type = root.field("m_propertySetType").and_then(FieldValue::as_i64);

    let mut entry = PropertySetEntry {
        id: elem.id,
        pset_type,
        ..PropertySetEntry::default()
    };
    let mut asset_class: Option<i64> = None;
    let mut metal_yield_pa: Option<f64> = None;
    let mut metal_tensile_pa: Option<f64> = None;
    let mut concrete_comp_pa: Option<f64> = None;

    for obj in &graph.objects {
        match obj.class_name.as_ref() {
            "ParamValueSetAString" => {
                let Some(items) = obj.fields.array_field("m_paramSet") else {
                    continue;
                };
                for item in items {
                    let Some(row) = item.as_obj() else {
                        continue;
                    };
                    let Some(pid) = row.elem_id("m_paramId") else {
                        continue;
                    };
                    let Some(text) = row.str_field("m_value").filter(|s| !s.is_empty()) else {
                        continue;
                    };
                    match pid {
                        -1_152_342 => entry.schema_name = Some(text.to_owned()),
                        -1_150_481 => entry.description = Some(text.to_owned()),
                        -1_150_466 => entry.name = Some(text.to_owned()),
                        -1_150_465 => entry.material_class = Some(text.to_owned()),
                        -1_152_340 => entry.source = Some(text.to_owned()),
                        _ => {}
                    }
                }
            }
            "ParamValueSetInt" => {
                let Some(items) = obj.fields.array_field("m_paramSet") else {
                    continue;
                };
                for item in items {
                    let Some(row) = item.as_obj() else {
                        continue;
                    };
                    let Some(pid) = row.elem_id("m_paramId") else {
                        continue;
                    };
                    let Some(val) = row.i64_field("m_value") else {
                        continue;
                    };
                    match pid {
                        -1_140_322 => entry.behavior = Some(val),
                        -1_150_464 => asset_class = Some(val),
                        _ => {}
                    }
                }
            }
            "ParamValueSetDouble" => {
                let Some(items) = obj.fields.array_field("m_paramSet") else {
                    continue;
                };
                for item in items {
                    let Some(row) = item.as_obj() else {
                        continue;
                    };
                    let Some(pid) = row.elem_id("m_paramId") else {
                        continue;
                    };
                    let Some(raw) = row.f64_field("m_value").filter(|v| v.is_finite()) else {
                        continue;
                    };
                    match pid {
                        -1_152_313 if raw != 0.0 => {
                            entry.density_kg_m3 = Some(units::density_kg_per_m3(raw));
                        }
                        -1_152_312 if raw != 0.0 => {
                            entry.specific_heat_j_kgk = Some(units::specific_heat_j_per_kgk(raw));
                        }
                        -1_152_308 if raw != 0.0 => {
                            entry.thermal_conductivity_w_mk =
                                Some(units::thermal_conductivity_w_per_mk(raw));
                        }
                        -1_152_307 | -1_140_415 | -1_140_312 if raw != 0.0 => {
                            if entry.thermal_expansion_per_k.is_none() {
                                entry.thermal_expansion_per_k = Some(raw);
                            }
                        }
                        -1_152_302 | -1_140_302 if raw != 0.0 => {
                            if entry.young_modulus_pa.is_none() {
                                entry.young_modulus_pa = Some(units::pressure_pa(raw));
                            }
                        }
                        -1_152_305 | -1_140_308 if raw != 0.0 => {
                            if entry.shear_modulus_pa.is_none() {
                                entry.shear_modulus_pa = Some(units::pressure_pa(raw));
                            }
                        }
                        -1_152_304 | -1_140_305 => {
                            if entry.poisson_ratio.is_none() {
                                entry.poisson_ratio = Some(raw);
                            }
                        }
                        -1_152_320 if raw >= 0.0 => {
                            entry.emissivity = Some(raw);
                        }
                        -1_152_328 if raw >= 0.0 => {
                            entry.porosity = Some(raw);
                        }
                        // Metal minimum yield stress (`-1140318`), minimum tensile
                        // strength (`-1140319`), and concrete compressive strength
                        // (`-1140314`). Gated below by `StructuralAssetClass`
                        // (`-1150464`) because non-matching classes carry defaults.
                        -1_140_318 if raw != 0.0 => {
                            metal_yield_pa = Some(units::pressure_pa(raw));
                        }
                        -1_140_319 if raw != 0.0 => {
                            metal_tensile_pa = Some(units::pressure_pa(raw));
                        }
                        -1_140_314 if raw != 0.0 => {
                            concrete_comp_pa = Some(units::pressure_pa(raw));
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    if asset_class == Some(3) {
        entry.yield_strength_pa = metal_yield_pa;
        entry.tensile_strength_pa = metal_tensile_pa;
    } else if asset_class == Some(4) {
        entry.compressive_strength_pa = concrete_comp_pa;
    }

    model.property_sets.insert(elem.id, entry);
}

/// Handles a `FillPatternElem` record.
pub(crate) fn handle_fill_pattern(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    model: &mut RvtModel,
) {
    let Some(fp_obj) = graph
        .objects
        .iter()
        .find(|o| o.class_name.as_ref() == "FillPattern")
    else {
        return;
    };
    let name = fp_obj
        .field("m_name")
        .and_then(FieldValue::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let target = fp_obj.field("m_fpTarget").and_then(FieldValue::as_i64);
    let orientation = fp_obj.field("m_fpOrientation").and_then(FieldValue::as_i64);
    let scale = fp_obj.field("m_scale").and_then(FieldValue::as_f64);
    let grid_count = fp_obj
        .field("m_gridsArr")
        .and_then(FieldValue::as_array)
        .map_or(0, <[FieldValue]>::len);
    model.fill_patterns.insert(
        elem.id,
        FillPatternEntry {
            id: elem.id,
            name,
            target,
            orientation,
            scale,
            grid_count,
        },
    );
}

/// Handles a `LinePatternElem` record.
pub(crate) fn handle_line_pattern(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    model: &mut RvtModel,
) {
    let Some(lp_obj) = graph
        .objects
        .iter()
        .find(|o| o.class_name.as_ref() == "LinePattern")
    else {
        return;
    };
    let name = lp_obj
        .field("m_name")
        .and_then(FieldValue::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let mut segments = Vec::new();
    if let Some(arr) = lp_obj.field("m_segments").and_then(FieldValue::as_array) {
        for seg in arr {
            if let Some(obj) = seg.as_obj() {
                let kind = obj.i64_field("m_type").unwrap_or(0);
                let len_ft = obj.f64_field("m_length").unwrap_or(0.0);
                segments.push((kind, len_ft * crate::space::FEET_TO_MM));
            }
        }
    }
    model.line_patterns.insert(
        elem.id,
        LinePatternEntry {
            id: elem.id,
            name,
            segments,
        },
    );
}

/// Extracts type-level material assignments from `FamilySymbol`, curtain
/// mullions/panels, continuous footings, compound host types, stair types, and
/// railing types.
pub(crate) fn capture_type_materials(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    model: &mut RvtModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    match elem.class_name.as_str() {
        "FamilySymbol" => {
            if let Some(map_arr) = root
                .field("m_geomTag2MaterialId")
                .and_then(FieldValue::as_array)
            {
                let mut geom_materials = Vec::with_capacity(map_arr.len());
                for pair in map_arr {
                    if let Some(obj) = pair.as_obj() {
                        let tag = obj.get("first").and_then(FieldValue::as_i64);
                        let mat = opt_pos_id(obj.get("second"));
                        if let Some(tag) = tag {
                            geom_materials.push((tag, mat));
                        }
                    }
                }
                if !geom_materials.is_empty() {
                    let entry =
                        model
                            .type_materials
                            .entry(elem.id)
                            .or_insert_with(|| TypeMaterialEntry {
                                type_id: elem.id,
                                class_name: elem.class_name.clone(),
                                ..TypeMaterialEntry::default()
                            });
                    entry.geom_tag_materials = geom_materials;
                }
            }
        }
        "SysMullionFamSym" | "SysPanelFamSym" | "ContFootingType" | "TopRailType"
        | "HandRailType" | "StairsSupportType" => {
            let mat_id = opt_pos_id(root.field("m_renderStyleId"))
                .or_else(|| opt_pos_id(root.field("m_materialId")));
            if let Some(mat_id) = mat_id {
                let entry =
                    model
                        .type_materials
                        .entry(elem.id)
                        .or_insert_with(|| TypeMaterialEntry {
                            type_id: elem.id,
                            class_name: elem.class_name.clone(),
                            ..TypeMaterialEntry::default()
                        });
                entry.primary_material_id = Some(mat_id);
            }
        }
        "BasicWallType" | "FloorAttributes" | "RoofAttributes" | "CompoundCeilingType" => {
            if let Some(cs) = graph
                .objects
                .iter()
                .find(|o| o.class_name.as_ref() == "CompoundStructure")
            {
                let mut layers = Vec::new();
                if let Some(arr) = cs.field("m_layers").and_then(FieldValue::as_array) {
                    for layer in arr {
                        if let Some(obj) = layer.as_obj() {
                            let width_ft = obj.f64_field("m_layerWidth").unwrap_or(0.0);
                            let function = obj.i64_field("m_layerFunction");
                            let material_id = opt_pos_id(obj.get("m_materialId"));
                            layers.push(CompoundLayerEntry {
                                width_mm: width_ft * crate::space::FEET_TO_MM,
                                function,
                                material_id,
                            });
                        }
                    }
                }
                if !layers.is_empty() {
                    let entry =
                        model
                            .type_materials
                            .entry(elem.id)
                            .or_insert_with(|| TypeMaterialEntry {
                                type_id: elem.id,
                                class_name: elem.class_name.clone(),
                                ..TypeMaterialEntry::default()
                            });
                    entry.layers = layers;
                }
            }
        }
        "StairsRunType" => {
            let mut mats = Vec::new();
            for (flag, field) in [
                ("m_hasTread", "m_treadMaterialId"),
                ("m_hasRiser", "m_riserMaterialId"),
                ("m_hasMonolithicSupport", "m_runMaterialId"),
            ] {
                if root.field(flag).and_then(FieldValue::as_bool) == Some(true) {
                    mats.push(opt_pos_id(root.field(field)));
                }
            }
            if !mats.is_empty() {
                let entry =
                    model
                        .type_materials
                        .entry(elem.id)
                        .or_insert_with(|| TypeMaterialEntry {
                            type_id: elem.id,
                            class_name: elem.class_name.clone(),
                            ..TypeMaterialEntry::default()
                        });
                entry.part_material_ids = mats;
            }
        }
        "StairsLandingType" => {
            let mut mats = Vec::new();
            if root
                .field("m_hasMonolithicSupport")
                .and_then(FieldValue::as_bool)
                == Some(true)
            {
                mats.push(opt_pos_id(root.field("m_landingMaterialId")));
            }
            if root.field("m_hasTread").and_then(FieldValue::as_bool) == Some(true)
                && root
                    .field("m_useSameTriserAsRun")
                    .and_then(FieldValue::as_bool)
                    != Some(true)
            {
                mats.push(opt_pos_id(root.field("m_treadMaterialId")));
            }
            if !mats.is_empty() {
                let entry =
                    model
                        .type_materials
                        .entry(elem.id)
                        .or_insert_with(|| TypeMaterialEntry {
                            type_id: elem.id,
                            class_name: elem.class_name.clone(),
                            ..TypeMaterialEntry::default()
                        });
                entry.part_material_ids = mats;
            }
        }
        "StairsRailingAttr" => {
            let mut mats = Vec::new();
            for obj in &graph.objects {
                match obj.class_name.as_ref() {
                    "NonContinuousRailInfo" => {
                        mats.push(opt_pos_id(obj.field("m_materialId")));
                    }
                    "RailStructure" => {
                        if let Some(arr) = obj.field("m_materialIds").and_then(FieldValue::as_array)
                        {
                            for v in arr {
                                mats.push(opt_pos_id(Some(v)));
                            }
                        }
                    }
                    _ => {}
                }
            }
            if !mats.is_empty() {
                let entry =
                    model
                        .type_materials
                        .entry(elem.id)
                        .or_insert_with(|| TypeMaterialEntry {
                            type_id: elem.id,
                            class_name: elem.class_name.clone(),
                            ..TypeMaterialEntry::default()
                        });
                entry.part_material_ids = mats;
            }
        }
        _ => {}
    }
}
