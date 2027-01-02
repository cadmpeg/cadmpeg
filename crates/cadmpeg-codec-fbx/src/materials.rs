// SPDX-License-Identifier: Apache-2.0
//! Autodesk FBX `Material`, `Texture`, and embedded `Video` lowering into CADIR
//! `Appearance`, `AppearanceBinding`, and `Asset` records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{
    Appearance, AppearanceBinding, AppearanceTarget, BumpMap, TextureAssetId, TextureMap2d,
    TextureRef,
};
use cadmpeg_ir::assets::{image_media_type_from_bytes, Asset, AssetId};
use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId, TessellationId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::CadIr;

use crate::ast::{FbxNode, FbxProperty};
use crate::loss::FbxLossCode;

/// Maximum number of materials admitted from a single FBX scene.
// resource-cap: MAX_FBX_MATERIALS = 2
pub(crate) const MAX_FBX_MATERIALS: usize = 16_384;

/// Maximum number of textures admitted from a single FBX scene.
// resource-cap: MAX_FBX_TEXTURES = 2
pub(crate) const MAX_FBX_TEXTURES: usize = 16_384;

/// Maximum number of videos admitted from a single FBX scene.
// resource-cap: MAX_FBX_VIDEOS = 2
pub(crate) const MAX_FBX_VIDEOS: usize = 16_384;

/// Parsed FBX `Material` object properties.
#[derive(Debug, Clone)]
pub(crate) struct FbxMaterial {
    pub(crate) fbx_id: i64,
    pub(crate) name: String,
    pub(crate) shading_model: Option<String>,
    pub(crate) base_color: Option<[f64; 3]>,
    pub(crate) diffuse_color: Option<[f64; 3]>,
    pub(crate) diffuse_factor: Option<f64>,
    pub(crate) ambient_color: Option<[f64; 3]>,
    pub(crate) specular_color: Option<[f64; 3]>,
    pub(crate) specular_factor: Option<f64>,
    pub(crate) emissive_color: Option<[f64; 3]>,
    pub(crate) emissive_factor: Option<f64>,
    pub(crate) shininess: Option<f64>,
    pub(crate) reflection_factor: Option<f64>,
    pub(crate) bump_factor: Option<f64>,
    pub(crate) transparency_factor: Option<f64>,
    pub(crate) opacity: Option<f64>,
    pub(crate) metallic: Option<f64>,
    pub(crate) roughness: Option<f64>,
}

/// Parsed FBX `Texture` object metadata.
#[derive(Debug, Clone)]
pub(crate) struct FbxTexture {
    pub(crate) fbx_id: i64,
    pub(crate) name: String,
    pub(crate) filename: Option<String>,
    pub(crate) relative_filename: Option<String>,
    pub(crate) u_offset: Option<f64>,
    pub(crate) v_offset: Option<f64>,
    pub(crate) u_scale: Option<f64>,
    pub(crate) v_scale: Option<f64>,
    pub(crate) rotation_deg: Option<f64>,
}

/// Decoded status of an FBX `Video` node's image payload.
#[derive(Debug, Clone)]
pub(crate) enum FbxVideoPayload {
    Embedded {
        media_type: &'static str,
        bytes: Vec<u8>,
    },
    External,
    UnsupportedOrCorrupt {
        reason: &'static str,
    },
}

/// Parsed FBX `Video` object carrying embedded or external image metadata.
#[derive(Debug, Clone)]
pub(crate) struct FbxVideo {
    pub(crate) fbx_id: i64,
    pub(crate) name: String,
    pub(crate) filename: Option<String>,
    pub(crate) payload: FbxVideoPayload,
}

/// One texture connected to a material via `OP` or `OO`.
#[derive(Debug, Clone)]
pub(crate) struct MaterialTextureLink {
    pub(crate) texture_id: i64,
    pub(crate) material_id: i64,
    pub(crate) slot: String,
}

/// Validates raw embedded image bytes strictly for PNG or JPEG magic signatures.
fn validate_embedded_image(bytes: &[u8]) -> Result<&'static str, &'static str> {
    if bytes.is_empty() {
        return Err("empty embedded video payload");
    }
    match image_media_type_from_bytes(bytes) {
        Some("image/png") => {
            if bytes.len() < 8 {
                return Err("truncated PNG signature");
            }
            Ok("image/png")
        }
        Some("image/jpeg") => {
            if bytes.len() < 3 {
                return Err("truncated JPEG signature");
            }
            Ok("image/jpeg")
        }
        Some(_) => Err("unsupported embedded image format (expected PNG or JPEG)"),
        None => Err("invalid embedded image magic header"),
    }
}

/// Extracts an `FbxMaterial` from a `Material` node in `Objects`.
pub(crate) fn extract_material(
    node: &FbxNode,
    fbx_id: i64,
    name: String,
    find_prop: impl for<'a> Fn(&'a FbxNode, &str) -> Option<&'a [FbxProperty]>,
    losses: &mut Vec<LossNote>,
) -> FbxMaterial {
    let vec3 = |prop: &str, losses: &mut Vec<LossNote>| {
        let vals = find_prop(node, prop)?;
        let decoded = crate::metadata::decode_vec3(vals);
        if decoded.is_none() {
            losses.push(FbxLossCode::MaterialPropertyInvalid.note(format!(
                "material `{name}` ({fbx_id}) states unreadable `{prop}`"
            )));
        }
        decoded
    };
    let scalar = |prop: &str, losses: &mut Vec<LossNote>| {
        let vals = find_prop(node, prop)?;
        let first = vals.first()?;
        if first.as_str().is_some_and(|s| s.trim().is_empty()) {
            return None;
        }
        let decoded = first.as_f64().filter(|v| v.is_finite());
        if decoded.is_none() {
            losses.push(FbxLossCode::MaterialPropertyInvalid.note(format!(
                "material `{name}` ({fbx_id}) states unreadable `{prop}`"
            )));
        }
        decoded
    };

    let shading_model = node
        .child("ShadingModel")
        .and_then(|n| n.properties.first())
        .and_then(FbxProperty::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let base_color = vec3("BaseColor", losses).or_else(|| vec3("base_color", losses));
    let diffuse_color = vec3("DiffuseColor", losses).or_else(|| vec3("Diffuse", losses));
    let ambient_color = vec3("AmbientColor", losses).or_else(|| vec3("Ambient", losses));
    let specular_color = vec3("SpecularColor", losses).or_else(|| vec3("Specular", losses));
    let emissive_color = vec3("EmissiveColor", losses)
        .or_else(|| vec3("Emissive", losses))
        .or_else(|| vec3("emissive_color", losses));
    let diffuse_factor = scalar("DiffuseFactor", losses);
    let specular_factor = scalar("SpecularFactor", losses);
    let emissive_factor = scalar("EmissiveFactor", losses);
    let shininess = scalar("ShininessExponent", losses).or_else(|| scalar("Shininess", losses));
    let reflection_factor = scalar("ReflectionFactor", losses);
    let bump_factor = scalar("BumpFactor", losses).or_else(|| scalar("NormalScale", losses));
    let transparency_factor = scalar("TransparencyFactor", losses);
    let opacity = scalar("Opacity", losses);
    let metallic = scalar("Metallic", losses)
        .or_else(|| scalar("Metalness", losses))
        .or_else(|| scalar("metallic", losses));
    let roughness = scalar("Roughness", losses).or_else(|| scalar("roughness", losses));

    FbxMaterial {
        fbx_id,
        name,
        shading_model,
        base_color,
        diffuse_color,
        diffuse_factor,
        ambient_color,
        specular_color,
        specular_factor,
        emissive_color,
        emissive_factor,
        shininess,
        reflection_factor,
        bump_factor,
        transparency_factor,
        opacity,
        metallic,
        roughness,
    }
}

/// Extracts an `FbxTexture` from a `Texture` node in `Objects`.
pub(crate) fn extract_texture(
    node: &FbxNode,
    fbx_id: i64,
    name: String,
    find_prop: impl for<'a> Fn(&'a FbxNode, &str) -> Option<&'a [FbxProperty]>,
    losses: &mut Vec<LossNote>,
) -> FbxTexture {
    let child_str = |child_name: &str| {
        node.child(child_name)
            .and_then(|n| n.properties.first())
            .and_then(FbxProperty::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let mut vec3 = |prop: &str| {
        let vals = find_prop(node, prop)?;
        let decoded = crate::metadata::decode_vec3(vals);
        if decoded.is_none() {
            losses.push(FbxLossCode::MaterialPropertyInvalid.note(format!(
                "texture `{name}` ({fbx_id}) states unreadable `{prop}`"
            )));
        }
        decoded
    };
    let trans = vec3("Translation");
    let scale = vec3("Scaling");
    let rot = vec3("Rotation");
    FbxTexture {
        fbx_id,
        name,
        filename: child_str("FileName").or_else(|| child_str("Filename")),
        relative_filename: child_str("RelativeFilename"),
        u_offset: trans.map(|v| v[0]),
        v_offset: trans.map(|v| v[1]),
        u_scale: scale.map(|v| v[0]),
        v_scale: scale.map(|v| v[1]),
        rotation_deg: rot.map(|v| v[2]),
    }
}

/// Extracts an `FbxVideo` from a `Video` node in `Objects`.
pub(crate) fn extract_video(node: &FbxNode, fbx_id: i64, name: String) -> FbxVideo {
    let filename = node
        .child("Filename")
        .or_else(|| node.child("FileName"))
        .and_then(|n| n.properties.first())
        .and_then(FbxProperty::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let payload = if let Some(content_node) = node.child("Content") {
        if let Some(bytes) = content_node
            .properties
            .first()
            .and_then(FbxProperty::as_raw_bytes)
        {
            match validate_embedded_image(bytes) {
                Ok(media_type) => FbxVideoPayload::Embedded {
                    media_type,
                    bytes: bytes.to_vec(),
                },
                Err(reason) => FbxVideoPayload::UnsupportedOrCorrupt { reason },
            }
        } else if content_node
            .properties
            .first()
            .and_then(FbxProperty::raw_len)
            .is_some_and(|len| len > 0)
        {
            FbxVideoPayload::UnsupportedOrCorrupt {
                reason: "embedded video payload exceeded retention cap",
            }
        } else {
            FbxVideoPayload::External
        }
    } else {
        FbxVideoPayload::External
    };

    FbxVideo {
        fbx_id,
        name,
        filename,
        payload,
    }
}

const UNIT_NOISE_EPS: f64 = 1e-6;

fn clamp_unit_checked(v: f64) -> Option<(f64, bool)> {
    if !v.is_finite() {
        return None;
    }
    let clamped = !(-UNIT_NOISE_EPS..=1.0 + UNIT_NOISE_EPS).contains(&v);
    Some((v.clamp(0.0, 1.0), clamped))
}

fn clamp_unit(v: f64) -> Option<f64> {
    v.is_finite().then(|| v.clamp(0.0, 1.0))
}

fn insert_prop(
    props: &mut BTreeMap<NonBlankString, FiniteReal>,
    key: NonBlankString,
    value: Option<f64>,
) {
    if let Some(real) = value.and_then(FiniteReal::new) {
        props.insert(key, real);
    }
}

fn map_slot_name(raw: &str) -> String {
    let trimmed = raw.trim();
    match trimmed {
        "DiffuseColor" | "Diffuse" | "TEX_color_map" => "diffuse_color".to_owned(),
        "BaseColor" | "base_color" => "base_color".to_owned(),
        "NormalMap" | "Normal" | "TEX_normal_map" => "normal_map".to_owned(),
        "Bump" => "bump".to_owned(),
        "SpecularColor" => "specular_color".to_owned(),
        "EmissiveColor" | "TEX_emissive_map" => "emissive_color".to_owned(),
        "TransparencyFactor" | "TransparentColor" | "Opacity" => "transparency".to_owned(),
        "Roughness" | "TEX_roughness_map" => "roughness".to_owned(),
        "Metallic" | "Metalness" | "TEX_metallic_map" => "metallic".to_owned(),
        "TEX_ao_map" => "ambient_occlusion".to_owned(),
        "" => "diffuse_color".to_owned(),
        other => other.to_ascii_lowercase(),
    }
}

/// Maps a Blinn-Phong shininess exponent to an equivalent perceptual GGX roughness in `[0, 1]`.
fn roughness_from_shininess(shininess: f64) -> Option<f64> {
    if !shininess.is_finite() || shininess < 0.0 {
        return None;
    }
    Some((2.0 / (shininess + 2.0)).sqrt().clamp(0.0, 1.0))
}

/// Scene material/texture/video collections passed to [`lower_materials_and_assets`].
pub(crate) struct MaterialScene<'a> {
    pub(crate) materials: &'a [FbxMaterial],
    pub(crate) textures: &'a [FbxTexture],
    pub(crate) videos: &'a [FbxVideo],
    pub(crate) tex_to_material: &'a [MaterialTextureLink],
    pub(crate) video_to_texture: &'a [(i64, i64)],
    pub(crate) unsupported_material_nodes: usize,
}

/// Lowers parsed FBX materials, textures, and embedded videos into CADIR
/// `Appearance` and `Asset` records.
///
/// Returns `material_fbx_id -> AppearanceId`.
pub(crate) fn lower_materials_and_assets(
    ctx: &DecodeContext<'_>,
    scene: &MaterialScene<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeMap<i64, AppearanceId>, CodecError> {
    let materials = scene.materials;
    let textures = scene.textures;
    let videos = scene.videos;
    let tex_to_material = scene.tex_to_material;
    let video_to_texture = scene.video_to_texture;
    let unsupported_material_nodes = scene.unsupported_material_nodes;
    let mut tex_by_id: BTreeMap<i64, &FbxTexture> = BTreeMap::new();
    for tex in textures {
        tex_by_id.entry(tex.fbx_id).or_insert(tex);
    }
    let mut video_by_id: BTreeMap<i64, &FbxVideo> = BTreeMap::new();
    for vid in videos {
        video_by_id.entry(vid.fbx_id).or_insert(vid);
    }
    let mut tex_to_video: BTreeMap<i64, i64> = BTreeMap::new();
    for &(video_id, texture_id) in video_to_texture {
        if video_by_id.contains_key(&video_id) && tex_by_id.contains_key(&texture_id) {
            tex_to_video.entry(texture_id).or_insert(video_id);
        }
    }
    let mut mat_textures: BTreeMap<i64, Vec<&MaterialTextureLink>> = BTreeMap::new();
    for link in tex_to_material {
        if tex_by_id.contains_key(&link.texture_id) {
            mat_textures.entry(link.material_id).or_default().push(link);
        }
    }

    let mut embedded_assets: BTreeMap<i64, AssetId> = BTreeMap::new();
    let mut unlowered_reasons: Vec<String> = Vec::new();
    let mut asset_counter: usize = 0;

    // Track videos referenced by textures so standalone videos are checked honestly.
    let mut referenced_videos: BTreeSet<i64> = BTreeSet::new();
    let mut referenced_textures: BTreeSet<i64> = BTreeSet::new();

    let mut mat_to_appearance: BTreeMap<i64, AppearanceId> = BTreeMap::new();

    for (mat_idx, mat) in materials.iter().enumerate() {
        let app_id = AppearanceId::mint(format!("fbx:model:appearance#mat-{mat_idx}"))
            .map_err(|err| CodecError::malformed(format_args!("fbx appearance id: {err}")))?;
        let mut appearance = Appearance::new(app_id.clone());
        if !mat.name.trim().is_empty() {
            appearance.name = Some(mat.name.clone());
        }
        appearance.schema = Some(
            mat.shading_model
                .clone()
                .unwrap_or_else(|| "FbxMaterial".to_owned()),
        );

        let alpha = if let Some(t) = mat.transparency_factor {
            match clamp_unit_checked(1.0 - t) {
                Some((a, clamped)) => {
                    if clamped {
                        losses.push(FbxLossCode::MaterialPropertyInvalid.note(format!(
                            "material `{}` ({}) states out-of-range `TransparencyFactor` {t}; clamped to 0..=1",
                            mat.name, mat.fbx_id
                        )));
                    }
                    a
                }
                None => {
                    losses.push(FbxLossCode::MaterialPropertyInvalid.note(format!(
                        "material `{}` ({}) states non-finite `TransparencyFactor`; opaque assumed",
                        mat.name, mat.fbx_id
                    )));
                    1.0
                }
            }
        } else if let Some(o) = mat.opacity {
            match clamp_unit_checked(o) {
                Some((a, clamped)) => {
                    if clamped {
                        losses.push(FbxLossCode::MaterialPropertyInvalid.note(format!(
                            "material `{}` ({}) states out-of-range `Opacity` {o}; clamped to 0..=1",
                            mat.name, mat.fbx_id
                        )));
                    }
                    a
                }
                None => {
                    losses.push(FbxLossCode::MaterialPropertyInvalid.note(format!(
                        "material `{}` ({}) states non-finite `Opacity`; opaque assumed",
                        mat.name, mat.fbx_id
                    )));
                    1.0
                }
            }
        } else {
            1.0
        };

        let base_rgb = mat.base_color.or_else(|| {
            let d = mat.diffuse_color?;
            let f = mat.diffuse_factor.unwrap_or(1.0);
            if !f.is_finite() {
                return None;
            }
            Some([d[0] * f, d[1] * f, d[2] * f])
        });
        if let Some([r, g, b]) = base_rgb {
            if let (Some((cr, r_cl)), Some((cg, g_cl)), Some((cb, b_cl))) = (
                clamp_unit_checked(r),
                clamp_unit_checked(g),
                clamp_unit_checked(b),
            ) {
                if r_cl || g_cl || b_cl {
                    losses.push(FbxLossCode::MaterialPropertyInvalid.note(format!(
                        "material `{}` ({}) states out-of-range base colour [{r}, {g}, {b}]; clamped to 0..=1",
                        mat.name, mat.fbx_id
                    )));
                }
                appearance.base_color = Color::new(cr, cg, cb, alpha);
            } else {
                losses.push(FbxLossCode::MaterialPropertyInvalid.note(format!(
                    "material `{}` ({}) states non-finite base colour; base colour dropped",
                    mat.name, mat.fbx_id
                )));
            }
        }

        insert_prop(
            &mut appearance.properties,
            cadmpeg_core::nonblank_const!("diffuse_factor"),
            mat.diffuse_factor,
        );
        if let Some([r, g, b]) = mat.ambient_color {
            insert_prop(
                &mut appearance.properties,
                cadmpeg_core::nonblank_const!("ambient_r"),
                Some(r),
            );
            insert_prop(
                &mut appearance.properties,
                cadmpeg_core::nonblank_const!("ambient_g"),
                Some(g),
            );
            insert_prop(
                &mut appearance.properties,
                cadmpeg_core::nonblank_const!("ambient_b"),
                Some(b),
            );
        }
        if let Some([r, g, b]) = mat.specular_color {
            insert_prop(
                &mut appearance.properties,
                cadmpeg_core::nonblank_const!("specular_r"),
                Some(r),
            );
            insert_prop(
                &mut appearance.properties,
                cadmpeg_core::nonblank_const!("specular_g"),
                Some(g),
            );
            insert_prop(
                &mut appearance.properties,
                cadmpeg_core::nonblank_const!("specular_b"),
                Some(b),
            );
        }
        insert_prop(
            &mut appearance.properties,
            cadmpeg_core::nonblank_const!("specular_factor"),
            mat.specular_factor,
        );
        if let Some([r, g, b]) = mat.emissive_color {
            let ef = mat.emissive_factor.filter(|v| v.is_finite()).unwrap_or(1.0);
            insert_prop(
                &mut appearance.properties,
                cadmpeg_core::nonblank_const!("emissive_r"),
                Some(r * ef),
            );
            insert_prop(
                &mut appearance.properties,
                cadmpeg_core::nonblank_const!("emissive_g"),
                Some(g * ef),
            );
            insert_prop(
                &mut appearance.properties,
                cadmpeg_core::nonblank_const!("emissive_b"),
                Some(b * ef),
            );
        }
        insert_prop(
            &mut appearance.properties,
            cadmpeg_core::nonblank_const!("emissive_factor"),
            mat.emissive_factor,
        );
        insert_prop(
            &mut appearance.properties,
            cadmpeg_core::nonblank_const!("shininess"),
            mat.shininess,
        );
        insert_prop(
            &mut appearance.properties,
            cadmpeg_core::nonblank_const!("reflection_factor"),
            mat.reflection_factor,
        );
        insert_prop(
            &mut appearance.properties,
            cadmpeg_core::nonblank_const!("transparency_factor"),
            mat.transparency_factor,
        );
        insert_prop(
            &mut appearance.properties,
            cadmpeg_core::nonblank_const!("opacity"),
            mat.opacity,
        );
        let metallic = mat
            .metallic
            .and_then(clamp_unit)
            .or_else(|| mat.reflection_factor.and_then(clamp_unit));
        insert_prop(
            &mut appearance.properties,
            cadmpeg_core::nonblank_const!("metallic"),
            metallic,
        );
        let roughness = mat
            .roughness
            .and_then(clamp_unit)
            .or_else(|| mat.shininess.and_then(roughness_from_shininess));
        insert_prop(
            &mut appearance.properties,
            cadmpeg_core::nonblank_const!("roughness"),
            roughness,
        );

        if let Some(links) = mat_textures.get(&mat.fbx_id) {
            for link in links {
                referenced_textures.insert(link.texture_id);
                let Some(tex) = tex_by_id.get(&link.texture_id) else {
                    continue;
                };
                let Some(&video_id) = tex_to_video.get(&tex.fbx_id) else {
                    unlowered_reasons.push(format!(
                        "texture `{}` references an external unembedded file",
                        tex.name
                    ));
                    continue;
                };
                referenced_videos.insert(video_id);
                let Some(video) = video_by_id.get(&video_id) else {
                    continue;
                };

                let asset_id = if let Some(existing) = embedded_assets.get(&video_id) {
                    existing.clone()
                } else {
                    match &video.payload {
                        FbxVideoPayload::Embedded { media_type, bytes } => {
                            let aid = AssetId::mint(format!("fbx:model:asset#tex-{asset_counter}"))
                                .map_err(|err| {
                                    CodecError::malformed(format_args!("fbx asset id: {err}"))
                                })?;
                            asset_counter = asset_counter.checked_add(1).ok_or_else(|| {
                                CodecError::malformed("FBX asset counter overflowed")
                            })?;
                            let asset_name = video.filename.as_deref().or_else(|| {
                                (!video.name.trim().is_empty()).then_some(video.name.as_str())
                            });
                            let Some(asset) = Asset::embed(
                                ctx,
                                "retain FBX embedded texture",
                                aid.clone(),
                                asset_name,
                                Some(media_type),
                                bytes,
                            )?
                            else {
                                unlowered_reasons.push(format!(
                                    "texture `{}` video payload was empty",
                                    tex.name
                                ));
                                continue;
                            };
                            ctx.charge_entities(1, "FBX embedded texture asset")?;
                            ir.model.assets.push(asset);
                            embedded_assets.insert(video_id, aid.clone());
                            aid
                        }
                        FbxVideoPayload::External => {
                            unlowered_reasons.push(format!(
                                "texture `{}` video `{}` is external (unembedded)",
                                tex.name, video.name
                            ));
                            continue;
                        }
                        FbxVideoPayload::UnsupportedOrCorrupt { reason } => {
                            unlowered_reasons.push(format!(
                                "texture `{}` video `{}` skipped: {reason}",
                                tex.name, video.name
                            ));
                            continue;
                        }
                    }
                };

                let mut paths = Vec::new();
                if let Some(rel) = &tex.relative_filename {
                    paths.push(rel.clone());
                } else if let Some(file) = &tex.filename {
                    paths.push(file.clone());
                } else if let Some(file) = &video.filename {
                    paths.push(file.clone());
                }

                let mapping = TextureMap2d {
                    map_channel: Some(0),
                    u_offset: tex.u_offset.and_then(FiniteReal::new),
                    v_offset: tex.v_offset.and_then(FiniteReal::new),
                    u_scale: tex.u_scale.and_then(FiniteReal::new),
                    v_scale: tex.v_scale.and_then(FiniteReal::new),
                    rotation: tex.rotation_deg.map(f64::to_radians).and_then(Angle::new),
                    coordinates: Some(cadmpeg_core::nonblank_const!("uv0")),
                    ..TextureMap2d::new()
                };

                let slot = map_slot_name(&link.slot);
                let bump = match slot.as_str() {
                    "normal_map" => Some(BumpMap {
                        normal_map: Some(true),
                        normal_scale: mat.bump_factor.and_then(FiniteReal::new),
                        ..BumpMap::new()
                    }),
                    "bump" => Some(BumpMap {
                        normal_map: Some(false),
                        depth: mat.bump_factor.and_then(Length::new),
                        ..BumpMap::new()
                    }),
                    _ => None,
                };
                appearance.textures.push(TextureRef {
                    paths,
                    bump,
                    ..TextureRef::new(
                        TextureAssetId::Asset(asset_id),
                        slot,
                        "FbxTexture".to_owned(),
                        mapping,
                    )
                });
            }
        }

        ctx.charge_entities(1, "FBX appearance")?;
        ir.model.appearances.push(appearance);
        mat_to_appearance.insert(mat.fbx_id, app_id);
    }

    // Account for any unreferenced textures or videos honestly.
    for tex in textures {
        if !referenced_textures.contains(&tex.fbx_id) {
            unlowered_reasons.push(format!("unlinked texture `{}` not transferred", tex.name));
        }
    }
    for vid in videos {
        if !referenced_videos.contains(&vid.fbx_id) {
            match &vid.payload {
                FbxVideoPayload::External => {
                    unlowered_reasons.push(format!("unlinked external video `{}`", vid.name));
                }
                FbxVideoPayload::UnsupportedOrCorrupt { reason } => {
                    unlowered_reasons
                        .push(format!("unlinked video `{}` skipped: {reason}", vid.name));
                }
                FbxVideoPayload::Embedded { .. } => {
                    unlowered_reasons.push(format!("unlinked embedded video `{}`", vid.name));
                }
            }
        }
    }

    if !unlowered_reasons.is_empty() || unsupported_material_nodes > 0 {
        let count = unlowered_reasons
            .len()
            .checked_add(unsupported_material_nodes)
            .unwrap_or(unlowered_reasons.len());
        let detail = if let Some(first) = unlowered_reasons.first() {
            format!("FBX material/texture transfer incomplete ({count} item(s)): {first}")
        } else {
            format!(
                "FBX scene contains {unsupported_material_nodes} layered/shader material node(s) not lowered"
            )
        };
        losses.push(FbxLossCode::MaterialTextureNotTransferred.note(detail));
    }

    Ok(mat_to_appearance)
}

/// Inputs for binding connected FBX materials to a lowered tessellation.
pub(crate) struct TessMaterialBinding<'a> {
    pub(crate) tess_id: &'a TessellationId,
    pub(crate) geom_idx: usize,
    pub(crate) model_material_ids: &'a [i64],
    pub(crate) mat_to_appearance: &'a BTreeMap<i64, AppearanceId>,
    pub(crate) slot_to_group_name: Option<&'a BTreeMap<usize, String>>,
}

/// Emits appearance bindings on a tessellation from connected material slots.
pub(crate) fn bind_materials_to_tessellation(
    ctx: &DecodeContext<'_>,
    binding: &TessMaterialBinding<'_>,
    ir: &mut CadIr,
) -> Result<(), CodecError> {
    let tess_id = binding.tess_id;
    let geom_idx = binding.geom_idx;
    let model_material_ids = binding.model_material_ids;
    let mat_to_appearance = binding.mat_to_appearance;
    let slot_to_group_name = binding.slot_to_group_name;
    if model_material_ids.is_empty() {
        return Ok(());
    }

    if let Some(slot_groups) = slot_to_group_name {
        for (&slot, group_name) in slot_groups {
            let Some(mat_id) = model_material_ids.get(slot) else {
                continue;
            };
            let Some(app_id) = mat_to_appearance.get(mat_id) else {
                continue;
            };
            let bind_id = AppearanceBindingId::mint(format!(
                "fbx:model:appearance_binding#mesh-{geom_idx}-slot-{slot}"
            ))
            .map_err(|err| CodecError::malformed(format_args!("fbx binding id: {err}")))?;
            ctx.charge_entities(1, "FBX triangle group appearance binding")?;
            ir.model.appearance_bindings.push(AppearanceBinding::new(
                bind_id,
                AppearanceTarget::TriangleGroup {
                    tessellation: tess_id.clone(),
                    group: group_name.clone(),
                },
                app_id.clone(),
            ));
        }
        return Ok(());
    }

    // No per-polygon partition: bind the first connected material to the whole tessellation.
    if let Some(app_id) = model_material_ids
        .first()
        .and_then(|mat_id| mat_to_appearance.get(mat_id))
    {
        let bind_id =
            AppearanceBindingId::mint(format!("fbx:model:appearance_binding#mesh-{geom_idx}"))
                .map_err(|err| CodecError::malformed(format_args!("fbx binding id: {err}")))?;
        ctx.charge_entities(1, "FBX tessellation appearance binding")?;
        ir.model.appearance_bindings.push(AppearanceBinding::new(
            bind_id,
            AppearanceTarget::Tessellation(tess_id.clone()),
            app_id.clone(),
        ));
    }

    Ok(())
}
