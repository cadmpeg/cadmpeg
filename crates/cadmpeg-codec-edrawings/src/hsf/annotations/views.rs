// SPDX-License-Identifier: Apache-2.0
//! Projection of verified HOOPS camera records (`}`/`>`) and annotation view
//! segments (`annotviews/anvw_*` with optional child `pzmatrix`) into neutral
//! CADIR [`DrawingDefinition::View`] records.
//!
//! Every projection fails closed when projection flags, frame vectors, matrix
//! orthogonality, or unit-scaled coordinates cannot be validated cleanly.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::drawings::{Drawing, DrawingDefinition, ScaleFrom, View};
use cadmpeg_ir::ids::{DrawingId, IdentityKey, PmiId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::pmi::PmiTarget;
use cadmpeg_ir::scalar::{
    FinitePoint3, Length, NonzeroVector, PositiveLength, PositiveReal, UnitVector3,
};

use super::super::structure::{column_transform, first_segment_matrix, RIGID_MATRIX_TOL};
use super::super::tree::{for_each_option, latin1, Segment, SegmentId, SegmentTree};
use super::super::walk::{Camera, Record};

const MIN_VEC_LEN: f64 = 1.0e-9;
const MIN_SIN_ANGLE: f64 = 1.0e-6;
const NORMAL_MATRIX_DOT_TOL: f64 = 0.999;
const PZ_TOL: f64 = 1.0e-6;

/// Result of attempting to project a camera record.
pub(super) struct ProjectedView {
    pub(super) drawing: Drawing,
    pub(super) assumed_encoding: usize,
    pub(super) annot_view_id: Option<String>,
    pub(super) absorbed_pz: Option<SegmentId>,
    pub(super) extra_matrices: usize,
}

fn drawing_id(kind: &str, index: usize) -> DrawingId {
    DrawingId::compose(
        &cadmpeg_ir::identity_namespace!("edrawings", "model", "drawing"),
        IdentityKey::encode_segment(&format!("{kind}-{index}")),
    )
}

fn insert_length(settings: &mut NativeOptions, key: &str, value_mm: f64) {
    if let (Ok(name), Some(len)) = (
        CodecName::try_from(key.to_owned()),
        PositiveLength::new(value_mm),
    ) {
        settings.insert(
            name,
            NativeOption::Length(Dimension::Literal(Length::from(len))),
        );
    }
}

fn insert_bool(settings: &mut NativeOptions, key: &str, value: bool) {
    if let Ok(name) = CodecName::try_from(key.to_owned()) {
        settings.insert(name, NativeOption::Bool(Dimension::Literal(value)));
    }
}

fn insert_text(settings: &mut NativeOptions, key: &str, value: &str) {
    if let (Ok(name), Some(text)) = (
        CodecName::try_from(key.to_owned()),
        NonBlankString::new(value.to_owned()),
    ) {
        settings.insert(name, NativeOption::Text(Dimension::Literal(text)));
    }
}

fn finite_vec3(v: [f32; 3]) -> Option<Vector3> {
    let [x, y, z] = v.map(f64::from);
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some(Vector3::new(x, y, z))
}

fn decode_camera_name(bytes: &[u8]) -> (Option<String>, usize) {
    if bytes.is_empty() {
        return (None, 0);
    }
    let (decoded, assumed) = match std::str::from_utf8(bytes) {
        Ok(text) => (text.to_owned(), 0),
        Err(_) => (latin1(bytes), 1),
    };
    let trimmed = decoded.trim();
    if trimmed.is_empty() {
        (None, 0)
    } else {
        (Some(trimmed.to_owned()), assumed)
    }
}

/// Projects an orthographic HOOPS camera record (`projection == 0x00`) into a
/// neutral [`DrawingDefinition::View`].
///
/// Returns `None` for non-orthographic projection flags, non-finite fields,
/// coincident eye/target, collinear up vector, or non-positive field extents.
pub(super) fn project_camera(
    camera: &Camera<'_>,
    unit_scale: f64,
    index: usize,
) -> Option<ProjectedView> {
    if camera.projection & 0x1f != 0 {
        return None;
    }
    if !unit_scale.is_finite() || unit_scale <= 0.0 {
        return None;
    }
    let eye = finite_vec3(camera.position)?;
    let target = finite_vec3(camera.target)?;
    let up = finite_vec3(camera.up)?;
    let fw = f64::from(camera.field[0]);
    let fh = f64::from(camera.field[1]);
    if !fw.is_finite() || !fh.is_finite() || fw <= 0.0 || fh <= 0.0 {
        return None;
    }
    let field_w_mm = fw * unit_scale;
    let field_h_mm = fh * unit_scale;
    if !field_w_mm.is_finite() || !field_h_mm.is_finite() || field_w_mm <= 0.0 || field_h_mm <= 0.0
    {
        return None;
    }
    let dir_raw = Vector3::new(eye.x - target.x, eye.y - target.y, eye.z - target.z);
    let dir_len = dir_raw.norm();
    let up_len = up.norm();
    if !dir_len.is_finite()
        || !up_len.is_finite()
        || dir_len <= MIN_VEC_LEN
        || up_len <= MIN_VEC_LEN
    {
        return None;
    }
    let x_raw = up.cross(dir_raw);
    let x_len = x_raw.norm();
    if !x_len.is_finite() || x_len <= MIN_SIN_ANGLE * up_len * dir_len {
        return None;
    }
    let dir_unit = UnitVector3::normalized(dir_raw)?;
    let x_unit = UnitVector3::normalized(x_raw)?;
    let direction = NonzeroVector::new((*dir_unit.as_raw()).into())?;
    let x_direction = NonzeroVector::new((*x_unit.as_raw()).into())?;
    let origin = FinitePoint3::new(Point3::new(
        target.x * unit_scale,
        target.y * unit_scale,
        target.z * unit_scale,
    ))?;

    let view = View {
        direction: Some(direction),
        x_direction: Some(x_direction),
        origin: Some(origin),
        ..View::default()
    };
    if view.has_parallel_axes() {
        return None;
    }

    let (name, assumed_encoding) = camera.name.map_or((None, 0), decode_camera_name);
    let mut drawing = Drawing::new(
        drawing_id("camera", index),
        DrawingDefinition::View(Box::new(view)),
    );
    drawing.name = name;
    insert_length(
        &mut drawing.source_settings,
        "edrawings:field_width",
        field_w_mm,
    );
    insert_length(
        &mut drawing.source_settings,
        "edrawings:field_height",
        field_h_mm,
    );
    Some(ProjectedView {
        drawing,
        assumed_encoding,
        annot_view_id: None,
        absorbed_pz: None,
        extra_matrices: 0,
    })
}

fn parse_flag_bool(value: &str) -> Option<bool> {
    match value.trim() {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    }
}

struct PzMatrixData {
    scale: PositiveReal,
    template_width_mm: Option<f64>,
    template_height_mm: Option<f64>,
    extra_matrices: usize,
}

fn parse_pzmatrix(
    tree: &SegmentTree<'_>,
    seg_id: SegmentId,
    unit_scale: f64,
) -> Option<PzMatrixData> {
    let segment = tree.segment(seg_id)?;
    let mut template_width = None;
    let mut template_height = None;
    for record in &segment.records {
        for_each_option(record.kind, |key, value, _| match key {
            "templatewidth" => template_width = value.trim().parse::<f64>().ok(),
            "templateheight" => template_height = value.trim().parse::<f64>().ok(),
            _ => {}
        });
    }
    let (matrix_opt, extra_matrices) = first_segment_matrix(tree, segment).ok()?;
    let matrix = matrix_opt?;
    let [r0, r1, r2, r3, r4, r5, r6, r7, r8, tx, ty, tz] = matrix.map(f64::from);
    if !r0.is_finite() || r0 <= 0.0 {
        return None;
    }
    let tol = PZ_TOL * r0.max(1.0);
    let off_diag_ok = [r1, r2, r3, r5, r6, r7]
        .iter()
        .all(|v| v.is_finite() && v.abs() <= tol);
    let diag_ok = (r4 - r0).abs() <= tol && (r8 - r0).abs() <= tol;
    let trans_ok = [tx, ty, tz]
        .iter()
        .all(|v| v.is_finite() && v.abs() <= PZ_TOL);
    if !off_diag_ok || !diag_ok || !trans_ok {
        return None;
    }
    let scale = PositiveReal::new(r0)?;
    let template_width_mm = template_width
        .filter(|w| w.is_finite() && *w > 0.0)
        .map(|w| w * unit_scale)
        .filter(|w| w.is_finite() && *w > 0.0);
    let template_height_mm = template_height
        .filter(|h| h.is_finite() && *h > 0.0)
        .map(|h| h * unit_scale)
        .filter(|h| h.is_finite() && *h > 0.0);
    Some(PzMatrixData {
        scale,
        template_width_mm,
        template_height_mm,
        extra_matrices,
    })
}

/// Projects an `annotviews/anvw_*` segment (and an optional child `pzmatrix`
/// carrying a pure positive uniform scale) into a neutral
/// [`DrawingDefinition::View`].
///
/// Cross-checks `(normalx, normaly, normalz)` against column 2 of the
/// segment's proper-rigid `%` matrix when both are present, and fails closed
/// when neither is valid or when they disagree.
pub(super) fn project_annot_view(
    tree: &SegmentTree<'_>,
    segment: &Segment<'_>,
    unit_scale: f64,
    index: usize,
) -> Option<ProjectedView> {
    if !unit_scale.is_finite() || unit_scale <= 0.0 {
        return None;
    }
    let mut annot_view_id: Option<String> = None;
    let mut visible: Option<bool> = None;
    let mut current: Option<bool> = None;
    let mut notesarea: Option<bool> = None;
    let mut view_name: Option<String> = None;
    let mut assumed_encoding = 0_usize;
    let mut nx: Option<f64> = None;
    let mut ny: Option<f64> = None;
    let mut nz: Option<f64> = None;
    for record in &segment.records {
        let mut record_assumed = false;
        for_each_option(record.kind, |key, value, assumed| {
            let trimmed = value.trim();
            match key {
                "annot_view_id" if !trimmed.is_empty() => {
                    annot_view_id = Some(trimmed.to_owned());
                }
                "visible" => visible = parse_flag_bool(trimmed).or(visible),
                "current" => current = parse_flag_bool(trimmed).or(current),
                "notesarea" => notesarea = parse_flag_bool(trimmed).or(notesarea),
                "name" if !trimmed.is_empty() && view_name.is_none() => {
                    record_assumed |= assumed && !trimmed.is_ascii();
                    view_name = Some(trimmed.to_owned());
                }
                "normalx" => nx = trimmed.parse::<f64>().ok(),
                "normaly" => ny = trimmed.parse::<f64>().ok(),
                "normalz" => nz = trimmed.parse::<f64>().ok(),
                _ => {}
            }
        });
        if record_assumed {
            assumed_encoding = assumed_encoding.checked_add(1)?;
        }
    }

    let stated_normal = match (nx, ny, nz) {
        (Some(x), Some(y), Some(z)) if x.is_finite() && y.is_finite() && z.is_finite() => {
            UnitVector3::normalized(Vector3::new(x, y, z))
        }
        (None, None, None) => None,
        _ => return None,
    };

    let (matrix_opt, mut extra_matrices) = first_segment_matrix(tree, segment).ok()?;
    let matrix_frame = match matrix_opt {
        Some(m) => {
            let transform = column_transform(&m, 1.0)?;
            transform.nearest_rigid(RIGID_MATRIX_TOL)?;
            let [r0, _r1, _r2, r3, _r4, _r5, r6, _r7, _r8, tx, ty, tz] = m.map(f64::from);
            let [_, _, col2_x, _, _, col2_y, _, _, col2_z, _, _, _] = m.map(f64::from);
            let col0 = UnitVector3::normalized(Vector3::new(r0, r3, r6))?;
            let col2 = UnitVector3::normalized(Vector3::new(col2_x, col2_y, col2_z))?;
            let origin = FinitePoint3::new(Point3::new(
                tx * unit_scale,
                ty * unit_scale,
                tz * unit_scale,
            ))?;
            Some((col0, col2, origin))
        }
        None => None,
    };

    let (direction, x_direction, origin) = match (stated_normal, matrix_frame) {
        (Some(normal), Some((col0, col2, origin))) => {
            if normal.as_raw().dot(*col2.as_raw()) < NORMAL_MATRIX_DOT_TOL {
                return None;
            }
            (
                NonzeroVector::new((*normal.as_raw()).into())?,
                Some(NonzeroVector::new((*col0.as_raw()).into())?),
                Some(origin),
            )
        }
        (Some(normal), None) => (NonzeroVector::new((*normal.as_raw()).into())?, None, None),
        (None, Some((col0, col2, origin))) => (
            NonzeroVector::new((*col2.as_raw()).into())?,
            Some(NonzeroVector::new((*col0.as_raw()).into())?),
            Some(origin),
        ),
        (None, None) => return None,
    };

    let pz_children: Vec<SegmentId> = segment
        .children
        .iter()
        .copied()
        .filter(|&cid| tree.segment(cid).is_some_and(|s| s.name == "pzmatrix"))
        .collect();
    let (scale, scale_from, absorbed_pz, tw, th) = if let [pz_id] = pz_children.as_slice() {
        match parse_pzmatrix(tree, *pz_id, unit_scale) {
            Some(pz) => {
                extra_matrices = extra_matrices.checked_add(pz.extra_matrices)?;
                (
                    Some(pz.scale),
                    Some(ScaleFrom::Own),
                    Some(*pz_id),
                    pz.template_width_mm,
                    pz.template_height_mm,
                )
            }
            None => (None, None, None, None, None),
        }
    } else {
        (None, None, None, None, None)
    };

    let view = View {
        scale,
        scale_from,
        direction: Some(direction),
        x_direction,
        origin,
        ..View::default()
    };
    if view.has_parallel_axes() {
        return None;
    }

    let mut drawing = Drawing::new(
        drawing_id("annot-view", index),
        DrawingDefinition::View(Box::new(view)),
    );
    drawing.name = view_name;
    drawing.visible = visible;
    if let Some(ref id) = annot_view_id {
        insert_text(&mut drawing.source_settings, "edrawings:annot_view_id", id);
    }
    if let Some(flag) = current {
        insert_bool(&mut drawing.source_settings, "edrawings:current", flag);
    }
    if let Some(flag) = notesarea {
        insert_bool(&mut drawing.source_settings, "edrawings:notesarea", flag);
    }
    if let Some(w) = tw {
        insert_length(&mut drawing.source_settings, "edrawings:template_width", w);
    }
    if let Some(h) = th {
        insert_length(&mut drawing.source_settings, "edrawings:template_height", h);
    }

    Some(ProjectedView {
        drawing,
        assumed_encoding,
        annot_view_id,
        absorbed_pz,
        extra_matrices,
    })
}

/// Populates `view.shows` for every projected annotation view from emitted PMI
/// records carrying the matching `edrawings:annot_view_id` native option.
pub(super) fn link_annot_view_pmi(ir: &mut CadIr, pending: &[(usize, String)]) {
    if pending.is_empty() {
        return;
    }
    let key = CodecName::try_from("edrawings:annot_view_id".to_owned());
    let Ok(key) = key else {
        return;
    };
    let mut by_view_id: BTreeMap<String, Vec<PmiId>> = BTreeMap::new();
    for ann in &ir.model.pmi {
        if let Some(val) = ann
            .native_options
            .get(&key)
            .and_then(NativeOption::literal_text)
        {
            by_view_id
                .entry(val.to_owned())
                .or_default()
                .push(ann.id.clone());
        }
    }
    for (drawing_idx, annot_view_id) in pending {
        let Some(pmi_ids) = by_view_id.get(annot_view_id) else {
            continue;
        };
        let Some(drawing) = ir.model.drawings.get_mut(*drawing_idx) else {
            continue;
        };
        if let DrawingDefinition::View(view) = &mut drawing.definition {
            for pmi_id in pmi_ids {
                view.shows.push(
                    PmiTarget::Annotation {
                        annotation: pmi_id.clone(),
                    }
                    .into(),
                );
            }
        }
    }
}

/// Helper used by `annotations.rs` to check `Record::ViewCamera` span safely.
pub(super) fn camera_from_record<'a>(
    tree: &SegmentTree<'a>,
    span: super::super::tree::Span,
) -> Option<Camera<'a>> {
    match tree.parse_record(span)? {
        Record::ViewCamera(camera) => Some(camera),
        _ => None,
    }
}
