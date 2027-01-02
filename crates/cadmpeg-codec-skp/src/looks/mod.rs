// SPDX-License-Identifier: Apache-2.0
//! Conversion of `SketchUp` materials, textures, face/occurrence appearance
//! bindings, per-face UV placements, tag colours/line styles, and viewport
//! styles from [`SkpModel`] into CADIR.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod materials;
mod styles;

use std::collections::{HashMap, HashSet};
use std::io::{self, Write};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, ResourceDimension};
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::ids::{AppearanceId, Identity, IdentityError, NativeId};
use cadmpeg_ir::native::{NativeRecord, NativeToken};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;
use serde_json::{Map, Value};

use crate::ids;
use crate::loss::SkpLossCode;
use crate::model::{DefIdx, MaterialIdx, Rgba, SkpModel};

use materials::{record_uv_mapping, MaterialEmitter, UvTarget};
use styles::{
    bind_default_front_face_color, record_line_style, record_rendering_options_style, record_style,
    record_tag_look, TagLookInput,
};

pub(super) const IDENTITY_EPS: f64 = 1e-12;

// Native arena names under the `skp` namespace.
const ARENA_MATERIAL_EXTRAS: &str = "material_extras";
const ARENA_FACE_BACK_MATERIALS: &str = "face_back_materials";
const ARENA_FACE_UV_MAPPINGS: &str = "face_uv_mappings";
const ARENA_TAG_LOOKS: &str = "tag_looks";
const ARENA_LINE_STYLES: &str = "line_styles";
const ARENA_STYLES: &str = "styles";

/// Summary counters accumulated while projecting looks into CADIR.
#[derive(Debug, Default)]
pub(super) struct LooksTallies {
    pub(super) colorized_shift: usize,
    pub(super) colorized_tint: usize,
    pub(super) ignored_color_alpha: usize,
    pub(super) textures_over_budget: usize,
    pub(super) textures_missing: usize,
    pub(super) textures_bad_scale: usize,
    pub(super) textures_inverted_roughness: usize,
    pub(super) pbr_nondefault_disabled: usize,
    pub(super) back_face_materials: usize,
    pub(super) uv_front_positioned: usize,
    pub(super) uv_back_positioned: usize,
    pub(super) uv_perspective_4pin: usize,
    pub(super) uv_singular: usize,
    pub(super) tag_colors: usize,
    pub(super) tag_line_styles: usize,
    pub(super) color_by_tag_active: bool,
    pub(super) style_face_colors: usize,
    pub(super) style_edge_settings: usize,
    pub(super) style_backdrop: usize,
    pub(super) style_watermarks: usize,
    pub(super) style_render_settings: usize,
    pub(super) component_thumbnails: usize,
    pub(super) bindings_unresolved: usize,
    pub(super) damaged_records: usize,
    pub(super) bad_base_color_factors: Vec<String>,
    pub(super) bad_pbr_scales: Vec<String>,
    pub(super) native_over_budget: usize,
    pub(super) layer_textures_skipped: usize,
}

pub(super) fn bump(count: &mut usize) -> Result<(), CodecError> {
    *count = count
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed("skp looks counter overflow".to_owned()))?;
    Ok(())
}

pub(super) fn add_counts(lhs: usize, rhs: usize) -> Result<usize, CodecError> {
    lhs.checked_add(rhs)
        .ok_or_else(|| CodecError::Malformed("skp looks counter overflow".to_owned()))
}

/// Converts materials, textures, bindings, UV placements, tag looks, line
/// styles, and viewport styles from `model` into `ir`.
///
/// Relies on the post-parse normalisation pass to ensure entity IDs across
/// `model` are unique and nonzero.
pub(crate) fn apply(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    model: &SkpModel,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut tallies = LooksTallies::default();
    let mut material_app_ids: Vec<Option<AppearanceId>> =
        ctx.alloc_filled(model.materials.len(), None, "skp looks material id map")?;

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

    let mut over_budget_seed: HashSet<&str> = HashSet::new();
    over_budget_seed
        .try_reserve(model.over_budget_textures.len())
        .map_err(|_| CodecError::Malformed("skp looks over-budget set allocation failed".into()))?;
    for member in &model.over_budget_textures {
        over_budget_seed.insert(member.as_str());
    }
    tallies.textures_over_budget = over_budget_seed.len();

    let layer_only_materials = collect_layer_only_materials(model);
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
            if layer_only_materials.contains(&raw_mat_idx) {
                if mat.texture.is_some() {
                    bump(&mut emitter.tallies.layer_textures_skipped)?;
                }
                continue;
            }
            let app_id = emitter.emit_material(mat, mat.entity_id)?;
            material_app_ids[raw_mat_idx] = app_id;
        }
        emitter.extras_out
    };

    let mut face_back_records: Vec<NativeRecord> = Vec::new();
    let mut face_uv_records: Vec<NativeRecord> = Vec::new();
    let mut tag_look_records: Vec<NativeRecord> = Vec::new();
    let mut line_style_records: Vec<NativeRecord> = Vec::new();
    let mut style_records: Vec<NativeRecord> = Vec::new();

    // Build O(1) borrowed lookup sets of emitted targets so bindings never
    // dangle when geometry or structure skips an invalid record.
    let mut emitted_faces: HashSet<&str> = HashSet::new();
    emitted_faces
        .try_reserve(ir.geometry.faces.len())
        .map_err(|_| CodecError::Malformed("skp looks face set allocation failed".into()))?;
    for f in &ir.geometry.faces {
        emitted_faces.insert(f.id.as_str());
    }
    let mut emitted_edges: HashSet<&str> = HashSet::new();
    emitted_edges
        .try_reserve(ir.geometry.edges.len())
        .map_err(|_| CodecError::Malformed("skp looks edge set allocation failed".into()))?;
    for e in &ir.geometry.edges {
        emitted_edges.insert(e.id.as_str());
    }
    let mut emitted_occurrences: HashSet<&str> = HashSet::new();
    emitted_occurrences
        .try_reserve(ir.model.occurrences.len())
        .map_err(|_| CodecError::Malformed("skp looks occurrence set allocation failed".into()))?;
    for o in &ir.model.occurrences {
        emitted_occurrences.insert(o.id.as_str());
    }
    let mut new_bindings: Vec<AppearanceBinding> = Vec::new();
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
                        let mut binding = AppearanceBinding::new(
                            ids::appearance_binding_id("face", def_key, face.entity_id, "front"),
                            AppearanceTarget::Face(fid.clone()),
                            app_id.clone(),
                        );
                        binding.source_entity_id = Some(face.entity_id.to_string());
                        charge_binding(ctx, &binding, "skp face appearance binding")?;
                        new_bindings.push(binding);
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
                        if push_native(
                            ctx,
                            &mut face_back_records,
                            ids::native_id("face-back-mat", def_key, face.entity_id),
                            fields,
                            &mut tallies,
                        )? {
                            bump(&mut tallies.back_face_materials)?;
                        }
                    }
                } else {
                    bump(&mut tallies.bindings_unresolved)?;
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
                let mut binding = AppearanceBinding::new(
                    ids::appearance_binding_id("edge", def_key, edge.entity_id, "line"),
                    AppearanceTarget::Edge(eid),
                    app_id.clone(),
                );
                binding.source_entity_id = Some(edge.entity_id.to_string());
                charge_binding(ctx, &binding, "skp edge appearance binding")?;
                new_bindings.push(binding);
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
                let mut binding = AppearanceBinding::new(
                    ids::appearance_binding_id("occ", def_key, inst.entity_id, "self"),
                    AppearanceTarget::Occurrence(oid),
                    app_id.clone(),
                );
                // SketchUp instance paint applies only to faces without their own material.
                binding.precedence = Some(AppearancePrecedence::Nearest);
                binding.source_entity_id = Some(inst.entity_id.to_string());
                charge_binding(ctx, &binding, "skp occurrence appearance binding")?;
                new_bindings.push(binding);
            } else {
                bump(&mut tallies.bindings_unresolved)?;
            }
        }
    }
    ir.model.appearance_bindings.extend(new_bindings);

    for line_style in &model.line_styles {
        record_line_style(
            ctx,
            line_style,
            line_style.entity_id,
            &mut line_style_records,
            &mut tallies,
        )?;
    }

    let bound_layer_ids: HashSet<&str> = ir
        .model
        .appearance_bindings
        .iter()
        .filter_map(|b| match &b.target.entity {
            AppearanceTarget::Record { arena, id } if arena.as_str() == "presentation_layers" => {
                Some(id.as_str())
            }
            _ => None,
        })
        .collect();
    for layer in &model.layers {
        let struct_layer_id = ids::tag_layer_id(layer.entity_id);
        let color_bound_by_structure = bound_layer_ids.contains(struct_layer_id.as_str());
        record_tag_look(
            ctx,
            model,
            &TagLookInput {
                layer,
                layer_key: layer.entity_id,
                color_bound_by_structure,
                material_app_ids: &material_app_ids,
            },
            &mut tag_look_records,
            &mut tallies,
        )?;
    }

    let mut active_front_color: Option<Rgba> = None;
    let mut selected_has_back_color = false;
    let mut selected_had_front_color = false;
    let mut non_selected_face_colors = 0usize;
    for (raw_idx, style) in model.styles.iter().enumerate() {
        let is_selected = model
            .selected_style
            .is_some_and(|sel| sel.index() == raw_idx);
        let working_xml = is_selected
            .then_some(model.working_style_xml.as_deref())
            .flatten();
        let working_props = is_selected
            .then_some(model.working_style_properties.as_ref())
            .flatten();
        let outcome = record_style(
            ctx,
            style,
            is_selected,
            working_xml,
            working_props,
            &mut style_records,
            &mut tallies,
        )?;
        if is_selected {
            if outcome.front_color.is_some() {
                active_front_color = outcome.front_color;
                selected_had_front_color = true;
            }
            selected_has_back_color = outcome.has_back_color;
        } else if outcome.recorded && (outcome.front_color.is_some() || outcome.has_back_color) {
            bump(&mut non_selected_face_colors)?;
        }
    }
    if model.styles.is_empty() {
        if let Some(ro) = &model.rendering_options {
            let outcome =
                record_rendering_options_style(ctx, ro, &mut style_records, &mut tallies)?;
            active_front_color = outcome.front_color;
            selected_had_front_color = outcome.front_color.is_some();
            selected_has_back_color = outcome.has_back_color;
        }
    } else if active_front_color.is_none() {
        active_front_color = model
            .rendering_options
            .as_ref()
            .and_then(|ro| ro.face_front_color);
        selected_had_front_color = active_front_color.is_some();
    }
    let front_bound_neutrally = match active_front_color {
        Some(c) => bind_default_front_face_color(ctx, ir, c)?,
        None => false,
    };
    tallies.style_face_colors = non_selected_face_colors;
    if selected_has_back_color || (selected_had_front_color && !front_bound_neutrally) {
        bump(&mut tallies.style_face_colors)?;
    }
    if model
        .rendering_options
        .as_ref()
        .is_some_and(|ro| ro.display_color_by_layer == Some(true))
    {
        tallies.color_by_tag_active = true;
    }

    let mut set_arena =
        |name: &'static str, records: Vec<NativeRecord>| -> Result<(), CodecError> {
            let count = records.len();
            if count > 0
                && ir
                    .native
                    .own_mut(token)
                    .set_arena_records(name, records)
                    .is_err()
            {
                tallies.damaged_records = add_counts(tallies.damaged_records, count)?;
            }
            Ok(())
        };
    set_arena(ARENA_MATERIAL_EXTRAS, material_extras)?;
    set_arena(ARENA_FACE_BACK_MATERIALS, face_back_records)?;
    set_arena(ARENA_FACE_UV_MAPPINGS, face_uv_records)?;
    set_arena(ARENA_TAG_LOOKS, tag_look_records)?;
    set_arena(ARENA_LINE_STYLES, line_style_records)?;
    set_arena(ARENA_STYLES, style_records)?;

    ir.model.assets.sort_by(|a, b| a.id.cmp(&b.id));
    ir.model.appearances.sort_by(|a, b| a.id.cmp(&b.id));
    ir.model.appearance_bindings.sort_by(|a, b| a.id.cmp(&b.id));

    emit_losses(&tallies, losses)?;
    Ok(())
}

/// Identifies internal tag-only materials referenced by tag colour slots
/// (`0x3C8F`) and never by geometry or annotations.
///
/// When VFF tag `0x32CA` (entity-owned flag) is present and `false`, the
/// material is a user material and stays emitted even if only assigned to a tag.
fn collect_layer_only_materials(model: &SkpModel) -> HashSet<usize> {
    let mut layer_mats: HashSet<usize> = HashSet::new();
    for layer in &model.layers {
        if let Some(idx) = layer.material {
            if model
                .materials
                .get(idx.index())
                .is_some_and(|m| m.entity_owned != Some(false))
            {
                layer_mats.insert(idx.index());
            }
        }
    }
    if layer_mats.is_empty() {
        return layer_mats;
    }
    for def in &model.definitions {
        for face in &def.faces {
            if let Some(idx) = face.front_material {
                layer_mats.remove(&idx.index());
            }
            if let Some(idx) = face.back_material {
                layer_mats.remove(&idx.index());
            }
        }
        for edge in &def.edges {
            if let Some(idx) = edge.material {
                layer_mats.remove(&idx.index());
            }
        }
        for inst in &def.instances {
            if let Some(idx) = inst.material {
                layer_mats.remove(&idx.index());
            }
        }
        for text in &def.texts {
            if let Some(idx) = text.material {
                layer_mats.remove(&idx.index());
            }
        }
        for dim in &def.dimensions {
            if let Some(idx) = dim.material {
                layer_mats.remove(&idx.index());
            }
        }
    }
    layer_mats
}

pub(super) fn lookup_app(
    material_app_ids: &[Option<AppearanceId>],
    idx: MaterialIdx,
) -> Option<&AppearanceId> {
    material_app_ids.get(idx.index())?.as_ref()
}

fn charge_binding(
    ctx: &DecodeContext<'_>,
    binding: &AppearanceBinding,
    op: &'static str,
) -> Result<(), CodecError> {
    let bytes = u64_from_index(binding.id.as_str().len())
        .checked_add(u64_from_index(binding.appearance.as_str().len()))
        .and_then(|n| {
            n.checked_add(
                binding
                    .source_entity_id
                    .as_deref()
                    .map_or(0, |s| u64_from_index(s.len())),
            )
        })
        .and_then(|n| n.checked_add(64))
        .ok_or_else(|| CodecError::Malformed("skp binding size overflow".to_owned()))?;
    ctx.retain_bytes(bytes, op)?;
    ctx.charge_entities(1, op)?;
    Ok(())
}

/// Counts serialized bytes written via `serde_json::to_writer` and stops
/// immediately once `max_bytes` would be exceeded, avoiding heap allocation
/// for oversized native records.
struct BoundedCounter {
    written: u64,
    max_bytes: u64,
    exceeded: bool,
}

impl Write for BoundedCounter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let next = self
            .written
            .checked_add(u64_from_index(buf.len()))
            .ok_or_else(|| {
                self.exceeded = true;
                io::Error::other("size overflow")
            })?;
        if next > self.max_bytes {
            self.exceeded = true;
            return Err(io::Error::other("retained byte limit exceeded"));
        }
        self.written = next;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(super) fn push_native(
    ctx: &DecodeContext<'_>,
    out: &mut Vec<NativeRecord>,
    id: Result<NativeId, IdentityError>,
    fields: Map<String, Value>,
    tallies: &mut LooksTallies,
) -> Result<bool, CodecError> {
    let Ok(id) = id else {
        bump(&mut tallies.damaged_records)?;
        return Ok(false);
    };
    let Ok(identity) = Identity::new(id.as_str()) else {
        bump(&mut tallies.damaged_records)?;
        return Ok(false);
    };
    let overhead = u64_from_index(identity.as_str().len())
        .checked_add(8)
        .ok_or_else(|| CodecError::Malformed("skp looks native record size overflow".to_owned()))?;
    let available = ctx.retained_bytes_available();
    let Some(json_budget) = available.checked_sub(overhead) else {
        bump(&mut tallies.native_over_budget)?;
        return Ok(false);
    };
    let mut counter = BoundedCounter {
        written: 0,
        max_bytes: json_budget,
        exceeded: false,
    };
    if serde_json::to_writer(&mut counter, &fields).is_err() {
        if counter.exceeded {
            bump(&mut tallies.native_over_budget)?;
        } else {
            bump(&mut tallies.damaged_records)?;
        }
        return Ok(false);
    }
    let approx_bytes = overhead
        .checked_add(counter.written)
        .ok_or_else(|| CodecError::Malformed("skp looks native record size overflow".to_owned()))?;
    match ctx.admit_optional(approx_bytes, 1, "skp looks native record") {
        Ok(()) => {}
        Err(limit) if limit.dimension == ResourceDimension::RetainedBytes => {
            bump(&mut tallies.native_over_budget)?;
            return Ok(false);
        }
        Err(limit) => return Err(CodecError::ResourceLimit(limit)),
    }
    let Ok(record) = NativeRecord::new(identity, fields) else {
        bump(&mut tallies.damaged_records)?;
        return Ok(false);
    };
    out.push(record);
    Ok(true)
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
    if !tallies.bad_base_color_factors.is_empty() {
        losses.push(SkpLossCode::LooksRecordDamaged.note(format!(
            "unreadable pbrMR baseColorFactor value(s): {}",
            tallies.bad_base_color_factors.join(", ")
        )));
    }
    if !tallies.bad_pbr_scales.is_empty() {
        losses.push(SkpLossCode::LooksRecordDamaged.note(format!(
            "unreadable pbrMR scale attribute(s): {}",
            tallies.bad_pbr_scales.join(", ")
        )));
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
                    "{} back-face material assignment(s) retained natively in skp.face_back_materials; neutral AppearanceBinding has no back-face slot",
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
    if tallies.uv_singular > 0 {
        losses.push(
            SkpLossCode::FaceUvSingular
                .note(format!(
                    "{} face texture placement matrix(es) are singular or non-finite and were retained natively",
                    tallies.uv_singular
                ))
                .with_count(u64_from_index(tallies.uv_singular)),
        );
    }
    if tallies.tag_colors > 0 {
        losses.push(
            SkpLossCode::TagColorNative
                .note(format!(
                    "{} tag colour assignment(s) without a presentation-layer appearance binding retained natively in skp.tag_looks",
                    tallies.tag_colors
                ))
                .with_count(u64_from_index(tallies.tag_colors)),
        );
    }
    if tallies.tag_line_styles > 0 {
        losses.push(
            SkpLossCode::TagLineStyleNative
                .note(format!(
                    "{} tag line-style assignment(s) retained natively without a neutral PresentationLayer line-style field",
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
                    "{} style(s) carry default face colour settings retained natively without a neutral slot",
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
    if tallies.layer_textures_skipped > 0 {
        losses.push(
            SkpLossCode::LayerTextureSkipped
                .note(format!(
                    "{} tag-only material texture(s) omitted with internal tag colour material",
                    tallies.layer_textures_skipped
                ))
                .with_count(u64_from_index(tallies.layer_textures_skipped)),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests;
