// SPDX-License-Identifier: Apache-2.0
//! Projection of Vectorworks saved views (`type 49` + `43`), style resources
//! (hatches `66`, line types `96`, gradients `120`, tiles `108`, text styles
//! `109`), worksheets (`18`, `56`, `60`), placed bitmaps (`14`), and embedded
//! image fills / shader bitmaps (`119`).

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::assets::{Asset, AssetId};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{Identity, PmiId};
use cadmpeg_ir::native::{NativeRecord, NativeToken};
use cadmpeg_ir::pmi::{Placement, PmiAnnotation, PmiDefinition, Presentation, PresentationForm};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Angle;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FiniteVector;
use serde_json::{Map, Value};

use crate::loss::VwxLossCode;
use crate::records::{kind, RecordTree};
use crate::tables::DocumentTables;

use super::drawings::DrawingsIndex;
use super::offsets::{
    bitmap_layout, decode_utf16le_strict, f64_at, hatch_layout, image_media_type, is_orthonormal,
    matrix3_at, skip_dexa_prefix, trim_image_tail, u16_at, u32_at, worksheet_layout, BBox2,
};

const KIND_BITMAP: u8 = 14;
const KIND_TILE: u8 = 108;
const KIND_TEXT_STYLE: u8 = 109;
const KIND_SHADER_BITMAP: u8 = 93;
const KIND_IMAGE_FILL_FOLDER: u8 = kind::CLASS_LIST;
const KIND_WS_PLACEMENT: u8 = 56;
const KIND_WS_SUBROW: u8 = 60;
const KIND_VIEW: u8 = kind::VIEW;
const KIND_SAVED_VIEW: u8 = kind::SAVED_VIEW;
const HATCH_LEVEL_STRIDE: usize = 60;
const GRADIENT_STOP_STRIDE: usize = 24;
const WS_CELL_HEAD: usize = 106;
const WS_VALUE_ROOM: usize = 34;
const MIN_ROTATION_RAD: f64 = 1.0e-12;

fn native_id(kind_name: &str, rec_idx: u32) -> Option<Identity> {
    Identity::new(format!("vwx:native:{kind_name}#{rec_idx}")).ok()
}

fn push_native(
    out: &mut Vec<NativeRecord>,
    kind_name: &str,
    rec_idx: u32,
    fields: Map<String, Value>,
) {
    if let Some(id) = native_id(kind_name, rec_idx) {
        if let Ok(record) = NativeRecord::new(id, fields) {
            out.push(record);
        }
    }
}

fn set_opt_name(fields: &mut Map<String, Value>, tables: &DocumentTables, ref_num: u32) {
    if let Some(name) = tables.names.get(ref_num) {
        if !name.trim().is_empty() {
            fields.insert("name".to_owned(), Value::String(name.to_owned()));
        }
    }
}

fn find_image_in_119(payload: &[u8]) -> Option<(&[u8], &'static str)> {
    // Reversed 4-byte format tag sits in payload +0x40..+0x60 (0x48 in 203+, 0x50 in 195).
    let tag_slice = payload.get(0x40..payload.len().min(0x68))?;
    let expect_png = memchr::memmem::find(tag_slice, b" gnp").is_some();
    let expect_jpg = memchr::memmem::find(tag_slice, b"gepj").is_some();
    if !expect_png && !expect_jpg {
        return None;
    }
    let scan_end = payload.len().min(280);
    let scan_start = 130.min(scan_end);
    let slice = &payload[scan_start..scan_end];
    let (rel, media_type) = if expect_png {
        (
            memchr::memmem::find(slice, b"\x89PNG\r\n\x1a\n")?,
            "image/png",
        )
    } else {
        (memchr::memmem::find(slice, b"\xff\xd8\xff")?, "image/jpeg")
    };
    let raw = &payload[scan_start + rel..];
    let trimmed = trim_image_tail(raw, media_type);
    (!trimmed.is_empty()).then_some((trimmed, media_type))
}

fn placement_for_bitmap(
    tree: &RecordTree<'_>,
    drawings: &DrawingsIndex,
    rec_idx: u32,
    at: Option<FiniteVector<2>>,
    rotation: Option<Angle>,
) -> Placement {
    let mut cur = tree.parent(rec_idx);
    while let Some(anc) = cur {
        if let Some(vp_id) = drawings
            .viewport_by_anno_group
            .get(&anc)
            .or_else(|| drawings.viewport_by_annm_group.get(&anc))
            .or_else(|| drawings.viewport_by_record.get(&anc))
        {
            return Placement::Drawing {
                on: vp_id.clone(),
                at,
                rotation,
            };
        }
        if let Some(sheet_id) = drawings.sheet_by_layer_record.get(&anc) {
            return Placement::Drawing {
                on: sheet_id.clone(),
                at,
                rotation,
            };
        }
        cur = tree.parent(anc);
    }
    Placement::Plane {
        plane: Transform::identity(),
        at,
        rotation,
    }
}

/// Summary of worksheet cell contents extracted from a `type 18` record.
struct WorksheetSummary {
    cols: u16,
    rows: u16,
    non_empty_cells: u64,
    text_cells: u64,
    number_cells: u64,
    formula_cells: u64,
    db_row_cells: u64,
    samples: Vec<Value>,
}

fn parse_worksheet(
    payload: &[u8],
    dims_off: usize,
    slot_table_off: usize,
) -> Option<WorksheetSummary> {
    let cols = u16_at(payload, dims_off)?;
    let rows = u16_at(payload, dims_off + 2)?;
    let slot_count = (usize::from(cols) + 1).checked_mul(usize::from(rows) + 1)?;
    let table_bytes = slot_count.checked_mul(8)?;
    let table_end = slot_table_off.checked_add(table_bytes)?;
    if table_end > payload.len() || slot_count == 0 {
        return None;
    }
    let base_off = slot_table_off.checked_sub(8)?;
    let mut non_empty_cells = 0_u64;
    let mut text_cells = 0_u64;
    let mut number_cells = 0_u64;
    let mut formula_cells = 0_u64;
    let mut db_row_cells = 0_u64;
    let mut samples = Vec::new();
    let mut prev_end = 0_usize;

    for s in 0..slot_count {
        let entry = slot_table_off + s * 8;
        let _flag = u32_at(payload, entry)?;
        let end_rel = usize::try_from(u32_at(payload, entry + 4)?).ok()?;
        if end_rel == 0 {
            continue;
        }
        let end_abs = base_off.checked_add(end_rel)?;
        if end_abs > payload.len() {
            return None;
        }
        let start_abs = if prev_end == 0 { table_end } else { prev_end };
        if end_abs < start_abs {
            return None;
        }
        prev_end = end_abs;
        let cell = &payload[start_abs..end_abs];
        if cell.len() < WS_CELL_HEAD {
            continue;
        }
        let kind_code = cell[WS_CELL_HEAD - 2];
        let mut sample_val = None;
        match kind_code {
            0 => {
                // Text cell: count of UTF-16LE chars sits at cell + 144 (after 106 head + 34 value + 4).
                if let Some(cnt) = u16_at(cell, WS_CELL_HEAD + WS_VALUE_ROOM + 4).map(usize::from) {
                    if cnt == 0 && cell.len() == WS_CELL_HEAD + WS_VALUE_ROOM + 8 {
                        continue;
                    }
                    text_cells += 1;
                    non_empty_cells += 1;
                    let text_start = WS_CELL_HEAD + WS_VALUE_ROOM + 6;
                    if let Some(text_end) = cnt
                        .checked_mul(2)
                        .and_then(|bytes| text_start.checked_add(bytes))
                    {
                        if let Some(raw) = cell.get(text_start..text_end) {
                            if let Some(text) = decode_utf16le_strict(raw) {
                                if !text.is_empty() {
                                    sample_val = Some(Value::String(text));
                                }
                            }
                        }
                    }
                }
            }
            1 | 2 => {
                if kind_code == 1 {
                    formula_cells += 1;
                } else {
                    number_cells += 1;
                }
                non_empty_cells += 1;
                let val_type = cell.get(WS_CELL_HEAD + 4).copied();
                if val_type == Some(0) {
                    if let Some(num) = f64_at(cell, WS_CELL_HEAD + 6).filter(|v| v.is_finite()) {
                        sample_val = serde_json::Number::from_f64(num).map(Value::Number);
                    }
                } else if val_type == Some(1) {
                    if let Some(&b) = cell.get(WS_CELL_HEAD + 6) {
                        sample_val = Some(Value::Bool(b != 0));
                    }
                }
            }
            4 => {
                db_row_cells += 1;
                non_empty_cells += 1;
            }
            _ => {
                non_empty_cells += 1;
            }
        }
        if let Some(val) = sample_val {
            if samples.len() < 32 {
                let mut obj = Map::new();
                obj.insert("slot".to_owned(), Value::from(s));
                obj.insert("kind".to_owned(), Value::from(kind_code));
                obj.insert("value".to_owned(), val);
                samples.push(Value::Object(obj));
            }
        }
    }

    Some(WorksheetSummary {
        cols,
        rows,
        non_empty_cells,
        text_cells,
        number_cells,
        formula_cells,
        db_row_cells,
        samples,
    })
}

fn push_style_record(
    rec_idx: u32,
    rt: u8,
    ref_num: u32,
    pl: &[u8],
    tables: &DocumentTables,
    h_layout: Option<super::offsets::HatchLayout>,
    out: &mut ResourceBuckets,
) {
    match rt {
        kind::HATCH => {
            let Some(hl) = h_layout else {
                return;
            };
            let Some(count) = u16_at(pl, hl.level_count).map(usize::from) else {
                out.damaged += 1;
                return;
            };
            let Some(expected) = count
                .checked_mul(HATCH_LEVEL_STRIDE)
                .and_then(|bytes| hl.levels.checked_add(bytes))
            else {
                out.damaged += 1;
                return;
            };
            if pl.len() != expected {
                out.damaged += 1;
                return;
            }
            let mut fields = Map::new();
            fields.insert("kind".to_owned(), Value::String("hatch".to_owned()));
            set_opt_name(&mut fields, tables, ref_num);
            fields.insert("level_count".to_owned(), Value::from(count));
            push_native(&mut out.styles, "hatch", rec_idx, fields);
        }
        kind::LINE_TYPE => {
            let mut fields = Map::new();
            fields.insert("kind".to_owned(), Value::String("line_type".to_owned()));
            set_opt_name(&mut fields, tables, ref_num);
            if pl.len() == 18 {
                fields.insert("repr".to_owned(), Value::String("stub".to_owned()));
            } else if pl.len() >= 18 && pl[7] == 3 {
                let count = usize::from(pl[17]);
                let mut dashes = Vec::new();
                for i in 0..count {
                    if let Some(d) = f64_at(pl, 18 + i * 8).filter(|v| v.is_finite()) {
                        if let Some(n) = serde_json::Number::from_f64(d) {
                            dashes.push(Value::Number(n));
                        }
                    }
                }
                fields.insert("repr".to_owned(), Value::String("dashed".to_owned()));
                fields.insert("scale_with_thickness".to_owned(), Value::Bool(pl[16] != 0));
                fields.insert("segments".to_owned(), Value::Array(dashes));
            } else if pl.len() >= 18 && pl[7] == 2 {
                fields.insert("repr".to_owned(), Value::String("complex".to_owned()));
            } else {
                out.damaged += 1;
                return;
            }
            push_native(&mut out.styles, "line_type", rec_idx, fields);
        }
        kind::GRADIENT => {
            let Some(count) = u16_at(pl, 2).map(usize::from) else {
                out.damaged += 1;
                return;
            };
            let Some(expected) = count
                .checked_mul(GRADIENT_STOP_STRIDE)
                .and_then(|bytes| 4usize.checked_add(bytes))
            else {
                out.damaged += 1;
                return;
            };
            if pl.len() != expected {
                out.damaged += 1;
                return;
            }
            let mut fields = Map::new();
            fields.insert("kind".to_owned(), Value::String("gradient".to_owned()));
            set_opt_name(&mut fields, tables, ref_num);
            fields.insert("stop_count".to_owned(), Value::from(count));
            push_native(&mut out.styles, "gradient", rec_idx, fields);
        }
        KIND_TILE => {
            let mut fields = Map::new();
            fields.insert("kind".to_owned(), Value::String("tile".to_owned()));
            set_opt_name(&mut fields, tables, ref_num);
            if pl.len() == 42 {
                if let Some(bg) = u16_at(pl, 8) {
                    fields.insert("background_index".to_owned(), Value::from(bg));
                }
            }
            push_native(&mut out.styles, "tile", rec_idx, fields);
        }
        KIND_TEXT_STYLE => {
            let mut fields = Map::new();
            fields.insert("kind".to_owned(), Value::String("text_style".to_owned()));
            set_opt_name(&mut fields, tables, ref_num);
            if let Some(inches) = f64_at(pl, 8).filter(|v| v.is_finite() && *v > 0.0) {
                if let Some(n) = serde_json::Number::from_f64(inches * 72.0) {
                    fields.insert("size_pt".to_owned(), Value::Number(n));
                }
            }
            push_native(&mut out.styles, "text_style", rec_idx, fields);
        }
        _ => {}
    }
}

struct BitmapCtx<'a, 'b> {
    ctx: &'a DecodeContext<'b>,
    tree: &'a RecordTree<'b>,
    tables: &'a DocumentTables,
    drawings: &'a DrawingsIndex,
    bl: super::offsets::BitmapLayout,
}

fn push_bitmap_record(
    bctx: &BitmapCtx<'_, '_>,
    rec_idx: u32,
    ref_num: u32,
    pl: &[u8],
    ir: &mut CadIr,
    damaged: &mut u64,
    budget_drops: &mut u64,
) {
    let start = skip_dexa_prefix(pl, bctx.bl.image);
    let Some(slice) = pl.get(start..) else {
        *damaged += 1;
        return;
    };
    let Some(media_type) = image_media_type(slice) else {
        *damaged += 1;
        return;
    };
    let bytes = trim_image_tail(slice, media_type);
    let Ok(asset_id) = AssetId::mint(format!("vwx:asset:bitmap#{rec_idx}")) else {
        return;
    };
    let name = bctx.tables.names.get(ref_num);
    match Asset::embed(
        bctx.ctx,
        "vwx.bitmap",
        asset_id.clone(),
        name,
        Some(media_type),
        bytes,
    ) {
        Ok(Some(asset)) => {
            ir.model.assets.push(asset);
            if let Ok(pmi_id) = PmiId::mint(format!("vwx:pmi:bitmap#{rec_idx}")) {
                let at = BBox2::read(pl)
                    .map(BBox2::center)
                    .and_then(FiniteVector::new);
                let rotation = matrix3_at(pl, bctx.bl.matrix)
                    .filter(|m| is_orthonormal(*m))
                    .map(|m| m[1].atan2(m[0]))
                    .filter(|a| a.is_finite() && a.abs() > MIN_ROTATION_RAD)
                    .and_then(Angle::new);
                let placement =
                    placement_for_bitmap(bctx.tree, bctx.drawings, rec_idx, at, rotation);
                let mut pres = Presentation::new(None, Some(placement), Vec::new());
                pres.form = Some(PresentationForm::Image);
                pres.assets.push(asset_id);
                ir.model.pmi.push(PmiAnnotation {
                    id: pmi_id,
                    name: name.map(str::to_owned),
                    visible: None,
                    targets: Vec::new(),
                    unstated: None,
                    definition: PmiDefinition::Presentation(pres),
                    native_ref: cadmpeg_ir::native::native_record_id(format!("vwx:rec#{rec_idx}")),
                    native_options: BTreeMap::new(),
                    source_settings: BTreeMap::new(),
                });
            }
        }
        Ok(None) => {}
        Err(_) => *budget_drops += 1,
    }
}

#[derive(Default)]
struct ResourceBuckets {
    saved_views: Vec<NativeRecord>,
    styles: Vec<NativeRecord>,
    worksheets: Vec<NativeRecord>,
    skipped_thumbnails: u64,
    budget_drops: u64,
    damaged: u64,
}

/// Shared context for resource emission.
pub(super) struct ResourceEnv<'a, 'b> {
    pub(super) ctx: &'a DecodeContext<'b>,
    pub(super) token: NativeToken,
    pub(super) tree: &'a RecordTree<'b>,
    pub(super) tables: &'a DocumentTables,
    pub(super) drawings: &'a DrawingsIndex,
    pub(super) format_version: u32,
}

/// Emit saved views, style resources, worksheets, placed bitmaps, and
/// selective embedded image fills / shader bitmaps.
pub(super) fn emit_resources(
    env: &ResourceEnv<'_, '_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let mut out = ResourceBuckets::default();
    let h_layout = hatch_layout(env.format_version);
    let b_layout = bitmap_layout(env.format_version);
    let w_layout = worksheet_layout(env.format_version);

    for rec in env.tree.iter() {
        let rt = rec.rec_type();
        let pl = rec.payload();
        match rt {
            KIND_SAVED_VIEW => {
                if env.format_version < 195 {
                    continue;
                }
                if let Some(view_idx) = env
                    .tree
                    .children(rec.index())
                    .find(|&c| env.tree.get(c).is_some_and(|r| r.rec_type() == KIND_VIEW))
                {
                    let mut fields = Map::new();
                    set_opt_name(&mut fields, env.tables, rec.ref_num());
                    fields.insert("record_ref".to_owned(), Value::from(rec.ref_num()));
                    fields.insert("view_record".to_owned(), Value::from(view_idx));
                    push_native(&mut out.saved_views, "saved_view", rec.index(), fields);
                }
            }
            kind::HATCH | kind::LINE_TYPE | kind::GRADIENT | KIND_TILE | KIND_TEXT_STYLE => {
                if env.format_version < 195 {
                    continue;
                }
                push_style_record(
                    rec.index(),
                    rt,
                    rec.ref_num(),
                    pl,
                    env.tables,
                    h_layout,
                    &mut out,
                );
            }
            kind::WORKSHEET => {
                push_worksheet_summary(
                    pl,
                    rec.index(),
                    rec.ref_num(),
                    env.tables,
                    w_layout,
                    &mut out,
                );
            }
            KIND_WS_PLACEMENT => {
                if env.format_version < 195 {
                    continue;
                }
                let ref_off = if env.format_version <= 203 {
                    0x38
                } else {
                    0x3c
                };
                let mut fields = Map::new();
                fields.insert(
                    "kind".to_owned(),
                    Value::String("worksheet_placement".to_owned()),
                );
                if let Some(ws_ref) = u32_at(pl, ref_off) {
                    fields.insert("worksheet_ref".to_owned(), Value::from(ws_ref));
                }
                push_native(
                    &mut out.worksheets,
                    "worksheet_placement",
                    rec.index(),
                    fields,
                );
            }
            KIND_WS_SUBROW => {
                if env.format_version < 195 {
                    continue;
                }
                let dims_off = if env.format_version <= 203 {
                    0x38
                } else {
                    0x3c
                };
                let mut fields = Map::new();
                fields.insert(
                    "kind".to_owned(),
                    Value::String("worksheet_subrow".to_owned()),
                );
                if let (Some(rows), Some(cols)) = (u16_at(pl, dims_off), u16_at(pl, dims_off + 2)) {
                    fields.insert("rows".to_owned(), Value::from(rows));
                    fields.insert("cols".to_owned(), Value::from(cols));
                }
                push_native(&mut out.worksheets, "worksheet_subrow", rec.index(), fields);
            }
            KIND_BITMAP => {
                if let Some(bl) = b_layout {
                    let bctx = BitmapCtx {
                        ctx: env.ctx,
                        tree: env.tree,
                        tables: env.tables,
                        drawings: env.drawings,
                        bl,
                    };
                    push_bitmap_record(
                        &bctx,
                        rec.index(),
                        rec.ref_num(),
                        pl,
                        ir,
                        &mut out.damaged,
                        &mut out.budget_drops,
                    );
                }
            }
            kind::BITMAP_FILL => {
                if env.format_version < 195 {
                    continue;
                }
                let parent_type = env
                    .tree
                    .parent(rec.index())
                    .and_then(|p| env.tree.get(p))
                    .map(crate::records::Record::rec_type);
                let keep = matches!(
                    parent_type,
                    Some(KIND_SHADER_BITMAP | KIND_IMAGE_FILL_FOLDER)
                ) || (parent_type == Some(kind::TEXTURE) && rec.ref_num() != 0);
                if !keep {
                    out.skipped_thumbnails += 1;
                    continue;
                }
                let Some((bytes, media_type)) = find_image_in_119(pl) else {
                    out.damaged += 1;
                    continue;
                };
                let Ok(asset_id) = AssetId::mint(format!("vwx:asset:image_fill#{}", rec.index()))
                else {
                    continue;
                };
                let name = env.tables.names.get(rec.ref_num());
                match Asset::embed(
                    env.ctx,
                    "vwx.image_fill",
                    asset_id,
                    name,
                    Some(media_type),
                    bytes,
                ) {
                    Ok(Some(asset)) => ir.model.assets.push(asset),
                    Ok(None) => {}
                    Err(_) => out.budget_drops += 1,
                }
            }
            _ => {}
        }
    }

    flush_resource_arenas(env.token, ir, losses, out);
}

fn push_worksheet_summary(
    pl: &[u8],
    rec_idx: u32,
    ref_num: u32,
    tables: &DocumentTables,
    w_layout: Option<super::offsets::WorksheetLayout>,
    out: &mut ResourceBuckets,
) {
    let Some(wl) = w_layout else {
        return;
    };
    let Some(ws) = parse_worksheet(pl, wl.dims, wl.slot_table) else {
        out.damaged += 1;
        return;
    };
    let mut fields = Map::new();
    fields.insert("kind".to_owned(), Value::String("worksheet".to_owned()));
    set_opt_name(&mut fields, tables, ref_num);
    fields.insert("cols".to_owned(), Value::from(ws.cols));
    fields.insert("rows".to_owned(), Value::from(ws.rows));
    fields.insert(
        "non_empty_cells".to_owned(),
        Value::from(ws.non_empty_cells),
    );
    fields.insert("text_cells".to_owned(), Value::from(ws.text_cells));
    fields.insert("number_cells".to_owned(), Value::from(ws.number_cells));
    fields.insert("formula_cells".to_owned(), Value::from(ws.formula_cells));
    fields.insert("db_row_cells".to_owned(), Value::from(ws.db_row_cells));
    if !ws.samples.is_empty() {
        fields.insert("sample_cells".to_owned(), Value::Array(ws.samples));
    }
    push_native(&mut out.worksheets, "worksheet", rec_idx, fields);
}

fn flush_resource_arenas(
    token: NativeToken,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
    out: ResourceBuckets,
) {
    if !out.saved_views.is_empty()
        && ir
            .native
            .own_mut(token)
            .set_arena_records("saved_views", out.saved_views)
            .is_ok()
    {
        losses.push(VwxLossCode::SavedViewsNative.note(
            "saved views retained as native records because CADIR has no 3D presentation-view arena",
        ));
    }
    if !out.styles.is_empty()
        && ir
            .native
            .own_mut(token)
            .set_arena_records("styles", out.styles)
            .is_ok()
    {
        losses.push(VwxLossCode::StylesNative.note(
            "hatches, line types, gradients, tiles, and text styles retained as native records",
        ));
    }
    if !out.worksheets.is_empty()
        && ir
            .native
            .own_mut(token)
            .set_arena_records("worksheets", out.worksheets)
            .is_ok()
    {
        losses.push(VwxLossCode::WorksheetsNative.note(
            "worksheets retained as compact native summaries because CADIR has no document spreadsheet arena",
        ));
    }
    if out.skipped_thumbnails > 0 {
        losses.push(
            VwxLossCode::ThumbnailsSkipped
                .note("anonymous resource-browser preview thumbnails were skipped"),
        );
    }
    if out.budget_drops > 0 {
        losses.push(
            VwxLossCode::RecordDamaged
                .note("one or more embedded images exceeded the decode retention budget"),
        );
    }
    if out.damaged > 0 {
        losses.push(
            VwxLossCode::RecordDamaged
                .note("one or more style, worksheet, or image records could not be parsed"),
        );
    }
}
