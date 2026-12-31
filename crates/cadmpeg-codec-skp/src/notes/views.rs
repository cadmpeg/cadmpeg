// SPDX-License-Identifier: Apache-2.0
//! Model camera and scene (page) conversion into CADIR `DrawingDefinition::View`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashSet;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::drawings::{Drawing, DrawingDefinition, View};
use cadmpeg_ir::ids::DrawingId;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::NonzeroVector;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::CadIr;

use crate::ids;
use crate::loss::SkpLossCode;
use crate::model::{Camera, EntityRef, SkpModel, MM_PER_INCH};

use super::{
    charge_retained_options, normalize_lf, point_mm, set_bool, set_int, set_ints, set_real,
    set_reals, set_text, set_texts, vector3_from, MIN_DIR_NORM, MIN_ORTH_NORM,
};

const UP_UNIT_TOL: f64 = 1.0e-3;
const DRAWING_BASE_BYTES: u64 = 128;

const SCENE_FLAG_CAMERA: u32 = 0x0001;
const SCENE_FLAG_RENDERING: u32 = 0x0002;
const SCENE_FLAG_SHADOWS: u32 = 0x0004;
const SCENE_FLAG_AXES: u32 = 0x0008;
const SCENE_FLAG_HIDDEN_LIST: u32 = 0x0010;
const SCENE_FLAG_HIDDEN_LAYERS: u32 = 0x0020;
const SCENE_FLAG_SECTION_PLANES: u32 = 0x0040;
const SCENE_FLAG_HIDDEN_GEOMETRY: u32 = 0x0080;
const SCENE_FLAG_HIDDEN_OBJECTS: u32 = 0x0100;
const SCENE_KNOWN_FLAGS_MASK: u32 = 0x01FF;

fn build_view_from_camera(
    cam: &Camera,
    context: &str,
    settings: &mut NativeOptions,
    losses: &mut Vec<LossNote>,
) -> (View, bool) {
    let mut view = View::default();
    let mut has_native_lens = false;
    if let Some(fov) = cam.fov_deg {
        set_real(settings, "fov_deg", fov);
        has_native_lens = true;
    }
    if let Some(fih) = cam.fov_is_height {
        set_bool(settings, "fov_is_height", fih);
        has_native_lens = true;
    }
    if let Some(height) = cam.height {
        set_real(settings, "ortho_height_mm", height * MM_PER_INCH);
        has_native_lens = true;
    }
    if let Some(aspect) = cam.aspect_ratio {
        set_real(settings, "aspect_ratio", aspect);
        has_native_lens = true;
    }
    if let Some(near) = cam.clip_near {
        set_real(settings, "clip_near_mm", near * MM_PER_INCH);
        has_native_lens = true;
    }
    if let Some(far) = cam.clip_far {
        set_real(settings, "clip_far_mm", far * MM_PER_INCH);
        has_native_lens = true;
    }
    set_bool(settings, "perspective", cam.perspective);
    if cam.is_2d {
        set_bool(settings, "is_2d", true);
        has_native_lens = true;
    }
    if let Some(scale) = cam.scale_2d {
        set_real(settings, "scale_2d", scale);
        has_native_lens = true;
    }
    if let Some(center) = cam.center_2d {
        set_reals(settings, "center_2d", &center);
        has_native_lens = true;
    }
    if let Some(iw) = cam.image_width {
        if iw != 0.0 {
            set_real(settings, "image_width_mm", iw * MM_PER_INCH);
            has_native_lens = true;
        }
    }
    if let Some(desc) = &cam.description {
        if !desc.is_empty() {
            set_text(settings, "camera_description", desc);
            has_native_lens = true;
        }
    }

    let (Some(eye), Some(target), Some(up)) = (
        vector3_from(cam.eye),
        vector3_from(cam.target),
        vector3_from(cam.up),
    ) else {
        losses
            .push(SkpLossCode::CameraInvalid.note(format!("{context}: non-finite camera vectors")));
        return (view, has_native_lens);
    };
    let diff = Vector3::new(eye.x - target.x, eye.y - target.y, eye.z - target.z);
    let dist_in = diff.norm();
    let up_norm = up.norm();
    if dist_in <= MIN_DIR_NORM || up_norm <= MIN_DIR_NORM {
        losses
            .push(SkpLossCode::CameraInvalid.note(format!("{context}: degenerate camera vectors")));
        return (view, has_native_lens);
    }
    if !up_norm.is_finite() || (up_norm - 1.0).abs() > UP_UNIT_TOL {
        losses.push(SkpLossCode::CameraInvalid.note(format!(
            "{context}: camera up vector length {up_norm:.6} deviates from unit length"
        )));
        return (view, has_native_lens);
    }
    let Some(dir_unit) = diff.unit() else {
        losses.push(SkpLossCode::CameraInvalid.note(format!("{context}: zero view direction")));
        return (view, has_native_lens);
    };
    let Some(up_unit) = up.unit() else {
        losses.push(SkpLossCode::CameraInvalid.note(format!("{context}: zero up vector")));
        return (view, has_native_lens);
    };
    let right = up_unit.cross(dir_unit);
    if right.norm() <= MIN_ORTH_NORM {
        losses.push(SkpLossCode::CameraInvalid.note(format!(
            "{context}: camera up vector is parallel to viewing direction"
        )));
        return (view, has_native_lens);
    }
    let Some(origin) = point_mm(cam.target) else {
        losses.push(SkpLossCode::CameraInvalid.note(format!("{context}: camera target overflow")));
        return (view, has_native_lens);
    };
    let Some(direction) = NonzeroVector::new([dir_unit.x, dir_unit.y, dir_unit.z]) else {
        losses.push(SkpLossCode::CameraInvalid.note(format!("{context}: zero view direction")));
        return (view, has_native_lens);
    };
    let Some(x_direction) = NonzeroVector::new([right.x, right.y, right.z]) else {
        losses.push(SkpLossCode::CameraInvalid.note(format!("{context}: zero right direction")));
        return (view, has_native_lens);
    };
    view.origin = Some(origin);
    view.direction = Some(direction);
    view.x_direction = Some(x_direction);
    if cam.perspective {
        view.perspective = PositiveLength::new(dist_in * MM_PER_INCH);
    }
    (view, has_native_lens)
}

#[derive(Default)]
pub(super) struct ViewNativeSummary {
    pub(super) camera_lens: u64,
    pub(super) scene_native: u64,
    pub(super) scene_omitted_payload: u64,
}

impl ViewNativeSummary {
    pub(super) fn emit_loss(&self, losses: &mut Vec<LossNote>) -> Result<(), CodecError> {
        let total = self
            .camera_lens
            .checked_add(self.scene_native)
            .ok_or_else(|| CodecError::Malformed("skp view summary overflow".to_owned()))?;
        if total == 0 {
            return Ok(());
        }
        let payload_note = if self.scene_omitted_payload > 0 {
            format!(
                "; {} scene(s) omit rendering options, shadow, or axes payloads (presence flags stored)",
                self.scene_omitted_payload
            )
        } else {
            String::new()
        };
        losses.push(
            SkpLossCode::ScenePropertiesNative
                .note(format!(
                    "{} model camera(s) and {} scene(s) store native projection, visibility, style, timing, or flag properties in source_settings{payload_note}",
                    self.camera_lens, self.scene_native
                ))
                .with_count(total),
        );
        Ok(())
    }
}

pub(super) fn emit_model_camera(
    ctx: &DecodeContext<'_>,
    model: &SkpModel,
    ir: &mut CadIr,
    seen: &mut HashSet<DrawingId>,
    summary: &mut ViewNativeSummary,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some(cam) = &model.camera else {
        return Ok(());
    };
    let id = ids::model_camera_drawing_id();
    if !seen.insert(id.clone()) {
        losses.push(
            SkpLossCode::RecordMalformed.note("duplicate model camera drawing identity skipped"),
        );
        return Ok(());
    }
    let mut settings = NativeOptions::new();
    set_text(&mut settings, "kind", "model_camera");
    let (view, has_native_lens) =
        build_view_from_camera(cam, "model camera", &mut settings, losses);
    charge_retained_options(
        ctx,
        DRAWING_BASE_BYTES,
        u64_from_index(id.as_str().len()),
        &settings,
        "skp model camera view",
    )?;
    ctx.charge_entities(1, "skp model camera view")?;
    let mut drawing = Drawing::new(id, DrawingDefinition::View(Box::new(view)));
    drawing.source_settings = settings;
    ir.model.drawings.push(drawing);
    if has_native_lens {
        summary.camera_lens = summary
            .camera_lens
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("skp view summary overflow".to_owned()))?;
    }
    Ok(())
}

pub(super) fn emit_scenes(
    ctx: &DecodeContext<'_>,
    model: &SkpModel,
    ir: &mut CadIr,
    seen: &mut HashSet<DrawingId>,
    summary: &mut ViewNativeSummary,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    for (raw_idx, scene) in model.scenes.iter().enumerate() {
        let id = ids::drawing_id(scene.entity_id);
        if !seen.insert(id.clone()) {
            losses.push(SkpLossCode::RecordMalformed.note(format!(
                "duplicate scene entity id {} skipped",
                scene.entity_id
            )));
            continue;
        }
        let mut settings = NativeOptions::new();
        set_text(&mut settings, "kind", "scene");
        if model
            .active_scene
            .is_some_and(|active| active.index() == raw_idx)
        {
            set_bool(&mut settings, "is_active", true);
        }
        if !scene.description.is_empty() {
            set_text(
                &mut settings,
                "description",
                &normalize_lf(&scene.description),
            );
        }
        set_int(&mut settings, "capture_flags", i64::from(scene.flags));
        for (mask, key) in [
            (SCENE_FLAG_CAMERA, "use_camera"),
            (SCENE_FLAG_RENDERING, "use_rendering_options"),
            (SCENE_FLAG_SHADOWS, "use_shadow_info"),
            (SCENE_FLAG_AXES, "use_axes"),
            (SCENE_FLAG_HIDDEN_LIST, "use_hidden_list"),
            (SCENE_FLAG_HIDDEN_LAYERS, "use_hidden_layers"),
            (SCENE_FLAG_SECTION_PLANES, "use_section_planes"),
            (SCENE_FLAG_HIDDEN_GEOMETRY, "use_hidden_geometry"),
            (SCENE_FLAG_HIDDEN_OBJECTS, "use_hidden_objects"),
        ] {
            set_bool(&mut settings, key, (scene.flags & mask) != 0);
        }
        if !scene.hidden_layer_ids.is_empty() {
            set_ints(&mut settings, "hidden_layer_ids", &scene.hidden_layer_ids);
            let names: Vec<String> = scene
                .hidden_layer_ids
                .iter()
                .filter_map(|&eid| match model.entity(eid) {
                    Some(EntityRef::Layer(idx)) => {
                        model.layers.get(idx.index()).map(|l| l.name.clone())
                    }
                    _ => None,
                })
                .collect();
            if !names.is_empty() {
                set_texts(&mut settings, "hidden_layer_names", &names);
            }
        }
        if !scene.hidden_entity_ids.is_empty() {
            set_ints(&mut settings, "hidden_entity_ids", &scene.hidden_entity_ids);
        }
        if let Some(active_sec) = scene.active_section_id {
            if let Ok(val) = i64::try_from(active_sec) {
                set_int(&mut settings, "active_section_plane_id", val);
            }
        }
        if let Some(style_idx) = scene.style {
            if let Some(style) = model.styles.get(style_idx.index()) {
                if let Ok(val) = i64::try_from(style.entity_id) {
                    set_int(&mut settings, "style_id", val);
                }
                if !style.name.is_empty() {
                    set_text(&mut settings, "style_name", &style.name);
                }
            }
        }
        set_bool(
            &mut settings,
            "include_in_animation",
            scene.include_in_animation,
        );
        if let Some(tt) = scene.transition_time {
            set_real(&mut settings, "transition_time_s", tt);
        }
        if let Some(dt) = scene.delay_time {
            set_real(&mut settings, "delay_time_s", dt);
        }
        let has_omitted_payload =
            scene.rendering_options.is_some() || scene.shadows.is_some() || scene.axes.is_some();
        if scene.rendering_options.is_some() {
            set_bool(&mut settings, "has_rendering_options", true);
        }
        if scene.shadows.is_some() {
            set_bool(&mut settings, "has_shadows", true);
        }
        if scene.axes.is_some() {
            set_bool(&mut settings, "has_axes", true);
        }

        let label = format!("scene {}", scene.entity_id);
        let view = match &scene.camera {
            Some(cam) => build_view_from_camera(cam, &label, &mut settings, losses).0,
            None => View::default(),
        };
        let text_bytes = u64_from_index(id.as_str().len())
            .checked_add(u64_from_index(scene.name.len()))
            .ok_or_else(|| CodecError::Malformed("skp scene size overflow".to_owned()))?;
        charge_retained_options(
            ctx,
            DRAWING_BASE_BYTES,
            text_bytes,
            &settings,
            "skp scene view",
        )?;
        ctx.charge_entities(1, "skp scene view")?;
        let mut drawing = Drawing::new(id, DrawingDefinition::View(Box::new(view)));
        if !scene.name.is_empty() {
            drawing.name = Some(scene.name.clone());
        }
        drawing.source_settings = settings;
        ir.model.drawings.push(drawing);

        let unknown_bits = scene.flags & !SCENE_KNOWN_FLAGS_MASK;
        if unknown_bits != 0
            || !scene.hidden_layer_ids.is_empty()
            || !scene.hidden_entity_ids.is_empty()
            || scene.active_section_id.is_some()
            || scene.style.is_some()
            || scene.transition_time.is_some()
            || scene.delay_time.is_some()
            || has_omitted_payload
        {
            summary.scene_native = summary
                .scene_native
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("skp view summary overflow".to_owned()))?;
            if has_omitted_payload {
                summary.scene_omitted_payload = summary
                    .scene_omitted_payload
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("skp view summary overflow".to_owned()))?;
            }
        }
    }
    Ok(())
}
