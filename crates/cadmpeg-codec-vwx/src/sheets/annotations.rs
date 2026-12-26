// SPDX-License-Identifier: Apache-2.0
//! Projection of Vectorworks font tables (`type 74`), text (`type 10`),
//! dimensions (`type 63`), and `Callout` plug-in objects (`type 86` + `47`/`48`)
//! into CADIR PMI annotations.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::PmiId;
use cadmpeg_ir::pmi::{
    DimensionDisplay, HorizontalAnchor, Placement, PmiAnnotation, PmiDefinition, PmiDimension,
    PmiDimensionKind, PmiQuantity, PmiValue, Presentation, PresentationForm, TextAnchor, TextStyle,
    VerticalAnchor,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, PositiveLength};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FiniteVector;

use crate::loss::VwxLossCode;
use crate::records::{kind, RecordTree};
use crate::tables::{DocumentTables, LayerKind};

use super::drawings::DrawingsIndex;
use super::offsets::{
    decode_utf16le_cstr_printable, decode_utf16le_strict, dimension_layout, f64_at, text_layout,
    u16_at, u32_at, DimensionLayout, TextLayout,
};

const FONT_TABLE_KIND: u8 = 74;
const FONT_ENTRY_STRIDE: usize = 518;
const FONT_NAME_OFF: usize = 4;
const FONT_NAME_LEN: usize = 512;
const MM_PER_POINT: f64 = 25.4 / 72.0;

const KIND_RECORD_FORMAT: u8 = kind::RECORD_FORMAT;
const KIND_RECORD_INSTANCE: u8 = kind::RECORD;
const FORMAT_FIELD_STRIDE: usize = 136;
const MIN_ROTATION_RAD: f64 = 1.0e-12;

/// Parsed `type 74` font table indexed 0-based (matching text run font indices).
#[derive(Debug, Default)]
pub(crate) struct FontTable {
    names: Vec<String>,
}

impl FontTable {
    pub(crate) fn from_tree(tree: &RecordTree<'_>) -> Self {
        for rec in tree.iter() {
            if rec.rec_type() != FONT_TABLE_KIND {
                continue;
            }
            if let Some(table) = Self::parse(rec.payload()) {
                return table;
            }
        }
        Self::default()
    }

    pub(crate) fn parse(payload: &[u8]) -> Option<Self> {
        let count = usize::from(u16_at(payload, 0)?);
        let expected = 2usize.checked_add(count.checked_mul(FONT_ENTRY_STRIDE)?)?;
        if payload.len() != expected {
            return None;
        }
        let mut names = Vec::with_capacity(count);
        for i in 0..count {
            let entry = 2 + i * FONT_ENTRY_STRIDE;
            let name_bytes =
                payload.get(entry + FONT_NAME_OFF..entry + FONT_NAME_OFF + FONT_NAME_LEN)?;
            let name = decode_utf16le_cstr_printable(name_bytes).unwrap_or_default();
            names.push(name);
        }
        Some(Self { names })
    }

    pub(crate) fn get(&self, index: usize) -> Option<&str> {
        let name = self.names.get(index)?;
        (!name.is_empty()).then_some(name.as_str())
    }
}

/// Decoded `type 10` text payload.
#[derive(Debug)]
pub(crate) struct DecodedText {
    pub(crate) text: String,
    pub(crate) x_mm: f64,
    pub(crate) y_mm: f64,
    pub(crate) rotation_rad: f64,
    pub(crate) anchor: Option<TextAnchor>,
    pub(crate) approx_vertical_anchor: bool,
    pub(crate) font_family: Option<String>,
    pub(crate) size_pt: Option<f64>,
    pub(crate) run_count: usize,
}

enum TextParseResult {
    Ok(DecodedText),
    MissingCharacters,
    Damaged,
}

fn decode_h_align(byte: u8) -> Option<HorizontalAnchor> {
    match byte {
        1 => Some(HorizontalAnchor::Left),
        2 => Some(HorizontalAnchor::Center),
        3 => Some(HorizontalAnchor::Right),
        _ => None,
    }
}

fn decode_v_align(byte: u8) -> Option<(VerticalAnchor, bool)> {
    match byte {
        1 => Some((VerticalAnchor::Top, false)),
        2 => Some((VerticalAnchor::Baseline, false)),
        3 => Some((VerticalAnchor::Middle, false)),
        4 => Some((VerticalAnchor::Baseline, true)),
        5 => Some((VerticalAnchor::Bottom, false)),
        _ => None,
    }
}

fn parse_text_record(payload: &[u8], tl: TextLayout, fonts: &FontTable) -> TextParseResult {
    let Some(cc) = u16_at(payload, tl.char_count).map(usize::from) else {
        return TextParseResult::Damaged;
    };
    if cc == 0 {
        return TextParseResult::MissingCharacters;
    }
    let (Some(y_mm), Some(x_mm), Some(sin_t), Some(cos_t)) = (
        f64_at(payload, tl.transform6),
        f64_at(payload, tl.transform6 + 8),
        f64_at(payload, tl.transform6 + 16),
        f64_at(payload, tl.transform6 + 24),
    ) else {
        return TextParseResult::Damaged;
    };
    if !x_mm.is_finite() || !y_mm.is_finite() || !sin_t.is_finite() || !cos_t.is_finite() {
        return TextParseResult::Damaged;
    }
    let (Some(&v_raw), Some(&h_raw)) = (payload.get(tl.v_align), payload.get(tl.h_align)) else {
        return TextParseResult::Damaged;
    };
    let (Some(lc), Some(rc), Some(sc)) = (
        u16_at(payload, tl.line_count).map(usize::from),
        u16_at(payload, tl.line_count + 2).map(usize::from),
        u16_at(payload, tl.line_count + 4).map(usize::from),
    ) else {
        return TextParseResult::Damaged;
    };
    if rc == 0 || sc == 0 {
        return TextParseResult::Damaged;
    }
    let Some(head) = tl
        .line_count
        .checked_add(6)
        .and_then(|v| v.checked_add(lc.checked_mul(2)?))
    else {
        return TextParseResult::Damaged;
    };
    let Some(fixed_block) = rc
        .checked_mul(tl.run_size)
        .and_then(|v| v.checked_add(4))
        .and_then(|v| v.checked_add(sc.checked_sub(1)?.checked_mul(4)?))
    else {
        return TextParseResult::Damaged;
    };
    let tail_full = cc
        .checked_mul(10)
        .and_then(|v| payload.len().checked_sub(v));
    let tail_ok = tail_full
        .and_then(|t| t.checked_sub(head))
        .and_then(|gap| gap.checked_sub(fixed_block))
        .is_some_and(|rem| rem.is_multiple_of(10));
    if !tail_ok {
        // Guard the rare variant where the trailing 2*cc UTF-16LE bytes are absent
        // and the record ends directly after the cc f64 advance widths.
        let no_chars_ok = cc
            .checked_mul(8)
            .and_then(|v| payload.len().checked_sub(v))
            .and_then(|t| t.checked_sub(head))
            .and_then(|gap| gap.checked_sub(fixed_block))
            .is_some_and(|rem| rem.is_multiple_of(10));
        return if no_chars_ok {
            TextParseResult::MissingCharacters
        } else {
            TextParseResult::Damaged
        };
    }

    let Some(char_start) = cc.checked_mul(2).and_then(|v| payload.len().checked_sub(v)) else {
        return TextParseResult::Damaged;
    };
    let Some(raw_text) = decode_utf16le_strict(&payload[char_start..]) else {
        return TextParseResult::Damaged;
    };
    let text = raw_text.replace("\r\n", "\n").replace('\r', "\n");

    let run0 = &payload[head..head + tl.run_size];
    let font_idx = u16_at(run0, tl.run_font_off).map(usize::from);
    let font_family = font_idx.and_then(|i| fonts.get(i).map(str::to_owned));
    let size_pt = if tl.run_size_is_f64 {
        f64_at(run0, 0).filter(|v| v.is_finite() && *v > 0.0)
    } else {
        u16_at(run0, 0).map(f64::from).filter(|v| *v > 0.0)
    };

    let (v_anchor, approx_v) = decode_v_align(v_raw).unzip();
    let h_anchor = decode_h_align(h_raw);
    let anchor = match (h_anchor, v_anchor) {
        (Some(horizontal), Some(vertical)) => Some(TextAnchor {
            horizontal,
            vertical,
        }),
        _ => None,
    };

    TextParseResult::Ok(DecodedText {
        text,
        x_mm,
        y_mm,
        rotation_rad: sin_t.atan2(cos_t),
        anchor,
        approx_vertical_anchor: approx_v.unwrap_or(false),
        font_family,
        size_pt,
        run_count: rc,
    })
}

fn build_text_style(
    font_family: Option<String>,
    size_pt: Option<f64>,
    scale_factor: f64,
) -> Option<TextStyle> {
    let height = size_pt
        .map(|pt| pt * MM_PER_POINT * scale_factor)
        .and_then(PositiveLength::new);
    let font_family = font_family.filter(|name| !name.trim().is_empty());
    let style = TextStyle {
        height,
        font_family,
    };
    (!style.is_empty()).then_some(style)
}

fn placement_for_record(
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

fn pmi_id(prefix: &str, rec_idx: u32) -> Option<PmiId> {
    PmiId::mint(format!("vwx:pmi:{prefix}#{rec_idx}")).ok()
}

fn parse_angle_degrees_from_text(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    let num = trimmed.strip_suffix('°')?.trim();
    let deg: f64 = num.replace(',', ".").parse().ok()?;
    (deg.is_finite() && deg > 0.0).then_some(deg.to_radians())
}

struct DimEmit<'a> {
    dim_idx: u32,
    dl: DimensionLayout,
    child_text_idx: Option<u32>,
    t_layout: Option<TextLayout>,
    fonts: &'a FontTable,
}

struct FormatSchema {
    text_field: Option<(u16, u16)>,
    lead_x: Option<(u16, u16)>,
    lead_y: Option<(u16, u16)>,
    sec_x: Option<(u16, u16)>,
    sec_y: Option<(u16, u16)>,
    field_count: usize,
}

fn collect_callout_formats(tree: &RecordTree<'_>) -> BTreeMap<u32, FormatSchema> {
    let mut out = BTreeMap::new();
    for rec in tree.iter() {
        if rec.rec_type() != KIND_RECORD_FORMAT || rec.ref_num() == 0 {
            continue;
        }
        let pl = rec.payload();
        let Some(fc) = u32_at(pl, 0).and_then(|v| usize::try_from(v).ok()) else {
            continue;
        };
        let Some(expected) = fc
            .checked_mul(FORMAT_FIELD_STRIDE)
            .and_then(|v| 16usize.checked_add(v))
        else {
            continue;
        };
        if pl.len() != expected {
            continue;
        }
        let mut schema = FormatSchema {
            text_field: None,
            lead_x: None,
            lead_y: None,
            sec_x: None,
            sec_y: None,
            field_count: fc,
        };
        for i in 0..fc {
            let entry = 16 + i * FORMAT_FIELD_STRIDE;
            let (Some(kind_code), Some(fo)) = (u16_at(pl, entry), u16_at(pl, entry + 2)) else {
                break;
            };
            let Some(name) =
                decode_utf16le_cstr_printable(&pl[entry + 8..entry + FORMAT_FIELD_STRIDE])
            else {
                continue;
            };
            match name.as_str() {
                "Text" => schema.text_field = Some((kind_code, fo)),
                "__LeadingLeaderPointX" => schema.lead_x = Some((kind_code, fo)),
                "__LeadingLeaderPointY" => schema.lead_y = Some((kind_code, fo)),
                "__SecondaryLeaderPointX" => schema.sec_x = Some((kind_code, fo)),
                "__SecondaryLeaderPointY" => schema.sec_y = Some((kind_code, fo)),
                _ => {}
            }
        }
        if schema.text_field.is_some() && schema.lead_x.is_some() && schema.lead_y.is_some() {
            out.insert(rec.ref_num(), schema);
        }
    }
    out
}

fn read_record_string(pl: &[u8], off0: usize, fo: u16) -> Option<String> {
    let base = off0.checked_add(usize::from(fo))?;
    let byte_len = usize::try_from(u32_at(pl, base)?).ok()?;
    let rel_off = usize::try_from(u32_at(pl, base.checked_add(4)?)?).ok()?;
    if byte_len == 0 {
        return None;
    }
    let start = off0.checked_add(rel_off)?;
    let end = start.checked_add(byte_len)?;
    let raw = pl.get(start..end)?;
    decode_utf16le_strict(raw).map(|s| s.replace("\r\n", "\n").replace('\r', "\n"))
}

fn read_record_f64(pl: &[u8], off0: usize, fo: u16) -> Option<f64> {
    let base = off0.checked_add(usize::from(fo))?;
    f64_at(pl, base).filter(|v| v.is_finite())
}

fn find_first_text_in_subtree(tree: &RecordTree<'_>, root_idx: u32) -> Option<u32> {
    let mut stack = vec![root_idx];
    while let Some(cur) = stack.pop() {
        let Some(rec) = tree.get(cur) else {
            continue;
        };
        if cur != root_idx && rec.rec_type() == kind::TEXT {
            return Some(cur);
        }
        let children: Vec<u32> = tree.children(cur).collect();
        for c in children.into_iter().rev() {
            stack.push(c);
        }
    }
    None
}

fn annotation_shell(id: PmiId, name: Option<String>, definition: PmiDefinition) -> PmiAnnotation {
    PmiAnnotation {
        id,
        name,
        visible: None,
        targets: Vec::new(),
        unstated: None,
        definition,
        native_ref: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }
}

#[derive(Default)]
struct AnnotationFlags {
    unmapped_layout: u64,
    missing_text: u64,
    damaged_text: u64,
    multirun_text: u64,
    approx_anchor: u64,
    dim_partial: u64,
    callout_partial: u64,
}

struct AnnEnv<'a, 'b> {
    ctx: &'a DecodeContext<'b>,
    tree: &'a RecordTree<'b>,
    tables: &'a DocumentTables,
    drawings: &'a DrawingsIndex,
    format_version: u32,
}

/// Emit text (`type 10`), dimension (`type 63`), and `Callout` plug-in object
/// (`type 86`) PMI annotations.
pub(super) fn emit_annotations(
    ctx: &DecodeContext<'_>,
    tree: &RecordTree<'_>,
    tables: &DocumentTables,
    drawings: &DrawingsIndex,
    format_version: u32,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let env = AnnEnv {
        ctx,
        tree,
        tables,
        drawings,
        format_version,
    };
    let fonts = FontTable::from_tree(tree);
    let t_layout = text_layout(format_version);
    let mut flags = AnnotationFlags::default();
    let consumed_texts = emit_dimensions(&env, t_layout, &fonts, ir, losses, &mut flags)?;
    emit_texts(&env, t_layout, &fonts, &consumed_texts, ir, &mut flags)?;
    emit_callouts(&env, ir, &mut flags)?;
    push_annotation_losses(&flags, losses);
    Ok(())
}

fn emit_dimensions(
    env: &AnnEnv<'_, '_>,
    t_layout: Option<TextLayout>,
    fonts: &FontTable,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
    flags: &mut AnnotationFlags,
) -> Result<BTreeSet<u32>, CodecError> {
    let d_layout = dimension_layout(env.format_version);
    let mut consumed_texts = BTreeSet::new();
    for rec in env.tree.iter() {
        if rec.rec_type() != kind::DIMENSION {
            continue;
        }
        let Some(dl) = d_layout else {
            flags.unmapped_layout += 1;
            continue;
        };
        let child_text_idx = find_first_text_in_subtree(env.tree, rec.index());
        if let Some(ti) = child_text_idx {
            consumed_texts.insert(ti);
        }
        let dim = DimEmit {
            dim_idx: rec.index(),
            dl,
            child_text_idx,
            t_layout,
            fonts,
        };
        if emit_dimension(env.ctx, env.tree, env.tables, env.drawings, &dim, ir)? {
            flags.dim_partial += 1;
        } else {
            losses.push(VwxLossCode::RecordDamaged.note("skipped damaged dimension record"));
        }
    }
    Ok(consumed_texts)
}

fn emit_texts(
    env: &AnnEnv<'_, '_>,
    t_layout: Option<TextLayout>,
    fonts: &FontTable,
    consumed_texts: &BTreeSet<u32>,
    ir: &mut CadIr,
    flags: &mut AnnotationFlags,
) -> Result<(), CodecError> {
    for rec in env.tree.iter() {
        if rec.rec_type() != kind::TEXT || consumed_texts.contains(&rec.index()) {
            continue;
        }
        let Some(tl) = t_layout else {
            flags.unmapped_layout += 1;
            continue;
        };
        match parse_text_record(rec.payload(), tl, fonts) {
            TextParseResult::MissingCharacters => flags.missing_text += 1,
            TextParseResult::Damaged => flags.damaged_text += 1,
            TextParseResult::Ok(decoded) => {
                let Some(id) = pmi_id("text", rec.index()) else {
                    continue;
                };
                let at = FiniteVector::new([decoded.x_mm, decoded.y_mm]);
                let rotation = (decoded.rotation_rad.abs() > MIN_ROTATION_RAD)
                    .then(|| Angle::new(decoded.rotation_rad))
                    .flatten();
                let (placement, scale_factor) = placement_for_record(
                    env.tree,
                    env.tables,
                    env.drawings,
                    rec.index(),
                    at,
                    rotation,
                );
                let mut presentation =
                    Presentation::new(Some(decoded.text), Some(placement), Vec::new());
                presentation.form = Some(PresentationForm::Note);
                presentation.anchor = decoded.anchor;
                presentation.text_style =
                    build_text_style(decoded.font_family, decoded.size_pt, scale_factor);
                if decoded.run_count > 1 {
                    flags.multirun_text += 1;
                }
                if decoded.approx_vertical_anchor {
                    flags.approx_anchor += 1;
                }
                let mut ann = annotation_shell(id, None, PmiDefinition::Presentation(presentation));
                ann.native_ref =
                    cadmpeg_ir::native::native_record_id(format!("vwx:rec#{}", rec.index()));
                env.ctx.charge_entities(1, "vwx.text")?;
                ir.model.pmi.push(ann);
            }
        }
    }
    Ok(())
}

fn emit_callouts(
    env: &AnnEnv<'_, '_>,
    ir: &mut CadIr,
    flags: &mut AnnotationFlags,
) -> Result<(), CodecError> {
    let callout_formats = collect_callout_formats(env.tree);
    if callout_formats.is_empty() {
        return Ok(());
    }
    for rec in env.tree.iter() {
        if rec.rec_type() != kind::PLUG_IN_OBJECT {
            continue;
        }
        for child_idx in env.tree.children(rec.index()) {
            let Some(child) = env.tree.get(child_idx) else {
                continue;
            };
            if child.rec_type() != KIND_RECORD_INSTANCE {
                continue;
            }
            let pl = child.payload();
            let Some(fmt_ref) = u32_at(pl, 0) else {
                continue;
            };
            let Some(schema) = callout_formats.get(&fmt_ref) else {
                continue;
            };
            let Some(fc) = u16_at(pl, 4).map(usize::from) else {
                continue;
            };
            if fc != schema.field_count {
                continue;
            }
            let off0 = 6 + fc;
            let Some((_, text_fo)) = schema.text_field else {
                continue;
            };
            let text = read_record_string(pl, off0, text_fo);
            let path = read_callout_path(pl, off0, schema);
            if text.is_none() && path.is_empty() {
                continue;
            }
            let Some(id) = pmi_id("callout", rec.index()) else {
                continue;
            };
            let (placement, _scale) =
                placement_for_record(env.tree, env.tables, env.drawings, rec.index(), None, None);
            let mut pres = Presentation::new(text, Some(placement), Vec::new());
            pres.form = Some(PresentationForm::Leader { path });
            let mut ann = annotation_shell(id, None, PmiDefinition::Presentation(pres));
            ann.native_ref =
                cadmpeg_ir::native::native_record_id(format!("vwx:rec#{}", rec.index()));
            env.ctx.charge_entities(1, "vwx.callout")?;
            ir.model.pmi.push(ann);
            flags.callout_partial += 1;
            break;
        }
    }
    Ok(())
}

fn read_callout_path(pl: &[u8], off0: usize, schema: &FormatSchema) -> Vec<FiniteVector<2>> {
    let mut path = Vec::new();
    for pair in [(schema.lead_x, schema.lead_y), (schema.sec_x, schema.sec_y)] {
        if let (Some((_, x_fo)), Some((_, y_fo))) = pair {
            if let (Some(x), Some(y)) = (
                read_record_f64(pl, off0, x_fo),
                read_record_f64(pl, off0, y_fo),
            ) {
                if let Some(pt) = FiniteVector::new([x, y]) {
                    path.push(pt);
                }
            }
        }
    }
    path
}

fn push_annotation_losses(flags: &AnnotationFlags, losses: &mut Vec<LossNote>) {
    if flags.unmapped_layout > 0 {
        losses.push(
            VwxLossCode::LayoutUnsupported
                .note("text or dimension records exist in an unverified format version layout"),
        );
    }
    if flags.missing_text > 0 {
        losses.push(
            VwxLossCode::TextUnavailable
                .note("one or more text records omit trailing character bytes"),
        );
    }
    if flags.damaged_text > 0 {
        losses
            .push(VwxLossCode::RecordDamaged.note("one or more text records could not be parsed"));
    }
    if flags.multirun_text > 0 {
        losses.push(
            VwxLossCode::TextStylePartial
                .note("multi-run text formatting collapsed to the first style run"),
        );
    }
    if flags.approx_anchor > 0 {
        losses.push(
            VwxLossCode::TextStylePartial
                .note("bottom-baseline text alignment approximated as baseline anchor"),
        );
    }
    if flags.dim_partial > 0 {
        losses
            .push(VwxLossCode::DimensionPartial.note(
                "dimension tolerance text, override flags, and associativity are not mapped",
            ));
    }
    if flags.callout_partial > 0 {
        losses.push(
            VwxLossCode::CalloutPartial
                .note("callout leader styling, bubble geometry, and arrowheads are not mapped"),
        );
    }
}

fn emit_dimension(
    ctx: &DecodeContext<'_>,
    tree: &RecordTree<'_>,
    tables: &DocumentTables,
    drawings: &DrawingsIndex,
    dim: &DimEmit<'_>,
    ir: &mut CadIr,
) -> Result<bool, CodecError> {
    let dim_idx = dim.dim_idx;
    let dl = dim.dl;
    let Some(rec) = tree.get(dim_idx) else {
        return Ok(false);
    };
    let pl = rec.payload();
    let Some(kind_code) = u16_at(pl, dl.kind) else {
        return Ok(false);
    };
    let (Some(y1), Some(x1), Some(y2), Some(x2)) = (
        f64_at(pl, dl.points),
        f64_at(pl, dl.points + 8),
        f64_at(pl, dl.points + 16),
        f64_at(pl, dl.points + 24),
    ) else {
        return Ok(false);
    };
    if !x1.is_finite() || !y1.is_finite() || !x2.is_finite() || !y2.is_finite() {
        return Ok(false);
    }
    let dim_kind = match kind_code {
        0 | 1 => PmiDimensionKind::Linear,
        3 => PmiDimensionKind::Radius,
        4 => PmiDimensionKind::Diameter,
        5 => PmiDimensionKind::Angular,
        _ => return Ok(false),
    };
    let is_angular = dim_kind.is_angular();

    let decoded_child = dim.child_text_idx.and_then(|ti| {
        let tr = tree.get(ti)?;
        match parse_text_record(tr.payload(), dim.t_layout?, dim.fonts) {
            TextParseResult::Ok(d) => Some(d),
            _ => None,
        }
    });

    let mut semantic = PmiDimension::new(dim_kind);
    if is_angular {
        if let Some(rad) = decoded_child
            .as_ref()
            .and_then(|d| parse_angle_degrees_from_text(&d.text))
        {
            if let Some(val) = PmiValue::new(rad, PmiQuantity::Angle) {
                semantic.nominal = Some(Dimension::Literal(val));
            }
        }
    } else {
        let dist = f64::hypot(x2 - x1, y2 - y1);
        if dist.is_finite() && dist > 0.0 {
            if let Some(val) = PmiValue::new(dist, PmiQuantity::Length) {
                semantic.nominal = Some(Dimension::Literal(val));
            }
        }
    }

    let (Some(sem_id), Some(pres_id)) = (pmi_id("dim_sem", dim_idx), pmi_id("dim", dim_idx)) else {
        return Ok(false);
    };
    let mut sem_ann = annotation_shell(sem_id.clone(), None, PmiDefinition::Dimension(semantic));
    sem_ann.native_ref = cadmpeg_ir::native::native_record_id(format!("vwx:rec#{dim_idx}"));

    let mut anchors = Vec::with_capacity(2);
    if let Some(a1) = FiniteVector::new([x1, y1]) {
        anchors.push(a1);
    }
    if let Some(a2) = FiniteVector::new([x2, y2]) {
        anchors.push(a2);
    }
    let display = DimensionDisplay {
        number_format: None,
        negated: None,
        line_directions: None,
        anchors,
        line_at: None,
    };

    let (text, at, rotation, anchor, style_parts) = match decoded_child {
        Some(d) => (
            Some(d.text),
            FiniteVector::new([d.x_mm, d.y_mm]),
            (d.rotation_rad.abs() > MIN_ROTATION_RAD)
                .then(|| Angle::new(d.rotation_rad))
                .flatten(),
            d.anchor,
            Some((d.font_family, d.size_pt)),
        ),
        None => (None, None, None, None, None),
    };
    let (placement, scale_factor) =
        placement_for_record(tree, tables, drawings, dim_idx, at, rotation);
    let mut pres = Presentation::new(text, Some(placement), vec![sem_id]);
    pres.form = Some(PresentationForm::Dimension(display));
    pres.anchor = anchor;
    if let Some((family, size_pt)) = style_parts {
        pres.text_style = build_text_style(family, size_pt, scale_factor);
    }
    let mut pres_ann = annotation_shell(pres_id, None, PmiDefinition::Presentation(pres));
    pres_ann.native_ref = cadmpeg_ir::native::native_record_id(format!("vwx:rec#{dim_idx}"));

    ctx.charge_entities(2, "vwx.dimension")?;
    ir.model.pmi.push(sem_ann);
    ir.model.pmi.push(pres_ann);
    Ok(true)
}
