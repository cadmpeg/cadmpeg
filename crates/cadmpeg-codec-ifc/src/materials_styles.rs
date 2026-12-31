// SPDX-License-Identifier: Apache-2.0
//! Material definitions, `IFCMATERIALPROPERTIES` physical data lowering,
//! and surface-style appearance indexing/binding for IFC projection.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, BodyId, OccurrenceId, PhysicalMaterialId, TessellationId,
};
use cadmpeg_ir::part21::strings::DirectText;
use cadmpeg_ir::physics::material_data::{
    ElasticModel, MaterialAxes, MaterialConditions, MaterialData, MaterialProperty, MaterialValue,
};
use cadmpeg_ir::physics::{PhysicalMaterial, KG_PER_M3_TO_KG_PER_MM3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, Fraction, PositiveReal};
use cadmpeg_ir::topology::Color;

use crate::loss::IfcLossCode;
use crate::parse::{EntityGraph, EntityRecord, IfcValue};
use crate::units;

const MM_TO_M: f64 = 1e-3;
const MM2_TO_M2: f64 = 1e-6;
const MM3_TO_M3: f64 = 1e-9;

#[derive(Debug, Clone)]
pub(crate) struct StyleInfo {
    pub(crate) style_id: u64,
    pub(crate) name: Option<String>,
    pub(crate) color: Color,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct MaterialInfo {
    pub(crate) primary_ifc_id: Option<u64>,
    pub(crate) name: Option<String>,
    pub(crate) category: Option<String>,
    pub(crate) layers: Vec<String>,
    pub(crate) constituents: Vec<String>,
    pub(crate) profiles: Vec<String>,
    pub(crate) style: Option<StyleInfo>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct MaterialPropsInfo {
    density_kg_m3: Option<f64>,
    young_modulus_pa: Option<f64>,
    poisson_ratio: Option<f64>,
    shear_modulus_pa: Option<f64>,
    thermal_conductivity_w_mk: Option<f64>,
    specific_heat_j_kgk: Option<f64>,
}

impl MaterialPropsInfo {
    pub(crate) fn is_empty(&self) -> bool {
        self.density_kg_m3.is_none()
            && self.young_modulus_pa.is_none()
            && self.poisson_ratio.is_none()
            && self.shear_modulus_pa.is_none()
            && self.thermal_conductivity_w_mk.is_none()
            && self.specific_heat_j_kgk.is_none()
    }
}

pub(crate) fn ensure_appearance(
    ir: &mut CadIr,
    emitted: &mut BTreeMap<u64, AppearanceId>,
    style: &StyleInfo,
) -> Result<AppearanceId, CodecError> {
    if let Some(existing) = emitted.get(&style.style_id) {
        return Ok(existing.clone());
    }
    let id = AppearanceId::mint(format!("ifc:model:appearance#style-{}", style.style_id))
        .map_err(|e| CodecError::malformed(format_args!("appearance id: {e}")))?;
    let mut app = Appearance::of_color(id.clone(), "IfcSurfaceStyleRendering", style.color);
    app.name.clone_from(&style.name);
    ir.model.appearances.push(app);
    emitted.insert(style.style_id, id.clone());
    Ok(id)
}

pub(crate) fn emit_body_binding(
    ir: &mut CadIr,
    emitted: &mut BTreeMap<u64, AppearanceId>,
    bound_targets: &mut BTreeSet<String>,
    key: &str,
    body_id: BodyId,
    style: &StyleInfo,
) -> Result<(), CodecError> {
    if !bound_targets.insert(body_id.as_str().to_owned()) {
        return Ok(());
    }
    let app_id = ensure_appearance(ir, emitted, style)?;
    let bind_id = AppearanceBindingId::mint(format!("ifc:model:appearance_binding#{key}"))
        .map_err(|e| CodecError::malformed(format_args!("binding id: {e}")))?;
    ir.model.appearance_bindings.push(AppearanceBinding::new(
        bind_id,
        AppearanceTarget::Body(body_id),
        app_id,
    ));
    Ok(())
}

pub(crate) fn emit_tess_binding(
    ir: &mut CadIr,
    emitted: &mut BTreeMap<u64, AppearanceId>,
    bound_targets: &mut BTreeSet<String>,
    key: &str,
    tess_id: TessellationId,
    style: &StyleInfo,
) -> Result<(), CodecError> {
    if !bound_targets.insert(tess_id.as_str().to_owned()) {
        return Ok(());
    }
    let app_id = ensure_appearance(ir, emitted, style)?;
    let bind_id = AppearanceBindingId::mint(format!("ifc:model:appearance_binding#{key}"))
        .map_err(|e| CodecError::malformed(format_args!("binding id: {e}")))?;
    ir.model.appearance_bindings.push(AppearanceBinding::new(
        bind_id,
        AppearanceTarget::Tessellation(tess_id),
        app_id,
    ));
    Ok(())
}

pub(crate) fn emit_occ_binding(
    ir: &mut CadIr,
    emitted: &mut BTreeMap<u64, AppearanceId>,
    bound_targets: &mut BTreeSet<String>,
    key: &str,
    occ_id: OccurrenceId,
    style: &StyleInfo,
) -> Result<(), CodecError> {
    if !bound_targets.insert(occ_id.as_str().to_owned()) {
        return Ok(());
    }
    let app_id = ensure_appearance(ir, emitted, style)?;
    let bind_id = AppearanceBindingId::mint(format!("ifc:model:appearance_binding#{key}"))
        .map_err(|e| CodecError::malformed(format_args!("binding id: {e}")))?;
    let mut binding = AppearanceBinding::new(bind_id, AppearanceTarget::Occurrence(occ_id), app_id);
    binding.precedence = Some(AppearancePrecedence::Outer);
    ir.model.appearance_bindings.push(binding);
    Ok(())
}

pub(crate) fn ensure_physical_material(
    ir: &mut CadIr,
    emitted: &mut BTreeMap<u64, PhysicalMaterialId>,
    mat_ifc_id: u64,
    name: Option<&str>,
    props: &MaterialPropsInfo,
) -> Result<PhysicalMaterialId, CodecError> {
    if let Some(existing) = emitted.get(&mat_ifc_id) {
        return Ok(existing.clone());
    }
    let id = PhysicalMaterialId::mint(format!("ifc:model:physical_material#mat-{mat_ifc_id}"))
        .map_err(|e| CodecError::malformed(format_args!("physical material id: {e}")))?;
    let density = props
        .density_kg_m3
        .and_then(|d| PositiveReal::new(d * KG_PER_M3_TO_KG_PER_MM3));

    let mut data_props = Vec::new();
    if let Some(d) = density {
        data_props.push(MaterialProperty::new(
            MaterialValue::Density { density: d },
            MaterialConditions::default(),
        ));
    }
    if let (Some(e_val), Some(nu_val)) = (props.young_modulus_pa, props.poisson_ratio) {
        if let (Some(young_modulus), Some(poisson_ratio)) =
            (PositiveReal::new(e_val), FiniteReal::new(nu_val))
        {
            data_props.push(MaterialProperty::new(
                MaterialValue::Elasticity {
                    model: ElasticModel::Isotropic {
                        young_modulus,
                        poisson_ratio,
                    },
                },
                MaterialConditions::default(),
            ));
        }
    } else if let Some(e_val) = props.young_modulus_pa {
        if let Some(pressure) = PositiveReal::new(e_val) {
            data_props.push(MaterialProperty::new(
                MaterialValue::TensileModulus { pressure },
                MaterialConditions::default(),
            ));
        }
    }
    if let Some(g_val) = props.shear_modulus_pa {
        if let Some(pressure) = PositiveReal::new(g_val) {
            data_props.push(MaterialProperty::new(
                MaterialValue::ShearModulus { pressure },
                MaterialConditions::default(),
            ));
        }
    }
    if let Some(k_val) = props.thermal_conductivity_w_mk {
        if let Some(k) = PositiveReal::new(k_val) {
            data_props.push(MaterialProperty::new(
                MaterialValue::ThermalConductivity {
                    axes: MaterialAxes::Principal,
                    conductivity: [k, k, k],
                },
                MaterialConditions::default(),
            ));
        }
    }
    if let Some(cp_val) = props.specific_heat_j_kgk {
        if let Some(heat) = PositiveReal::new(cp_val) {
            data_props.push(MaterialProperty::new(
                MaterialValue::SpecificHeat { heat },
                MaterialConditions::default(),
            ));
        }
    }

    let data = (!data_props.is_empty()).then(|| {
        Box::new(MaterialData {
            properties: data_props,
            ..MaterialData::default()
        })
    });

    ir.model.physical_materials.push(PhysicalMaterial {
        name: name.map(str::to_owned),
        density,
        data,
        ..PhysicalMaterial::new(id.clone())
    });
    emitted.insert(mat_ifc_id, id.clone());
    Ok(id)
}

pub(crate) fn index_material_properties(
    graph: &EntityGraph,
    project_id: Option<u64>,
    direct: DirectText,
    losses: &mut Vec<LossNote>,
) -> BTreeMap<u64, MaterialPropsInfo> {
    let (default_density_scale, default_pressure_scale) =
        resolve_derived_material_scales(graph, project_id, direct);

    let mut out: BTreeMap<u64, MaterialPropsInfo> = BTreeMap::new();
    for &mp_id in graph.ids_of_type("IFCMATERIALPROPERTIES") {
        let Some(mp) = graph.get(mp_id) else {
            continue;
        };
        let Some(prop_refs) = mp.list_arg(2) else {
            continue;
        };
        let Some(mat_id) = mp.ref_arg(3) else {
            continue;
        };
        let entry = out.entry(mat_id).or_default();
        for pref in prop_refs {
            let Some(pid) = pref.as_ref_id() else {
                continue;
            };
            let Some(prop) = graph.get(pid) else {
                continue;
            };
            if prop.type_name != "IFCPROPERTYSINGLEVALUE" {
                continue;
            }
            let Some(prop_name) = prop.string_arg(0, direct, losses) else {
                continue;
            };
            let Some(nominal) = prop.arg(2) else {
                continue;
            };
            let Some(raw_num) = nominal.as_number() else {
                continue;
            };
            if !raw_num.is_finite() {
                continue;
            }
            let unit_ref = prop.ref_arg(3);
            let key = prop_name.to_ascii_lowercase().replace(['_', ' '], "");
            match key.as_str() {
                "massdensity" | "density" => {
                    let scale = unit_ref
                        .and_then(|uid| derived_unit_to_si_scale(graph, uid, direct))
                        .unwrap_or(default_density_scale);
                    let val = raw_num * scale;
                    if val.is_finite() && val > 0.0 {
                        entry.density_kg_m3 = Some(val);
                    }
                }
                "youngmodulus" | "youngsmodulus" | "elasticmodulus" => {
                    let scale = unit_ref
                        .and_then(|uid| derived_unit_to_si_scale(graph, uid, direct))
                        .unwrap_or(default_pressure_scale);
                    let val = raw_num * scale;
                    if val.is_finite() && val > 0.0 {
                        entry.young_modulus_pa = Some(val);
                    }
                }
                "poissonratio" | "poissonsratio" => {
                    entry.poisson_ratio = Some(raw_num);
                }
                "shearmodulus" => {
                    let scale = unit_ref
                        .and_then(|uid| derived_unit_to_si_scale(graph, uid, direct))
                        .unwrap_or(default_pressure_scale);
                    let val = raw_num * scale;
                    if val.is_finite() && val > 0.0 {
                        entry.shear_modulus_pa = Some(val);
                    }
                }
                "thermalconductivity" => {
                    let scale = unit_ref
                        .and_then(|uid| derived_unit_to_si_scale(graph, uid, direct))
                        .unwrap_or(1.0);
                    let val = raw_num * scale;
                    if val.is_finite() && val > 0.0 {
                        entry.thermal_conductivity_w_mk = Some(val);
                    }
                }
                "specificheatcapacity" | "specificheat" => {
                    let scale = unit_ref
                        .and_then(|uid| derived_unit_to_si_scale(graph, uid, direct))
                        .unwrap_or(1.0);
                    let val = raw_num * scale;
                    if val.is_finite() && val > 0.0 {
                        entry.specific_heat_j_kgk = Some(val);
                    }
                }
                _ => {}
            }
        }
    }
    out
}

fn resolve_derived_material_scales(
    graph: &EntityGraph,
    project_id: Option<u64>,
    direct: DirectText,
) -> (f64, f64) {
    let mut density_scale = 1.0;
    let mut pressure_scale = 1.0;
    let assignment_id = project_id
        .and_then(|id| graph.get(id))
        .and_then(|rec| rec.ref_arg(8))
        .or_else(|| graph.ids_of_type("IFCUNITASSIGNMENT").first().copied());
    let Some(assignment_id) = assignment_id else {
        return (density_scale, pressure_scale);
    };
    let Some(assignment) = graph.get(assignment_id) else {
        return (density_scale, pressure_scale);
    };
    let Some(unit_refs) = assignment.list_arg(0) else {
        return (density_scale, pressure_scale);
    };
    for uval in unit_refs {
        let Some(uid) = uval.as_ref_id() else {
            continue;
        };
        let Some(urec) = graph.get(uid) else {
            continue;
        };
        if urec.type_name == "IFCDERIVEDUNIT" {
            match urec.enum_arg(1) {
                Some("MASSDENSITYUNIT") => {
                    if let Some(s) = derived_unit_to_si_scale(graph, uid, direct) {
                        density_scale = s;
                    }
                }
                Some("MODULUSOFELASTICITYUNIT" | "PRESSUREUNIT") => {
                    if let Some(s) = derived_unit_to_si_scale(graph, uid, direct) {
                        pressure_scale = s;
                    }
                }
                _ => {}
            }
        } else if urec.type_name == "IFCSIUNIT" && urec.enum_arg(1) == Some("PRESSUREUNIT") {
            if let Some(s) = pressure_si_unit_to_pa(urec) {
                pressure_scale = s;
            }
        }
    }
    (density_scale, pressure_scale)
}

fn derived_unit_to_si_scale(graph: &EntityGraph, unit_id: u64, direct: DirectText) -> Option<f64> {
    let rec = graph.get(unit_id)?;
    if rec.type_name == "IFCSIUNIT" {
        return if rec.enum_arg(1) == Some("PRESSUREUNIT") {
            pressure_si_unit_to_pa(rec)
        } else {
            None
        };
    }
    if rec.type_name != "IFCDERIVEDUNIT" {
        return None;
    }
    let elems = rec.list_arg(0)?;
    let mut factor = 1.0;
    for elem_val in elems {
        let elem_id = elem_val.as_ref_id()?;
        let elem = graph.get(elem_id)?;
        if elem.type_name != "IFCDERIVEDUNITELEMENT" {
            return None;
        }
        let base_id = elem.ref_arg(0)?;
        let exp = elem.arg(1).and_then(IfcValue::as_int)?;
        let base_scale = if let Some((utype, f, _)) =
            units::resolve_single_unit(graph, base_id, direct)
        {
            match utype.as_str() {
                "LENGTHUNIT" => f * MM_TO_M,
                "AREAUNIT" => f * MM2_TO_M2,
                "VOLUMEUNIT" => f * MM3_TO_M3,
                "MASSUNIT" | "TIMEUNIT" => f,
                _ => return None,
            }
        } else {
            let base_rec = graph.get(base_id)?;
            if base_rec.type_name == "IFCSIUNIT" && base_rec.enum_arg(1) == Some("PRESSUREUNIT") {
                pressure_si_unit_to_pa(base_rec)?
            } else {
                return None;
            }
        };
        let exp_i32 = i32::try_from(exp).ok()?;
        let pow = base_scale.powi(exp_i32);
        if !pow.is_finite() || pow <= 0.0 {
            return None;
        }
        factor *= pow;
    }
    (factor.is_finite() && factor > 0.0).then_some(factor)
}

fn pressure_si_unit_to_pa(rec: &EntityRecord) -> Option<f64> {
    if rec.enum_arg(3) != Some("PASCAL") {
        return None;
    }
    let scale = match rec.enum_arg(2) {
        None => 1.0,
        Some("KILO") => 1e3,
        Some("MEGA") => 1e6,
        Some("GIGA") => 1e9,
        Some("MILLI") => 1e-3,
        _ => return None,
    };
    Some(scale)
}

pub(crate) fn index_styled_items(
    graph: &EntityGraph,
    direct: DirectText,
    losses: &mut Vec<LossNote>,
) -> BTreeMap<u64, StyleInfo> {
    let mut map = BTreeMap::new();
    for &styled_id in graph.ids_of_type("IFCSTYLEDITEM") {
        let Some(rec) = graph.get(styled_id) else {
            continue;
        };
        let Some(geom_id) = rec.ref_arg(0) else {
            continue;
        };
        let Some(styles) = rec.list_arg(1) else {
            continue;
        };
        if let Some(info) = extract_surface_style_from_list(graph, styles, direct, losses) {
            map.insert(geom_id, info);
        }
    }
    map
}

pub(crate) fn index_material_styles(
    graph: &EntityGraph,
    style_by_geom_item: &BTreeMap<u64, StyleInfo>,
    direct: DirectText,
    losses: &mut Vec<LossNote>,
) -> BTreeMap<u64, StyleInfo> {
    let mut map = BTreeMap::new();
    for &mdr_id in graph.ids_of_type("IFCMATERIALDEFINITIONREPRESENTATION") {
        let Some(mdr) = graph.get(mdr_id) else {
            continue;
        };
        let Some(reps) = mdr.list_arg(2) else {
            continue;
        };
        let Some(mat_id) = mdr.ref_arg(3) else {
            continue;
        };
        for rep_val in reps {
            let Some(rep_id) = rep_val.as_ref_id() else {
                continue;
            };
            let Some(rep) = graph.get(rep_id) else {
                continue;
            };
            if rep.type_name != "IFCSTYLEDREPRESENTATION" {
                continue;
            }
            let Some(items) = rep.list_arg(3) else {
                continue;
            };
            for item_val in items {
                let Some(item_id) = item_val.as_ref_id() else {
                    continue;
                };
                if let Some(info) = style_by_geom_item.get(&item_id) {
                    map.insert(mat_id, info.clone());
                    break;
                }
                if let Some(item_rec) = graph.get(item_id) {
                    if item_rec.type_name == "IFCSTYLEDITEM" {
                        if let Some(styles) = item_rec.list_arg(1) {
                            if let Some(info) =
                                extract_surface_style_from_list(graph, styles, direct, losses)
                            {
                                map.insert(mat_id, info);
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
    map
}

fn extract_surface_style_from_list(
    graph: &EntityGraph,
    styles: &[IfcValue],
    direct: DirectText,
    losses: &mut Vec<LossNote>,
) -> Option<StyleInfo> {
    for val in styles {
        let Some(id) = val.as_ref_id() else {
            continue;
        };
        let Some(rec) = graph.get(id) else {
            continue;
        };
        match rec.type_name.as_str() {
            "IFCPRESENTATIONSTYLEASSIGNMENT" => {
                if let Some(inner) = rec.list_arg(0) {
                    if let Some(found) =
                        extract_surface_style_from_list(graph, inner, direct, losses)
                    {
                        return Some(found);
                    }
                }
            }
            "IFCSURFACESTYLE" => {
                let style_name = rec.string_arg(0, direct, losses);
                let Some(elem_list) = rec.list_arg(2) else {
                    continue;
                };
                for elem_val in elem_list {
                    let Some(elem_id) = elem_val.as_ref_id() else {
                        continue;
                    };
                    let Some(elem) = graph.get(elem_id) else {
                        continue;
                    };
                    if elem.type_name == "IFCSURFACESTYLERENDERING"
                        || elem.type_name == "IFCSURFACESTYLESHADING"
                    {
                        let Some(col_id) = elem.ref_arg(0) else {
                            continue;
                        };
                        let Some(col_rec) = graph.get(col_id) else {
                            continue;
                        };
                        if col_rec.type_name != "IFCCOLOURRGB" {
                            continue;
                        }
                        let (Some(r), Some(g), Some(b)) = (
                            col_rec.number_arg(1),
                            col_rec.number_arg(2),
                            col_rec.number_arg(3),
                        ) else {
                            continue;
                        };
                        let stated = elem.number_arg(1).unwrap_or(0.0);
                        let alpha = Fraction::new(stated).map_or_else(
                            || {
                                losses.push(IfcLossCode::MaterialUnsupported.note(format!(
                                    "surface style #{elem_id} has a transparency {stated} outside 0 to 1; read as opaque"
                                )));
                                1.0
                            },
                            |transparency| transparency.complement().get(),
                        );
                        let Some(color) = Color::new(
                            r.clamp(0.0, 1.0),
                            g.clamp(0.0, 1.0),
                            b.clamp(0.0, 1.0),
                            alpha,
                        ) else {
                            continue;
                        };
                        return Some(StyleInfo {
                            style_id: elem_id,
                            name: style_name,
                            color,
                        });
                    }
                }
            }
            _ => {}
        }
    }
    None
}

pub(crate) fn resolve_type_style(
    graph: &EntityGraph,
    type_ids: &[u64],
    style_by_geom_item: &BTreeMap<u64, StyleInfo>,
) -> Option<StyleInfo> {
    for &type_id in type_ids {
        let Some(type_rec) = graph.get(type_id) else {
            continue;
        };
        let Some(rep_maps) = type_rec.list_arg(6) else {
            continue;
        };
        for map_val in rep_maps {
            let Some(map_id) = map_val.as_ref_id() else {
                continue;
            };
            let Some(map_rec) = graph.get(map_id) else {
                continue;
            };
            let Some(rep_id) = map_rec.ref_arg(1) else {
                continue;
            };
            let Some(rep) = graph.get(rep_id) else {
                continue;
            };
            if let Some(items) = rep.list_arg(3) {
                for item_val in items {
                    if let Some(item_id) = item_val.as_ref_id() {
                        if let Some(style) = style_by_geom_item.get(&item_id) {
                            return Some(style.clone());
                        }
                    }
                }
            }
        }
    }
    None
}

pub(crate) fn resolve_effective_material(
    graph: &EntityGraph,
    obj_id: u64,
    type_ids: &[u64],
    material_by_obj: &BTreeMap<u64, u64>,
    material_style_by_mat: &BTreeMap<u64, StyleInfo>,
    direct: DirectText,
    losses: &mut Vec<LossNote>,
) -> Option<MaterialInfo> {
    let mat_id = material_by_obj.get(&obj_id).copied().or_else(|| {
        type_ids
            .iter()
            .find_map(|tid| material_by_obj.get(tid).copied())
    })?;
    decode_material_info(graph, mat_id, material_style_by_mat, direct, losses)
}

fn decode_material_info(
    graph: &EntityGraph,
    mat_id: u64,
    material_style_by_mat: &BTreeMap<u64, StyleInfo>,
    direct: DirectText,
    losses: &mut Vec<LossNote>,
) -> Option<MaterialInfo> {
    let rec = graph.get(mat_id)?;
    let mut info = MaterialInfo {
        style: material_style_by_mat.get(&mat_id).cloned(),
        ..MaterialInfo::default()
    };
    match rec.type_name.as_str() {
        "IFCMATERIAL" => {
            info.primary_ifc_id = Some(mat_id);
            info.name = rec.string_arg(0, direct, losses);
            info.category = rec.string_arg(2, direct, losses);
            Some(info)
        }
        "IFCMATERIALLAYERSETUSAGE" => {
            let set_id = rec.ref_arg(0)?;
            let mut inner =
                decode_material_info(graph, set_id, material_style_by_mat, direct, losses)?;
            if inner.style.is_none() {
                inner.style = info.style;
            }
            Some(inner)
        }
        "IFCMATERIALLAYERSET" => {
            info.name = rec.string_arg(1, direct, losses);
            if let Some(layer_refs) = rec.list_arg(0) {
                for lref in layer_refs {
                    let Some(lid) = lref.as_ref_id() else {
                        continue;
                    };
                    let Some(layer) = graph.get(lid) else {
                        continue;
                    };
                    if layer.type_name != "IFCMATERIALLAYER" {
                        continue;
                    }
                    let mat_ref = layer.ref_arg(0);
                    if info.primary_ifc_id.is_none() {
                        info.primary_ifc_id = mat_ref;
                    }
                    let mat_name = mat_ref
                        .and_then(|mid| graph.get(mid))
                        .and_then(|m| m.string_arg(0, direct, losses));
                    if info.style.is_none() {
                        info.style = layer
                            .ref_arg(0)
                            .and_then(|mid| material_style_by_mat.get(&mid).cloned());
                    }
                    if let Some(name) = mat_name {
                        if let Some(thickness) = layer.number_arg(1) {
                            info.layers.push(format!("{name}:{thickness}"));
                        } else {
                            info.layers.push(name);
                        }
                    }
                }
            }
            Some(info)
        }
        "IFCMATERIALCONSTITUENTSET" => {
            info.name = rec.string_arg(0, direct, losses);
            if let Some(const_refs) = rec.list_arg(2) {
                for cref in const_refs {
                    let Some(cid) = cref.as_ref_id() else {
                        continue;
                    };
                    let Some(c) = graph.get(cid) else {
                        continue;
                    };
                    if c.type_name != "IFCMATERIALCONSTITUENT" {
                        continue;
                    }
                    let cname = c.string_arg(0, direct, losses);
                    let mref = c.ref_arg(2);
                    if info.primary_ifc_id.is_none() {
                        info.primary_ifc_id = mref;
                    }
                    let mname = mref
                        .and_then(|mid| graph.get(mid))
                        .and_then(|m| m.string_arg(0, direct, losses));
                    if info.style.is_none() {
                        info.style = c
                            .ref_arg(2)
                            .and_then(|mid| material_style_by_mat.get(&mid).cloned());
                    }
                    match (cname, mname) {
                        (Some(cn), Some(mn)) => info.constituents.push(format!("{cn}={mn}")),
                        (Some(cn), None) => info.constituents.push(cn),
                        (None, Some(mn)) => info.constituents.push(mn),
                        (None, None) => {}
                    }
                }
            }
            Some(info)
        }
        "IFCMATERIALLIST" => {
            if let Some(mat_refs) = rec.list_arg(0) {
                for mref in mat_refs {
                    let Some(mid) = mref.as_ref_id() else {
                        continue;
                    };
                    if info.primary_ifc_id.is_none() {
                        info.primary_ifc_id = Some(mid);
                    }
                    if info.style.is_none() {
                        info.style = material_style_by_mat.get(&mid).cloned();
                    }
                    if let Some(m) = graph.get(mid).and_then(|m| m.string_arg(0, direct, losses)) {
                        info.layers.push(m);
                    }
                }
            }
            Some(info)
        }
        "IFCMATERIALPROFILESETUSAGE" => {
            let set_id = rec.ref_arg(0)?;
            let mut inner =
                decode_material_info(graph, set_id, material_style_by_mat, direct, losses)?;
            if inner.style.is_none() {
                inner.style = info.style;
            }
            Some(inner)
        }
        "IFCMATERIALPROFILESET" => {
            info.name = rec.string_arg(0, direct, losses);
            if let Some(prof_refs) = rec.list_arg(2) {
                for pref in prof_refs {
                    let Some(pid) = pref.as_ref_id() else {
                        continue;
                    };
                    if let Some(entry) = format_material_profile(
                        graph,
                        pid,
                        material_style_by_mat,
                        &mut info.style,
                        &mut info.primary_ifc_id,
                        direct,
                        losses,
                    ) {
                        info.profiles.push(entry);
                    }
                }
            }
            Some(info)
        }
        "IFCMATERIALPROFILE" => {
            info.name = rec.string_arg(0, direct, losses);
            if let Some(entry) = format_material_profile(
                graph,
                mat_id,
                material_style_by_mat,
                &mut info.style,
                &mut info.primary_ifc_id,
                direct,
                losses,
            ) {
                info.profiles.push(entry);
            }
            Some(info)
        }
        other => {
            losses.push(IfcLossCode::MaterialUnsupported.note(format!(
                "unsupported material association entity {other} #{mat_id}"
            )));
            None
        }
    }
}

fn format_material_profile(
    graph: &EntityGraph,
    prof_id: u64,
    material_style_by_mat: &BTreeMap<u64, StyleInfo>,
    style_slot: &mut Option<StyleInfo>,
    primary_slot: &mut Option<u64>,
    direct: DirectText,
    losses: &mut Vec<LossNote>,
) -> Option<String> {
    let mp = graph.get(prof_id)?;
    if mp.type_name != "IFCMATERIALPROFILE" {
        return None;
    }
    let mp_name = mp.string_arg(0, direct, losses);
    let mat_name = mp.ref_arg(2).and_then(|mid| {
        if primary_slot.is_none() {
            *primary_slot = Some(mid);
        }
        if style_slot.is_none() {
            *style_slot = material_style_by_mat.get(&mid).cloned();
        }
        graph.get(mid).and_then(|m| m.string_arg(0, direct, losses))
    });
    let prof_label = mp.ref_arg(3).and_then(|pid| {
        let p = graph.get(pid)?;
        p.string_arg(1, direct, losses)
            .or_else(|| Some(p.type_name.clone()))
    });
    match (mp_name, mat_name, prof_label) {
        (Some(n), Some(m), Some(p)) => Some(format!("{n}={m} ({p})")),
        (Some(n), Some(m), None) => Some(format!("{n}={m}")),
        (None, Some(m), Some(p)) => Some(format!("{m} ({p})")),
        (Some(n), None, Some(p)) => Some(format!("{n} ({p})")),
        (Some(n), None, None) => Some(n),
        (None, Some(m), None) => Some(m),
        (None, None, Some(p)) => Some(p),
        (None, None, None) => None,
    }
}
