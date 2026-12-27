// SPDX-License-Identifier: Apache-2.0
//! Conversion of `SketchUp` annotations, guides, section planes, axes, model
//! camera, and scenes into neutral CADIR records.
//!
//! Placed image entities (`DefinitionKind::Image` / `InstanceKind::Image`) are
//! owned by `looks` (picture bytes and appearance) and `structure` (product
//! definition and scaled occurrence transform); this module avoids duplicating
//! them.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::{ArenaClass, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::design::construction::{AxisValue, Construction, FrameValue, PlaneValue};
use cadmpeg_ir::design::dimension::Dimension as IrDimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId};
use cadmpeg_ir::design::names::{CodecId, CodecName};
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::options::{state_option, NativeOption, NativeOptions};
use cadmpeg_ir::drawings::{Drawing, DrawingDefinition, DrawingId, View};
use cadmpeg_ir::ids::{AppearanceId, Identity, IdentityKey, ProductDefinitionId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::pmi::{
    DimensionDisplay, MeasuredAlong, MeasuredIn, Placement, PmiAnnotation, PmiDefinition,
    PmiDimension, PmiDimensionKind, PmiQuantity, PmiTarget, PmiValue, Presentation,
    PresentationForm, TextStyle,
};
use cadmpeg_ir::presentation::PresentationItem;
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength};
use cadmpeg_ir::units::{FinitePoint3, FiniteVector, NonzeroVector, UnitVector3};
use cadmpeg_ir::CadIr;

use crate::ids;
use crate::loss::SkpLossCode;
use crate::model::{
    Axes, Camera, DefIdx, Definition, DimConnection, Dimension, DimensionKind, EntityRef, Font,
    GuideLine, GuidePoint, LayerIdx, MaterialIdx, SectionPlane, SkpModel, SkpTransform,
};

const INCHES_TO_MM: f64 = 25.4;
const POINTS_TO_MM: f64 = 25.4 / 72.0;
const GUIDE_UNBOUNDED_THRESHOLD: f64 = 1.0e20;
const MIN_DIR_NORM: f64 = 1.0e-9;
const MIN_ORTH_NORM: f64 = 1.0e-6;
const UP_UNIT_TOL: f64 = 1.0e-3;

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

/// Transfers model camera, scenes, texts, dimensions, guides, section planes,
/// and non-identity axes from `model` into `ir`.
///
/// Must run after geometry, structure, and appearance passes so `ir` already
/// holds definitions, bodies, appearances, and presentation layers.
pub(crate) fn emit_notes(
    ctx: &DecodeContext<'_>,
    model: &SkpModel,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let retain_model = ctx.depth().scope().holds(ArenaClass::Model);
    let retain_design = ctx.depth().scope().holds(ArenaClass::Design);
    if !retain_model && !retain_design {
        return Ok(());
    }

    if retain_model {
        let state = NotesLookup::new(ir);
        let mut seen_drawings = HashSet::<DrawingId>::new();
        for existing in &ir.model.drawings {
            seen_drawings.insert(existing.id.clone());
        }
        let mut seen_pmi = HashSet::<String>::new();
        for existing in &ir.model.pmi {
            seen_pmi.insert(existing.id.as_str().to_owned());
        }
        let mut seen_bindings = HashSet::<String>::new();
        for existing in &ir.model.appearance_bindings {
            seen_bindings.insert(existing.id.as_str().to_owned());
        }

        emit_model_camera(ctx, model, ir, &mut seen_drawings, losses)?;
        emit_scenes(ctx, model, ir, &mut seen_drawings, losses)?;

        let mut layer_pmi: BTreeMap<usize, Vec<PresentationItem>> = BTreeMap::new();
        let mut out = EmitCtx {
            ctx,
            model,
            state: &state,
            ir,
            seen_pmi: &mut seen_pmi,
            seen_bindings: &mut seen_bindings,
            layer_pmi: &mut layer_pmi,
            losses,
        };
        for (def_ordinal, def) in model.definitions.iter().enumerate() {
            let Some(def_idx) = DefIdx::from_usize(def_ordinal) else {
                break;
            };
            let def_key = ids::definition_key(def_idx, def);
            emit_texts(&mut out, def_idx, def, def_key)?;
            emit_dimensions(&mut out, def_idx, def, def_key)?;
        }
        attach_pmi_to_layers(ir, layer_pmi);
        ir.model.drawings.sort_by(|a, b| a.id.cmp(&b.id));
        ir.model.pmi.sort_by(|a, b| a.id.cmp(&b.id));
        ir.model.appearance_bindings.sort_by(|a, b| a.id.cmp(&b.id));
    }

    let has_datums = model.axes.is_some()
        || model.definitions.iter().any(|d| {
            !d.guide_lines.is_empty() || !d.guide_points.is_empty() || !d.section_planes.is_empty()
        });
    if has_datums {
        if retain_design {
            emit_datums(ctx, model, ir, losses)?;
        } else {
            losses.push(
                SkpLossCode::GuideDesignExcluded.note(
                    "SketchUp guides, section planes, and axes require the design arena class",
                ),
            );
        }
    }

    Ok(())
}

struct EmitCtx<'a, 'c> {
    ctx: &'a DecodeContext<'c>,
    model: &'a SkpModel,
    state: &'a NotesLookup,
    ir: &'a mut CadIr,
    seen_pmi: &'a mut HashSet<String>,
    seen_bindings: &'a mut HashSet<String>,
    layer_pmi: &'a mut BTreeMap<usize, Vec<PresentationItem>>,
    losses: &'a mut Vec<LossNote>,
}

struct NotesLookup {
    appearances: HashSet<AppearanceId>,
    vertices: HashSet<String>,
    edges: HashSet<String>,
    faces: HashSet<String>,
    curves: HashSet<String>,
    layers_by_id: HashMap<String, usize>,
    layers_by_name: HashMap<String, usize>,
    layers_by_native: HashMap<String, usize>,
}

impl NotesLookup {
    fn new(ir: &CadIr) -> Self {
        let appearances = ir.model.appearances.iter().map(|a| a.id.clone()).collect();
        let vertices = ir
            .geometry
            .vertices
            .iter()
            .map(|v| v.id.as_str().to_owned())
            .collect();
        let edges = ir
            .geometry
            .edges
            .iter()
            .map(|e| e.id.as_str().to_owned())
            .collect();
        let faces = ir
            .geometry
            .faces
            .iter()
            .map(|f| f.id.as_str().to_owned())
            .collect();
        let curves = ir
            .geometry
            .curves
            .iter()
            .map(|c| c.id.as_str().to_owned())
            .collect();
        let mut layers_by_id = HashMap::new();
        let mut layers_by_name = HashMap::new();
        let mut layers_by_native = HashMap::new();
        for (idx, layer) in ir.model.presentation_layers.iter().enumerate() {
            layers_by_id
                .entry(layer.id.as_str().to_owned())
                .or_insert(idx);
            layers_by_name.entry(layer.name.clone()).or_insert(idx);
            if let Some(native_ref) = &layer.native_ref {
                layers_by_native
                    .entry(native_ref.as_str().to_owned())
                    .or_insert(idx);
            }
        }
        Self {
            appearances,
            vertices,
            edges,
            faces,
            curves,
            layers_by_id,
            layers_by_name,
            layers_by_native,
        }
    }

    fn layer_slot(&self, model: &SkpModel, layer_idx: LayerIdx) -> Option<usize> {
        let layer = model.layers.get(layer_idx.index())?;
        let key = if layer.entity_id != 0 {
            format!("t{}", layer.entity_id)
        } else {
            format!("ti{}", layer_idx.index())
        };
        let lid = Identity::compose(
            &cadmpeg_ir::identity_namespace!("skp", "tag", "layer"),
            IdentityKey::encode_key_text(&key),
        );
        if let Some(&slot) = self.layers_by_id.get(lid.as_str()) {
            return Some(slot);
        }
        if let Ok(nid) = ids::native_id("layer", 0, layer.entity_id) {
            if let Some(&slot) = self.layers_by_native.get(nid.as_str()) {
                return Some(slot);
            }
        }
        self.layers_by_name.get(&layer.name).copied()
    }
}

pub(crate) fn model_camera_drawing_id() -> DrawingId {
    DrawingId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "model", "drawing"),
        cadmpeg_ir::identity_key!("camera"),
    )
}

fn datum_container_id(def_key: u64) -> Option<ContainerId> {
    let key = IdentityKey::encode_key_text(&format!("notes-datums-d{def_key}"));
    let raw = Identity::compose(
        &cadmpeg_ir::identity_namespace!("skp", "note", "container"),
        key,
    );
    ContainerId::mint(raw.as_str()).ok()
}

fn datum_feature_id(kind: &str, def_key: u64, entity_id: u64) -> FeatureId {
    let key = IdentityKey::encode_key_text(&format!("{kind}-d{def_key}-e{entity_id}"));
    FeatureId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "note", "feature"),
        key,
    )
}

fn skp_key(name: &str) -> Option<CodecName> {
    let codec = CodecId::new("skp")?;
    CodecName::new(&codec, name)
}

fn set_text(settings: &mut NativeOptions, key: &str, value: &str) {
    if let Some(name) = skp_key(key) {
        // discarded-value: each setting key is written once per record
        let _ = state_option(settings, name, NativeOption::text(value));
    }
}

fn set_bool(settings: &mut NativeOptions, key: &str, value: bool) {
    if let Some(name) = skp_key(key) {
        // discarded-value: each setting key is written once per record
        let _ = state_option(
            settings,
            name,
            NativeOption::Bool(IrDimension::Literal(value)),
        );
    }
}

fn set_int(settings: &mut NativeOptions, key: &str, value: i64) {
    if let Some(name) = skp_key(key) {
        // discarded-value: each setting key is written once per record
        let _ = state_option(
            settings,
            name,
            NativeOption::Integer(IrDimension::Literal(value)),
        );
    }
}

fn set_real(settings: &mut NativeOptions, key: &str, value: f64) {
    if let (Some(name), Some(real)) = (skp_key(key), FiniteReal::new(value)) {
        // discarded-value: each setting key is written once per record
        let _ = state_option(
            settings,
            name,
            NativeOption::Real(IrDimension::Literal(real)),
        );
    }
}

fn set_reals(settings: &mut NativeOptions, key: &str, values: &[f64]) {
    let items: Vec<NativeOption> = values
        .iter()
        .copied()
        .filter_map(FiniteReal::new)
        .map(|v| NativeOption::Real(IrDimension::Literal(v)))
        .collect();
    if items.len() == values.len() {
        if let Some(name) = skp_key(key) {
            // discarded-value: each setting key is written once per record
            let _ = state_option(settings, name, NativeOption::List(items));
        }
    }
}

fn set_ints(settings: &mut NativeOptions, key: &str, values: &[u64]) {
    let items: Vec<NativeOption> = values
        .iter()
        .filter_map(|&v| i64::try_from(v).ok())
        .map(|v| NativeOption::Integer(IrDimension::Literal(v)))
        .collect();
    if items.len() == values.len() {
        if let Some(name) = skp_key(key) {
            // discarded-value: each setting key is written once per record
            let _ = state_option(settings, name, NativeOption::List(items));
        }
    }
}

fn set_texts(settings: &mut NativeOptions, key: &str, values: &[String]) {
    let items: Vec<NativeOption> = values
        .iter()
        .map(|s| NativeOption::text(s.as_str()))
        .collect();
    if let Some(name) = skp_key(key) {
        // discarded-value: each setting key is written once per record
        let _ = state_option(settings, name, NativeOption::List(items));
    }
}

fn set_point_mm(settings: &mut NativeOptions, key: &str, pt_mm: [f64; 3]) {
    if let (Some(name), Some(point)) = (
        skp_key(key),
        FinitePoint3::new(Point3::new(pt_mm[0], pt_mm[1], pt_mm[2])),
    ) {
        // discarded-value: each setting key is written once per record
        let _ = state_option(settings, name, NativeOption::Point(point));
    }
}

fn normalize_lf(input: &str) -> String {
    if !input.contains('\r') {
        return input.to_owned();
    }
    input.replace("\r\n", "\n").replace('\r', "\n")
}

fn vec3_finite(v: [f64; 3]) -> bool {
    v[0].is_finite() && v[1].is_finite() && v[2].is_finite()
}

fn vec3_scale(v: [f64; 3], s: f64) -> [f64; 3] {
    [v[0] * s, v[1] * s, v[2] * s]
}

fn point_mm(p_in: [f64; 3]) -> Option<FinitePoint3> {
    if !vec3_finite(p_in) {
        return None;
    }
    FinitePoint3::new(Point3::new(
        p_in[0] * INCHES_TO_MM,
        p_in[1] * INCHES_TO_MM,
        p_in[2] * INCHES_TO_MM,
    ))
}

fn vector3_from(v: [f64; 3]) -> Option<Vector3> {
    vec3_finite(v).then(|| Vector3::new(v[0], v[1], v[2]))
}

fn unit3(v: [f64; 3]) -> Option<Vector3> {
    let raw = vector3_from(v)?;
    (raw.norm() > MIN_DIR_NORM).then(|| raw.unit()).flatten()
}

fn frame_from_z_and_x(origin: FinitePoint3, z_raw: Vector3, x_raw: Vector3) -> Option<FrameValue> {
    if z_raw.norm() <= MIN_DIR_NORM || x_raw.norm() <= MIN_DIR_NORM {
        return None;
    }
    let z = z_raw.unit()?;
    let x_given = x_raw.unit()?;
    let across = x_given - z.scale(z.dot(x_given));
    if across.norm() <= MIN_ORTH_NORM {
        return None;
    }
    let x = across.unit()?;
    let z_unit = UnitVector3::normalized(z)?;
    let x_unit = UnitVector3::normalized(x)?;
    FrameValue::from_axes(origin, z_unit, x_unit)
}

fn frame_from_x_hint(origin: FinitePoint3, x_raw: Vector3) -> Option<FrameValue> {
    let x = (x_raw.norm() > MIN_DIR_NORM)
        .then(|| x_raw.unit())
        .flatten()?;
    let hint = if x.dot(Vector3::new(0.0, 0.0, 1.0)).abs() > 0.9 {
        Vector3::new(0.0, 1.0, 0.0)
    } else {
        Vector3::new(0.0, 0.0, 1.0)
    };
    let z = x.cross(hint).unit()?;
    let z_unit = UnitVector3::normalized(z)?;
    let x_unit = UnitVector3::normalized(x)?;
    FrameValue::from_axes(origin, z_unit, x_unit)
}

fn frame_from_z_hint(origin: FinitePoint3, z_raw: Vector3) -> Option<FrameValue> {
    let z = (z_raw.norm() > MIN_DIR_NORM)
        .then(|| z_raw.unit())
        .flatten()?;
    let hint = if z.dot(Vector3::new(0.0, 0.0, 1.0)).abs() > 0.9 {
        Vector3::new(1.0, 0.0, 0.0)
    } else {
        Vector3::new(0.0, 0.0, 1.0)
    };
    let x = hint.cross(z).unit()?;
    let z_unit = UnitVector3::normalized(z)?;
    let x_unit = UnitVector3::normalized(x)?;
    FrameValue::from_axes(origin, z_unit, x_unit)
}

fn build_view_from_camera(
    cam: &Camera,
    context: &str,
    settings: &mut NativeOptions,
    losses: &mut Vec<LossNote>,
) -> View {
    let mut view = View::default();
    if let Some(fov) = cam.fov_deg {
        set_real(settings, "fov_deg", fov);
    }
    if let Some(fih) = cam.fov_is_height {
        set_bool(settings, "fov_is_height", fih);
    }
    if let Some(height) = cam.height {
        set_real(settings, "ortho_height_mm", height * INCHES_TO_MM);
    }
    if let Some(aspect) = cam.aspect_ratio {
        set_real(settings, "aspect_ratio", aspect);
    }
    if let Some(near) = cam.clip_near {
        set_real(settings, "clip_near_mm", near * INCHES_TO_MM);
    }
    if let Some(far) = cam.clip_far {
        set_real(settings, "clip_far_mm", far * INCHES_TO_MM);
    }
    set_bool(settings, "perspective", cam.perspective);
    if cam.is_2d {
        set_bool(settings, "is_2d", true);
    }
    if let Some(scale) = cam.scale_2d {
        set_real(settings, "scale_2d", scale);
    }
    if let Some(center) = cam.center_2d {
        set_reals(settings, "center_2d", &center);
    }
    if let Some(iw) = cam.image_width {
        if iw != 0.0 {
            set_real(settings, "image_width_mm", iw * INCHES_TO_MM);
        }
    }
    if let Some(desc) = &cam.description {
        if !desc.is_empty() {
            set_text(settings, "camera_description", desc);
        }
    }

    let (Some(eye), Some(target), Some(up)) = (
        vector3_from(cam.eye),
        vector3_from(cam.target),
        vector3_from(cam.up),
    ) else {
        losses
            .push(SkpLossCode::CameraInvalid.note(format!("{context}: non-finite camera vectors")));
        return view;
    };
    let diff = eye - target;
    let dist_in = diff.norm();
    let up_norm = up.norm();
    if dist_in <= MIN_DIR_NORM || up_norm <= MIN_DIR_NORM {
        losses
            .push(SkpLossCode::CameraInvalid.note(format!("{context}: degenerate camera vectors")));
        return view;
    }
    if !up_norm.is_finite() || (up_norm - 1.0).abs() > UP_UNIT_TOL {
        losses.push(SkpLossCode::CameraInvalid.note(format!(
            "{context}: camera up vector length {up_norm:.6} deviates from unit length"
        )));
        return view;
    }
    let dir_unit = match diff.unit() {
        Some(u) => u,
        None => {
            losses.push(SkpLossCode::CameraInvalid.note(format!("{context}: zero view direction")));
            return view;
        }
    };
    let up_unit = match up.unit() {
        Some(u) => u,
        None => {
            losses.push(SkpLossCode::CameraInvalid.note(format!("{context}: zero up vector")));
            return view;
        }
    };
    let right = up_unit.cross(dir_unit);
    if right.norm() <= MIN_ORTH_NORM {
        losses.push(SkpLossCode::CameraInvalid.note(format!(
            "{context}: camera up vector is parallel to viewing direction"
        )));
        return view;
    }
    let Some(origin) = point_mm(cam.target) else {
        losses.push(SkpLossCode::CameraInvalid.note(format!("{context}: camera target overflow")));
        return view;
    };
    let Some(direction) = NonzeroVector::new([diff.x, diff.y, diff.z]) else {
        losses.push(SkpLossCode::CameraInvalid.note(format!("{context}: zero view direction")));
        return view;
    };
    let Some(x_direction) = NonzeroVector::new([right.x, right.y, right.z]) else {
        losses.push(SkpLossCode::CameraInvalid.note(format!("{context}: zero right direction")));
        return view;
    };
    view.origin = Some(origin);
    view.direction = Some(direction);
    view.x_direction = Some(x_direction);
    if cam.perspective {
        view.perspective = PositiveLength::new(dist_in * INCHES_TO_MM);
    }
    view
}

fn emit_model_camera(
    ctx: &DecodeContext<'_>,
    model: &SkpModel,
    ir: &mut CadIr,
    seen: &mut HashSet<DrawingId>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some(cam) = &model.camera else {
        return Ok(());
    };
    let id = model_camera_drawing_id();
    if !seen.insert(id.clone()) {
        return Ok(());
    }
    ctx.charge_entities(1, "skp model camera view")?;
    let mut settings = NativeOptions::new();
    set_text(&mut settings, "kind", "model_camera");
    let view = build_view_from_camera(cam, "model camera", &mut settings, losses);
    let mut drawing = Drawing::new(id, DrawingDefinition::View(Box::new(view)));
    drawing.source_settings = settings;
    ir.model.drawings.push(drawing);
    if cam.fov_deg.is_some() || cam.height.is_some() || cam.is_2d {
        losses.push(SkpLossCode::ScenePropertiesNative.note(
            "model camera projection lens settings (FOV, ortho height, or 2D state) are stored in source_settings",
        ));
    }
    Ok(())
}

fn emit_scenes(
    ctx: &DecodeContext<'_>,
    model: &SkpModel,
    ir: &mut CadIr,
    seen: &mut HashSet<DrawingId>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    for (raw_idx, scene) in model.scenes.iter().enumerate() {
        let id = ids::drawing_id(scene.entity_id);
        if !seen.insert(id.clone()) {
            continue;
        }
        ctx.charge_entities(1, "skp scene view")?;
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
        set_bool(
            &mut settings,
            "use_camera",
            (scene.flags & SCENE_FLAG_CAMERA) != 0,
        );
        set_bool(
            &mut settings,
            "use_rendering_options",
            (scene.flags & SCENE_FLAG_RENDERING) != 0,
        );
        set_bool(
            &mut settings,
            "use_shadow_info",
            (scene.flags & SCENE_FLAG_SHADOWS) != 0,
        );
        set_bool(
            &mut settings,
            "use_axes",
            (scene.flags & SCENE_FLAG_AXES) != 0,
        );
        set_bool(
            &mut settings,
            "use_hidden_list",
            (scene.flags & SCENE_FLAG_HIDDEN_LIST) != 0,
        );
        set_bool(
            &mut settings,
            "use_hidden_layers",
            (scene.flags & SCENE_FLAG_HIDDEN_LAYERS) != 0,
        );
        set_bool(
            &mut settings,
            "use_section_planes",
            (scene.flags & SCENE_FLAG_SECTION_PLANES) != 0,
        );
        set_bool(
            &mut settings,
            "use_hidden_geometry",
            (scene.flags & SCENE_FLAG_HIDDEN_GEOMETRY) != 0,
        );
        set_bool(
            &mut settings,
            "use_hidden_objects",
            (scene.flags & SCENE_FLAG_HIDDEN_OBJECTS) != 0,
        );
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
            Some(cam) => build_view_from_camera(cam, &label, &mut settings, losses),
            None => View::default(),
        };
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
        {
            losses.push(SkpLossCode::ScenePropertiesNative.note(format!(
                "scene {} properties (visibility lists, active section, style, timing, or flags {:#x}) are stored in source_settings",
                scene.entity_id, scene.flags
            )));
        }
    }
    Ok(())
}

fn resolve_font_style(
    model: &SkpModel,
    font_ref: Option<crate::model::FontIdx>,
) -> (Option<TextStyle>, bool) {
    let Some(idx) = font_ref else {
        return (None, false);
    };
    let Some(font) = model.fonts.get(idx.index()) else {
        return (None, false);
    };
    let (height, approx) = if font.use_world_size {
        (
            font.world_size
                .and_then(|h| (h.is_finite() && h > 0.0).then_some(h * INCHES_TO_MM))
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
    out: &mut EmitCtx<'_, '_>,
    pmi_id: &cadmpeg_ir::ids::PmiId,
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
    if out.state.appearances.contains(&app_id) {
        let binding_id = ids::appearance_binding_id("pmi", def_key, entity_id, "annotation");
        if out.seen_bindings.insert(binding_id.as_str().to_owned()) {
            out.ctx.charge_entities(1, "skp pmi appearance binding")?;
            let target = AppearanceTarget::Record {
                arena: cadmpeg_core::nonblank_const!("pmi"),
                id: Identity::from(pmi_id),
            };
            out.ir
                .model
                .appearance_bindings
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
    out: &mut EmitCtx<'_, '_>,
    def_idx: DefIdx,
    def_key: u64,
    layer_idx: Option<LayerIdx>,
    pmi_id: &cadmpeg_ir::ids::PmiId,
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
    state: &NotesLookup,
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
    ctx: &DecodeContext<'_>,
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

fn emit_texts(
    out: &mut EmitCtx<'_, '_>,
    def_idx: DefIdx,
    def: &Definition,
    def_key: u64,
) -> Result<(), CodecError> {
    for text in &def.texts {
        let pmi_id = ids::pmi_id("text", def_key, text.entity_id);
        if !out.seen_pmi.insert(pmi_id.as_str().to_owned()) {
            continue;
        }
        out.ctx.charge_entities(1, "skp text annotation")?;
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
            let v_mm = vec3_scale(text.vector, INCHES_TO_MM);
            let v_len = vector3_from(v_mm).map(|v| v.norm()).unwrap_or(0.0);
            if text.has_leader && text.leader_type == Some(1) && v_len > MIN_DIR_NORM {
                let z_raw = text
                    .up
                    .and_then(vector3_from)
                    .or_else(|| {
                        out.model
                            .camera
                            .as_ref()
                            .and_then(|c| Some(vector3_from(c.eye)? - vector3_from(c.target)?))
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
        let mut presentation =
            Presentation::new((!chars.is_empty()).then_some(chars), placement, Vec::new());
        presentation.form = Some(form);
        presentation.text_style = text_style;

        let mut annotation = PmiAnnotation::new(
            pmi_id.clone(),
            targets,
            PmiDefinition::Presentation(presentation),
        );
        annotation.visible = Some(!text.flags.is_hidden());
        bind_pmi_material(
            out,
            &pmi_id,
            def_key,
            text.entity_id,
            text.material,
            &mut settings,
        )?;
        record_owner_and_layer(out, def_idx, def_key, text.layer, &pmi_id, &mut settings);
        annotation.source_settings = settings;
        out.ir.model.pmi.push(annotation);
    }
    Ok(())
}

fn emit_dimensions(
    out: &mut EmitCtx<'_, '_>,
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

fn emit_linear_dimension(
    out: &mut EmitCtx<'_, '_>,
    def_idx: DefIdx,
    def_key: u64,
    dim: &Dimension,
) -> Result<(), CodecError> {
    let sem_id = ids::pmi_id("dim-sem", def_key, dim.entity_id);
    let pres_id = ids::pmi_id("dim-pres", def_key, dim.entity_id);
    if !out.seen_pmi.insert(sem_id.as_str().to_owned())
        || !out.seen_pmi.insert(pres_id.as_str().to_owned())
    {
        return Ok(());
    }
    out.ctx
        .charge_entities(2, "skp linear dimension annotation")?;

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
    if let Some(angle) = dim.radial_angle.filter(|a| a.is_finite()) {
        set_real(&mut settings, "leader_angle_rad", angle);
    }
    if let Some(at) = dim.arrow_type {
        set_int(&mut settings, "arrow_type", i64::from(at));
    }
    if let Some(mode) = dim.align_mode {
        set_int(&mut settings, "align_mode", i64::from(mode));
    }
    if let Some(offset) = dim.offset {
        set_real(&mut settings, "offset_mm", offset * INCHES_TO_MM);
    }

    let mut anchors = Vec::new();
    let mut line_at = None;
    let mut placement = None;

    if let (Some(p1_in), Some(p2_in)) = (p1, p2) {
        let delta_mm = [
            (p2_in[0] - p1_in[0]) * INCHES_TO_MM,
            (p2_in[1] - p1_in[1]) * INCHES_TO_MM,
            (p2_in[2] - p1_in[2]) * INCHES_TO_MM,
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
                        let offset_mm = offset_in * INCHES_TO_MM;
                        if offset_mm.abs() <= MIN_DIR_NORM {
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
                                    out.losses.push(SkpLossCode::DimensionOffsetUnresolved.note(format!(
                                        "linear dimension {} uses unconstrained or unsupported offset mode {:?}",
                                        dim.entity_id, dim.align_mode
                                    )));
                                }
                            }
                        }
                    }
                    placement = Some(Placement::plane(frame.to_transform()));
                }
            }
        }
    } else {
        out.losses
            .push(SkpLossCode::DimensionPlacementUnresolved.note(format!(
                "linear dimension {} endpoints could not be resolved to coordinates",
                dim.entity_id
            )));
    }

    let override_text = dim
        .text
        .as_deref()
        .map(normalize_lf)
        .filter(|s| !s.is_empty());
    if override_text.is_some() {
        out.losses
            .push(SkpLossCode::DimensionTextOverride.note(format!(
                "linear dimension {} carries custom text overriding the measured value",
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
        record_font_metadata(&mut settings, font);
    }

    let mut sem_ann =
        PmiAnnotation::new(sem_id.clone(), targets, PmiDefinition::Dimension(semantic));
    sem_ann.visible = Some(!dim.flags.is_hidden());
    out.ir.model.pmi.push(sem_ann);

    let mut display = DimensionDisplay::new();
    display.anchors = anchors;
    display.line_at = line_at;
    let mut presentation = Presentation::new(override_text, placement, vec![sem_id]);
    presentation.form = Some(PresentationForm::Dimension(display));
    presentation.text_style = text_style;

    let mut pres_ann = PmiAnnotation::new(
        pres_id.clone(),
        Vec::new(),
        PmiDefinition::Presentation(presentation),
    );
    pres_ann.visible = Some(!dim.flags.is_hidden());
    bind_pmi_material(
        out,
        &pres_id,
        def_key,
        dim.entity_id,
        dim.material,
        &mut settings,
    )?;
    record_owner_and_layer(out, def_idx, def_key, dim.layer, &pres_id, &mut settings);
    pres_ann.source_settings = settings;
    out.ir.model.pmi.push(pres_ann);
    Ok(())
}

fn emit_radial_dimension(
    out: &mut EmitCtx<'_, '_>,
    def_idx: DefIdx,
    def_key: u64,
    dim: &Dimension,
) -> Result<(), CodecError> {
    let sem_id = ids::pmi_id("dim-sem", def_key, dim.entity_id);
    let pres_id = ids::pmi_id("dim-pres", def_key, dim.entity_id);
    if !out.seen_pmi.insert(sem_id.as_str().to_owned())
        || !out.seen_pmi.insert(pres_id.as_str().to_owned())
    {
        return Ok(());
    }
    out.ctx
        .charge_entities(2, "skp radial dimension annotation")?;

    let is_diameter = dim.kind == DimensionKind::Diameter;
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
                        let eid = ids::edge_id(dk, edge.entity_id);
                        if out.state.edges.contains(eid.as_str()) {
                            targets.push(InstanceTarget::new(PmiTarget::Edge { edge: eid }));
                        }
                        if let Some(curve_idx) = edge.curve {
                            if let Some(curve) = e_def.curves.get(curve_idx.index()) {
                                let cid = ids::curve_id(dk, curve.entity_id);
                                if out.state.curves.contains(cid.as_str()) && targets.is_empty() {
                                    targets
                                        .push(InstanceTarget::new(PmiTarget::Curve { curve: cid }));
                                }
                                radius_in = curve.arc.map(|arc| arc.radius);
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
            r_in * 2.0 * INCHES_TO_MM
        } else {
            r_in * INCHES_TO_MM
        };
        semantic.nominal = PmiValue::new(value_mm, PmiQuantity::Length).map(IrDimension::Literal);
    }

    let mut settings = NativeOptions::new();
    if let Some(angle) = dim.radial_angle.filter(|a| a.is_finite()) {
        set_real(&mut settings, "leader_angle_rad", angle);
    }
    if let Some(at) = dim.arrow_type {
        set_int(&mut settings, "arrow_type", i64::from(at));
    }
    let override_text = dim
        .text
        .as_deref()
        .map(normalize_lf)
        .filter(|s| !s.is_empty());
    if override_text.is_some() {
        out.losses
            .push(SkpLossCode::DimensionTextOverride.note(format!(
                "radial dimension {} carries custom text overriding the measured value",
                dim.entity_id
            )));
    }
    out.losses
        .push(SkpLossCode::DimensionPlacementUnresolved.note(format!(
            "radial dimension {} leader placement scalars are not yet mapped to a drawing frame",
            dim.entity_id
        )));

    let (text_style, font_approx) = resolve_font_style(out.model, dim.font);
    if font_approx {
        out.losses
            .push(SkpLossCode::NoteFontSizeApproximated.note(format!(
            "dimension {} font point size converted to model millimeters at 1/72 inch per point",
            dim.entity_id
        )));
    }
    if let Some(font) = dim.font.and_then(|idx| out.model.fonts.get(idx.index())) {
        record_font_metadata(&mut settings, font);
    }

    let mut sem_ann =
        PmiAnnotation::new(sem_id.clone(), targets, PmiDefinition::Dimension(semantic));
    sem_ann.visible = Some(!dim.flags.is_hidden());
    out.ir.model.pmi.push(sem_ann);

    let mut presentation = Presentation::new(override_text, None, vec![sem_id]);
    presentation.form = Some(PresentationForm::Note);
    presentation.text_style = text_style;
    let mut pres_ann = PmiAnnotation::new(
        pres_id.clone(),
        Vec::new(),
        PmiDefinition::Presentation(presentation),
    );
    pres_ann.visible = Some(!dim.flags.is_hidden());
    bind_pmi_material(
        out,
        &pres_id,
        def_key,
        dim.entity_id,
        dim.material,
        &mut settings,
    )?;
    record_owner_and_layer(out, def_idx, def_key, dim.layer, &pres_id, &mut settings);
    pres_ann.source_settings = settings;
    out.ir.model.pmi.push(pres_ann);
    Ok(())
}

fn attach_pmi_to_layers(ir: &mut CadIr, layer_pmi: BTreeMap<usize, Vec<PresentationItem>>) {
    for (slot, items) in layer_pmi {
        if let Some(layer) = ir.model.presentation_layers.get_mut(slot) {
            for item in items {
                layer.items.insert(InstanceTarget::new(item));
            }
        }
    }
}

fn record_guide_layer_and_hidden(
    model: &SkpModel,
    layer_idx: Option<LayerIdx>,
    hidden: bool,
    settings: &mut NativeOptions,
) {
    set_bool(settings, "hidden", hidden);
    if let Some(lidx) = layer_idx {
        if let Some(layer) = model.layers.get(lidx.index()) {
            if let Ok(val) = i64::try_from(layer.entity_id) {
                set_int(settings, "layer_id", val);
            }
            if !layer.name.is_empty() {
                set_text(settings, "layer_name", &layer.name);
            }
        }
    }
}

fn make_datum_feature(
    id: FeatureId,
    name: Option<String>,
    element: DatumElement,
    source_settings: NativeOptions,
) -> Feature {
    let mut feature = Feature::new(
        id,
        FeatureDefinition::new(FeatureOperation::Datum(Box::new(Datum {
            source_settings,
            ..Datum::new(element)
        }))),
    );
    feature.name = name;
    feature
}

fn emit_datums(
    ctx: &DecodeContext<'_>,
    model: &SkpModel,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let existing_defs: BTreeSet<ProductDefinitionId> = ir
        .model
        .product_definitions
        .iter()
        .map(|d| d.id.clone())
        .collect();
    let mut seen_features = HashSet::<String>::new();
    for existing in &ir.design.features {
        seen_features.insert(existing.id.as_str().to_owned());
    }

    for (def_ordinal, def) in model.definitions.iter().enumerate() {
        let Some(def_idx) = DefIdx::from_usize(def_ordinal) else {
            break;
        };
        let def_key = ids::definition_key(def_idx, def);
        let def_id = if def_idx == DefIdx::ROOT {
            ids::root_definition_id()
        } else {
            ids::definition_id(def_key)
        };
        if !existing_defs.contains(&def_id) {
            continue;
        }
        let mut features = Vec::new();

        if def_idx == DefIdx::ROOT {
            if let Some(axes) = model.axes {
                if let Some(feature) = build_axes_feature(def_key, axes, &mut seen_features, losses)
                {
                    ctx.charge_entities(1, "skp model axes datum")?;
                    features.push(feature);
                }
            }
        }

        for guide in &def.guide_lines {
            if let Some(feature) =
                build_guide_line_feature(model, def_key, guide, &mut seen_features, losses)
            {
                ctx.charge_entities(1, "skp guide line datum")?;
                features.push(feature);
            }
        }
        for point in &def.guide_points {
            if let Some(feature) =
                build_guide_point_feature(model, def_key, point, &mut seen_features, losses)
            {
                ctx.charge_entities(1, "skp guide point datum")?;
                features.push(feature);
            }
        }
        for section in &def.section_planes {
            if let Some(feature) =
                build_section_plane_feature(model, def_key, section, &mut seen_features, losses)
            {
                ctx.charge_entities(1, "skp section plane datum")?;
                features.push(feature);
            }
        }

        if !features.is_empty() {
            if let Some(container_id) = datum_container_id(def_key) {
                ir.add_scope_group(&def_id, container_id, features);
            }
        }
    }
    reconcile_datum_scopes(ir)?;
    Ok(())
}

/// Ensures every design scope spans a disjoint definition subtree and owns
/// only the unproduced bodies inside that subtree.
///
/// `CadIr::scope_entry` snapshots `unproduced_bodies` eagerly when a scope is
/// first created, so creating a parent scope before a child scope (or letting
/// two scoped siblings reach a shared unscoped child in a diamond DAG) leaves
/// overlapping spans and misplaced bodies.
fn reconcile_datum_scopes(ir: &mut CadIr) -> Result<(), CodecError> {
    if ir.design.scopes.is_empty() {
        return Ok(());
    }
    let occ_proto: HashMap<_, _> = ir
        .model
        .occurrences
        .iter()
        .map(|o| (o.id.clone(), o.prototype.clone()))
        .collect();
    let children_by_def: BTreeMap<ProductDefinitionId, Vec<ProductDefinitionId>> = ir
        .model
        .product_definitions
        .iter()
        .map(|pd| {
            let children = pd
                .occurrences
                .iter()
                .filter_map(|oid| occ_proto.get(oid).cloned())
                .collect();
            (pd.id.clone(), children)
        })
        .collect();

    loop {
        let scoped: BTreeSet<ProductDefinitionId> = ir
            .design
            .scopes
            .iter()
            .map(|s| s.definition.clone())
            .collect();
        let mut claimants: BTreeMap<ProductDefinitionId, usize> = BTreeMap::new();
        for root in &scoped {
            let mut visited: BTreeSet<ProductDefinitionId> = BTreeSet::new();
            let mut stack = vec![root.clone()];
            while let Some(cur) = stack.pop() {
                if !visited.insert(cur.clone()) {
                    continue;
                }
                if cur != *root {
                    let count = claimants.entry(cur.clone()).or_insert(0);
                    *count = count.checked_add(1).ok_or_else(|| {
                        CodecError::malformed("skp scope claimant count overflow")
                    })?;
                }
                if let Some(children) = children_by_def.get(&cur) {
                    for child in children {
                        if !scoped.contains(child) {
                            stack.push(child.clone());
                        }
                    }
                }
            }
        }
        let shared: Vec<ProductDefinitionId> = claimants
            .into_iter()
            .filter_map(|(def_id, count)| {
                (count >= 2 && !scoped.contains(&def_id)).then_some(def_id)
            })
            .collect();
        if shared.is_empty() {
            break;
        }
        for def_id in shared {
            ir.scope_entry(&def_id).unstated = Some(cadmpeg_ir::topology::Unstated::Members);
        }
    }

    for idx in 0..ir.design.scopes.len() {
        let unproduced = ir.unproduced_bodies(&ir.design.scopes[idx]);
        ir.design.scopes[idx].unproduced = unproduced;
    }
    Ok(())
}

fn build_axes_feature(
    def_key: u64,
    axes: Axes,
    seen: &mut HashSet<String>,
    losses: &mut Vec<LossNote>,
) -> Option<Feature> {
    let origin = point_mm(axes.origin)?;
    let (Some(x), Some(y), Some(z)) = (unit3(axes.x), unit3(axes.y), unit3(axes.z)) else {
        losses.push(SkpLossCode::GuideUnresolved.note("model axes contain a degenerate vector"));
        return None;
    };
    let frame = frame_from_z_and_x(origin, z, x)?;
    if Vector3::from(frame.y_axis).dot(y) < 0.999 {
        losses
            .push(SkpLossCode::GuideUnresolved.note("model axes are not right-handed orthonormal"));
        return None;
    }
    if frame.is_identity() {
        return None;
    }
    let id = datum_feature_id("axes", def_key, 0);
    if !seen.insert(id.as_str().to_owned()) {
        return None;
    }
    let mut settings = NativeOptions::new();
    set_text(&mut settings, "kind", "axes");
    Some(make_datum_feature(
        id,
        None,
        DatumElement::Frame(Construction::new(Vec::new(), Some(frame))),
        settings,
    ))
}

fn build_guide_line_feature(
    model: &SkpModel,
    def_key: u64,
    guide: &GuideLine,
    seen: &mut HashSet<String>,
    losses: &mut Vec<LossNote>,
) -> Option<Feature> {
    let origin = point_mm(guide.point)?;
    let dir = unit3(guide.direction).and_then(UnitVector3::normalized)?;
    let id = datum_feature_id("cline", def_key, guide.entity_id);
    if !seen.insert(id.as_str().to_owned()) {
        return None;
    }
    let mut settings = NativeOptions::new();
    set_text(&mut settings, "kind", "construction_line");
    let start_bounded =
        guide.start_param.is_finite() && guide.start_param.abs() < GUIDE_UNBOUNDED_THRESHOLD;
    let end_bounded =
        guide.end_param.is_finite() && guide.end_param.abs() < GUIDE_UNBOUNDED_THRESHOLD;
    set_bool(&mut settings, "bounded", start_bounded && end_bounded);
    if start_bounded {
        set_real(&mut settings, "start_mm", guide.start_param * INCHES_TO_MM);
    }
    if end_bounded {
        set_real(&mut settings, "end_mm", guide.end_param * INCHES_TO_MM);
    }
    if let Some(stipple) = guide.stipple {
        set_int(&mut settings, "stipple", i64::from(stipple));
    }
    record_guide_layer_and_hidden(model, guide.layer, guide.flags.is_hidden(), &mut settings);
    if start_bounded || end_bounded || guide.stipple.is_some() {
        losses.push(SkpLossCode::GuideUnresolved.note(format!(
            "construction line {} bounds or stipple pattern stored in source_settings",
            guide.entity_id
        )));
    }
    Some(make_datum_feature(
        id,
        None,
        DatumElement::Axis(Construction::new(
            Vec::new(),
            Some(AxisValue {
                origin,
                direction: dir,
            }),
        )),
        settings,
    ))
}

fn build_guide_point_feature(
    model: &SkpModel,
    def_key: u64,
    point: &GuidePoint,
    seen: &mut HashSet<String>,
    losses: &mut Vec<LossNote>,
) -> Option<Feature> {
    let pt_mm = point_mm(point.position)?;
    let id = datum_feature_id("cpoint", def_key, point.entity_id);
    if !seen.insert(id.as_str().to_owned()) {
        return None;
    }
    let mut settings = NativeOptions::new();
    set_text(&mut settings, "kind", "construction_point");
    let has_from = point.from_position.is_some();
    if let Some(from_in) = point.from_position {
        if let Some(from_mm) = point_mm(from_in) {
            let p = from_mm.get();
            set_point_mm(&mut settings, "from_point_mm", [p.x, p.y, p.z]);
        }
    }
    if point.display_as_line {
        set_bool(&mut settings, "display_as_line", true);
    }
    record_guide_layer_and_hidden(model, point.layer, point.flags.is_hidden(), &mut settings);
    if has_from || point.display_as_line {
        losses.push(SkpLossCode::GuideUnresolved.note(format!(
            "construction point {} origin line or display flag stored in source_settings",
            point.entity_id
        )));
    }
    Some(make_datum_feature(
        id,
        None,
        DatumElement::Points(vec![Construction::new(Vec::new(), Some(pt_mm))]),
        settings,
    ))
}

fn build_section_plane_feature(
    model: &SkpModel,
    def_key: u64,
    section: &SectionPlane,
    seen: &mut HashSet<String>,
    losses: &mut Vec<LossNote>,
) -> Option<Feature> {
    let [a, b, c, d] = section.plane;
    if !(a.is_finite() && b.is_finite() && c.is_finite() && d.is_finite()) {
        losses.push(SkpLossCode::GuideUnresolved.note(format!(
            "section plane {} has non-finite coefficients",
            section.entity_id
        )));
        return None;
    }
    let raw_n = Vector3::new(a, b, c);
    let n_len = raw_n.norm();
    if n_len <= MIN_DIR_NORM {
        losses.push(SkpLossCode::GuideUnresolved.note(format!(
            "section plane {} has degenerate normal",
            section.entity_id
        )));
        return None;
    }
    let n = raw_n.scale(1.0 / n_len);
    let d_norm = d / n_len;
    let origin = point_mm([-d_norm * n.x, -d_norm * n.y, -d_norm * n.z])?;
    let frame = frame_from_z_hint(origin, n)?;
    let id = datum_feature_id("section", def_key, section.entity_id);
    if !seen.insert(id.as_str().to_owned()) {
        return None;
    }
    let mut settings = NativeOptions::new();
    set_text(&mut settings, "kind", "section_plane");
    if let Ok(val) = i64::try_from(section.entity_id) {
        set_int(&mut settings, "entity_id", val);
    }
    set_bool(&mut settings, "active", section.active);
    if let Some(sym) = section.symbol.as_deref().filter(|s| !s.is_empty()) {
        set_text(&mut settings, "symbol", sym);
    }
    record_guide_layer_and_hidden(
        model,
        section.layer,
        section.flags.is_hidden(),
        &mut settings,
    );
    losses.push(SkpLossCode::GuideUnresolved.note(format!(
        "section plane {} active cut state and symbol stored in source_settings",
        section.entity_id
    )));
    let name = section
        .name
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    Some(make_datum_feature(
        id,
        name,
        DatumElement::Plane(Construction::new(
            Vec::new(),
            Some(PlaneValue {
                origin,
                normal: frame.z_axis,
                x_axis: frame.x_axis,
            }),
        )),
        settings,
    ))
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
    use cadmpeg_ir::appearance::Appearance;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::datum::DatumElement;
    use cadmpeg_ir::drawings::DrawingDefinition;
    use cadmpeg_ir::pmi::{PmiDefinition, PmiDimensionKind, PresentationForm};
    use cadmpeg_ir::presentation::PresentationLayer;
    use cadmpeg_ir::products::{ExternalDocument, ProductDefinition, Storage};
    use cadmpeg_ir::validate::validate_neutral;
    use cadmpeg_ir::CadIr;

    use super::*;
    use crate::model::builder::ModelBuilder;
    use crate::model::{
        ArcParams, CurveKind, DefinitionKind, DimConnection, DrawFlags, Font, InstanceKind, Rgba,
        Scene, SkpFamily, Style, Text,
    };

    fn with_ctx<R>(depth: DecodeDepth, f: impl FnOnce(&DecodeContext<'_>) -> R) -> R {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let bytes = [0_u8; 0];
        let (ctx, _view) =
            DecodeContext::from_root_bytes_at(&bytes, &arena, &policy, depth).expect("context");
        let out = f(&ctx);
        ctx.finish_session().expect("finish session");
        out
    }

    fn seed_model_ir(model: &SkpModel) -> CadIr {
        let mut ir = CadIr::empty();
        for (idx, def) in model.definitions.iter().enumerate() {
            let def_idx = DefIdx::from_usize(idx).expect("def idx");
            let dk = ids::definition_key(def_idx, def);
            let pd = if def_idx == DefIdx::ROOT {
                ProductDefinition::root(ids::root_definition_id(), ExternalDocument::default())
            } else {
                ProductDefinition::new(ids::definition_id(dk), Storage::Embedded)
            };
            ir.model.product_definitions.push(pd);
        }
        for mat in &model.materials {
            let app = Appearance::new(ids::appearance_id(mat.entity_id));
            ir.model.appearances.push(app);
        }
        for (idx, layer) in model.layers.iter().enumerate() {
            let key = if layer.entity_id != 0 {
                format!("t{}", layer.entity_id)
            } else {
                format!("ti{idx}")
            };
            let raw = Identity::compose(
                &cadmpeg_ir::identity_namespace!("skp", "tag", "layer"),
                IdentityKey::encode_key_text(&key),
            );
            let lid = cadmpeg_ir::ids::LayerId::mint(raw.as_str()).expect("valid layer id");
            let mut pl = PresentationLayer::new(lid, layer.name.clone());
            pl.visible = Some(layer.visible);
            ir.model.presentation_layers.push(pl);
        }
        ir.model.product_definitions.sort_by(|a, b| a.id.cmp(&b.id));
        ir.model.appearances.sort_by(|a, b| a.id.cmp(&b.id));
        ir.model.presentation_layers.sort_by(|a, b| a.id.cmp(&b.id));
        ir
    }

    fn assert_valid(ir: &CadIr) {
        let report = validate_neutral(ir).expect("validate_neutral succeeds");
        assert!(
            report.findings.is_empty(),
            "unexpected validation findings: {:?}",
            report.findings
        );
    }

    #[test]
    fn maps_model_camera_and_scenes_with_unit_axes_and_skips_bad_camera() {
        let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.0");
        let layer_b = b.add_layer(10, "TagB", true, None);
        let style = b.add_style(Style {
            entity_id: 20,
            persistent_id: None,
            guid: None,
            name: "Simple".to_owned(),
            description: String::new(),
            path: None,
            member_path: None,
            xml: None,
            properties: BTreeMap::new(),
        });
        b.add_scene(Scene {
            entity_id: 30,
            persistent_id: None,
            name: "Front".to_owned(),
            description: "Front view\r\nline 2".to_owned(),
            flags: 0x03FF,
            camera: Some(Camera {
                eye: [0.0, -10.0, 0.0],
                target: [0.0, 0.0, 0.0],
                up: [0.0, 0.0, 1.0],
                perspective: false,
                fov_deg: None,
                height: Some(20.0),
                aspect_ratio: Some(0.0),
                fov_is_height: Some(true),
                clip_near: Some(1.0),
                clip_far: Some(1000.0),
                is_2d: false,
                scale_2d: None,
                center_2d: None,
                image_width: None,
                description: None,
            }),
            shadows: None,
            rendering_options: None,
            axes: None,
            style: Some(style),
            hidden_layer_ids: vec![10],
            hidden_entity_ids: vec![99],
            active_section_id: Some(77),
            include_in_animation: true,
            transition_time: Some(1.5),
            delay_time: Some(-1.0),
            attr_dicts: crate::model::Span::EMPTY,
        });
        b.add_scene(Scene {
            entity_id: 31,
            persistent_id: None,
            name: "BrokenCam".to_owned(),
            description: String::new(),
            flags: 0x0001,
            camera: Some(Camera {
                eye: [0.0, 0.0, 1.0],
                target: [0.0, 0.0, 0.0],
                up: [8.0e-320, f64::MAX, 0.0],
                perspective: true,
                fov_deg: Some(35.0),
                height: None,
                aspect_ratio: None,
                fov_is_height: None,
                clip_near: None,
                clip_far: None,
                is_2d: false,
                scale_2d: None,
                center_2d: None,
                image_width: None,
                description: None,
            }),
            shadows: None,
            rendering_options: None,
            axes: None,
            style: None,
            hidden_layer_ids: Vec::new(),
            hidden_entity_ids: Vec::new(),
            active_section_id: None,
            include_in_animation: false,
            transition_time: None,
            delay_time: None,
            attr_dicts: crate::model::Span::EMPTY,
        });
        let _ = layer_b;
        let mut model = b.build();
        model.camera = Some(Camera {
            eye: [10.0, 0.0, 0.0],
            target: [0.0, 0.0, 0.0],
            up: [0.0, 0.0, 1.0],
            perspective: true,
            fov_deg: Some(35.0),
            height: None,
            aspect_ratio: Some(0.0),
            fov_is_height: Some(true),
            clip_near: Some(1.0),
            clip_far: Some(1000.0),
            is_2d: false,
            scale_2d: None,
            center_2d: None,
            image_width: None,
            description: None,
        });

        let mut ir = seed_model_ir(&model);
        let mut losses = Vec::new();
        with_ctx(DecodeDepth::Design, |ctx| {
            emit_notes(ctx, &model, &mut ir, &mut losses).expect("emit_notes succeeds");
        });
        assert_valid(&ir);
        assert_eq!(ir.model.drawings.len(), 3);

        // Model camera: eye=(10,0,0), target=(0,0,0), up=(0,0,1) => z=(1,0,0), x=(0,1,0), y=(0,0,1).
        let model_cam = ir
            .model
            .drawings
            .iter()
            .find(|d| d.id == model_camera_drawing_id())
            .expect("model camera drawing");
        let DrawingDefinition::View(mcam) = &model_cam.definition else {
            panic!("expected view");
        };
        let axes = mcam.axes().expect("orthonormal axes");
        assert!((axes[0].dot(Vector3::new(0.0, 1.0, 0.0)) - 1.0).abs() < 1e-12);
        assert!((axes[1].dot(Vector3::new(0.0, 0.0, 1.0)) - 1.0).abs() < 1e-12);
        assert!((axes[2].dot(Vector3::new(1.0, 0.0, 0.0)) - 1.0).abs() < 1e-12);
        assert!((mcam.perspective.expect("perspective").get() - 254.0).abs() < 1e-9);

        // Parallel scene: eye=(0,-10,0), target=(0,0,0), up=(0,0,1) => z=(0,-1,0), x=(1,0,0), y=(0,0,1).
        let scene = ir
            .model
            .drawings
            .iter()
            .find(|d| d.id == ids::drawing_id(30))
            .expect("Front scene drawing");
        assert_eq!(scene.name.as_deref(), Some("Front"));
        let DrawingDefinition::View(scam) = &scene.definition else {
            panic!("expected view");
        };
        assert!(scam.perspective.is_none());
        let saxes = scam.axes().expect("orthonormal axes");
        assert!((saxes[0].dot(Vector3::new(1.0, 0.0, 0.0)) - 1.0).abs() < 1e-12);
        assert!((saxes[1].dot(Vector3::new(0.0, 0.0, 1.0)) - 1.0).abs() < 1e-12);
        assert!((saxes[2].dot(Vector3::new(0.0, -1.0, 0.0)) - 1.0).abs() < 1e-12);
        assert!(scene
            .source_settings
            .contains_key(&skp_key("hidden_layer_names").expect("key")));
        assert!(scene
            .source_settings
            .contains_key(&skp_key("style_name").expect("key")));

        // Broken camera is isolated without failing the document.
        let bad_scene = ir
            .model
            .drawings
            .iter()
            .find(|d| d.id == ids::drawing_id(31))
            .expect("BrokenCam scene drawing");
        let DrawingDefinition::View(bad) = &bad_scene.definition else {
            panic!("expected view");
        };
        assert!(bad.direction.is_none());
        assert!(losses.iter().any(|l| SkpLossCode::CameraInvalid.matches(l)));
        assert!(losses
            .iter()
            .any(|l| SkpLossCode::ScenePropertiesNative.matches(l)));
    }

    #[test]
    fn maps_texts_dimensions_and_component_ownership_once() {
        let mut b = ModelBuilder::new(SkpFamily::Classic, "17.3.116");
        let layer = b.add_layer(1, "Notes", true, None);
        let mat = b.add_material(
            2,
            "Red",
            Rgba {
                r: 220,
                g: 0,
                b: 0,
                a: 255,
            },
        );
        let f_world = b.add_font(Font {
            entity_id: 3,
            face_name: "Tahoma".to_owned(),
            italic: false,
            bold: false,
            point_size: Some(12),
            use_world_size: true,
            world_size: Some(2.0),
        });
        let f_pt = b.add_font(Font {
            entity_id: 4,
            face_name: "Arial".to_owned(),
            italic: false,
            bold: false,
            point_size: Some(18),
            use_world_size: false,
            world_size: None,
        });

        let comp = b.add_definition(50, DefinitionKind::Component, "Box");
        b.add_instance(
            DefIdx::ROOT,
            60,
            InstanceKind::Component,
            comp,
            SkpTransform::identity(),
            (None, None, None),
        );
        b.add_instance(
            DefIdx::ROOT,
            61,
            InstanceKind::Component,
            comp,
            SkpTransform {
                translation: [100.0, 0.0, 0.0],
                ..SkpTransform::identity()
            },
            (None, None, None),
        );

        // Screen text, pushpin leader text, view leader text, and component text.
        b.add_text(
            DefIdx::ROOT,
            Text {
                entity_id: 100,
                persistent_id: None,
                body: "Screen\r\nnote".to_owned(),
                anchor: [0.0, 0.0, 0.0],
                vector: [0.0, 0.0, 0.0],
                up: None,
                attached_entity_id: None,
                font: Some(f_pt),
                arrow_type: Some(0),
                leader_type: Some(0),
                has_leader: false,
                screen_position: Some([0.25, 0.75]),
                material: Some(mat),
                layer: Some(layer),
                flags: DrawFlags::default(),
                attr_dicts: crate::model::Span::EMPTY,
            },
        );
        b.add_text(
            DefIdx::ROOT,
            Text {
                entity_id: 101,
                persistent_id: None,
                body: "Pushpin".to_owned(),
                anchor: [1.0, 2.0, 3.0],
                vector: [10.0, 0.0, 0.0],
                up: Some([0.0, 0.0, 1.0]),
                attached_entity_id: None,
                font: Some(f_world),
                arrow_type: Some(3),
                leader_type: Some(2),
                has_leader: true,
                screen_position: None,
                material: None,
                layer: Some(layer),
                flags: DrawFlags::from_bits(DrawFlags::HIDDEN),
                attr_dicts: crate::model::Span::EMPTY,
            },
        );
        b.add_text(
            DefIdx::ROOT,
            Text {
                entity_id: 102,
                persistent_id: None,
                body: "ViewTip".to_owned(),
                anchor: [0.0, 0.0, 0.0],
                vector: [4.0, 3.0, 0.0],
                up: Some([0.0, 0.0, 1.0]),
                attached_entity_id: None,
                font: None,
                arrow_type: Some(1),
                leader_type: Some(1),
                has_leader: true,
                screen_position: None,
                material: None,
                layer: None,
                flags: DrawFlags::default(),
                attr_dicts: crate::model::Span::EMPTY,
            },
        );
        b.add_text(
            comp,
            Text {
                entity_id: 103,
                persistent_id: None,
                body: "Once".to_owned(),
                anchor: [0.0, 0.0, 0.0],
                vector: [0.0, 0.0, 0.0],
                up: None,
                attached_entity_id: None,
                font: None,
                arrow_type: None,
                leader_type: Some(2),
                has_leader: false,
                screen_position: None,
                material: None,
                layer: None,
                flags: DrawFlags::default(),
                attr_dicts: crate::model::Span::EMPTY,
            },
        );

        // Linear dim mode 1 with override text, mode 2, and radial/diameter dims.
        b.add_dimension(
            DefIdx::ROOT,
            Dimension {
                entity_id: 200,
                persistent_id: None,
                kind: DimensionKind::Linear,
                start: DimConnection {
                    point: [0.0, 0.0, 0.0],
                    target_entity_id: None,
                    vertex_entity_id: None,
                    instance_path: Vec::new(),
                },
                end: Some(DimConnection {
                    point: [10.0, 0.0, 0.0],
                    target_entity_id: None,
                    vertex_entity_id: None,
                    instance_path: Vec::new(),
                }),
                normal: Some([0.0, 0.0, 1.0]),
                x_axis: Some([1.0, 0.0, 0.0]),
                offset: Some(2.0),
                radial_angle: None,
                text: Some("Custom 254".to_owned()),
                arrow_type: Some(3),
                align_mode: Some(1),
                font: Some(f_world),
                material: Some(mat),
                layer: Some(layer),
                flags: DrawFlags::default(),
                attr_dicts: crate::model::Span::EMPTY,
            },
        );
        b.add_dimension(
            comp,
            Dimension {
                entity_id: 201,
                persistent_id: None,
                kind: DimensionKind::Linear,
                start: DimConnection {
                    point: [0.0, 0.0, 0.0],
                    target_entity_id: None,
                    vertex_entity_id: None,
                    instance_path: Vec::new(),
                },
                end: Some(DimConnection {
                    point: [0.0, 4.0, 0.0],
                    target_entity_id: None,
                    vertex_entity_id: None,
                    instance_path: Vec::new(),
                }),
                normal: Some([0.0, 0.0, 1.0]),
                x_axis: Some([1.0, 0.0, 0.0]),
                offset: Some(1.0),
                radial_angle: None,
                text: None,
                arrow_type: Some(3),
                align_mode: Some(2),
                font: None,
                material: None,
                layer: None,
                flags: DrawFlags::default(),
                attr_dicts: crate::model::Span::EMPTY,
            },
        );

        let v0 = b.add_vertex(DefIdx::ROOT, 300, [5.0, 0.0, 0.0]);
        let v1 = b.add_vertex(DefIdx::ROOT, 301, [0.0, 5.0, 0.0]);
        let e0 = b.add_edge(DefIdx::ROOT, 302, v0, v1, DrawFlags::default(), None);
        b.add_curve(
            DefIdx::ROOT,
            303,
            CurveKind::Arc,
            &[e0],
            true,
            Some(ArcParams {
                center: [0.0, 0.0, 0.0],
                normal: [0.0, 0.0, 1.0],
                x_axis: [5.0, 0.0, 0.0],
                y_axis: [0.0, 5.0, 0.0],
                radius: 5.0,
                minor_radius: None,
                start_angle: 0.0,
                end_angle: 0.0,
                num_segments: 24,
            }),
        );
        b.add_dimension(
            DefIdx::ROOT,
            Dimension {
                entity_id: 202,
                persistent_id: None,
                kind: DimensionKind::Diameter,
                start: DimConnection {
                    point: [0.0, 0.0, 0.0],
                    target_entity_id: Some(302),
                    vertex_entity_id: None,
                    instance_path: Vec::new(),
                },
                end: None,
                normal: None,
                x_axis: None,
                offset: None,
                radial_angle: None,
                text: None,
                arrow_type: Some(1),
                align_mode: None,
                font: None,
                material: None,
                layer: None,
                flags: DrawFlags::default(),
                attr_dicts: crate::model::Span::EMPTY,
            },
        );

        let model = b.build();
        let mut ir = seed_model_ir(&model);
        let mut losses = Vec::new();
        with_ctx(DecodeDepth::Design, |ctx| {
            emit_notes(ctx, &model, &mut ir, &mut losses).expect("emit_notes succeeds");
        });
        assert_valid(&ir);

        // 4 texts (component text once despite 2 instances) + 3 dimensions * 2 records = 10 PMI.
        assert_eq!(ir.model.pmi.len(), 10);
        // Material binding emitted on screen text (100) and dim (200).
        assert_eq!(ir.model.appearance_bindings.len(), 2);
        // Layer "Notes" receives screen text (100), pushpin (101), and dim presentation (200).
        assert_eq!(ir.model.presentation_layers[0].items.len(), 3);

        // Verify screen text LF normalization and no placement.
        let screen = ir
            .model
            .pmi
            .iter()
            .find(|p| p.id == ids::pmi_id("text", 0, 100))
            .expect("screen text");
        let PmiDefinition::Presentation(sp) = &screen.definition else {
            panic!("expected presentation");
        };
        assert_eq!(sp.text.as_deref(), Some("Screen\nnote"));
        assert!(sp.placement.is_none());

        // Verify pushpin leader length (10 in = 254 mm) and hidden flag.
        let pin = ir
            .model
            .pmi
            .iter()
            .find(|p| p.id == ids::pmi_id("text", 0, 101))
            .expect("pushpin text");
        assert_eq!(pin.visible, Some(false));
        let PmiDefinition::Presentation(pp) = &pin.definition else {
            panic!("expected presentation");
        };
        assert!(matches!(
            &pp.form,
            Some(PresentationForm::Leader { path })
                if path.len() == 2 && (path[1].get()[0] - 254.0).abs() < 1e-9
        ));
        let ts = pp.text_style.as_ref().expect("world font style");
        assert!((ts.height.expect("height").get() - 50.8).abs() < 1e-9);

        // Verify linear dim 200 recomputed value (10 in = 254 mm) and mode-1 line_at (0, 50.8 mm).
        let dim_sem = ir
            .model
            .pmi
            .iter()
            .find(|p| p.id == ids::pmi_id("dim-sem", 0, 200))
            .expect("dim sem");
        let PmiDefinition::Dimension(sem) = &dim_sem.definition else {
            panic!("expected dim");
        };
        assert!((sem.literal_nominal().expect("nominal").value.get() - 254.0).abs() < 1e-9);

        let dim_pres = ir
            .model
            .pmi
            .iter()
            .find(|p| p.id == ids::pmi_id("dim-pres", 0, 200))
            .expect("dim pres");
        let PmiDefinition::Presentation(dp) = &dim_pres.definition else {
            panic!("expected presentation");
        };
        assert_eq!(dp.text.as_deref(), Some("Custom 254"));
        let Some(PresentationForm::Dimension(disp)) = &dp.form else {
            panic!("expected dimension display");
        };
        let lat = disp.line_at.expect("line_at").get();
        assert!(lat[0].abs() < 1e-9 && (lat[1] - 50.8).abs() < 1e-9);

        // Verify component dim 201 mode-2 measures along n x x = (0, 1, 0) (101.6 mm) and line_at (-25.4 mm, 0).
        let comp_dim_sem = ir
            .model
            .pmi
            .iter()
            .find(|p| p.id == ids::pmi_id("dim-sem", 50, 201))
            .expect("comp dim sem");
        let PmiDefinition::Dimension(csem) = &comp_dim_sem.definition else {
            panic!("expected dimension");
        };
        assert!((csem.literal_nominal().expect("nominal").value.get() - 101.6).abs() < 1e-9);
        assert!(matches!(
            csem.along,
            Some(MeasuredAlong::Direction(v)) if (v.as_raw()[1] - 1.0).abs() < 1e-9
        ));
        let comp_dim = ir
            .model
            .pmi
            .iter()
            .find(|p| p.id == ids::pmi_id("dim-pres", 50, 201))
            .expect("comp dim");
        let PmiDefinition::Presentation(cdp) = &comp_dim.definition else {
            panic!("expected presentation");
        };
        let Some(PresentationForm::Dimension(cdisp)) = &cdp.form else {
            panic!("expected dimension display");
        };
        let clat = cdisp.line_at.expect("line_at").get();
        assert!((clat[0] + 25.4).abs() < 1e-9 && clat[1].abs() < 1e-9);

        // Verify diameter dim 202 recomputed from arc radius (2 * 5 in = 254 mm).
        let dia = ir
            .model
            .pmi
            .iter()
            .find(|p| p.id == ids::pmi_id("dim-sem", 0, 202))
            .expect("dia dim");
        let PmiDefinition::Dimension(dsem) = &dia.definition else {
            panic!("expected dim");
        };
        assert_eq!(dsem.dimension, PmiDimensionKind::Diameter);
        assert!((dsem.literal_nominal().expect("nominal").value.get() - 254.0).abs() < 1e-9);

        assert!(losses
            .iter()
            .any(|l| SkpLossCode::NoteScreenPlacement.matches(l)));
        assert!(losses
            .iter()
            .any(|l| SkpLossCode::NoteLeaderViewFrame.matches(l)));
        assert!(losses
            .iter()
            .any(|l| SkpLossCode::NoteFontSizeApproximated.matches(l)));
        assert!(losses
            .iter()
            .any(|l| SkpLossCode::DimensionTextOverride.matches(l)));
        assert!(losses
            .iter()
            .any(|l| SkpLossCode::DimensionPlacementUnresolved.matches(l)));
    }

    #[test]
    fn maps_guides_sections_and_non_identity_axes_and_respects_design_scope() {
        let mut b = ModelBuilder::new(SkpFamily::Vff, "26.0.0");
        b.add_guide_line(
            DefIdx::ROOT,
            crate::model::GuideLine {
                entity_id: 400,
                persistent_id: None,
                point: [0.0, 0.0, 0.0],
                direction: [1.0, 0.0, 0.0],
                start_param: -1.0e30,
                end_param: 1.0e30,
                stipple: Some(0xFFFF),
                layer: None,
                flags: DrawFlags::default(),
                attr_dicts: crate::model::Span::EMPTY,
            },
        );
        b.add_guide_point(
            DefIdx::ROOT,
            crate::model::GuidePoint {
                entity_id: 401,
                persistent_id: None,
                position: [1.0, 2.0, 3.0],
                from_position: Some([1.0, 2.0, 0.0]),
                display_as_line: true,
                layer: None,
                flags: DrawFlags::default(),
                attr_dicts: crate::model::Span::EMPTY,
            },
        );
        b.add_section_plane(
            DefIdx::ROOT,
            crate::model::SectionPlane {
                entity_id: 402,
                persistent_id: None,
                plane: [0.0, 0.0, 1.0, -10.0],
                name: Some("Section A".to_owned()),
                symbol: Some("A".to_owned()),
                active: true,
                layer: None,
                flags: DrawFlags::default(),
                attr_dicts: crate::model::Span::EMPTY,
            },
        );
        let mut model = b.build();
        model.axes = Some(Axes {
            origin: [1.0, 0.0, 0.0],
            x: [0.0, 1.0, 0.0],
            y: [-1.0, 0.0, 0.0],
            z: [0.0, 0.0, 1.0],
        });

        let mut ir = seed_model_ir(&model);
        let mut losses = Vec::new();
        with_ctx(DecodeDepth::Design, |ctx| {
            emit_notes(ctx, &model, &mut ir, &mut losses).expect("emit_notes succeeds");
        });
        assert_valid(&ir);
        assert_eq!(ir.design.features.len(), 4);
        assert!(ir.design.features.iter().any(|f| matches!(
            &f.definition.operation,
            FeatureOperation::Datum(d) if matches!(&d.element, DatumElement::Frame(_))
        )));
        assert!(ir.design.features.iter().any(|f| matches!(
            &f.definition.operation,
            FeatureOperation::Datum(d) if matches!(&d.element, DatumElement::Axis(_))
        )));
        assert!(ir.design.features.iter().any(|f| matches!(
            &f.definition.operation,
            FeatureOperation::Datum(d) if matches!(&d.element, DatumElement::Points(_))
        )));
        let sec = ir
            .design
            .features
            .iter()
            .find(|f| f.name.as_deref() == Some("Section A"))
            .expect("section plane");
        let FeatureOperation::Datum(sec_datum) = &sec.definition.operation else {
            panic!("expected datum");
        };
        let DatumElement::Plane(plane) = &sec_datum.element else {
            panic!("expected plane");
        };
        let z = plane
            .resolved
            .as_ref()
            .expect("resolved plane")
            .origin
            .get()
            .z;
        assert!((z - 254.0).abs() < 1e-9);

        // When Design class is excluded, no design records are emitted and loss is noted.
        let mut model_only = seed_model_ir(&model);
        let mut losses2 = Vec::new();
        with_ctx(DecodeDepth::Geometry, |ctx| {
            emit_notes(ctx, &model, &mut model_only, &mut losses2).expect("emit_notes succeeds");
        });
        assert!(model_only.design.features.is_empty());
        assert!(losses2
            .iter()
            .any(|l| SkpLossCode::GuideDesignExcluded.matches(l)));
    }

    #[test]
    fn resolves_instance_paths_vertex_anchors_and_isolates_bad_records() {
        let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.0");
        let comp = b.add_definition(10, DefinitionKind::Component, "Part");
        let v_local = b.add_vertex(comp, 11, [2.0, 0.0, 0.0]);
        let _inst = b.add_instance(
            DefIdx::ROOT,
            12,
            InstanceKind::Component,
            comp,
            SkpTransform {
                translation: [8.0, 0.0, 0.0],
                ..SkpTransform::identity()
            },
            (None, None, None),
        );
        // Linear dim in root from (0,0,0) to vertex (2,0,0) placed at +8 along X => 10 in = 254 mm.
        b.add_dimension(
            DefIdx::ROOT,
            Dimension {
                entity_id: 20,
                persistent_id: None,
                kind: DimensionKind::Linear,
                start: DimConnection {
                    point: [0.0, 0.0, 0.0],
                    target_entity_id: None,
                    vertex_entity_id: None,
                    instance_path: Vec::new(),
                },
                end: Some(DimConnection {
                    point: [0.0, 0.0, 0.0],
                    target_entity_id: None,
                    vertex_entity_id: Some(11),
                    instance_path: vec![12],
                }),
                normal: Some([0.0, 0.0, 1.0]),
                x_axis: Some([1.0, 0.0, 0.0]),
                offset: Some(1.0),
                radial_angle: None,
                text: None,
                arrow_type: None,
                align_mode: Some(0),
                font: None,
                material: None,
                layer: None,
                flags: DrawFlags::default(),
                attr_dicts: crate::model::Span::EMPTY,
            },
        );
        // Unsupported dimension kind is reported without aborting siblings.
        b.add_dimension(
            DefIdx::ROOT,
            Dimension {
                entity_id: 21,
                persistent_id: None,
                kind: DimensionKind::Unknown(99),
                start: DimConnection {
                    point: [0.0, 0.0, 0.0],
                    target_entity_id: None,
                    vertex_entity_id: None,
                    instance_path: Vec::new(),
                },
                end: None,
                normal: None,
                x_axis: None,
                offset: None,
                radial_angle: None,
                text: None,
                arrow_type: None,
                align_mode: None,
                font: None,
                material: None,
                layer: None,
                flags: DrawFlags::default(),
                attr_dicts: crate::model::Span::EMPTY,
            },
        );
        // Text attached to a vertex not emitted into ir.geometry still resolves its anchor position.
        b.add_text(
            comp,
            Text {
                entity_id: 22,
                persistent_id: None,
                body: "AtVertex".to_owned(),
                anchor: [0.0, 0.0, 0.0],
                vector: [0.0, 0.0, 0.0],
                up: None,
                attached_entity_id: Some(11),
                font: None,
                arrow_type: None,
                leader_type: Some(2),
                has_leader: false,
                screen_position: None,
                material: None,
                layer: None,
                flags: DrawFlags::default(),
                attr_dicts: crate::model::Span::EMPTY,
            },
        );
        // Duplicate entity id and left-handed axes are isolated cleanly.
        b.add_guide_line(
            DefIdx::ROOT,
            crate::model::GuideLine {
                entity_id: 30,
                persistent_id: None,
                point: [0.0, 0.0, 0.0],
                direction: [1.0, 0.0, 0.0],
                start_param: 0.0,
                end_param: 5.0,
                stipple: None,
                layer: None,
                flags: DrawFlags::default(),
                attr_dicts: crate::model::Span::EMPTY,
            },
        );
        b.add_guide_line(
            DefIdx::ROOT,
            crate::model::GuideLine {
                entity_id: 30,
                persistent_id: None,
                point: [0.0, 0.0, 0.0],
                direction: [0.0, 1.0, 0.0],
                start_param: 0.0,
                end_param: 5.0,
                stipple: None,
                layer: None,
                flags: DrawFlags::default(),
                attr_dicts: crate::model::Span::EMPTY,
            },
        );
        let _ = v_local;
        let mut model = b.build();
        model.axes = Some(Axes {
            origin: [0.0, 0.0, 0.0],
            x: [1.0, 0.0, 0.0],
            y: [0.0, -1.0, 0.0],
            z: [0.0, 0.0, 1.0],
        });

        let mut ir = seed_model_ir(&model);
        let mut losses = Vec::new();
        with_ctx(DecodeDepth::Design, |ctx| {
            emit_notes(ctx, &model, &mut ir, &mut losses).expect("emit_notes succeeds");
        });
        assert_valid(&ir);

        let sem = ir
            .model
            .pmi
            .iter()
            .find(|p| p.id == ids::pmi_id("dim-sem", 0, 20))
            .expect("dim 20 sem");
        let PmiDefinition::Dimension(d) = &sem.definition else {
            panic!("expected dimension");
        };
        assert!((d.literal_nominal().expect("nominal").value.get() - 254.0).abs() < 1e-9);
        assert!(losses
            .iter()
            .any(|l| SkpLossCode::DimensionOffsetUnresolved.matches(l)));
        assert!(losses
            .iter()
            .any(|l| SkpLossCode::DimensionUnsupported.matches(l)));
        assert!(losses
            .iter()
            .any(|l| SkpLossCode::NoteTargetUnresolved.matches(l)));
        assert!(losses
            .iter()
            .any(|l| SkpLossCode::GuideUnresolved.matches(l)));
        // Bounded guide line emitted once despite duplicate entity_id; left-handed axes dropped.
        assert_eq!(ir.design.features.len(), 1);
    }

    #[test]
    fn respects_entity_budget_limit() {
        let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.0");
        for i in 0..5_u64 {
            b.add_text(
                DefIdx::ROOT,
                Text {
                    entity_id: 500 + i,
                    persistent_id: None,
                    body: "Budget".to_owned(),
                    anchor: [0.0, 0.0, 0.0],
                    vector: [0.0, 0.0, 0.0],
                    up: None,
                    attached_entity_id: None,
                    font: None,
                    arrow_type: None,
                    leader_type: Some(2),
                    has_leader: false,
                    screen_position: None,
                    material: None,
                    layer: None,
                    flags: DrawFlags::default(),
                    attr_dicts: crate::model::Span::EMPTY,
                },
            );
        }
        let model = b.build();
        let mut ir = seed_model_ir(&model);
        let mut losses = Vec::new();
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = 2;
        let bytes = [0_u8; 0];
        let (ctx, _view) =
            DecodeContext::from_root_bytes_at(&bytes, &arena, &policy, DecodeDepth::Design)
                .expect("context");
        let err = emit_notes(&ctx, &model, &mut ir, &mut losses).expect_err("budget exceeded");
        assert!(matches!(err, CodecError::ResourceLimit(_)));
    }

    #[test]
    fn reconciles_child_and_diamond_datum_scopes_without_overlap() {
        use cadmpeg_ir::topology::{Body, BodyKind};

        let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.0");
        let sib_a = b.add_definition(10, DefinitionKind::Component, "SibA");
        let sib_b = b.add_definition(20, DefinitionKind::Component, "SibB");
        let shared = b.add_definition(30, DefinitionKind::Component, "Shared");
        b.add_instance(
            DefIdx::ROOT,
            100,
            InstanceKind::Component,
            sib_a,
            SkpTransform::identity(),
            (None, None, None),
        );
        b.add_instance(
            DefIdx::ROOT,
            101,
            InstanceKind::Component,
            sib_b,
            SkpTransform::identity(),
            (None, None, None),
        );
        b.add_instance(
            sib_a,
            102,
            InstanceKind::Component,
            shared,
            SkpTransform::identity(),
            (None, None, None),
        );
        b.add_instance(
            sib_b,
            103,
            InstanceKind::Component,
            shared,
            SkpTransform::identity(),
            (None, None, None),
        );
        for (def_idx, eid) in [(DefIdx::ROOT, 200_u64), (sib_a, 201), (sib_b, 202)] {
            b.add_guide_point(
                def_idx,
                GuidePoint {
                    entity_id: eid,
                    persistent_id: None,
                    position: [0.0, 0.0, 0.0],
                    from_position: None,
                    display_as_line: false,
                    layer: None,
                    flags: DrawFlags::default(),
                    attr_dicts: crate::model::Span::EMPTY,
                },
            );
        }
        let model = b.build();
        let mut ir = seed_model_ir(&model);
        // Wire the diamond occurrence graph matching structure::apply_structure.
        for (owner_key, inst_eid, proto_key) in [
            (0_u64, 100_u64, 10_u64),
            (0, 101, 20),
            (10, 102, 30),
            (20, 103, 30),
        ] {
            let oid = ids::occurrence_id(owner_key, inst_eid);
            let owner_id = if owner_key == 0 {
                ids::root_definition_id()
            } else {
                ids::definition_id(owner_key)
            };
            ir.model
                .occurrences
                .push(cadmpeg_ir::products::Occurrence::new(
                    oid.clone(),
                    ids::definition_id(proto_key),
                    None,
                ));
            if let Some(pd) = ir
                .model
                .product_definitions
                .iter_mut()
                .find(|pd| pd.id == owner_id)
            {
                pd.occurrences.push(oid);
            }
        }
        // Attach one body to each definition (root, sib_a, sib_b, shared).
        for (pd_idx, (def_key, part_key)) in [(0_u64, 1_u64), (10, 2), (20, 3), (30, 4)]
            .into_iter()
            .enumerate()
        {
            let bid = ids::body_id(def_key, part_key);
            ir.geometry
                .bodies
                .push(Body::new(bid.clone(), BodyKind::Sheet));
            let target_id = if pd_idx == 0 {
                ids::root_definition_id()
            } else {
                ids::definition_id(def_key)
            };
            if let Some(pd) = ir
                .model
                .product_definitions
                .iter_mut()
                .find(|pd| pd.id == target_id)
            {
                pd.bodies.push(bid);
            }
        }
        let mut losses = Vec::new();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let bytes = [0_u8; 0];
        let (ctx, _view) =
            DecodeContext::from_root_bytes_at(&bytes, &arena, &policy, DecodeDepth::Design)
                .expect("context");
        emit_notes(&ctx, &model, &mut ir, &mut losses).expect("emit notes");

        let root_scope = ir
            .design
            .scopes
            .iter()
            .find(|s| s.definition == ids::root_definition_id())
            .expect("root scope");
        assert_eq!(root_scope.unproduced.len(), 1);
        assert!(root_scope.unproduced.contains(&ids::body_id(0, 1)));
        let shared_scope = ir
            .design
            .scopes
            .iter()
            .find(|s| s.definition == ids::definition_id(30))
            .expect("shared diamond child gets its own scope");
        assert_eq!(shared_scope.unproduced.len(), 1);
        assert!(shared_scope.unproduced.contains(&ids::body_id(30, 4)));
        assert_eq!(
            shared_scope.unstated,
            Some(cadmpeg_ir::topology::Unstated::Members)
        );
    }
}
