// SPDX-License-Identifier: Apache-2.0
//! Bounded `DWFx` XPS `FixedDocumentSequence.fdseq`, `FixedDocument.fdoc`, and
//! `FixedPage` (`*.fpage`) parser lowering `<Canvas>`, `<Path>` (full XPS Path
//! Mini-Language), and `<Glyphs>` into CAD XY millimeters (96 DPI, Y-flipped).
//!
//! Unsupported brushes, opacity masks, or unknown visual elements set
//! `has_unsupported` so `dwf/xps.decode-pending` fires honestly.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::PI;

use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::scalar::Fraction;
use roxmltree::Node;

use crate::planar::{
    Affine2, PlanarCurve2, PlanarLayer2, PlanarLoop2, PlanarSheet, PlanarText2, Rgba, StrokeStyle,
    MIN_CURVE_EXTENT, XPS_PX_TO_MM,
};

// resource-cap: MAX_XPS_CANVAS_DEPTH = 4
const MAX_XPS_CANVAS_DEPTH: usize = 64;

// resource-cap: MAX_XPS_ELEMENTS = 4
const MAX_XPS_ELEMENTS: usize = 65_536;

// resource-cap: MAX_XPS_PATH_TOKENS = 4
const MAX_XPS_PATH_TOKENS: usize = 131_072;

// resource-cap: MAX_XPS_DOCS = 4
const MAX_XPS_DOCS: usize = 256;

/// Outcome of parsing one or more XPS `FixedPage` parts.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct XpsDecodeOutput {
    pub(crate) sheets: Vec<PlanarSheet>,
    pub(crate) has_unsupported: bool,
    pub(crate) unsupported_reason: Option<String>,
}

impl XpsDecodeOutput {
    pub(crate) fn note_unsupported(&mut self, reason: impl Into<String>) {
        self.has_unsupported = true;
        if self.unsupported_reason.is_none() {
            self.unsupported_reason = Some(reason.into());
        }
    }
}

/// Parses `<DocumentReference Source="..."/>` targets from a `.fdseq` part.
pub(crate) fn parse_fixed_document_sequence(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Vec<String>, CodecError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| CodecError::malformed("XPS FixedDocumentSequence is not valid UTF-8"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let doc = ctx.parse_xml(text, "XPS FixedDocumentSequence")?;
    let root = doc.root_element();
    if root.tag_name().name() != "FixedDocumentSequence" {
        return Err(CodecError::malformed(
            "XPS `.fdseq` root element is not `<FixedDocumentSequence>`",
        ));
    }
    let mut targets = Vec::new();
    for child in root.children().filter(Node::is_element).take(MAX_XPS_DOCS) {
        if child.tag_name().name() == "DocumentReference" {
            if let Some(src) = non_empty_attr(child, "Source") {
                targets.push(src);
            }
        }
    }
    Ok(targets)
}

/// Parses `<PageContent Source="..."/>` targets from a `.fdoc` part.
pub(crate) fn parse_fixed_document(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    doc_dir: &str,
) -> Result<Vec<String>, CodecError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| CodecError::malformed("XPS FixedDocument is not valid UTF-8"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let doc = ctx.parse_xml(text, "XPS FixedDocument")?;
    let root = doc.root_element();
    if root.tag_name().name() != "FixedDocument" {
        return Err(CodecError::malformed(
            "XPS `.fdoc` root element is not `<FixedDocument>`",
        ));
    }
    let mut targets = Vec::new();
    for child in root.children().filter(Node::is_element).take(MAX_XPS_DOCS) {
        if child.tag_name().name() == "PageContent" {
            if let Some(src) = non_empty_attr(child, "Source") {
                targets.push(resolve_relative_path(doc_dir, &src));
            }
        }
    }
    Ok(targets)
}

/// Parses a single XPS `FixedPage` (`*.fpage`) XML document into a [`PlanarSheet`].
pub(crate) fn parse_fixed_page(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    sheet_name: Option<String>,
    out: &mut XpsDecodeOutput,
) -> Result<(), CodecError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| CodecError::malformed("XPS FixedPage is not valid UTF-8"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let doc = ctx.parse_xml(text, "XPS FixedPage")?;
    let root = doc.root_element();
    if root.tag_name().name() != "FixedPage" {
        out.note_unsupported(format!(
            "XPS page root element is `<{}>`, not `<FixedPage>`",
            root.tag_name().name()
        ));
        return Ok(());
    }

    let height_px = root
        .attribute("Height")
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|h| h.is_finite() && *h >= 0.0)
        .unwrap_or(0.0);

    // Map 96-DPI top-down XPS page coordinates into right-handed Y-up mm.
    let root_transform = Affine2::new(
        XPS_PX_TO_MM,
        0.0,
        0.0,
        -XPS_PX_TO_MM,
        0.0,
        height_px * XPS_PX_TO_MM,
    );

    let mut layer = PlanarLayer2 {
        name: sheet_name.clone(),
        is_explicit: sheet_name.is_some(),
        ..PlanarLayer2::default()
    };
    let mut budget = WorkBudget::new(MAX_XPS_ELEMENTS);

    walk_container(root, root_transform, 0, &mut layer, &mut budget, out);

    if !layer.is_empty() {
        out.sheets.push(PlanarSheet {
            name: sheet_name,
            layers: vec![layer],
        });
    }

    Ok(())
}

fn walk_container(
    node: Node<'_, '_>,
    parent_transform: Affine2,
    depth: usize,
    layer: &mut PlanarLayer2,
    budget: &mut WorkBudget,
    out: &mut XpsDecodeOutput,
) {
    if depth > MAX_XPS_CANVAS_DEPTH {
        out.note_unsupported("XPS `<Canvas>` nesting exceeded MAX_XPS_CANVAS_DEPTH");
        return;
    }

    for child in node.children().filter(Node::is_element) {
        if !budget.charge() {
            out.note_unsupported("XPS element count exceeded MAX_XPS_ELEMENTS");
            return;
        }
        match child.tag_name().name() {
            "Canvas" => {
                if has_unsupported_visual_attrs(child, out) {
                    continue;
                }
                let local = match resolve_element_transform(child, "Canvas.RenderTransform") {
                    Ok(m) => m,
                    Err(reason) => {
                        out.note_unsupported(reason);
                        continue;
                    }
                };
                if has_unsupported_property_element(child, "Canvas", out) {
                    continue;
                }
                let composed = parent_transform.mul(local);
                walk_container(
                    child,
                    composed,
                    depth.checked_add(1).unwrap_or(MAX_XPS_CANVAS_DEPTH),
                    layer,
                    budget,
                    out,
                );
            }
            "Path" => parse_path_element(child, parent_transform, layer, out),
            "Glyphs" => parse_glyphs_element(child, parent_transform, layer, out),
            "FixedPage.Resources" | "Canvas.Resources" => {}
            "Canvas.RenderTransform" | "FixedPage.RenderTransform" => {}
            "ImageBrush"
            | "VisualBrush"
            | "LinearGradientBrush"
            | "RadialGradientBrush"
            | "DrawingBrush"
            | "OpacityMask" => {
                out.note_unsupported(format!(
                    "unsupported XPS brush/mask element `<{}>`",
                    child.tag_name().name()
                ));
            }
            other => {
                out.note_unsupported(format!("unsupported XPS FixedPage element `<{other}>`"));
            }
        }
    }
}

fn has_unsupported_visual_attrs(node: Node<'_, '_>, out: &mut XpsDecodeOutput) -> bool {
    let mut unsupported = false;
    if node.attribute("OpacityMask").is_some() {
        out.note_unsupported("unsupported XPS `OpacityMask` attribute");
        unsupported = true;
    }
    if node.attribute("Clip").is_some() {
        out.note_unsupported("unsupported XPS `Clip` attribute");
        unsupported = true;
    }
    unsupported
}

fn has_unsupported_property_element(
    node: Node<'_, '_>,
    owner: &str,
    out: &mut XpsDecodeOutput,
) -> bool {
    let mut unsupported = false;
    let allowed_rt = format!("{owner}.RenderTransform");
    let allowed_fill = format!("{owner}.Fill");
    let allowed_stroke = format!("{owner}.Stroke");
    let allowed_data = format!("{owner}.Data");
    for child in node.children().filter(Node::is_element) {
        let name = child.tag_name().name();
        if name == allowed_rt {
            continue;
        }
        if name == allowed_fill || name == allowed_stroke {
            if let Some(inner) = child.children().find(Node::is_element) {
                if inner.tag_name().name() != "SolidColorBrush" {
                    out.note_unsupported(format!(
                        "unsupported XPS brush element `<{}>` inside `<{name}>`",
                        inner.tag_name().name()
                    ));
                    unsupported = true;
                }
            }
            continue;
        }
        if name == allowed_data && owner == "Path" {
            continue;
        }
        if name.ends_with(".OpacityMask")
            || name.ends_with(".Fill")
            || name.ends_with(".Stroke")
            || name.ends_with(".Clip")
            || name == "ImageBrush"
            || name == "VisualBrush"
            || name == "LinearGradientBrush"
            || name == "RadialGradientBrush"
            || name == "DrawingBrush"
            || name == "OpacityMask"
        {
            out.note_unsupported(format!("unsupported XPS property element `<{name}>`"));
            unsupported = true;
        }
    }
    unsupported
}

fn resolve_property_brush(
    node: Node<'_, '_>,
    attr_name: &str,
    prop_tag: &str,
    out: &mut XpsDecodeOutput,
) -> Option<Rgba> {
    if let Some(attr) = node.attribute(attr_name) {
        return parse_xps_color(attr.trim());
    }
    for child in node.children().filter(Node::is_element) {
        if child.tag_name().name() == prop_tag {
            let inner = child.children().find(Node::is_element)?;
            if inner.tag_name().name() != "SolidColorBrush" {
                out.note_unsupported(format!(
                    "unsupported XPS brush element `<{}>` inside `<{prop_tag}>`",
                    inner.tag_name().name()
                ));
                return None;
            }
            let Some(color_str) = inner.attribute("Color") else {
                out.note_unsupported("XPS `<SolidColorBrush>` missing `Color` attribute");
                return None;
            };
            let Some(mut rgba) = parse_xps_color(color_str.trim()) else {
                out.note_unsupported(format!(
                    "unrecognized XPS `<SolidColorBrush>` color `{color_str}`"
                ));
                return None;
            };
            if let Some(opacity_str) = inner.attribute("Opacity") {
                match opacity_str
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .and_then(Fraction::new)
                {
                    Some(opacity) => {
                        if let Some(byte) =
                            rounded_u8((f64::from(rgba.a) * opacity.get()).round())
                        {
                            rgba.a = byte;
                        }
                    }
                    None => out.note_unsupported(format!(
                        "XPS `<SolidColorBrush>` opacity `{opacity_str}` is not a number from 0 to 1"
                    )),
                }
            }
            return Some(rgba);
        }
    }
    None
}

fn rounded_u8(value: f64) -> Option<u8> {
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    if value >= 255.0 {
        return Some(255);
    }
    let as_u32 = format!("{value:.0}").parse::<u32>().ok()?;
    u8::try_from(as_u32).ok()
}

fn resolve_path_data(node: Node<'_, '_>, out: &mut XpsDecodeOutput) -> Option<String> {
    if let Some(attr) = node.attribute("Data") {
        return Some(attr.to_owned());
    }
    for child in node.children().filter(Node::is_element) {
        if child.tag_name().name() == "Path.Data" {
            let Some(inner) = child.children().find(Node::is_element) else {
                out.note_unsupported("empty `<Path.Data>` property element");
                return None;
            };
            if inner.tag_name().name() == "PathGeometry" {
                if let Some(figures) = inner.attribute("Figures") {
                    return Some(figures.to_owned());
                }
                out.note_unsupported(
                    "XPS `<PathGeometry>` without `Figures` mini-language attribute",
                );
                return None;
            }
            out.note_unsupported(format!(
                "unsupported `<Path.Data>` geometry element `<{}>`",
                inner.tag_name().name()
            ));
            return None;
        }
    }
    out.note_unsupported("XPS `<Path>` without inline `Data` or `<Path.Data>` geometry");
    None
}

fn resolve_element_transform(node: Node<'_, '_>, prop_tag: &str) -> Result<Affine2, &'static str> {
    if let Some(attr) = node.attribute("RenderTransform") {
        return parse_render_transform(attr).ok_or("malformed XPS `RenderTransform` attribute");
    }
    for child in node.children().filter(Node::is_element) {
        if child.tag_name().name() == prop_tag {
            if let Some(inner) = child.children().find(Node::is_element) {
                if inner.tag_name().name() == "MatrixTransform" {
                    let mat_attr = inner
                        .attribute("Matrix")
                        .ok_or("missing `Matrix` attribute on `<MatrixTransform>`")?;
                    return parse_render_transform(mat_attr)
                        .ok_or("malformed `<MatrixTransform Matrix=\"...\">`");
                }
                return Err("unsupported XPS transform element");
            }
        }
    }
    Ok(Affine2::identity())
}

fn parse_render_transform(raw: &str) -> Option<Affine2> {
    let nums: Vec<f64> = raw
        .split(|ch: char| ch == ',' || ch.is_ascii_whitespace())
        .filter(|tok| !tok.is_empty())
        .map(|tok| tok.parse::<f64>().ok())
        .collect::<Option<Vec<_>>>()?;
    if nums.len() != 6 {
        return None;
    }
    let aff = Affine2::new(nums[0], nums[1], nums[2], nums[3], nums[4], nums[5]);
    aff.is_finite().then_some(aff)
}

fn parse_path_element(
    node: Node<'_, '_>,
    parent_transform: Affine2,
    layer: &mut PlanarLayer2,
    out: &mut XpsDecodeOutput,
) {
    has_unsupported_visual_attrs(node, out);
    has_unsupported_property_element(node, "Path", out);

    let local = match resolve_element_transform(node, "Path.RenderTransform") {
        Ok(m) => m,
        Err(reason) => {
            out.note_unsupported(reason);
            return;
        }
    };
    let transform = parent_transform.mul(local);

    let Some(data) = resolve_path_data(node, out) else {
        return;
    };

    let stroke_color = resolve_property_brush(node, "Stroke", "Path.Stroke", out);
    let fill_color = resolve_property_brush(node, "Fill", "Path.Fill", out);
    let stroke_weight = node
        .attribute("StrokeThickness")
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|w| w.is_finite() && *w >= 0.0)
        .map(|w| w * transform.a.portable_hypot(transform.b));

    let style = StrokeStyle {
        color: stroke_color.or(fill_color),
        line_weight_mm: stroke_weight,
    };

    if let Err(reason) = parse_xps_path_data(&data, transform, style, layer) {
        out.note_unsupported(reason);
    }
}

fn parse_glyphs_element(
    node: Node<'_, '_>,
    parent_transform: Affine2,
    layer: &mut PlanarLayer2,
    out: &mut XpsDecodeOutput,
) {
    if has_unsupported_visual_attrs(node, out) {
        return;
    }
    has_unsupported_property_element(node, "Glyphs", out);

    let local = match resolve_element_transform(node, "Glyphs.RenderTransform") {
        Ok(m) => m,
        Err(reason) => {
            out.note_unsupported(reason);
            return;
        }
    };
    let transform = parent_transform.mul(local);

    let Some(content) = non_empty_attr(node, "UnicodeString") else {
        out.note_unsupported("XPS `<Glyphs>` missing `UnicodeString` attribute");
        return;
    };
    let (Some(ox), Some(oy)) = (
        node.attribute("OriginX")
            .and_then(|s| s.trim().parse::<f64>().ok()),
        node.attribute("OriginY")
            .and_then(|s| s.trim().parse::<f64>().ok()),
    ) else {
        out.note_unsupported("XPS `<Glyphs>` missing numeric `OriginX`/`OriginY`");
        return;
    };
    let Some(anchor) = transform.apply_point([ox, oy]) else {
        out.note_unsupported("non-finite XPS `<Glyphs>` origin");
        return;
    };

    let height_mm = node
        .attribute("FontRenderingEmSize")
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|h| h.is_finite() && *h > 0.0)
        .and_then(|size_px| {
            let v = transform.apply_vec([0.0, size_px])?;
            let len = v[0].portable_hypot(v[1]);
            (len.is_finite() && len > MIN_CURVE_EXTENT).then_some(len)
        });

    let color = resolve_property_brush(node, "Fill", "Glyphs.Fill", out);

    layer.texts.push(PlanarText2 {
        content,
        anchor,
        font: None,
        height_mm,
        angle_rad: None,
        style: StrokeStyle {
            color,
            line_weight_mm: None,
        },
    });
}

fn parse_xps_path_data(
    data: &str,
    transform: Affine2,
    style: StrokeStyle,
    layer: &mut PlanarLayer2,
) -> Result<(), &'static str> {
    let mut cursor = PathCursor::new(data);
    let mut current = [0.0_f64; 2];
    let mut subpath_start = [0.0_f64; 2];
    let mut subpath_curves: Vec<usize> = Vec::new();
    let mut last_cubic_ctrl: Option<[f64; 2]> = None;
    let mut last_quad_ctrl: Option<[f64; 2]> = None;
    let mut cmd: Option<char> = None;

    for _ in 0..MAX_XPS_PATH_TOKENS {
        cursor.skip_ws_and_commas();
        if cursor.is_eof() {
            return Ok(());
        }
        if let Some(ch) = cursor.peek_command() {
            cursor.advance_char();
            cmd = Some(ch);
            // Fill-rule directive `F0` / `F1`.
            if ch == 'F' || ch == 'f' {
                cursor.skip_ws_and_commas();
                let rule = cursor.next_char();
                if rule != Some('0') && rule != Some('1') {
                    return Err("invalid XPS path fill rule directive");
                }
                cmd = None;
                continue;
            }
            if ch == 'Z' || ch == 'z' {
                if (current[0] - subpath_start[0]).portable_hypot(current[1] - subpath_start[1])
                    > MIN_CURVE_EXTENT
                {
                    if let Some(idx) = push_line(layer, transform, current, subpath_start, style) {
                        subpath_curves.push(idx);
                    }
                }
                if !subpath_curves.is_empty() {
                    layer.loops.push(PlanarLoop2 {
                        curve_indices: std::mem::take(&mut subpath_curves),
                    });
                }
                current = subpath_start;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
                cmd = None;
                continue;
            }
        }

        let Some(active) = cmd else {
            return Err("unexpected token in XPS path mini-language");
        };

        match active {
            'M' | 'm' => {
                let Some(dx) = cursor.next_number() else {
                    return Err("malformed coordinate in XPS path `M`");
                };
                let Some(dy) = cursor.next_number() else {
                    return Err("malformed coordinate in XPS path `M`");
                };
                let p = if active == 'm' {
                    [current[0] + dx, current[1] + dy]
                } else {
                    [dx, dy]
                };
                current = p;
                subpath_start = p;
                subpath_curves.clear();
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
                // Subsequent coordinate pairs after M/m are implicit L/l.
                cmd = Some(if active == 'm' { 'l' } else { 'L' });
            }
            'L' | 'l' => {
                let Some(p) = read_rel_or_abs_point(&mut cursor, current, active == 'l') else {
                    return Err("malformed coordinate in XPS path `L`");
                };
                if let Some(idx) = push_line(layer, transform, current, p, style) {
                    subpath_curves.push(idx);
                }
                current = p;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            'H' | 'h' => {
                let Some(x) = cursor.next_number() else {
                    return Err("malformed coordinate in XPS path `H`");
                };
                let p = [if active == 'h' { current[0] + x } else { x }, current[1]];
                if let Some(idx) = push_line(layer, transform, current, p, style) {
                    subpath_curves.push(idx);
                }
                current = p;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            'V' | 'v' => {
                let Some(y) = cursor.next_number() else {
                    return Err("malformed coordinate in XPS path `V`");
                };
                let p = [current[0], if active == 'v' { current[1] + y } else { y }];
                if let Some(idx) = push_line(layer, transform, current, p, style) {
                    subpath_curves.push(idx);
                }
                current = p;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            'C' | 'c' => {
                let rel = active == 'c';
                let (Some(p1), Some(p2), Some(p3)) = (
                    read_rel_or_abs_point(&mut cursor, current, rel),
                    read_rel_or_abs_point(&mut cursor, current, rel),
                    read_rel_or_abs_point(&mut cursor, current, rel),
                ) else {
                    return Err("malformed control point in XPS path `C`");
                };
                if let (Some(t0), Some(t1), Some(t2), Some(t3)) = (
                    transform.apply_point(current),
                    transform.apply_point(p1),
                    transform.apply_point(p2),
                    transform.apply_point(p3),
                ) {
                    let idx = layer.push_curve(
                        PlanarCurve2::CubicBezier {
                            poles: [t0, t1, t2, t3],
                        },
                        style,
                    );
                    subpath_curves.push(idx);
                }
                last_cubic_ctrl = Some(p2);
                last_quad_ctrl = None;
                current = p3;
            }
            'S' | 's' => {
                let rel = active == 's';
                let p1 = match last_cubic_ctrl {
                    Some(prev) => [2.0 * current[0] - prev[0], 2.0 * current[1] - prev[1]],
                    None => current,
                };
                let (Some(p2), Some(p3)) = (
                    read_rel_or_abs_point(&mut cursor, current, rel),
                    read_rel_or_abs_point(&mut cursor, current, rel),
                ) else {
                    return Err("malformed control point in XPS path `S`");
                };
                if let (Some(t0), Some(t1), Some(t2), Some(t3)) = (
                    transform.apply_point(current),
                    transform.apply_point(p1),
                    transform.apply_point(p2),
                    transform.apply_point(p3),
                ) {
                    let idx = layer.push_curve(
                        PlanarCurve2::CubicBezier {
                            poles: [t0, t1, t2, t3],
                        },
                        style,
                    );
                    subpath_curves.push(idx);
                }
                last_cubic_ctrl = Some(p2);
                last_quad_ctrl = None;
                current = p3;
            }
            'Q' | 'q' => {
                let rel = active == 'q';
                let (Some(p1), Some(p2)) = (
                    read_rel_or_abs_point(&mut cursor, current, rel),
                    read_rel_or_abs_point(&mut cursor, current, rel),
                ) else {
                    return Err("malformed control point in XPS path `Q`");
                };
                if let (Some(t0), Some(t1), Some(t2)) = (
                    transform.apply_point(current),
                    transform.apply_point(p1),
                    transform.apply_point(p2),
                ) {
                    let idx = layer.push_curve(
                        PlanarCurve2::QuadraticBezier {
                            poles: [t0, t1, t2],
                        },
                        style,
                    );
                    subpath_curves.push(idx);
                }
                last_quad_ctrl = Some(p1);
                last_cubic_ctrl = None;
                current = p2;
            }
            'T' | 't' => {
                let rel = active == 't';
                let p1 = match last_quad_ctrl {
                    Some(prev) => [2.0 * current[0] - prev[0], 2.0 * current[1] - prev[1]],
                    None => current,
                };
                let Some(p2) = read_rel_or_abs_point(&mut cursor, current, rel) else {
                    return Err("malformed control point in XPS path `T`");
                };
                if let (Some(t0), Some(t1), Some(t2)) = (
                    transform.apply_point(current),
                    transform.apply_point(p1),
                    transform.apply_point(p2),
                ) {
                    let idx = layer.push_curve(
                        PlanarCurve2::QuadraticBezier {
                            poles: [t0, t1, t2],
                        },
                        style,
                    );
                    subpath_curves.push(idx);
                }
                last_quad_ctrl = Some(p1);
                last_cubic_ctrl = None;
                current = p2;
            }
            'A' | 'a' => {
                let rel = active == 'a';
                let (
                    Some(rx),
                    Some(ry),
                    Some(rot_deg),
                    Some(large_flag),
                    Some(sweep_flag),
                    Some(end),
                ) = (
                    cursor.next_number(),
                    cursor.next_number(),
                    cursor.next_number(),
                    cursor.next_flag(),
                    cursor.next_flag(),
                    read_rel_or_abs_point(&mut cursor, current, rel),
                )
                else {
                    return Err("malformed arguments in XPS path `A`");
                };
                if let Some(curve) = endpoint_arc_to_curve(
                    &ArcParams {
                        start: current,
                        end,
                        rx,
                        ry,
                        rot_deg,
                        large_arc: large_flag,
                        sweep: sweep_flag,
                    },
                    transform,
                ) {
                    let idx = layer.push_curve(curve, style);
                    subpath_curves.push(idx);
                } else if let Some(idx) = push_line(layer, transform, current, end, style) {
                    subpath_curves.push(idx);
                }
                current = end;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            _ => return Err("unsupported command in XPS path mini-language"),
        }
    }

    Err("XPS path mini-language exceeded MAX_XPS_PATH_TOKENS")
}

fn push_line(
    layer: &mut PlanarLayer2,
    transform: Affine2,
    p0: [f64; 2],
    p1: [f64; 2],
    style: StrokeStyle,
) -> Option<usize> {
    let start = transform.apply_point(p0)?;
    let end = transform.apply_point(p1)?;
    if (end[0] - start[0]).portable_hypot(end[1] - start[1]) <= MIN_CURVE_EXTENT {
        return None;
    }
    Some(layer.push_curve(PlanarCurve2::Line { start, end }, style))
}

fn read_rel_or_abs_point(
    cursor: &mut PathCursor<'_>,
    current: [f64; 2],
    rel: bool,
) -> Option<[f64; 2]> {
    let x = cursor.next_number()?;
    let y = cursor.next_number()?;
    Some(if rel {
        [current[0] + x, current[1] + y]
    } else {
        [x, y]
    })
}

struct ArcParams {
    start: [f64; 2],
    end: [f64; 2],
    rx: f64,
    ry: f64,
    rot_deg: f64,
    large_arc: bool,
    sweep: bool,
}

/// Converts an SVG/XPS endpoint-parameterized elliptical arc into a transformed
/// [`PlanarCurve2::Ellipse`] (or `None` if degenerate).
fn endpoint_arc_to_curve(params: &ArcParams, transform: Affine2) -> Option<PlanarCurve2> {
    let p0 = params.start;
    let p1 = params.end;
    let mut rx = params.rx.abs();
    let mut ry = params.ry.abs();
    if rx <= MIN_CURVE_EXTENT || ry <= MIN_CURVE_EXTENT {
        return None;
    }
    let dx2 = 0.5 * (p0[0] - p1[0]);
    let dy2 = 0.5 * (p0[1] - p1[1]);
    if dx2.portable_hypot(dy2) <= MIN_CURVE_EXTENT {
        return None;
    }

    let phi = params.rot_deg.to_radians();
    let (sin_p, cos_p) = phi.portable_sin_cos();
    let x1p = cos_p * dx2 + sin_p * dy2;
    let y1p = -sin_p * dx2 + cos_p * dy2;

    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }

    let rx2 = rx * rx;
    let ry2 = ry * ry;
    let x1p2 = x1p * x1p;
    let y1p2 = y1p * y1p;
    let num = (rx2 * ry2 - rx2 * y1p2 - ry2 * x1p2).max(0.0);
    let den = rx2 * y1p2 + ry2 * x1p2;
    if den <= 0.0 {
        return None;
    }
    let sign = if params.large_arc == params.sweep {
        -1.0
    } else {
        1.0
    };
    let coef = sign * (num / den).sqrt();
    let cxp = coef * (rx * y1p / ry);
    let cyp = coef * -(ry * x1p / rx);

    let cx = cos_p * cxp - sin_p * cyp + 0.5 * (p0[0] + p1[0]);
    let cy = sin_p * cxp + cos_p * cyp + 0.5 * (p0[1] + p1[1]);

    let start = f64::portable_atan2((y1p - cyp) / ry, (x1p - cxp) / rx);
    let mut delta = f64::portable_atan2((-y1p - cyp) / ry, (-x1p - cxp) / rx) - start;
    if !params.sweep && delta > 0.0 {
        delta -= 2.0 * PI;
    } else if params.sweep && delta < 0.0 {
        delta += 2.0 * PI;
    }

    transform.apply_ellipse([cx, cy], rx, ry, phi, Some([start, start + delta]))
}

struct PathCursor<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> PathCursor<'a> {
    fn new(src: &'a str) -> Self {
        Self { src, pos: 0 }
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.src.len()
    }

    fn skip_ws_and_commas(&mut self) {
        let bytes = self.src.as_bytes();
        while self.pos < bytes.len()
            && (bytes[self.pos].is_ascii_whitespace() || bytes[self.pos] == b',')
        {
            let Some(next) = self.pos.checked_add(1) else {
                break;
            };
            self.pos = next;
        }
    }

    fn peek_command(&self) -> Option<char> {
        let ch = self.src.get(self.pos..)?.chars().next()?;
        ch.is_ascii_alphabetic().then_some(ch)
    }

    fn advance_char(&mut self) {
        if let Some(ch) = self.src.get(self.pos..).and_then(|s| s.chars().next()) {
            if let Some(next) = self.pos.checked_add(ch.len_utf8()) {
                self.pos = next;
            }
        }
    }

    fn next_char(&mut self) -> Option<char> {
        let ch = self.src.get(self.pos..)?.chars().next()?;
        self.pos = self.pos.checked_add(ch.len_utf8())?;
        Some(ch)
    }

    fn next_flag(&mut self) -> Option<bool> {
        self.skip_ws_and_commas();
        match self.next_char()? {
            '0' => Some(false),
            '1' => Some(true),
            _ => None,
        }
    }

    fn next_number(&mut self) -> Option<f64> {
        self.skip_ws_and_commas();
        let rest = self.src.get(self.pos..)?;
        let bytes = rest.as_bytes();
        if bytes.is_empty() {
            return None;
        }
        let mut i: usize = 0;
        if bytes[i] == b'+' || bytes[i] == b'-' {
            i = i.checked_add(1)?;
        }
        let mut has_digits = false;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            has_digits = true;
            i = i.checked_add(1)?;
        }
        if i < bytes.len() && bytes[i] == b'.' {
            i = i.checked_add(1)?;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                has_digits = true;
                i = i.checked_add(1)?;
            }
        }
        if !has_digits {
            return None;
        }
        if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
            let exp_start = i;
            let mut j = i.checked_add(1)?;
            if j < bytes.len() && (bytes[j] == b'+' || bytes[j] == b'-') {
                j = j.checked_add(1)?;
            }
            let mut has_exp = false;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                has_exp = true;
                j = j.checked_add(1)?;
            }
            i = if has_exp { j } else { exp_start };
        }
        let value = rest.get(..i)?.parse::<f64>().ok()?;
        if !value.is_finite() {
            return None;
        }
        self.pos = self.pos.checked_add(i)?;
        Some(value)
    }
}

fn parse_xps_color(raw: &str) -> Option<Rgba> {
    if let Some(hex) = raw.strip_prefix('#') {
        return match hex.len() {
            3 => {
                let r = parse_hex_nibble(hex.as_bytes()[0])?;
                let g = parse_hex_nibble(hex.as_bytes()[1])?;
                let b = parse_hex_nibble(hex.as_bytes()[2])?;
                Some(Rgba::rgb(
                    r.checked_mul(17)?,
                    g.checked_mul(17)?,
                    b.checked_mul(17)?,
                ))
            }
            4 => {
                let a = parse_hex_nibble(hex.as_bytes()[0])?;
                let r = parse_hex_nibble(hex.as_bytes()[1])?;
                let g = parse_hex_nibble(hex.as_bytes()[2])?;
                let b = parse_hex_nibble(hex.as_bytes()[3])?;
                Some(Rgba::with_alpha(
                    r.checked_mul(17)?,
                    g.checked_mul(17)?,
                    b.checked_mul(17)?,
                    a.checked_mul(17)?,
                ))
            }
            6 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                Some(Rgba::rgb(r, g, b))
            }
            8 => {
                let a = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let r = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let g = u8::from_str_radix(&hex[4..6], 16).ok()?;
                let b = u8::from_str_radix(&hex[6..8], 16).ok()?;
                Some(Rgba::with_alpha(r, g, b, a))
            }
            _ => None,
        };
    }

    match raw.to_ascii_lowercase().as_str() {
        "black" => Some(Rgba::rgb(0, 0, 0)),
        "white" => Some(Rgba::rgb(255, 255, 255)),
        "red" => Some(Rgba::rgb(255, 0, 0)),
        "green" => Some(Rgba::rgb(0, 128, 0)),
        "lime" => Some(Rgba::rgb(0, 255, 0)),
        "blue" => Some(Rgba::rgb(0, 0, 255)),
        "yellow" => Some(Rgba::rgb(255, 255, 0)),
        "cyan" | "aqua" => Some(Rgba::rgb(0, 255, 255)),
        "magenta" | "fuchsia" => Some(Rgba::rgb(255, 0, 255)),
        "gray" | "grey" => Some(Rgba::rgb(128, 128, 128)),
        "silver" => Some(Rgba::rgb(192, 192, 192)),
        "orange" => Some(Rgba::rgb(255, 165, 0)),
        "maroon" => Some(Rgba::rgb(128, 0, 0)),
        "navy" => Some(Rgba::rgb(0, 0, 128)),
        "teal" => Some(Rgba::rgb(0, 128, 128)),
        "purple" => Some(Rgba::rgb(128, 0, 128)),
        "olive" => Some(Rgba::rgb(128, 128, 0)),
        _ => None,
    }
}

fn parse_hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => byte.checked_sub(b'0'),
        b'a'..=b'f' => byte.checked_sub(b'a')?.checked_add(10),
        b'A'..=b'F' => byte.checked_sub(b'A')?.checked_add(10),
        _ => None,
    }
}

fn resolve_relative_path(base_dir: &str, target: &str) -> String {
    let cleaned = target.replace('\\', "/");
    if let Some(abs) = cleaned.strip_prefix('/') {
        return abs.to_owned();
    }
    if base_dir.is_empty() {
        return cleaned;
    }
    let dir = base_dir.trim_end_matches('/');
    format!("{dir}/{cleaned}")
}

fn non_empty_attr(node: Node<'_, '_>, name: &str) -> Option<String> {
    let value = node.attribute(name)?.trim();
    (!value.is_empty()).then(|| value.to_owned())
}
