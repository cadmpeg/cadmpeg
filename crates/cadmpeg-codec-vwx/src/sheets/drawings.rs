// SPDX-License-Identifier: Apache-2.0
//! Projection of Vectorworks sheet layers (`type 31`, `layer_type == 2`) and
//! viewports (`type 122`) into CADIR [`Drawing`] records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{utf16le_units, DecodeContext, View as ByteView, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::{CodecId, CodecName};
use cadmpeg_ir::design::options::{state_option, NativeOption, NativeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::drawings::{
    Drawing, DrawingCurve, DrawingDefinition, Placed, ScaleFrom, Sheet, View,
};
use cadmpeg_ir::ids::DrawingId;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::pmi::Placement;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, PositiveReal};
use cadmpeg_ir::scalar::{FiniteVector, NonzeroVector};
use cadmpeg_ir::transform::Transform;

use crate::curves::{self, Shape2d};
use crate::loss::VwxLossCode;
use crate::records::{kind, RecordTree};
use crate::tables::{DocumentTables, LayerKind, Visibility};

use super::offsets::{
    decode_utf16le_cstr_printable, is_orthonormal, matrix3_at, viewport_layout, BBox2,
};

const TAG_ANNO_REV: [u8; 4] = *b"onna";
const TAG_ANNM_REV: [u8; 4] = *b"mnna";
const TAG_CROP_REV: [u8; 4] = *b"porc";
const TAG_CACH_REV: [u8; 4] = *b"hcac";
const TAG_SECT_REV: [u8; 4] = *b"hcsc";
const MIN_AXIS_CROSS_NORM: f64 = 1.0e-6;
const MIN_ROTATION_RAD: f64 = 1.0e-12;

/// Cross-module drawing context returned for annotation placement.
#[derive(Debug, Default)]
pub(super) struct DrawingsIndex {
    /// Maps a sheet layer record index to its emitted CADIR [`DrawingId`].
    pub(super) sheet_by_layer_record: BTreeMap<u32, DrawingId>,
    /// Maps a viewport record index to its emitted CADIR [`DrawingId`].
    pub(super) viewport_by_record: BTreeMap<u32, DrawingId>,
    /// Maps a viewport annotation group record index (`anno`) to its owning
    /// viewport [`DrawingId`].
    pub(super) viewport_by_anno_group: BTreeMap<u32, DrawingId>,
    /// Maps a viewport `annm` group record index to its owning viewport [`DrawingId`].
    pub(super) viewport_by_annm_group: BTreeMap<u32, DrawingId>,
}

fn vwx_key(name: &str) -> Option<CodecName> {
    let codec = CodecId::new("vwx")?;
    CodecName::new(&codec, name)
}

fn set_text_setting(settings: &mut NativeOptions, key: &str, value: &str) {
    if let Some(name) = vwx_key(key) {
        // discarded-value: each setting key is written once per drawing record
        let _ = state_option(settings, name, NativeOption::text(value));
    }
}

fn set_int_setting(settings: &mut NativeOptions, key: &str, value: i64) {
    if let Some(name) = vwx_key(key) {
        // discarded-value: each setting key is written once per drawing record
        let _ = state_option(
            settings,
            name,
            NativeOption::Integer(Dimension::Literal(value)),
        );
    }
}

fn set_real_setting(settings: &mut NativeOptions, key: &str, value: f64) {
    if let (Some(name), Some(real)) = (vwx_key(key), FiniteReal::new(value)) {
        // discarded-value: each setting key is written once per drawing record
        let _ = state_option(settings, name, NativeOption::Real(Dimension::Literal(real)));
    }
}

fn set_bbox_setting(settings: &mut NativeOptions, key: &str, bbox: BBox2) {
    let coords = [bbox.left, bbox.bottom, bbox.right, bbox.top];
    let items: Vec<NativeOption> = coords
        .into_iter()
        .filter_map(FiniteReal::new)
        .map(|v| NativeOption::Real(Dimension::Literal(v)))
        .collect();
    if items.len() == 4 {
        if let Some(name) = vwx_key(key) {
            // discarded-value: each setting key is written once per drawing record
            let _ = state_option(settings, name, NativeOption::List(items));
        }
    }
}

fn format_vis_i16(code: i16) -> &'static str {
    match code {
        0 => "visible",
        -1 => "invisible",
        2 => "grayed",
        _ => "unknown",
    }
}

fn visibility_label(vis: Visibility) -> (&'static str, Option<bool>) {
    match vis {
        Visibility::Visible => ("visible", Some(true)),
        Visibility::Invisible => ("invisible", Some(false)),
        Visibility::Greyed => ("greyed", Some(true)),
        Visibility::Unknown(_) => ("unknown", None),
    }
}

fn sheet_drawing_id(ref_num: u32, record_index: u32) -> Option<DrawingId> {
    let raw = if ref_num != 0 {
        format!("vwx:drawing:sheet#{ref_num}")
    } else {
        format!("vwx:drawing:sheet_rec#{record_index}")
    };
    DrawingId::mint(raw).ok()
}

fn viewport_drawing_id(ref_num: u32, record_index: u32) -> Option<DrawingId> {
    let raw = if ref_num != 0 {
        format!("vwx:drawing:viewport#{ref_num}")
    } else {
        format!("vwx:drawing:viewport_rec#{record_index}")
    };
    DrawingId::mint(raw).ok()
}

pub(super) fn placement_for_record(
    tree: &RecordTree<'_>,
    tables: &DocumentTables,
    drawings: &DrawingsIndex,
    rec_idx: u32,
    at: Option<FiniteVector<2>>,
    rotation: Option<Angle>,
) -> (Placement, f64) {
    let mut cur = tree.parent(rec_idx);
    while let Some(anc) = cur {
        if let Some(vp_id) = drawings
            .viewport_by_anno_group
            .get(&anc)
            .or_else(|| drawings.viewport_by_annm_group.get(&anc))
            .or_else(|| drawings.viewport_by_record.get(&anc))
        {
            return (
                Placement::Drawing {
                    on: vp_id.clone(),
                    at,
                    rotation,
                },
                1.0,
            );
        }
        if let Some(sheet_id) = drawings.sheet_by_layer_record.get(&anc) {
            return (
                Placement::Drawing {
                    on: sheet_id.clone(),
                    at,
                    rotation,
                },
                1.0,
            );
        }
        cur = tree.parent(anc);
    }
    let layer_scale = tree
        .layer_of(rec_idx)
        .and_then(|layer_idx| tables.layers.iter().find(|l| l.record_index == layer_idx))
        .filter(|l| l.kind == LayerKind::Design && l.scale.is_finite() && l.scale > 0.0)
        .map_or(1.0, |l| l.scale);
    (
        Placement::Plane {
            plane: Transform::identity(),
            at,
            rotation,
        },
        layer_scale,
    )
}

/// Convert the viewport's `world_to_view` orthonormal 3x3 matrix `vm` into
/// CADIR `(direction, x_direction)`.
///
/// The matrix maps model vectors to view vectors, so its transposed columns
/// give model-space right (`x_direction`), up (`y`), and view-to-viewer
/// (`direction = col2 = x x y`).
pub(super) fn viewport_axes_from_matrix(
    vm: [f64; 9],
) -> Option<(NonzeroVector<3>, NonzeroVector<3>)> {
    if !is_orthonormal(vm) {
        return None;
    }
    let x_raw = [vm[0], vm[3], vm[6]];
    let z_raw = [vm[2], vm[5], vm[8]];
    let x_dir = NonzeroVector::new(x_raw)?;
    let dir = NonzeroVector::new(z_raw)?;
    let cross = [
        z_raw[1] * x_raw[2] - z_raw[2] * x_raw[1],
        z_raw[2] * x_raw[0] - z_raw[0] * x_raw[2],
        z_raw[0] * x_raw[1] - z_raw[1] * x_raw[0],
    ];
    let norm = (cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2]).sqrt();
    if norm <= MIN_AXIS_CROSS_NORM {
        return None;
    }
    Some((dir, x_dir))
}

fn rotation_from_sheet_matrix(m: [f64; 9]) -> Option<Angle> {
    if !is_orthonormal(m) {
        return None;
    }
    let angle = m[1].atan2(m[0]);
    if !angle.is_finite() || angle.abs() <= MIN_ROTATION_RAD {
        return None;
    }
    Angle::new(angle)
}

fn inc_u64(counter: &mut u64, label: &'static str) -> Result<(), CodecError> {
    *counter = counter
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed(format!("{label} counter overflow")))?;
    Ok(())
}

fn inc_usize(counter: &mut usize, label: &'static str) -> Result<(), CodecError> {
    *counter = counter
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed(format!("{label} counter overflow")))?;
    Ok(())
}

/// Emit CADIR sheet and viewport drawings for all sheet layers in `tables`.
pub(super) fn emit_drawings(
    ctx: &DecodeContext<'_>,
    tree: &RecordTree<'_>,
    tables: &DocumentTables,
    format_version: u32,
    work: &WorkBudget,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<DrawingsIndex, CodecError> {
    let mut index = DrawingsIndex::default();
    let vp_layout = viewport_layout(format_version);
    let mut saw_unmapped_vp = false;
    let mut crop_or_cache_vp_count = 0_u64;
    let mut greyed_sheets = 0_u64;
    let mut vp_notes = ViewportNotes::default();

    for layer in &tables.layers {
        if layer.kind != LayerKind::Sheet || layer.is_private {
            continue;
        }
        let Some(sheet_rec) = tree.get(layer.record_index) else {
            continue;
        };
        let Some(sheet_id) = sheet_drawing_id(sheet_rec.ref_num(), layer.record_index) else {
            continue;
        };
        let mut sheet = Sheet::default();
        let mut sheet_drawing =
            Drawing::new(sheet_id.clone(), DrawingDefinition::Sheet(Sheet::default()));
        sheet_drawing.native_ref = native_record_id(format!("vwx:rec#{}", layer.record_index));
        if !layer.name.trim().is_empty() {
            sheet_drawing.name = Some(layer.name.clone());
        }
        let (vis_label, vis_bool) = visibility_label(layer.visibility);
        if layer.visibility == Visibility::Greyed {
            inc_u64(&mut greyed_sheets, "greyed_sheets")?;
        }
        sheet_drawing.visible = vis_bool;
        set_text_setting(&mut sheet_drawing.source_settings, "visibility", vis_label);
        if !layer.title.trim().is_empty() {
            set_text_setting(
                &mut sheet_drawing.source_settings,
                "sheet_title",
                &layer.title,
            );
        }
        if !layer.level.trim().is_empty() {
            set_text_setting(
                &mut sheet_drawing.source_settings,
                "sheet_level",
                &layer.level,
            );
        }
        if format_version >= 195 {
            if let Some(bbox) = BBox2::read(sheet_rec.payload()) {
                set_bbox_setting(&mut sheet_drawing.source_settings, "bbox_mm", bbox);
            }
        }
        ctx.charge_entities(1, "vwx.sheet")?;

        for child_idx in tree.children(layer.record_index) {
            let Some(child) = tree.get(child_idx) else {
                continue;
            };
            if child.rec_type() != kind::VIEWPORT {
                continue;
            }
            let Some(vl) = vp_layout else {
                saw_unmapped_vp = true;
                continue;
            };
            let vp_env = ViewportEnv {
                ctx,
                tree,
                tables,
                vl,
                format_version,
                work,
            };
            match decode_viewport(
                &vp_env,
                child_idx,
                &mut index,
                &mut crop_or_cache_vp_count,
                &mut vp_notes,
            ) {
                Ok(Some((vp_drawing, placed))) => {
                    index
                        .viewport_by_record
                        .insert(child_idx, vp_drawing.id.clone());
                    sheet.items.push(placed);
                    ir.model.drawings.push(vp_drawing);
                }
                Ok(None) => {
                    losses.push(VwxLossCode::RecordDamaged.note("skipped damaged viewport record"));
                }
                Err(err) => return Err(err),
            }
        }

        sheet_drawing.definition = DrawingDefinition::Sheet(sheet);
        index
            .sheet_by_layer_record
            .insert(layer.record_index, sheet_id);
        ir.model.drawings.push(sheet_drawing);
    }

    if greyed_sheets > 0 {
        losses.push(VwxLossCode::VisibilityGreyedReduced.note(format!(
            "{greyed_sheets} sheet layer(s) use greyed visibility, emitted as visible"
        )));
    }
    if saw_unmapped_vp {
        losses.push(
            VwxLossCode::LayoutUnsupported
                .note("viewport records exist in an unverified format version layout"),
        );
    }
    if vp_notes.unverified_v220 > 0 {
        losses.push(VwxLossCode::LayoutUnsupported.note(
            "viewport layout for format version 220 is not fully verified across 3 design groups",
        ));
    }
    if vp_notes.unverified_v223 > 0 {
        losses.push(VwxLossCode::LayoutUnsupported.note(
            "viewport layout for format version 223 is not fully verified across 3 design groups",
        ));
    }
    if vp_notes.unverified_sheet_rotation > 0 {
        losses.push(VwxLossCode::LayoutUnsupported.note(format!(
            "{} viewport sheet rotation(s) are not fully verified across 3 design groups",
            vp_notes.unverified_sheet_rotation
        )));
    }
    if vp_notes.unverified_section > 0 {
        losses.push(VwxLossCode::LayoutUnsupported.note(format!(
            "{} viewport section derivation(s) from hcsc groups are not fully verified across 3 design groups",
            vp_notes.unverified_section
        )));
    }
    if vp_notes.bad_title > 0 {
        losses.push(VwxLossCode::RecordDamaged.note(format!(
            "{} viewport caption(s) exceeded 128 bytes or contained invalid control characters",
            vp_notes.bad_title
        )));
    }
    if crop_or_cache_vp_count > 0 {
        losses.push(VwxLossCode::ViewportCurvesPending.note(
            "one or more viewport crop, cache, or section-cut records could not be converted to exact 2D curves",
        ));
    }
    Ok(index)
}

#[derive(Default)]
struct ViewportNotes {
    unverified_v220: u64,
    unverified_v223: u64,
    unverified_sheet_rotation: u64,
    unverified_section: u64,
    bad_title: u64,
}

fn read_visibility_lists(
    ctx: &DecodeContext<'_>,
    work: &WorkBudget,
    payload: &[u8],
    vis_counts_off: usize,
    tables: &DocumentTables,
    settings: &mut NativeOptions,
) -> Result<bool, CodecError> {
    let Some(class_count_off) = vis_counts_off.checked_add(2) else {
        return Ok(false);
    };
    let (Some(layer_count), Some(class_count)) = (
        ByteView::u16_le_at(payload, vis_counts_off),
        ByteView::u16_le_at(payload, class_count_off),
    ) else {
        return Ok(false);
    };
    let Some(total_vis) = usize::from(layer_count).checked_add(usize::from(class_count)) else {
        return Ok(false);
    };
    let Some(expected_end) = vis_counts_off
        .checked_add(4)
        .and_then(|v| v.checked_add(total_vis.checked_mul(8)?))
    else {
        return Ok(false);
    };
    if expected_end != payload.len() {
        return Ok(false);
    }
    let retain_base = u64::try_from(total_vis)
        .ok()
        .and_then(|n| n.checked_mul(u64::try_from(std::mem::size_of::<NativeOption>()).ok()?))
        .ok_or_else(|| CodecError::Malformed("viewport visibility retention overflow".into()))?;
    ctx.retain_bytes(retain_base, "vwx.viewport-vis")?;
    let mut layer_vis = Vec::new();
    let mut class_vis = Vec::new();
    for i in 0..total_vis {
        if !work.charge() {
            return Ok(false);
        }
        let Some(entry) = vis_counts_off
            .checked_add(4)
            .and_then(|base| base.checked_add(i.checked_mul(8)?))
        else {
            return Ok(false);
        };
        let Some(vis_off) = entry.checked_add(4) else {
            return Ok(false);
        };
        let (Some(target_ref), Some(vis_code)) = (
            ByteView::u32_le_at(payload, entry),
            ByteView::i16_le_at(payload, vis_off),
        ) else {
            return Ok(false);
        };
        let label = tables
            .names
            .get(target_ref)
            .map_or_else(|| format!("#{target_ref}"), str::to_owned);
        let label_bytes = u64::try_from(label.len())
            .map_err(|_| CodecError::Malformed("viewport visibility label overflow".into()))?;
        ctx.retain_bytes(label_bytes, "vwx.viewport-vis")?;
        let pair = NativeOption::List(vec![
            NativeOption::text(label),
            NativeOption::text(format_vis_i16(vis_code)),
        ]);
        if i < usize::from(layer_count) {
            layer_vis.push(pair);
        } else {
            class_vis.push(pair);
        }
    }
    if !layer_vis.is_empty() {
        if let Some(key) = vwx_key("layer_visibility") {
            // discarded-value: layer_visibility is written once per viewport
            let _ = state_option(settings, key, NativeOption::List(layer_vis));
        }
    }
    if !class_vis.is_empty() {
        if let Some(key) = vwx_key("class_visibility") {
            // discarded-value: class_visibility is written once per viewport
            let _ = state_option(settings, key, NativeOption::List(class_vis));
        }
    }
    Ok(true)
}

fn group_tag(tree: &RecordTree<'_>, group_idx: u32) -> Option<[u8; 4]> {
    for gc in tree.children(group_idx) {
        let Some(rec) = tree.get(gc) else {
            continue;
        };
        if rec.rec_type() != kind::USER_DATA {
            continue;
        }
        let pl = rec.payload();
        if let Some(tag) = pl.get(..4) {
            if let Ok(arr) = <[u8; 4]>::try_from(tag) {
                if matches!(
                    arr,
                    TAG_ANNO_REV | TAG_ANNM_REV | TAG_CROP_REV | TAG_CACH_REV | TAG_SECT_REV
                ) {
                    return Some(arr);
                }
            }
        }
    }
    None
}

struct ViewportEnv<'a, 'b> {
    ctx: &'a DecodeContext<'b>,
    tree: &'a RecordTree<'b>,
    tables: &'a DocumentTables,
    vl: super::offsets::ViewportLayout,
    format_version: u32,
    work: &'a WorkBudget,
}

struct GroupCurveStats {
    child_count: i64,
    added: usize,
    closed_shapes: usize,
    had_pending: bool,
}

fn append_shape_curves(
    shape: &Shape2d,
    curves_out: &mut Vec<DrawingCurve>,
    stats: &mut GroupCurveStats,
) -> Result<(), CodecError> {
    if shape.is_closed {
        inc_usize(&mut stats.closed_shapes, "closed_shapes")?;
    }
    if shape.segments.is_empty() && shape.point.is_none() && shape.raw_vertex_count > 0 {
        stats.had_pending = true;
    }
    for seg in &shape.segments {
        let Some(geometry) = seg.curve.to_drawing_curve() else {
            stats.had_pending = true;
            continue;
        };
        let curve = DrawingCurve {
            displayed: Some(seg.visible),
            ..DrawingCurve::new(geometry)
        };
        if curve.is_valid() {
            curves_out.push(curve);
            inc_usize(&mut stats.added, "viewport_curve")?;
        } else {
            stats.had_pending = true;
        }
    }
    for hole in &shape.holes {
        append_shape_curves(hole, curves_out, stats)?;
    }
    Ok(())
}

fn collect_group_curves(
    env: &ViewportEnv<'_, '_>,
    group_idx: u32,
    curves_out: &mut Vec<DrawingCurve>,
) -> Result<GroupCurveStats, CodecError> {
    let mut stack = vec![group_idx];
    let mut child_count = 0_usize;
    let mut stats = GroupCurveStats {
        child_count: 0,
        added: 0,
        closed_shapes: 0,
        had_pending: false,
    };
    while let Some(cur) = stack.pop() {
        let children: Vec<u32> = env.tree.children(cur).collect();
        for gc in children.into_iter().rev() {
            if !env.work.charge() {
                stats.had_pending = true;
                stats.child_count = i64::try_from(child_count).unwrap_or(0);
                return Ok(stats);
            }
            let Some(rec) = env.tree.get(gc) else {
                continue;
            };
            let rt = rec.rec_type();
            if rt == kind::USER_DATA || rt == kind::END || rt == 14 {
                continue;
            }
            if rt == kind::GROUP {
                stack.push(gc);
                continue;
            }
            inc_usize(&mut child_count, "crop_child_count")?;
            if env.format_version < 195 || !curves::is_shape_2d(rt) {
                stats.had_pending = true;
                continue;
            }
            match curves::read_shape_2d(env.tree, rec, env.format_version, env.work) {
                Ok(Some(shape)) => {
                    append_shape_curves(&shape, curves_out, &mut stats)?;
                }
                Ok(None) | Err(_) => {
                    stats.had_pending = true;
                }
            }
        }
    }
    stats.child_count = i64::try_from(child_count).unwrap_or(0);
    Ok(stats)
}

fn classify_viewport_groups(
    env: &ViewportEnv<'_, '_>,
    vp_idx: u32,
    vp_id: &DrawingId,
    index: &mut DrawingsIndex,
    settings: &mut NativeOptions,
    view: &mut View,
    vp_notes: &mut ViewportNotes,
) -> Result<bool, CodecError> {
    let mut saw_pending = false;
    for child_idx in env.tree.children(vp_idx) {
        let Some(child) = env.tree.get(child_idx) else {
            continue;
        };
        if child.rec_type() != kind::GROUP {
            continue;
        }
        let Some(tag) = group_tag(env.tree, child_idx) else {
            continue;
        };
        if tag == TAG_ANNO_REV {
            index
                .viewport_by_anno_group
                .insert(child_idx, vp_id.clone());
        } else if tag == TAG_ANNM_REV {
            index
                .viewport_by_annm_group
                .insert(child_idx, vp_id.clone());
        } else if tag == TAG_CROP_REV || tag == TAG_CACH_REV || tag == TAG_SECT_REV {
            if tag == TAG_SECT_REV && view.derivation.is_none() {
                view.derivation = Some(cadmpeg_ir::drawings::ViewDerivation::Section {
                    of: None,
                    mark: None,
                    origin: None,
                    normal: None,
                });
                inc_u64(&mut vp_notes.unverified_section, "unverified_section")?;
            }
            let stats = collect_group_curves(env, child_idx, &mut view.curves)?;
            let (child_key, curve_key) = if tag == TAG_CROP_REV {
                ("crop_child_count", "crop_curve_count")
            } else if tag == TAG_CACH_REV {
                ("cache_child_count", "cache_curve_count")
            } else {
                ("section_cut_child_count", "section_cut_curve_count")
            };
            set_int_setting(settings, child_key, stats.child_count);
            if stats.added > 0 {
                if let Ok(n) = i64::try_from(stats.added) {
                    set_int_setting(settings, curve_key, n);
                }
            }
            if tag == TAG_CROP_REV && stats.closed_shapes > 0 {
                if let Ok(n) = i64::try_from(stats.closed_shapes) {
                    set_int_setting(settings, "crop_closed_shape_count", n);
                }
            }
            if stats.had_pending {
                saw_pending = true;
            }
        }
    }
    Ok(saw_pending)
}

fn decode_viewport(
    env: &ViewportEnv<'_, '_>,
    vp_idx: u32,
    index: &mut DrawingsIndex,
    crop_or_cache_vp_count: &mut u64,
    vp_notes: &mut ViewportNotes,
) -> Result<Option<(Drawing, Placed)>, CodecError> {
    let ctx = env.ctx;
    let tree = env.tree;
    let tables = env.tables;
    let vl = env.vl;
    let Some(rec) = tree.get(vp_idx) else {
        return Ok(None);
    };
    let payload = rec.payload();
    let Some(min_len) = vl.vis_counts.checked_add(4) else {
        return Ok(None);
    };
    if payload.len() < min_len {
        return Ok(None);
    }
    let Some(vp_id) = viewport_drawing_id(rec.ref_num(), vp_idx) else {
        return Ok(None);
    };
    if env.format_version == 220 {
        inc_u64(&mut vp_notes.unverified_v220, "unverified_v220")?;
    } else if env.format_version == 223 {
        inc_u64(&mut vp_notes.unverified_v223, "unverified_v223")?;
    }
    let mut view = View::default();
    let mut drawing = Drawing::new(vp_id.clone(), DrawingDefinition::View(Box::default()));
    drawing.native_ref = native_record_id(format!("vwx:rec#{vp_idx}"));
    if let Some(name) = tables.names.get(rec.ref_num()) {
        if !name.trim().is_empty() {
            drawing.name = Some(name.to_owned());
        }
    }

    // Scale: Vectorworks stores denominator S for 1:S; CADIR expects sheet/view = 1/S.
    if let Some(vw_scale) = ByteView::f64_le_at(payload, vl.scale) {
        if vw_scale.is_finite() && vw_scale > 0.0 {
            if let Some(scale) = PositiveReal::new(1.0 / vw_scale) {
                view.scale = Some(scale);
                view.scale_from = Some(ScaleFrom::Own);
            }
            set_real_setting(
                &mut drawing.source_settings,
                "viewport_scale_denom",
                vw_scale,
            );
        }
    }

    // 3D view orientation matrix.
    if let Some(vm) = matrix3_at(payload, vl.view_matrix) {
        if let Some((dir, x_dir)) = viewport_axes_from_matrix(vm) {
            view.direction = Some(dir);
            view.x_direction = Some(x_dir);
        }
    }

    // Title/caption from fixed null-terminated UTF-16LE slot.
    let title_end = vl.view_matrix.min(payload.len());
    if vl.title < title_end {
        let slot = &payload[vl.title..title_end];
        let units = || utf16le_units(slot).take_while(|unit| *unit != 0);
        let units_len = units().count();
        let bad_ctrl = units().any(|unit| unit < 0x20 && unit != 0x07);
        let is_empty_sentinel = units().eq([0x07]);
        if units_len > 64 || bad_ctrl {
            inc_u64(&mut vp_notes.bad_title, "bad_title")?;
        } else if !is_empty_sentinel && units_len > 0 {
            if let Some(title) = units_len
                .checked_mul(2)
                .and_then(|end| slot.get(..end))
                .and_then(decode_utf16le_cstr_printable)
            {
                view.caption = NonBlankString::new(&title);
            }
        }
    }

    // Render mode bytes (bg at vm+0x60, fg at vm+0x62).
    if let Some(&bg) = payload.get(vl.bg_render) {
        set_int_setting(&mut drawing.source_settings, "bg_render", i64::from(bg));
    }
    if let Some(&fg) = payload.get(vl.fg_render) {
        set_int_setting(&mut drawing.source_settings, "fg_render", i64::from(fg));
    }

    // Tail visibility list: u16 layer_count, u16 class_count, then (lc + cc) * 8 B.
    if !read_visibility_lists(
        ctx,
        env.work,
        payload,
        vl.vis_counts,
        tables,
        &mut drawing.source_settings,
    )? {
        return Ok(None);
    }

    // Placement on sheet: bbox center (or offset_yx) and sheet matrix rotation.
    let position = BBox2::read(payload)
        .map(|bbox| {
            set_bbox_setting(&mut drawing.source_settings, "bbox_mm", bbox);
            bbox.center()
        })
        .or_else(|| {
            let y = ByteView::f64_le_at(payload, vl.offset_yx)?;
            let x = ByteView::f64_le_at(payload, vl.offset_yx.checked_add(8)?)?;
            (x.is_finite() && y.is_finite()).then_some([x, y])
        })
        .and_then(FiniteVector::new);
    let rotation = matrix3_at(payload, vl.sheet_matrix).and_then(rotation_from_sheet_matrix);
    if rotation.is_some() {
        inc_u64(
            &mut vp_notes.unverified_sheet_rotation,
            "unverified_sheet_rotation",
        )?;
    }

    // Record child viewport groups tagged by grandchild type 76 raw 4-byte reversed tags.
    if classify_viewport_groups(
        env,
        vp_idx,
        &vp_id,
        index,
        &mut drawing.source_settings,
        &mut view,
        vp_notes,
    )? {
        inc_u64(crop_or_cache_vp_count, "crop_or_cache_vp_count")?;
    }

    drawing.definition = DrawingDefinition::View(Box::new(view));
    ctx.charge_entities(1, "vwx.viewport")?;
    Ok(Some((
        drawing,
        Placed {
            position,
            rotation,
            ..Placed::new(vp_id)
        },
    )))
}
