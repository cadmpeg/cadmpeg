// SPDX-License-Identifier: Apache-2.0
//! Drawing sheet, view, curve, text, layer, and bitmap emission from a
//! [`SegmentTree`].
//!
//! Sheets are segments `sheet<N>` under the root that either carry
//! `fit width`/`fit height` options or own a `view<M>`/`borderview<M>` child
//! with a `2dmodel` segment. Every stream length is metres and leaves this
//! module in millimetres.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod geometry;
mod text;
pub(in crate::hsf) use text::colour_targets;

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::{Asset, AssetId};
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::drawings::{
    Clip, CurveSource, CurveVisibility, Drawing, DrawingCurve, DrawingCurveGeometry,
    DrawingDefinition, DrawingSet, Placed, ScaleFrom, SetSheet, Sheet, SheetSize, Template,
    TemplateGeometry, View, ViewDerivation,
};
use cadmpeg_ir::ids::DrawingId;
use cadmpeg_ir::ids::{AttributeId, LayerId, PmiId};
use cadmpeg_ir::pmi::{
    Placement, PmiAnnotation, PmiDefinition, PmiTarget, Presentation, PresentationForm, TextAnchor,
    TextStyle,
};
use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength, PositiveReal};
use cadmpeg_ir::scalar::{FiniteVector, NonzeroVector};

use super::structure::{first_segment_matrix, Structure};
use super::tree::{
    apply_text_font, decode_colour_map, decode_text, for_each_option, latin1, layer_display_name,
    slot_segment, ClaimedSide, DecodedFont, RecordKind, SegmentId, SegmentTree, Span,
};
use super::walk::{Image, Record};
use crate::loss::EdrawingsLossCode;
pub(super) use geometry::decode_poly_polyline_points_3d;
use geometry::{
    decode_circle_or_arc, decode_clip, decode_ellipse, decode_line, decode_nurbs_curve,
    decode_poly_polyline, decode_poly_record, make_curve, nonzero_angle, Affine2D, DecodedClip,
    CURVE_BYTES, RETAIN_DRAWING,
};
pub(super) use text::{apply_colour, decode_alignment};
use text::{format_named_style, text_rotation};

const MM_PER_M: f64 = super::shape::MILLIMETRES_PER_METRE;
const KEY_FIT_WIDTH: &str = "fit width";
const KEY_FIT_HEIGHT: &str = "fit height";
const KEY_NAME: &str = "name";
const KEY_VIEWLINK: &str = "viewlink";
const PREFIX_SHEET: &str = "sheet";
const PREFIX_VIEW: &str = "view";
const PREFIX_BORDERVIEW: &str = "borderview";
const PREFIX_LAYER: &str = "layer";
const SEG_2DMODEL: &str = "2dmodel";
const SEG_3DMODEL: &str = "3dmodel";
const SEG_HOLE_MARKERS: &str = "hole markers";
const SEG_TEXTURES: &str = "textures";
const SEG_PERVIEW: &str = "perview";
const SEG_NAME: &str = "name";
const ATTR_CURVE_STYLE: &str = "edrawings.curve_style";
const ATTR_LINE_STYLE: &str = "edrawings.line_style";
pub(super) const ATTR_TEXT_COLOUR: &str = "edrawings.text_colour";
const ADMIT_DRAWINGS: &str = "edrawings_drawings";
const ADMIT_BATCH: usize = 256;
const TEXT_OVERHEAD_BYTES: u64 = 128;

fn indexed_name(name: &str, prefix: &str) -> Option<usize> {
    if !super::structure::is_numbered(name, prefix) {
        return None;
    }
    name.strip_prefix(prefix)?.parse::<usize>().ok()
}

fn segment_display_name(
    tree: &SegmentTree<'_>,
    seg_id: SegmentId,
) -> (Option<String>, Option<u32>, bool) {
    let Some(segment) = tree.segment(seg_id) else {
        return (None, None, false);
    };
    let mut from_option = None;
    let mut option_assumed = false;
    for record in &segment.records {
        for_each_option(record.kind, |k, v, assumed| {
            if from_option.is_none() && k == KEY_NAME {
                let trimmed = v.trim();
                if !trimmed.is_empty() {
                    from_option = Some(trimmed.to_owned());
                    option_assumed = assumed && !trimmed.is_ascii();
                }
            }
        });
        if from_option.is_some() {
            return (from_option, None, option_assumed);
        }
    }
    for record in &segment.records {
        if let RecordKind::Slot {
            id, closed_segment, ..
        } = record.kind
        {
            if let Some(closed) = slot_segment(closed_segment) {
                if tree.segment(closed).is_some_and(|s| s.name == SEG_NAME) {
                    if let Some(text) = tree.text(id).map(str::trim).filter(|t| !t.is_empty()) {
                        return (Some(text.to_owned()), Some(id), false);
                    }
                }
            }
        }
    }
    (None, None, false)
}

fn is_drawing_sheet(tree: &SegmentTree<'_>, seg_id: SegmentId) -> bool {
    if let Some(segment) = tree.segment(seg_id) {
        let mut has_fit = false;
        for record in &segment.records {
            for_each_option(record.kind, |k, _, _| {
                if k == KEY_FIT_WIDTH || k == KEY_FIT_HEIGHT {
                    has_fit = true;
                }
            });
            if has_fit {
                return true;
            }
        }
    }
    tree.children(seg_id).iter().copied().any(|child| {
        let Some(seg) = tree.segment(child) else {
            return false;
        };
        (indexed_name(&seg.name, PREFIX_VIEW).is_some()
            || indexed_name(&seg.name, PREFIX_BORDERVIEW).is_some())
            && tree.child_named(child, SEG_2DMODEL).is_some()
    })
}

fn sheet_size(tree: &SegmentTree<'_>, seg_id: SegmentId) -> (Option<SheetSize>, bool) {
    let Some(segment) = tree.segment(seg_id) else {
        return (None, false);
    };
    let mut fit_w = None;
    let mut fit_h = None;
    for record in &segment.records {
        for_each_option(record.kind, |k, v, _| {
            if k == KEY_FIT_WIDTH {
                fit_w = v.parse::<f64>().ok();
            } else if k == KEY_FIT_HEIGHT {
                fit_h = v.parse::<f64>().ok();
            }
        });
    }
    let (Some(fw), Some(fh)) = (fit_w, fit_h) else {
        return (None, false);
    };
    let (Some(width), Some(height)) = (
        PositiveLength::new(fh * MM_PER_M),
        PositiveLength::new(fw * MM_PER_M),
    ) else {
        return (None, false);
    };
    (Some(SheetSize { width, height }), true)
}

#[derive(Debug, Default, Clone)]
struct StyleState {
    transform: Affine2D,
    transform_overflowed: bool,
    line_rgb: Option<[u8; 3]>,
    text_rgb: Option<[u8; 3]>,
    line_weight: Option<f64>,
    line_pattern: Option<String>,
    edge_pattern: Option<String>,
    text_font: DecodedFont,
    text_align: Option<TextAnchor>,
    colour_map: Option<Rc<[[u8; 3]]>>,
    layer: Option<String>,
    in_hole_markers: bool,
}

/// Applies a style record (`~`, `0x0c`, `0x08`/`0x09`, `=`, `-`, `0x0d`, `F`,
/// `*`) to `style`. Returns `true` when `kind` was handled as a style record.
fn apply_style(
    tree: &SegmentTree<'_>,
    kind: RecordKind<'_>,
    version: (u16, u16),
    style: &mut StyleState,
    palette_drops: &mut usize,
) -> Result<bool, CodecError> {
    match kind {
        RecordKind::Colour { mask, rgb } => {
            apply_colour(mask, rgb, &mut style.line_rgb, &mut style.text_rgb);
        }
        RecordKind::ColourMap(span) => {
            if let Some(Record::ColourMap {
                format,
                count,
                colours,
            }) = tree.parse_record(span)
            {
                if let Some(table) = decode_colour_map(format, count, colours) {
                    style.colour_map = Some(Rc::from(table));
                }
            }
        }
        RecordKind::ColourByIndex { mask, index } => {
            let (line, text) = text::colour_targets(mask);
            match style
                .colour_map
                .as_deref()
                .and_then(|table| table.get(usize::from(index)))
            {
                Some(&rgb) => apply_colour(mask, rgb, &mut style.line_rgb, &mut style.text_rgb),
                None if line || text => bump(palette_drops, "drawing palette drop count overflow")?,
                None => {}
            }
        }
        RecordKind::LineWeight { value, .. } if value.is_finite() => {
            style.line_weight = Some(f64::from(value));
        }
        RecordKind::LinePattern(span) => {
            if let Some(Record::LinePattern(pat)) = tree.parse_record(span) {
                style.line_pattern = Some(format_named_style(pat));
            }
        }
        RecordKind::EdgePattern(span) => {
            if let Some(Record::EdgePattern(pat)) = tree.parse_record(span) {
                style.edge_pattern = Some(format_named_style(pat));
            }
        }
        RecordKind::TextFont(span) => {
            if let Some(Record::TextFont(font)) = tree.parse_record(span) {
                apply_text_font(&font, version, MM_PER_M, &mut style.text_font);
            }
        }
        RecordKind::TextAlignment(byte) => {
            style.text_align = decode_alignment(byte);
        }
        _ => return Ok(false),
    }
    Ok(true)
}

impl StyleState {
    fn curve_style_key(&self) -> CurveStyleKey {
        CurveStyleKey {
            rgb: self.line_rgb,
            weight: self.line_weight.map(f64::to_bits),
            pattern: self
                .line_pattern
                .clone()
                .or_else(|| self.edge_pattern.clone()),
            layer: self.layer.clone(),
        }
    }

    fn curve_visibility(&self) -> Option<CurveVisibility> {
        let is_dashed = |p: &Option<String>| {
            p.as_deref().is_some_and(|s| {
                s.eq_ignore_ascii_case("edw-dashed") || s.eq_ignore_ascii_case("dashed")
            })
        };
        (is_dashed(&self.line_pattern) || is_dashed(&self.edge_pattern))
            .then_some(CurveVisibility::Hidden)
    }

    fn curve_source(&self) -> Option<CurveSource> {
        let is_center = |p: &Option<String>| {
            p.as_deref().is_some_and(|s| {
                s.eq_ignore_ascii_case("edw-center") || s.eq_ignore_ascii_case("center")
            })
        };
        (self.in_hole_markers || is_center(&self.line_pattern) || is_center(&self.edge_pattern))
            .then_some(CurveSource::CenterLine)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct CurveStyleKey {
    rgb: Option<[u8; 3]>,
    weight: Option<u64>,
    pattern: Option<String>,
    layer: Option<String>,
}

impl CurveStyleKey {
    fn is_empty(&self) -> bool {
        self.rgb.is_none()
            && self.weight.is_none()
            && self.pattern.is_none()
            && self.layer.is_none()
    }
}

struct CollectedText {
    text: String,
    at_mm: [f64; 2],
    rotation_rad: Option<f64>,
    anchor: Option<TextAnchor>,
    height_mm: Option<f64>,
    font_family: Option<String>,
    rgb: Option<[u8; 3]>,
    layer: Option<String>,
}

#[derive(Default)]
struct LayerMeta {
    visible: Option<bool>,
    items: BTreeSet<InstanceTarget<PresentationItem>>,
}

struct Hyperlink {
    target_sheet: usize,
    target_view: usize,
    label: Option<String>,
}

#[derive(Default)]
struct Collected2d {
    curves: Vec<(DrawingCurve, CurveStyleKey, Option<String>)>,
    texts: Vec<CollectedText>,
    links: Vec<Hyperlink>,
    assets: Vec<AssetId>,
}

#[derive(Default)]
struct Model3dInfo {
    direction: Option<NonzeroVector<3>>,
    x_direction: Option<NonzeroVector<3>>,
    clip: Option<DecodedClip>,
    span: Option<Span>,
}

struct Collector<'a, 't, 'c, 'd> {
    ctx: &'c DecodeContext<'a>,
    tree: &'t SegmentTree<'a>,
    next_drawing: usize,
    next_pmi: usize,
    next_attr: usize,
    next_asset: usize,
    admitted: &'d mut u64,
    emitted_entities: u64,
    pending_entities: usize,
    layers: BTreeMap<String, LayerMeta>,
    line_styles: Vec<(String, String)>,
    sheet_size_swapped: bool,
    style_dropped: bool,
    palette_drops: usize,
    layer_visibility_conflicts: usize,
    clips_approximated: usize,
    missing_bitmaps: usize,
    dropped_items: usize,
    non_uniform_transforms: usize,
    baked_view_transforms: usize,
    extra_view_matrices: usize,
    parallel_view_axes: usize,
    unclassified_viewlinks: usize,
    derivations_assumed: usize,
    assumed_encoding: usize,
    assets: Vec<Asset>,
    attributes: Vec<SourceAttribute>,
    pmi: Vec<PmiAnnotation>,
    drawings: Vec<Drawing>,
}

impl<'a, 't, 'c, 'd> Collector<'a, 't, 'c, 'd> {
    fn new(
        ctx: &'c DecodeContext<'a>,
        tree: &'t SegmentTree<'a>,
        admitted: &'d mut u64,
        base_entities: u64,
    ) -> Self {
        Self {
            ctx,
            tree,
            next_drawing: 0,
            next_pmi: 0,
            next_attr: 0,
            next_asset: 0,
            admitted,
            emitted_entities: base_entities,
            pending_entities: 0,
            layers: BTreeMap::new(),
            line_styles: Vec::new(),
            sheet_size_swapped: false,
            style_dropped: false,
            palette_drops: 0,
            layer_visibility_conflicts: 0,
            clips_approximated: 0,
            missing_bitmaps: 0,
            dropped_items: 0,
            non_uniform_transforms: 0,
            baked_view_transforms: 0,
            extra_view_matrices: 0,
            parallel_view_axes: 0,
            unclassified_viewlinks: 0,
            derivations_assumed: 0,
            assumed_encoding: 0,
            assets: Vec::new(),
            attributes: Vec::new(),
            pmi: Vec::new(),
            drawings: Vec::new(),
        }
    }

    fn note_entities(&mut self, count: usize) -> Result<(), CodecError> {
        let Some(added) = u64::try_from(count).ok() else {
            return Err(CodecError::malformed("drawing entity count overflow"));
        };
        self.emitted_entities = self
            .emitted_entities
            .checked_add(added)
            .ok_or_else(|| CodecError::malformed("drawing entity count overflow"))?;
        self.pending_entities = self
            .pending_entities
            .checked_add(count)
            .ok_or_else(|| CodecError::malformed("drawing entity count overflow"))?;
        if self.pending_entities >= ADMIT_BATCH {
            self.pending_entities = 0;
            self.ctx
                .admit_entities(self.emitted_entities, self.admitted, ADMIT_DRAWINGS)?;
        }
        Ok(())
    }

    fn flush_entities(&mut self) -> Result<(), CodecError> {
        self.pending_entities = 0;
        self.ctx
            .admit_entities(self.emitted_entities, self.admitted, ADMIT_DRAWINGS)
    }

    fn alloc_drawing(&mut self) -> Result<DrawingId, CodecError> {
        let id = DrawingId::compose(
            &cadmpeg_ir::identity_namespace!("edrawings", "drawing", "record"),
            self.next_drawing,
        );
        bump(&mut self.next_drawing, "drawing index overflow")?;
        Ok(id)
    }

    fn alloc_pmi(&mut self) -> Result<PmiId, CodecError> {
        let id = PmiId::compose(
            &cadmpeg_ir::identity_namespace!("edrawings", "drawing", "text"),
            self.next_pmi,
        );
        bump(&mut self.next_pmi, "drawing text index overflow")?;
        Ok(id)
    }

    fn alloc_attr(&mut self) -> Result<AttributeId, CodecError> {
        let id = AttributeId::compose(
            &cadmpeg_ir::identity_namespace!("edrawings", "drawing", "attribute"),
            self.next_attr,
        );
        bump(&mut self.next_attr, "drawing attribute index overflow")?;
        Ok(id)
    }

    fn record_layer_visibility(&mut self, name: &str, seg_id: SegmentId) -> Result<(), CodecError> {
        let Some(segment) = self.tree.segment(seg_id) else {
            return Ok(());
        };
        let mut found = None;
        for record in &segment.records {
            for_each_option(record.kind, |k, v, _| {
                if matches!(k, "curstate" | "visible") {
                    match v {
                        "on" | "1" | "true" => found = Some(true),
                        "off" | "0" | "false" => found = Some(false),
                        _ => {}
                    }
                }
            });
        }
        let Some(vis) = found else {
            return Ok(());
        };
        let entry = self.layers.entry(name.to_owned()).or_default();
        match entry.visible {
            None => entry.visible = Some(vis),
            Some(existing) if existing != vis => {
                bump(
                    &mut self.layer_visibility_conflicts,
                    "layer visibility conflict count overflow",
                )?;
            }
            Some(_) => {}
        }
        Ok(())
    }

    fn collect_line_styles(&mut self, seg_id: SegmentId) {
        let Some(segment) = self.tree.segment(seg_id) else {
            return;
        };
        for record in &segment.records {
            if let RecordKind::LineStyle(span) = record.kind {
                if let Some(Record::LineStyle { name, definition }) = self.tree.parse_record(span) {
                    self.line_styles.push((latin1(name), latin1(definition)));
                }
            }
        }
        for &child in &segment.children {
            self.collect_line_styles(child);
        }
    }

    fn count_perview_bitmaps(&mut self, sheet_seg: SegmentId) -> Result<(), CodecError> {
        let Some(textures) = self.tree.child_named(sheet_seg, SEG_TEXTURES) else {
            return Ok(());
        };
        let Some(perview) = self.tree.child_named(textures, SEG_PERVIEW) else {
            return Ok(());
        };
        for &child in self.tree.children(perview) {
            let Some(seg) = self.tree.segment(child) else {
                continue;
            };
            let has_placeholder = seg
                .records
                .iter()
                .any(|r| matches!(r.kind, RecordKind::Texture(_) | RecordKind::Grid));
            if has_placeholder {
                bump(&mut self.missing_bitmaps, "missing bitmap count overflow")?;
            }
        }
        Ok(())
    }

    fn inspect_3dmodel(&mut self, seg_3d: SegmentId) -> Result<Model3dInfo, CodecError> {
        let Some(seg) = self.tree.segment(seg_3d) else {
            return Ok(Model3dInfo::default());
        };
        let (matrix, extra) = first_segment_matrix(self.tree, seg)?;
        bump_by(
            &mut self.extra_view_matrices,
            extra,
            "extra view matrix count overflow",
        )?;
        let axis = |column: usize| {
            let matrix = matrix?;
            let components = match column {
                0 => [matrix[0], matrix[3], matrix[6]],
                1 => [matrix[1], matrix[4], matrix[7]],
                _ => [matrix[2], matrix[5], matrix[8]],
            };
            NonzeroVector::new(components.map(f64::from))
        };
        let mut clip = None;
        for record in &seg.records {
            if let RecordKind::ClipRegion(span) = record.kind {
                clip = decode_clip(self.ctx, self.tree, span, Affine2D::identity())?;
            }
        }
        Ok(Model3dInfo {
            direction: axis(2),
            x_direction: axis(0),
            clip,
            span: Some(seg.span),
        })
    }

    fn walk_2d(
        &mut self,
        seg_id: SegmentId,
        is_2d_root: bool,
        apply_root_matrix: bool,
        inherited: &StyleState,
        out: &mut Collected2d,
        claimed: &mut ClaimedSide,
    ) -> Result<StyleState, CodecError> {
        let Some(segment) = self.tree.segment(seg_id) else {
            return Ok(inherited.clone());
        };
        let mut style = inherited.clone();
        let prev_links_len = out.links.len();
        let prev_texts_len = out.texts.len();
        if segment.name.starts_with(PREFIX_LAYER) {
            let (layer_name, layer_assumed) = layer_display_name(self.tree, seg_id);
            if layer_assumed {
                bump(
                    &mut self.assumed_encoding,
                    "assumed encoding count overflow",
                )?;
            }
            self.record_layer_visibility(&layer_name, seg_id)?;
            style.layer = Some(layer_name);
        }
        if segment.name == SEG_HOLE_MARKERS {
            style.in_hole_markers = true;
        }
        let mut child_styles: BTreeMap<SegmentId, StyleState> = BTreeMap::new();
        let mut active_reopen: Vec<(u32, SegmentId)> = Vec::new();
        if !is_2d_root || apply_root_matrix {
            let (matrix, extra) = first_segment_matrix(self.tree, segment)?;
            bump_by(
                &mut self.extra_view_matrices,
                extra,
                "extra view matrix count overflow",
            )?;
            if let Some(m) = matrix {
                if let Some(local) = Affine2D::from_hsf(&m) {
                    if !style.transform_overflowed {
                        match local.then(style.transform) {
                            Some(composed) => style.transform = composed,
                            None => style.transform_overflowed = true,
                        }
                    }
                }
            }
        }
        let version = self.tree.grammar.version();

        for record in &segment.records {
            if for_each_option(record.kind, |k, v, _| {
                if k == KEY_VIEWLINK {
                    if let Some((s_part, v_part)) = v.split_once('/') {
                        if let (Some(si), Some(vi)) = (
                            indexed_name(s_part, PREFIX_SHEET),
                            indexed_name(v_part, PREFIX_VIEW),
                        ) {
                            out.links.push(Hyperlink {
                                target_sheet: si,
                                target_view: vi,
                                label: None,
                            });
                        }
                    }
                }
            }) {
                continue;
            }
            if apply_style(
                self.tree,
                record.kind,
                version,
                &mut style,
                &mut self.palette_drops,
            )? {
                continue;
            }
            match record.kind {
                RecordKind::ModellingMatrix(_) => {}
                RecordKind::Slot {
                    id, closed_segment, ..
                } => {
                    if let Some(closed) = slot_segment(closed_segment) {
                        active_reopen.push((id, closed));
                    }
                }
                other => {
                    self.consume_content_record(
                        other,
                        &style,
                        &mut out.curves,
                        &mut out.texts,
                        &mut out.assets,
                    )?;
                }
            }
        }
        for &child in &segment.children {
            let child_style = self.walk_2d(child, false, true, &style, out, claimed)?;
            child_styles.insert(child, child_style);
        }
        for (slot_id, closed) in active_reopen {
            let Some(reopened) = self.tree.reopened.get(&slot_id) else {
                continue;
            };
            if self
                .tree
                .segment(closed)
                .is_some_and(|s| matches!(s.name.as_str(), "name" | "path" | "refname"))
            {
                continue;
            }
            let mut obj_style = child_styles
                .get(&closed)
                .cloned()
                .unwrap_or_else(|| style.clone());
            let mut saw_geo_or_image = false;
            let mut saw_text = false;
            for record in &reopened.records {
                if apply_style(
                    self.tree,
                    record.kind,
                    version,
                    &mut obj_style,
                    &mut self.palette_drops,
                )? {
                    continue;
                }
                match record.kind {
                    RecordKind::Text(_) => saw_text = true,
                    RecordKind::Image(_)
                    | RecordKind::Marker(_)
                    | RecordKind::Line { .. }
                    | RecordKind::Polyline(_)
                    | RecordKind::Polygon(_)
                    | RecordKind::Circle { .. }
                    | RecordKind::CircularArc { .. }
                    | RecordKind::Ellipse { .. }
                    | RecordKind::EllipticalArc(_)
                    | RecordKind::PolyPolyline(_)
                    | RecordKind::Grid
                    | RecordKind::NurbsCurve(_) => saw_geo_or_image = true,
                    _ => {}
                }
                self.consume_content_record(
                    record.kind,
                    &obj_style,
                    &mut out.curves,
                    &mut out.texts,
                    &mut out.assets,
                )?;
            }
            if saw_geo_or_image {
                claimed.objects.insert(slot_id);
            }
            if saw_text {
                claimed.texts.insert(slot_id);
            }
        }
        if segment.name.starts_with("hyperlink")
            && out.links.len() > prev_links_len
            && out.texts.len() > prev_texts_len
        {
            let label = out.texts[prev_texts_len].text.trim().to_owned();
            if !label.is_empty() {
                for link in &mut out.links[prev_links_len..] {
                    if link.label.is_none() {
                        link.label = Some(label.clone());
                    }
                }
            }
        }
        Ok(style)
    }

    fn consume_content_record(
        &mut self,
        kind: RecordKind<'a>,
        style: &StyleState,
        curves: &mut Vec<(DrawingCurve, CurveStyleKey, Option<String>)>,
        texts: &mut Vec<CollectedText>,
        assets: &mut Vec<AssetId>,
    ) -> Result<(), CodecError> {
        let vis = style.curve_visibility();
        let src = style.curve_source();
        let key = style.curve_style_key();
        let layer = style.layer.clone();
        let placed = matches!(
            kind,
            RecordKind::Line { .. }
                | RecordKind::Polyline(_)
                | RecordKind::Polygon(_)
                | RecordKind::PolyPolyline(_)
                | RecordKind::Circle { .. }
                | RecordKind::CircularArc { .. }
                | RecordKind::Ellipse { .. }
                | RecordKind::EllipticalArc(_)
                | RecordKind::NurbsCurve(_)
                | RecordKind::Text(_)
        );
        if placed && style.transform_overflowed {
            bump(
                &mut self.dropped_items,
                "dropped drawing item count overflow",
            )?;
            return Ok(());
        }
        let tf = style.transform;
        match kind {
            RecordKind::Line { points } => match decode_line(points, tf) {
                Some(geom) => {
                    self.ctx.retain_bytes(CURVE_BYTES, RETAIN_DRAWING)?;
                    curves.push((make_curve(geom, vis, src), key, layer));
                    self.note_entities(1)?;
                }
                None => bump(
                    &mut self.dropped_items,
                    "dropped drawing item count overflow",
                )?,
            },
            RecordKind::Polyline(span) | RecordKind::Polygon(span) => {
                match decode_poly_record(self.ctx, self.tree, span, tf)? {
                    Some(geom) => {
                        curves.push((make_curve(geom, vis, src), key, layer));
                        self.note_entities(1)?;
                    }
                    None => bump(
                        &mut self.dropped_items,
                        "dropped drawing item count overflow",
                    )?,
                }
            }
            RecordKind::PolyPolyline(span) => {
                match decode_poly_polyline(self.ctx, self.tree, span, tf)? {
                    Some((geoms, dropped)) => {
                        bump_by(
                            &mut self.dropped_items,
                            dropped,
                            "dropped drawing item count overflow",
                        )?;
                        let count = geoms.len();
                        for geom in geoms {
                            curves.push((make_curve(geom, vis, src), key.clone(), layer.clone()));
                        }
                        self.note_entities(count)?;
                    }
                    None => bump(
                        &mut self.dropped_items,
                        "dropped drawing item count overflow",
                    )?,
                }
            }
            RecordKind::Circle { points, .. } => {
                if !tf.is_uniform_similarity() {
                    bump(
                        &mut self.non_uniform_transforms,
                        "non-uniform transform count overflow",
                    )?;
                    bump(
                        &mut self.dropped_items,
                        "dropped drawing item count overflow",
                    )?;
                    return Ok(());
                }
                match decode_circle_or_arc(points, false, tf) {
                    Some(geom) => {
                        self.ctx.retain_bytes(CURVE_BYTES, RETAIN_DRAWING)?;
                        curves.push((make_curve(geom, vis, src), key, layer));
                        self.note_entities(1)?;
                    }
                    None => bump(
                        &mut self.dropped_items,
                        "dropped drawing item count overflow",
                    )?,
                }
            }
            RecordKind::CircularArc { points, .. } => {
                if !tf.is_uniform_similarity() {
                    bump(
                        &mut self.non_uniform_transforms,
                        "non-uniform transform count overflow",
                    )?;
                    bump(
                        &mut self.dropped_items,
                        "dropped drawing item count overflow",
                    )?;
                    return Ok(());
                }
                match decode_circle_or_arc(points, true, tf) {
                    Some(geom) => {
                        self.ctx.retain_bytes(CURVE_BYTES, RETAIN_DRAWING)?;
                        curves.push((make_curve(geom, vis, src), key, layer));
                        self.note_entities(1)?;
                    }
                    None => bump(
                        &mut self.dropped_items,
                        "dropped drawing item count overflow",
                    )?,
                }
            }
            RecordKind::Ellipse { points } => match decode_ellipse(points, None, tf) {
                Some(geom) => {
                    self.ctx.retain_bytes(CURVE_BYTES, RETAIN_DRAWING)?;
                    curves.push((make_curve(geom, vis, src), key, layer));
                    self.note_entities(1)?;
                }
                None => bump(
                    &mut self.dropped_items,
                    "dropped drawing item count overflow",
                )?,
            },
            RecordKind::EllipticalArc(span) => {
                match self.tree.parse_record(span).and_then(|r| match r {
                    Record::EllipticalArc { points, limits } => {
                        decode_ellipse(points, Some(limits), tf)
                    }
                    _ => None,
                }) {
                    Some(geom) => {
                        self.ctx.retain_bytes(CURVE_BYTES, RETAIN_DRAWING)?;
                        curves.push((make_curve(geom, vis, src), key, layer));
                        self.note_entities(1)?;
                    }
                    None => bump(
                        &mut self.dropped_items,
                        "dropped drawing item count overflow",
                    )?,
                }
            }
            RecordKind::NurbsCurve(span) => {
                match decode_nurbs_curve(self.ctx, self.tree, span, tf)? {
                    Some(geom) => {
                        curves.push((make_curve(geom, vis, src), key, layer));
                        self.note_entities(1)?;
                    }
                    None => bump(
                        &mut self.dropped_items,
                        "dropped drawing item count overflow",
                    )?,
                }
            }
            RecordKind::Marker(_) => {
                bump(
                    &mut self.dropped_items,
                    "dropped drawing item count overflow",
                )?;
            }
            RecordKind::Grid => {
                bump(&mut self.missing_bitmaps, "missing bitmap count overflow")?;
            }
            RecordKind::Text(span) => {
                let Some(Record::Text {
                    encoding,
                    anchor,
                    text,
                    region,
                }) = self.tree.parse_record(span)
                else {
                    bump(
                        &mut self.dropped_items,
                        "dropped drawing item count overflow",
                    )?;
                    return Ok(());
                };
                let Some(decoded) = decode_text(encoding, text) else {
                    bump(
                        &mut self.dropped_items,
                        "dropped drawing item count overflow",
                    )?;
                    return Ok(());
                };
                if decoded.is_empty() {
                    return Ok(());
                }
                let Some(at_mm) = tf.point_mm(f64::from(anchor[0]), f64::from(anchor[1])) else {
                    bump(
                        &mut self.dropped_items,
                        "dropped drawing item count overflow",
                    )?;
                    return Ok(());
                };
                let charge = u64_from_index(decoded.len())
                    .checked_add(TEXT_OVERHEAD_BYTES)
                    .ok_or_else(|| CodecError::malformed("drawing text size overflow"))?;
                self.ctx.retain_bytes(charge, RETAIN_DRAWING)?;
                let rotation_rad = text_rotation(region.as_ref(), style.text_font.rotation_rad, tf);
                texts.push(CollectedText {
                    text: decoded,
                    at_mm,
                    rotation_rad,
                    anchor: style.text_align,
                    height_mm: style.text_font.height_mm,
                    font_family: style.text_font.family.clone(),
                    rgb: style.text_rgb,
                    layer,
                });
                self.note_entities(1)?;
            }
            RecordKind::Image(span) => {
                if let Some(Record::Image(image)) = self.tree.parse_record(span) {
                    match self.decode_image_asset(&image)? {
                        Some(id) => {
                            assets.push(id);
                            self.note_entities(1)?;
                        }
                        None => bump(&mut self.missing_bitmaps, "missing bitmap count overflow")?,
                    }
                } else {
                    bump(&mut self.missing_bitmaps, "missing bitmap count overflow")?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn decode_image_asset(&mut self, image: &Image<'_>) -> Result<Option<AssetId>, CodecError> {
        let id = AssetId::compose(
            &cadmpeg_ir::identity_namespace!("edrawings", "drawing", "asset"),
            self.next_asset,
        );
        let Some((asset, _)) =
            super::images::image_asset(self.ctx, RETAIN_DRAWING, id.clone(), image, None)?
        else {
            return Ok(None);
        };
        bump(&mut self.next_asset, "drawing asset index overflow")?;
        self.assets.push(asset);
        Ok(Some(id))
    }

    fn emit_curve_styles_and_layers(
        &mut self,
        target_id: &DrawingId,
        curve_meta: &[(CurveStyleKey, Option<String>)],
    ) -> Result<(), CodecError> {
        let mut grouped: BTreeMap<CurveStyleKey, Vec<usize>> = BTreeMap::new();
        for (idx, (style_key, layer)) in curve_meta.iter().enumerate() {
            if !style_key.is_empty() {
                self.style_dropped = true;
                grouped.entry(style_key.clone()).or_default().push(idx);
            }
            if let Some(layer_name) = layer {
                if let Some(source_id) = NonBlankString::new(format!("{target_id}#curve{idx}")) {
                    self.layers
                        .entry(layer_name.clone())
                        .or_default()
                        .items
                        .insert(InstanceTarget::new(PresentationItem::Source { source_id }));
                }
            }
        }
        for (style_key, indices) in grouped {
            let index_csv = indices
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let rgb = style_key
                .rgb
                .map(|[r, g, b]| AttributeValue::String(format!("#{r:02x}{g:02x}{b:02x}")));
            let weight = style_key
                .weight
                .map(f64::from_bits)
                .and_then(FiniteReal::new)
                .map(AttributeValue::Float);
            let pattern = style_key.pattern.map(AttributeValue::String);
            let layer = style_key.layer.map(AttributeValue::String);
            let aid = self.alloc_attr()?;
            self.attributes.push(SourceAttribute {
                values: vec![
                    Some(AttributeValue::String(index_csv)),
                    rgb,
                    weight,
                    pattern,
                    layer,
                ],
                ..SourceAttribute::new(
                    aid,
                    InstanceTarget::new(AttributeTarget::Drawing(target_id.clone())),
                    ATTR_CURVE_STYLE.to_owned(),
                )
            });
        }
        Ok(())
    }

    fn emit_texts(
        &mut self,
        on_drawing: &DrawingId,
        texts: Vec<CollectedText>,
        scale: f64,
        rot_rad: Option<f64>,
    ) -> Result<(), CodecError> {
        let (sin_r, cos_r) = rot_rad.unwrap_or(0.0).sin_cos();
        for item in texts {
            let sx = item.at_mm[0] * scale;
            let sy = item.at_mm[1] * scale;
            let rx = sx * cos_r - sy * sin_r;
            let ry = sx * sin_r + sy * cos_r;
            let at = FiniteVector::new([rx, ry]);
            let rotation = item
                .rotation_rad
                .map(|a| a + rot_rad.unwrap_or(0.0))
                .and_then(nonzero_angle);
            let mut pres = Presentation::new(
                Some(item.text),
                Some(Placement::Drawing {
                    on: on_drawing.clone(),
                    at,
                    rotation,
                }),
                Vec::new(),
            );
            pres.form = Some(PresentationForm::Note);
            pres.anchor = item.anchor;
            let height = item.height_mm.and_then(PositiveLength::new);
            if height.is_some() || item.font_family.is_some() {
                pres.text_style = Some(TextStyle {
                    height,
                    font_family: item.font_family,
                    ..TextStyle::new()
                });
            }
            let id = self.alloc_pmi()?;
            if let Some([r, g, b]) = item.rgb {
                let aid = self.alloc_attr()?;
                self.attributes.push(SourceAttribute {
                    values: vec![Some(AttributeValue::String(format!(
                        "#{r:02x}{g:02x}{b:02x}"
                    )))],
                    ..SourceAttribute::new(
                        aid,
                        InstanceTarget::new(AttributeTarget::Pmi(id.clone())),
                        ATTR_TEXT_COLOUR.to_owned(),
                    )
                });
            }
            if let Some(layer_name) = item.layer {
                self.layers
                    .entry(layer_name)
                    .or_default()
                    .items
                    .insert(InstanceTarget::new(PresentationItem::Pmi {
                        annotation: id.clone(),
                    }));
            }
            self.pmi.push(PmiAnnotation::new(
                id,
                Vec::new(),
                PmiDefinition::Presentation(pres),
            ));
        }
        Ok(())
    }
}

struct ShowsIndex<'i> {
    emitted_occs: BTreeSet<&'i str>,
    sole_product: Option<cadmpeg_ir::ids::ProductDefinitionId>,
    nodes: Vec<(usize, usize, usize)>,
}

impl<'i> ShowsIndex<'i> {
    fn new(structure: &Structure, ir: &'i CadIr) -> Self {
        let emitted_occs: BTreeSet<&'i str> =
            ir.model.occurrences.iter().map(|o| o.id.as_str()).collect();
        let sole_product = (emitted_occs.is_empty() && ir.model.product_definitions.len() == 1)
            .then(|| crate::ids::definition(0));
        let mut nodes: Vec<(usize, usize, usize)> = structure
            .nodes
            .iter()
            .enumerate()
            .map(|(idx, node)| (node.span.start, node.span.end, idx))
            .collect();
        nodes.sort_by_key(|&(start, end, idx)| (start, end, idx));
        Self {
            emitted_occs,
            sole_product,
            nodes,
        }
    }

    fn for_span(&self, span_3d: Option<Span>) -> Vec<InstanceTarget<PmiTarget>> {
        let Some(span_3d) = span_3d else {
            return Vec::new();
        };
        let start = self
            .nodes
            .partition_point(|&(node_start, _, _)| node_start < span_3d.start);
        let mut shows = Vec::new();
        let mut added_sole = false;
        for &(node_start, node_end, idx) in &self.nodes[start..] {
            if node_start > span_3d.end {
                break;
            }
            if node_end > span_3d.end {
                continue;
            }
            let occ_id = crate::ids::occurrence(idx);
            if self.emitted_occs.contains(occ_id.as_str()) {
                shows.push(InstanceTarget::new(PmiTarget::Occurrence {
                    occurrence: occ_id,
                }));
            } else if !added_sole {
                if let Some(ref prod_id) = self.sole_product {
                    added_sole = true;
                    shows.push(InstanceTarget::new(PmiTarget::Product {
                        product: prod_id.clone(),
                    }));
                }
            }
        }
        shows
    }
}

enum ViewPlacement {
    Absent,
    Uniform {
        scale: f64,
        rotation: Option<f64>,
        position: [f64; 2],
    },
    Baked {
        linear: Affine2D,
        position: Option<[f64; 2]>,
    },
    Invalid,
}

fn view_2d_placement(
    tree: &SegmentTree<'_>,
    seg_2d: Option<SegmentId>,
) -> Result<(ViewPlacement, usize), CodecError> {
    let Some(segment) = seg_2d.and_then(|id| tree.segment(id)) else {
        return Ok((ViewPlacement::Absent, 0));
    };
    let (matrix, extra) = first_segment_matrix(tree, segment)?;
    let Some(matrix) = matrix else {
        return Ok((ViewPlacement::Absent, extra));
    };
    let placement = match Affine2D::from_hsf(&matrix) {
        Some(a) => match a.decompose_view() {
            Some((scale, rotation, position)) => ViewPlacement::Uniform {
                scale,
                rotation,
                position,
            },
            None => a
                .linear_only()
                .map_or(ViewPlacement::Invalid, |linear| ViewPlacement::Baked {
                    linear,
                    position: a.translation_mm(),
                }),
        },
        None => ViewPlacement::Invalid,
    };
    Ok((placement, extra))
}

fn creates_cycle(from: &DrawingId, to: &DrawingId, edges: &BTreeMap<DrawingId, DrawingId>) -> bool {
    let mut cur = to;
    let mut visited = BTreeSet::new();
    while visited.insert(cur) {
        if cur == from {
            return true;
        }
        let Some(next) = edges.get(cur) else {
            return false;
        };
        cur = next;
    }
    true
}

fn derivation_from_label(target: DrawingId, label: &str) -> Option<ViewDerivation> {
    let upper = label.to_ascii_uppercase();
    if upper.contains("DETAIL") {
        let mark = NonBlankString::new(label.trim());
        Some(ViewDerivation::Detail {
            of: Some(target),
            mark,
            center: None,
            radius: None,
        })
    } else if upper.contains("SECTION") {
        let mark = NonBlankString::new(label.trim());
        Some(ViewDerivation::Section {
            of: Some(target),
            mark,
            origin: None,
            normal: None,
        })
    } else {
        None
    }
}

fn bump_by(count: &mut usize, delta: usize, what: &'static str) -> Result<(), CodecError> {
    *count = count
        .checked_add(delta)
        .ok_or_else(|| CodecError::malformed(what))?;
    Ok(())
}

fn bump(count: &mut usize, what: &'static str) -> Result<(), CodecError> {
    bump_by(count, 1, what)
}

pub(super) fn emit<'a>(
    ctx: &DecodeContext<'a>,
    tree: &SegmentTree<'a>,
    structure: &Structure,
    ir: &mut CadIr,
    claimed: &mut ClaimedSide,
    admitted: &mut u64,
    losses: &mut Vec<LossNote>,
) -> Result<bool, CodecError> {
    let mut sheet_entries: Vec<(usize, SegmentId)> = tree
        .children(tree.root())
        .iter()
        .copied()
        .filter_map(|child| {
            let name = &tree.segment(child)?.name;
            let idx = indexed_name(name, PREFIX_SHEET)?;
            is_drawing_sheet(tree, child).then_some((idx, child))
        })
        .collect();
    if sheet_entries.is_empty() {
        return Ok(false);
    }
    sheet_entries.sort_by_key(|&(idx, _)| idx);

    let shows_index = ShowsIndex::new(structure, ir);
    let mut collector = Collector::new(ctx, tree, admitted, u64_from_index(ir.entity_count()));
    collector.collect_line_styles(tree.root());

    let set_id = collector.alloc_drawing()?;
    let mut set_sheets = Vec::with_capacity(sheet_entries.len());
    let mut view_index: BTreeMap<(usize, usize), (usize, DrawingId)> = BTreeMap::new();
    let mut pending_links: Vec<((usize, usize), Vec<Hyperlink>)> = Vec::new();
    let mut view_names: BTreeMap<(usize, usize), String> = BTreeMap::new();

    for &(sheet_idx, sheet_seg) in &sheet_entries {
        collector.count_perview_bitmaps(sheet_seg)?;
        let sheet_id = collector.alloc_drawing()?;
        let (sheet_name, sheet_name_slot, name_assumed) = segment_display_name(tree, sheet_seg);
        if name_assumed {
            bump(
                &mut collector.assumed_encoding,
                "assumed encoding count overflow",
            )?;
        }
        if let Some(slot) = sheet_name_slot {
            claimed.texts.insert(slot);
        }
        let (size, swapped) = sheet_size(tree, sheet_seg);
        if swapped {
            collector.sheet_size_swapped = true;
        }
        let mut template_id = None;
        let mut placed_items = Vec::new();

        let mut borderviews = Vec::new();
        let mut views = Vec::new();
        for &child in tree.children(sheet_seg) {
            let Some(seg) = tree.segment(child) else {
                continue;
            };
            if let Some(bi) = indexed_name(&seg.name, PREFIX_BORDERVIEW) {
                borderviews.push((bi, child));
            } else if let Some(vi) = indexed_name(&seg.name, PREFIX_VIEW) {
                views.push((vi, child));
            }
        }
        borderviews.sort_by_key(|&(i, _)| i);
        views.sort_by_key(|&(i, _)| i);

        if !borderviews.is_empty() {
            let mut border = Collected2d::default();
            let mut template_name = None;
            for (_, border_seg) in borderviews {
                if template_name.is_none() {
                    let (bname, bslot, b_assumed) = segment_display_name(tree, border_seg);
                    if b_assumed {
                        bump(
                            &mut collector.assumed_encoding,
                            "assumed encoding count overflow",
                        )?;
                    }
                    if bname.is_some() {
                        template_name = bname;
                        if let Some(slot) = bslot {
                            claimed.texts.insert(slot);
                        }
                    }
                }
                if let Some(seg_2d) = tree.child_named(border_seg, SEG_2DMODEL) {
                    collector.walk_2d(
                        seg_2d,
                        true,
                        true,
                        &StyleState::default(),
                        &mut border,
                        claimed,
                    )?;
                }
            }
            if !border.curves.is_empty() || !border.assets.is_empty() {
                let tid = collector.alloc_drawing()?;
                let mut curve_geoms: Vec<DrawingCurveGeometry> =
                    Vec::with_capacity(border.curves.len());
                let mut curve_meta = Vec::with_capacity(border.curves.len());
                for (curve, key, layer) in border.curves {
                    curve_geoms.push(curve.geometry);
                    curve_meta.push((key, layer));
                }
                collector.emit_curve_styles_and_layers(&tid, &curve_meta)?;
                let mut drawing = Drawing::new(
                    tid.clone(),
                    DrawingDefinition::Template(Template {
                        geometry: (!curve_geoms.is_empty()).then_some(TemplateGeometry {
                            curves: curve_geoms,
                            ..TemplateGeometry::new()
                        }),
                        ..Template::new()
                    }),
                );
                drawing.name = template_name;
                drawing.assets = border.assets;
                collector.drawings.push(drawing);
                collector.note_entities(1)?;
                template_id = Some(tid);
            }
            collector.emit_texts(&sheet_id, border.texts, 1.0, None)?;
        }

        for (view_idx, view_seg) in views {
            let seg_2d = tree.child_named(view_seg, SEG_2DMODEL);
            let seg_3d = tree.child_named(view_seg, SEG_3DMODEL);
            if seg_2d.is_none() && seg_3d.is_none() {
                continue;
            }
            let (placement, extra_mats) = view_2d_placement(tree, seg_2d)?;
            bump_by(
                &mut collector.extra_view_matrices,
                extra_mats,
                "extra view matrix count overflow",
            )?;
            let (scale_opt, rot_opt, pos_opt, baked_style) = match placement {
                ViewPlacement::Absent => (None, None, None, StyleState::default()),
                ViewPlacement::Uniform {
                    scale,
                    rotation,
                    position,
                } => (Some(scale), rotation, Some(position), StyleState::default()),
                ViewPlacement::Baked { linear, position } => {
                    bump(
                        &mut collector.baked_view_transforms,
                        "baked view transform count overflow",
                    )?;
                    (
                        None,
                        None,
                        position,
                        StyleState {
                            transform: linear,
                            ..StyleState::default()
                        },
                    )
                }
                ViewPlacement::Invalid => {
                    bump(
                        &mut collector.dropped_items,
                        "dropped drawing item count overflow",
                    )?;
                    (None, None, None, StyleState::default())
                }
            };
            let Model3dInfo {
                direction,
                x_direction,
                clip: clip_3d,
                span: span_3d,
            } = match seg_3d {
                Some(s) => collector.inspect_3dmodel(s)?,
                None => Model3dInfo::default(),
            };
            let mut v_out = Collected2d::default();
            if let Some(s2) = seg_2d {
                collector.walk_2d(s2, true, false, &baked_style, &mut v_out, claimed)?;
            }
            let vid = collector.alloc_drawing()?;
            let mut curves = Vec::with_capacity(v_out.curves.len());
            let mut curve_meta = Vec::with_capacity(v_out.curves.len());
            for (curve, key, layer) in v_out.curves {
                curves.push(curve);
                curve_meta.push((key, layer));
            }
            collector.emit_curve_styles_and_layers(&vid, &curve_meta)?;
            let scale_f64 = scale_opt.unwrap_or(1.0);
            collector.emit_texts(&vid, v_out.texts, scale_f64, rot_opt)?;

            let (vname, vname_slot, v_assumed) = segment_display_name(tree, view_seg);
            if v_assumed {
                bump(
                    &mut collector.assumed_encoding,
                    "assumed encoding count overflow",
                )?;
            }
            if let Some(slot) = vname_slot {
                claimed.texts.insert(slot);
            }
            if let Some(n) = &vname {
                view_names.insert((sheet_idx, view_idx), n.clone());
            }
            let shows = shows_index.for_span(span_3d);
            let mut view = View {
                derivation: None,
                shows,
                scale: scale_opt.and_then(PositiveReal::new),
                scale_from: scale_opt.map(|_| ScaleFrom::Own),
                direction,
                x_direction,
                origin: None,
                perspective: None,
                hidden_line: None,
                edge_classes: BTreeMap::new(),
                iso_count: None,
                caption: None,
                curves,
            };
            if view.has_parallel_axes() {
                view.x_direction = None;
                bump(
                    &mut collector.parallel_view_axes,
                    "parallel view axis count overflow",
                )?;
            }
            let mut v_drawing = Drawing::new(vid.clone(), DrawingDefinition::View(Box::new(view)));
            v_drawing.name = vname;
            v_drawing.assets = v_out.assets;
            let vec_pos = collector.drawings.len();
            collector.drawings.push(v_drawing);
            collector.note_entities(1)?;
            view_index.insert((sheet_idx, view_idx), (vec_pos, vid.clone()));
            if !v_out.links.is_empty() {
                pending_links.push(((sheet_idx, view_idx), v_out.links));
            }

            let rotation = rot_opt.and_then(nonzero_angle);
            if let Some(clip) = clip_3d {
                if clip.approximated {
                    bump(
                        &mut collector.clips_approximated,
                        "approximated clip count overflow",
                    )?;
                }
                let clip_id = collector.alloc_drawing()?;
                let vp = pos_opt.unwrap_or([0.0, 0.0]);
                let inside = [vp[0] - clip.center_mm[0], vp[1] - clip.center_mm[1]];
                let clip_def = Clip {
                    items: vec![Placed {
                        position: FiniteVector::new(inside),
                        rotation,
                        ..Placed::new(vid)
                    }],
                    size: Some(clip.size),
                    ..Clip::new()
                };
                collector.drawings.push(Drawing::new(
                    clip_id.clone(),
                    DrawingDefinition::Clip(clip_def),
                ));
                collector.note_entities(1)?;
                placed_items.push(Placed {
                    position: FiniteVector::new(clip.center_mm),
                    ..Placed::new(clip_id)
                });
            } else {
                placed_items.push(Placed {
                    position: pos_opt.and_then(FiniteVector::new),
                    rotation,
                    ..Placed::new(vid)
                });
            }
        }

        let mut sheet_drawing = Drawing::new(
            sheet_id.clone(),
            DrawingDefinition::Sheet(Sheet {
                size,
                template: template_id,
                items: placed_items,
                ..Sheet::new()
            }),
        );
        sheet_drawing.name = sheet_name;
        collector.drawings.push(sheet_drawing);
        collector.note_entities(1)?;
        set_sheets.push(SetSheet::new(sheet_id));
    }

    let mut deriv_edges: BTreeMap<DrawingId, DrawingId> = BTreeMap::new();
    for (src_key, links) in pending_links {
        let Some(&(src_pos, ref src_id)) = view_index.get(&src_key) else {
            continue;
        };
        let src_id = src_id.clone();
        for link in links {
            let Some((_, target_id)) = view_index.get(&(link.target_sheet, link.target_view))
            else {
                bump(
                    &mut collector.unclassified_viewlinks,
                    "unclassified view link count overflow",
                )?;
                continue;
            };
            if *target_id == src_id || creates_cycle(&src_id, target_id, &deriv_edges) {
                bump(
                    &mut collector.unclassified_viewlinks,
                    "unclassified view link count overflow",
                )?;
                continue;
            }
            let label = link
                .label
                .as_deref()
                .or_else(|| view_names.get(&src_key).map(String::as_str));
            if let Some(derivation) =
                label.and_then(|l| derivation_from_label(target_id.clone(), l))
            {
                if let DrawingDefinition::View(view) = &mut collector.drawings[src_pos].definition {
                    if view.derivation.is_none() {
                        view.derivation = Some(derivation);
                        bump(
                            &mut collector.derivations_assumed,
                            "assumed derivation count overflow",
                        )?;
                        deriv_edges.insert(src_id.clone(), target_id.clone());
                        break;
                    }
                }
            } else {
                bump(
                    &mut collector.unclassified_viewlinks,
                    "unclassified view link count overflow",
                )?;
            }
        }
    }

    collector.flush_entities()?;

    let set_drawing = Drawing::new(
        set_id,
        DrawingDefinition::Set(DrawingSet {
            sheets: set_sheets,
            ..DrawingSet::new()
        }),
    );
    ir.model.drawings.push(set_drawing);
    ir.model.drawings.append(&mut collector.drawings);
    ir.model.pmi.append(&mut collector.pmi);
    ir.model.assets.append(&mut collector.assets);

    for (name, def) in std::mem::take(&mut collector.line_styles) {
        let id = collector.alloc_attr()?;
        ir.model.attributes.push(SourceAttribute {
            values: vec![
                Some(AttributeValue::String(name)),
                Some(AttributeValue::String(def)),
            ],
            ..SourceAttribute::new(
                id,
                InstanceTarget::new(AttributeTarget::Document),
                ATTR_LINE_STYLE.to_owned(),
            )
        });
    }
    ir.model.attributes.append(&mut collector.attributes);

    for (idx, (name, meta)) in collector.layers.into_iter().enumerate() {
        let id = LayerId::from(cadmpeg_ir::ids::Identity::compose(
            &cadmpeg_ir::identity_namespace!("edrawings", "drawing", "layer"),
            idx,
        ));
        ir.model.presentation_layers.push(PresentationLayer {
            visible: meta.visible,
            items: meta.items,
            ..PresentationLayer::new(id, name)
        });
    }

    if collector.assumed_encoding > 0 {
        losses.push(EdrawingsLossCode::PropertyEncodingAssumed.note(format!(
            "{} drawing option strings contain non-ASCII bytes without a stated code page or \
             malformed UTF-16LE; Latin-1 or lossy UTF-16 decoding was assumed",
            collector.assumed_encoding
        )));
    }
    if collector.sheet_size_swapped {
        losses.push(EdrawingsLossCode::DrawingsSheetSizeAssumed.note(
            "sheet width and height were taken from fit height and fit width with swapped axes; \
             the option names state the opposite axes and no stream field confirms the order",
        ));
    }
    if collector.style_dropped || collector.layer_visibility_conflicts > 0 {
        let mut parts = Vec::new();
        if collector.style_dropped {
            parts.push(
                "drawing curve colour, line weight, line pattern, and layer are stored as source \
                 attributes because the neutral curve record has no typed style fields"
                    .to_owned(),
            );
        }
        if collector.layer_visibility_conflicts > 0 {
            parts.push(format!(
                "{} layer visibility conflict(s) across sheets kept the first visibility state",
                collector.layer_visibility_conflicts
            ));
        }
        losses.push(EdrawingsLossCode::DrawingsStyleDropped.note(parts.join("; ")));
    }
    if collector.palette_drops > 0 {
        losses.push(EdrawingsLossCode::DrawingsColourUnresolved.note(format!(
            "{} indexed drawing colour records referenced a missing or out-of-range colour map and were dropped",
            collector.palette_drops
        )));
    }
    if collector.clips_approximated > 0 {
        losses.push(EdrawingsLossCode::DrawingsClipApproximated.note(format!(
            "{} non-rectangular view clip region(s) were approximated by their bounding rectangles",
            collector.clips_approximated
        )));
    }
    if collector.missing_bitmaps > 0 {
        losses.push(EdrawingsLossCode::DrawingsBitmapMissing.note(format!(
            "{} drawing bitmap(s), grid placeholder(s), or per-view texture placeholder(s) have \
             no embedded image data in a supported format",
            collector.missing_bitmaps
        )));
    }
    if collector.parallel_view_axes > 0 {
        losses.push(EdrawingsLossCode::DrawingsItemDropped.note(format!(
            "{} drawing view(s) state an x direction parallel to the view direction; the x \
             direction is absent",
            collector.parallel_view_axes
        )));
    }
    if collector.dropped_items > 0
        || collector.non_uniform_transforms > 0
        || collector.unclassified_viewlinks > 0
    {
        let dropped_total = collector
            .dropped_items
            .checked_add(collector.unclassified_viewlinks)
            .ok_or_else(|| CodecError::malformed("dropped drawing item count overflow"))?;
        losses.push(EdrawingsLossCode::DrawingsItemDropped.note(format!(
            "{} drawing item(s) could not be represented (markers, degenerate or unsupported \
             curves, malformed Unicode text, {} non-uniform conic transform(s), or {} \
             unclassified view link(s))",
            dropped_total, collector.non_uniform_transforms, collector.unclassified_viewlinks
        )));
    }
    if collector.baked_view_transforms > 0 {
        losses.push(EdrawingsLossCode::DrawingsViewTransformBaked.note(format!(
            "{} mirrored, sheared, or non-uniform drawing view matrix(es) were baked into view \
             geometry instead of splitting into view scale and rotation",
            collector.baked_view_transforms
        )));
    }
    if collector.extra_view_matrices > 0 {
        losses.push(EdrawingsLossCode::StructurePlacementIgnored.note(format!(
            "{} extra non-identity modelling matrix(es) on drawing 2dmodel or 3dmodel root segment(s) were \
             not applied",
            collector.extra_view_matrices
        )));
    }
    if collector.derivations_assumed > 0 {
        losses.push(EdrawingsLossCode::DrawingsDerivationAssumed.note(format!(
            "{} derived view kind(s) were inferred from hyperlink label text while the link \
             itself is stated by the stream (EDR-27)",
            collector.derivations_assumed
        )));
    }
    Ok(true)
}

#[cfg(test)]
mod tests;
