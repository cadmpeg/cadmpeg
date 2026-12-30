// SPDX-License-Identifier: Apache-2.0
//! Tables (`ACAD_TABLE`), `TABLECONTENT`, `TABLEGEOMETRY`, `TABLESTYLE`, and
//! `CELLSTYLEMAP`, including merged cells, cell values, and `CMTC` colors.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::pmi::{Placement, PmiAnnotation, PmiDefinition, Presentation, PresentationForm};
use cadmpeg_ir::scalar::{Angle, FiniteVector};

use crate::bits::{BitError, DwgColor};
use crate::ids;
use crate::model::{ObjectPayload, ObjectRecord};
use crate::record::RecordStreams;

use super::text::{clean_text, field_evaluated_text};
use super::{attach_to_layer, insert_opt, plane_transform_from_wcs, NotesContext};

// resource-cap: MAX_TABLE_ROWS = 2
const MAX_TABLE_ROWS: usize = 4_096;
// resource-cap: MAX_TABLE_COLS = 2
const MAX_TABLE_COLS: usize = 1_024;
// resource-cap: MAX_TABLE_CELLS = 2
const MAX_TABLE_CELLS: usize = 131_072;
// resource-cap: MAX_TABLE_ITEMS = 2
const MAX_TABLE_ITEMS: usize = 16_384;
// resource-cap: MAX_TABLE_BORDERS = 1
const MAX_TABLE_BORDERS: usize = 6;
// resource-cap: MAX_TABLE_BREAKS = 2
const MAX_TABLE_BREAKS: usize = 5_000;
// resource-cap: MAX_VALUE_BYTES = 2
const MAX_VALUE_BYTES: usize = 1_048_576;

/// Typed cell or field value stored inside `TABLE*` and `FIELD` objects.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TableValueKind {
    Empty,
    Long(i32),
    Double(f64),
    Text(String),
    DateBytes(usize),
    Point2([f64; 2]),
    Point3([f64; 3]),
    Handle(u64),
}

/// Parsed `TABLE_value_fields` payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TableValue {
    pub(crate) format_flags: u32,
    pub(crate) data_type: u32,
    pub(crate) value: TableValueKind,
    pub(crate) unit_type: Option<u32>,
    pub(crate) format_string: Option<String>,
    pub(crate) value_string: Option<String>,
}

impl TableValue {
    /// Returns the best readable string representation of this value.
    pub(crate) fn display_text(&self) -> Option<String> {
        if let Some(vs) = &self.value_string {
            if !vs.is_empty() {
                return Some(vs.clone());
            }
        }
        match &self.value {
            TableValueKind::Empty => None,
            TableValueKind::Long(v) => Some(v.to_string()),
            TableValueKind::Double(v) if v.is_finite() => Some(format!("{v}")),
            TableValueKind::Text(s) if !s.is_empty() => Some(s.clone()),
            _ => None,
        }
    }
}

/// Merged cell range `(top_row, left_col, bottom_row, right_col)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MergedRange {
    pub(crate) top_row: u32,
    pub(crate) left_col: u32,
    pub(crate) bottom_row: u32,
    pub(crate) right_col: u32,
}

/// Simplified cell content entry used when emitting `ACAD_TABLE`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TableCellSummary {
    pub(crate) row: u32,
    pub(crate) col: u32,
    pub(crate) text: Option<String>,
    pub(crate) field_handles: Vec<u64>,
    pub(crate) block_handle: Option<u64>,
    pub(crate) is_merged: bool,
}

/// Parsed `TABLECONTENT` object (or embedded R2010+ `ACAD_TABLE` content).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TableContentData {
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) num_rows: u32,
    pub(crate) num_cols: u32,
    pub(crate) col_widths: Vec<f64>,
    pub(crate) row_heights: Vec<f64>,
    pub(crate) cells: Vec<TableCellSummary>,
    pub(crate) merged_cells: Vec<MergedRange>,
    pub(crate) field_refs: Vec<u64>,
    pub(crate) tablestyle_handle: u64,
}

/// Parsed `ACAD_TABLE` entity payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TableData {
    pub(crate) ins_pt: [f64; 3],
    pub(crate) scale: [f64; 3],
    pub(crate) rotation: f64,
    pub(crate) extrusion: [f64; 3],
    pub(crate) block_handle: u64,
    pub(crate) tablestyle_handle: u64,
    pub(crate) content: TableContentData,
}

/// Parsed `TABLESTYLE` object summary.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TableStyleData {
    pub(crate) name: String,
    pub(crate) cell_style_count: usize,
}

/// Parsed `TABLEGEOMETRY` object summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TableGeometryData {
    pub(crate) num_rows: u32,
    pub(crate) num_cols: u32,
    pub(crate) cell_count: usize,
}

/// Parsed `CELLSTYLEMAP` object summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CellStyleMapData {
    pub(crate) names: Vec<String>,
}

/// Reads a table true-color `CMTC`, which always carries `(index, rgb, flag)`
/// regardless of DWG release (including downconverted R13–R2000 files).
pub(crate) fn read_cmtc(rec: &mut RecordStreams<'_>) -> Result<DwgColor, BitError> {
    let index = rec.data.read_bs()?;
    let rgb = rec.data.read_bl()?;
    let flag = rec.data.read_rc()?;
    let mut name = None;
    let mut book_name = None;
    if flag < 4 {
        if (flag & 1) != 0 {
            name = Some(rec.read_string()?);
        }
        if (flag & 2) != 0 {
            book_name = Some(rec.read_string()?);
        }
    }
    Ok(DwgColor {
        index,
        rgb,
        flag,
        alpha_raw: None,
        name,
        book_name,
    })
}

/// Reads a `TABLE_value_fields` structure shared by tables and `FIELD` objects.
pub(crate) fn read_table_value(rec: &mut RecordStreams<'_>) -> Result<TableValue, BitError> {
    let is_2007 = rec.version.is_at_least_r2007();
    let format_flags = if is_2007 { rec.data.read_bl()? } else { 0 };
    let data_type = rec.data.read_bl()?;
    let mut value = TableValueKind::Empty;
    if !(is_2007 && (format_flags & 1) != 0) {
        match data_type {
            0 | 1 => {
                value = TableValueKind::Long(rec.data.read_bl_signed()?);
            }
            2 => {
                value = TableValueKind::Double(rec.data.read_bd()?);
            }
            4 | 512 => {
                if is_2007 {
                    let sz = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
                    if sz > MAX_VALUE_BYTES {
                        return Err(BitError::InvalidLength);
                    }
                    let raw = rec.data.read_bytes(sz)?;
                    let units = raw.len().checked_div(2).ok_or(BitError::LengthOverflow)?;
                    let text = cadmpeg_core::decode::utf16le_lossy_text(&raw, units, true)
                        .map_err(|_| BitError::InvalidLength)?;
                    value = TableValueKind::Text(text);
                } else {
                    value = TableValueKind::Text(rec.read_string()?);
                }
            }
            8 => {
                let sz = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
                if sz > MAX_VALUE_BYTES {
                    return Err(BitError::InvalidLength);
                }
                rec.data.read_bytes(sz)?;
                value = TableValueKind::DateBytes(sz);
            }
            16 => {
                let _sz = rec.data.read_bl()?;
                value = TableValueKind::Point2(rec.data.read_2rd()?);
            }
            32 => {
                let _sz = rec.data.read_bl()?;
                value = TableValueKind::Point3(rec.data.read_3rd()?);
            }
            64 => {
                value = TableValueKind::Handle(rec.read_handle()?);
            }
            _ => return Err(BitError::InvalidCode),
        }
    }
    let (unit_type, format_string, value_string) = if is_2007 {
        let ut = rec.data.read_bl()?;
        let fs = rec.read_string()?;
        let vs = if ut == 12 {
            String::new()
        } else {
            rec.read_string()?
        };
        (Some(ut), Some(fs), Some(vs))
    } else {
        (None, None, None)
    };
    Ok(TableValue {
        format_flags,
        data_type,
        value,
        unit_type,
        format_string,
        value_string,
    })
}

fn read_content_format(rec: &mut RecordStreams<'_>) -> Result<(), BitError> {
    let _prop_override = rec.data.read_bl()?;
    let _prop_flags = rec.data.read_bl()?;
    let _value_dtype = rec.data.read_bl()?;
    let _value_utype = rec.data.read_bl()?;
    let _value_fmt = rec.read_string()?;
    let _rotation = rec.data.read_bd()?;
    let _block_scale = rec.data.read_bd()?;
    let _cell_align = rec.data.read_bl()?;
    let _color = read_cmtc(rec)?;
    let _text_style = rec.read_handle()?;
    let _text_height = rec.data.read_bd()?;
    Ok(())
}

fn read_cell_style(rec: &mut RecordStreams<'_>) -> Result<(), BitError> {
    let _stype = rec.data.read_bl()?;
    let data_flags = rec.data.read_bs()?;
    if data_flags != 0 {
        let _prop_override = rec.data.read_bl()?;
        let _merge_flags = rec.data.read_bl()?;
        let _bg_color = read_cmtc(rec)?;
        let _content_layout = rec.data.read_bl()?;
        read_content_format(rec)?;
        let margin_override = rec.data.read_bs()?;
        if margin_override != 0 {
            for _ in 0..6 {
                rec.data.read_bd()?;
            }
        }
        let nb = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
        if nb > MAX_TABLE_BORDERS {
            return Err(BitError::InvalidLength);
        }
        for _ in 0..nb {
            let im = rec.data.read_bl()?;
            if im != 0 {
                let _override = rec.data.read_bl()?;
                let _btype = rec.data.read_bl()?;
                let _color = read_cmtc(rec)?;
                let _linewt = rec.data.read_bl()?;
                let _ltype = rec.read_handle()?;
                let _visible = rec.data.read_bl()?;
                let _double_spacing = rec.data.read_bd()?;
            }
        }
    }
    Ok(())
}

fn read_custom_data_items(rec: &mut RecordStreams<'_>) -> Result<(), BitError> {
    let n = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if n > MAX_TABLE_ITEMS {
        return Err(BitError::InvalidLength);
    }
    for _ in 0..n {
        let _name = rec.read_string()?;
        let _val = read_table_value(rec)?;
    }
    Ok(())
}

fn read_table_content_fields(rec: &mut RecordStreams<'_>) -> Result<TableContentData, BitError> {
    let name = rec.read_string()?;
    let description = rec.read_string()?;
    let ncols_u32 = rec.data.read_bl()?;
    let ncols = cadmpeg_core::decode::index_from_u32(ncols_u32);
    if ncols > MAX_TABLE_COLS {
        return Err(BitError::InvalidLength);
    }
    let mut col_widths = Vec::with_capacity(ncols.min(64));
    for _ in 0..ncols {
        let _cname = rec.read_string()?;
        let _custom_data = rec.data.read_bl()?;
        read_custom_data_items(rec)?;
        read_cell_style(rec)?;
        let _cellstyle_id = rec.data.read_bl()?;
        col_widths.push(rec.data.read_bd()?);
    }
    let nrows_u32 = rec.data.read_bl()?;
    let nrows = cadmpeg_core::decode::index_from_u32(nrows_u32);
    if nrows > MAX_TABLE_ROWS {
        return Err(BitError::InvalidLength);
    }
    let mut row_heights = Vec::with_capacity(nrows.min(64));
    let mut cells = Vec::new();
    for r_idx in 0..nrows {
        let row_cells = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
        if row_cells > MAX_TABLE_COLS {
            return Err(BitError::InvalidLength);
        }
        for c_idx in 0..row_cells {
            if cells.len() >= MAX_TABLE_CELLS {
                return Err(BitError::InvalidLength);
            }
            let _flag = rec.data.read_bl()?;
            let _tooltip = rec.read_string()?;
            let _custom_data = rec.data.read_bl()?;
            read_custom_data_items(rec)?;
            let has_linked = rec.data.read_bl()?;
            if has_linked != 0 {
                let _data_link = rec.read_handle()?;
                let _nr = rec.data.read_bl()?;
                let _nc = rec.data.read_bl()?;
                let _unk = rec.data.read_bl()?;
            }
            let ncont = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
            if ncont > MAX_TABLE_ITEMS {
                return Err(BitError::InvalidLength);
            }
            let mut text_parts = Vec::new();
            let mut field_handles = Vec::new();
            let mut block_handle = None;
            for _ in 0..ncont {
                let ctype = rec.data.read_bl()?;
                match ctype {
                    1 => {
                        let tv = read_table_value(rec)?;
                        if let Some(s) = tv.display_text() {
                            text_parts.push(s);
                        }
                    }
                    2 => {
                        block_handle = Some(rec.read_handle()?);
                    }
                    4 => {
                        field_handles.push(rec.read_handle()?);
                    }
                    _ => {}
                }
                let na = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
                if na > MAX_TABLE_ITEMS {
                    return Err(BitError::InvalidLength);
                }
                for _ in 0..na {
                    let _ah = rec.read_handle()?;
                    let _aval = rec.read_string()?;
                    let _aidx = rec.data.read_bl()?;
                }
                let has_cf = rec.data.read_bs()?;
                if has_cf != 0 {
                    read_content_format(rec)?;
                }
            }
            read_cell_style(rec)?;
            let _style_id = rec.data.read_bl()?;
            let has_geom = rec.data.read_bl()?;
            if has_geom != 0 {
                let _geom_flag = rec.data.read_bl()?;
                let _w_gap = rec.data.read_bd()?;
                let _h_gap = rec.data.read_bd()?;
                let ng = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
                if ng > MAX_TABLE_ITEMS {
                    return Err(BitError::InvalidLength);
                }
                let _tg = rec.read_handle()?;
                for _ in 0..ng {
                    rec.data.read_3bd()?;
                    rec.data.read_3bd()?;
                    for _ in 0..4 {
                        rec.data.read_bd()?;
                    }
                    rec.data.read_bl()?;
                }
            }
            let text = (!text_parts.is_empty()).then(|| text_parts.join(" "));
            cells.push(TableCellSummary {
                row: u32::try_from(r_idx).unwrap_or(0),
                col: u32::try_from(c_idx).unwrap_or(0),
                text,
                field_handles,
                block_handle,
                is_merged: false,
            });
        }
        let _rcustom = rec.data.read_bl()?;
        read_custom_data_items(rec)?;
        read_cell_style(rec)?;
        let _rstyle_id = rec.data.read_bl()?;
        row_heights.push(rec.data.read_bd()?);
    }
    let nfr = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if nfr > MAX_TABLE_ITEMS {
        return Err(BitError::InvalidLength);
    }
    let mut field_refs = Vec::with_capacity(nfr.min(32));
    for _ in 0..nfr {
        field_refs.push(rec.read_handle()?);
    }
    read_cell_style(rec)?;
    let nmg = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if nmg > MAX_TABLE_CELLS {
        return Err(BitError::InvalidLength);
    }
    let mut merged_cells = Vec::with_capacity(nmg.min(32));
    for _ in 0..nmg {
        merged_cells.push(MergedRange {
            top_row: rec.data.read_bl()?,
            left_col: rec.data.read_bl()?,
            bottom_row: rec.data.read_bl()?,
            right_col: rec.data.read_bl()?,
        });
    }
    Ok(TableContentData {
        name,
        description,
        num_rows: nrows_u32,
        num_cols: ncols_u32,
        col_widths,
        row_heights,
        cells,
        merged_cells,
        field_refs,
        tablestyle_handle: 0,
    })
}

/// Parses a `TABLECONTENT` object record.
pub(crate) fn parse_tablecontent(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let mut content = read_table_content_fields(rec)?;
    content.tablestyle_handle = rec.read_handle()?;
    Ok(ObjectPayload::Slice(Box::new(content)))
}

/// Parses a `TABLEGEOMETRY` object record.
pub(crate) fn parse_tablegeometry(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let num_rows = rec.data.read_bl()?;
    let num_cols = rec.data.read_bl()?;
    let cell_count = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if cell_count > MAX_TABLE_CELLS {
        return Err(BitError::InvalidLength);
    }
    for _ in 0..cell_count {
        let _gflag = rec.data.read_bl()?;
        let _w = rec.data.read_bd()?;
        let _h = rec.data.read_bd()?;
        let _tg = rec.read_handle()?;
        let ng = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
        if ng > MAX_TABLE_ITEMS {
            return Err(BitError::InvalidLength);
        }
        for _ in 0..ng {
            rec.data.read_3bd()?;
            rec.data.read_3bd()?;
            for _ in 0..4 {
                rec.data.read_bd()?;
            }
            rec.data.read_bl()?;
        }
    }
    Ok(ObjectPayload::Slice(Box::new(TableGeometryData {
        num_rows,
        num_cols,
        cell_count,
    })))
}

fn read_rowstyle(rec: &mut RecordStreams<'_>) -> Result<(), BitError> {
    let _ts = rec.read_handle()?;
    let _th = rec.data.read_bd()?;
    let _ta = rec.data.read_bs()?;
    let _tc = read_cmtc(rec)?;
    let _fc = read_cmtc(rec)?;
    let _hbg = rec.data.read_b()?;
    for _ in 0..6 {
        let _bt = rec.data.read_bs()?;
        let _bv = rec.data.read_b()?;
        let _bc = read_cmtc(rec)?;
    }
    if rec.version.is_at_least_r2007() {
        let _dt = rec.data.read_bl()?;
        let _ut = rec.data.read_bl()?;
        let _fmt = rec.read_string()?;
    }
    Ok(())
}

/// Parses a `TABLESTYLE` object record (`<= R2007` and `>= R2010`).
pub(crate) fn parse_tablestyle(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    if rec.version.is_at_least_r2010() {
        let _unk_rc = rec.data.read_rc()?;
        let name = rec.read_string()?;
        let _unk_bl1 = rec.data.read_bl()?;
        let _unk_bl2 = rec.data.read_bl()?;
        let _cs_hdl = rec.read_handle()?;
        read_cell_style(rec)?;
        let _sty_id = rec.data.read_bl()?;
        let _sty_type = rec.data.read_bl()?;
        let _sty_name = rec.read_string()?;
        let count = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
        if count > MAX_TABLE_ITEMS {
            return Err(BitError::InvalidLength);
        }
        for _ in 0..count {
            let _id0 = rec.data.read_bl()?;
            read_cell_style(rec)?;
            let _id1 = rec.data.read_bl()?;
            let _typ = rec.data.read_bl()?;
            let _nm = rec.read_string()?;
        }
        Ok(ObjectPayload::Slice(Box::new(TableStyleData {
            name,
            cell_style_count: count,
        })))
    } else {
        let name = rec.read_string()?;
        let _flow_dir = rec.data.read_bs()?;
        let _flags = rec.data.read_bs()?;
        let _h_margin = rec.data.read_bd()?;
        let _v_margin = rec.data.read_bd()?;
        let _title_sup = rec.data.read_b()?;
        let _hdr_sup = rec.data.read_b()?;
        read_rowstyle(rec)?;
        read_rowstyle(rec)?;
        read_rowstyle(rec)?;
        Ok(ObjectPayload::Slice(Box::new(TableStyleData {
            name,
            cell_style_count: 3,
        })))
    }
}

/// Parses a `CELLSTYLEMAP` object record.
pub(crate) fn parse_cellstylemap(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let count = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if count > MAX_TABLE_ITEMS {
        return Err(BitError::InvalidLength);
    }
    let mut names = Vec::with_capacity(count.min(32));
    for _ in 0..count {
        read_cell_style(rec)?;
        let _cid = rec.data.read_bl()?;
        let _ctype = rec.data.read_bl()?;
        names.push(rec.read_string()?);
    }
    Ok(ObjectPayload::Slice(Box::new(CellStyleMapData { names })))
}

/// Parses an `ACAD_TABLE` entity record (pre-R2010 and R2010+).
pub(crate) fn parse_table(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let ins_pt = rec.data.read_3bd()?;
    let scale = if rec.version.is_at_least_r2000() {
        match rec.data.read_bb()? {
            0 => {
                let sx = rec.data.read_rd()?;
                let sy = rec.data.read_dd(sx)?;
                let sz = rec.data.read_dd(sx)?;
                [sx, sy, sz]
            }
            1 => {
                let sy = rec.data.read_dd(1.0)?;
                let sz = rec.data.read_dd(1.0)?;
                [1.0, sy, sz]
            }
            2 => {
                let s = rec.data.read_rd()?;
                [s, s, s]
            }
            _ => [1.0, 1.0, 1.0],
        }
    } else {
        rec.data.read_3bd()?
    };
    let rotation = rec.data.read_bd()?;
    let extrusion = rec.data.read_3bd()?;
    let has_attribs = rec.data.read_b()?;
    let num_owned = if rec.version.is_at_least_r2004() && has_attribs {
        cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?)
    } else {
        0
    };
    if num_owned > MAX_TABLE_ITEMS {
        return Err(BitError::InvalidLength);
    }
    let block_handle = rec.read_handle()?;
    if !rec.version.is_at_least_r2004() && has_attribs {
        let _first_attrib = rec.read_handle()?;
        let _last_attrib = rec.read_handle()?;
    } else if rec.version.is_at_least_r2004() {
        for _ in 0..num_owned {
            rec.read_handle()?;
        }
    }
    if has_attribs {
        let _seqend = rec.read_handle()?;
    }

    if rec.version.is_at_least_r2010() {
        let _unk_rc = rec.data.read_rc()?;
        let _unk_h = rec.read_handle()?;
        let _unk_bl = rec.data.read_bl()?;
        if rec.version.is_at_least_r2013() {
            let _unk_bl1 = rec.data.read_bl()?;
        } else {
            let _unk_b = rec.data.read_b()?;
        }
        let mut content = read_table_content_fields(rec)?;
        // Read R2010+ break trailer.
        let _unknown_bs = rec.data.read_bs()?;
        let _hor_dir = rec.data.read_3bd()?;
        let has_break_data = rec.data.read_bl()?;
        if has_break_data != 0 {
            let _break_flag = rec.data.read_bl()?;
            let _break_flow_dir = rec.data.read_bl()?;
            let _break_spacing = rec.data.read_bd()?;
            let _break_unk1 = rec.data.read_bl()?;
            let _break_unk2 = rec.data.read_bl()?;
            let nbh = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
            if nbh > MAX_TABLE_BREAKS {
                return Err(BitError::InvalidLength);
            }
            for _ in 0..nbh {
                let _pos = rec.data.read_3bd()?;
                let _h = rec.data.read_bd()?;
                let _f = rec.data.read_bl()?;
            }
        }
        let nbr = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
        if nbr > MAX_TABLE_BREAKS {
            return Err(BitError::InvalidLength);
        }
        for _ in 0..nbr {
            let _pos = rec.data.read_3bd()?;
            let _start = rec.data.read_bl()?;
            let _end = rec.data.read_bl()?;
        }
        let tablestyle_handle = rec.read_handle()?;
        content.tablestyle_handle = tablestyle_handle;
        Ok(ObjectPayload::Slice(Box::new(TableData {
            ins_pt,
            scale,
            rotation,
            extrusion,
            block_handle,
            tablestyle_handle,
            content,
        })))
    } else {
        let tablestyle_handle = rec.read_handle()?;
        let _flag = rec.data.read_bs()?;
        let _horiz_dir = rec.data.read_3bd()?;
        let ncols_u32 = rec.data.read_bl()?;
        let nrows_u32 = rec.data.read_bl()?;
        let ncols = cadmpeg_core::decode::index_from_u32(ncols_u32);
        let nrows = cadmpeg_core::decode::index_from_u32(nrows_u32);
        if ncols > MAX_TABLE_COLS || nrows > MAX_TABLE_ROWS {
            return Err(BitError::InvalidLength);
        }
        let total = nrows.checked_mul(ncols).ok_or(BitError::LengthOverflow)?;
        if total > MAX_TABLE_CELLS {
            return Err(BitError::InvalidLength);
        }
        let mut col_widths = Vec::with_capacity(ncols.min(64));
        for _ in 0..ncols {
            col_widths.push(rec.data.read_bd()?);
        }
        let mut row_heights = Vec::with_capacity(nrows.min(64));
        for _ in 0..nrows {
            row_heights.push(rec.data.read_bd()?);
        }
        let mut cells = Vec::with_capacity(total.min(128));
        for idx in 0..total {
            let ctype = rec.data.read_bs()?;
            let _flags = rec.data.read_rc()?;
            let is_merged = rec.data.read_b()?;
            let _is_autofit = rec.data.read_b()?;
            let _merged_w = rec.data.read_bl()?;
            let _merged_h = rec.data.read_bl()?;
            let _rot = rec.data.read_bd()?;
            let mut text = None;
            let mut block_handle = None;
            let mut add_flag = false;
            match ctype {
                1 => {
                    let _ts = rec.read_handle()?;
                    if !rec.version.is_at_least_r2007() {
                        let s = rec.read_string()?;
                        if !s.is_empty() {
                            text = Some(s);
                        }
                    }
                    add_flag = rec.data.read_b()?;
                }
                2 => {
                    block_handle = Some(rec.read_handle()?);
                    let _bscale = rec.data.read_bd()?;
                    let has_attrs = rec.data.read_b()?;
                    if has_attrs {
                        let n_attr = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
                        if n_attr > MAX_TABLE_ITEMS {
                            return Err(BitError::InvalidLength);
                        }
                        let mut attr_texts = Vec::with_capacity(n_attr.min(8));
                        for _ in 0..n_attr {
                            let _ah = rec.read_handle()?;
                            let _ai = rec.data.read_bs()?;
                            let at = rec.read_string()?;
                            if !at.is_empty() {
                                attr_texts.push(at);
                            }
                        }
                        if !attr_texts.is_empty() {
                            text = Some(attr_texts.join(" "));
                        }
                    }
                    add_flag = rec.data.read_b()?;
                }
                _ => {}
            }
            if matches!(ctype, 1 | 2) {
                if add_flag {
                    let cf = rec.data.read_bl()?;
                    let _vef = rec.data.read_rc()?;
                    if (cf & 0x01) != 0 {
                        rec.data.read_bs()?;
                    }
                    if (cf & 0x02) != 0 {
                        rec.data.read_b()?;
                    }
                    if (cf & 0x04) != 0 {
                        read_cmtc(rec)?;
                    }
                    if (cf & 0x08) != 0 {
                        read_cmtc(rec)?;
                    }
                    if (cf & 0x10) != 0 {
                        rec.read_handle()?;
                    }
                    if (cf & 0x20) != 0 {
                        rec.data.read_bd()?;
                    }
                    if (cf & 0x40) != 0 {
                        read_cmtc(rec)?;
                    }
                    if (cf & 0x400) != 0 {
                        rec.data.read_bs()?;
                    }
                    if (cf & 0x4000) != 0 {
                        rec.data.read_bs()?;
                    }
                    if (cf & 0x80) != 0 {
                        read_cmtc(rec)?;
                    }
                    if (cf & 0x800) != 0 {
                        rec.data.read_bs()?;
                    }
                    if (cf & 0x8000) != 0 {
                        rec.data.read_bs()?;
                    }
                    if (cf & 0x100) != 0 {
                        read_cmtc(rec)?;
                    }
                    if (cf & 0x1000) != 0 {
                        rec.data.read_bs()?;
                    }
                    if (cf & 0x10000) != 0 {
                        rec.data.read_bs()?;
                    }
                    if (cf & 0x200) != 0 {
                        read_cmtc(rec)?;
                    }
                    if (cf & 0x2000) != 0 {
                        rec.data.read_bs()?;
                    }
                    if (cf & 0x20000) != 0 {
                        rec.data.read_bl()?;
                    }
                }
                if rec.version.is_at_least_r2007() {
                    let _unk = rec.data.read_bl()?;
                    let tv = read_table_value(rec)?;
                    if text.is_none() {
                        text = tv.display_text();
                    }
                }
            }
            let denom: usize = ncols.max(1);
            let r = idx.checked_div(denom).ok_or(BitError::LengthOverflow)?;
            let c = idx.checked_rem(denom).ok_or(BitError::LengthOverflow)?;
            cells.push(TableCellSummary {
                row: u32::try_from(r).unwrap_or(0),
                col: u32::try_from(c).unwrap_or(0),
                text,
                field_handles: Vec::new(),
                block_handle,
                is_merged,
            });
        }
        // Skip optional table and border override bitmasks cleanly.
        if rec.data.read_b()? {
            let tf = rec.data.read_bl()?;
            if (tf & 0x01) != 0 {
                rec.data.read_b()?;
            }
            if (tf & 0x04) != 0 {
                rec.data.read_bs()?;
            }
            if (tf & 0x08) != 0 {
                rec.data.read_bd()?;
            }
            if (tf & 0x10) != 0 {
                rec.data.read_bd()?;
            }
            for bit in [0x20, 0x40, 0x80] {
                if (tf & bit) != 0 {
                    read_cmtc(rec)?;
                }
            }
            for bit in [0x100, 0x200, 0x400] {
                if (tf & bit) != 0 {
                    rec.data.read_b()?;
                }
            }
            for bit in [0x800, 0x1000, 0x2000] {
                if (tf & bit) != 0 {
                    read_cmtc(rec)?;
                }
            }
            for bit in [0x4000, 0x8000, 0x10000] {
                if (tf & bit) != 0 {
                    rec.data.read_bs()?;
                }
            }
            for bit in [0x20000, 0x40000, 0x80000] {
                if (tf & bit) != 0 {
                    rec.read_handle()?;
                }
            }
            for bit in [0x0010_0000, 0x0020_0000, 0x0040_0000] {
                if (tf & bit) != 0 {
                    rec.data.read_bd()?;
                }
            }
        }
        if rec.data.read_b()? {
            let bcf = rec.data.read_bl()?;
            for bit in 0_u32..18 {
                let mask = 1_u32.checked_shl(bit).ok_or(BitError::LengthOverflow)?;
                if (bcf & mask) != 0 {
                    read_cmtc(rec)?;
                }
            }
        }
        if rec.data.read_b()? {
            let blf = rec.data.read_bl()?;
            for bit in 0_u32..18 {
                let mask = 1_u32.checked_shl(bit).ok_or(BitError::LengthOverflow)?;
                if (blf & mask) != 0 {
                    rec.data.read_bs()?;
                }
            }
        }
        if rec.data.read_b()? {
            let bvf = rec.data.read_bl()?;
            for bit in 0_u32..18 {
                let mask = 1_u32.checked_shl(bit).ok_or(BitError::LengthOverflow)?;
                if (bvf & mask) != 0 {
                    rec.data.read_bs()?;
                }
            }
        }

        Ok(ObjectPayload::Slice(Box::new(TableData {
            ins_pt,
            scale,
            rotation,
            extrusion,
            block_handle,
            tablestyle_handle,
            content: TableContentData {
                name: String::new(),
                description: String::new(),
                num_rows: nrows_u32,
                num_cols: ncols_u32,
                col_widths,
                row_heights,
                cells,
                merged_cells: Vec::new(),
                field_refs: Vec::new(),
                tablestyle_handle,
            },
        })))
    }
}

/// Emits an `ACAD_TABLE` entity into `ir.pmi.annotations` as a note with
/// structured row/column/merge metadata in `source_settings`/`native_options`.
pub(crate) fn emit_table(
    rec: &ObjectRecord,
    data: &TableData,
    nctx: &NotesContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
) {
    let origin_wcs = Point3::new(
        data.ins_pt[0] * nctx.scale,
        data.ins_pt[1] * nctx.scale,
        data.ins_pt[2] * nctx.scale,
    );
    let frame = plane_transform_from_wcs(origin_wcs, data.extrusion);
    let placement = frame.map(|plane| Placement::Plane {
        plane,
        at: FiniteVector::new([0.0, 0.0]),
        rotation: Angle::new(data.rotation),
    });

    let rows = usize::try_from(data.content.num_rows)
        .unwrap_or(0)
        .min(MAX_TABLE_ROWS);
    let cols = usize::try_from(data.content.num_cols)
        .unwrap_or(0)
        .min(MAX_TABLE_COLS);
    let mut grid: BTreeMap<(usize, usize), String> = BTreeMap::new();
    let mut cell_list = Vec::new();
    let mut max_row = 0_usize;
    let mut max_col = 0_usize;
    for cell in &data.content.cells {
        let mut resolved = cell
            .text
            .as_deref()
            .map(|s| clean_text(s, nctx.db.codepage).plain);
        if resolved.is_none() && !cell.field_handles.is_empty() {
            let mut active = std::collections::HashSet::new();
            let mut memo = std::collections::HashMap::new();
            let mut budget = 1_024_usize;
            let parts: Vec<String> = cell
                .field_handles
                .iter()
                .filter_map(|&fh| nctx.fields.get(&fh).map(|f| (fh, f)))
                .filter_map(|(fh, f)| {
                    field_evaluated_text(
                        fh,
                        f,
                        &nctx.fields,
                        0,
                        &mut active,
                        &mut memo,
                        &mut budget,
                    )
                })
                .map(|s| clean_text(&s, nctx.db.codepage).plain)
                .collect();
            if !parts.is_empty() {
                resolved = Some(parts.join(" "));
            }
        }
        let r = usize::try_from(cell.row).unwrap_or(0);
        let c = usize::try_from(cell.col).unwrap_or(0);
        if let Some(txt) = resolved {
            if r < rows && c < cols {
                if let Some(next_r) = r.checked_add(1) {
                    max_row = max_row.max(next_r);
                }
                if let Some(next_c) = c.checked_add(1) {
                    max_col = max_col.max(next_c);
                }
                grid.insert((r, c), txt.clone());
            }
            cell_list.push(NativeOption::List(vec![
                NativeOption::unsigned(u64::from(cell.row)),
                NativeOption::unsigned(u64::from(cell.col)),
                NativeOption::text(txt),
            ]));
        }
    }
    let summary_text: String = (0..max_row)
        .map(|r| {
            (0..max_col)
                .map(|c| grid.get(&(r, c)).map_or("", String::as_str))
                .collect::<Vec<_>>()
                .join("\t")
        })
        .collect::<Vec<_>>()
        .join("\n");
    let shown = (!summary_text.trim().is_empty()).then_some(summary_text);

    let mut pres = Presentation::new(shown, placement, Vec::new());
    pres.form = Some(PresentationForm::Note);
    let id = ids::pmi_id("table", rec.key);
    let mut ann = PmiAnnotation::new(
        id.clone(),
        super::owner_targets(rec, nctx),
        PmiDefinition::Presentation(pres),
    );
    ann.name = Some("ACAD_TABLE".to_owned());
    insert_opt(
        &mut ann.source_settings,
        "dwg:table_rows",
        NativeOption::unsigned(u64::from(data.content.num_rows)),
    );
    insert_opt(
        &mut ann.source_settings,
        "dwg:table_cols",
        NativeOption::unsigned(u64::from(data.content.num_cols)),
    );
    if !data.content.merged_cells.is_empty() {
        let merges: Vec<NativeOption> = data
            .content
            .merged_cells
            .iter()
            .map(|m| {
                NativeOption::List(vec![
                    NativeOption::unsigned(u64::from(m.top_row)),
                    NativeOption::unsigned(u64::from(m.left_col)),
                    NativeOption::unsigned(u64::from(m.bottom_row)),
                    NativeOption::unsigned(u64::from(m.right_col)),
                ])
            })
            .collect();
        insert_opt(
            &mut ann.source_settings,
            "dwg:merged_cells",
            NativeOption::List(merges),
        );
    }
    if !cell_list.is_empty() {
        insert_opt(
            &mut ann.native_options,
            "dwg:table_cells",
            NativeOption::List(cell_list),
        );
    }
    if let Some(ts) = nctx.tablestyles.get(&data.tablestyle_handle) {
        if !ts.name.is_empty() {
            insert_opt(
                &mut ann.source_settings,
                "dwg:tablestyle",
                NativeOption::text(ts.name.clone()),
            );
        }
    }
    attach_to_layer(rec, &id, nctx, ir);
    ir.model.pmi.push(ann);
}
