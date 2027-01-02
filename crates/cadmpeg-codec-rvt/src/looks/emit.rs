// SPDX-License-Identifier: Apache-2.0
//! Emits CADIR `Appearance`, `TextureRef`, `PhysicalMaterial`, `MaterialData`,
//! and Revit native look/material records.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, BumpMap, TextureAssetId, TextureMap2d, TextureRef};
use cadmpeg_ir::native::writer::CanonicalWriter;
use cadmpeg_ir::native::NativeRecord;
use cadmpeg_ir::physics::material_data::{
    ElasticModel, MaterialAxes, MaterialConditions, MaterialData, MaterialFamily, MaterialProperty,
    MaterialValue,
};
use cadmpeg_ir::physics::{PhysicalMaterial, KG_PER_M3_TO_KG_PER_MM3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length, PositiveReal};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::CadIr;

use crate::ids::{self, DocKey};
use crate::loss::RvtLossCode;
use crate::model::{MaterialEntry, PropertySetEntry, RvtModel};

fn push_prop(app: &mut Appearance, key: &str, value: f64) {
    if let (Some(k), Some(v)) = (NonBlankString::new(key), FiniteReal::new(value)) {
        app.properties.insert(k, v);
    }
}

fn map_material_family(class_name: Option<&str>) -> Option<MaterialFamily> {
    let lower = class_name?.to_ascii_lowercase();
    if lower.contains("wood") || lower.contains("timber") || lower.contains("hardwood") {
        Some(MaterialFamily::Wood)
    } else if lower.contains("glass") || lower.contains("glazing") {
        Some(MaterialFamily::Glass)
    } else if lower.contains("metal")
        || lower.contains("steel")
        || lower.contains("aluminum")
        || lower.contains("aluminium")
        || lower.contains("copper")
        || lower.contains("iron")
    {
        Some(MaterialFamily::Metal)
    } else if lower.contains("plastic") || lower.contains("polymer") || lower.contains("vinyl") {
        Some(MaterialFamily::Polymer)
    } else if !lower.is_empty() && lower != "unassigned" {
        Some(MaterialFamily::Other)
    } else {
        None
    }
}

/// Emits CADIR `Appearance` and `PhysicalMaterial` records for all decoded
/// materials, plus native records retaining Revit-specific graphics, patterns,
/// appearance properties, and material-resolution tables.
type LooksNativeArenas = (Vec<NativeRecord>, Vec<NativeRecord>, Vec<NativeRecord>);

pub(crate) fn emit_looks_ir(
    ctx: &DecodeContext<'_>,
    model: &RvtModel,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<LooksNativeArenas, CodecError> {
    let mut mat_records = Vec::with_capacity(model.materials.len());
    let mut pset_records = Vec::with_capacity(model.property_sets.len());
    let mut asset_records = Vec::with_capacity(model.appearance_assets.len());

    let mut external_texture_refs = 0_usize;
    let mut clamped_materials = Vec::new();

    for mat in model.materials.values() {
        let app_id = ids::appearance_id(DocKey::Main, mat.id);
        let mut app = Appearance::new(app_id);
        app.name.clone_from(&mat.name);
        app.category.clone_from(&mat.material_class);
        app.schema = Some("RevitMaterial".to_owned());

        let mut out_of_range = false;
        let mut unit = |value: f64| {
            out_of_range |= !(0.0..=1.0).contains(&value);
            value.clamp(0.0, 1.0)
        };

        let asset = mat
            .appearance_asset_id
            .and_then(|aid| model.appearance_assets.get(&aid));

        if let Some(a) = asset {
            app.schema = Some(
                a.base_schema
                    .clone()
                    .unwrap_or_else(|| a.root_schema.clone()),
            );
            if let Some([r, g, b, _]) = a.base_color_rgba {
                let alpha = mat
                    .transparency
                    .or(a.transparency)
                    .map_or(1.0, |t| 1.0 - unit(t));
                if let Some(color) = Color::new(unit(r), unit(g), unit(b), alpha) {
                    app.base_color = Some(color);
                }
            }
            if let Some(rough) = a.roughness {
                push_prop(&mut app, "roughness", unit(rough));
            }
            if let Some(metal) = a.metallic {
                push_prop(&mut app, "metallic", unit(metal));
            }
            if let Some(ior) = a.ior {
                push_prop(&mut app, "ior", ior);
            }
            if let Some(bump) = a.bump_amount {
                push_prop(&mut app, "bump_amount", bump);
            }
            for (tex_idx, tex) in a.textures.iter().enumerate() {
                external_texture_refs = external_texture_refs
                    .checked_add(tex.paths.len())
                    .unwrap_or(external_texture_refs);
                let tex_key = NonBlankString::new(format!("rvt-tex-{}-{tex_idx}", a.id))
                    .unwrap_or_else(|| cadmpeg_core::nonblank_const!("rvt-tex"));
                let mut mapping = TextureMap2d::new();
                mapping.real_world_offset_x = tex.offset_mm.0.and_then(Length::new);
                mapping.real_world_offset_y = tex.offset_mm.1.and_then(Length::new);
                mapping.real_world_scale_x = tex.scale_mm.0.and_then(Length::new);
                mapping.real_world_scale_y = tex.scale_mm.1.and_then(Length::new);
                if let Some(deg) = tex.rotation_deg {
                    mapping.rotation = Angle::new(deg.to_radians());
                }
                if let Some((ru, rv)) = tex.repeat_uv {
                    mapping.repeat_u = Some(ru);
                    mapping.repeat_v = Some(rv);
                }
                let bump = if tex.is_bump {
                    let mut bm = BumpMap::new();
                    bm.depth = tex.bump_depth_mm.and_then(Length::new);
                    bm.normal_scale = tex.bump_amount.and_then(FiniteReal::new);
                    Some(bm)
                } else {
                    None
                };
                app.textures.push(TextureRef {
                    paths: tex.paths.clone(),
                    bump,
                    ..TextureRef::new(
                        TextureAssetId::Guid(tex_key),
                        tex.slot.clone(),
                        tex.schema.clone(),
                        mapping,
                    )
                });
            }
        }

        // Fall back to graphic shading color when no appearance color exists.
        if app.base_color.is_none() {
            if let Some([r, g, b]) = mat.color_rgb {
                let alpha = mat.transparency.map_or(1.0, |t| 1.0 - unit(t));
                let base = Color::from_rgba8(r, g, b, 255);
                app.base_color = Some(base.with_alpha(alpha).unwrap_or(base));
            }
        }
        if let Some(t) = mat.transparency.filter(|v| v.is_finite()) {
            push_prop(&mut app, "rvt.transparency", t);
            push_prop(&mut app, "opacity", 1.0 - unit(t));
        }
        if let Some(sh) = mat.shininess.filter(|v| v.is_finite()) {
            push_prop(&mut app, "rvt.shininess", sh);
        }
        if let Some(sm) = mat.smoothness.filter(|v| v.is_finite()) {
            push_prop(&mut app, "rvt.smoothness", sm);
        }
        if let Some(true) = mat.glow {
            push_prop(&mut app, "rvt.glow", 1.0);
        }

        if out_of_range {
            clamped_materials.push(mat.id);
        }
        ir.model.appearances.push(app);

        if let Some(pm) = build_physical_material(model, mat, losses) {
            ir.model.physical_materials.push(pm);
        }

        if let Some(nr) = encode_material_native(ctx, model, mat, losses)? {
            mat_records.push(nr);
        }
    }

    if !clamped_materials.is_empty() {
        losses.push(RvtLossCode::MaterialValueClamped.note(format!(
            "{} material(s) state a colour or surface value outside 0 to 1; the value is moved to the range.",
            clamped_materials.len()
        )));
    }

    if external_texture_refs > 0 {
        losses.push(RvtLossCode::ExternalTextureMissing.note(format!(
            "{external_texture_refs} external texture file reference(s) recorded by path only"
        )));
    }

    for pset in model.property_sets.values() {
        if let Some(nr) = encode_pset_native(ctx, pset, losses)? {
            pset_records.push(nr);
        }
    }

    for asset in model.appearance_assets.values() {
        let unread: usize = asset.textures.iter().map(|tex| tex.unread_distances).sum();
        if unread > 0 {
            losses.push(RvtLossCode::AppearanceAssetUnreadable.note(format!(
                "{unread} texture distance(s) of appearance asset {} have no known unit and are \
                 not stated",
                asset.id
            )));
        }
        if let Some(nr) = encode_asset_native(ctx, asset, losses)? {
            asset_records.push(nr);
        }
    }

    Ok((mat_records, pset_records, asset_records))
}

fn build_physical_material(
    model: &RvtModel,
    mat: &MaterialEntry,
    losses: &mut Vec<LossNote>,
) -> Option<PhysicalMaterial> {
    let struct_ps = mat
        .structural_pset_id
        .and_then(|id| model.property_sets.get(&id));
    let thermal_ps = mat
        .thermal_pset_id
        .and_then(|id| model.property_sets.get(&id));
    if struct_ps.is_none() && thermal_ps.is_none() {
        return None;
    }

    let mut data = MaterialData {
        designation: struct_ps
            .and_then(|p| p.schema_name.clone())
            .or_else(|| thermal_ps.and_then(|p| p.schema_name.clone())),
        description: struct_ps
            .and_then(|p| p.description.clone())
            .or_else(|| thermal_ps.and_then(|p| p.description.clone())),
        family: map_material_family(
            mat.material_class
                .as_deref()
                .or_else(|| struct_ps.and_then(|p| p.material_class.as_deref()))
                .or_else(|| thermal_ps.and_then(|p| p.material_class.as_deref())),
        ),
        ..MaterialData::default()
    };

    let mut positive = |name: &str, value: f64| {
        let converted = PositiveReal::new(value);
        if converted.is_none() {
            losses.push(RvtLossCode::MaterialUnreadable.note(format!(
                "the {name} of material {} is not a positive finite number in the document units; \
                 it is not transferred",
                mat.id
            )));
        }
        converted
    };
    let mut density_mm3: Option<PositiveReal> = None;
    let mut has_elasticity = false;
    let mut has_shear = false;
    let mut has_yield = false;
    let mut has_tensile = false;
    let mut has_compressive = false;
    let mut has_conductivity = false;
    let mut has_specific_heat = false;
    let mut has_expansion = false;
    let push_prop_val = |props: &mut Vec<MaterialProperty>, value: MaterialValue| {
        props.push(MaterialProperty::new(value, MaterialConditions::default()));
    };

    for ps in [struct_ps, thermal_ps].into_iter().flatten() {
        if let Some(d_m3) = ps.density_kg_m3 {
            if let Some(d_mm3) = positive("density", d_m3 * KG_PER_M3_TO_KG_PER_MM3) {
                if density_mm3.is_none() {
                    density_mm3 = Some(d_mm3);
                    push_prop_val(
                        &mut data.properties,
                        MaterialValue::Density { density: d_mm3 },
                    );
                }
            }
        }
        if !has_elasticity {
            if let (Some(e), Some(nu)) = (
                ps.young_modulus_pa
                    .and_then(|value| positive("Young's modulus", value)),
                ps.poisson_ratio.and_then(FiniteReal::new),
            ) {
                has_elasticity = true;
                push_prop_val(
                    &mut data.properties,
                    MaterialValue::Elasticity {
                        model: ElasticModel::Isotropic {
                            young_modulus: e,
                            poisson_ratio: nu,
                        },
                    },
                );
            }
        }
        if !has_shear {
            if let Some(g) = ps
                .shear_modulus_pa
                .and_then(|value| positive("shear modulus", value))
            {
                has_shear = true;
                push_prop_val(
                    &mut data.properties,
                    MaterialValue::ShearModulus { pressure: g },
                );
            }
        }
        if !has_yield {
            if let Some(fy) = ps
                .yield_strength_pa
                .and_then(|value| positive("yield strength", value))
            {
                has_yield = true;
                push_prop_val(
                    &mut data.properties,
                    MaterialValue::YieldStrength { pressure: fy },
                );
            }
        }
        if !has_tensile {
            if let Some(ft) = ps
                .tensile_strength_pa
                .and_then(|value| positive("tensile strength", value))
            {
                has_tensile = true;
                push_prop_val(
                    &mut data.properties,
                    MaterialValue::TensileStrength { pressure: ft },
                );
            }
        }
        if !has_compressive {
            if let Some(fc) = ps
                .compressive_strength_pa
                .and_then(|value| positive("compressive strength", value))
            {
                has_compressive = true;
                push_prop_val(
                    &mut data.properties,
                    MaterialValue::CompressiveStrength { pressure: fc },
                );
            }
        }
    }

    // Prefer the dedicated thermal asset over structural fallback values.
    for ps in [thermal_ps, struct_ps].into_iter().flatten() {
        if !has_conductivity {
            if let Some(k) = ps
                .thermal_conductivity_w_mk
                .and_then(|value| positive("thermal conductivity", value))
            {
                has_conductivity = true;
                push_prop_val(
                    &mut data.properties,
                    MaterialValue::ThermalConductivity {
                        axes: MaterialAxes::Principal,
                        conductivity: [k, k, k],
                    },
                );
            }
        }
        if !has_specific_heat {
            if let Some(cp) = ps
                .specific_heat_j_kgk
                .and_then(|value| positive("specific heat", value))
            {
                has_specific_heat = true;
                push_prop_val(
                    &mut data.properties,
                    MaterialValue::SpecificHeat { heat: cp },
                );
            }
        }
        if !has_expansion {
            if let Some(alpha) = ps.thermal_expansion_per_k.and_then(FiniteReal::new) {
                has_expansion = true;
                push_prop_val(
                    &mut data.properties,
                    MaterialValue::ThermalExpansion {
                        axes: MaterialAxes::Principal,
                        expansion: [alpha, alpha, alpha],
                    },
                );
            }
        }
    }

    if density_mm3.is_none() && data.properties.is_empty() {
        return None;
    }

    Some(PhysicalMaterial {
        name: mat.name.clone(),
        density: density_mm3,
        data: (!data.properties.is_empty()).then(|| Box::new(data)),
        ..PhysicalMaterial::new(ids::physical_material_id(DocKey::Main, mat.id))
    })
}

fn encode_material_native(
    ctx: &DecodeContext<'_>,
    model: &RvtModel,
    mat: &MaterialEntry,
    losses: &mut Vec<LossNote>,
) -> Result<Option<NativeRecord>, CodecError> {
    let id = ids::attribute_id(DocKey::Main, mat.id, "mat");
    let id_str = id.as_str().to_owned();
    let mut rec = CanonicalWriter::record(&id_str, 256);
    {
        let mut r = rec.root();
        if let Some(aid) = mat.appearance_asset_id {
            r.u64("appearance_asset_id", aid);
        }
        if let Some(rgb) = mat.color_rgb {
            r.array("color_rgb", |a| {
                a.u64(u64::from(rgb[0]));
                a.u64(u64::from(rgb[1]));
                a.u64(u64::from(rgb[2]));
            });
        }
        if let Some(rgb) = mat.cut_bg_pattern_color {
            r.array("cut_bg_pattern_color", |a| {
                a.u64(u64::from(rgb[0]));
                a.u64(u64::from(rgb[1]));
                a.u64(u64::from(rgb[2]));
            });
        }
        if let Some(cid) = mat.cut_bg_pattern_id {
            r.u64("cut_bg_pattern_id", cid);
        }
        if let Some(rgb) = mat.cut_pattern_color {
            r.array("cut_pattern_color", |a| {
                a.u64(u64::from(rgb[0]));
                a.u64(u64::from(rgb[1]));
                a.u64(u64::from(rgb[2]));
            });
        }
        if let Some(pid) = mat.cut_pattern_id {
            r.u64("cut_pattern_id", pid);
            if let Some(pat) = model
                .fill_patterns
                .get(&pid)
                .and_then(|p| p.name.as_deref())
            {
                r.str("cut_pattern_name", pat);
            }
        }
        r.u64("element_id", mat.id);
        if let Some(glow) = mat.glow {
            r.bool("glow", glow);
        }
        if let Some(kw) = &mat.keywords {
            r.str("keywords", kw);
        }
        if let Some(cat) = &mat.material_category {
            r.str("material_category", cat);
        }
        if let Some(cls) = &mat.material_class {
            r.str("material_class", cls);
        }
        if let Some(name) = &mat.name {
            r.str("name", name);
        }
        if let Some(sh) = mat.shininess.filter(|v| v.is_finite()) {
            r.f64("shininess", sh);
        }
        if let Some(sm) = mat.smoothness.filter(|v| v.is_finite()) {
            r.f64("smoothness", sm);
        }
        if let Some(sid) = mat.structural_pset_id {
            r.u64("structural_pset_id", sid);
        }
        if let Some(rgb) = mat.surface_bg_pattern_color {
            r.array("surface_bg_pattern_color", |a| {
                a.u64(u64::from(rgb[0]));
                a.u64(u64::from(rgb[1]));
                a.u64(u64::from(rgb[2]));
            });
        }
        if let Some(pid) = mat.surface_bg_pattern_id {
            r.u64("surface_bg_pattern_id", pid);
        }
        if let Some(rgb) = mat.surface_pattern_color {
            r.array("surface_pattern_color", |a| {
                a.u64(u64::from(rgb[0]));
                a.u64(u64::from(rgb[1]));
                a.u64(u64::from(rgb[2]));
            });
        }
        if let Some(pid) = mat.surface_pattern_id {
            r.u64("surface_pattern_id", pid);
            if let Some(pat) = model
                .fill_patterns
                .get(&pid)
                .and_then(|p| p.name.as_deref())
            {
                r.str("surface_pattern_name", pat);
            }
        }
        if let Some(tid) = mat.thermal_pset_id {
            r.u64("thermal_pset_id", tid);
        }
        if let Some(tr) = mat.transparency.filter(|v| v.is_finite()) {
            r.f64("transparency", tr);
        }
        if let Some(u) = mat.use_render_appearance {
            r.bool("use_render_appearance", u);
        }
    }
    crate::params::emit::finish_native_record(
        ctx,
        &id_str,
        rec,
        RvtLossCode::MaterialUnreadable,
        losses,
    )
}

fn encode_pset_native(
    ctx: &DecodeContext<'_>,
    pset: &PropertySetEntry,
    losses: &mut Vec<LossNote>,
) -> Result<Option<NativeRecord>, CodecError> {
    let id = ids::attribute_id(DocKey::Main, pset.id, "pset");
    let id_str = id.as_str().to_owned();
    let mut rec = CanonicalWriter::record(&id_str, 256);
    {
        let mut r = rec.root();
        if let Some(b) = pset.behavior {
            r.i64("behavior", b);
        }
        if let Some(v) = pset.compressive_strength_pa.filter(|v| v.is_finite()) {
            r.f64("compressive_strength_pa", v);
        }
        if let Some(v) = pset.density_kg_m3.filter(|v| v.is_finite()) {
            r.f64("density_kg_m3", v);
        }
        if let Some(d) = &pset.description {
            r.str("description", d);
        }
        r.u64("element_id", pset.id);
        if let Some(v) = pset.emissivity.filter(|v| v.is_finite()) {
            r.f64("emissivity", v);
        }
        if let Some(c) = &pset.material_class {
            r.str("material_class", c);
        }
        if let Some(n) = &pset.name {
            r.str("name", n);
        }
        if let Some(v) = pset.poisson_ratio.filter(|v| v.is_finite()) {
            r.f64("poisson_ratio", v);
        }
        if let Some(v) = pset.porosity.filter(|v| v.is_finite()) {
            r.f64("porosity", v);
        }
        if let Some(t) = pset.pset_type {
            r.i64("pset_type", t);
        }
        if let Some(s) = &pset.schema_name {
            r.str("schema_name", s);
        }
        if let Some(v) = pset.shear_modulus_pa.filter(|v| v.is_finite()) {
            r.f64("shear_modulus_pa", v);
        }
        if let Some(v) = pset.specific_heat_j_kgk.filter(|v| v.is_finite()) {
            r.f64("specific_heat_j_kgk", v);
        }
        if let Some(v) = pset.tensile_strength_pa.filter(|v| v.is_finite()) {
            r.f64("tensile_strength_pa", v);
        }
        if let Some(v) = pset.thermal_conductivity_w_mk.filter(|v| v.is_finite()) {
            r.f64("thermal_conductivity_w_mk", v);
        }
        if let Some(v) = pset.thermal_expansion_per_k.filter(|v| v.is_finite()) {
            r.f64("thermal_expansion_per_k", v);
        }
        if let Some(v) = pset.yield_strength_pa.filter(|v| v.is_finite()) {
            r.f64("yield_strength_pa", v);
        }
        if let Some(v) = pset.young_modulus_pa.filter(|v| v.is_finite()) {
            r.f64("young_modulus_pa", v);
        }
    }
    crate::params::emit::finish_native_record(
        ctx,
        &id_str,
        rec,
        RvtLossCode::MaterialUnreadable,
        losses,
    )
}

fn encode_asset_native(
    ctx: &DecodeContext<'_>,
    asset: &crate::model::AppearanceAssetEntry,
    losses: &mut Vec<LossNote>,
) -> Result<Option<NativeRecord>, CodecError> {
    let id = ids::attribute_id(DocKey::Main, asset.id, "asset");
    let id_str = id.as_str().to_owned();
    let mut rec = CanonicalWriter::record(&id_str, 256);
    {
        let mut r = rec.root();
        if let Some(b) = &asset.base_schema {
            r.str("base_schema", b);
        }
        r.u64("element_id", asset.id);
        if let Some(n) = &asset.name {
            r.str("name", n);
        }
        r.str("root_schema", &asset.root_schema);
        if let Ok(cnt) = u64::try_from(asset.textures.len()) {
            r.u64("texture_count", cnt);
        }
        if !asset.textures.is_empty() {
            r.array("textures", |arr| {
                for tex in &asset.textures {
                    arr.object(|o| {
                        o.bool("is_bump", tex.is_bump);
                        o.array("paths", |pa| {
                            for p in &tex.paths {
                                pa.str(p);
                            }
                        });
                        if let Some(deg) = tex.rotation_deg.filter(|v| v.is_finite()) {
                            o.f64("rotation_deg", deg);
                        }
                        if let Some(sx) = tex.scale_mm.0.filter(|v| v.is_finite()) {
                            o.f64("scale_x_mm", sx);
                        }
                        if let Some(sy) = tex.scale_mm.1.filter(|v| v.is_finite()) {
                            o.f64("scale_y_mm", sy);
                        }
                        o.str("schema", &tex.schema);
                        o.str("slot", &tex.slot);
                    });
                }
            });
        }
    }
    crate::params::emit::finish_native_record(
        ctx,
        &id_str,
        rec,
        RvtLossCode::AppearanceAssetUnreadable,
        losses,
    )
}
