// SPDX-License-Identifier: Apache-2.0
//! Text annotations and linear, radial, and diameter dimensions into CADIR PMI.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::design::dimension::Dimension as IrDimension;
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::ids::{Identity, PmiId};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::pmi::{
    DimensionDisplay, MeasuredAlong, MeasuredIn, Placement, PmiAnnotation, PmiDefinition,
    PmiDimension, PmiDimensionKind, PmiQuantity, PmiTarget, PmiValue, Presentation,
    PresentationForm, TextStyle,
};
use cadmpeg_ir::presentation::PresentationItem;
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::scalar::{FiniteVector, NonzeroVector};
use cadmpeg_ir::CadIr;

use crate::ids;
use crate::loss::SkpLossCode;
use crate::model::{
    DefIdx, Definition, DimConnection, Dimension, DimensionKind, EntityRef, Font, FontIdx,
    LayerIdx, MaterialIdx, SkpModel, SkpTransform, MM_PER_INCH,
};

use super::{
    charge_retained_options, frame_from_x_hint, frame_from_z_and_x, frame_from_z_hint,
    normalize_lf, point_mm, set_bool, set_int, set_real, set_reals, set_text, unit3, vec3_finite,
    vec3_scale, vector3_from, EmitCtx, NotesLookup, MIN_DIR_NORM,
};

const POINTS_TO_MM: f64 = cadmpeg_ir::design::units::UnitSymbol::In.canonical().0 / 72.0;
const PMI_BASE_BYTES: u64 = 96;

fn resolve_font_style(model: &SkpModel, font_ref: Option<FontIdx>) -> (Option<TextStyle>, bool) {
    let Some(idx) = font_ref else {
        return (None, false);
    };
    let Some(font) = model.fonts.get(idx.index()) else {
        return (None, false);
    };
    let (height, approx) = if font.use_world_size {
        (
            font.world_size
                .and_then(|h| (h.is_finite() && h > 0.0).then_some(h * MM_PER_INCH))
                .and_then(PositiveLength::new),
            false,
        )
    } else {
        let h = font
            .point_size
            .filter(|&pt| pt > 0)
            .and_then(|pt| PositiveLength::new(f64::from(pt) * POINTS_TO_MM));
        (h, h.is_some())
    };
    let family = (!font.face_name.is_empty()).then(|| font.face_name.clone());
    if height.is_none() && family.is_none() {
        return (None, false);
    }
    (
        Some(TextStyle {
            height,
            font_family: family,
            ..TextStyle::default()
        }),
        approx,
    )
}

fn record_font_metadata(settings: &mut NativeOptions, font: &Font) {
    if let Some(pt) = font.point_size {
        set_int(settings, "font_point_size", i64::from(pt));
    }
    set_bool(settings, "font_use_world_size", font.use_world_size);
    if font.bold {
        set_bool(settings, "font_bold", true);
    }
    if font.italic {
        set_bool(settings, "font_italic", true);
    }
}

fn bind_pmi_material(
    out: &mut EmitCtx<'_, '_, '_>,
    pmi_id: &PmiId,
    def_key: u64,
    entity_id: u64,
    material_idx: Option<MaterialIdx>,
    settings: &mut NativeOptions,
) -> Result<(), CodecError> {
    let Some(mat_idx) = material_idx else {
        return Ok(());
    };
    let Some(mat) = out.model.materials.get(mat_idx.index()) else {
        out.losses
            .push(SkpLossCode::NoteMaterialUnresolved.note(format!(
                "annotation {entity_id} references missing material index {}",
                mat_idx.0
            )));
        return Ok(());
    };
    let app_id = ids::appearance_id(mat.entity_id);
    if out.state.appearances.contains(app_id.as_str()) {
        let binding_id = ids::appearance_binding_id("pmi", def_key, entity_id, "annotation");
        if out.seen_bindings.insert(binding_id.as_str().to_owned()) {
            let bytes = u64_from_index(binding_id.as_str().len())
                .checked_add(u64_from_index(app_id.as_str().len()))
                .and_then(|n| n.checked_add(64))
                .ok_or_else(|| CodecError::Malformed("skp pmi binding size overflow".to_owned()))?;
            out.ctx.retain_bytes(bytes, "skp pmi appearance binding")?;
            out.ctx.charge_entities(1, "skp pmi appearance binding")?;
            let target = AppearanceTarget::Record {
                arena: cadmpeg_core::nonblank_const!("pmi"),
                id: Identity::from(pmi_id),
            };
            out.appearance_bindings
                .push(AppearanceBinding::new(binding_id, target, app_id));
        }
    } else {
        if let Ok(val) = i64::try_from(mat.entity_id) {
            set_int(settings, "material_id", val);
        }
        if !mat.name.is_empty() {
            set_text(settings, "material_name", &mat.name);
        }
        out.losses
            .push(SkpLossCode::NoteMaterialUnresolved.note(format!(
                "annotation {entity_id} material {} has no emitted appearance",
                mat.entity_id
            )));
    }
    Ok(())
}

fn record_owner_and_layer(
    out: &mut EmitCtx<'_, '_, '_>,
    def_idx: DefIdx,
    def_key: u64,
    layer_idx: Option<LayerIdx>,
    pmi_id: &PmiId,
    settings: &mut NativeOptions,
) {
    if def_idx != DefIdx::ROOT {
        if let Ok(val) = i64::try_from(def_key) {
            set_int(settings, "owner_definition", val);
        }
    }
    if let Some(lidx) = layer_idx {
        if let Some(slot) = out.state.layer_slot(out.model, lidx) {
            out.layer_pmi
                .entry(slot)
                .or_default()
                .push(PresentationItem::Pmi {
                    annotation: pmi_id.clone(),
                });
        } else if let Some(layer) = out.model.layers.get(lidx.index()) {
            if let Ok(val) = i64::try_from(layer.entity_id) {
                set_int(settings, "layer_id", val);
            }
            if !layer.name.is_empty() {
                set_text(settings, "layer_name", &layer.name);
            }
        }
    }
}

fn resolve_target_ref(
    model: &SkpModel,
    state: &NotesLookup<'_>,
    entity_id: u64,
) -> (Option<PmiTarget>, Option<[f64; 3]>) {
    let Some(entity) = model.entity(entity_id) else {
        return (None, None);
    };
    match entity {
        EntityRef::Vertex(didx, vidx) => {
            let Some(def) = model.definition(didx) else {
                return (None, None);
            };
            let dk = ids::definition_key(didx, def);
            let Some(v) = def.vertices.get(vidx.index()) else {
                return (None, None);
            };
            let vid = ids::vertex_id(dk, v.entity_id);
            let target = state
                .vertices
                .contains(vid.as_str())
                .then_some(PmiTarget::Vertex { vertex: vid });
            (target, Some(v.pos))
        }
        EntityRef::Edge(didx, eidx) => {
            let Some(def) = model.definition(didx) else {
                return (None, None);
            };
            let dk = ids::definition_key(didx, def);
            let Some(e) = def.edges.get(eidx.index()) else {
                return (None, None);
            };
            let eid = ids::edge_id(dk, e.entity_id);
            let target = state
                .edges
                .contains(eid.as_str())
                .then_some(PmiTarget::Edge { edge: eid });
            (target, None)
        }
        EntityRef::Face(didx, fidx) => {
            let Some(def) = model.definition(didx) else {
                return (None, None);
            };
            let dk = ids::definition_key(didx, def);
            let Some(f) = def.faces.get(fidx.index()) else {
                return (None, None);
            };
            let fid = ids::face_id(dk, f.entity_id);
            let target = state
                .faces
                .contains(fid.as_str())
                .then_some(PmiTarget::Face { face: fid });
            (target, None)
        }
        _ => (None, None),
    }
}

fn apply_transform(xf: SkpTransform, pt: [f64; 3]) -> Option<[f64; 3]> {
    let rows = xf.to_affine_rows_normalized();
    let out = [
        rows[0][0] * pt[0] + rows[0][1] * pt[1] + rows[0][2] * pt[2] + rows[0][3],
        rows[1][0] * pt[0] + rows[1][1] * pt[1] + rows[1][2] * pt[2] + rows[1][3],
        rows[2][0] * pt[0] + rows[2][1] * pt[1] + rows[2][2] * pt[2] + rows[2][3],
    ];
    vec3_finite(out).then_some(out)
}

fn resolve_connection_point(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    model: &SkpModel,
    conn: &DimConnection,
) -> Option<[f64; 3]> {
    let base = conn
        .vertex_entity_id
        .or(conn.target_entity_id)
        .and_then(|eid| match model.entity(eid) {
            Some(EntityRef::Vertex(didx, vidx)) => model
                .definition(didx)?
                .vertices
                .get(vidx.index())
                .map(|v| v.pos),
            _ => None,
        })
        .unwrap_or(conn.point);
    if !vec3_finite(base) {
        return None;
    }
    if conn.instance_path.is_empty() {
        return Some(base);
    }
    let path_depth = u32::try_from(conn.instance_path.len()).ok()?;
    if u64::from(path_depth) > ctx.policy().limits.max_recursion_depth {
        return None;
    }
    let mut current = base;
    for &inst_eid in conn.instance_path.iter().rev() {
        let Some(EntityRef::Instance(owner_idx, inst_idx)) = model.entity(inst_eid) else {
            return None;
        };
        let inst = model
            .definition(owner_idx)?
            .instances
            .get(inst_idx.index())?;
        current = apply_transform(inst.transform, current)?;
    }
    Some(current)
}

pub(super) fn emit_texts(
    out: &mut EmitCtx<'_, '_, '_>,
    def_idx: DefIdx,
    def: &Definition,
    def_key: u64,
) -> Result<(), CodecError> {
    for text in &def.texts {
        let pmi_id = ids::pmi_id("text", def_key, text.entity_id);
        if !out.seen_pmi.insert(pmi_id.as_str().to_owned()) {
            out.losses.push(SkpLossCode::RecordMalformed.note(format!(
                "duplicate text entity id {} skipped",
                text.entity_id
            )));
            continue;
        }
        let mut settings = NativeOptions::new();
        let mut targets = Vec::new();
        let mut resolved_anchor = text.anchor;

        if let Some(attached_eid) = text.attached_entity_id {
            let (maybe_target, maybe_pos) = resolve_target_ref(out.model, out.state, attached_eid);
            if let Some(pos) = maybe_pos {
                resolved_anchor = pos;
            }
            if let Some(target) = maybe_target {
                targets.push(InstanceTarget::new(target));
            } else {
                if let Ok(val) = i64::try_from(attached_eid) {
                    set_int(&mut settings, "attached_entity_id", val);
                }
                out.losses
                    .push(SkpLossCode::NoteTargetUnresolved.note(format!(
                        "text {} attachment target {attached_eid} has no matching neutral entity",
                        text.entity_id
                    )));
            }
        }

        if let Some(lt) = text.leader_type {
            set_int(&mut settings, "leader_type", i64::from(lt));
        }
        set_bool(&mut settings, "display_leader", text.has_leader);
        if let Some(at) = text.arrow_type {
            set_int(&mut settings, "arrow_type", i64::from(at));
        }

        let (form, placement) = if let Some(scr) = text.screen_position.filter(|scr| {
            let is_screen_kind =
                text.leader_type == Some(0) || (text.leader_type.is_none() && *scr != [0.0, 0.0]);
            is_screen_kind && text.attached_entity_id.is_none() && text.vector == [0.0, 0.0, 0.0]
        }) {
            if scr[0].is_finite() && scr[1].is_finite() {
                set_reals(&mut settings, "screen_position", &scr);
            }
            out.losses
                .push(SkpLossCode::NoteScreenPlacement.note(format!(
                    "text {} uses normalized screen-space placement without a model frame",
                    text.entity_id
                )));
            (PresentationForm::Note, None)
        } else if let Some(p0_mm) = point_mm(resolved_anchor) {
            let v_mm = vec3_scale(text.vector, MM_PER_INCH);
            let v_len = vector3_from(v_mm).map_or(0.0, |v| v.norm());
            if text.has_leader && text.leader_type == Some(1) && v_len > MIN_DIR_NORM {
                let z_raw = text
                    .up
                    .and_then(vector3_from)
                    .or_else(|| {
                        out.model.camera.as_ref().and_then(|c| {
                            let eye = vector3_from(c.eye)?;
                            let target = vector3_from(c.target)?;
                            Some(Vector3::new(
                                eye.x - target.x,
                                eye.y - target.y,
                                eye.z - target.z,
                            ))
                        })
                    })
                    .unwrap_or_else(|| Vector3::new(0.0, 0.0, 1.0));
                if let (Some(frame), Some(start), Some(tip)) = (
                    frame_from_z_hint(p0_mm, z_raw),
                    FiniteVector::new([0.0, 0.0]),
                    FiniteVector::new([v_mm[0], v_mm[1]]),
                ) {
                    out.losses.push(SkpLossCode::NoteLeaderViewFrame.note(format!(
                        "text {} view-based leader offset projected onto saved view direction frame",
                        text.entity_id
                    )));
                    (
                        PresentationForm::Leader {
                            path: vec![start, tip],
                        },
                        Some(Placement::plane(frame.to_transform())),
                    )
                } else {
                    (PresentationForm::Note, Some(Placement::Point(p0_mm)))
                }
            } else if text.has_leader && v_len > MIN_DIR_NORM {
                if let (Some(v_vec), Some(start), Some(end)) = (
                    vector3_from(v_mm),
                    FiniteVector::new([0.0, 0.0]),
                    FiniteVector::new([v_len, 0.0]),
                ) {
                    if let Some(frame) = frame_from_x_hint(p0_mm, v_vec) {
                        (
                            PresentationForm::Leader {
                                path: vec![start, end],
                            },
                            Some(Placement::plane(frame.to_transform())),
                        )
                    } else {
                        (PresentationForm::Note, Some(Placement::Point(p0_mm)))
                    }
                } else {
                    (PresentationForm::Note, Some(Placement::Point(p0_mm)))
                }
            } else {
                (PresentationForm::Note, Some(Placement::Point(p0_mm)))
            }
        } else {
            out.losses
                .push(SkpLossCode::NoteTargetUnresolved.note(format!(
                    "text {} anchor coordinates are non-finite",
                    text.entity_id
                )));
            (PresentationForm::Note, None)
        };

        let (text_style, font_approx) = resolve_font_style(out.model, text.font);
        if font_approx {
            out.losses
                .push(SkpLossCode::NoteFontSizeApproximated.note(format!(
                    "text {} font point size converted to model millimeters at 1/72 inch per point",
                    text.entity_id
                )));
        }
        if let Some(font) = text.font.and_then(|idx| out.model.fonts.get(idx.index())) {
            record_font_metadata(&mut settings, font);
        }

        let chars = normalize_lf(&text.body);
        bind_pmi_material(
            out,
            &pmi_id,
            def_key,
            text.entity_id,
            text.material,
            &mut settings,
        )?;
        record_owner_and_layer(out, def_idx, def_key, text.layer, &pmi_id, &mut settings);
        let text_bytes = u64_from_index(pmi_id.as_str().len())
            .checked_add(u64_from_index(chars.len()))
            .ok_or_else(|| CodecError::Malformed("skp text size overflow".to_owned()))?;
        charge_retained_options(
            out.ctx,
            PMI_BASE_BYTES,
            text_bytes,
            &settings,
            "skp text annotation",
        )?;
        out.ctx.charge_entities(1, "skp text annotation")?;

        let mut presentation =
            Presentation::new((!chars.is_empty()).then_some(chars), placement, Vec::new());
        presentation.form = Some(form);
        presentation.text_style = text_style;

        let mut annotation =
            PmiAnnotation::new(pmi_id, targets, PmiDefinition::Presentation(presentation));
        annotation.visible = Some(!text.flags.is_hidden());
        annotation.source_settings = settings;
        out.pmi.push(annotation);
    }
    Ok(())
}

pub(super) fn emit_dimensions(
    out: &mut EmitCtx<'_, '_, '_>,
    def_idx: DefIdx,
    def: &Definition,
    def_key: u64,
) -> Result<(), CodecError> {
    for dim in &def.dimensions {
        match dim.kind {
            DimensionKind::Linear => emit_linear_dimension(out, def_idx, def_key, dim)?,
            DimensionKind::Radial | DimensionKind::Diameter => {
                emit_radial_dimension(out, def_idx, def_key, dim)?;
            }
            #[cfg(test)]
            DimensionKind::Unknown(raw) => {
                out.losses
                    .push(SkpLossCode::DimensionUnsupported.note(format!(
                        "dimension {} has unsupported kind discriminant {raw}",
                        dim.entity_id
                    )));
            }
        }
    }
    Ok(())
}

fn reserve_dimension_ids(
    out: &mut EmitCtx<'_, '_, '_>,
    def_key: u64,
    entity_id: u64,
) -> Option<(PmiId, PmiId)> {
    let sem_id = ids::pmi_id("dim-sem", def_key, entity_id);
    let pres_id = ids::pmi_id("dim-pres", def_key, entity_id);
    if out.seen_pmi.contains(sem_id.as_str()) || out.seen_pmi.contains(pres_id.as_str()) {
        out.losses.push(
            SkpLossCode::RecordMalformed
                .note(format!("duplicate dimension entity id {entity_id} skipped")),
        );
        return None;
    }
    out.seen_pmi.insert(sem_id.as_str().to_owned());
    out.seen_pmi.insert(pres_id.as_str().to_owned());
    Some((sem_id, pres_id))
}

fn apply_dimension_common(
    out: &mut EmitCtx<'_, '_, '_>,
    dim: &Dimension,
    label: &str,
    settings: &mut NativeOptions,
) -> (Option<String>, Option<TextStyle>) {
    if let Some(angle) = dim.radial_angle.filter(|a| a.is_finite()) {
        set_real(settings, "leader_angle_rad", angle);
    }
    if let Some(at) = dim.arrow_type {
        set_int(settings, "arrow_type", i64::from(at));
    }
    if let Some(offset) = dim.offset.filter(|o| o.is_finite()) {
        set_real(settings, "offset_mm", offset * MM_PER_INCH);
    }
    let override_text = dim
        .text
        .as_deref()
        .map(normalize_lf)
        .filter(|s| !s.is_empty());
    if override_text.is_some() {
        out.losses
            .push(SkpLossCode::DimensionTextOverride.note(format!(
                "{label} dimension {} carries custom text overriding the measured value",
                dim.entity_id
            )));
    }
    let (text_style, font_approx) = resolve_font_style(out.model, dim.font);
    if font_approx {
        out.losses
            .push(SkpLossCode::NoteFontSizeApproximated.note(format!(
            "dimension {} font point size converted to model millimeters at 1/72 inch per point",
            dim.entity_id
        )));
    }
    if let Some(font) = dim.font.and_then(|idx| out.model.fonts.get(idx.index())) {
        record_font_metadata(settings, font);
    }
    (override_text, text_style)
}

struct DimensionPair {
    def_idx: DefIdx,
    def_key: u64,
    entity_id: u64,
    hidden: bool,
    material: Option<MaterialIdx>,
    layer: Option<LayerIdx>,
    sem_id: PmiId,
    pres_id: PmiId,
    targets: Vec<InstanceTarget<PmiTarget>>,
    semantic: PmiDimension,
    presentation: Presentation,
    settings: NativeOptions,
}

fn finish_dimension_pair(
    out: &mut EmitCtx<'_, '_, '_>,
    pair: DimensionPair,
) -> Result<(), CodecError> {
    let DimensionPair {
        def_idx,
        def_key,
        entity_id,
        hidden,
        material,
        layer,
        sem_id,
        pres_id,
        targets,
        semantic,
        presentation,
        mut settings,
    } = pair;
    bind_pmi_material(out, &pres_id, def_key, entity_id, material, &mut settings)?;
    record_owner_and_layer(out, def_idx, def_key, layer, &pres_id, &mut settings);
    let text_bytes = u64_from_index(sem_id.as_str().len())
        .checked_add(u64_from_index(pres_id.as_str().len()))
        .and_then(|n| {
            n.checked_add(
                presentation
                    .text
                    .as_deref()
                    .map_or(0, |s| u64_from_index(s.len())),
            )
        })
        .ok_or_else(|| CodecError::Malformed("skp dimension size overflow".to_owned()))?;
    charge_retained_options(
        out.ctx,
        PMI_BASE_BYTES * 2,
        text_bytes,
        &settings,
        "skp dimension annotation",
    )?;
    out.ctx.charge_entities(2, "skp dimension annotation")?;

    let mut sem_ann = PmiAnnotation::new(sem_id, targets, PmiDefinition::Dimension(semantic));
    sem_ann.visible = Some(!hidden);
    out.pmi.push(sem_ann);

    let mut pres_ann = PmiAnnotation::new(
        pres_id,
        Vec::new(),
        PmiDefinition::Presentation(presentation),
    );
    pres_ann.visible = Some(!hidden);
    pres_ann.source_settings = settings;
    out.pmi.push(pres_ann);
    Ok(())
}

fn emit_linear_dimension(
    out: &mut EmitCtx<'_, '_, '_>,
    def_idx: DefIdx,
    def_key: u64,
    dim: &Dimension,
) -> Result<(), CodecError> {
    let Some((sem_id, pres_id)) = reserve_dimension_ids(out, def_key, dim.entity_id) else {
        return Ok(());
    };

    let mut targets = Vec::new();
    for conn in [Some(&dim.start), dim.end.as_ref()].into_iter().flatten() {
        if conn.instance_path.is_empty() {
            if let Some(eid) = conn.vertex_entity_id.or(conn.target_entity_id) {
                if let (Some(target), _) = resolve_target_ref(out.model, out.state, eid) {
                    targets.push(InstanceTarget::new(target));
                }
            }
        }
    }

    let p1 = resolve_connection_point(out.ctx, out.model, &dim.start);
    let p2 = dim
        .end
        .as_ref()
        .and_then(|end| resolve_connection_point(out.ctx, out.model, end));
    let x_unit = dim.x_axis.and_then(unit3);
    let n_unit = dim.normal.and_then(unit3);
    let measure_dir = match (dim.align_mode, n_unit, x_unit) {
        (Some(2), Some(n), Some(x)) => n.cross(x).unit().or(x_unit),
        _ => x_unit,
    };

    let mut semantic = PmiDimension::new(PmiDimensionKind::Linear);
    semantic.measured = Some(MeasuredIn::Model);
    if let Some(axis) = measure_dir {
        semantic.along = NonzeroVector::new([axis.x, axis.y, axis.z]).map(MeasuredAlong::Direction);
    }

    let mut settings = NativeOptions::new();
    if let Some(mode) = dim.align_mode {
        set_int(&mut settings, "align_mode", i64::from(mode));
    }

    let mut anchors = Vec::new();
    let mut line_at = None;
    let mut placement = None;

    if let (Some(p1_in), Some(p2_in)) = (p1, p2) {
        let delta_mm = [
            (p2_in[0] - p1_in[0]) * MM_PER_INCH,
            (p2_in[1] - p1_in[1]) * MM_PER_INCH,
            (p2_in[2] - p1_in[2]) * MM_PER_INCH,
        ];
        if let Some(delta_vec) = vector3_from(delta_mm) {
            let measured_mm = match measure_dir {
                Some(axis) => delta_vec.dot(axis).abs(),
                None => delta_vec.norm(),
            };
            semantic.nominal =
                PmiValue::new(measured_mm, PmiQuantity::Length).map(IrDimension::Literal);
            if let (Some(origin), Some(z), Some(x)) = (point_mm(p1_in), n_unit, x_unit) {
                if let Some(frame) = frame_from_z_and_x(origin, z, x) {
                    let fx = Vector3::from(frame.x_axis);
                    let fy = Vector3::from(frame.y_axis);
                    let fz = Vector3::from(frame.z_axis);
                    if let (Some(a0), Some(a1)) = (
                        FiniteVector::new([0.0, 0.0]),
                        FiniteVector::new([delta_vec.dot(fx), delta_vec.dot(fy)]),
                    ) {
                        anchors.push(a0);
                        anchors.push(a1);
                    }
                    if let Some(offset_in) = dim.offset {
                        let offset_mm = offset_in * MM_PER_INCH;
                        if !offset_mm.is_finite() {
                            out.losses
                                .push(SkpLossCode::DimensionOffsetUnresolved.note(format!(
                                    "linear dimension {} has non-finite offset",
                                    dim.entity_id
                                )));
                        } else if offset_mm.abs() <= MIN_DIR_NORM {
                            line_at = FiniteVector::new([0.0, 0.0]);
                        } else {
                            match dim.align_mode {
                                Some(1) => {
                                    let dir = fz.cross(fx).scale(offset_mm);
                                    line_at = FiniteVector::new([dir.dot(fx), dir.dot(fy)]);
                                }
                                Some(2) => {
                                    let dir = fx.scale(-offset_mm);
                                    line_at = FiniteVector::new([dir.dot(fx), dir.dot(fy)]);
                                }
                                _ => {
                                    out.losses.push(SkpLossCode::DimensionOffsetUnresolved.note(
                                        format!(
                                            "linear dimension {} uses unconstrained or unsupported offset mode {:?}",
                                            dim.entity_id, dim.align_mode
                                        ),
                                    ));
                                }
                            }
                        }
                    }
                    placement = Some(Placement::plane(frame.to_transform()));
                } else {
                    out.losses
                        .push(SkpLossCode::DimensionPlacementUnresolved.note(format!(
                            "linear dimension {} normal and axis do not form a valid frame",
                            dim.entity_id
                        )));
                }
            } else {
                out.losses
                    .push(SkpLossCode::DimensionPlacementUnresolved.note(format!(
                        "linear dimension {} lacks a valid plane frame",
                        dim.entity_id
                    )));
            }
        }
    } else {
        out.losses
            .push(SkpLossCode::DimensionPlacementUnresolved.note(format!(
                "linear dimension {} endpoints could not be resolved to coordinates",
                dim.entity_id
            )));
    }

    let (override_text, text_style) = apply_dimension_common(out, dim, "linear", &mut settings);
    let mut display = DimensionDisplay::new();
    display.anchors = anchors;
    display.line_at = line_at;
    let mut presentation = Presentation::new(override_text, placement, vec![sem_id.clone()]);
    presentation.form = Some(PresentationForm::Dimension(display));
    presentation.text_style = text_style;

    finish_dimension_pair(
        out,
        DimensionPair {
            def_idx,
            def_key,
            entity_id: dim.entity_id,
            hidden: dim.flags.is_hidden(),
            material: dim.material,
            layer: dim.layer,
            sem_id,
            pres_id,
            targets,
            semantic,
            presentation,
            settings,
        },
    )
}

fn emit_radial_dimension(
    out: &mut EmitCtx<'_, '_, '_>,
    def_idx: DefIdx,
    def_key: u64,
    dim: &Dimension,
) -> Result<(), CodecError> {
    let Some((sem_id, pres_id)) = reserve_dimension_ids(out, def_key, dim.entity_id) else {
        return Ok(());
    };

    let is_diameter = dim.kind == DimensionKind::Diameter;
    let label = if is_diameter { "diameter" } else { "radial" };
    let mut semantic = PmiDimension::new(if is_diameter {
        PmiDimensionKind::Diameter
    } else {
        PmiDimensionKind::Radius
    });
    semantic.measured = Some(MeasuredIn::Model);

    let mut targets = Vec::new();
    let mut radius_in = None;
    if let Some(target_eid) = dim.start.target_entity_id.or(dim.start.vertex_entity_id) {
        match out.model.entity(target_eid) {
            Some(EntityRef::Edge(e_didx, e_idx)) => {
                if let Some(e_def) = out.model.definition(e_didx) {
                    if let Some(edge) = e_def.edges.get(e_idx.index()) {
                        let dk = ids::definition_key(e_didx, e_def);
                        let mut targeted_curve = false;
                        if let Some(curve_idx) = edge.curve {
                            if let Some(curve) = e_def.curves.get(curve_idx.index()) {
                                let cid = ids::curve_id(dk, curve.entity_id);
                                if out.state.curves.contains(cid.as_str()) {
                                    targets
                                        .push(InstanceTarget::new(PmiTarget::Curve { curve: cid }));
                                    targeted_curve = true;
                                }
                                radius_in = curve.arc.map(|arc| arc.radius);
                            }
                        }
                        if !targeted_curve {
                            let eid = ids::edge_id(dk, edge.entity_id);
                            if out.state.edges.contains(eid.as_str()) {
                                targets.push(InstanceTarget::new(PmiTarget::Edge { edge: eid }));
                            }
                        }
                    }
                }
            }
            Some(EntityRef::Curve(c_didx, c_idx)) => {
                if let Some(c_def) = out.model.definition(c_didx) {
                    if let Some(curve) = c_def.curves.get(c_idx.index()) {
                        let dk = ids::definition_key(c_didx, c_def);
                        let cid = ids::curve_id(dk, curve.entity_id);
                        if out.state.curves.contains(cid.as_str()) {
                            targets.push(InstanceTarget::new(PmiTarget::Curve { curve: cid }));
                        }
                        radius_in = curve.arc.map(|arc| arc.radius);
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(r_in) = radius_in.filter(|r| r.is_finite() && *r > 0.0) {
        let value_mm = if is_diameter {
            r_in * 2.0 * MM_PER_INCH
        } else {
            r_in * MM_PER_INCH
        };
        semantic.nominal = PmiValue::new(value_mm, PmiQuantity::Length).map(IrDimension::Literal);
    }

    let mut settings = NativeOptions::new();
    let (override_text, text_style) = apply_dimension_common(out, dim, label, &mut settings);
    out.losses
        .push(SkpLossCode::DimensionPlacementUnresolved.note(format!(
            "{label} dimension {} leader placement scalars are stored in source_settings without a drawing frame",
            dim.entity_id
        )));

    let mut presentation = Presentation::new(override_text, None, vec![sem_id.clone()]);
    presentation.form = Some(PresentationForm::Note);
    presentation.text_style = text_style;

    finish_dimension_pair(
        out,
        DimensionPair {
            def_idx,
            def_key,
            entity_id: dim.entity_id,
            hidden: dim.flags.is_hidden(),
            material: dim.material,
            layer: dim.layer,
            sem_id,
            pres_id,
            targets,
            semantic,
            presentation,
            settings,
        },
    )
}

pub(super) fn attach_pmi_to_layers(
    ir: &mut CadIr,
    layer_pmi: BTreeMap<usize, Vec<PresentationItem>>,
) {
    for (slot, items) in layer_pmi {
        if let Some(layer) = ir.model.presentation_layers.get_mut(slot) {
            for item in items {
                layer.items.insert(InstanceTarget::new(item));
            }
        }
    }
}
