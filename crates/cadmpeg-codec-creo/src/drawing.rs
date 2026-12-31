// SPDX-License-Identifier: Apache-2.0
//! Drawing metadata and sheet structure from `Dwg_Models`, `Dwg_Objects`,
//! `Dwg_Drawing`, and `DwgData` sections of a Creo `.drw` file.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::find_from;
use cadmpeg_core::decode::View;

use crate::psb::{complete_compact, expect};
use crate::scalar::frame_scalar;

const MODEL_NAMES_FIELD: &[u8] = b"\xe0\nmodel_names\0";
const MODEL_REFS_FIELD: &[u8] = b"\xe0\x00p_objname\0";
const FORMAT_INFO_FIELD: &[u8] = b"\xe0\x00format_info\0\xe3\xe0\x01size_flag\0";
const VIEW_PTRS_FIELD: &[u8] = b"\xe0\x00view_ptrs\0";

/// Exact scale factor from Creo `saved_unit` code to millimetres.
const MM_PER_INCH: f64 = cadmpeg_ir::design::units::UnitSymbol::In.canonical().0;
const SAVED_UNIT_INCH: u32 = 0x01;
const SAVED_UNIT_MM: u32 = 0x0b;

/// Whether the second whitespace token of the UGC header line is `DRAWING`.
pub(crate) fn declares_drawing(version_line: &str) -> bool {
    version_line.split_ascii_whitespace().nth(1) == Some("DRAWING")
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct DrawingScan {
    pub(crate) referenced_models: Vec<ReferencedModel>,
    pub(crate) sheets: Vec<SheetRecord>,
    pub(crate) view_arrays: Vec<ViewArrayRecord>,
}

impl DrawingScan {
    pub(crate) fn is_empty(&self) -> bool {
        self.referenced_models.is_empty() && self.sheets.is_empty() && self.view_arrays.is_empty()
    }

    pub(crate) fn total_declared_views(&self) -> Option<usize> {
        self.view_arrays
            .iter()
            .try_fold(0_usize, |sum, array| sum.checked_add(array.declared))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReferencedModel {
    pub(crate) offset: usize,
    pub(crate) name: String,
    pub(crate) object_type: Option<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SheetRecord {
    pub(crate) offset: usize,
    pub(crate) format_name: Option<String>,
    pub(crate) page_number: Option<i32>,
    pub(crate) sheet_name: Option<String>,
    pub(crate) size_flag: u32,
    pub(crate) x_size: f64,
    pub(crate) y_size: f64,
    pub(crate) saved_unit: Option<u32>,
    pub(crate) screen_width: Option<f64>,
    pub(crate) screen_height: Option<f64>,
    pub(crate) draw_scale: Option<f64>,
}

impl SheetRecord {
    /// Physical sheet width and height in millimetres.
    ///
    /// Uses `x_size`/`y_size` multiplied by the `saved_unit` factor when the
    /// unit code is known (`0x0b` = mm, `0x01` = in). Falls back to
    /// `screen_width / draw_scale` and `screen_height / draw_scale` when
    /// `saved_unit` is absent or unknown.
    pub(crate) fn size_mm(&self) -> Option<(f64, f64)> {
        let unit_mm = match self.saved_unit {
            Some(SAVED_UNIT_MM) => Some(1.0),
            Some(SAVED_UNIT_INCH) => Some(MM_PER_INCH),
            _ => None,
        };
        if let Some(scale) = unit_mm {
            let w = self.x_size * scale;
            let h = self.y_size * scale;
            if w.is_finite() && w > 0.0 && h.is_finite() && h > 0.0 {
                return Some((w, h));
            }
        }
        let (sw, sh, ds) = (self.screen_width?, self.screen_height?, self.draw_scale?);
        if ds.is_finite() && ds > 0.0 {
            let w = sw / ds;
            let h = sh / ds;
            if w.is_finite() && w > 0.0 && h.is_finite() && h > 0.0 {
                return Some((w, h));
            }
        }
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ViewArrayRecord {
    pub(crate) offset: usize,
    pub(crate) declared: usize,
    pub(crate) first_view: Option<ViewHeader>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ViewHeader {
    pub(crate) id: Option<u32>,
    pub(crate) name: Option<String>,
    pub(crate) page_id: Option<u32>,
    pub(crate) model_name: Option<String>,
}

/// Scan drawing-owned `(normalized_name, base_offset, payload)` entries.
/// Embedded internal-part sections (`*IntPrt*`) are excluded so their sheet
/// records do not mix with the host drawing.
pub(crate) fn scan<'a>(
    sections: impl IntoIterator<Item = (&'a str, usize, &'a [u8])>,
) -> Option<DrawingScan> {
    let mut out = DrawingScan::default();
    for (name, base, payload) in sections {
        match name {
            "Dwg_Models" => {
                out.referenced_models
                    .extend(parse_model_names(payload, base));
            }
            "Dwg_Objects" => {
                for model in parse_model_refs(payload, base) {
                    if !out
                        .referenced_models
                        .iter()
                        .any(|existing| existing.name.eq_ignore_ascii_case(&model.name))
                    {
                        out.referenced_models.push(model);
                    }
                }
            }
            "Dwg_Drawing" | "DwgData" => {
                out.sheets.extend(parse_sheets(payload, base));
                out.view_arrays.extend(parse_view_arrays(payload, base));
            }
            _ => {}
        }
    }
    (!out.is_empty()).then_some(out)
}

fn cstr(view: &mut View<'_>) -> Option<String> {
    let len = view.unread().iter().position(|&byte| byte == 0)?;
    let bytes = view.take(len)?;
    view.skip(1)?;
    let text = std::str::from_utf8(bytes).ok()?;
    (!text.is_empty() && !text.chars().any(char::is_control)).then(|| text.to_owned())
}

fn optional_cstr_field(view: &mut View<'_>, marker: &[u8]) -> Option<String> {
    if !view.unread().starts_with(marker) {
        return None;
    }
    let mut probe = *view;
    probe.skip(marker.len())?;
    let value = cstr(&mut probe)?;
    *view = probe;
    Some(value)
}

fn scalar_value(view: &mut View<'_>) -> Option<f64> {
    let head = view.u8()?;
    frame_scalar(head, view)
}

fn signed_compact(view: &mut View<'_>) -> Option<i32> {
    if view.unread().first() == Some(&0xf6) {
        view.skip(1)?;
        return Some(-1);
    }
    i32::try_from(complete_compact(view)?).ok()
}

fn parse_model_names(payload: &[u8], base: usize) -> Vec<ReferencedModel> {
    let mut models = Vec::new();
    let mut from = 0_usize;
    while let Some(at) = find_from(payload, MODEL_NAMES_FIELD, from) {
        let Some(next_from) = at.checked_add(1) else {
            break;
        };
        let Some(after) = at.checked_add(MODEL_NAMES_FIELD.len()) else {
            break;
        };
        let mut view = View::over_retained(payload);
        if view.seek(after).is_none() || expect(&mut view, &[0xf8]).is_none() {
            from = next_from;
            continue;
        }
        let Some(count) = complete_compact(&mut view).and_then(|count| {
            view.counted(u64::from(count), 1)
                .map(cadmpeg_core::decode::BoundedCount::get)
        }) else {
            from = next_from;
            continue;
        };
        for _ in 0..count {
            let Some(offset) = base.checked_add(view.position()) else {
                break;
            };
            let Some(name) = cstr(&mut view) else {
                break;
            };
            models.push(ReferencedModel {
                offset,
                name,
                object_type: None,
            });
        }
        from = view.position().max(next_from);
    }
    models
}

fn parse_model_refs(payload: &[u8], base: usize) -> Vec<ReferencedModel> {
    let mut models = Vec::new();
    let mut from = 0_usize;
    while let Some(at) = find_from(payload, MODEL_REFS_FIELD, from) {
        let Some(next_from) = at.checked_add(1) else {
            break;
        };
        let Some(after) = at.checked_add(MODEL_REFS_FIELD.len()) else {
            break;
        };
        let mut view = View::over_retained(payload);
        if view.seek(after).is_none() || expect(&mut view, &[0xe3]).is_none() {
            from = next_from;
            continue;
        }
        let object_type = if expect(&mut view, b"\xe0\x01object_type\0").is_some() {
            view.u8()
        } else {
            None
        };
        if expect(&mut view, b"\xe0\nname\0").is_none() {
            from = next_from;
            continue;
        }
        if let (Some(offset), Some(name)) = (base.checked_add(at), cstr(&mut view)) {
            models.push(ReferencedModel {
                offset,
                name,
                object_type,
            });
        }
        from = view.position().max(next_from);
    }
    models
}

fn parse_sheets(payload: &[u8], base: usize) -> Vec<SheetRecord> {
    let mut sheets = Vec::new();
    let mut from = 0_usize;
    while let Some(at) = find_from(payload, FORMAT_INFO_FIELD, from) {
        let Some(next_from) = at.checked_add(1) else {
            break;
        };
        let Some(after) = at.checked_add(FORMAT_INFO_FIELD.len()) else {
            break;
        };
        if let Some((record, next)) = parse_one_sheet(payload, base, at, after) {
            sheets.push(record);
            from = next.max(next_from);
        } else {
            from = next_from;
        }
    }
    sheets
}

fn parse_one_sheet(
    payload: &[u8],
    base: usize,
    start: usize,
    after: usize,
) -> Option<(SheetRecord, usize)> {
    let mut view = View::over_retained(payload);
    view.seek(after)?;
    let size_flag = complete_compact(&mut view)?;
    expect(&mut view, b"\xe0\x02x_size\0")?;
    let x_size = scalar_value(&mut view)?;
    expect(&mut view, b"\xe0\x02y_size\0")?;
    let y_size = scalar_value(&mut view)?;
    let saved_unit = if expect(&mut view, b"\xe0\x02saved_grid_step\0").is_some() {
        scalar_value(&mut view)?;
        if expect(&mut view, b"\xe0\x01saved_unit\0").is_some() {
            complete_compact(&mut view)
        } else {
            None
        }
    } else {
        None
    };
    let name_marker = b"\xe0\nname\0";
    let name_rel = find_from(view.unread(), name_marker, 0).filter(|&rel| rel <= 64);
    let mut format_name = None;
    let mut page_number = None;
    let mut screen_height = None;
    let mut screen_width = None;
    let mut draw_scale = None;
    let mut sheet_name = None;
    if let Some(rel) = name_rel {
        view.skip(rel.checked_add(name_marker.len())?)?;
        if view.unread().first() == Some(&0xf2) {
            view.skip(1)?;
        }
        format_name = cstr(&mut view);
        if expect(&mut view, b"\xe0\x01page_number\0").is_some() {
            page_number = signed_compact(&mut view);
        }
        if expect(&mut view, b"\xe0\x02height\0").is_some() {
            screen_height = scalar_value(&mut view);
        }
        if expect(&mut view, b"\xe0\x02width\0").is_some() {
            screen_width = scalar_value(&mut view);
        }
        if expect(&mut view, b"\xe0\x02draw_scale\0").is_some() {
            draw_scale = scalar_value(&mut view);
        }
        if expect(&mut view, b"\xe0\x01attributes\0").is_some() {
            if view.unread().first() == Some(&0xf1) {
                view.skip(1)?;
            }
            complete_compact(&mut view)?;
        }
        sheet_name = optional_cstr_field(&mut view, b"\xe0\nsheet_name\0");
    }
    Some((
        SheetRecord {
            offset: base.checked_add(start)?,
            format_name,
            page_number,
            sheet_name,
            size_flag,
            x_size,
            y_size,
            saved_unit,
            screen_width,
            screen_height,
            draw_scale,
        },
        view.position(),
    ))
}

fn parse_view_arrays(payload: &[u8], base: usize) -> Vec<ViewArrayRecord> {
    let mut arrays = Vec::new();
    let mut from = 0_usize;
    while let Some(at) = find_from(payload, VIEW_PTRS_FIELD, from) {
        let Some(next_from) = at.checked_add(1) else {
            break;
        };
        let Some(after) = at.checked_add(VIEW_PTRS_FIELD.len()) else {
            break;
        };
        let mut view = View::over_retained(payload);
        if view.seek(after).is_none() || expect(&mut view, &[0xf8]).is_none() {
            from = next_from;
            continue;
        }
        let Some(declared) = complete_compact(&mut view).and_then(|count| {
            view.counted(u64::from(count), 1)
                .map(cadmpeg_core::decode::BoundedCount::get)
        }) else {
            from = next_from;
            continue;
        };
        let first_view = if declared > 0 {
            parse_first_view_header(view.unread())
        } else {
            None
        };
        if let Some(offset) = base.checked_add(at) {
            arrays.push(ViewArrayRecord {
                offset,
                declared,
                first_view,
            });
        }
        from = view.position().max(next_from);
    }
    arrays
}

fn parse_first_view_header(slice: &[u8]) -> Option<ViewHeader> {
    const ID: &[u8] = b"\xe0\x01id\0";
    const NAME: &[u8] = b"\xe0\nname\0";
    const PAGE_ID: &[u8] = b"\xe0\x01page_id\0";
    const MODEL_NAME: &[u8] = b"\xe0\nmodel_name\0";
    let limit = slice.len().min(1024);
    let window = &slice[..limit];
    let id = find_from(window, ID, 0).and_then(|at| {
        let mut view = View::over_retained(window);
        view.seek(at.checked_add(ID.len())?)?;
        complete_compact(&mut view)
    });
    let name = find_from(window, NAME, 0).and_then(|at| {
        let mut view = View::over_retained(window);
        view.seek(at.checked_add(NAME.len())?)?;
        cstr(&mut view)
    });
    let page_id = find_from(window, PAGE_ID, 0).and_then(|at| {
        let mut view = View::over_retained(window);
        view.seek(at.checked_add(PAGE_ID.len())?)?;
        complete_compact(&mut view)
    });
    let model_name = find_from(window, MODEL_NAME, 0).and_then(|at| {
        let mut view = View::over_retained(window);
        view.seek(at.checked_add(MODEL_NAME.len())?)?;
        cstr(&mut view)
    });
    if id.is_none() && name.is_none() && page_id.is_none() && model_name.is_none() {
        return None;
    }
    Some(ViewHeader {
        id,
        name,
        page_id,
        model_name,
    })
}

#[cfg(test)]
mod tests;
