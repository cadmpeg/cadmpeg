// SPDX-License-Identifier: Apache-2.0
//! Projection of Vectorworks font tables (`type 74`), text (`type 10`),
//! dimensions (`type 63`), and `Callout` plug-in objects (`type 86` + `47`/`48`)
//! into CADIR PMI annotations.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, utf16le, DecodeContext, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::PmiId;
use cadmpeg_ir::pmi::{
    DimensionDisplay, HorizontalAnchor, PmiAnnotation, PmiDefinition, PmiDimension,
    PmiDimensionKind, PmiQuantity, PmiValue, Presentation, PresentationForm, TextAnchor, TextStyle,
    VerticalAnchor,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteVector;
use cadmpeg_ir::scalar::{Angle, PositiveLength};

use crate::loss::VwxLossCode;
use crate::records::{kind, Record, RecordTree};
use crate::structure::{self, FieldValue};
use crate::tables::DocumentTables;

use super::drawings::{placement_for_record, DrawingsIndex};
use super::offsets::{
    decode_utf16le_cstr_printable, dimension_layout, text_layout, DimensionLayout, TextLayout,
};

const FONT_TABLE_KIND: u8 = 74;
const FONT_ENTRY_STRIDE: usize = 518;
const FONT_NAME_OFF: usize = 4;
const FONT_NAME_LEN: usize = 512;
const MM_PER_POINT: f64 = cadmpeg_ir::design::units::UnitSymbol::In.canonical().0 / 72.0;

const MIN_ROTATION_RAD: f64 = 1.0e-12;
const MIN_AXIS_NORM: f64 = 1.0e-6;
const MIN_LEADER_COORD: f64 = 1.0e-9;

/// Parsed `type 74` font table indexed 0-based (matching text run font indices).
#[derive(Debug, Default)]
pub(crate) struct FontTable {
    names: Vec<String>,
}

impl FontTable {
    pub(crate) fn from_tree(tree: &RecordTree<'_>) -> (Self, bool) {
        let mut saw_damaged = false;
        for rec in tree.iter() {
            if rec.rec_type() != FONT_TABLE_KIND {
                continue;
            }
            if let Some(table) = Self::parse(rec.payload()) {
                return (table, saw_damaged);
            }
            saw_damaged = true;
        }
        (Self::default(), saw_damaged)
    }

    pub(crate) fn parse(payload: &[u8]) -> Option<Self> {
        let count = usize::from(View::u16_le_at(payload, 0)?);
        let expected = 2usize.checked_add(count.checked_mul(FONT_ENTRY_STRIDE)?)?;
        if payload.len() != expected {
            return None;
        }
        let mut names = Vec::with_capacity(count);
        for i in 0..count {
            let entry = 2_usize.checked_add(i.checked_mul(FONT_ENTRY_STRIDE)?)?;
            let name_start = entry.checked_add(FONT_NAME_OFF)?;
            let name_end = name_start.checked_add(FONT_NAME_LEN)?;
            let name_bytes = payload.get(name_start..name_end)?;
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
    let Some(cc) = View::u16_le_at(payload, tl.char_count).map(usize::from) else {
        return TextParseResult::Damaged;
    };
    if cc == 0 {
        return TextParseResult::MissingCharacters;
    }
    let (Some(x_off), Some(sin_off), Some(cos_off)) = (
        tl.transform6.checked_add(8),
        tl.transform6.checked_add(16),
        tl.transform6.checked_add(24),
    ) else {
        return TextParseResult::Damaged;
    };
    let (Some(y_mm), Some(x_mm), Some(sin_t), Some(cos_t)) = (
        View::f64_le_at(payload, tl.transform6),
        View::f64_le_at(payload, x_off),
        View::f64_le_at(payload, sin_off),
        View::f64_le_at(payload, cos_off),
    ) else {
        return TextParseResult::Damaged;
    };
    if !x_mm.is_finite() || !y_mm.is_finite() || !sin_t.is_finite() || !cos_t.is_finite() {
        return TextParseResult::Damaged;
    }
    let (Some(&v_raw), Some(&h_raw)) = (payload.get(tl.v_align), payload.get(tl.h_align)) else {
        return TextParseResult::Damaged;
    };
    let (Some(rc_off), Some(sc_off)) = (tl.line_count.checked_add(2), tl.line_count.checked_add(4))
    else {
        return TextParseResult::Damaged;
    };
    let (Some(lc), Some(rc), Some(sc)) = (
        View::u16_le_at(payload, tl.line_count).map(usize::from),
        View::u16_le_at(payload, rc_off).map(usize::from),
        View::u16_le_at(payload, sc_off).map(usize::from),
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
    let Some(raw_text) = payload.get(char_start..).and_then(utf16le) else {
        return TextParseResult::Damaged;
    };
    let text = raw_text.replace("\r\n", "\n").replace('\r', "\n");

    let Some(run0) = head
        .checked_add(tl.run_size)
        .and_then(|run_end| payload.get(head..run_end))
    else {
        return TextParseResult::Damaged;
    };
    let font_idx = View::u16_le_at(run0, tl.run_font_off).map(usize::from);
    let font_family = font_idx.and_then(|i| fonts.get(i).map(str::to_owned));
    let size_pt = if tl.run_size_is_f64 {
        View::f64_le_at(run0, 0).filter(|v| v.is_finite() && *v > 0.0)
    } else {
        View::u16_le_at(run0, 0).map(f64::from).filter(|v| *v > 0.0)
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
        ..TextStyle::new()
    };
    (!style.is_empty()).then_some(style)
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

enum DimOutcome {
    Emitted { unparsed_angular: bool },
    UnsupportedKind,
    Damaged,
}

pub(super) struct DimensionTexts {
    pub(super) by_dim: BTreeMap<u32, (Option<u32>, usize)>,
    pub(super) consumed: BTreeSet<u32>,
    pub(super) capped: bool,
}

pub(super) fn collect_dimension_texts(
    tree: &RecordTree<'_>,
    dim_indices: &[u32],
    work: &WorkBudget,
) -> DimensionTexts {
    let mut cache: BTreeMap<u32, (Option<u32>, usize)> = BTreeMap::new();
    let mut consumed = BTreeSet::new();
    let mut stack = Vec::new();
    // Process dimensions in reverse pre-order so child dimensions are cached before ancestors.
    for &root_idx in dim_indices.iter().rev() {
        let mut first_text = None;
        let mut text_count = 0_usize;
        stack.clear();
        stack.push(root_idx);
        while let Some(cur) = stack.pop() {
            if !work.charge() {
                return DimensionTexts {
                    by_dim: cache,
                    consumed,
                    capped: true,
                };
            }
            let Some(rec) = tree.get(cur) else {
                continue;
            };
            if cur != root_idx {
                if rec.rec_type() == kind::TEXT {
                    consumed.insert(cur);
                    if first_text.is_none() {
                        first_text = Some(cur);
                    }
                    let Some(next) = text_count.checked_add(1) else {
                        return DimensionTexts {
                            by_dim: cache,
                            consumed,
                            capped: true,
                        };
                    };
                    text_count = next;
                    continue;
                }
                if let Some(&(sub_first, sub_count)) = cache.get(&cur) {
                    if first_text.is_none() {
                        first_text = sub_first;
                    }
                    let Some(next) = text_count.checked_add(sub_count) else {
                        return DimensionTexts {
                            by_dim: cache,
                            consumed,
                            capped: true,
                        };
                    };
                    text_count = next;
                    continue;
                }
            }
            let start = stack.len();
            stack.extend(tree.children(cur));
            stack[start..].reverse();
        }
        cache.insert(root_idx, (first_text, text_count));
    }
    DimensionTexts {
        by_dim: cache,
        consumed,
        capped: false,
    }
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
    damaged_font_table: bool,
    missing_text: u64,
    damaged_text: u64,
    multirun_text: u64,
    approx_anchor: u64,
    dim_partial: u64,
    dim_unsupported_kind: u64,
    dim_extra_texts: u64,
    dim_unparsed_angular: u64,
    callout_partial: u64,
    callout_bad_transform: u64,
    budget_capped: bool,
}

struct AnnEnv<'a, 'b> {
    ctx: &'a DecodeContext<'b>,
    tree: &'a RecordTree<'b>,
    tables: &'a DocumentTables,
    drawings: &'a DrawingsIndex,
    format_version: u32,
    work: &'a WorkBudget,
}

/// Emit text (`type 10`), dimension (`type 63`), and `Callout` plug-in object
/// (`type 86`) PMI annotations.
pub(super) fn emit_annotations(
    env: &super::ProjectEnv<'_, '_>,
    drawings: &DrawingsIndex,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let ann_env = AnnEnv {
        ctx: env.ctx,
        tree: env.tree,
        tables: env.tables,
        drawings,
        format_version: env.format_version,
        work: env.work,
    };
    let (fonts, damaged_font_table) = FontTable::from_tree(env.tree);
    let t_layout = text_layout(env.format_version);
    let mut flags = AnnotationFlags {
        damaged_font_table,
        ..AnnotationFlags::default()
    };
    let consumed_texts = emit_dimensions(&ann_env, t_layout, &fonts, ir, losses, &mut flags)?;
    emit_texts(&ann_env, t_layout, &fonts, &consumed_texts, ir, &mut flags)?;
    emit_callouts(&ann_env, ir, &mut flags)?;
    push_annotation_losses(&flags, losses);
    Ok(())
}

fn inc_flag(counter: &mut u64, label: &'static str) -> Result<(), CodecError> {
    *counter = counter
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed(format!("{label} counter overflow")))?;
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
    let Some(dl) = d_layout else {
        let count = env
            .tree
            .iter()
            .filter(|rec| rec.rec_type() == kind::DIMENSION)
            .count();
        flags.unmapped_layout = flags
            .unmapped_layout
            .checked_add(u64_from_index(count))
            .ok_or_else(|| CodecError::Malformed("unmapped annotation counter overflow".into()))?;
        return Ok(BTreeSet::new());
    };
    let dim_indices: Vec<u32> = env
        .tree
        .iter()
        .filter(|rec| rec.rec_type() == kind::DIMENSION)
        .map(Record::index)
        .collect();
    let dim_texts = collect_dimension_texts(env.tree, &dim_indices, env.work);
    if dim_texts.capped {
        flags.budget_capped = true;
    }
    for dim_idx in dim_indices {
        let (child_text_idx, text_count) =
            dim_texts.by_dim.get(&dim_idx).copied().unwrap_or((None, 0));
        if text_count > 1 {
            flags.dim_extra_texts = flags
                .dim_extra_texts
                .checked_add(u64_from_index(text_count.abs_diff(1)))
                .ok_or_else(|| CodecError::Malformed("extra dimension text overflow".into()))?;
        }
        let dim = DimEmit {
            dim_idx,
            dl,
            child_text_idx,
            t_layout,
            fonts,
        };
        match emit_dimension(env.ctx, env.tree, env.tables, env.drawings, &dim, ir)? {
            DimOutcome::Emitted { unparsed_angular } => {
                inc_flag(&mut flags.dim_partial, "dim_partial")?;
                if unparsed_angular {
                    inc_flag(&mut flags.dim_unparsed_angular, "dim_unparsed_angular")?;
                }
            }
            DimOutcome::UnsupportedKind => {
                inc_flag(&mut flags.dim_unsupported_kind, "dim_unsupported_kind")?;
            }
            DimOutcome::Damaged => {
                losses.push(VwxLossCode::RecordDamaged.note("skipped damaged dimension record"));
            }
        }
    }
    Ok(dim_texts.consumed)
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
            inc_flag(&mut flags.unmapped_layout, "unmapped_layout")?;
            continue;
        };
        match parse_text_record(rec.payload(), tl, fonts) {
            TextParseResult::MissingCharacters => {
                inc_flag(&mut flags.missing_text, "missing_text")?;
            }
            TextParseResult::Damaged => {
                inc_flag(&mut flags.damaged_text, "damaged_text")?;
            }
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
                    inc_flag(&mut flags.multirun_text, "multirun_text")?;
                }
                if decoded.approx_vertical_anchor {
                    inc_flag(&mut flags.approx_anchor, "approx_anchor")?;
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

fn find_field_text(values: &[(String, FieldValue)], name: &str) -> Option<String> {
    values.iter().find_map(|(k, v)| match (k.as_str(), v) {
        (n, FieldValue::Text(s)) if n == name && !s.is_empty() => {
            Some(s.replace("\r\n", "\n").replace('\r', "\n"))
        }
        _ => None,
    })
}

fn find_field_f64(values: &[(String, FieldValue)], name: &str) -> Option<f64> {
    values.iter().find_map(|(k, v)| match (k.as_str(), v) {
        (n, FieldValue::Float(f)) if n == name && f.is_finite() => Some(*f),
        _ => None,
    })
}

fn emit_callouts(
    env: &AnnEnv<'_, '_>,
    ir: &mut CadIr,
    flags: &mut AnnotationFlags,
) -> Result<(), CodecError> {
    let has_pio_record = env.tree.iter().any(|rec| {
        rec.rec_type() == kind::PLUG_IN_OBJECT
            && env.tree.children(rec.index()).any(|idx| {
                env.tree
                    .get(idx)
                    .is_some_and(|c| c.rec_type() == kind::RECORD)
            })
    });
    if !has_pio_record {
        return Ok(());
    }
    // Format definitions are already charged during structure decoding.
    let scan = structure::collect_record_formats(env.ctx, env.tree, env.tables, env.work, false)?;
    let callout_formats: BTreeMap<u32, _> = scan
        .formats
        .into_iter()
        .filter(|(_, fmt)| fmt.name == "Callout")
        .collect();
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
            if child.rec_type() != kind::RECORD {
                continue;
            }
            let Some(fmt_ref) = View::u32_le_at(child.payload(), 0) else {
                continue;
            };
            let Some(fmt) = callout_formats.get(&fmt_ref) else {
                continue;
            };
            let Some(parsed) =
                structure::parse_record_48_with_format(env.ctx, env.tree.layout(), child, fmt)?
            else {
                continue;
            };
            let text = find_field_text(&parsed.values, "Text");
            let path = read_callout_path(&parsed.values);
            if text.is_none() && path.is_empty() {
                continue;
            }
            let Some(id) = pmi_id("callout", rec.index()) else {
                continue;
            };
            let (at, rotation) =
                match structure::parse_pio_transform_for_version(rec, env.format_version) {
                    Some(xform) => {
                        let rows = xform.affine_rows();
                        let at = FiniteVector::new([rows[0][3], rows[1][3]]);
                        let rot_rad = rows[1][0].atan2(rows[0][0]);
                        let rot = (rot_rad.is_finite() && rot_rad.abs() > MIN_ROTATION_RAD)
                            .then(|| Angle::new(rot_rad))
                            .flatten();
                        (at, rot)
                    }
                    None => {
                        inc_flag(&mut flags.callout_bad_transform, "callout_bad_transform")?;
                        (None, None)
                    }
                };
            let (placement, _scale) = placement_for_record(
                env.tree,
                env.tables,
                env.drawings,
                rec.index(),
                at,
                rotation,
            );
            let mut pres = Presentation::new(text, Some(placement), Vec::new());
            pres.form = Some(if path.is_empty() {
                PresentationForm::Note
            } else {
                PresentationForm::Leader { path }
            });
            let mut ann = annotation_shell(id, None, PmiDefinition::Presentation(pres));
            ann.native_ref =
                cadmpeg_ir::native::native_record_id(format!("vwx:rec#{}", rec.index()));
            env.ctx.charge_entities(1, "vwx.callout")?;
            ir.model.pmi.push(ann);
            inc_flag(&mut flags.callout_partial, "callout_partial")?;
            break;
        }
    }
    Ok(())
}

fn read_callout_path(values: &[(String, FieldValue)]) -> Vec<FiniteVector<2>> {
    let mut path = Vec::new();
    for (xk, yk) in [
        ("__LeadingLeaderPointX", "__LeadingLeaderPointY"),
        ("__SecondaryLeaderPointX", "__SecondaryLeaderPointY"),
    ] {
        if let (Some(x), Some(y)) = (find_field_f64(values, xk), find_field_f64(values, yk)) {
            if let Some(pt) = FiniteVector::new([x, y]) {
                path.push(pt);
            }
        }
    }
    // Omit degenerate all-origin placeholder leader pairs.
    if path.iter().all(|pt| {
        let [x, y] = pt.get();
        x.abs() <= MIN_LEADER_COORD && y.abs() <= MIN_LEADER_COORD
    }) {
        path.clear();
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
    if flags.budget_capped {
        losses.push(
            VwxLossCode::BodyScanCapped
                .note("dimension text scan reached its work bound; output may be incomplete"),
        );
    }
    if flags.damaged_font_table {
        losses.push(
            VwxLossCode::RecordDamaged.note("one or more font table records could not be parsed"),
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
    if flags.dim_unsupported_kind > 0 {
        losses.push(VwxLossCode::LayoutUnsupported.note(format!(
            "{} dimension record(s) use an unsupported dimension kind",
            flags.dim_unsupported_kind
        )));
    }
    if flags.dim_extra_texts > 0 {
        losses.push(VwxLossCode::DimensionPartial.note(format!(
            "{} additional child text record(s) under dimensions were omitted",
            flags.dim_extra_texts
        )));
    }
    if flags.dim_unparsed_angular > 0 {
        losses.push(VwxLossCode::DimensionPartial.note(format!(
            "{} angular dimension nominal value(s) could not be parsed from degree text",
            flags.dim_unparsed_angular
        )));
    }
    if flags.callout_bad_transform > 0 {
        losses.push(VwxLossCode::RecordDamaged.note(format!(
            "{} callout placement transform(s) could not be read",
            flags.callout_bad_transform
        )));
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
) -> Result<DimOutcome, CodecError> {
    let dim_idx = dim.dim_idx;
    let dl = dim.dl;
    let Some(rec) = tree.get(dim_idx) else {
        return Ok(DimOutcome::Damaged);
    };
    let pl = rec.payload();
    let Some(kind_code) = View::u16_le_at(pl, dl.kind) else {
        return Ok(DimOutcome::Damaged);
    };
    let (Some(x1_off), Some(y2_off), Some(x2_off)) = (
        dl.points.checked_add(8),
        dl.points.checked_add(16),
        dl.points.checked_add(24),
    ) else {
        return Ok(DimOutcome::Damaged);
    };
    let (Some(y1), Some(x1), Some(y2), Some(x2)) = (
        View::f64_le_at(pl, dl.points),
        View::f64_le_at(pl, x1_off),
        View::f64_le_at(pl, y2_off),
        View::f64_le_at(pl, x2_off),
    ) else {
        return Ok(DimOutcome::Damaged);
    };
    if !x1.is_finite() || !y1.is_finite() || !x2.is_finite() || !y2.is_finite() {
        return Ok(DimOutcome::Damaged);
    }
    let dim_kind = match kind_code {
        0 | 1 => PmiDimensionKind::Linear,
        3 => PmiDimensionKind::Radius,
        4 => PmiDimensionKind::Diameter,
        5 => PmiDimensionKind::Angular,
        _ => return Ok(DimOutcome::UnsupportedKind),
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
    let mut unparsed_angular = false;
    if is_angular {
        if let Some(rad) = decoded_child
            .as_ref()
            .and_then(|d| parse_angle_degrees_from_text(&d.text))
        {
            if let Some(val) = PmiValue::new(rad, PmiQuantity::Angle) {
                semantic.nominal = Some(Dimension::Literal(val));
            }
        } else {
            unparsed_angular = true;
        }
    } else if matches!(kind_code, 0 | 1) {
        let (Some(dir_y_off), Some(dir_x_off)) =
            (dl.points.checked_add(40), dl.points.checked_add(48))
        else {
            return Ok(DimOutcome::Damaged);
        };
        if let (Some(dir_y), Some(dir_x)) = (
            View::f64_le_at(pl, dir_y_off),
            View::f64_le_at(pl, dir_x_off),
        ) {
            if dir_x.is_finite() && dir_y.is_finite() {
                let norm = f64::hypot(dir_x, dir_y);
                if norm > MIN_AXIS_NORM {
                    let span = ((x2 - x1) * dir_x + (y2 - y1) * dir_y).abs() / norm;
                    if span.is_finite() && span > 0.0 {
                        if let Some(val) = PmiValue::new(span, PmiQuantity::Length) {
                            semantic.nominal = Some(Dimension::Literal(val));
                        }
                    }
                }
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
        return Ok(DimOutcome::Damaged);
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
        anchors,
        ..DimensionDisplay::new()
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
    Ok(DimOutcome::Emitted { unparsed_angular })
}
