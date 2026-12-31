// SPDX-License-Identifier: Apache-2.0
//! W3C SVG `<text>` and nested `<tspan>` run extraction for CADIR `SketchText`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::math::portable::Portable;
use roxmltree::{Document, Node, NodeId};

use crate::css::{ResolvedAppearance, ResolvedStyle, StyleDiagnostics, Stylesheet, TextAnchor};
use crate::textpath::{resolve_text_path, LoweredTextPath, TextPathDiagnostics};
use crate::transform::{Affine2, MIN_CURVE_EXTENT};
use crate::units::{
    is_svg_whitespace, parse_length, split_number_prefix, LengthUnit, ViewportSize,
};

/// Maximum nested `<tspan>` recursion depth inside one `<text>` element.
// resource-cap: MAX_TEXT_DEPTH = 1
const MAX_TEXT_DEPTH: usize = 16;

/// Maximum UTF-8 bytes accumulated for one `<text>` element.
// resource-cap: MAX_TEXT_BYTES = 1
const MAX_TEXT_BYTES: usize = 16_384;

/// Default CSS reference font size in user units (16 CSS px) used only when a
/// nested `<tspan>` specifies a relative `em`/`rem`/`%` size without an
/// explicit ancestor font size.
const DEFAULT_FONT_SIZE_USER: f64 = 16.0;

/// Minimum non-zero text rotation magnitude in radians.
const MIN_ANGLE_RAD: f64 = 1e-12;

/// One lowered `<text>` or `<textPath>` run in CAD XY millimeters.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LoweredText {
    pub(crate) content: String,
    pub(crate) anchor: [f64; 2],
    pub(crate) font: Option<String>,
    pub(crate) height_mm: Option<f64>,
    pub(crate) angle_rad: Option<f64>,
    pub(crate) horizontal: TextAnchor,
    pub(crate) appearance: ResolvedAppearance,
    pub(crate) text_path: Option<LoweredTextPath>,
}

/// Outcome of inspecting a `<text>` element.
#[derive(Debug, Default)]
pub(crate) struct TextExtraction {
    pub(crate) text: Option<LoweredText>,
    pub(crate) text_paths: Vec<LoweredText>,
    pub(crate) unresolved_text_paths: usize,
    pub(crate) path_malformed: usize,
    pub(crate) transform_malformed: usize,
    pub(crate) unit_unresolved: usize,
    pub(crate) attribute_malformed: usize,
    pub(crate) work_capped: bool,
}

/// Context needed to resolve `<textPath>` references while extracting `<text>`.
pub(crate) struct TextResolveContext<'a, 'doc> {
    pub(crate) doc: &'a Document<'doc>,
    pub(crate) id_map: &'a BTreeMap<&'a str, NodeId>,
    pub(crate) stylesheet: &'a Stylesheet,
    pub(crate) diagnostics: &'a mut StyleDiagnostics,
    pub(crate) work: &'a WorkBudget,
}

/// Extracts a `<text>` element and any nested `<tspan>` / `<textPath>` runs.
pub(crate) fn extract_text(
    node: Node<'_, '_>,
    matrix: Affine2,
    viewport: ViewportSize,
    style: &ResolvedStyle,
    ctx: &mut TextResolveContext<'_, '_>,
) -> TextExtraction {
    let mut out = TextExtraction::default();

    let mut x = first_length_or(node, "x", viewport.width, 0.0, &mut out);
    let mut y = first_length_or(node, "y", viewport.height, 0.0, &mut out);
    let mut dx = first_length_or(node, "dx", viewport.width, 0.0, &mut out);
    let mut dy = first_length_or(node, "dy", viewport.height, 0.0, &mut out);
    let mut rotate_deg = first_number_or(node, "rotate", 0.0, &mut out);

    let mut font_family = style.font_family.clone();
    let mut font_size_user = resolve_font_size(style.font_size.as_deref(), None, &mut out);
    let mut text_anchor = style.text_anchor;
    let mut content = String::new();
    let mut positioned = node.attribute("x").is_some()
        || node.attribute("y").is_some()
        || node.attribute("dx").is_some()
        || node.attribute("dy").is_some();

    let initial_font_size = font_size_user;
    let mut acc = TextAccum {
        content: &mut content,
        x: &mut x,
        y: &mut y,
        dx: &mut dx,
        dy: &mut dy,
        rotate_deg: &mut rotate_deg,
        positioned: &mut positioned,
        font_family: &mut font_family,
        font_size_user: &mut font_size_user,
        text_anchor: &mut text_anchor,
        matrix,
        viewport,
        ctx,
        out: &mut out,
    };

    collect_runs(node, style, initial_font_size, 0, &mut acc);

    let normalized = collapse_svg_whitespace(&content);
    if normalized.is_empty() {
        return out;
    }

    let Some(anchor) = matrix.apply_point([x + dx, y + dy]) else {
        out.attribute_malformed = out
            .attribute_malformed
            .checked_add(1)
            .unwrap_or(out.attribute_malformed);
        return out;
    };

    let height_mm = font_size_to_mm(font_size_user, matrix);

    let (sin_r, cos_r) = rotate_deg.to_radians().portable_sin_cos();
    let angle_rad = matrix.apply_vec([cos_r, sin_r]).and_then(|dir| {
        let len = dir[0].portable_hypot(dir[1]);
        if len <= MIN_CURVE_EXTENT || !len.is_finite() {
            return None;
        }
        let a = dir[1].portable_atan2(dir[0]);
        (a.is_finite() && a.abs() > MIN_ANGLE_RAD).then_some(a)
    });

    out.text = Some(LoweredText {
        content: normalized,
        anchor,
        font: font_family,
        height_mm,
        angle_rad,
        horizontal: text_anchor,
        appearance: style.to_appearance(),
        text_path: None,
    });
    out
}

fn font_size_to_mm(font_size_user: Option<f64>, matrix: Affine2) -> Option<f64> {
    font_size_user.and_then(|fs_user| {
        let vec = matrix.apply_vec([0.0, fs_user])?;
        let mm = vec[0].portable_hypot(vec[1]);
        (mm.is_finite() && mm > MIN_CURVE_EXTENT).then_some(mm)
    })
}

struct TextAccum<'a, 'doc, 'c> {
    content: &'a mut String,
    x: &'a mut f64,
    y: &'a mut f64,
    dx: &'a mut f64,
    dy: &'a mut f64,
    rotate_deg: &'a mut f64,
    positioned: &'a mut bool,
    font_family: &'a mut Option<String>,
    font_size_user: &'a mut Option<f64>,
    text_anchor: &'a mut TextAnchor,
    matrix: Affine2,
    viewport: ViewportSize,
    ctx: &'a mut TextResolveContext<'c, 'doc>,
    out: &'a mut TextExtraction,
}

fn collect_runs(
    parent: Node<'_, '_>,
    parent_style: &ResolvedStyle,
    parent_font_size: Option<f64>,
    depth: usize,
    acc: &mut TextAccum<'_, '_, '_>,
) {
    if depth >= MAX_TEXT_DEPTH {
        return;
    }
    for child in parent.children() {
        if child.is_text() {
            if let Some(txt) = child.text() {
                push_capped(acc.content, txt);
            }
            continue;
        }
        if !child.is_element() {
            continue;
        }
        match child.tag_name().name() {
            "tspan" => {
                let span_style =
                    acc.ctx
                        .stylesheet
                        .resolve(child, parent_style, acc.ctx.diagnostics);
                let has_text_yet = !acc.content.trim().is_empty();
                if !has_text_yet {
                    if let Some(v) = first_length_opt(child, "x", acc.viewport.width, acc.out) {
                        *acc.x = v;
                        *acc.positioned = true;
                    }
                    if let Some(v) = first_length_opt(child, "y", acc.viewport.height, acc.out) {
                        *acc.y = v;
                        *acc.positioned = true;
                    }
                    if let Some(v) = first_length_opt(child, "dx", acc.viewport.width, acc.out) {
                        *acc.dx += v;
                        *acc.positioned = true;
                    }
                    if let Some(v) = first_length_opt(child, "dy", acc.viewport.height, acc.out) {
                        *acc.dy += v;
                        *acc.positioned = true;
                    }
                    if let Some(r) = first_number_opt(child, "rotate", acc.out) {
                        *acc.rotate_deg = r;
                    }
                    if acc.font_family.is_none() {
                        acc.font_family.clone_from(&span_style.font_family);
                    }
                    let span_fs = resolve_font_size(
                        span_style.font_size.as_deref(),
                        parent_font_size.or(Some(DEFAULT_FONT_SIZE_USER)),
                        acc.out,
                    );
                    if acc.font_size_user.is_none() {
                        *acc.font_size_user = span_fs;
                    }
                    if !*acc.positioned || has_explicit_anchor(child) {
                        *acc.text_anchor = span_style.text_anchor;
                    }
                }
                let child_fs =
                    resolve_font_size(span_style.font_size.as_deref(), parent_font_size, acc.out)
                        .or(parent_font_size);
                let next_depth = depth.checked_add(1).unwrap_or(MAX_TEXT_DEPTH);
                collect_runs(child, &span_style, child_fs, next_depth, acc);
            }
            "textPath" => {
                let tp_style = acc
                    .ctx
                    .stylesheet
                    .resolve(child, parent_style, acc.ctx.diagnostics);
                let mut tp_diags = TextPathDiagnostics::default();
                let resolved = resolve_text_path(
                    child,
                    acc.ctx.doc,
                    acc.ctx.id_map,
                    acc.matrix,
                    acc.ctx.work,
                    &mut tp_diags,
                );
                fold_tp_diags(tp_diags, acc.out);

                let Some(lowered_tp) = resolved else {
                    acc.out.unresolved_text_paths = acc
                        .out
                        .unresolved_text_paths
                        .checked_add(1)
                        .unwrap_or(acc.out.unresolved_text_paths);
                    continue;
                };

                let mut tp_content = String::new();
                let mut tp_font = tp_style.font_family.clone();
                let mut tp_fs = resolve_font_size(
                    tp_style.font_size.as_deref(),
                    parent_font_size.or(Some(DEFAULT_FONT_SIZE_USER)),
                    acc.out,
                );
                let initial_tp_fs = tp_fs;
                let mut tp_anchor = tp_style.text_anchor;
                let next_depth = depth.checked_add(1).unwrap_or(MAX_TEXT_DEPTH);
                let mut tp_acc = TextPathSpanAccum {
                    content: &mut tp_content,
                    font_family: &mut tp_font,
                    font_size_user: &mut tp_fs,
                    text_anchor: &mut tp_anchor,
                    ctx: acc.ctx,
                    out: acc.out,
                };
                collect_text_path_spans(child, &tp_style, initial_tp_fs, next_depth, &mut tp_acc);

                let normalized = collapse_svg_whitespace(&tp_content);
                if normalized.is_empty() {
                    continue;
                }
                acc.out.text_paths.push(LoweredText {
                    content: normalized,
                    anchor: lowered_tp.anchor,
                    font: tp_font,
                    height_mm: font_size_to_mm(tp_fs, acc.matrix),
                    angle_rad: None,
                    horizontal: tp_anchor,
                    appearance: tp_style.to_appearance(),
                    text_path: Some(lowered_tp),
                });
            }
            "title" | "desc" => {}
            _ => {}
        }
    }
}

struct TextPathSpanAccum<'a, 'doc, 'c> {
    content: &'a mut String,
    font_family: &'a mut Option<String>,
    font_size_user: &'a mut Option<f64>,
    text_anchor: &'a mut TextAnchor,
    ctx: &'a mut TextResolveContext<'c, 'doc>,
    out: &'a mut TextExtraction,
}

fn collect_text_path_spans(
    parent: Node<'_, '_>,
    parent_style: &ResolvedStyle,
    parent_font_size: Option<f64>,
    depth: usize,
    acc: &mut TextPathSpanAccum<'_, '_, '_>,
) {
    if depth >= MAX_TEXT_DEPTH {
        return;
    }
    for child in parent.children() {
        if child.is_text() {
            if let Some(txt) = child.text() {
                push_capped(acc.content, txt);
            }
            continue;
        }
        if !child.is_element() {
            continue;
        }
        if child.tag_name().name() == "tspan" {
            let span_style = acc
                .ctx
                .stylesheet
                .resolve(child, parent_style, acc.ctx.diagnostics);
            let has_text_yet = !acc.content.trim().is_empty();
            if !has_text_yet {
                if acc.font_family.is_none() {
                    acc.font_family.clone_from(&span_style.font_family);
                }
                let span_fs = resolve_font_size(
                    span_style.font_size.as_deref(),
                    parent_font_size.or(Some(DEFAULT_FONT_SIZE_USER)),
                    acc.out,
                );
                if acc.font_size_user.is_none() {
                    *acc.font_size_user = span_fs;
                }
                if has_explicit_anchor(child) {
                    *acc.text_anchor = span_style.text_anchor;
                }
            }
            let child_fs =
                resolve_font_size(span_style.font_size.as_deref(), parent_font_size, acc.out)
                    .or(parent_font_size);
            let next_depth = depth.checked_add(1).unwrap_or(MAX_TEXT_DEPTH);
            collect_text_path_spans(child, &span_style, child_fs, next_depth, acc);
        }
    }
}

fn fold_tp_diags(diags: TextPathDiagnostics, out: &mut TextExtraction) {
    out.path_malformed = out
        .path_malformed
        .checked_add(diags.path_malformed)
        .unwrap_or(out.path_malformed);
    out.transform_malformed = out
        .transform_malformed
        .checked_add(diags.transform_malformed)
        .unwrap_or(out.transform_malformed);
    out.attribute_malformed = out
        .attribute_malformed
        .checked_add(diags.attribute_malformed)
        .unwrap_or(out.attribute_malformed);
    out.unit_unresolved = out
        .unit_unresolved
        .checked_add(diags.unit_unresolved)
        .unwrap_or(out.unit_unresolved);
    if diags.work_capped {
        out.work_capped = true;
    }
}

fn has_explicit_anchor(node: Node<'_, '_>) -> bool {
    node.attribute("text-anchor").is_some()
        || node
            .attribute("style")
            .is_some_and(|s| s.to_ascii_lowercase().contains("text-anchor"))
}

fn push_capped(buf: &mut String, text: &str) {
    if buf.len() >= MAX_TEXT_BYTES {
        return;
    }
    if buf
        .len()
        .checked_add(text.len())
        .is_some_and(|n| n <= MAX_TEXT_BYTES)
    {
        buf.push_str(text);
        return;
    }
    if let Some(remaining) = MAX_TEXT_BYTES.checked_sub(buf.len()) {
        let mut end = remaining;
        while end > 0 && !text.is_char_boundary(end) {
            let Some(prev) = end.checked_sub(1) else {
                break;
            };
            end = prev;
        }
        if let Some(prefix) = text.get(..end) {
            buf.push_str(prefix);
        }
    }
}

fn collapse_svg_whitespace(raw: &str) -> String {
    let mut out = String::new();
    let mut pending_space = false;
    for ch in raw.chars() {
        if is_svg_whitespace(ch) {
            if !out.is_empty() {
                pending_space = true;
            }
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
        }
    }
    out
}

fn first_length_opt(
    node: Node<'_, '_>,
    name: &str,
    percent_basis: Option<f64>,
    out: &mut TextExtraction,
) -> Option<f64> {
    let raw = node.attribute(name)?;
    let first = raw
        .split(|ch| is_svg_whitespace(ch) || ch == ',')
        .find(|s| !s.is_empty())?;
    let Some(parsed) = parse_length(first) else {
        out.attribute_malformed = out
            .attribute_malformed
            .checked_add(1)
            .unwrap_or(out.attribute_malformed);
        return None;
    };
    match parsed.to_user_units(percent_basis) {
        Ok(v) => Some(v),
        Err(crate::units::LengthResolveError::UnresolvedUnit) => {
            out.unit_unresolved = out
                .unit_unresolved
                .checked_add(1)
                .unwrap_or(out.unit_unresolved);
            None
        }
        Err(crate::units::LengthResolveError::NonFinite) => {
            out.attribute_malformed = out
                .attribute_malformed
                .checked_add(1)
                .unwrap_or(out.attribute_malformed);
            None
        }
    }
}

fn first_length_or(
    node: Node<'_, '_>,
    name: &str,
    percent_basis: Option<f64>,
    default: f64,
    out: &mut TextExtraction,
) -> f64 {
    first_length_opt(node, name, percent_basis, out).unwrap_or(default)
}

fn first_number_opt(node: Node<'_, '_>, name: &str, out: &mut TextExtraction) -> Option<f64> {
    let raw = node.attribute(name)?;
    let first = raw
        .split(|ch| is_svg_whitespace(ch) || ch == ',')
        .find(|s| !s.is_empty())?;
    let Some((num_str, rest)) = split_number_prefix(first) else {
        out.attribute_malformed = out
            .attribute_malformed
            .checked_add(1)
            .unwrap_or(out.attribute_malformed);
        return None;
    };
    if !rest.is_empty() {
        out.attribute_malformed = out
            .attribute_malformed
            .checked_add(1)
            .unwrap_or(out.attribute_malformed);
        return None;
    }
    let val: f64 = match num_str.parse() {
        Ok(v) if f64::is_finite(v) => v,
        _ => {
            out.attribute_malformed = out
                .attribute_malformed
                .checked_add(1)
                .unwrap_or(out.attribute_malformed);
            return None;
        }
    };
    Some(val)
}

fn first_number_or(node: Node<'_, '_>, name: &str, default: f64, out: &mut TextExtraction) -> f64 {
    first_number_opt(node, name, out).unwrap_or(default)
}

fn resolve_font_size(
    raw: Option<&str>,
    parent_size_user: Option<f64>,
    out: &mut TextExtraction,
) -> Option<f64> {
    let raw = raw?.trim();
    if raw.is_empty() {
        return None;
    }
    // Support relative `em` / `rem` / `%` when an explicit parent font size is available.
    if let Some(num) = raw
        .strip_suffix("em")
        .or_else(|| raw.strip_suffix("EM"))
        .or_else(|| raw.strip_suffix("rem"))
        .or_else(|| raw.strip_suffix("REM"))
    {
        let factor: f64 = num.trim().parse().ok()?;
        let base = parent_size_user?;
        let val = factor * base;
        return (val.is_finite() && val > 0.0).then_some(val);
    }
    let Some(len) = parse_length(raw) else {
        out.attribute_malformed = out
            .attribute_malformed
            .checked_add(1)
            .unwrap_or(out.attribute_malformed);
        return None;
    };
    if len.unit == LengthUnit::Percent {
        let base = parent_size_user?;
        let val = len.value * base / 100.0;
        return (val.is_finite() && val > 0.0).then_some(val);
    }
    match len.to_user_units(None) {
        Ok(val) if val > 0.0 => Some(val),
        Ok(_) => None,
        Err(crate::units::LengthResolveError::UnresolvedUnit) => {
            out.unit_unresolved = out
                .unit_unresolved
                .checked_add(1)
                .unwrap_or(out.unit_unresolved);
            None
        }
        Err(crate::units::LengthResolveError::NonFinite) => {
            out.attribute_malformed = out
                .attribute_malformed
                .checked_add(1)
                .unwrap_or(out.attribute_malformed);
            None
        }
    }
}
