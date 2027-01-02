// SPDX-License-Identifier: Apache-2.0
//! Text, multi-line text, arc-aligned text, reactive text, text styles,
//! fields, and `AutoCAD` control-code cleaning.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::pmi::{
    HorizontalAnchor, Placement, PmiAnnotation, PmiDefinition, Presentation, PresentationForm,
    TextAnchor, TextStyle, VerticalAnchor,
};
use cadmpeg_ir::scalar::{Angle, FiniteReal, FiniteVector, PositiveLength};

use crate::bits::{BitError, DwgColor};
use crate::ids::{self, ObjectKey};
use crate::model::{DwgDatabase, ObjectPayload, ObjectRecord, StyleEntry};
use crate::record::RecordStreams;
use crate::space::arbitrary_axis_frame;

use super::tables::{read_table_value, TableValue};
use super::{
    attach_to_layer, eed_items, insert_opt, plane_transform_from_ocs, EedItem, NotesContext,
};

/// Minimum projected x-axis component magnitude treated as nonzero direction.
const MIN_DIR_EPS: f64 = 1.0e-12;
/// Maximum number of embedded `MTEXT` column heights admitted.
// resource-cap: MAX_COLUMN_HEIGHTS = 1
const MAX_COLUMN_HEIGHTS: usize = 4_096;
/// Maximum number of child fields or objects admitted in one `FIELD` record.
// resource-cap: MAX_FIELD_REFS = 2
const MAX_FIELD_REFS: usize = 65_536;
/// Maximum number of field handles admitted in one `FIELDLIST` record.
// resource-cap: MAX_FIELDLIST_ENTRIES = 1
const MAX_FIELDLIST_ENTRIES: usize = 262_144;

/// Parsed `TEXT` entity payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TextData {
    pub(crate) elevation: f64,
    pub(crate) ins_pt: [f64; 2],
    pub(crate) align_pt: [f64; 2],
    pub(crate) extrusion: [f64; 3],
    pub(crate) thickness: f64,
    pub(crate) oblique: f64,
    pub(crate) rotation: f64,
    pub(crate) height: f64,
    pub(crate) width_factor: f64,
    pub(crate) text: String,
    pub(crate) generation: u16,
    pub(crate) horiz_align: u16,
    pub(crate) vert_align: u16,
    pub(crate) style_handle: u64,
}

/// Column layout stored in R2018+ `MTEXT` embedded annotative data.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MtextColumns {
    pub(crate) column_type: u16,
    pub(crate) count_or_heights: u32,
    pub(crate) width: f64,
    pub(crate) gutter: f64,
    pub(crate) auto_height: bool,
    pub(crate) flow_reversed: bool,
    pub(crate) heights: Vec<f64>,
}

/// Parsed `MTEXT` entity payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MtextData {
    pub(crate) ins_pt: [f64; 3],
    pub(crate) extrusion: [f64; 3],
    pub(crate) x_axis_dir: [f64; 3],
    pub(crate) rect_width: f64,
    pub(crate) rect_height: Option<f64>,
    pub(crate) text_height: f64,
    pub(crate) attachment: u16,
    pub(crate) flow_dir: u16,
    pub(crate) extents_height: f64,
    pub(crate) extents_width: f64,
    pub(crate) text: String,
    pub(crate) style_handle: u64,
    pub(crate) linespace_style: Option<u16>,
    pub(crate) linespace_factor: Option<f64>,
    pub(crate) bg_fill_flag: Option<u32>,
    pub(crate) bg_fill_scale: Option<f64>,
    pub(crate) bg_fill_color: Option<DwgColor>,
    pub(crate) bg_fill_trans: Option<u32>,
    pub(crate) columns: Option<MtextColumns>,
}

/// Parsed `RTEXT` entity payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RtextData {
    pub(crate) pt: [f64; 3],
    pub(crate) extrusion: [f64; 3],
    pub(crate) rotation: f64,
    pub(crate) height: f64,
    pub(crate) flags: u16,
    pub(crate) text: String,
    pub(crate) style_handle: u64,
}

/// Parsed `ARCALIGNEDTEXT` entity payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ArcAlignedTextData {
    pub(crate) text_size: String,
    pub(crate) xscale: String,
    pub(crate) char_spacing: String,
    pub(crate) style_name: String,
    pub(crate) font_name: String,
    pub(crate) bigfont_name: String,
    pub(crate) text: String,
    pub(crate) offset_from_arc: String,
    pub(crate) right_offset: String,
    pub(crate) left_offset: String,
    pub(crate) center: [f64; 3],
    pub(crate) radius: f64,
    pub(crate) start_angle: f64,
    pub(crate) end_angle: f64,
    pub(crate) extrusion: [f64; 3],
    pub(crate) color: u32,
    pub(crate) charset: u16,
    pub(crate) pitch_and_family: u16,
    pub(crate) is_shx: u16,
    pub(crate) is_bold: u16,
    pub(crate) is_italic: u16,
    pub(crate) is_underlined: u16,
    pub(crate) alignment: u16,
    pub(crate) is_reverse: u16,
    pub(crate) wizard_flag: u16,
    pub(crate) text_position: u16,
    pub(crate) text_direction: u16,
    pub(crate) arc_handle: u64,
}

/// Parsed `FIELD` object payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FieldData {
    pub(crate) id: String,
    pub(crate) code: String,
    pub(crate) format: Option<String>,
    pub(crate) eval_opt: u32,
    pub(crate) filing_opt: u32,
    pub(crate) field_state: u32,
    pub(crate) eval_status: u32,
    pub(crate) eval_err: u32,
    pub(crate) eval_err_msg: String,
    pub(crate) value: TableValue,
    pub(crate) value_string: String,
    pub(crate) child_values: Vec<(String, TableValue)>,
    pub(crate) children: Vec<u64>,
    pub(crate) objects: Vec<u64>,
}

/// Parsed `FIELDLIST` object payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FieldListData {
    pub(crate) fields: Vec<u64>,
}

/// TrueType metadata decoded from a `STYLE` record's `ACAD` extended data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StyleTtfInfo {
    pub(crate) typeface: String,
    pub(crate) flags: Option<i32>,
}

/// Reads `COMMON_TABLE_FLAGS` shared by `STYLE` and `DIMSTYLE`.
pub(crate) fn read_common_table_flags(
    rec: &mut RecordStreams<'_>,
) -> Result<(String, bool, u16, bool), BitError> {
    let name = rec.read_string()?;
    if rec.version.is_at_least_r2007() {
        let is_xref_resolved = rec.data.read_bs()?;
        let is_xref_dep = is_xref_resolved == 256;
        Ok((name, true, is_xref_resolved, is_xref_dep))
    } else {
        let is_xref_ref = rec.data.read_b()?;
        let is_xref_resolved = rec.data.read_bs()?;
        let is_xref_dep = rec.data.read_b()?;
        Ok((name, is_xref_ref, is_xref_resolved, is_xref_dep))
    }
}

/// Parses a `STYLE` (`0x35`) table record.
pub(crate) fn parse_style(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let (name, _xref_ref, _xref_resolved, _xref_dep) = read_common_table_flags(rec)?;
    let is_shape = rec.data.read_b()?;
    let is_vertical = rec.data.read_b()?;
    let fixed_height = rec.data.read_bd()?;
    let width_factor = rec.data.read_bd()?;
    let oblique_angle = rec.data.read_bd()?;
    let generation = rec.data.read_rc()?;
    let last_height = rec.data.read_bd()?;
    let font_file = rec.read_string()?;
    let bigfont_file = rec.read_string()?;
    let _xref_handle = rec.read_handle()?;
    let mut flags = generation;
    if is_shape {
        flags |= 0x01;
    }
    if is_vertical {
        flags |= 0x04;
    }
    Ok(ObjectPayload::Style(Box::new(StyleEntry {
        key: Some(ObjectKey::Handle(rec.common.handle())),
        name,
        fixed_height,
        width_factor,
        oblique_angle,
        font_file,
        bigfont_file,
        flags,
        last_height: Some(last_height),
    })))
}

/// Parses a `TEXT` (`0x01`) entity record.
pub(crate) fn parse_text(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let (
        elevation,
        ins_pt,
        align_pt,
        extrusion,
        thickness,
        oblique,
        rotation,
        height,
        width_factor,
        text,
        generation,
        horiz_align,
        vert_align,
    ) = if rec.version.is_at_least_r2000() {
        let flags = rec.data.read_rc()?;
        let elevation = if (flags & 0x01) != 0 {
            0.0
        } else {
            rec.data.read_rd()?
        };
        let ins_pt = rec.data.read_2rd()?;
        let align_pt = if (flags & 0x02) != 0 {
            ins_pt
        } else {
            [rec.data.read_dd(ins_pt[0])?, rec.data.read_dd(ins_pt[1])?]
        };
        let extrusion = rec.data.read_be()?;
        let thickness = rec.data.read_bt()?;
        let oblique = if (flags & 0x04) != 0 {
            0.0
        } else {
            rec.data.read_rd()?
        };
        let rotation = if (flags & 0x08) != 0 {
            0.0
        } else {
            rec.data.read_rd()?
        };
        let height = rec.data.read_rd()?;
        let width_factor = if (flags & 0x10) != 0 {
            1.0
        } else {
            rec.data.read_rd()?
        };
        let text = rec.read_string()?;
        let generation = if (flags & 0x20) != 0 {
            0
        } else {
            rec.data.read_bs()?
        };
        let horiz_align = if (flags & 0x40) != 0 {
            0
        } else {
            rec.data.read_bs()?
        };
        let vert_align = if (flags & 0x80) != 0 {
            0
        } else {
            rec.data.read_bs()?
        };
        (
            elevation,
            ins_pt,
            align_pt,
            extrusion,
            thickness,
            oblique,
            rotation,
            height,
            width_factor,
            text,
            generation,
            horiz_align,
            vert_align,
        )
    } else {
        let elevation = rec.data.read_bd()?;
        let ins_pt = rec.data.read_2rd()?;
        let align_pt = rec.data.read_2rd()?;
        let extrusion = rec.data.read_3bd()?;
        let thickness = rec.data.read_bd()?;
        let oblique = rec.data.read_bd()?;
        let rotation = rec.data.read_bd()?;
        let height = rec.data.read_bd()?;
        let width_factor = rec.data.read_bd()?;
        let text = rec.read_string()?;
        let generation = rec.data.read_bs()?;
        let horiz_align = rec.data.read_bs()?;
        let vert_align = rec.data.read_bs()?;
        (
            elevation,
            ins_pt,
            align_pt,
            extrusion,
            thickness,
            oblique,
            rotation,
            height,
            width_factor,
            text,
            generation,
            horiz_align,
            vert_align,
        )
    };
    let style_handle = rec.read_handle()?;
    Ok(ObjectPayload::Slice(Box::new(TextData {
        elevation,
        ins_pt,
        align_pt,
        extrusion,
        thickness,
        oblique,
        rotation,
        height,
        width_factor,
        text,
        generation,
        horiz_align,
        vert_align,
        style_handle,
    })))
}

/// Parses an `MTEXT` (`0x2C`) entity record including R2018+ columns.
pub(crate) fn parse_mtext(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    Ok(ObjectPayload::Slice(Box::new(parse_mtext_body(rec)?)))
}

/// Parses an `MTEXT` body from `rec`, reusable for embedded multi-line
/// `ATTDEF`/`ATTRIB` payloads in `AC1032`.
pub(crate) fn parse_mtext_body(rec: &mut RecordStreams<'_>) -> Result<MtextData, BitError> {
    let ins_pt = rec.data.read_3bd()?;
    let extrusion = rec.data.read_3bd()?;
    let x_axis_dir = rec.data.read_3bd()?;
    let rect_width = rec.data.read_bd()?;
    let rect_height = if rec.version.is_at_least_r2007() {
        Some(rec.data.read_bd()?)
    } else {
        None
    };
    let text_height = rec.data.read_bd()?;
    let attachment = rec.data.read_bs()?;
    let flow_dir = rec.data.read_bs()?;
    let extents_height = rec.data.read_bd()?;
    let extents_width = rec.data.read_bd()?;
    let text = rec.read_string()?;
    let style_handle = rec.read_handle()?;
    let (linespace_style, linespace_factor) = if rec.version.is_at_least_r2000() {
        let ls = rec.data.read_bs()?;
        let lf = rec.data.read_bd()?;
        let _unk = rec.data.read_b()?;
        (Some(ls), Some(lf))
    } else {
        (None, None)
    };
    let (bg_fill_flag, bg_fill_scale, bg_fill_color, bg_fill_trans) =
        if rec.version.is_at_least_r2004() {
            let flag = rec.data.read_bl()?;
            let mask = if rec.version.is_at_least_r2018() {
                0x11
            } else {
                0x01
            };
            if (flag & mask) != 0 {
                let scale = rec.data.read_bd()?;
                let color = rec.read_cmc()?;
                let trans = rec.data.read_bl()?;
                (Some(flag), Some(scale), Some(color), Some(trans))
            } else {
                (Some(flag), None, None, None)
            }
        } else {
            (None, None, None, None)
        };
    let columns = if rec.version.is_at_least_r2018() {
        let is_not_annotative = rec.data.read_b()?;
        if is_not_annotative {
            let _class_version = rec.data.read_bs()?;
            let _default_flag = rec.data.read_b()?;
            let _appid = rec.read_handle()?;
            let _ignore_attachment = rec.data.read_bl()?;
            let _emb_x_axis = rec.data.read_3bd()?;
            let _emb_ins_pt = rec.data.read_3bd()?;
            let _emb_rect_w = rec.data.read_bd()?;
            let _emb_rect_h = rec.data.read_bd()?;
            let _emb_ext_w = rec.data.read_bd()?;
            let _emb_ext_h = rec.data.read_bd()?;
            let column_type = rec.data.read_bs()?;
            if matches!(column_type, 1 | 2) {
                let count_or_heights = rec.data.read_bl()?;
                let width = rec.data.read_bd()?;
                let gutter = rec.data.read_bd()?;
                let auto_height = rec.data.read_b()?;
                let flow_reversed = rec.data.read_b()?;
                let mut heights = Vec::new();
                if column_type == 2 && !auto_height {
                    let count = cadmpeg_core::decode::index_from_u32(count_or_heights);
                    if count > MAX_COLUMN_HEIGHTS {
                        return Err(BitError::InvalidLength);
                    }
                    // Each BD takes at least 2 bits (code 10 = 0.0 / 01 = 1.0).
                    if count
                        .checked_mul(2)
                        .is_none_or(|bits| bits > rec.data.remaining())
                    {
                        return Err(BitError::Eof);
                    }
                    heights
                        .try_reserve_exact(count)
                        .map_err(|_| BitError::InvalidLength)?;
                    for _ in 0..count {
                        heights.push(rec.data.read_bd()?);
                    }
                }
                Some(MtextColumns {
                    column_type,
                    count_or_heights,
                    width,
                    gutter,
                    auto_height,
                    flow_reversed,
                    heights,
                })
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    Ok(MtextData {
        ins_pt,
        extrusion,
        x_axis_dir,
        rect_width,
        rect_height,
        text_height,
        attachment,
        flow_dir,
        extents_height,
        extents_width,
        text,
        style_handle,
        linespace_style,
        linespace_factor,
        bg_fill_flag,
        bg_fill_scale,
        bg_fill_color,
        bg_fill_trans,
        columns,
    })
}

/// Parses an `RTEXT` entity record.
pub(crate) fn parse_rtext(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let pt = rec.data.read_3bd()?;
    let extrusion = rec.data.read_3bd()?;
    let rotation = rec.data.read_bd()?;
    let height = rec.data.read_bd()?;
    let flags = rec.data.read_bs()?;
    let text = rec.read_string()?;
    let style_handle = rec.read_handle()?;
    Ok(ObjectPayload::Slice(Box::new(RtextData {
        pt,
        extrusion,
        rotation,
        height,
        flags,
        text,
        style_handle,
    })))
}

/// Parses an `ARCALIGNEDTEXT` entity record.
pub(crate) fn parse_arcalignedtext(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let text_size = rec.read_string()?;
    let xscale = rec.read_string()?;
    let char_spacing = rec.read_string()?;
    let style_name = rec.read_string()?;
    let font_name = rec.read_string()?;
    let bigfont_name = rec.read_string()?;
    let text = rec.read_string()?;
    let offset_from_arc = rec.read_string()?;
    let right_offset = rec.read_string()?;
    let left_offset = rec.read_string()?;
    let center = rec.data.read_3bd()?;
    let radius = rec.data.read_bd()?;
    let start_angle = rec.data.read_bd()?;
    let end_angle = rec.data.read_bd()?;
    let extrusion = rec.data.read_3bd()?;
    let color = rec.data.read_bl()?;
    let charset = rec.data.read_bs()?;
    let pitch_and_family = rec.data.read_bs()?;
    let is_shx = rec.data.read_bs()?;
    let is_bold = rec.data.read_bs()?;
    let is_italic = rec.data.read_bs()?;
    let is_underlined = rec.data.read_bs()?;
    let alignment = rec.data.read_bs()?;
    let is_reverse = rec.data.read_bs()?;
    let wizard_flag = rec.data.read_bs()?;
    let text_position = rec.data.read_bs()?;
    let text_direction = rec.data.read_bs()?;
    let arc_handle = rec.read_handle()?;
    Ok(ObjectPayload::Slice(Box::new(ArcAlignedTextData {
        text_size,
        xscale,
        char_spacing,
        style_name,
        font_name,
        bigfont_name,
        text,
        offset_from_arc,
        right_offset,
        left_offset,
        center,
        radius,
        start_angle,
        end_angle,
        extrusion,
        color,
        charset,
        pitch_and_family,
        is_shx,
        is_bold,
        is_italic,
        is_underlined,
        alignment,
        is_reverse,
        wizard_flag,
        text_position,
        text_direction,
        arc_handle,
    })))
}

/// Parses a `FIELD` object record.
pub(crate) fn parse_field(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let id = rec.read_string()?;
    let code = rec.read_string()?;
    let num_children = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    let num_objects = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if num_children > MAX_FIELD_REFS || num_objects > MAX_FIELD_REFS {
        return Err(BitError::InvalidLength);
    }
    let format = if rec.version.is_at_least_r2007() {
        None
    } else {
        Some(rec.data.read_tv()?)
    };
    let eval_opt = rec.data.read_bl()?;
    let filing_opt = rec.data.read_bl()?;
    let field_state = rec.data.read_bl()?;
    let eval_status = rec.data.read_bl()?;
    let eval_err = rec.data.read_bl()?;
    let eval_err_msg = rec.read_string()?;
    let value = read_table_value(rec)?;
    let value_string = rec.read_string()?;
    let _value_string_len = rec.data.read_bl()?;
    let num_child_vals = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if num_child_vals > MAX_FIELD_REFS {
        return Err(BitError::InvalidLength);
    }
    let mut child_values = Vec::with_capacity(num_child_vals.min(32));
    for _ in 0..num_child_vals {
        let key = rec.read_string()?;
        let val = read_table_value(rec)?;
        child_values.push((key, val));
    }
    let mut children = Vec::with_capacity(num_children.min(32));
    for _ in 0..num_children {
        children.push(rec.read_handle()?);
    }
    let mut objects = Vec::with_capacity(num_objects.min(32));
    for _ in 0..num_objects {
        objects.push(rec.read_handle()?);
    }
    Ok(ObjectPayload::Slice(Box::new(FieldData {
        id,
        code,
        format,
        eval_opt,
        filing_opt,
        field_state,
        eval_status,
        eval_err,
        eval_err_msg,
        value,
        value_string,
        child_values,
        children,
        objects,
    })))
}

/// Parses a `FIELDLIST` object record.
pub(crate) fn parse_fieldlist(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let count = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if count > MAX_FIELDLIST_ENTRIES {
        return Err(BitError::InvalidLength);
    }
    let _unknown = rec.data.read_b()?;
    let mut fields = Vec::with_capacity(count.min(64));
    for _ in 0..count {
        fields.push(rec.read_handle()?);
    }
    Ok(ObjectPayload::Slice(Box::new(FieldListData { fields })))
}

/// Extracts TrueType typeface name and flags from a `STYLE` record's `ACAD` EED.
pub(crate) fn extract_style_ttf(
    rec: &ObjectRecord,
    db: &DwgDatabase,
    app_names: &HashMap<u64, String>,
) -> Option<StyleTtfInfo> {
    let eed = match &rec.common {
        crate::record::CommonData::Object(o) => &o.eed,
        crate::record::CommonData::Entity(e) => &e.eed,
    };
    let ver = db.version?;
    for chunk in eed {
        let app_h = chunk.app_handle.resolve(rec.handle);
        let Some(app) = app_names.get(&app_h) else {
            continue;
        };
        if !app.eq_ignore_ascii_case("ACAD") {
            continue;
        }
        let items = eed_items(&chunk.bytes, ver, db.codepage);
        let mut typeface = None;
        let mut flags = None;
        for item in items {
            match item {
                EedItem::String(s) if typeface.is_none() && !s.is_empty() => typeface = Some(s),
                EedItem::Int32(v) if flags.is_none() => flags = Some(v),
                _ => {}
            }
        }
        if let Some(typeface) = typeface {
            return Some(StyleTtfInfo { typeface, flags });
        }
    }
    None
}

/// Maximum distinct `FIELD` nodes visited while evaluating one annotation field.
// resource-cap: MAX_FIELD_NODES = 1
const MAX_FIELD_NODES: usize = 1_024;

/// Maximum UTF-8 bytes accumulated while evaluating nested `FIELD` text.
// resource-cap: MAX_FIELD_TEXT_BYTES = 2
const MAX_FIELD_TEXT_BYTES: usize = 64 * 1024;

/// Resolves the evaluated text of a `FIELD` attached via `xdic -> ACAD_FIELD -> TEXT`.
pub(crate) fn resolve_entity_field_text(
    rec: &ObjectRecord,
    db: &DwgDatabase,
    fields: &HashMap<u64, &FieldData>,
) -> Option<String> {
    let xdic_h = rec.common.xdic()?;
    let ObjectPayload::Dictionary(xdic) = &db.resolve_handle(xdic_h)?.payload else {
        return None;
    };
    let acad_field_h = xdic
        .entries
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("ACAD_FIELD"))?
        .1;
    let ObjectPayload::Dictionary(acad_field) = &db.resolve_handle(acad_field_h)?.payload else {
        return None;
    };
    let text_field_h = acad_field
        .entries
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("TEXT"))?
        .1;
    let mut active = std::collections::HashSet::new();
    let mut memo = HashMap::new();
    let mut budget = MAX_FIELD_NODES;
    field_evaluated_text(
        text_field_h,
        fields.get(&text_field_h)?,
        fields,
        0,
        &mut active,
        &mut memo,
        &mut budget,
    )
}

/// Returns evaluated text for a `FIELD`, falling back to concatenated child fields
/// with cycle protection, memoization, node budget, and output byte cap.
pub(crate) fn field_evaluated_text(
    handle: u64,
    field: &FieldData,
    fields: &HashMap<u64, &FieldData>,
    depth: usize,
    active: &mut std::collections::HashSet<u64>,
    memo: &mut HashMap<u64, Option<String>>,
    node_budget: &mut usize,
) -> Option<String> {
    if depth > 16 || *node_budget == 0 {
        return None;
    }
    let next_budget = node_budget.checked_sub(1)?;
    if let Some(cached) = memo.get(&handle) {
        return cached.clone();
    }
    if !active.insert(handle) {
        return None;
    }
    *node_budget = next_budget;
    let result = if !field.value_string.is_empty() {
        let mut s = field.value_string.clone();
        if s.len() > MAX_FIELD_TEXT_BYTES {
            let mut cut = MAX_FIELD_TEXT_BYTES;
            while cut > 0 && !s.is_char_boundary(cut) {
                let Some(prev) = cut.checked_sub(1) else {
                    break;
                };
                cut = prev;
            }
            s.truncate(cut);
        }
        Some(s)
    } else if let Some(mut s) = field.value.display_text().filter(|s| !s.is_empty()) {
        if s.len() > MAX_FIELD_TEXT_BYTES {
            let mut cut = MAX_FIELD_TEXT_BYTES;
            while cut > 0 && !s.is_char_boundary(cut) {
                let Some(prev) = cut.checked_sub(1) else {
                    break;
                };
                cut = prev;
            }
            s.truncate(cut);
        }
        Some(s)
    } else if !field.children.is_empty() {
        let mut combined = String::new();
        for &ch in &field.children {
            if combined.len() >= MAX_FIELD_TEXT_BYTES || *node_budget == 0 {
                break;
            }
            if let Some(child) = fields.get(&ch) {
                let Some(next_depth) = depth.checked_add(1) else {
                    break;
                };
                if let Some(s) =
                    field_evaluated_text(ch, child, fields, next_depth, active, memo, node_budget)
                {
                    let Some(rem) = MAX_FIELD_TEXT_BYTES.checked_sub(combined.len()) else {
                        break;
                    };
                    if s.len() <= rem {
                        combined.push_str(&s);
                    } else {
                        let mut cut = rem;
                        while cut > 0 && !s.is_char_boundary(cut) {
                            let Some(prev) = cut.checked_sub(1) else {
                                break;
                            };
                            cut = prev;
                        }
                        if let Some(prefix) = s.get(..cut) {
                            combined.push_str(prefix);
                        }
                        break;
                    }
                }
            }
        }
        (!combined.is_empty()).then_some(combined)
    } else {
        None
    };
    active.remove(&handle);
    memo.insert(handle, result.clone());
    result
}

/// Result of cleaning `AutoCAD` `TEXT` / `MTEXT` formatting and control codes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CleanedText {
    pub(crate) plain: String,
    pub(crate) font_family: Option<String>,
}

/// Decodes `AutoCAD` inline control codes (`%%c`, `\P`, `\S`, `\U+XXXX`,
/// `\M+nXXXX`, fonts, colours, alignment, paragraph specs) into readable text.
pub(crate) fn clean_text(raw: &str, codepage: u16) -> CleanedText {
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::with_capacity(raw.len());
    let mut font_family: Option<String> = None;
    let mut i: usize = 0;

    while let Some(rest) = chars.get(i..) {
        let Some(&ch) = rest.first() else {
            break;
        };
        if ch == '\r' {
            out.push('\n');
            let step: usize = if rest.get(1) == Some(&'\n') { 2 } else { 1 };
            let Some(next_i) = i.checked_add(step) else {
                break;
            };
            i = next_i;
            continue;
        }
        if let &['%', '%', code, ..] = rest {
            match code {
                'c' | 'C' => {
                    out.push('Ø');
                    let Some(next_i) = i.checked_add(3) else {
                        break;
                    };
                    i = next_i;
                    continue;
                }
                'd' | 'D' => {
                    out.push('°');
                    let Some(next_i) = i.checked_add(3) else {
                        break;
                    };
                    i = next_i;
                    continue;
                }
                'p' | 'P' => {
                    out.push('±');
                    let Some(next_i) = i.checked_add(3) else {
                        break;
                    };
                    i = next_i;
                    continue;
                }
                '%' => {
                    out.push('%');
                    let Some(next_i) = i.checked_add(3) else {
                        break;
                    };
                    i = next_i;
                    continue;
                }
                'u' | 'U' | 'o' | 'O' | 'k' | 'K' => {
                    let Some(next_i) = i.checked_add(3) else {
                        break;
                    };
                    i = next_i;
                    continue;
                }
                d if d.is_ascii_digit() => {
                    if let Some(byte) = rest.get(2..).and_then(parse_dec3) {
                        if byte < 0x80 {
                            out.push(char::from(byte));
                        } else {
                            out.push_str(&crate::bits::decode_codepage_bytes(&[byte], codepage));
                        }
                        let Some(next_i) = i.checked_add(5) else {
                            break;
                        };
                        i = next_i;
                        continue;
                    }
                }
                _ => {}
            }
        }
        if let &['\\', next, ..] = rest {
            match next {
                '\\' | '{' | '}' => {
                    out.push(next);
                    let Some(next_i) = i.checked_add(2) else {
                        break;
                    };
                    i = next_i;
                    continue;
                }
                'P' | 'N' | 'X' => {
                    out.push('\n');
                    let Some(next_i) = i.checked_add(2) else {
                        break;
                    };
                    i = next_i;
                    continue;
                }
                '~' => {
                    out.push(' ');
                    let Some(next_i) = i.checked_add(2) else {
                        break;
                    };
                    i = next_i;
                    continue;
                }
                'L' | 'l' | 'O' | 'o' | 'K' | 'k' => {
                    let Some(next_i) = i.checked_add(2) else {
                        break;
                    };
                    i = next_i;
                    continue;
                }
                'U' if rest.get(2) == Some(&'+') => {
                    if let Some(u1) = rest.get(3..7).and_then(parse_hex4) {
                        if let Some(decoded) = rest
                            .get(7..14)
                            .filter(|&tail| tail.starts_with(&['\\', 'U', '+']))
                            .and_then(|tail| tail.get(3..7))
                            .and_then(parse_hex4)
                            .and_then(|u2| decode_surrogate_pair(u1, u2))
                        {
                            out.push(decoded);
                            let Some(next_i) = i.checked_add(14) else {
                                break;
                            };
                            i = next_i;
                            continue;
                        }
                        if let Some(decoded) = char::from_u32(u32::from(u1)) {
                            out.push(decoded);
                            let Some(next_i) = i.checked_add(7) else {
                                break;
                            };
                            i = next_i;
                            continue;
                        }
                    }
                }
                'M' if rest.get(2) == Some(&'+') => {
                    if let Some(decoded) = rest
                        .get(3)
                        .zip(rest.get(4..8).and_then(parse_hex4))
                        .and_then(|(&page_ch, word)| decode_mif_escape(page_ch, word))
                    {
                        out.push_str(&decoded);
                        let Some(next_i) = i.checked_add(8) else {
                            break;
                        };
                        i = next_i;
                        continue;
                    }
                }
                'S' => {
                    if let Some((body, next_i)) = i.checked_add(2).and_then(|start| {
                        let semi = find_semicolon(&chars, start)?;
                        let body: String = chars.get(start..semi)?.iter().collect();
                        Some((body, semi.checked_add(1)?))
                    }) {
                        out.push_str(&clean_stacked_fraction(&body));
                        i = next_i;
                        continue;
                    }
                }
                'f' | 'F' => {
                    if let Some((spec, next_i)) = i.checked_add(2).and_then(|start| {
                        let semi = find_semicolon(&chars, start)?;
                        let spec: String = chars.get(start..semi)?.iter().collect();
                        Some((spec, semi.checked_add(1)?))
                    }) {
                        if font_family.is_none() {
                            let name = spec.split('|').next().unwrap_or("").trim();
                            if !name.is_empty() {
                                font_family = Some(name.to_owned());
                            }
                        }
                        i = next_i;
                        continue;
                    }
                }
                'C' | 'c' | 'H' | 'W' | 'T' | 'Q' | 'A' | 'p' => {
                    if let Some(next_i) = i
                        .checked_add(2)
                        .and_then(|start| find_semicolon(&chars, start))
                        .and_then(|semi| semi.checked_add(1))
                    {
                        i = next_i;
                        continue;
                    }
                }
                _ => {}
            }
        }
        if ch == '{' || ch == '}' {
            let Some(next_i) = i.checked_add(1) else {
                break;
            };
            i = next_i;
            continue;
        }
        out.push(ch);
        let Some(next_i) = i.checked_add(1) else {
            break;
        };
        i = next_i;
    }

    CleanedText {
        plain: out,
        font_family,
    }
}

fn parse_dec3(slice: &[char]) -> Option<u8> {
    let &[d0, d1, d2, ..] = slice else {
        return None;
    };
    let a = d0.to_digit(10)?;
    let b = d1.to_digit(10)?;
    let c = d2.to_digit(10)?;
    let val = a
        .checked_mul(100)?
        .checked_add(b.checked_mul(10)?)?
        .checked_add(c)?;
    u8::try_from(val).ok()
}

fn decode_surrogate_pair(u1: u16, u2: u16) -> Option<char> {
    if !(0xD800..=0xDBFF).contains(&u1) || !(0xDC00..=0xDFFF).contains(&u2) {
        return None;
    }
    let hi = u32::from(u1.checked_sub(0xD800_u16)?);
    let lo = u32::from(u2.checked_sub(0xDC00_u16)?);
    let cp = 0x1_0000_u32.checked_add(hi << 10)?.checked_add(lo)?;
    char::from_u32(cp)
}

fn parse_hex4(slice: &[char]) -> Option<u16> {
    let &[a, b, c, d, ..] = slice else {
        return None;
    };
    let mut val = 0_u16;
    for ch in [a, b, c, d] {
        val = (val << 4) | u16::try_from(ch.to_digit(16)?).ok()?;
    }
    Some(val)
}

fn find_semicolon(chars: &[char], start: usize) -> Option<usize> {
    (start..chars.len()).find(|&idx| chars[idx] == ';')
}

fn decode_mif_escape(page_ch: char, word: u16) -> Option<String> {
    let encoding = match page_ch {
        '1' => encoding_rs::SHIFT_JIS,
        '2' => encoding_rs::BIG5,
        '3' => encoding_rs::EUC_KR,
        '5' => encoding_rs::GBK,
        _ => return None,
    };
    let bytes = word.to_be_bytes();
    let (decoded, _, had_errors) = encoding.decode(&bytes);
    if had_errors {
        None
    } else {
        Some(decoded.into_owned())
    }
}

fn clean_stacked_fraction(body: &str) -> String {
    if let Some((num, den)) = body.split_once('#') {
        format!("{}/{}", num.trim(), den.trim())
    } else if let Some((num, den)) = body.split_once('/') {
        format!("{}/{}", num.trim(), den.trim())
    } else if let Some((num, den)) = body.split_once('^') {
        let num = num.trim();
        let den = den.trim();
        if num.is_empty() {
            den.to_owned()
        } else if den.is_empty() {
            num.to_owned()
        } else {
            format!("{num}/{den}")
        }
    } else {
        body.to_owned()
    }
}

/// Resolves a CADIR [`TextStyle`] from height (already in mm), an inline font
/// override, a `STYLE` table entry, and optional `ACAD` EED TrueType typeface.
pub(crate) fn resolve_text_style(
    height_mm: f64,
    inline_font: Option<&str>,
    style: Option<&StyleEntry>,
    ttf: Option<&StyleTtfInfo>,
) -> Option<TextStyle> {
    let height = if height_mm.is_finite() && height_mm > 0.0 {
        PositiveLength::new(height_mm)
    } else {
        None
    };
    let font_family = inline_font
        .filter(|s| !s.is_empty())
        .or_else(|| ttf.map(|t| t.typeface.as_str()).filter(|s| !s.is_empty()))
        .or_else(|| {
            style
                .map(|s| s.font_file.as_str())
                .filter(|s| !s.is_empty())
        })
        .map(str::to_owned);
    if height.is_none() && font_family.is_none() {
        return None;
    }
    Some(TextStyle {
        height,
        font_family,
        ..TextStyle::new()
    })
}

fn text_anchor_from_align(horiz: u16, vert: u16) -> TextAnchor {
    let horizontal = match horiz {
        1 | 4 => HorizontalAnchor::Center,
        2 => HorizontalAnchor::Right,
        _ => HorizontalAnchor::Left,
    };
    let vertical = match (horiz, vert) {
        (4, _) => VerticalAnchor::Middle,
        (_, 3) => VerticalAnchor::Top,
        (_, 2) => VerticalAnchor::Middle,
        (_, 1) => VerticalAnchor::Bottom,
        _ => VerticalAnchor::Baseline,
    };
    TextAnchor {
        horizontal,
        vertical,
    }
}

fn mtext_anchor_from_attachment(attachment: u16) -> Option<TextAnchor> {
    let (horizontal, vertical) = match attachment {
        1 => (HorizontalAnchor::Left, VerticalAnchor::Top),
        2 => (HorizontalAnchor::Center, VerticalAnchor::Top),
        3 => (HorizontalAnchor::Right, VerticalAnchor::Top),
        4 => (HorizontalAnchor::Left, VerticalAnchor::Middle),
        5 => (HorizontalAnchor::Center, VerticalAnchor::Middle),
        6 => (HorizontalAnchor::Right, VerticalAnchor::Middle),
        7 => (HorizontalAnchor::Left, VerticalAnchor::Bottom),
        8 => (HorizontalAnchor::Center, VerticalAnchor::Bottom),
        9 => (HorizontalAnchor::Right, VerticalAnchor::Bottom),
        _ => return None,
    };
    Some(TextAnchor {
        horizontal,
        vertical,
    })
}

/// Emits a `TEXT` entity into `ir.pmi.annotations`.
pub(crate) fn emit_text(
    rec: &ObjectRecord,
    data: &TextData,
    nctx: &NotesContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
) {
    let cleaned = clean_text(&data.text, nctx.db.codepage);
    let evaluated = resolve_entity_field_text(rec, nctx.db, &nctx.fields);
    let shown = evaluated.as_deref().map_or_else(
        || cleaned.plain.clone(),
        |s| clean_text(s, nctx.db.codepage).plain,
    );
    let use_align = matches!(data.horiz_align, 1 | 2 | 4) || data.vert_align != 0;
    let pt2 = if use_align {
        data.align_pt
    } else {
        data.ins_pt
    };
    let origin_ocs = [pt2[0], pt2[1], data.elevation];
    let frame = plane_transform_from_ocs(origin_ocs, data.extrusion, nctx.scale);
    let rotation = Angle::new(data.rotation);
    let placement = frame.map(|plane| Placement::Plane {
        plane,
        at: FiniteVector::new([0.0, 0.0]),
        rotation,
    });
    let mut pres = Presentation::new(Some(shown), placement, Vec::new());
    pres.form = Some(PresentationForm::Note);
    pres.anchor = Some(text_anchor_from_align(data.horiz_align, data.vert_align));
    let style = nctx.styles.get(&data.style_handle).copied();
    let ttf = nctx.style_ttf.get(&data.style_handle);
    pres.text_style = resolve_text_style(
        data.height * nctx.scale,
        cleaned.font_family.as_deref(),
        style,
        ttf,
    );

    let id = ids::pmi_id("text", rec.key);
    let mut ann = PmiAnnotation::new(
        id.clone(),
        super::owner_targets(rec, nctx),
        PmiDefinition::Presentation(pres),
    );
    ann.name = Some("TEXT".to_owned());
    insert_opt(
        &mut ann.native_options,
        "dwg:raw_text",
        NativeOption::text(data.text.clone()),
    );
    if let Some(ev) = evaluated {
        insert_opt(
            &mut ann.native_options,
            "dwg:field_text",
            NativeOption::text(ev),
        );
    }
    if data.width_factor != 1.0 && data.width_factor.is_finite() {
        if let Some(v) = FiniteReal::new(data.width_factor) {
            insert_opt(
                &mut ann.source_settings,
                "dwg:width_factor",
                NativeOption::Real(Dimension::Literal(v)),
            );
        }
    }
    if data.oblique != 0.0 {
        if let Some(a) = Angle::new(data.oblique) {
            insert_opt(
                &mut ann.source_settings,
                "dwg:oblique_angle",
                NativeOption::Angle(Dimension::Literal(a)),
            );
        }
    }
    if let Some(s) = style {
        insert_opt(
            &mut ann.source_settings,
            "dwg:style_name",
            NativeOption::text(s.name.clone()),
        );
        if !s.bigfont_file.is_empty() {
            insert_opt(
                &mut ann.source_settings,
                "dwg:bigfont_file",
                NativeOption::text(s.bigfont_file.clone()),
            );
        }
    }
    if let Some(t) = ttf {
        if let Some(flags) = t.flags {
            insert_opt(
                &mut ann.source_settings,
                "dwg:ttf_flags",
                NativeOption::Integer(Dimension::Literal(i64::from(flags))),
            );
        }
    }
    if data.generation != 0 {
        insert_opt(
            &mut ann.source_settings,
            "dwg:generation",
            NativeOption::Integer(Dimension::Literal(i64::from(data.generation))),
        );
    }
    attach_to_layer(rec, &id, nctx, ir);
    ir.model.pmi.push(ann);
}

/// Emits an `MTEXT` entity into `ir.pmi.annotations`.
pub(crate) fn emit_mtext(
    rec: &ObjectRecord,
    data: &MtextData,
    nctx: &NotesContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
) {
    let cleaned = clean_text(&data.text, nctx.db.codepage);
    let evaluated = resolve_entity_field_text(rec, nctx.db, &nctx.fields);
    let shown = evaluated.as_deref().map_or_else(
        || cleaned.plain.clone(),
        |s| clean_text(s, nctx.db.codepage).plain,
    );
    let (ax, ay, _az) = arbitrary_axis_frame(data.extrusion);
    let rot_rad = if data.x_axis_dir[0].is_finite()
        && data.x_axis_dir[1].is_finite()
        && data.x_axis_dir[2].is_finite()
    {
        let u =
            data.x_axis_dir[0] * ax[0] + data.x_axis_dir[1] * ax[1] + data.x_axis_dir[2] * ax[2];
        let v =
            data.x_axis_dir[0] * ay[0] + data.x_axis_dir[1] * ay[1] + data.x_axis_dir[2] * ay[2];
        if u.abs() > MIN_DIR_EPS || v.abs() > MIN_DIR_EPS {
            libm::atan2(v, u)
        } else {
            0.0
        }
    } else {
        0.0
    };
    let origin_wcs = Point3::new(
        data.ins_pt[0] * nctx.scale,
        data.ins_pt[1] * nctx.scale,
        data.ins_pt[2] * nctx.scale,
    );
    let frame = super::plane_transform_from_wcs(origin_wcs, data.extrusion);
    let placement = frame.map(|plane| Placement::Plane {
        plane,
        at: FiniteVector::new([0.0, 0.0]),
        rotation: Angle::new(rot_rad),
    });
    let mut pres = Presentation::new(Some(shown), placement, Vec::new());
    pres.form = Some(PresentationForm::Note);
    pres.anchor = mtext_anchor_from_attachment(data.attachment);
    let style = nctx.styles.get(&data.style_handle).copied();
    let ttf = nctx.style_ttf.get(&data.style_handle);
    pres.text_style = resolve_text_style(
        data.text_height * nctx.scale,
        cleaned.font_family.as_deref(),
        style,
        ttf,
    );

    let id = ids::pmi_id("mtext", rec.key);
    let mut ann = PmiAnnotation::new(
        id.clone(),
        super::owner_targets(rec, nctx),
        PmiDefinition::Presentation(pres),
    );
    ann.name = Some("MTEXT".to_owned());
    insert_opt(
        &mut ann.native_options,
        "dwg:raw_text",
        NativeOption::text(data.text.clone()),
    );
    if let Some(ev) = evaluated {
        insert_opt(
            &mut ann.native_options,
            "dwg:field_text",
            NativeOption::text(ev),
        );
    }
    if data.rect_width.is_finite() && data.rect_width > 0.0 {
        if let Some(w) = FiniteReal::new(data.rect_width * nctx.scale) {
            insert_opt(
                &mut ann.source_settings,
                "dwg:rect_width_mm",
                NativeOption::Real(Dimension::Literal(w)),
            );
        }
    }
    if let Some(rh) = data.rect_height.filter(|v| v.is_finite() && *v > 0.0) {
        if let Some(h) = FiniteReal::new(rh * nctx.scale) {
            insert_opt(
                &mut ann.source_settings,
                "dwg:rect_height_mm",
                NativeOption::Real(Dimension::Literal(h)),
            );
        }
    }
    if let Some(cols) = &data.columns {
        insert_opt(
            &mut ann.source_settings,
            "dwg:column_type",
            NativeOption::Integer(Dimension::Literal(i64::from(cols.column_type))),
        );
        insert_opt(
            &mut ann.source_settings,
            "dwg:column_count",
            NativeOption::unsigned(u64::from(cols.count_or_heights)),
        );
        if let Some(cw) = FiniteReal::new(cols.width * nctx.scale) {
            insert_opt(
                &mut ann.source_settings,
                "dwg:column_width_mm",
                NativeOption::Real(Dimension::Literal(cw)),
            );
        }
        if let Some(cg) = FiniteReal::new(cols.gutter * nctx.scale) {
            insert_opt(
                &mut ann.source_settings,
                "dwg:column_gutter_mm",
                NativeOption::Real(Dimension::Literal(cg)),
            );
        }
        insert_opt(
            &mut ann.source_settings,
            "dwg:column_auto_height",
            NativeOption::Bool(Dimension::Literal(cols.auto_height)),
        );
        insert_opt(
            &mut ann.source_settings,
            "dwg:column_flow_reversed",
            NativeOption::Bool(Dimension::Literal(cols.flow_reversed)),
        );
        if !cols.heights.is_empty() {
            let hs: Vec<NativeOption> = cols
                .heights
                .iter()
                .filter_map(|&h| FiniteReal::new(h * nctx.scale))
                .map(|r| NativeOption::Real(Dimension::Literal(r)))
                .collect();
            if !hs.is_empty() {
                insert_opt(
                    &mut ann.source_settings,
                    "dwg:column_heights_mm",
                    NativeOption::List(hs),
                );
            }
        }
    }
    if let Some(s) = style {
        insert_opt(
            &mut ann.source_settings,
            "dwg:style_name",
            NativeOption::text(s.name.clone()),
        );
        if !s.bigfont_file.is_empty() {
            insert_opt(
                &mut ann.source_settings,
                "dwg:bigfont_file",
                NativeOption::text(s.bigfont_file.clone()),
            );
        }
    }
    if let Some(ls) = data.linespace_style {
        insert_opt(
            &mut ann.source_settings,
            "dwg:linespace_style",
            NativeOption::Integer(Dimension::Literal(i64::from(ls))),
        );
    }
    if let Some(lf) = data.linespace_factor.and_then(FiniteReal::new) {
        insert_opt(
            &mut ann.source_settings,
            "dwg:linespace_factor",
            NativeOption::Real(Dimension::Literal(lf)),
        );
    }
    insert_opt(
        &mut ann.source_settings,
        "dwg:flow_dir",
        NativeOption::Integer(Dimension::Literal(i64::from(data.flow_dir))),
    );
    attach_to_layer(rec, &id, nctx, ir);
    ir.model.pmi.push(ann);
}

/// Emits an `RTEXT` entity into `ir.pmi.annotations`.
pub(crate) fn emit_rtext(
    rec: &ObjectRecord,
    data: &RtextData,
    nctx: &NotesContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
) {
    let cleaned = clean_text(&data.text, nctx.db.codepage);
    let origin_wcs = Point3::new(
        data.pt[0] * nctx.scale,
        data.pt[1] * nctx.scale,
        data.pt[2] * nctx.scale,
    );
    let frame = super::plane_transform_from_wcs(origin_wcs, data.extrusion);
    let placement = frame.map(|plane| Placement::Plane {
        plane,
        at: FiniteVector::new([0.0, 0.0]),
        rotation: Angle::new(data.rotation),
    });
    let mut pres = Presentation::new(Some(cleaned.plain), placement, Vec::new());
    pres.form = Some(PresentationForm::Note);
    let style = nctx.styles.get(&data.style_handle).copied();
    let ttf = nctx.style_ttf.get(&data.style_handle);
    pres.text_style = resolve_text_style(
        data.height * nctx.scale,
        cleaned.font_family.as_deref(),
        style,
        ttf,
    );
    let id = ids::pmi_id("rtext", rec.key);
    let mut ann = PmiAnnotation::new(
        id.clone(),
        super::owner_targets(rec, nctx),
        PmiDefinition::Presentation(pres),
    );
    ann.name = Some("RTEXT".to_owned());
    insert_opt(
        &mut ann.native_options,
        "dwg:raw_text",
        NativeOption::text(data.text.clone()),
    );
    insert_opt(
        &mut ann.source_settings,
        "dwg:rtext_flags",
        NativeOption::Integer(Dimension::Literal(i64::from(data.flags))),
    );
    attach_to_layer(rec, &id, nctx, ir);
    ir.model.pmi.push(ann);
}

/// Emits an `ARCALIGNEDTEXT` entity into `ir.pmi.annotations`.
pub(crate) fn emit_arcalignedtext(
    rec: &ObjectRecord,
    data: &ArcAlignedTextData,
    nctx: &NotesContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
) {
    let cleaned = clean_text(&data.text, nctx.db.codepage);
    let origin_wcs = Point3::new(
        data.center[0] * nctx.scale,
        data.center[1] * nctx.scale,
        data.center[2] * nctx.scale,
    );
    let frame = super::plane_transform_from_wcs(origin_wcs, data.extrusion);
    let placement = frame.map(|plane| Placement::Plane {
        plane,
        at: FiniteVector::new([0.0, 0.0]),
        rotation: Angle::new(data.start_angle),
    });
    let mut pres = Presentation::new(Some(cleaned.plain), placement, Vec::new());
    pres.form = Some(PresentationForm::Note);
    let parsed_h = data.text_size.trim().parse::<f64>().unwrap_or(0.0);
    pres.text_style = resolve_text_style(
        parsed_h * nctx.scale,
        cleaned
            .font_family
            .as_deref()
            .or_else(|| (!data.font_name.is_empty()).then_some(data.font_name.as_str())),
        None,
        None,
    );
    let id = ids::pmi_id("arcalignedtext", rec.key);
    let mut ann = PmiAnnotation::new(
        id.clone(),
        super::owner_targets(rec, nctx),
        PmiDefinition::Presentation(pres),
    );
    ann.name = Some("ARCALIGNEDTEXT".to_owned());
    insert_opt(
        &mut ann.native_options,
        "dwg:raw_text",
        NativeOption::text(data.text.clone()),
    );
    if let Some(r) = FiniteReal::new(data.radius * nctx.scale) {
        insert_opt(
            &mut ann.source_settings,
            "dwg:arc_radius_mm",
            NativeOption::Real(Dimension::Literal(r)),
        );
    }
    if let Some(a) = Angle::new(data.start_angle) {
        insert_opt(
            &mut ann.source_settings,
            "dwg:arc_start_angle",
            NativeOption::Angle(Dimension::Literal(a)),
        );
    }
    if let Some(a) = Angle::new(data.end_angle) {
        insert_opt(
            &mut ann.source_settings,
            "dwg:arc_end_angle",
            NativeOption::Angle(Dimension::Literal(a)),
        );
    }
    attach_to_layer(rec, &id, nctx, ir);
    ir.model.pmi.push(ann);
}

#[cfg(test)]
mod dag_tests {
    use super::*;

    fn field_with(children: Vec<u64>, value_string: &str) -> FieldData {
        FieldData {
            id: String::new(),
            code: String::new(),
            format: None,
            eval_opt: 0,
            filing_opt: 0,
            field_state: 0,
            eval_status: 0,
            eval_err: 0,
            eval_err_msg: String::new(),
            value: TableValue {
                format_flags: 0,
                data_type: 0,
                value: crate::entities::notes::tables::TableValueKind::Empty,
                unit_type: None,
                format_string: None,
                value_string: None,
            },
            value_string: value_string.to_owned(),
            child_values: Vec::new(),
            children,
            objects: Vec::new(),
        }
    }

    #[test]
    fn field_evaluated_text_memoizes_diamond_dag_and_breaks_cycles() {
        let mut owned: Vec<FieldData> = Vec::new();
        for i in 0..16_usize {
            let child = u64::try_from(i + 2).unwrap();
            owned.push(field_with(vec![child, child], ""));
        }
        owned.push(field_with(Vec::new(), "x"));
        let fields: HashMap<u64, &FieldData> = owned
            .iter()
            .enumerate()
            .map(|(i, f)| (u64::try_from(i + 1).unwrap(), f))
            .collect();
        let mut active = std::collections::HashSet::new();
        let mut memo = HashMap::new();
        let mut budget = 64_usize;
        let out = field_evaluated_text(
            1,
            fields[&1],
            &fields,
            0,
            &mut active,
            &mut memo,
            &mut budget,
        )
        .expect("diamond DAG evaluates with small memoized budget");
        assert_eq!(out.len(), MAX_FIELD_TEXT_BYTES);
        assert!(budget > 0, "expected memoization to visit each node once");

        let cyclic = field_with(vec![1], "");
        let mut cyc_map = HashMap::new();
        cyc_map.insert(1_u64, &cyclic);
        let mut active2 = std::collections::HashSet::new();
        let mut memo2 = HashMap::new();
        let mut budget2 = 16_usize;
        assert!(field_evaluated_text(
            1,
            &cyclic,
            &cyc_map,
            0,
            &mut active2,
            &mut memo2,
            &mut budget2
        )
        .is_none());
    }
}
