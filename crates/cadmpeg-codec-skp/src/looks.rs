// SPDX-License-Identifier: Apache-2.0
//! Conversion of `SketchUp` materials, textures, face/occurrence appearance
//! bindings, per-face UV placements, tag colours/line styles, and viewport
//! styles from [`SkpModel`] into CADIR.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{
    Appearance, AppearanceBinding, AppearancePrecedence, AppearanceTarget, BumpMap, TextureAssetId,
    TextureMap2d, TextureRef,
};
use cadmpeg_ir::assets::{image_media_type, Asset, AssetId};
use cadmpeg_ir::native::{NativeRecord, NativeToken};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, Length};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::CadIr;
use serde_json::{Map, Value};

use crate::ids;
use crate::loss::SkpLossCode;
use crate::model::{
    DefIdx, Layer, LineStyle, Material, MaterialIdx, PbrProperties, Rgba, SkpModel, Style, Texture,
    UvMapping,
};

const INCH_TO_MM: f64 = 25.4;
#[cfg(test)]
const VERTICAL_TOLERANCE: f64 = 1e-3;
const SINGULAR_EPS: f64 = 1e-12;
const IDENTITY_EPS: f64 = 1e-12;
const SCHEMA_SKP_MATERIAL: &str = "SketchUpMaterial";
const SCHEMA_BITMAP: &str = "UnifiedBitmapSchema";

const IDENTITY_3X3: [f64; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

// Native arena names under the `skp` namespace.
const ARENA_MATERIAL_EXTRAS: &str = "material_extras";
const ARENA_FACE_BACK_MATERIALS: &str = "face_back_materials";
const ARENA_FACE_UV_MAPPINGS: &str = "face_uv_mappings";
const ARENA_TAG_LOOKS: &str = "tag_looks";
const ARENA_LINE_STYLES: &str = "line_styles";
const ARENA_STYLES: &str = "styles";

// Style item IDs present in both VFF `style.xml` and classic `CSkpStyle`.
const ITEM_EDGE_DISPLAY_MODE: &str = "1000";
const ITEM_EDGE_TYPE: &str = "1001";
const ITEM_EDGE_COLOR_MODE: &str = "1002";
const ITEM_EXTEND_LINES: &str = "1004";
const ITEM_LINE_EXTENSION: &str = "1005";
const ITEM_DRAW_SILHOUETTES: &str = "1006";
const ITEM_SILHOUETTE_WIDTH: &str = "1007";
const ITEM_DRAW_DEPTH_QUE: &str = "1008";
const ITEM_DEPTH_QUE_WIDTH: &str = "1009";
const ITEM_DRAW_LINE_ENDS: &str = "1010";
const ITEM_LINE_END_WIDTH: &str = "1011";
const ITEM_JITTER_EDGES: &str = "1012";
const ITEM_NPR_EDGE: &str = "1013";
const ITEM_FOREGROUND_COLOR: &str = "1014";
const ITEM_DRAW_BACK_EDGES: &str = "1015";
const ITEM_EDGE_HALO_FLAG: &str = "1016";

const ITEM_RENDER_MODE: &str = "2001";
const ITEM_FACE_FRONT_COLOR: &str = "2002";
const ITEM_FACE_BACK_COLOR: &str = "2003";
const ITEM_MODEL_TRANSPARENCY: &str = "2004";
const ITEM_MATERIAL_TRANSPARENCY: &str = "2005";
const ITEM_TRANSPARENCY_SORT: &str = "2006";
const ITEM_TEXTURE_ENABLED: &str = "2007";
const ITEM_TRANSPARENCY_FACTOR: &str = "2008";

const ITEM_BACKGROUND_COLOR: &str = "4000";
const ITEM_SKY_COLOR: &str = "4001";
const ITEM_DRAW_HORIZON: &str = "4002";
const ITEM_GROUND_COLOR: &str = "4003";
const ITEM_DRAW_GROUND: &str = "4004";
const ITEM_GROUND_TRANSPARENCY: &str = "4005";
const ITEM_DRAW_UNDERGROUND: &str = "4006";
const ITEM_HORIZON_COLOR: &str = "4007";

const ITEM_DISPLAY_WATERMARKS: &str = "5000";
const ITEM_WATERMARK_LIST: &str = "5001";

const ITEM_DISPLAY_COLOR_BY_LAYER: &str = "7011";

/// Summary counters accumulated while projecting looks into CADIR.
#[derive(Debug, Default)]
struct LooksTallies {
    colorized_shift: usize,
    colorized_tint: usize,
    ignored_color_alpha: usize,
    textures_over_budget: usize,
    textures_missing: usize,
    textures_bad_scale: usize,
    textures_inverted_roughness: usize,
    pbr_nondefault_disabled: usize,
    back_face_materials: usize,
    uv_front_positioned: usize,
    uv_back_positioned: usize,
    uv_perspective_4pin: usize,
    uv_skipped_singular: usize,
    tag_colors: usize,
    tag_line_styles: usize,
    color_by_tag_active: bool,
    style_face_colors: usize,
    style_edge_settings: usize,
    style_backdrop: usize,
    style_watermarks: usize,
    style_render_settings: usize,
    component_thumbnails: usize,
    bindings_unresolved: usize,
    damaged_records: usize,
    native_over_budget: usize,
}

/// Computes `SketchUp`'s face-plane orthonormal basis `(xr, yr)` from a face
/// normal.
///
/// Horizontal faces (where `|Z × n| < 1e-3`) snap to world axes: `(+X, +Y)`
/// when facing up and `(-X, +Y)` when facing down.
#[cfg(test)]
pub(crate) fn face_uv_basis(normal: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let [nx, ny, nz] = normal;
    let cx = -ny;
    let cy = nx;
    let clen = cx.hypot(cy);
    if !clen.is_finite() || clen < VERTICAL_TOLERANCE {
        let xr = if nz >= 0.0 {
            [1.0, 0.0, 0.0]
        } else {
            [-1.0, 0.0, 0.0]
        };
        (xr, [0.0, 1.0, 0.0])
    } else {
        let xr = [cx / clen, cy / clen, 0.0];
        let yr = [
            ny * xr[2] - nz * xr[1],
            nz * xr[0] - nx * xr[2],
            nx * xr[1] - ny * xr[0],
        ];
        (xr, yr)
    }
}

/// Inverts a row-major 3x3 matrix, returning `None` if singular or non-finite.
pub(crate) fn invert_3x3(m: [f64; 9]) -> Option<[f64; 9]> {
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

/// Evaluates texture coordinates `(u, v)` in tile units at a definition-local
/// point `point_in` (inches) on a face with plane basis `(xr, yr)`, optional
/// stored 3x3 texture-to-plane matrix `matrix`, and material tile size
/// `(tile_w_in, tile_h_in)` in inches.
///
/// Handles both affine and perspective (4-pin distorted) 3x3 matrices through
/// homogeneous division by `q`.
#[cfg(test)]
pub(crate) fn compute_face_uv(
    point_in: [f64; 3],
    xr: [f64; 3],
    yr: [f64; 3],
    matrix: Option<[f64; 9]>,
    tile_w_in: f64,
    tile_h_in: f64,
) -> Option<[f64; 2]> {
    if !tile_w_in.is_finite()
        || !tile_h_in.is_finite()
        || tile_w_in.abs() < SINGULAR_EPS
        || tile_h_in.abs() < SINGULAR_EPS
    {
        return None;
    }
    let px = point_in[0] * xr[0] + point_in[1] * xr[1] + point_in[2] * xr[2];
    let py = point_in[0] * yr[0] + point_in[1] * yr[1] + point_in[2] * yr[2];
    let (sx, sy) = match matrix {
        None => (px, py),
        Some(m) => {
            let inv = invert_3x3(m)?;
            let u = px * inv[0] + py * inv[3] + inv[6];
            let v = px * inv[1] + py * inv[4] + inv[7];
            let q = px * inv[2] + py * inv[5] + inv[8];
            if !q.is_finite() || q.abs() < SINGULAR_EPS {
                return None;
            }
            (u / q, v / q)
        }
    };
    let out = [sx / tile_w_in, sy / tile_h_in];
    (out[0].is_finite() && out[1].is_finite()).then_some(out)
}

fn bump(count: &mut usize) -> Result<(), CodecError> {
    *count = count
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed("skp looks counter overflow".to_owned()))?;
    Ok(())
}

fn add_counts(lhs: usize, rhs: usize) -> Result<usize, CodecError> {
    lhs.checked_add(rhs)
        .ok_or_else(|| CodecError::Malformed("skp looks counter overflow".to_owned()))
}

type PbrSlot<'s> = (
    &'s str,
    &'s str,
    Option<bool>,
    Option<&'s Texture>,
    Option<BumpMap>,
);

struct MaterialEmitter<'a, 'b> {
    ctx: &'a DecodeContext<'b>,
    ir: &'a mut CadIr,
    charged_members: &'a HashSet<String>,
    member_bytes: HashMap<&'a str, (&'a [u8], Option<&'a str>)>,
    asset_cache: HashMap<String, AssetId>,
    over_budget_members: HashSet<String>,
    extras_out: Vec<NativeRecord>,
    tallies: &'a mut LooksTallies,
}

struct TextureSlotSpec<'a> {
    mat_key: u64,
    asset_slot: &'a str,
    shader_slot: &'a str,
    tex: &'a Texture,
    tile_override_in: Option<(f64, f64)>,
    bump: Option<BumpMap>,
}

struct UvTarget<'a> {
    def_key: u64,
    face_entity_id: u64,
    face_id: &'a str,
    side: &'a str,
}

/// Converts materials, textures, bindings, UV placements, tag looks, line
/// styles, and viewport styles from `model` into `ir`.
pub(crate) fn apply(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    model: &SkpModel,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut tallies = LooksTallies::default();
    let mut seen_material_ids: HashSet<u64> = HashSet::new();
    let mut material_app_ids: Vec<Option<cadmpeg_ir::ids::AppearanceId>> =
        Vec::with_capacity(model.materials.len());

    let mut member_bytes: HashMap<&str, (&[u8], Option<&str>)> = HashMap::new();
    for mat in &model.materials {
        let iter_tex = mat.texture.iter().chain(mat.pbr.iter().flat_map(|p| {
            p.metallic_texture
                .iter()
                .chain(p.roughness_texture.iter())
                .chain(p.normal_texture.iter())
                .chain(p.ao_texture.iter())
        }));
        for tex in iter_tex {
            if let (Some(mp), Some(bytes)) =
                (tex.member_path.as_deref(), tex.image_bytes.as_deref())
            {
                if !mp.is_empty() && !bytes.is_empty() {
                    member_bytes
                        .entry(mp)
                        .or_insert((bytes, tex.mime.as_deref()));
                }
            }
        }
    }
    let over_budget_seed: HashSet<String> = model.over_budget_textures.iter().cloned().collect();
    tallies.textures_over_budget = over_budget_seed.len();
    let material_extras: Vec<NativeRecord> = {
        let mut emitter = MaterialEmitter {
            ctx,
            ir,
            charged_members: &model.charged_texture_members,
            member_bytes,
            asset_cache: HashMap::new(),
            over_budget_members: over_budget_seed,
            extras_out: Vec::new(),
            tallies: &mut tallies,
        };
        for (raw_mat_idx, mat) in model.materials.iter().enumerate() {
            let mat_key = if mat.entity_id != 0 && seen_material_ids.insert(mat.entity_id) {
                mat.entity_id
            } else {
                u64_from_index(raw_mat_idx) | (1u64 << 63)
            };
            let app_id = emitter.emit_material(mat, mat_key)?;
            material_app_ids.push(app_id);
        }
        emitter.extras_out
    };
    let mut face_back_records: Vec<NativeRecord> = Vec::new();
    let mut face_uv_records: Vec<NativeRecord> = Vec::new();
    let mut tag_look_records: Vec<NativeRecord> = Vec::new();
    let mut line_style_records: Vec<NativeRecord> = Vec::new();
    let mut style_records: Vec<NativeRecord> = Vec::new();

    // Build O(1) lookup sets of emitted targets so bindings never dangle when
    // geometry or structure skips an invalid record.
    let emitted_faces: HashSet<&str> = ir.geometry.faces.iter().map(|f| f.id.as_str()).collect();
    let emitted_edges: HashSet<&str> = ir.geometry.edges.iter().map(|e| e.id.as_str()).collect();
    let emitted_occurrences: HashSet<&str> =
        ir.model.occurrences.iter().map(|o| o.id.as_str()).collect();
    let bound_layer_ids: HashSet<String> = ir
        .model
        .appearance_bindings
        .iter()
        .filter_map(|b| match &b.target.entity {
            AppearanceTarget::Record { arena, id } if arena.as_str() == "presentation_layers" => {
                Some(id.as_str().to_owned())
            }
            _ => None,
        })
        .collect();

    for (raw_def_idx, def) in model.definitions.iter().enumerate() {
        let Some(def_idx) = DefIdx::from_usize(raw_def_idx) else {
            bump(&mut tallies.damaged_records)?;
            continue;
        };
        let def_key = ids::definition_key(def_idx, def);
        if def.thumbnail_path.is_some() {
            bump(&mut tallies.component_thumbnails)?;
        }

        for face in &def.faces {
            let fid = ids::face_id(def_key, face.entity_id);
            let fid_str = fid.as_str();
            let face_emitted = emitted_faces.contains(fid_str);

            if let Some(mat_idx) = face.front_material {
                if face_emitted {
                    if let Some(app_id) = lookup_app(&material_app_ids, mat_idx) {
                        ctx.charge_entities(1, "skp face appearance binding")?;
                        let mut binding = AppearanceBinding::new(
                            ids::appearance_binding_id("face", def_key, face.entity_id, "front"),
                            AppearanceTarget::Face(fid.clone()),
                            app_id.clone(),
                        );
                        binding.source_entity_id = Some(face.entity_id.to_string());
                        ir.model.appearance_bindings.push(binding);
                    } else {
                        bump(&mut tallies.bindings_unresolved)?;
                    }
                } else {
                    bump(&mut tallies.bindings_unresolved)?;
                }
            }

            if let Some(back_idx) = face.back_material {
                if let Some(app_id) = lookup_app(&material_app_ids, back_idx) {
                    if let Some(mat) = model.materials.get(back_idx.index()) {
                        let mut fields = Map::new();
                        fields.insert("face_id".to_owned(), Value::from(fid_str));
                        fields.insert("material_id".to_owned(), Value::from(mat.entity_id));
                        fields.insert("appearance_id".to_owned(), Value::from(app_id.as_str()));
                        fields.insert("face_emitted".to_owned(), Value::from(face_emitted));
                        push_native(
                            ctx,
                            &mut face_back_records,
                            ids::native_id("face-back-mat", def_key, face.entity_id),
                            fields,
                            &mut tallies,
                        )?;
                        bump(&mut tallies.back_face_materials)?;
                    }
                }
            }

            if let Some(uv_idx) = face.front_uv {
                if let Some(uv) = def.uv_mappings.get(uv_idx.index()) {
                    record_uv_mapping(
                        ctx,
                        &UvTarget {
                            def_key,
                            face_entity_id: face.entity_id,
                            face_id: fid_str,
                            side: "front",
                        },
                        uv,
                        &mut face_uv_records,
                        &mut tallies,
                    )?;
                }
            }
            if let Some(uv_idx) = face.back_uv {
                if let Some(uv) = def.uv_mappings.get(uv_idx.index()) {
                    record_uv_mapping(
                        ctx,
                        &UvTarget {
                            def_key,
                            face_entity_id: face.entity_id,
                            face_id: fid_str,
                            side: "back",
                        },
                        uv,
                        &mut face_uv_records,
                        &mut tallies,
                    )?;
                }
            }
        }

        for edge in &def.edges {
            let Some(mat_idx) = edge.material else {
                continue;
            };
            let eid = ids::edge_id(def_key, edge.entity_id);
            if !emitted_edges.contains(eid.as_str()) {
                bump(&mut tallies.bindings_unresolved)?;
                continue;
            }
            if let Some(app_id) = lookup_app(&material_app_ids, mat_idx) {
                ctx.charge_entities(1, "skp edge appearance binding")?;
                let mut binding = AppearanceBinding::new(
                    ids::appearance_binding_id("edge", def_key, edge.entity_id, "line"),
                    AppearanceTarget::Edge(eid),
                    app_id.clone(),
                );
                binding.source_entity_id = Some(edge.entity_id.to_string());
                ir.model.appearance_bindings.push(binding);
            } else {
                bump(&mut tallies.bindings_unresolved)?;
            }
        }

        for inst in &def.instances {
            let Some(mat_idx) = inst.material else {
                continue;
            };
            let oid = ids::occurrence_id(def_key, inst.entity_id);
            if !emitted_occurrences.contains(oid.as_str()) {
                bump(&mut tallies.bindings_unresolved)?;
                continue;
            }
            if let Some(app_id) = lookup_app(&material_app_ids, mat_idx) {
                ctx.charge_entities(1, "skp occurrence appearance binding")?;
                let mut binding = AppearanceBinding::new(
                    ids::appearance_binding_id("occ", def_key, inst.entity_id, "self"),
                    AppearanceTarget::Occurrence(oid),
                    app_id.clone(),
                );
                // SketchUp instance paint applies only to faces without their own material.
                binding.precedence = Some(AppearancePrecedence::Nearest);
                binding.source_entity_id = Some(inst.entity_id.to_string());
                ir.model.appearance_bindings.push(binding);
            } else {
                bump(&mut tallies.bindings_unresolved)?;
            }
        }
    }

    let mut seen_line_style_ids: HashSet<u64> = HashSet::new();
    for (raw_idx, line_style) in model.line_styles.iter().enumerate() {
        let ls_key =
            if line_style.entity_id != 0 && seen_line_style_ids.insert(line_style.entity_id) {
                line_style.entity_id
            } else {
                u64_from_index(raw_idx) | (1u64 << 63)
            };
        record_line_style(
            ctx,
            line_style,
            ls_key,
            &mut line_style_records,
            &mut tallies,
        )?;
    }

    let mut seen_layer_ids: HashSet<u64> = HashSet::new();
    for (raw_idx, layer) in model.layers.iter().enumerate() {
        let layer_key = if layer.entity_id != 0 && seen_layer_ids.insert(layer.entity_id) {
            layer.entity_id
        } else {
            u64_from_index(raw_idx) | (1u64 << 63)
        };
        let struct_layer_id = if layer.entity_id != 0 {
            format!("skp:tag:layer#t{}", layer.entity_id)
        } else {
            format!("skp:tag:layer#ti{raw_idx}")
        };
        let color_bound_by_structure = bound_layer_ids.contains(&struct_layer_id);
        record_tag_look(
            ctx,
            model,
            &TagLookInput {
                layer,
                layer_key,
                color_bound_by_structure,
                material_app_ids: &material_app_ids,
            },
            &mut tag_look_records,
            &mut tallies,
        )?;
    }

    let mut active_front_color: Option<Rgba> = None;
    let mut seen_style_ids: HashSet<u64> = HashSet::new();
    for (raw_idx, style) in model.styles.iter().enumerate() {
        let is_selected = model
            .selected_style
            .is_some_and(|sel| sel.index() == raw_idx);
        let working_xml = is_selected
            .then_some(model.working_style_xml.as_deref())
            .flatten();
        let style_key = if style.entity_id != 0 && seen_style_ids.insert(style.entity_id) {
            style.entity_id
        } else {
            u64_from_index(raw_idx) | (1u64 << 63)
        };
        let front_color = record_style(
            ctx,
            style,
            style_key,
            is_selected,
            working_xml,
            &mut style_records,
            &mut tallies,
        )?;
        if is_selected && front_color.is_some() {
            active_front_color = front_color;
        }
    }
    if model.styles.is_empty() {
        if let Some(ro) = &model.rendering_options {
            record_rendering_options_style(ctx, ro, &mut style_records, &mut tallies)?;
            active_front_color = ro.face_front_color;
        }
    } else if active_front_color.is_none() {
        active_front_color = model
            .rendering_options
            .as_ref()
            .and_then(|ro| ro.face_front_color);
    }
    if let Some(c) = active_front_color {
        bind_default_front_face_color(ctx, ir, c)?;
    }
    if model
        .rendering_options
        .as_ref()
        .is_some_and(|ro| ro.display_color_by_layer == Some(true))
    {
        tallies.color_by_tag_active = true;
    }

    // Store non-empty native arenas under the `skp` namespace.
    let mut set_arena =
        |name: &'static str, records: Vec<NativeRecord>| -> Result<(), CodecError> {
            if !records.is_empty()
                && ir
                    .native
                    .own_mut(token)
                    .set_arena_records(name, records)
                    .is_err()
            {
                bump(&mut tallies.damaged_records)?;
            }
            Ok(())
        };
    set_arena(ARENA_MATERIAL_EXTRAS, material_extras)?;
    set_arena(ARENA_FACE_BACK_MATERIALS, face_back_records)?;
    set_arena(ARENA_FACE_UV_MAPPINGS, face_uv_records)?;
    set_arena(ARENA_TAG_LOOKS, tag_look_records)?;
    set_arena(ARENA_LINE_STYLES, line_style_records)?;
    set_arena(ARENA_STYLES, style_records)?;

    emit_losses(&tallies, losses)?;
    Ok(())
}

fn lookup_app(
    material_app_ids: &[Option<cadmpeg_ir::ids::AppearanceId>],
    idx: MaterialIdx,
) -> Option<&cadmpeg_ir::ids::AppearanceId> {
    material_app_ids.get(idx.index())?.as_ref()
}

fn push_native(
    ctx: &DecodeContext<'_>,
    out: &mut Vec<NativeRecord>,
    id: Result<cadmpeg_ir::ids::NativeId, cadmpeg_ir::ids::IdentityError>,
    fields: Map<String, Value>,
    tallies: &mut LooksTallies,
) -> Result<(), CodecError> {
    let Ok(id) = id else {
        bump(&mut tallies.damaged_records)?;
        return Ok(());
    };
    let Ok(identity) = cadmpeg_ir::ids::Identity::new(id.as_str()) else {
        bump(&mut tallies.damaged_records)?;
        return Ok(());
    };
    let Ok(record) = NativeRecord::new(identity, fields) else {
        bump(&mut tallies.damaged_records)?;
        return Ok(());
    };
    let approx_bytes = match record.stored_fields_json() {
        Some(fields_json) => u64_from_index(record.identity().as_str().len())
            .checked_add(u64_from_index(fields_json.len()))
            .and_then(|n| n.checked_add(8))
            .ok_or_else(|| {
                CodecError::Malformed("skp looks native record size overflow".to_owned())
            })?,
        None => u64_from_index(record.canonical_json_view().len()),
    };
    if approx_bytes > ctx.retained_bytes_available() {
        bump(&mut tallies.native_over_budget)?;
        return Ok(());
    }
    ctx.retain_bytes(approx_bytes, "skp looks native record")?;
    ctx.charge_entities(1, "skp looks native record")?;
    out.push(record);
    Ok(())
}

fn material_opacity(mat: &Material, tallies: &mut LooksTallies) -> Result<f64, CodecError> {
    if mat.use_alpha {
        if let Some(raw) = mat.alpha {
            if raw.is_finite() {
                // `model::Material::alpha` stores opacity (0 = clear, 1 = opaque),
                // matching `ModelBuilder::add_material`.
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

impl MaterialEmitter<'_, '_> {
    fn emit_material(
        &mut self,
        mat: &Material,
        mat_key: u64,
    ) -> Result<Option<cadmpeg_ir::ids::AppearanceId>, CodecError> {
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

        if let Some(pbr) = &mat.pbr {
            if self.emit_pbr(mat, mat_key, pbr, &mut app, &mut extras)? {
                has_extras = true;
            }
        }

        self.ctx.charge_entities(1, "skp material appearance")?;
        self.ir.model.appearances.push(app);

        if has_extras {
            extras.insert("material_id".to_owned(), Value::from(mat.entity_id));
            extras.insert("appearance_id".to_owned(), Value::from(app_id.as_str()));
            push_native(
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
        mat: &Material,
        mat_key: u64,
        pbr: &PbrProperties,
        app: &mut Appearance,
        extras: &mut Map<String, Value>,
    ) -> Result<bool, CodecError> {
        let mut has_extras = false;
        let xml_pbr = mat.xml.as_deref().and_then(parse_material_xml_pbr_extras);
        let workflow_pbr = xml_pbr.as_ref().is_some_and(|x| x.workflow == Some(1));

        let tile_override = xml_pbr.as_ref().and_then(|x| match (x.x_scale, x.y_scale) {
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

        if let Some(xp) = &xml_pbr {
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
        let pbr_slots: [PbrSlot<'_>; 4] = [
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
        for (asset_slot, shader_slot, enabled, tex_opt, bump) in pbr_slots {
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
                bump,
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
        spec: &TextureSlotSpec<'_>,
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
                        self.over_budget_members.insert(member.to_owned());
                    }
                    return Ok(None);
                };
                self.asset_cache
                    .insert(member.to_owned(), embedded_id.clone());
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
            real_world_scale_x: w_in.and_then(|w| Length::new(w * INCH_TO_MM)),
            real_world_scale_y: h_in.and_then(|h| Length::new(h * INCH_TO_MM)),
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
            .or_else(|| sniff_image_media_type(bytes));
        let id = ids::texture_asset_id(mat_entity_id, asset_slot);
        let asset = if already_charged {
            let Some(data) = cadmpeg_ir::assets::AssetData::new(bytes.to_vec()) else {
                bump(&mut self.tallies.textures_missing)?;
                return Ok(None);
            };
            Asset::try_new(
                id.clone(),
                base_name.map(str::to_owned),
                media_type.map(str::to_owned),
                cadmpeg_ir::assets::AssetContent::Embedded { data },
                None,
            )
            .map_err(|_| CodecError::Malformed("skp texture asset rejected".to_owned()))?
        } else {
            if u64_from_index(bytes.len()) > self.ctx.retained_bytes_available() {
                bump(&mut self.tallies.textures_over_budget)?;
                return Ok(None);
            }
            let Some(embedded) = Asset::embed(
                self.ctx,
                "retain SketchUp texture image",
                id.clone(),
                base_name,
                media_type,
                bytes,
            )?
            else {
                bump(&mut self.tallies.textures_missing)?;
                return Ok(None);
            };
            embedded
        };
        self.ctx.charge_entities(1, "skp material texture asset")?;
        self.ir.model.assets.push(asset);
        Ok(Some(id))
    }
}

fn sanitize_basename(raw: &str) -> Option<&str> {
    let base = raw.rsplit(['/', '\\']).next()?.trim();
    if base.is_empty() || base.chars().any(char::is_control) {
        return None;
    }
    Some(base)
}

fn sniff_image_media_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.starts_with(b"BM") {
        Some("image/bmp")
    } else if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        Some("image/tiff")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

fn record_uv_mapping(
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
    if perspective {
        bump(&mut tallies.uv_perspective_4pin)?;
    }
    if mat_3x3.is_some_and(|m| invert_3x3(m).is_none()) {
        bump(&mut tallies.uv_skipped_singular)?;
    }
    if target.side == "front" {
        bump(&mut tallies.uv_front_positioned)?;
    } else {
        bump(&mut tallies.uv_back_positioned)?;
    }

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
    push_native(
        ctx,
        out,
        ids::native_id(kind, target.def_key, target.face_entity_id),
        fields,
        tallies,
    )
}

fn matrix_4x4_to_3x3(m: [f64; 16]) -> [f64; 9] {
    [m[0], m[1], m[2], m[4], m[5], m[6], m[8], m[9], m[10]]
}

fn record_line_style(
    ctx: &DecodeContext<'_>,
    line_style: &LineStyle,
    ls_key: u64,
    out: &mut Vec<NativeRecord>,
    tallies: &mut LooksTallies,
) -> Result<(), CodecError> {
    let mut fields = Map::new();
    fields.insert("entity_id".to_owned(), Value::from(line_style.entity_id));
    fields.insert("name".to_owned(), Value::from(line_style.name.as_str()));
    fields.insert(
        "pattern".to_owned(),
        Value::from(line_style.pattern.as_str()),
    );
    if let Some(w) = line_style.width_scale.filter(|v| v.is_finite()) {
        fields.insert("width_scale".to_owned(), Value::from(w));
    }
    if let Some(l) = line_style.length_scale.filter(|v| v.is_finite()) {
        fields.insert("length_scale".to_owned(), Value::from(l));
    }
    if let Some(lt) = line_style.line_type {
        fields.insert("line_type".to_owned(), Value::from(lt));
    }
    fields.insert("user_flag".to_owned(), Value::from(line_style.user_flag));
    push_native(
        ctx,
        out,
        ids::native_id("line-style", 0, ls_key),
        fields,
        tallies,
    )
}

struct TagLookInput<'a> {
    layer: &'a Layer,
    layer_key: u64,
    color_bound_by_structure: bool,
    material_app_ids: &'a [Option<cadmpeg_ir::ids::AppearanceId>],
}

fn record_tag_look(
    ctx: &DecodeContext<'_>,
    model: &SkpModel,
    input: &TagLookInput<'_>,
    out: &mut Vec<NativeRecord>,
    tallies: &mut LooksTallies,
) -> Result<(), CodecError> {
    let TagLookInput {
        layer,
        layer_key,
        color_bound_by_structure,
        material_app_ids,
    } = *input;
    let mat_color = layer
        .material
        .and_then(|idx| model.materials.get(idx.index()))
        .and_then(|mat| mat.color);
    let color = if color_bound_by_structure {
        None
    } else {
        layer.color.or(mat_color)
    };
    let app_id = layer
        .material
        .and_then(|idx| lookup_app(material_app_ids, idx));
    let line_style_id = layer
        .line_style
        .and_then(|idx| model.line_styles.get(idx.index()))
        .map(|ls| ls.entity_id);
    if color.is_none() && app_id.is_none() && line_style_id.is_none() {
        return Ok(());
    }
    let mut fields = Map::new();
    fields.insert("layer_entity_id".to_owned(), Value::from(layer.entity_id));
    fields.insert("name".to_owned(), Value::from(layer.name.as_str()));
    if let Some(c) = color {
        fields.insert("color".to_owned(), rgba_json(c));
        bump(&mut tallies.tag_colors)?;
    }
    if let Some(id) = app_id {
        fields.insert("appearance_id".to_owned(), Value::from(id.as_str()));
    }
    if let Some(ls_id) = line_style_id {
        fields.insert("line_style_entity_id".to_owned(), Value::from(ls_id));
        bump(&mut tallies.tag_line_styles)?;
    }
    push_native(
        ctx,
        out,
        ids::native_id("tag-look", 0, layer_key),
        fields,
        tallies,
    )
}

fn bind_default_front_face_color(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    c: Rgba,
) -> Result<(), CodecError> {
    let root_id = ids::root_definition_id();
    let Some(root_def) = ir
        .model
        .product_definitions
        .iter()
        .find(|pd| pd.id == root_id)
    else {
        return Ok(());
    };
    let has_occurrences = !root_def.occurrences.is_empty();
    let Some(color) = Color::new(
        f64::from(c.r) / 255.0,
        f64::from(c.g) / 255.0,
        f64::from(c.b) / 255.0,
        1.0,
    ) else {
        return Ok(());
    };
    let app_id = ids::color_appearance_id([c.r, c.g, c.b, 255]);
    if !ir.model.appearances.iter().any(|a| a.id == app_id) {
        ctx.charge_entities(1, "skp default front face color")?;
        ir.model.appearances.push(Appearance::of_color(
            app_id.clone(),
            "skp_default_face_color",
            color,
        ));
    }
    let bind_id = ids::appearance_binding_id("def", 0, 0, "default-front");
    if !ir.model.appearance_bindings.iter().any(|b| b.id == bind_id) {
        ctx.charge_entities(1, "skp default front face color binding")?;
        let mut binding =
            AppearanceBinding::new(bind_id, AppearanceTarget::Definition(root_id), app_id);
        if has_occurrences {
            binding.precedence = Some(AppearancePrecedence::Nearest);
        }
        ir.model.appearance_bindings.push(binding);
    }
    Ok(())
}

fn record_style(
    ctx: &DecodeContext<'_>,
    style: &Style,
    style_key: u64,
    is_selected: bool,
    working_xml: Option<&str>,
    out: &mut Vec<NativeRecord>,
    tallies: &mut LooksTallies,
) -> Result<Option<Rgba>, CodecError> {
    let mut props = style.properties.clone();
    let mut watermarks: Vec<Value> = Vec::new();
    let mut npr_edge: Option<Map<String, Value>> = None;
    if let Some(xml) = style.xml.as_deref() {
        parse_style_xml(xml, &mut props, &mut watermarks, &mut npr_edge);
    }
    // Working copy holds active toggles such as Color by Tag.
    let mut working_watermarks: Vec<Value> = Vec::new();
    let mut working_npr_edge: Option<Map<String, Value>> = None;
    if let Some(xml) = working_xml {
        parse_style_xml(
            xml,
            &mut props,
            &mut working_watermarks,
            &mut working_npr_edge,
        );
        if !working_watermarks.is_empty() {
            watermarks = working_watermarks;
        }
        if working_npr_edge.is_some() {
            npr_edge = working_npr_edge;
        }
    }

    let mut fields = Map::new();
    fields.insert("entity_id".to_owned(), Value::from(style.entity_id));
    fields.insert("name".to_owned(), Value::from(style.name.as_str()));
    if !style.description.is_empty() {
        fields.insert(
            "description".to_owned(),
            Value::from(style.description.as_str()),
        );
    }
    if let Some(path) = style.path.as_deref().filter(|s| !s.is_empty()) {
        fields.insert("path".to_owned(), Value::from(path));
    }
    fields.insert("active".to_owned(), Value::from(is_selected));

    // Face default colours.
    let mut face_colors = Map::new();
    let front_color = parse_packed_color(&props, ITEM_FACE_FRONT_COLOR);
    if let Some(c) = front_color {
        face_colors.insert("front".to_owned(), rgba_json(c));
    }
    if let Some(c) = parse_packed_color(&props, ITEM_FACE_BACK_COLOR) {
        face_colors.insert("back".to_owned(), rgba_json(c));
    }
    if !face_colors.is_empty() {
        fields.insert("face_colors".to_owned(), Value::Object(face_colors));
        bump(&mut tallies.style_face_colors)?;
    }

    // Edge settings.
    let mut edges = Map::new();
    insert_u32_prop(&props, ITEM_EDGE_DISPLAY_MODE, "display_mode", &mut edges);
    insert_u32_prop(&props, ITEM_EDGE_TYPE, "edge_type", &mut edges);
    insert_u32_prop(&props, ITEM_EDGE_COLOR_MODE, "color_mode", &mut edges);
    insert_bool_prop(&props, ITEM_EXTEND_LINES, "extend_lines", &mut edges);
    insert_u32_prop(&props, ITEM_LINE_EXTENSION, "line_extension", &mut edges);
    insert_bool_prop(
        &props,
        ITEM_DRAW_SILHOUETTES,
        "draw_silhouettes",
        &mut edges,
    );
    insert_u32_prop(
        &props,
        ITEM_SILHOUETTE_WIDTH,
        "silhouette_width",
        &mut edges,
    );
    insert_bool_prop(&props, ITEM_DRAW_DEPTH_QUE, "draw_depth_que", &mut edges);
    insert_u32_prop(&props, ITEM_DEPTH_QUE_WIDTH, "depth_que_width", &mut edges);
    insert_bool_prop(&props, ITEM_DRAW_LINE_ENDS, "draw_line_ends", &mut edges);
    insert_u32_prop(&props, ITEM_LINE_END_WIDTH, "line_end_width", &mut edges);
    insert_bool_prop(&props, ITEM_JITTER_EDGES, "jitter_edges", &mut edges);
    if let Some(c) = parse_packed_color(&props, ITEM_FOREGROUND_COLOR) {
        edges.insert("foreground_color".to_owned(), rgba_json(c));
    }
    insert_bool_prop(&props, ITEM_DRAW_BACK_EDGES, "draw_back_edges", &mut edges);
    insert_bool_prop(&props, ITEM_EDGE_HALO_FLAG, "edge_halo", &mut edges);
    if let Some(npr) = npr_edge {
        edges.insert("npr_edge".to_owned(), Value::Object(npr));
    }
    if !edges.is_empty() {
        fields.insert("edges".to_owned(), Value::Object(edges));
        bump(&mut tallies.style_edge_settings)?;
    }

    // Background, sky, horizon, and ground.
    let mut backdrop = Map::new();
    if let Some(c) = parse_packed_color(&props, ITEM_BACKGROUND_COLOR) {
        backdrop.insert("background_color".to_owned(), rgba_json(c));
    }
    if let Some(c) = parse_packed_color(&props, ITEM_SKY_COLOR) {
        backdrop.insert("sky_color".to_owned(), rgba_json(c));
    }
    insert_bool_prop(&props, ITEM_DRAW_HORIZON, "sky_enabled", &mut backdrop);
    if let Some(c) = parse_packed_color(&props, ITEM_GROUND_COLOR) {
        backdrop.insert("ground_color".to_owned(), rgba_json(c));
    }
    insert_bool_prop(&props, ITEM_DRAW_GROUND, "ground_enabled", &mut backdrop);
    insert_u32_prop(
        &props,
        ITEM_GROUND_TRANSPARENCY,
        "ground_transparency",
        &mut backdrop,
    );
    insert_bool_prop(
        &props,
        ITEM_DRAW_UNDERGROUND,
        "draw_underground",
        &mut backdrop,
    );
    if let Some(c) = parse_packed_color(&props, ITEM_HORIZON_COLOR) {
        backdrop.insert("horizon_color".to_owned(), rgba_json(c));
    }
    if !backdrop.is_empty() {
        fields.insert("backdrop".to_owned(), Value::Object(backdrop));
        bump(&mut tallies.style_backdrop)?;
    }

    // Watermarks (personal `info_filename` paths are omitted).
    let display_wm = props
        .get(ITEM_DISPLAY_WATERMARKS)
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    if display_wm || !watermarks.is_empty() {
        let mut wm_obj = Map::new();
        wm_obj.insert("display".to_owned(), Value::from(display_wm));
        if !watermarks.is_empty() {
            wm_obj.insert("entries".to_owned(), Value::Array(watermarks));
        }
        fields.insert("watermarks".to_owned(), Value::Object(wm_obj));
        bump(&mut tallies.style_watermarks)?;
    }

    // Render mode, transparency, and color-by-tag settings.
    let mut render = Map::new();
    insert_u32_prop(&props, ITEM_RENDER_MODE, "render_mode", &mut render);
    insert_bool_prop(
        &props,
        ITEM_MODEL_TRANSPARENCY,
        "model_transparency",
        &mut render,
    );
    insert_bool_prop(
        &props,
        ITEM_MATERIAL_TRANSPARENCY,
        "material_transparency",
        &mut render,
    );
    insert_u32_prop(
        &props,
        ITEM_TRANSPARENCY_SORT,
        "transparency_sort",
        &mut render,
    );
    insert_bool_prop(&props, ITEM_TEXTURE_ENABLED, "textures", &mut render);
    if let Some(v) = props
        .get(ITEM_TRANSPARENCY_FACTOR)
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| v.is_finite())
    {
        render.insert("transparency_factor".to_owned(), Value::from(v));
    }
    let color_by_tag = props
        .get(ITEM_DISPLAY_COLOR_BY_LAYER)
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    if props.contains_key(ITEM_DISPLAY_COLOR_BY_LAYER) {
        render.insert("color_by_tag".to_owned(), Value::from(color_by_tag));
    }
    if is_selected && color_by_tag {
        tallies.color_by_tag_active = true;
    }
    if !render.is_empty() {
        fields.insert("render".to_owned(), Value::Object(render));
        bump(&mut tallies.style_render_settings)?;
    }

    push_native(
        ctx,
        out,
        ids::native_id("style", 0, style_key),
        fields,
        tallies,
    )?;
    Ok(front_color)
}

struct XmlPbrExtras {
    workflow: Option<u32>,
    x_scale: Option<f64>,
    y_scale: Option<f64>,
    roughness_invert: Option<bool>,
    base_color_factor: Option<[u8; 4]>,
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
        roughness_invert: None,
        base_color_factor: None,
    };
    if let Some(pbr) = mat
        .children()
        .find(|node| node.tag_name().name() == "pbrMR")
    {
        extras.x_scale = pbr.attribute("xScale").and_then(|s| s.parse::<f64>().ok());
        extras.y_scale = pbr.attribute("yScale").and_then(|s| s.parse::<f64>().ok());
        for child in pbr.children().filter(roxmltree::Node::is_element) {
            let text = child.text().map_or("", str::trim);
            match child.tag_name().name() {
                "roughness_texture_invert" => {
                    extras.roughness_invert = Some(text == "1");
                }
                "baseColorFactor" => {
                    if let Ok(packed) = text.parse::<u32>() {
                        extras.base_color_factor = Some(packed.to_le_bytes());
                    }
                }
                _ => {}
            }
        }
    }
    Some(extras)
}

fn parse_style_xml(
    xml: &str,
    props: &mut BTreeMap<String, String>,
    watermarks: &mut Vec<Value>,
    npr_edge: &mut Option<Map<String, Value>>,
) {
    let Ok(doc) = roxmltree::Document::parse(xml) else {
        return;
    };
    for node in doc.descendants().filter(roxmltree::Node::is_element) {
        if node.tag_name().name() == "item" {
            let Some(id) = node.attribute("id") else {
                continue;
            };
            if id == ITEM_NPR_EDGE {
                if let Some(npr) = node
                    .descendants()
                    .find(|n| n.is_element() && n.tag_name().name() == "nprEdge")
                {
                    let mut entry = Map::new();
                    for (attr, out_key) in [
                        ("dropoutLength", "dropout_length"),
                        ("fadeFactor", "fade_factor"),
                        ("width", "width"),
                        ("useHalo", "use_halo"),
                        ("haloLength", "halo_length"),
                        ("numProtos", "num_protos"),
                    ] {
                        if let Some(val) = npr.attribute(attr) {
                            entry.insert(out_key.to_owned(), Value::from(val));
                        }
                    }
                    let lengths: Vec<Value> = npr
                        .descendants()
                        .filter(|n| n.is_element() && n.tag_name().name() == "length")
                        .filter_map(|n| n.text().map(str::trim))
                        .filter(|s| !s.is_empty())
                        .map(Value::from)
                        .collect();
                    if !lengths.is_empty() {
                        entry.insert("lengths".to_owned(), Value::Array(lengths));
                    }
                    if !entry.is_empty() {
                        *npr_edge = Some(entry);
                    }
                }
            } else if id == ITEM_WATERMARK_LIST {
                for si in node
                    .descendants()
                    .filter(|n| n.is_element() && n.tag_name().name() == "screenimage")
                {
                    let Some(name) = si.attribute("name") else {
                        continue;
                    };
                    if name == "<MODEL SPACE>" {
                        continue;
                    }
                    let mut entry = Map::new();
                    entry.insert("name".to_owned(), Value::from(name));
                    for (attr, out_key) in [
                        ("position", "position"),
                        ("tiled", "tiled"),
                        ("stretched", "stretched"),
                        ("maintainAR", "maintain_ar"),
                        ("background", "background"),
                        ("alphaScale", "alpha_scale"),
                        ("scale", "scale"),
                        ("fittingType", "fitting_type"),
                        ("stretchType", "stretch_type"),
                        ("intensForAlpha", "intensity_for_alpha"),
                    ] {
                        if let Some(val) = si.attribute(attr) {
                            entry.insert(out_key.to_owned(), Value::from(val));
                        }
                    }
                    if let Some(img) = si
                        .descendants()
                        .find(|n| n.is_element() && n.tag_name().name() == "image")
                    {
                        if let Some(path) = img.attribute("path").and_then(sanitize_basename) {
                            entry.insert("image".to_owned(), Value::from(path));
                        }
                    }
                    watermarks.push(Value::Object(entry));
                }
            } else if let Some(variant) = node
                .children()
                .find(|n| n.is_element() && n.tag_name().name() == "variant")
            {
                if let Some(text) = variant.text().map(str::trim).filter(|s| !s.is_empty()) {
                    props.insert(id.to_owned(), text.to_owned());
                }
            }
        }
    }
}

fn parse_packed_color(props: &BTreeMap<String, String>, key: &str) -> Option<Rgba> {
    let raw = props.get(key)?;
    let packed = if let Ok(signed) = raw.parse::<i32>() {
        u32::from_ne_bytes(signed.to_ne_bytes())
    } else if let Ok(unsigned) = raw.parse::<u32>() {
        unsigned
    } else {
        return None;
    };
    let [r, g, b, a] = packed.to_le_bytes();
    Some(Rgba { r, g, b, a })
}

fn insert_u32_prop(
    props: &BTreeMap<String, String>,
    key: &str,
    out_key: &str,
    out: &mut Map<String, Value>,
) {
    if let Some(v) = props.get(key).and_then(|s| s.parse::<i64>().ok()) {
        out.insert(out_key.to_owned(), Value::from(v));
    }
}

fn insert_bool_prop(
    props: &BTreeMap<String, String>,
    key: &str,
    out_key: &str,
    out: &mut Map<String, Value>,
) {
    if let Some(s) = props.get(key) {
        let val = s == "1" || s.eq_ignore_ascii_case("true");
        out.insert(out_key.to_owned(), Value::from(val));
    }
}

fn insert_prop(props: &mut BTreeMap<NonBlankString, FiniteReal>, key: &str, value: f64) {
    if let (Some(k), Some(v)) = (NonBlankString::new(key.to_owned()), FiniteReal::new(value)) {
        props.insert(k, v);
    }
}

fn rgba_json(c: Rgba) -> Value {
    Value::from(vec![c.r, c.g, c.b, c.a])
}

fn record_rendering_options_style(
    ctx: &DecodeContext<'_>,
    ro: &crate::model::RenderingOptions,
    out: &mut Vec<NativeRecord>,
    tallies: &mut LooksTallies,
) -> Result<(), CodecError> {
    let mut fields = Map::new();
    fields.insert("source".to_owned(), Value::from("rendering_options"));
    fields.insert("active".to_owned(), Value::from(true));

    let mut face_colors = Map::new();
    if let Some(c) = ro.face_front_color {
        face_colors.insert("front".to_owned(), rgba_json(c));
    }
    if let Some(c) = ro.face_back_color {
        face_colors.insert("back".to_owned(), rgba_json(c));
    }
    if !face_colors.is_empty() {
        fields.insert("face_colors".to_owned(), Value::Object(face_colors));
        bump(&mut tallies.style_face_colors)?;
    }

    let mut edges = Map::new();
    if let Some(v) = ro.edge_display_mode {
        edges.insert("display_mode".to_owned(), Value::from(v));
    }
    if let Some(v) = ro.edge_color_mode {
        edges.insert("color_mode".to_owned(), Value::from(v));
    }
    if !edges.is_empty() {
        fields.insert("edges".to_owned(), Value::Object(edges));
        bump(&mut tallies.style_edge_settings)?;
    }

    let mut backdrop = Map::new();
    if let Some(c) = ro.background_color {
        backdrop.insert("background_color".to_owned(), rgba_json(c));
    }
    if let Some(c) = ro.sky_color {
        backdrop.insert("sky_color".to_owned(), rgba_json(c));
    }
    if let Some(c) = ro.horizon_color {
        backdrop.insert("horizon_color".to_owned(), rgba_json(c));
    }
    if let Some(c) = ro.ground_color {
        backdrop.insert("ground_color".to_owned(), rgba_json(c));
    }
    if let Some(v) = ro.display_fog {
        backdrop.insert("display_fog".to_owned(), Value::from(v));
    }
    if let Some(c) = ro.fog_color {
        backdrop.insert("fog_color".to_owned(), rgba_json(c));
    }
    if !backdrop.is_empty() {
        fields.insert("backdrop".to_owned(), Value::Object(backdrop));
        bump(&mut tallies.style_backdrop)?;
    }

    let mut render = Map::new();
    if let Some(v) = ro.render_mode {
        render.insert("render_mode".to_owned(), Value::from(v));
    }
    if let Some(v) = ro.display_color_by_layer {
        render.insert("color_by_tag".to_owned(), Value::from(v));
    }
    if let Some(v) = ro.draw_hidden_geometry {
        render.insert("draw_hidden_geometry".to_owned(), Value::from(v));
    }
    if let Some(v) = ro.draw_hidden_objects {
        render.insert("draw_hidden_objects".to_owned(), Value::from(v));
    }
    if !render.is_empty() {
        fields.insert("render".to_owned(), Value::Object(render));
        bump(&mut tallies.style_render_settings)?;
    }

    if fields.len() > 2 {
        push_native(
            ctx,
            out,
            ids::native_id("style-render-opts", 0, 0),
            fields,
            tallies,
        )?;
    }
    Ok(())
}

fn emit_losses(tallies: &LooksTallies, losses: &mut Vec<LossNote>) -> Result<(), CodecError> {
    let colorized_total = add_counts(tallies.colorized_shift, tallies.colorized_tint)?;
    if colorized_total > 0 {
        losses.push(
            SkpLossCode::ColorizedTexture
                .note(format!(
                    "{} shift and {} tint colorized material texture(s) retain untinted image bytes with target colour metadata",
                    tallies.colorized_shift, tallies.colorized_tint
                ))
                .with_count(u64_from_index(colorized_total)),
        );
    }
    if tallies.ignored_color_alpha > 0 {
        losses.push(
            SkpLossCode::MaterialAlphaIgnored
                .note(format!(
                    "{} material(s) carry a colour alpha byte below 255 with opacity disabled; treated as opaque",
                    tallies.ignored_color_alpha
                ))
                .with_count(u64_from_index(tallies.ignored_color_alpha)),
        );
    }
    if tallies.textures_over_budget > 0 {
        losses.push(
            SkpLossCode::TextureOverBudget
                .note(format!(
                    "{} material texture image(s) exceed remaining retained-byte budget and were omitted",
                    tallies.textures_over_budget
                ))
                .with_count(u64_from_index(tallies.textures_over_budget)),
        );
    }
    if tallies.textures_missing > 0 {
        losses.push(
            SkpLossCode::TextureMissing
                .note(format!(
                    "{} material texture reference(s) had no embedded image bytes",
                    tallies.textures_missing
                ))
                .with_count(u64_from_index(tallies.textures_missing)),
        );
    }
    if tallies.textures_bad_scale > 0 {
        losses.push(
            SkpLossCode::TextureBadScale
                .note(format!(
                    "{} material texture(s) stated a zero, negative, or non-finite tile size",
                    tallies.textures_bad_scale
                ))
                .with_count(u64_from_index(tallies.textures_bad_scale)),
        );
    }
    if tallies.textures_inverted_roughness > 0 {
        losses.push(
            SkpLossCode::PbrRoughnessInverted
                .note(format!(
                    "{} material(s) invert the roughness texture channel; flag retained natively",
                    tallies.textures_inverted_roughness
                ))
                .with_count(u64_from_index(tallies.textures_inverted_roughness)),
        );
    }
    if tallies.pbr_nondefault_disabled > 0 {
        losses.push(
            SkpLossCode::PbrDisabledValues
                .note(format!(
                    "{} material(s) carry non-default PBR scalar factors or textures with PBR disabled",
                    tallies.pbr_nondefault_disabled
                ))
                .with_count(u64_from_index(tallies.pbr_nondefault_disabled)),
        );
    }
    if tallies.back_face_materials > 0 {
        losses.push(
            SkpLossCode::BackFaceMaterial
                .note(format!(
                    "{} back-face material assignment(s) retained natively without neutral back-face slot",
                    tallies.back_face_materials
                ))
                .with_count(u64_from_index(tallies.back_face_materials)),
        );
    }
    let uv_total = add_counts(tallies.uv_front_positioned, tallies.uv_back_positioned)?;
    if uv_total > 0 {
        losses.push(
            SkpLossCode::FaceUvMapping
                .note(format!(
                    "{} front and {} back face texture placement(s) ({} perspective four-pin) retained natively; exact faces lack a CADIR UV slot",
                    tallies.uv_front_positioned,
                    tallies.uv_back_positioned,
                    tallies.uv_perspective_4pin
                ))
                .with_count(u64_from_index(uv_total)),
        );
    }
    if tallies.uv_skipped_singular > 0 {
        losses.push(
            SkpLossCode::FaceUvSingular
                .note(format!(
                    "{} face texture placement matrix(es) are singular or non-finite",
                    tallies.uv_skipped_singular
                ))
                .with_count(u64_from_index(tallies.uv_skipped_singular)),
        );
    }
    if tallies.tag_colors > 0 {
        losses.push(
            SkpLossCode::TagColorNative
                .note(format!(
                    "{} tag colour assignment(s) retained natively; PresentationLayer has no colour field",
                    tallies.tag_colors
                ))
                .with_count(u64_from_index(tallies.tag_colors)),
        );
    }
    if tallies.tag_line_styles > 0 {
        losses.push(
            SkpLossCode::TagLineStyleNative
                .note(format!(
                    "{} tag line-style assignment(s) retained natively; PresentationLayer has no line-style field",
                    tallies.tag_line_styles
                ))
                .with_count(u64_from_index(tallies.tag_line_styles)),
        );
    }
    if tallies.color_by_tag_active {
        losses.push(SkpLossCode::ColorByTagActive.note(
            "active style enables colour-by-tag display; face material bindings remain intact",
        ));
    }
    if tallies.style_face_colors > 0 {
        losses.push(
            SkpLossCode::StyleFaceColors
                .note(format!(
                    "{} style(s) define default front/back face colours retained natively",
                    tallies.style_face_colors
                ))
                .with_count(u64_from_index(tallies.style_face_colors)),
        );
    }
    if tallies.style_edge_settings > 0 {
        losses.push(
            SkpLossCode::StyleEdgeSettings
                .note(format!(
                    "{} style(s) define edge display settings retained natively",
                    tallies.style_edge_settings
                ))
                .with_count(u64_from_index(tallies.style_edge_settings)),
        );
    }
    if tallies.style_backdrop > 0 {
        losses.push(
            SkpLossCode::StyleBackdrop
                .note(format!(
                    "{} style(s) define background, sky, horizon, or ground settings retained natively",
                    tallies.style_backdrop
                ))
                .with_count(u64_from_index(tallies.style_backdrop)),
        );
    }
    if tallies.style_watermarks > 0 {
        losses.push(
            SkpLossCode::StyleWatermarks
                .note(format!(
                    "{} style(s) define watermark display settings retained natively",
                    tallies.style_watermarks
                ))
                .with_count(u64_from_index(tallies.style_watermarks)),
        );
    }
    if tallies.style_render_settings > 0 {
        losses.push(
            SkpLossCode::StyleRenderSettings
                .note(format!(
                    "{} style(s) define render mode, transparency, or colour-by-tag settings retained natively",
                    tallies.style_render_settings
                ))
                .with_count(u64_from_index(tallies.style_render_settings)),
        );
    }
    if tallies.component_thumbnails > 0 {
        losses.push(
            SkpLossCode::ComponentThumbnailsSkipped
                .note(format!(
                    "{} component definition thumbnail reference(s) omitted; ProductDefinition has no thumbnail field",
                    tallies.component_thumbnails
                ))
                .with_count(u64_from_index(tallies.component_thumbnails)),
        );
    }
    if tallies.bindings_unresolved > 0 {
        losses.push(
            SkpLossCode::AppearanceBindingUnresolved
                .note(format!(
                    "{} face, edge, or occurrence material assignment(s) had no emitted target or appearance",
                    tallies.bindings_unresolved
                ))
                .with_count(u64_from_index(tallies.bindings_unresolved)),
        );
    }
    if tallies.damaged_records > 0 {
        losses.push(
            SkpLossCode::LooksRecordDamaged
                .note(format!(
                    "{} appearance or style record(s) were skipped because they were malformed",
                    tallies.damaged_records
                ))
                .with_count(u64_from_index(tallies.damaged_records)),
        );
    }
    if tallies.native_over_budget > 0 {
        losses.push(
            SkpLossCode::LooksRecordOverBudget
                .note(format!(
                    "{} native appearance, UV, tag, or style record(s) exceed remaining retained-byte budget and were omitted",
                    tallies.native_over_budget
                ))
                .with_count(u64_from_index(tallies.native_over_budget)),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests;
