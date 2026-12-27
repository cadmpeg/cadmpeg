// SPDX-License-Identifier: Apache-2.0
//! Conversion of `SketchUp` annotations, guides, section planes, axes, model
//! camera, and scenes into neutral CADIR records.
//!
//! Placed image entities (`DefinitionKind::Image` / `InstanceKind::Image`) are
//! owned by `looks` (picture bytes and appearance) and `structure` (product
//! definition and scaled occurrence transform); this module avoids duplicating
//! them.

mod annotations;
mod datums;
mod views;

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::Appearance;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::dimension::Dimension as IrDimension;
use cadmpeg_ir::design::ids::{ContainerId, FeatureId};
use cadmpeg_ir::design::names::{CodecId, CodecName};
use cadmpeg_ir::design::options::{state_option, NativeOption, NativeOptions};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::drawings::DrawingId;
use cadmpeg_ir::ids::{Identity, IdentityKey};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};
use cadmpeg_ir::CadIr;

use crate::ids;
use crate::loss::SkpLossCode;
use crate::model::{DefIdx, LayerIdx, SkpModel};

use annotations::{attach_pmi_to_layers, emit_dimensions, emit_texts};
use datums::emit_datums;
use views::{emit_model_camera, emit_scenes, ViewNativeSummary};

pub(super) const INCHES_TO_MM: f64 = 25.4;
pub(super) const MIN_DIR_NORM: f64 = 1.0e-9;
pub(super) const MIN_ORTH_NORM: f64 = 1.0e-6;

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
        let mut seen_drawings = HashSet::<DrawingId>::new();
        seen_drawings
            .try_reserve(ir.model.drawings.len())
            .map_err(|_| CodecError::Malformed("skp notes drawing set allocation failed".into()))?;
        for existing in &ir.model.drawings {
            seen_drawings.insert(existing.id.clone());
        }
        let mut seen_pmi = HashSet::<String>::new();
        seen_pmi
            .try_reserve(ir.model.pmi.len())
            .map_err(|_| CodecError::Malformed("skp notes pmi set allocation failed".into()))?;
        for existing in &ir.model.pmi {
            seen_pmi.insert(existing.id.as_str().to_owned());
        }
        let mut seen_bindings = HashSet::<String>::new();
        seen_bindings
            .try_reserve(ir.model.appearance_bindings.len())
            .map_err(|_| CodecError::Malformed("skp notes binding set allocation failed".into()))?;
        for existing in &ir.model.appearance_bindings {
            seen_bindings.insert(existing.id.as_str().to_owned());
        }

        let mut view_summary = ViewNativeSummary::default();
        emit_model_camera(
            ctx,
            model,
            ir,
            &mut seen_drawings,
            &mut view_summary,
            losses,
        )?;
        emit_scenes(
            ctx,
            model,
            ir,
            &mut seen_drawings,
            &mut view_summary,
            losses,
        )?;
        view_summary.emit_loss(losses)?;

        let mut layer_pmi: BTreeMap<usize, Vec<PresentationItem>> = BTreeMap::new();
        {
            let state = NotesLookup::new(
                &ir.model.appearances,
                &ir.geometry,
                &ir.model.presentation_layers,
            )?;
            let mut out = EmitCtx {
                ctx,
                model,
                state: &state,
                pmi: &mut ir.model.pmi,
                appearance_bindings: &mut ir.model.appearance_bindings,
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

pub(super) struct EmitCtx<'a, 'b, 'c> {
    pub(super) ctx: &'a DecodeContext<'c>,
    pub(super) model: &'a SkpModel,
    pub(super) state: &'a NotesLookup<'b>,
    pub(super) pmi: &'a mut Vec<cadmpeg_ir::pmi::PmiAnnotation>,
    pub(super) appearance_bindings: &'a mut Vec<cadmpeg_ir::appearance::AppearanceBinding>,
    pub(super) seen_pmi: &'a mut HashSet<String>,
    pub(super) seen_bindings: &'a mut HashSet<String>,
    pub(super) layer_pmi: &'a mut BTreeMap<usize, Vec<PresentationItem>>,
    pub(super) losses: &'a mut Vec<LossNote>,
}

/// Borrowed O(1) lookup tables avoiding string cloning over geometry and layer arenas.
pub(super) struct NotesLookup<'a> {
    pub(super) appearances: HashSet<&'a str>,
    pub(super) vertices: HashSet<&'a str>,
    pub(super) edges: HashSet<&'a str>,
    pub(super) faces: HashSet<&'a str>,
    pub(super) curves: HashSet<&'a str>,
    layers_by_id: HashMap<&'a str, usize>,
    layers_by_name: HashMap<&'a str, usize>,
    layers_by_native: HashMap<&'a str, usize>,
}

fn build_id_set<'a, T>(
    items: &'a [T],
    label: &'static str,
    key: impl Fn(&'a T) -> &'a str,
) -> Result<HashSet<&'a str>, CodecError> {
    let mut set = HashSet::new();
    set.try_reserve(items.len())
        .map_err(|_| CodecError::Malformed(label.to_owned()))?;
    for item in items {
        set.insert(key(item));
    }
    Ok(set)
}

impl<'a> NotesLookup<'a> {
    fn new(
        appearances: &'a [Appearance],
        geometry: &'a Topology,
        presentation_layers: &'a [PresentationLayer],
    ) -> Result<Self, CodecError> {
        let appearances = build_id_set(appearances, "skp notes appearance set alloc", |a| {
            a.id.as_str()
        })?;
        let vertices = build_id_set(&geometry.vertices, "skp notes vertex set alloc", |v| {
            v.id.as_str()
        })?;
        let edges = build_id_set(&geometry.edges, "skp notes edge set alloc", |e| {
            e.id.as_str()
        })?;
        let faces = build_id_set(&geometry.faces, "skp notes face set alloc", |f| {
            f.id.as_str()
        })?;
        let curves = build_id_set(&geometry.curves, "skp notes curve set alloc", |c| {
            c.id.as_str()
        })?;
        let mut layers_by_id = HashMap::new();
        let mut layers_by_name = HashMap::new();
        let mut layers_by_native = HashMap::new();
        layers_by_id
            .try_reserve(presentation_layers.len())
            .map_err(|_| CodecError::Malformed("skp notes layer id map alloc".to_owned()))?;
        layers_by_name
            .try_reserve(presentation_layers.len())
            .map_err(|_| CodecError::Malformed("skp notes layer name map alloc".to_owned()))?;
        for (idx, layer) in presentation_layers.iter().enumerate() {
            layers_by_id.entry(layer.id.as_str()).or_insert(idx);
            layers_by_name.entry(layer.name.as_str()).or_insert(idx);
            if let Some(native_ref) = &layer.native_ref {
                layers_by_native.entry(native_ref.as_str()).or_insert(idx);
            }
        }
        Ok(Self {
            appearances,
            vertices,
            edges,
            faces,
            curves,
            layers_by_id,
            layers_by_name,
            layers_by_native,
        })
    }

    pub(super) fn layer_slot(&self, model: &SkpModel, layer_idx: LayerIdx) -> Option<usize> {
        let layer = model.layers.get(layer_idx.index())?;
        let key = if layer.entity_id != 0 {
            format!("t{}", layer.entity_id)
        } else {
            format!("ti{}", layer_idx.index())
        };
        // Mirrors `structure`'s tag layer identity until `ids.rs` exposes a shared helper.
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
        self.layers_by_name.get(layer.name.as_str()).copied()
    }
}

/// Composes the model camera drawing identity (candidate for `ids.rs`).
pub(super) fn model_camera_drawing_id() -> DrawingId {
    DrawingId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "model", "drawing"),
        cadmpeg_ir::identity_key!("camera"),
    )
}

/// Composes a datum container identity (candidate for `ids.rs`).
pub(super) fn datum_container_id(def_key: u64) -> Option<ContainerId> {
    let key = IdentityKey::encode_key_text(&format!("notes-datums-d{def_key}"));
    let raw = Identity::compose(
        &cadmpeg_ir::identity_namespace!("skp", "note", "container"),
        key,
    );
    ContainerId::mint(raw.as_str()).ok()
}

/// Composes a datum feature identity (candidate for `ids.rs`).
pub(super) fn datum_feature_id(kind: &str, def_key: u64, entity_id: u64) -> FeatureId {
    let key = IdentityKey::encode_key_text(&format!("{kind}-d{def_key}-e{entity_id}"));
    FeatureId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "note", "feature"),
        key,
    )
}

pub(super) fn skp_key(name: &str) -> Option<CodecName> {
    let codec = CodecId::new("skp")?;
    CodecName::new(&codec, name)
}

fn set_opt(settings: &mut NativeOptions, key: &str, value: NativeOption) {
    if let Some(name) = skp_key(key) {
        // discarded-value: each setting key is written once per record
        let _ = state_option(settings, name, value);
    }
}

pub(super) fn set_text(settings: &mut NativeOptions, key: &str, value: &str) {
    set_opt(settings, key, NativeOption::text(value));
}

pub(super) fn set_bool(settings: &mut NativeOptions, key: &str, value: bool) {
    set_opt(
        settings,
        key,
        NativeOption::Bool(IrDimension::Literal(value)),
    );
}

pub(super) fn set_int(settings: &mut NativeOptions, key: &str, value: i64) {
    set_opt(
        settings,
        key,
        NativeOption::Integer(IrDimension::Literal(value)),
    );
}

pub(super) fn set_real(settings: &mut NativeOptions, key: &str, value: f64) {
    if let Some(real) = FiniteReal::new(value) {
        set_opt(
            settings,
            key,
            NativeOption::Real(IrDimension::Literal(real)),
        );
    }
}

pub(super) fn set_reals(settings: &mut NativeOptions, key: &str, values: &[f64]) {
    let items: Vec<NativeOption> = values
        .iter()
        .copied()
        .filter_map(FiniteReal::new)
        .map(|v| NativeOption::Real(IrDimension::Literal(v)))
        .collect();
    if items.len() == values.len() {
        set_opt(settings, key, NativeOption::List(items));
    }
}

pub(super) fn set_ints(settings: &mut NativeOptions, key: &str, values: &[u64]) {
    let items: Vec<NativeOption> = values
        .iter()
        .filter_map(|&v| i64::try_from(v).ok())
        .map(|v| NativeOption::Integer(IrDimension::Literal(v)))
        .collect();
    if items.len() == values.len() {
        set_opt(settings, key, NativeOption::List(items));
    }
}

pub(super) fn set_texts(settings: &mut NativeOptions, key: &str, values: &[String]) {
    let items: Vec<NativeOption> = values
        .iter()
        .map(|s| NativeOption::text(s.as_str()))
        .collect();
    set_opt(settings, key, NativeOption::List(items));
}

pub(super) fn set_point_mm(settings: &mut NativeOptions, key: &str, pt_mm: [f64; 3]) {
    if let Some(point) = FinitePoint3::new(Point3::new(pt_mm[0], pt_mm[1], pt_mm[2])) {
        set_opt(settings, key, NativeOption::Point(point));
    }
}

/// Estimates the retained memory cost of a `NativeOptions` map so emitted
/// views, annotations, and datums charge retained bytes once.
pub(super) fn charge_retained_options(
    ctx: &DecodeContext<'_>,
    base_bytes: u64,
    extra_text_bytes: u64,
    settings: &NativeOptions,
    op: &'static str,
) -> Result<(), CodecError> {
    let opt_bytes = settings.iter().try_fold(0_u64, |acc, (k, v)| {
        let val_bytes = estimate_option_bytes(v)?;
        acc.checked_add(u64_from_index(k.as_str().len()))
            .and_then(|n| n.checked_add(val_bytes))
            .and_then(|n| n.checked_add(24))
            .ok_or_else(|| CodecError::Malformed("skp notes retained size overflow".to_owned()))
    })?;
    let total = base_bytes
        .checked_add(extra_text_bytes)
        .and_then(|n| n.checked_add(opt_bytes))
        .ok_or_else(|| CodecError::Malformed("skp notes retained size overflow".to_owned()))?;
    ctx.retain_bytes(total, op)
}

fn estimate_option_bytes(opt: &NativeOption) -> Result<u64, CodecError> {
    let mut stack = vec![opt];
    let mut total = 0_u64;
    while let Some(cur) = stack.pop() {
        let add = match cur {
            NativeOption::Bool(_) => 1,
            NativeOption::Integer(_) => 8,
            NativeOption::Real(_) => 8,
            NativeOption::Point(_) => 24,
            NativeOption::Text(IrDimension::Literal(s)) => u64_from_index(s.as_str().len()),
            NativeOption::Blank(b) => u64_from_index(b.as_str().len()),
            NativeOption::List(items) => {
                for item in items {
                    stack.push(item);
                }
                16
            }
            _ => 16,
        };
        total = total
            .checked_add(add)
            .ok_or_else(|| CodecError::Malformed("skp notes option size overflow".to_owned()))?;
    }
    Ok(total)
}

pub(super) fn normalize_lf(input: &str) -> String {
    if !input.contains('\r') {
        return input.to_owned();
    }
    input.replace("\r\n", "\n").replace('\r', "\n")
}

pub(super) fn vec3_finite(v: [f64; 3]) -> bool {
    v[0].is_finite() && v[1].is_finite() && v[2].is_finite()
}

pub(super) fn vec3_scale(v: [f64; 3], s: f64) -> [f64; 3] {
    [v[0] * s, v[1] * s, v[2] * s]
}

pub(super) fn point_mm(p_in: [f64; 3]) -> Option<FinitePoint3> {
    if !vec3_finite(p_in) {
        return None;
    }
    FinitePoint3::new(Point3::new(
        p_in[0] * INCHES_TO_MM,
        p_in[1] * INCHES_TO_MM,
        p_in[2] * INCHES_TO_MM,
    ))
}

pub(super) fn vector3_from(v: [f64; 3]) -> Option<Vector3> {
    vec3_finite(v).then(|| Vector3::new(v[0], v[1], v[2]))
}

pub(super) fn unit3(v: [f64; 3]) -> Option<Vector3> {
    let raw = vector3_from(v)?;
    (raw.norm() > MIN_DIR_NORM).then(|| raw.unit()).flatten()
}

fn finish_frame(origin: FinitePoint3, z: Vector3, x: Vector3) -> Option<FrameValue> {
    let z_unit = UnitVector3::normalized(z)?;
    let x_unit = UnitVector3::normalized(x)?;
    FrameValue::from_axes(origin, z_unit, x_unit)
}

pub(super) fn frame_from_z_and_x(
    origin: FinitePoint3,
    z_raw: Vector3,
    x_raw: Vector3,
) -> Option<FrameValue> {
    if z_raw.norm() <= MIN_DIR_NORM || x_raw.norm() <= MIN_DIR_NORM {
        return None;
    }
    let z = z_raw.unit()?;
    let x_given = x_raw.unit()?;
    let across = x_given - z.scale(z.dot(x_given));
    if across.norm() <= MIN_ORTH_NORM {
        return None;
    }
    finish_frame(origin, z, across.unit()?)
}

pub(super) fn frame_from_x_hint(origin: FinitePoint3, x_raw: Vector3) -> Option<FrameValue> {
    let x = (x_raw.norm() > MIN_DIR_NORM)
        .then(|| x_raw.unit())
        .flatten()?;
    let hint = if x.dot(Vector3::new(0.0, 0.0, 1.0)).abs() > 0.9 {
        Vector3::new(0.0, 1.0, 0.0)
    } else {
        Vector3::new(0.0, 0.0, 1.0)
    };
    finish_frame(origin, x.cross(hint).unit()?, x)
}

pub(super) fn frame_from_z_hint(origin: FinitePoint3, z_raw: Vector3) -> Option<FrameValue> {
    let z = (z_raw.norm() > MIN_DIR_NORM)
        .then(|| z_raw.unit())
        .flatten()?;
    let hint = if z.dot(Vector3::new(0.0, 0.0, 1.0)).abs() > 0.9 {
        Vector3::new(1.0, 0.0, 0.0)
    } else {
        Vector3::new(0.0, 0.0, 1.0)
    };
    finish_frame(origin, z, hint.cross(z).unit()?)
}

#[cfg(test)]
mod tests;
