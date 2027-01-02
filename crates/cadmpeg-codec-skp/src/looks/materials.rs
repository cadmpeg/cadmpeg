// SPDX-License-Identifier: Apache-2.0
//! Material, texture, PBR channel, and per-face UV mapping emission.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, ResourceDimension};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, BumpMap, TextureAssetId, TextureMap2d, TextureRef};
use cadmpeg_ir::assets::{
    image_media_type, image_media_type_from_bytes, Asset, AssetContent, AssetData, AssetId,
};
use cadmpeg_ir::ids::AppearanceId;
use cadmpeg_ir::native::NativeRecord;
use cadmpeg_ir::scalar::{FiniteReal, Length};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::CadIr;
use serde_json::{Map, Value};

use crate::ids;
use crate::model::{Material, PbrProperties, Rgba, Texture, UvMapping, MM_PER_INCH};

use super::{bump, push_native, LooksTallies, IDENTITY_EPS};

const SINGULAR_EPS: f64 = 1e-12;
const SCHEMA_SKP_MATERIAL: &str = "SketchUpMaterial";
const SCHEMA_BITMAP: &str = "UnifiedBitmapSchema";
const IDENTITY_3X3: [f64; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
const UV_PIN_JSON_ESTIMATE: u64 = 160;

type PbrSlot<'s> = (
    &'s str,
    &'s str,
    Option<bool>,
    Option<&'s Texture>,
    Option<BumpMap>,
);

pub(super) struct MaterialEmitter<'a, 'b> {
    pub(super) ctx: &'a DecodeContext<'b>,
    pub(super) ir: &'a mut CadIr,
    pub(super) charged_members: &'a HashSet<String>,
    pub(super) member_bytes: HashMap<&'a str, (&'a [u8], Option<&'a str>)>,
    pub(super) asset_cache: HashMap<&'a str, AssetId>,
    pub(super) over_budget_members: HashSet<&'a str>,
    pub(super) extras_out: Vec<NativeRecord>,
    pub(super) tallies: &'a mut LooksTallies,
}

struct TextureSlotSpec<'a> {
    mat_key: u64,
    asset_slot: &'a str,
    shader_slot: &'a str,
    tex: &'a Texture,
    tile_override_in: Option<(f64, f64)>,
    bump: Option<BumpMap>,
}

pub(super) struct UvTarget<'a> {
    pub(super) def_key: u64,
    pub(super) face_entity_id: u64,
    pub(super) face_id: &'a str,
    pub(super) side: &'a str,
}

struct XmlPbrExtras {
    workflow: Option<u32>,
    x_scale: Option<f64>,
    y_scale: Option<f64>,
    bad_scales: Vec<String>,
    roughness_invert: Option<bool>,
    base_color_factor: Option<[u8; 4]>,
    bad_base_color_factor: Option<String>,
}

/// Inverts a row-major 3x3 matrix, returning `None` if singular or non-finite.
pub(super) fn invert_3x3(m: [f64; 9]) -> Option<[f64; 9]> {
    let [m00, m01, m02, m10, m11, m12, m20, m21, m22] = m;
    let det = m00 * (m11 * m22 - m12 * m21) - m01 * (m10 * m22 - m12 * m20)
        + m02 * (m10 * m21 - m11 * m20);
    if !det.is_finite() || det.abs() < SINGULAR_EPS {
        return None;
    }
    let inv_det = 1.0 / det;
    let inv = [
        (m11 * m22 - m12 * m21) * inv_det,
        (m02 * m21 - m01 * m22) * inv_det,
        (m01 * m12 - m02 * m11) * inv_det,
        (m12 * m20 - m10 * m22) * inv_det,
        (m00 * m22 - m02 * m20) * inv_det,
        (m02 * m10 - m00 * m12) * inv_det,
        (m10 * m21 - m11 * m20) * inv_det,
        (m01 * m20 - m00 * m21) * inv_det,
        (m00 * m11 - m01 * m10) * inv_det,
    ];
    inv.iter().all(|v| v.is_finite()).then_some(inv)
}

fn material_opacity(mat: &Material, tallies: &mut LooksTallies) -> Result<f64, CodecError> {
    if mat.use_alpha {
        if let Some(raw) = mat.alpha {
            if raw.is_finite() {
                // `model::Material::alpha` stores opacity (0 = clear, 1 = opaque),
                // converted from stored transparency via `opacity_from_transparency`.
                return Ok(raw.clamp(0.0, 1.0));
            }
        }
        Ok(1.0)
    } else {
        if mat.color.is_some_and(|c| c.a < 255) {
            bump(&mut tallies.ignored_color_alpha)?;
        }
        Ok(1.0)
    }
}

impl<'a> MaterialEmitter<'a, '_> {
    pub(super) fn emit_material(
        &mut self,
        mat: &'a Material,
        mat_key: u64,
    ) -> Result<Option<AppearanceId>, CodecError> {
        let app_id = ids::appearance_id(mat_key);
        let mut app = Appearance::new(app_id.clone());
        app.schema = Some(SCHEMA_SKP_MATERIAL.to_owned());
        let name = mat
            .display_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| (!mat.name.is_empty()).then_some(mat.name.as_str()));
        app.name = name.map(str::to_owned);

        let opacity = material_opacity(mat, self.tallies)?;
        if let Some(c) = mat.color {
            let base = Color::from_rgba8(c.r, c.g, c.b, 255);
            app.base_color = Some(base.with_alpha(opacity).unwrap_or(base));
        }
        if opacity < 1.0 {
            insert_prop(&mut app.properties, "opacity", opacity);
        }

        let mut extras = Map::new();
        let mut has_extras = false;

        if let Some(mtype) = mat.kind {
            extras.insert("material_type".to_owned(), Value::from(mtype));
        }

        if let Some(tex) = &mat.texture {
            let spec = TextureSlotSpec {
                mat_key,
                asset_slot: "diffuse",
                shader_slot: "diffuseColor",
                tex,
                tile_override_in: None,
                bump: None,
            };
            if let Some(tex_ref) = self.emit_texture_slot(&spec)? {
                app.textures.push(tex_ref);
            }
        }

        if mat.colorized {
            let mode = mat.colorize_type.unwrap_or(0);
            if mode == 1 {
                bump(&mut self.tallies.colorized_tint)?;
            } else {
                bump(&mut self.tallies.colorized_shift)?;
            }
            insert_prop(&mut app.properties, "skp.colorized", 1.0);
            insert_prop(&mut app.properties, "skp.colorize_type", f64::from(mode));
            extras.insert("colorized".to_owned(), Value::from(true));
            extras.insert(
                "colorize_mode".to_owned(),
                Value::from(if mode == 1 { "tint" } else { "shift" }),
            );
            if let Some(avg) = mat.avg_color {
                extras.insert("avg_color".to_owned(), rgba_json(avg));
            }
            if let Some(target) = mat.color {
                extras.insert("target_color".to_owned(), rgba_json(target));
            }
            has_extras = true;
        }

        let xml_pbr = mat.xml.as_deref().and_then(parse_material_xml_pbr_extras);
        if let Some(xp) = &xml_pbr {
            let label = app
                .name
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(mat.name.as_str());
            if let Some(bad) = &xp.bad_base_color_factor {
                self.tallies
                    .bad_base_color_factors
                    .push(format!("material `{label}` ({}): `{bad}`", mat.entity_id));
            }
            for bad in &xp.bad_scales {
                self.tallies
                    .bad_pbr_scales
                    .push(format!("material `{label}` ({}): {bad}", mat.entity_id));
            }
        }

        if let Some(pbr) = &mat.pbr {
            if self.emit_pbr(mat, mat_key, pbr, xml_pbr.as_ref(), &mut app, &mut extras)? {
                has_extras = true;
            }
        }

        let app_bytes = u64_from_index(app_id.as_str().len())
            .checked_add(app.name.as_deref().map_or(0, |s| u64_from_index(s.len())))
            .and_then(|n| n.checked_add(64))
            .ok_or_else(|| CodecError::Malformed("skp material size overflow".to_owned()))?;
        self.ctx
            .retain_bytes(app_bytes, "skp material appearance")?;
        self.ctx.charge_entities(1, "skp material appearance")?;
        self.ir.model.appearances.push(app);

        if has_extras {
            extras.insert("material_id".to_owned(), Value::from(mat.entity_id));
            extras.insert("appearance_id".to_owned(), Value::from(app_id.as_str()));
            // discarded-value: push_native records tallies for dropped extras records
            let _ = push_native(
                self.ctx,
                &mut self.extras_out,
                ids::native_id("material-extra", 0, mat_key),
                extras,
                self.tallies,
            )?;
        }

        Ok(Some(app_id))
    }

    fn emit_pbr(
        &mut self,
        mat: &'a Material,
        mat_key: u64,
        pbr: &'a PbrProperties,
        xml_pbr: Option<&XmlPbrExtras>,
        app: &mut Appearance,
        extras: &mut Map<String, Value>,
    ) -> Result<bool, CodecError> {
        let mut has_extras = false;
        let workflow_pbr = xml_pbr.is_some_and(|x| x.workflow == Some(1));

        let tile_override = xml_pbr.and_then(|x| match (x.x_scale, x.y_scale) {
            (Some(w), Some(h)) if w > 0.0 && h > 0.0 => Some((w, h)),
            _ => None,
        });

        let mut has_disabled_nondefault = false;
        for (enabled, factor, key) in [
            (pbr.metallic_enabled, pbr.metallic_factor, "metallic"),
            (pbr.roughness_enabled, pbr.roughness_factor, "roughness"),
            (pbr.ao_enabled, pbr.ao_strength, "occlusion_strength"),
        ] {
            let Some(value) = factor.filter(|v| v.is_finite()) else {
                continue;
            };
            if enabled == Some(true) || (enabled.is_none() && workflow_pbr) {
                insert_prop(&mut app.properties, key, value);
            } else if (value - 1.0).abs() > IDENTITY_EPS {
                has_disabled_nondefault = true;
            }
        }

        let normal_active =
            pbr.normal_enabled == Some(true) || (pbr.normal_enabled.is_none() && workflow_pbr);
        if let Some(scale) = pbr.normal_scale.filter(|v| v.is_finite()) {
            if normal_active {
                insert_prop(&mut app.properties, "normal_scale", scale);
            } else if (scale - 1.0).abs() > IDENTITY_EPS {
                has_disabled_nondefault = true;
            }
        }

        if let Some(style) = pbr.normal_style {
            if style != 1 {
                extras.insert("normal_map_style".to_owned(), Value::from(style));
                has_extras = true;
            }
        }

        if let Some(xp) = xml_pbr {
            if xp.roughness_invert == Some(true) {
                extras.insert("roughness_texture_invert".to_owned(), Value::from(true));
                bump(&mut self.tallies.textures_inverted_roughness)?;
                has_extras = true;
            }
            if let Some(bcf) = xp.base_color_factor {
                if bcf != [255, 255, 255, 255] {
                    extras.insert(
                        "base_color_factor".to_owned(),
                        Value::from(vec![bcf[0], bcf[1], bcf[2], bcf[3]]),
                    );
                    has_extras = true;
                }
            }
        }

        let normal_bump = BumpMap {
            normal_map: Some(true),
            normal_scale: normal_active
                .then_some(pbr.normal_scale)
                .flatten()
                .and_then(FiniteReal::new),
            ..BumpMap::new()
        };
        let pbr_slots: [PbrSlot<'a>; 4] = [
            (
                "metallic",
                "metallic",
                pbr.metallic_enabled,
                pbr.metallic_texture.as_ref(),
                None,
            ),
            (
                "roughness",
                "roughness",
                pbr.roughness_enabled,
                pbr.roughness_texture.as_ref(),
                None,
            ),
            (
                "normal",
                "normal",
                pbr.normal_enabled,
                pbr.normal_texture.as_ref(),
                Some(normal_bump),
            ),
            (
                "ao",
                "occlusion",
                pbr.ao_enabled,
                pbr.ao_texture.as_ref(),
                None,
            ),
        ];
        for (asset_slot, shader_slot, enabled, tex_opt, bump_map) in pbr_slots {
            let Some(tex) = tex_opt else {
                continue;
            };
            if enabled == Some(false) {
                has_disabled_nondefault = true;
                extras.insert(format!("disabled_{asset_slot}_texture"), Value::from(true));
                has_extras = true;
                continue;
            }
            let spec = TextureSlotSpec {
                mat_key,
                asset_slot,
                shader_slot,
                tex,
                tile_override_in: tile_override,
                bump: bump_map,
            };
            if let Some(tr) = self.emit_texture_slot(&spec)? {
                app.textures.push(tr);
            }
        }

        if has_disabled_nondefault {
            bump(&mut self.tallies.pbr_nondefault_disabled)?;
        }

        Ok(has_extras)
    }

    fn emit_texture_slot(
        &mut self,
        spec: &TextureSlotSpec<'a>,
    ) -> Result<Option<TextureRef>, CodecError> {
        let tex = spec.tex;
        let base_name = tex
            .filename
            .as_deref()
            .and_then(sanitize_basename)
            .or_else(|| tex.member_path.as_deref().and_then(sanitize_basename));

        let asset_id = if let Some(member) = tex.member_path.as_deref().filter(|s| !s.is_empty()) {
            if let Some(existing) = self.asset_cache.get(member) {
                existing.clone()
            } else if self.over_budget_members.contains(member) {
                return Ok(None);
            } else {
                let (bytes, mime) = if let Some(b) = tex.image_bytes.as_deref() {
                    (b, tex.mime.as_deref())
                } else if let Some(&(b, m)) = self.member_bytes.get(member) {
                    (b, m.or(tex.mime.as_deref()))
                } else {
                    bump(&mut self.tallies.textures_missing)?;
                    return Ok(None);
                };
                let already_charged = self.charged_members.contains(member);
                let before_over = self.tallies.textures_over_budget;
                let Some(embedded_id) = self.embed_texture_bytes(
                    spec.mat_key,
                    spec.asset_slot,
                    base_name,
                    mime,
                    bytes,
                    already_charged,
                )?
                else {
                    if self.tallies.textures_over_budget > before_over {
                        self.over_budget_members.insert(member);
                    }
                    return Ok(None);
                };
                self.asset_cache.insert(member, embedded_id.clone());
                embedded_id
            }
        } else {
            let Some(bytes) = tex.image_bytes.as_deref() else {
                bump(&mut self.tallies.textures_missing)?;
                return Ok(None);
            };
            let Some(embedded_id) = self.embed_texture_bytes(
                spec.mat_key,
                spec.asset_slot,
                base_name,
                tex.mime.as_deref(),
                bytes,
                false,
            )?
            else {
                return Ok(None);
            };
            embedded_id
        };

        let (w_in, h_in) = match (tex.width_inches, tex.height_inches, spec.tile_override_in) {
            (Some(w), Some(h), _) if w.is_finite() && w > 0.0 && h.is_finite() && h > 0.0 => {
                (Some(w), Some(h))
            }
            (_, _, Some((w, h))) => (Some(w), Some(h)),
            (w, h, _) => {
                if w.is_some() || h.is_some() {
                    bump(&mut self.tallies.textures_bad_scale)?;
                }
                (None, None)
            }
        };

        let mapping = TextureMap2d {
            repeat_u: Some(true),
            repeat_v: Some(true),
            real_world_scale_x: w_in.and_then(|w| Length::new(w * MM_PER_INCH)),
            real_world_scale_y: h_in.and_then(|h| Length::new(h * MM_PER_INCH)),
            ..TextureMap2d::new()
        };

        let paths = base_name.map(|n| vec![n.to_owned()]).unwrap_or_default();
        Ok(Some(TextureRef {
            paths,
            bump: spec.bump.clone(),
            ..TextureRef::new(
                TextureAssetId::Asset(asset_id),
                spec.shader_slot.to_owned(),
                SCHEMA_BITMAP.to_owned(),
                mapping,
            )
        }))
    }

    fn embed_texture_bytes(
        &mut self,
        mat_entity_id: u64,
        asset_slot: &str,
        base_name: Option<&str>,
        explicit_mime: Option<&str>,
        bytes: &[u8],
        already_charged: bool,
    ) -> Result<Option<AssetId>, CodecError> {
        if bytes.is_empty() {
            bump(&mut self.tallies.textures_missing)?;
            return Ok(None);
        }
        let media_type = explicit_mime
            .filter(|s| !s.is_empty())
            .or_else(|| base_name.and_then(image_media_type))
            .or_else(|| image_media_type_from_bytes(bytes));
        let id = ids::texture_asset_id(mat_entity_id, asset_slot);
        let asset = if already_charged {
            let Some(data) = AssetData::new(bytes.to_vec()) else {
                bump(&mut self.tallies.textures_missing)?;
                return Ok(None);
            };
            self.ctx.charge_entities(1, "skp material texture asset")?;
            Asset::try_new(
                id.clone(),
                base_name.map(str::to_owned),
                media_type.map(str::to_owned),
                AssetContent::Embedded { data },
                None,
            )
            .map_err(|_| CodecError::Malformed("skp texture asset rejected".to_owned()))?
        } else {
            match self.ctx.admit_optional(
                u64_from_index(bytes.len()),
                1,
                "skp material texture asset",
            ) {
                Ok(()) => {}
                Err(limit) if limit.dimension == ResourceDimension::RetainedBytes => {
                    bump(&mut self.tallies.textures_over_budget)?;
                    return Ok(None);
                }
                Err(limit) => return Err(CodecError::ResourceLimit(limit)),
            }
            let Some(data) = AssetData::new(bytes.to_vec()) else {
                bump(&mut self.tallies.textures_missing)?;
                return Ok(None);
            };
            Asset::try_new(
                id.clone(),
                base_name.map(str::to_owned),
                media_type.map(str::to_owned),
                AssetContent::Embedded { data },
                None,
            )
            .map_err(|_| CodecError::Malformed("skp texture asset rejected".to_owned()))?
        };
        self.ir.model.assets.push(asset);
        Ok(Some(id))
    }
}

pub(super) fn sanitize_basename(raw: &str) -> Option<&str> {
    let base = raw.rsplit(['/', '\\']).next()?.trim();
    if base.is_empty() || base.chars().any(char::is_control) {
        return None;
    }
    Some(base)
}

pub(super) fn record_uv_mapping(
    ctx: &DecodeContext<'_>,
    target: &UvTarget<'_>,
    uv: &UvMapping,
    out: &mut Vec<NativeRecord>,
    tallies: &mut LooksTallies,
) -> Result<(), CodecError> {
    let mat_3x3 = uv.matrix.map(matrix_4x4_to_3x3);
    let is_identity = mat_3x3.is_none_or(|m| {
        m.iter()
            .zip(IDENTITY_3X3)
            .all(|(a, b)| (a - b).abs() <= IDENTITY_EPS)
    });
    if is_identity && uv.samples.is_empty() {
        return Ok(());
    }
    let perspective =
        mat_3x3.is_some_and(|m| m[2].abs() > IDENTITY_EPS || m[5].abs() > IDENTITY_EPS);
    let singular = mat_3x3.is_some_and(|m| invert_3x3(m).is_none());

    let mut fields = Map::new();
    fields.insert("face_id".to_owned(), Value::from(target.face_id));
    fields.insert("side".to_owned(), Value::from(target.side));
    if let Some(m) = mat_3x3 {
        if m.iter().all(|v| v.is_finite()) {
            fields.insert("matrix_3x3".to_owned(), Value::from(m.to_vec()));
        }
    }
    if perspective {
        fields.insert("perspective".to_owned(), Value::from(true));
    }
    if !uv.samples.is_empty() {
        let Some(max_pins_bytes) =
            u64_from_index(uv.samples.len()).checked_mul(UV_PIN_JSON_ESTIMATE)
        else {
            bump(&mut tallies.native_over_budget)?;
            return Ok(());
        };
        if max_pins_bytes > ctx.retained_bytes_available() {
            bump(&mut tallies.native_over_budget)?;
            return Ok(());
        }
        let pins: Vec<Value> = uv
            .samples
            .iter()
            .filter(|(p, q)| p.iter().chain(q.iter()).all(|v| v.is_finite()))
            .map(|(p, q)| {
                let mut entry = Map::new();
                entry.insert("point".to_owned(), Value::from(p.to_vec()));
                entry.insert("uvq".to_owned(), Value::from(q.to_vec()));
                Value::Object(entry)
            })
            .collect();
        if !pins.is_empty() {
            fields.insert("pins".to_owned(), Value::Array(pins));
        }
    }
    if let Some(pv) = uv.plane_vec {
        if pv.iter().all(|v| v.is_finite()) {
            fields.insert("plane_vec".to_owned(), Value::from(pv.to_vec()));
        }
    }
    if let Some(tag) = uv.source_tag {
        fields.insert("source_tag".to_owned(), Value::from(tag));
    }
    let kind = if target.side == "front" {
        "face-uv-front"
    } else {
        "face-uv-back"
    };
    if push_native(
        ctx,
        out,
        ids::native_id(kind, target.def_key, target.face_entity_id),
        fields,
        tallies,
    )? {
        if perspective {
            bump(&mut tallies.uv_perspective_4pin)?;
        }
        if singular {
            bump(&mut tallies.uv_singular)?;
        }
        if target.side == "front" {
            bump(&mut tallies.uv_front_positioned)?;
        } else {
            bump(&mut tallies.uv_back_positioned)?;
        }
    }
    Ok(())
}

fn matrix_4x4_to_3x3(m: [f64; 16]) -> [f64; 9] {
    [m[0], m[1], m[2], m[4], m[5], m[6], m[8], m[9], m[10]]
}

fn parse_material_xml_pbr_extras(xml: &str) -> Option<XmlPbrExtras> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let mat = doc
        .descendants()
        .find(|node| node.tag_name().name() == "material")?;
    let workflow = mat
        .attribute("workflow")
        .and_then(|s| s.parse::<u32>().ok());
    let mut extras = XmlPbrExtras {
        workflow,
        x_scale: None,
        y_scale: None,
        bad_scales: Vec::new(),
        roughness_invert: None,
        base_color_factor: None,
        bad_base_color_factor: None,
    };
    if let Some(pbr) = mat
        .children()
        .find(|node| node.tag_name().name() == "pbrMR")
    {
        for (attr, slot) in [
            ("xScale", &mut extras.x_scale),
            ("yScale", &mut extras.y_scale),
        ] {
            if let Some(raw) = pbr.attribute(attr) {
                let trimmed = raw.trim();
                if !trimmed.is_empty() {
                    match trimmed.parse::<f64>() {
                        Ok(value) if value.is_finite() => *slot = Some(value),
                        _ => extras.bad_scales.push(format!("{attr}=`{raw}`")),
                    }
                }
            }
        }
        for child in pbr.children().filter(roxmltree::Node::is_element) {
            let text = child.text().map_or("", str::trim);
            match child.tag_name().name() {
                "roughness_texture_invert" => {
                    extras.roughness_invert = Some(text == "1");
                }
                "baseColorFactor" if !text.is_empty() => match text.parse::<u32>() {
                    Ok(packed) => extras.base_color_factor = Some(packed.to_le_bytes()),
                    Err(_) => extras.bad_base_color_factor = Some(text.to_owned()),
                },
                _ => {}
            }
        }
    }
    Some(extras)
}

fn insert_prop(props: &mut BTreeMap<NonBlankString, FiniteReal>, key: &str, value: f64) {
    if let (Some(k), Some(v)) = (NonBlankString::new(key.to_owned()), FiniteReal::new(value)) {
        props.insert(k, v);
    }
}

pub(super) fn rgba_json(c: Rgba) -> Value {
    Value::from(vec![c.r, c.g, c.b, c.a])
}
