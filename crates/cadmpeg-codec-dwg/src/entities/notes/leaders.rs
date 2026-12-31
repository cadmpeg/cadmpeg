// SPDX-License-Identifier: Apache-2.0
//! Leaders (`LEADER`), multi-leaders (`MULTILEADER` / `MLEADERSTYLE`), and
//! geometric tolerance feature control frames (`TOLERANCE`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::num::NonZeroU32;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::pmi::modifiers::{DatumModifier, ToleranceModifier};
use cadmpeg_ir::pmi::zones::{ToleranceZone, ToleranceZoneForm};
use cadmpeg_ir::pmi::{
    DatumReference, GeometricToleranceKind, Placement, PmiAnnotation, PmiDefinition, PmiMagnitude,
    PmiQuantity, Presentation, PresentationForm,
};
use cadmpeg_ir::scalar::{Angle, FinitePoint3, FiniteVector, NonNegativeReal};

use crate::bits::{BitError, DwgColor};
use crate::ids;
use crate::model::{ObjectPayload, ObjectRecord};
use crate::record::RecordStreams;
use crate::space::arbitrary_axis_frame;

use super::text::{clean_text, resolve_text_style};
use super::{attach_to_layer, insert_opt, plane_transform_from_wcs, NotesContext};

// resource-cap: MAX_LEADER_POINTS = 2
const MAX_LEADER_POINTS: usize = 65_536;
// resource-cap: MAX_MULTILEADERS = 1
const MAX_MULTILEADERS: usize = 8_192;
// resource-cap: MAX_LEADER_LINES = 1
const MAX_LEADER_LINES: usize = 4_096;
// resource-cap: MAX_LEADER_BREAKS = 2
const MAX_LEADER_BREAKS: usize = 4_096;
// resource-cap: MAX_BLOCK_LABELS = 2
const MAX_BLOCK_LABELS: usize = 4_096;
/// Minimum projected x-axis component magnitude treated as nonzero direction.
const MIN_DIR_EPS: f64 = 1.0e-12;

/// Parsed `LEADER` (`0x2D`) entity payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LeaderData {
    pub(crate) annot_type: u16,
    pub(crate) path_type: u16,
    pub(crate) points: Vec<[f64; 3]>,
    pub(crate) origin: [f64; 3],
    pub(crate) extrusion: [f64; 3],
    pub(crate) x_dir: [f64; 3],
    pub(crate) hookline_dir: bool,
    pub(crate) arrowhead_on: bool,
    pub(crate) arrowhead_type: u16,
    pub(crate) associated_annotation: u64,
    pub(crate) dimstyle_handle: u64,
}

/// Parsed line branch inside a `MULTILEADER`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MleaderLine {
    pub(crate) points: Vec<[f64; 3]>,
    pub(crate) line_idx: u32,
}

/// Parsed leader node inside a `MULTILEADER`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MleaderNode {
    pub(crate) last_pt: Option<[f64; 3]>,
    pub(crate) dogleg_vec: Option<[f64; 3]>,
    pub(crate) dogleg_len: f64,
    pub(crate) lines: Vec<MleaderLine>,
}

/// Parsed `MULTILEADER` entity payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MultileaderData {
    pub(crate) leaders: Vec<MleaderNode>,
    pub(crate) ctx_scale: f64,
    pub(crate) content_base: [f64; 3],
    pub(crate) text_height: f64,
    pub(crate) arrow_size: f64,
    pub(crate) landing_gap: f64,
    pub(crate) text: Option<String>,
    pub(crate) text_style: Option<u64>,
    pub(crate) text_loc: Option<[f64; 3]>,
    pub(crate) text_normal: Option<[f64; 3]>,
    pub(crate) text_rot: Option<f64>,
    pub(crate) block_handle: Option<u64>,
    pub(crate) block_loc: Option<[f64; 3]>,
    pub(crate) block_normal: Option<[f64; 3]>,
    pub(crate) block_rot: Option<f64>,
    pub(crate) block_scale: Option<[f64; 3]>,
    pub(crate) block_labels: Vec<(u64, String, u16, f64)>,
    pub(crate) mleaderstyle_handle: u64,
    pub(crate) style_content: u16,
}

/// Parsed `MLEADERSTYLE` object payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MleaderStyleData {
    pub(crate) class_version: u16,
    pub(crate) content_type: u16,
    pub(crate) leader_type: u16,
    pub(crate) description: String,
    pub(crate) text_default: String,
    pub(crate) text_style_handle: u64,
    pub(crate) text_height: f64,
    pub(crate) arrow_head_size: f64,
    pub(crate) block_handle: u64,
    pub(crate) scale: f64,
}

/// Parsed `TOLERANCE` (`0x2E`) feature control frame entity payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ToleranceData {
    pub(crate) ins_pt: [f64; 3],
    pub(crate) x_dir: [f64; 3],
    pub(crate) extrusion: [f64; 3],
    pub(crate) text: String,
    pub(crate) dimstyle_handle: u64,
}

/// Parses a `LEADER` (`0x2D`) entity record.
pub(crate) fn parse_leader(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let _unk_b1 = rec.data.read_b()?;
    let annot_type = rec.data.read_bs()?;
    let path_type = rec.data.read_bs()?;
    let n = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if n > MAX_LEADER_POINTS {
        return Err(BitError::InvalidLength);
    }
    let mut points = Vec::with_capacity(n.min(32));
    for _ in 0..n {
        points.push(rec.data.read_3bd()?);
    }
    let origin = rec.data.read_3bd()?;
    let extrusion = rec.data.read_3bd()?;
    let x_dir = rec.data.read_3bd()?;
    let _inspt_offset = rec.data.read_3bd()?;
    let _endptproj = rec.data.read_3bd()?;
    if !rec.version.is_at_least_r2000() {
        let _dimgap = rec.data.read_bd()?;
    }
    if !rec.version.is_at_least_r2010() {
        let _box_h = rec.data.read_bd()?;
        let _box_w = rec.data.read_bd()?;
    }
    let hookline_dir = rec.data.read_b()?;
    let arrowhead_on = rec.data.read_b()?;
    let arrowhead_type = rec.data.read_bs()?;
    if !rec.version.is_at_least_r2000() {
        let _dimasz = rec.data.read_bd()?;
        let _b2 = rec.data.read_b()?;
        let _b3 = rec.data.read_b()?;
        let _s1 = rec.data.read_bs()?;
        let _c = rec.data.read_bs()?;
    }
    let _b4 = rec.data.read_b()?;
    let _b5 = rec.data.read_b()?;
    let associated_annotation = rec.read_handle()?;
    let dimstyle_handle = rec.read_handle()?;
    Ok(ObjectPayload::Slice(Box::new(LeaderData {
        annot_type,
        path_type,
        points,
        origin,
        extrusion,
        x_dir,
        hookline_dir,
        arrowhead_on,
        arrowhead_type,
        associated_annotation,
        dimstyle_handle,
    })))
}

/// Parses a `MULTILEADER` entity record.
pub(crate) fn parse_multileader(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    if rec.version.is_at_least_r2010() {
        let _class_version = rec.data.read_bs()?;
    }
    let n_leaders = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if n_leaders > MAX_MULTILEADERS {
        return Err(BitError::InvalidLength);
    }
    let mut leaders = Vec::with_capacity(n_leaders.min(8));
    for _ in 0..n_leaders {
        let has_last = rec.data.read_b()?;
        let has_dogleg = rec.data.read_b()?;
        let last_pt = has_last.then(|| rec.data.read_3bd()).transpose()?;
        let dogleg_vec = has_dogleg.then(|| rec.data.read_3bd()).transpose()?;
        let n_brk = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
        if n_brk > MAX_LEADER_BREAKS {
            return Err(BitError::InvalidLength);
        }
        for _ in 0..n_brk {
            rec.data.read_3bd()?;
            rec.data.read_3bd()?;
        }
        let _branch_idx = rec.data.read_bl()?;
        let dogleg_len = rec.data.read_bd()?;
        let n_lines = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
        if n_lines > MAX_LEADER_LINES {
            return Err(BitError::InvalidLength);
        }
        let mut lines = Vec::with_capacity(n_lines.min(8));
        for _ in 0..n_lines {
            let np = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
            if np > MAX_LEADER_POINTS {
                return Err(BitError::InvalidLength);
            }
            let mut points = Vec::with_capacity(np.min(16));
            for _ in 0..np {
                points.push(rec.data.read_3bd()?);
            }
            let n_break_info = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
            if n_break_info > MAX_LEADER_BREAKS {
                return Err(BitError::InvalidLength);
            }
            for _ in 0..n_break_info {
                let _seg_idx = rec.data.read_bl()?;
                let n_seg_breaks = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
                if n_seg_breaks > MAX_LEADER_BREAKS {
                    return Err(BitError::InvalidLength);
                }
                for _ in 0..n_seg_breaks {
                    rec.data.read_3bd()?;
                    rec.data.read_3bd()?;
                }
            }
            let line_idx = rec.data.read_bl()?;
            if rec.version.is_at_least_r2010() {
                let _ty = rec.data.read_bs()?;
                let _color: DwgColor = rec.read_cmc()?;
                let _lt = rec.read_handle()?;
                let _lw = rec.data.read_bl()?;
                let _as = rec.data.read_bd()?;
                let _ah = rec.read_handle()?;
                let _flags = rec.data.read_bl()?;
            }
            lines.push(MleaderLine { points, line_idx });
        }
        if rec.version.is_at_least_r2010() {
            let _attach_dir = rec.data.read_bs()?;
        }
        leaders.push(MleaderNode {
            last_pt,
            dogleg_vec,
            dogleg_len,
            lines,
        });
    }

    let ctx_scale = rec.data.read_bd()?;
    let content_base = rec.data.read_3bd()?;
    let text_height = rec.data.read_bd()?;
    let arrow_size = rec.data.read_bd()?;
    let landing_gap = rec.data.read_bd()?;
    let _text_left = rec.data.read_bs()?;
    let _text_right = rec.data.read_bs()?;
    let _text_angletype = rec.data.read_bs()?;
    let _text_alignment = rec.data.read_bs()?;
    let has_txt = rec.data.read_b()?;

    let mut text = None;
    let mut text_style = None;
    let mut text_loc = None;
    let mut text_normal = None;
    let mut text_rot = None;
    let mut block_handle = None;
    let mut block_loc = None;
    let mut block_normal = None;
    let mut block_rot = None;
    let mut block_scale = None;

    if has_txt {
        text = Some(rec.read_string()?);
        text_normal = Some(rec.data.read_3bd()?);
        text_style = Some(rec.read_handle()?);
        text_loc = Some(rec.data.read_3bd()?);
        let _dir = rec.data.read_3bd()?;
        text_rot = Some(rec.data.read_bd()?);
        let _tw = rec.data.read_bd()?;
        let _th = rec.data.read_bd()?;
        let _lsf = rec.data.read_bd()?;
        let _lss = rec.data.read_bs()?;
        let _tcol = rec.read_cmc()?;
        let _talign = rec.data.read_bs()?;
        let _tflow = rec.data.read_bs()?;
        let _bgcol = rec.read_cmc()?;
        let _bgscale = rec.data.read_bd()?;
        let _bgtrans = rec.data.read_bl()?;
        let _is_bg_fill = rec.data.read_b()?;
        let _is_bg_mask = rec.data.read_b()?;
        let _col_type = rec.data.read_bs()?;
        let _is_h_auto = rec.data.read_b()?;
        let _col_w = rec.data.read_bd()?;
        let _col_g = rec.data.read_bd()?;
        let _is_col_rev = rec.data.read_b()?;
        let ncs = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
        if ncs > MAX_BLOCK_LABELS {
            return Err(BitError::InvalidLength);
        }
        for _ in 0..ncs {
            rec.data.read_bd()?;
        }
        let _word_break = rec.data.read_b()?;
        let _unk = rec.data.read_b()?;
    } else {
        let has_blk = rec.data.read_b()?;
        if has_blk {
            block_handle = Some(rec.read_handle()?);
            block_normal = Some(rec.data.read_3bd()?);
            block_loc = Some(rec.data.read_3bd()?);
            block_scale = Some(rec.data.read_3bd()?);
            block_rot = Some(rec.data.read_bd()?);
            let _bcol = rec.read_cmc()?;
            for _ in 0..16 {
                rec.data.read_bd()?;
            }
        }
    }

    let _base = rec.data.read_3bd()?;
    let _base_dir = rec.data.read_3bd()?;
    let _base_vert = rec.data.read_3bd()?;
    let _is_normal_rev = rec.data.read_b()?;
    if rec.version.is_at_least_r2010() {
        let _text_top = rec.data.read_bs()?;
        let _text_bottom = rec.data.read_bs()?;
    }
    let mleaderstyle_handle = rec.read_handle()?;
    let _flags = rec.data.read_bl()?;
    let _type = rec.data.read_bs()?;
    let _lcol = rec.read_cmc()?;
    let _llt = rec.read_handle()?;
    let _llw = rec.data.read_bl()?;
    let _has_landing = rec.data.read_b()?;
    let _has_dogleg = rec.data.read_b()?;
    let _landing_dist = rec.data.read_bd()?;
    let _arrow_h = rec.read_handle()?;
    let _arrow_sz2 = rec.data.read_bd()?;
    let style_content = rec.data.read_bs()?;
    let _style_txt = rec.read_handle()?;
    let _tl2 = rec.data.read_bs()?;
    let _tr2 = rec.data.read_bs()?;
    let _tat2 = rec.data.read_bs()?;
    let _ta2 = rec.data.read_bs()?;
    let _tcol2 = rec.read_cmc()?;
    let _has_tframe = rec.data.read_b()?;
    let _blk_style = rec.read_handle()?;
    let _blk_col2 = rec.read_cmc()?;
    let _blk_scale2 = rec.data.read_3bd()?;
    let _blk_rot2 = rec.data.read_bd()?;
    let _style_attach = rec.data.read_bs()?;
    let _is_annot = rec.data.read_b()?;
    if !rec.version.is_at_least_r2010() {
        let nah = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
        if nah > MAX_BLOCK_LABELS {
            return Err(BitError::InvalidLength);
        }
        for _ in 0..nah {
            rec.data.read_b()?;
            rec.read_handle()?;
        }
    }
    let nbl = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if nbl > MAX_BLOCK_LABELS {
        return Err(BitError::InvalidLength);
    }
    let mut block_labels = Vec::with_capacity(nbl.min(8));
    for _ in 0..nbl {
        let att_h = rec.read_handle()?;
        let label = rec.read_string()?;
        let idx = rec.data.read_bs()?;
        let width = rec.data.read_bd()?;
        block_labels.push((att_h, label, idx, width));
    }
    let _is_neg_textdir = rec.data.read_b()?;
    let _ipe_align = rec.data.read_bs()?;
    let _just = rec.data.read_bs()?;
    let _scale_factor = rec.data.read_bd()?;
    if rec.version.is_at_least_r2010() {
        let _attach_dir = rec.data.read_bs()?;
        let _attach_top = rec.data.read_bs()?;
        let _attach_bottom = rec.data.read_bs()?;
    }
    if rec.version.is_at_least_r2013() {
        let _is_text_ext = rec.data.read_b()?;
    }
    Ok(ObjectPayload::Slice(Box::new(MultileaderData {
        leaders,
        ctx_scale,
        content_base,
        text_height,
        arrow_size,
        landing_gap,
        text,
        text_style,
        text_loc,
        text_normal,
        text_rot,
        block_handle,
        block_loc,
        block_normal,
        block_rot,
        block_scale,
        block_labels,
        mleaderstyle_handle,
        style_content,
    })))
}

/// Parses an `MLEADERSTYLE` object record.
pub(crate) fn parse_mleaderstyle(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let class_version = if rec.version.is_at_least_r2010() {
        rec.data.read_bs()?
    } else {
        2
    };
    let content_type = rec.data.read_bs()?;
    let _mleader_order = rec.data.read_bs()?;
    let _leader_order = rec.data.read_bs()?;
    let _max_points = rec.data.read_bl()?;
    let _first_seg_angle = rec.data.read_bd()?;
    let _second_seg_angle = rec.data.read_bd()?;
    let leader_type = rec.data.read_bs()?;
    let _line_color = rec.read_cmc()?;
    let _line_type = rec.read_handle()?;
    let _linewt = rec.data.read_bl()?;
    let _has_landing = rec.data.read_b()?;
    let _landing_gap = rec.data.read_bd()?;
    let _has_dogleg = rec.data.read_b()?;
    let _landing_dist = rec.data.read_bd()?;
    let description = rec.read_string()?;
    let _arrow_head = rec.read_handle()?;
    let arrow_head_size = rec.data.read_bd()?;
    let text_default = rec.read_string()?;
    let text_style_handle = rec.read_handle()?;
    let _attach_left = rec.data.read_bs()?;
    let _attach_right = rec.data.read_bs()?;
    if class_version >= 2 {
        let _text_angle_type = rec.data.read_bs()?;
    }
    let _text_align_type = rec.data.read_bs()?;
    let _text_color = rec.read_cmc()?;
    let text_height = rec.data.read_bd()?;
    let _has_text_frame = rec.data.read_b()?;
    if class_version >= 2 {
        let _text_always_left = rec.data.read_b()?;
    }
    let _align_space = rec.data.read_bd()?;
    let block_handle = rec.read_handle()?;
    let _block_color = rec.read_cmc()?;
    let _bx = rec.data.read_bd()?;
    let _by = rec.data.read_bd()?;
    let _bz = rec.data.read_bd()?;
    let _use_blk_scale = rec.data.read_b()?;
    let _blk_rot = rec.data.read_bd()?;
    let _use_blk_rot = rec.data.read_b()?;
    let _blk_conn = rec.data.read_bs()?;
    let scale = rec.data.read_bd()?;
    let _is_annot = rec.data.read_b()?;
    let _is_changed = rec.data.read_b()?;
    let _break_size = rec.data.read_bd()?;
    if rec.version.is_at_least_r2010() {
        let _attach_dir = rec.data.read_bs()?;
        let _attach_top = rec.data.read_bs()?;
        let _attach_bottom = rec.data.read_bs()?;
    }
    if rec.version.is_at_least_r2013() {
        let _text_ext = rec.data.read_b()?;
    }
    Ok(ObjectPayload::Slice(Box::new(MleaderStyleData {
        class_version,
        content_type,
        leader_type,
        description,
        text_default,
        text_style_handle,
        text_height,
        arrow_head_size,
        block_handle,
        scale,
    })))
}

/// Parses a `TOLERANCE` (`0x2E`) entity record.
pub(crate) fn parse_tolerance(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    if !rec.version.is_at_least_r2000() {
        let _unk = rec.data.read_bs()?;
        let _height = rec.data.read_bd()?;
        let _dimgap = rec.data.read_bd()?;
    }
    let ins_pt = rec.data.read_3bd()?;
    let x_dir = rec.data.read_3bd()?;
    let extrusion = rec.data.read_3bd()?;
    let text = rec.read_string()?;
    let dimstyle_handle = rec.read_handle()?;
    Ok(ObjectPayload::Slice(Box::new(ToleranceData {
        ins_pt,
        x_dir,
        extrusion,
        text,
        dimstyle_handle,
    })))
}

fn project_to_frame(
    pt: [f64; 3],
    origin: [f64; 3],
    normal: [f64; 3],
    scale: f64,
) -> Option<FiniteVector<2>> {
    let (ax, ay, _az) = arbitrary_axis_frame(normal);
    let d = [
        (pt[0] - origin[0]) * scale,
        (pt[1] - origin[1]) * scale,
        (pt[2] - origin[2]) * scale,
    ];
    let u = d[0] * ax[0] + d[1] * ax[1] + d[2] * ax[2];
    let v = d[0] * ay[0] + d[1] * ay[1] + d[2] * ay[2];
    FiniteVector::new([u, v])
}

/// Emits a `LEADER` entity into `ir.pmi.annotations`.
pub(crate) fn emit_leader(
    rec: &ObjectRecord,
    data: &LeaderData,
    nctx: &NotesContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
) {
    let tip = data.points.first().copied().unwrap_or(data.origin);
    let origin_wcs = Point3::new(
        tip[0] * nctx.scale,
        tip[1] * nctx.scale,
        tip[2] * nctx.scale,
    );
    let frame = plane_transform_from_wcs(origin_wcs, data.extrusion);
    let placement = frame
        .map(|plane| Placement::Plane {
            plane,
            at: FiniteVector::new([0.0, 0.0]),
            rotation: None,
        })
        .or_else(|| FinitePoint3::new(origin_wcs).map(Placement::Point));
    let path: Vec<FiniteVector<2>> = data
        .points
        .iter()
        .filter_map(|&p| project_to_frame(p, tip, data.extrusion, nctx.scale))
        .collect();
    let mut pres = Presentation::new(None, placement, Vec::new());
    pres.form = Some(PresentationForm::Leader { path });
    let id = ids::pmi_id("leader", rec.key);
    let mut ann = PmiAnnotation::new(
        id.clone(),
        super::owner_targets(rec, nctx),
        PmiDefinition::Presentation(pres),
    );
    ann.name = Some("LEADER".to_owned());
    insert_opt(
        &mut ann.source_settings,
        "dwg:annot_type",
        NativeOption::Integer(Dimension::Literal(i64::from(data.annot_type))),
    );
    insert_opt(
        &mut ann.source_settings,
        "dwg:path_type",
        NativeOption::Integer(Dimension::Literal(i64::from(data.path_type))),
    );
    insert_opt(
        &mut ann.source_settings,
        "dwg:arrowhead_on",
        NativeOption::Bool(Dimension::Literal(data.arrowhead_on)),
    );
    if data.associated_annotation != 0 {
        insert_opt(
            &mut ann.source_settings,
            "dwg:associated_annotation",
            NativeOption::text(format!("0x{:x}", data.associated_annotation)),
        );
    }
    attach_to_layer(rec, &id, nctx, ir);
    ir.model.pmi.push(ann);
}

/// Emits a `MULTILEADER` entity into `ir.pmi.annotations`.
pub(crate) fn emit_multileader(
    rec: &ObjectRecord,
    data: &MultileaderData,
    nctx: &NotesContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
) {
    let normal = data
        .text_normal
        .or(data.block_normal)
        .unwrap_or([0.0, 0.0, 1.0]);
    let tip = data
        .leaders
        .first()
        .and_then(|l| l.lines.first())
        .and_then(|ln| ln.points.first())
        .copied()
        .or(data.text_loc)
        .or(data.block_loc)
        .unwrap_or(data.content_base);
    let origin_wcs = Point3::new(
        tip[0] * nctx.scale,
        tip[1] * nctx.scale,
        tip[2] * nctx.scale,
    );
    let frame = plane_transform_from_wcs(origin_wcs, normal);
    let placement = frame
        .map(|plane| Placement::Plane {
            plane,
            at: FiniteVector::new([0.0, 0.0]),
            rotation: data.text_rot.or(data.block_rot).and_then(Angle::new),
        })
        .or_else(|| FinitePoint3::new(origin_wcs).map(Placement::Point));
    let path: Vec<FiniteVector<2>> = data
        .leaders
        .first()
        .and_then(|l| l.lines.first())
        .map(|ln| {
            ln.points
                .iter()
                .filter_map(|&p| project_to_frame(p, tip, normal, nctx.scale))
                .collect()
        })
        .unwrap_or_default();

    let (shown, raw_text, inline_font) = if let Some(raw) = &data.text {
        let cleaned = clean_text(raw, nctx.db.codepage);
        (Some(cleaned.plain), Some(raw.clone()), cleaned.font_family)
    } else if !data.block_labels.is_empty() {
        let joined = data
            .block_labels
            .iter()
            .map(|(_, s, _, _)| clean_text(s, nctx.db.codepage).plain)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        ((!joined.is_empty()).then_some(joined), None, None)
    } else {
        (None, None, None)
    };

    let mut pres = Presentation::new(shown, placement, Vec::new());
    pres.form = Some(PresentationForm::Leader { path });
    let style_h = data.text_style.unwrap_or(0);
    let style = nctx.styles.get(&style_h).copied();
    let ttf = nctx.style_ttf.get(&style_h);
    pres.text_style = resolve_text_style(
        data.text_height * nctx.scale,
        inline_font.as_deref(),
        style,
        ttf,
    );

    let id = ids::pmi_id("mleader", rec.key);
    let mut ann = PmiAnnotation::new(
        id.clone(),
        super::owner_targets(rec, nctx),
        PmiDefinition::Presentation(pres),
    );
    ann.name = Some("MULTILEADER".to_owned());
    if let Some(raw) = raw_text {
        insert_opt(
            &mut ann.native_options,
            "dwg:raw_text",
            NativeOption::text(raw),
        );
    }
    if let Some(bh) = data.block_handle.filter(|&h| h != 0) {
        insert_opt(
            &mut ann.source_settings,
            "dwg:content_block_handle",
            NativeOption::text(format!("0x{bh:x}")),
        );
    }
    if let Some(ms) = nctx.mleaderstyles.get(&data.mleaderstyle_handle) {
        if !ms.description.is_empty() {
            insert_opt(
                &mut ann.source_settings,
                "dwg:mleaderstyle",
                NativeOption::text(ms.description.clone()),
            );
        }
        insert_opt(
            &mut ann.source_settings,
            "dwg:mleader_content_type",
            NativeOption::Integer(Dimension::Literal(i64::from(ms.content_type))),
        );
    }
    let total_lines: usize = data.leaders.iter().map(|n| n.lines.len()).sum();
    if total_lines > 1 {
        insert_opt(
            &mut ann.source_settings,
            "dwg:leader_line_count",
            NativeOption::unsigned(u64::try_from(total_lines).unwrap_or(0)),
        );
    }
    attach_to_layer(rec, &id, nctx, ir);
    ir.model.pmi.push(ann);
}

/// Decodes a single-letter `AutoCAD` GDT font code into a semantic tolerance kind.
fn gdt_symbol_kind(sym: char) -> Option<GeometricToleranceKind> {
    match sym.to_ascii_lowercase() {
        'u' => Some(GeometricToleranceKind::Straightness),
        'c' => Some(GeometricToleranceKind::Flatness),
        'e' => Some(GeometricToleranceKind::Roundness),
        'g' => Some(GeometricToleranceKind::Cylindricity),
        'k' => Some(GeometricToleranceKind::LineProfile),
        'd' => Some(GeometricToleranceKind::SurfaceProfile),
        'a' => Some(GeometricToleranceKind::Angularity),
        'b' => Some(GeometricToleranceKind::Perpendicularity),
        'f' => Some(GeometricToleranceKind::Parallelism),
        'j' => Some(GeometricToleranceKind::Position),
        'r' => Some(GeometricToleranceKind::Concentricity),
        'i' => Some(GeometricToleranceKind::Symmetry),
        'h' => Some(GeometricToleranceKind::CircularRunout),
        't' => Some(GeometricToleranceKind::TotalRunout),
        _ => None,
    }
}

fn gdt_symbol_label(sym: char) -> &'static str {
    match sym.to_ascii_lowercase() {
        'u' => "STRAIGHTNESS",
        'c' => "FLATNESS",
        'e' => "CIRCULARITY",
        'g' => "CYLINDRICITY",
        'k' => "LINE_PROFILE",
        'd' => "SURFACE_PROFILE",
        'a' => "ANGULARITY",
        'b' => "PERPENDICULARITY",
        'f' => "PARALLELISM",
        'j' => "POSITION",
        'r' => "CONCENTRICITY",
        'i' => "SYMMETRY",
        'h' => "CIRCULAR_RUNOUT",
        't' => "TOTAL_RUNOUT",
        'n' => "Ø",
        'm' => "Ⓜ",
        'l' => "Ⓛ",
        's' => "Ⓢ",
        'p' => "Ⓟ",
        _ => "",
    }
}

fn extract_gdt_letters(raw: &str) -> Vec<char> {
    let mut letters = Vec::new();
    let mut rest = raw;
    while let Some(pos) = rest.find("{\\Fgdt;") {
        let Some(after_start) = pos.checked_add("{\\Fgdt;".len()) else {
            break;
        };
        let Some(after) = rest.get(after_start..) else {
            break;
        };
        let Some(end) = after.find('}') else {
            break;
        };
        if let Some(inner) = after.get(..end) {
            letters.extend(inner.chars());
        }
        let Some(next_start) = end.checked_add(1) else {
            break;
        };
        let Some(next_rest) = after.get(next_start..) else {
            break;
        };
        rest = next_rest;
    }
    letters
}

fn clean_fcf_compartment(raw: &str, codepage: u16) -> String {
    let mut out = String::new();
    let mut rest = raw;
    while let Some(pos) = rest.find("{\\Fgdt;") {
        if let Some(prefix) = rest.get(..pos) {
            out.push_str(&clean_text(prefix, codepage).plain);
        }
        let Some(after_start) = pos.checked_add("{\\Fgdt;".len()) else {
            break;
        };
        let Some(after) = rest.get(after_start..) else {
            break;
        };
        let Some(end) = after.find('}') else {
            break;
        };
        if let Some(inner) = after.get(..end) {
            for ch in inner.chars() {
                let lbl = gdt_symbol_label(ch);
                if lbl.is_empty() {
                    out.push(ch);
                } else {
                    if !out.is_empty() && !out.ends_with(' ') && lbl.len() > 2 {
                        out.push(' ');
                    }
                    out.push_str(lbl);
                }
            }
        }
        let Some(next_start) = end.checked_add(1) else {
            break;
        };
        let Some(next_rest) = after.get(next_start..) else {
            break;
        };
        rest = next_rest;
    }
    out.push_str(&clean_text(rest, codepage).plain);
    out.trim().to_owned()
}

/// Emits a `TOLERANCE` entity as semantic `GeometricTolerance` (+ `Datum` /
/// `DatumSystem` when datum compartments are present) and paired `Presentation`.
pub(crate) fn emit_tolerance(
    rec: &ObjectRecord,
    data: &ToleranceData,
    nctx: &NotesContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
) {
    let origin_wcs = Point3::new(
        data.ins_pt[0] * nctx.scale,
        data.ins_pt[1] * nctx.scale,
        data.ins_pt[2] * nctx.scale,
    );
    let (ax, ay, _az) = arbitrary_axis_frame(data.extrusion);
    let rot_rad =
        if data.x_dir[0].is_finite() && data.x_dir[1].is_finite() && data.x_dir[2].is_finite() {
            let u = data.x_dir[0] * ax[0] + data.x_dir[1] * ax[1] + data.x_dir[2] * ax[2];
            let v = data.x_dir[0] * ay[0] + data.x_dir[1] * ay[1] + data.x_dir[2] * ay[2];
            if u.abs() > MIN_DIR_EPS || v.abs() > MIN_DIR_EPS {
                libm::atan2(v, u)
            } else {
                0.0
            }
        } else {
            0.0
        };
    let frame = plane_transform_from_wcs(origin_wcs, data.extrusion);
    let placement = frame.map(|plane| Placement::Plane {
        plane,
        at: FiniteVector::new([0.0, 0.0]),
        rotation: Angle::new(rot_rad),
    });

    let rows: Vec<&str> = data.text.split('\n').collect();
    let mut display_rows = Vec::with_capacity(rows.len());
    let mut semantics = Vec::new();
    let mut prev_gtol: Option<(cadmpeg_ir::ids::PmiId, GeometricToleranceKind)> = None;

    for (row_idx, row) in rows.iter().enumerate() {
        let comps: Vec<&str> = row.split("%%v").collect();
        let cleaned_comps: Vec<String> = comps
            .iter()
            .map(|c| clean_fcf_compartment(c, nctx.db.codepage))
            .filter(|s| !s.is_empty())
            .collect();
        if !cleaned_comps.is_empty() {
            display_rows.push(cleaned_comps.join(" | "));
        }
        let first_raw = comps.first().copied().unwrap_or("");
        let sym_letters = extract_gdt_letters(first_raw);
        let tol_kind = sym_letters
            .first()
            .copied()
            .and_then(gdt_symbol_kind)
            .unwrap_or_else(|| {
                let fallback_name = cadmpeg_core::text::NonBlankString::new(first_raw.trim())
                    .unwrap_or_else(|| cadmpeg_core::nonblank_const!("fcf"));
                GeometricToleranceKind::Native(NativeName {
                    codec: cadmpeg_core::codec_id!("dwg"),
                    value: NativeNameValue::Text(fallback_name),
                })
            });

        // Parse tolerance zone value + zone form + material modifier from compartment 1.
        let mut magnitude = None;
        let mut modifiers = Vec::new();
        let mut zones = Vec::new();
        if let Some(zone_raw) = comps.get(1) {
            let z_letters = extract_gdt_letters(zone_raw);
            for zl in z_letters {
                match zl.to_ascii_lowercase() {
                    'n' => zones.push(ToleranceZone {
                        form: ToleranceZoneForm::CylindricalOrCircular,
                        projections: Vec::new(),
                    }),
                    'm' => modifiers.push(ToleranceModifier::MaximumMaterialRequirement),
                    'l' => modifiers.push(ToleranceModifier::LeastMaterialRequirement),
                    'p' => modifiers.push(ToleranceModifier::ProjectedZone { length: None }),
                    _ => {}
                }
            }
            let num_text = clean_text(
                &zone_raw
                    .replace("{\\Fgdt;n}", "")
                    .replace("{\\Fgdt;m}", "")
                    .replace("{\\Fgdt;l}", "")
                    .replace("{\\Fgdt;s}", "")
                    .replace("{\\Fgdt;p}", ""),
                nctx.db.codepage,
            )
            .plain;
            if let Ok(raw_val) = num_text.trim().parse::<f64>() {
                if raw_val.is_finite() && raw_val >= 0.0 {
                    if let Some(nn) = NonNegativeReal::new(raw_val * nctx.scale) {
                        magnitude = Some(PmiMagnitude::from_parts(nn, PmiQuantity::Length));
                    }
                }
            }
        }

        // Parse up to three datum reference compartments (2, 3, 4).
        let mut datum_refs = Vec::new();
        for (slot, datum_raw) in comps.iter().skip(2).take(3).enumerate() {
            let d_letters = extract_gdt_letters(datum_raw);
            let mut stripped = (*datum_raw).to_owned();
            for marker in ["{\\Fgdt;m}", "{\\Fgdt;l}", "{\\Fgdt;s}"] {
                stripped = stripped.replace(marker, "");
            }
            let d_name = clean_text(&stripped, nctx.db.codepage).plain;
            let d_name = d_name.trim();
            if d_name.is_empty() {
                continue;
            }
            let d_id = ids::pmi_id(&format!("tol-r{row_idx}-d{slot}"), rec.key);
            let ident = cadmpeg_core::text::NonBlankString::new(d_name);
            let d_ann = PmiAnnotation::new(
                d_id.clone(),
                super::owner_targets(rec, nctx),
                PmiDefinition::Datum {
                    identification: ident,
                },
            );
            ir.model.pmi.push(d_ann);
            let d_mods = d_letters
                .into_iter()
                .filter_map(|c| match c.to_ascii_lowercase() {
                    'm' => Some(DatumModifier::MaximumMaterialRequirement),
                    'l' => Some(DatumModifier::LeastMaterialRequirement),
                    _ => None,
                })
                .collect();
            let precedence = slot
                .checked_add(1)
                .and_then(|v| u32::try_from(v).ok())
                .and_then(NonZeroU32::new)
                .unwrap_or(NonZeroU32::MIN);
            datum_refs.push(DatumReference {
                modifiers: d_mods,
                ..DatumReference::new(d_id, precedence)
            });
        }

        let datum_system = if datum_refs.is_empty() {
            None
        } else {
            let ds_id = ids::pmi_id(&format!("tol-r{row_idx}-ds"), rec.key);
            ir.model.pmi.push(PmiAnnotation::new(
                ds_id.clone(),
                super::owner_targets(rec, nctx),
                PmiDefinition::DatumSystem {
                    references: datum_refs,
                },
            ));
            Some(ds_id)
        };

        let gtol_id = ids::pmi_id(&format!("tol-r{row_idx}"), rec.key);
        let composite_of = prev_gtol
            .as_ref()
            .filter(|(_, prev_kind)| prev_kind == &tol_kind)
            .map(|(id, _)| id.clone());
        let mut gtol_ann = PmiAnnotation::new(
            gtol_id.clone(),
            super::owner_targets(rec, nctx),
            PmiDefinition::GeometricTolerance {
                tolerance: tol_kind.clone(),
                magnitude,
                defined_unit: None,
                defined_area_unit: None,
                defined_area_second_unit: None,
                datum_system,
                modifiers,
                displacement: None,
                maximum_upper: None,
                composite_of,
                zones,
            },
        );
        gtol_ann.name = Some("TOLERANCE".to_owned());
        insert_opt(
            &mut gtol_ann.native_options,
            "dwg:raw_text",
            NativeOption::text(data.text.clone()),
        );
        attach_to_layer(rec, &gtol_id, nctx, ir);
        ir.model.pmi.push(gtol_ann);
        semantics.push(gtol_id.clone());
        prev_gtol = Some((gtol_id, tol_kind));
    }

    let pres_id = ids::pmi_id("tol-pres", rec.key);
    let shown = (!display_rows.is_empty()).then(|| display_rows.join("\n"));
    let mut pres = Presentation::new(shown, placement, semantics);
    pres.form = Some(PresentationForm::Note);
    if let Some(ds) = nctx.dimstyles.get(&data.dimstyle_handle) {
        let th = ds.dimtxt.unwrap_or(0.0) * ds.dimscale.filter(|s| *s > 0.0).unwrap_or(1.0);
        let style_h = ds.dimtxsty.unwrap_or(0);
        pres.text_style = resolve_text_style(
            th * nctx.scale,
            None,
            nctx.styles.get(&style_h).copied(),
            nctx.style_ttf.get(&style_h),
        );
    }
    let mut pres_ann = PmiAnnotation::new(
        pres_id.clone(),
        super::owner_targets(rec, nctx),
        PmiDefinition::Presentation(pres),
    );
    pres_ann.name = Some("TOLERANCE".to_owned());
    insert_opt(
        &mut pres_ann.native_options,
        "dwg:raw_text",
        NativeOption::text(data.text.clone()),
    );
    attach_to_layer(rec, &pres_id, nctx, ir);
    ir.model.pmi.push(pres_ann);
}
