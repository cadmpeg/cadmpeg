// SPDX-License-Identifier: Apache-2.0
//! Bounded W3C SVG detection, XML parsing, `<defs>`/`<use>` expansion, and
//! primitive extraction.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;
use std::f64::consts::{FRAC_PI_2, PI};

use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::math::portable::Portable;
use roxmltree::{Document, Node, NodeId};

use crate::css::{
    DisplayMode, ResolvedAppearance, ResolvedStyle, StyleDiagnostics, Stylesheet, VisibilityMode,
};
use crate::loops::classify_and_orient_loops;
pub(crate) use crate::loops::{make_loop, LoopEdge, LoopRole, LoweredCurve, LoweredLoop};
use crate::loss::SvgLossCode;
use crate::path::{parse_path_data, parse_points_list, PathSegment};
use crate::text::{extract_text, LoweredText};
use crate::transform::{
    parse_transform_list, transform_conic, Affine2, TransformedConic, MIN_CURVE_EXTENT,
};
use crate::units::{
    is_svg_whitespace, parse_length, parse_preserve_aspect_ratio, parse_view_box,
    LengthResolveError, LengthUnit, LengthValue, PreserveAspectRatio, ViewBox, ViewportSize,
    MM_PER_PX,
};

const UTF8_BOM: &[u8] = &[0xef, 0xbb, 0xbf];
const SVG_NS: &str = "http://www.w3.org/2000/svg";
const XLINK_NS: &str = "http://www.w3.org/1999/xlink";
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
const INKSCAPE_NS: &str = "http://www.inkscape.org/namespaces/inkscape";

/// Maximum XML prologue tokens (`<?...?>`, `<!--...-->`, `<!DOCTYPE...>`) skipped during detection.
// resource-cap: MAX_PROLOGUE_SKIP = 1
const MAX_PROLOGUE_SKIP: usize = 32;

/// Maximum `<id>` elements indexed for `<use>` resolution.
// resource-cap: MAX_INDEXED_IDS = 2
const MAX_INDEXED_IDS: usize = 65_536;

/// Maximum DOM tree recursion depth for SVG container traversal.
// resource-cap: MAX_DOM_DEPTH = 2
const MAX_DOM_DEPTH: usize = 128;

/// Maximum nested `<use>` expansion chain depth.
// resource-cap: MAX_USE_DEPTH = 2
const MAX_USE_DEPTH: usize = 32;

/// Maximum total `<use>` expansions permitted across one SVG document.
// resource-cap: MAX_USE_EXPANSIONS = 2
const MAX_USE_EXPANSIONS: usize = 4_096;

/// Maximum geometric curves lowered across one SVG document.
// resource-cap: MAX_LOWERED_CURVES = 2
const MAX_LOWERED_CURVES: usize = 200_000;

/// Maximum work units per SVG parse pass.
// resource-cap: MAX_PARSE_WORK = 4
pub(crate) const MAX_PARSE_WORK: usize = 500_000;

/// Maximum DOCTYPE header bytes retained in metadata.
// resource-cap: MAX_DOCTYPE_BYTES = 1
const MAX_DOCTYPE_BYTES: usize = 256;

/// One SVG group or root container holding its lowered curves, closed loops,
/// text runs, layer flag, and nested child groups.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SvgGroup {
    pub(crate) name: Option<String>,
    pub(crate) is_layer: bool,
    pub(crate) visible: bool,
    pub(crate) curves: Vec<LoweredCurve>,
    pub(crate) curve_styles: Vec<ResolvedAppearance>,
    pub(crate) loops: Vec<LoweredLoop>,
    pub(crate) texts: Vec<LoweredText>,
    pub(crate) children: Vec<SvgGroup>,
}

impl Default for SvgGroup {
    fn default() -> Self {
        Self {
            name: None,
            is_layer: false,
            visible: true,
            curves: Vec::new(),
            curve_styles: Vec::new(),
            loops: Vec::new(),
            texts: Vec::new(),
            children: Vec::new(),
        }
    }
}

impl SvgGroup {
    pub(crate) fn is_empty_recursive(&self) -> bool {
        self.curves.is_empty()
            && self.texts.is_empty()
            && self.children.iter().all(Self::is_empty_recursive)
    }

    pub(crate) fn has_layers_recursive(&self) -> bool {
        self.is_layer || self.children.iter().any(Self::has_layers_recursive)
    }

    pub(crate) fn total_curves(&self) -> usize {
        let mut total = self.curves.len();
        for child in &self.children {
            total = total.checked_add(child.total_curves()).unwrap_or(total);
        }
        total
    }

    pub(crate) fn total_loops(&self) -> usize {
        let mut total = self.loops.len();
        for child in &self.children {
            total = total.checked_add(child.total_loops()).unwrap_or(total);
        }
        total
    }

    pub(crate) fn total_texts(&self) -> usize {
        let mut total = self.texts.len();
        for child in &self.children {
            total = total.checked_add(child.total_texts()).unwrap_or(total);
        }
        total
    }

    pub(crate) fn total_loop_role(&self, role: LoopRole) -> usize {
        let mut total = self.loops.iter().filter(|lp| lp.role == role).count();
        for child in &self.children {
            total = total
                .checked_add(child.total_loop_role(role))
                .unwrap_or(total);
        }
        total
    }

    pub(crate) fn total_groups(&self) -> usize {
        let mut total = 1usize;
        for child in &self.children {
            total = total.checked_add(child.total_groups()).unwrap_or(total);
        }
        total
    }
}

/// Root `<svg>` document metadata extracted during inspect and decode.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct SvgMetadata {
    pub(crate) version_attr: Option<String>,
    pub(crate) base_profile: Option<String>,
    pub(crate) doctype: Option<String>,
    pub(crate) title: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) width_raw: Option<String>,
    pub(crate) height_raw: Option<String>,
    pub(crate) width_mm: Option<f64>,
    pub(crate) height_mm: Option<f64>,
    pub(crate) view_box: Option<ViewBox>,
    pub(crate) unit_label: Option<&'static str>,
    pub(crate) units_assumed_px: bool,
}

/// Aggregated non-geometric / diagnostic counts for structured loss emission.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct LossCounts {
    pub(crate) unit_unresolved: usize,
    pub(crate) transform_malformed: usize,
    pub(crate) path_malformed: usize,
    pub(crate) attribute_malformed: usize,
    pub(crate) geometry_degenerate: usize,
    pub(crate) use_cycle: usize,
    pub(crate) use_unresolved: usize,
    pub(crate) use_external: usize,
    pub(crate) use_capped: bool,
    pub(crate) work_capped: bool,
    pub(crate) style_count: usize,
    pub(crate) paint_server_count: usize,
    pub(crate) filter_count: usize,
    pub(crate) text_count: usize,
    pub(crate) image_count: usize,
    pub(crate) script_count: usize,
    pub(crate) duplicate_ids: usize,
    pub(crate) element_counts: BTreeMap<String, usize>,
    pub(crate) use_expansions: usize,
    pub(crate) defs_count: usize,
}

/// Complete parsed SVG document ready for CADIR lowering.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct ParsedSvg {
    pub(crate) metadata: SvgMetadata,
    pub(crate) root_group: SvgGroup,
    pub(crate) counts: LossCounts,
}

/// Detects whether a leading byte prefix represents a W3C SVG XML document.
///
/// Rejects non-SVG XML documents (3DXML, QIF, IDX, STEP XML, IFC XML, HTML,
/// etc.) and `<svg>` elements bound to a foreign XML namespace.
pub(crate) fn detect(prefix: View<'_>) -> Confidence {
    let bytes = prefix.window();
    let Some((rest, has_svg_doctype)) = skip_xml_prologue(bytes) else {
        return Confidence::No;
    };
    let Some((ns_prefix, after_tag)) = match_svg_opening_tag(rest) else {
        return Confidence::No;
    };
    let tag_end = after_tag
        .iter()
        .position(|&byte| byte == b'>')
        .unwrap_or(after_tag.len());
    let attr_slice = after_tag.get(..tag_end).unwrap_or(after_tag);

    let declared_ns = extract_xmlns_for_prefix(attr_slice, ns_prefix);
    match declared_ns {
        Some(uri) if uri == SVG_NS.as_bytes() => Confidence::High,
        Some(_) => Confidence::No,
        None => {
            if has_svg_doctype || contains_subslice(attr_slice, SVG_NS.as_bytes()) {
                Confidence::High
            } else {
                Confidence::Medium
            }
        }
    }
}

/// Parses an SVG document using the decode session's bounded XML parser.
pub(crate) fn parse_svg(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    metadata_only: bool,
) -> Result<ParsedSvg, CodecError> {
    let bytes = root.window();
    let text = std::str::from_utf8(bytes)
        .map_err(|_| CodecError::malformed("SVG input is not valid UTF-8"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);

    // Quick root check before full XML parse so non-SVG XML yields WrongFormat cleanly.
    let Some((after_prologue, _)) = skip_xml_prologue(text.as_bytes()) else {
        return Err(CodecError::WrongFormat(
            "input does not begin with a valid XML prologue".to_owned(),
        ));
    };
    if match_svg_opening_tag(after_prologue).is_none() {
        return Err(CodecError::WrongFormat(
            "XML root element is not `<svg>`".to_owned(),
        ));
    }

    let doctype = extract_doctype(text);
    let doc = ctx.parse_xml(text, "SVG document")?;
    let svg_root = doc.root_element();
    if svg_root.tag_name().name() != "svg" {
        return Err(CodecError::WrongFormat(
            "XML root element is not `<svg>`".to_owned(),
        ));
    }
    if let Some(ns) = svg_root.tag_name().namespace() {
        if !ns.is_empty() && ns != SVG_NS {
            return Err(CodecError::WrongFormat(format!(
                "root `<svg>` element has non-SVG namespace `{ns}`"
            )));
        }
    }

    let mut counts = LossCounts::default();
    let (metadata, root_matrix, root_viewport) =
        extract_root_metadata(svg_root, doctype, &mut counts);

    if metadata_only {
        return Ok(ParsedSvg {
            metadata,
            root_group: SvgGroup::default(),
            counts,
        });
    }

    let work = WorkBudget::new(MAX_PARSE_WORK);
    let xml_doc = doc.tree();
    let id_map = index_ids(xml_doc, &work, &mut counts);
    let stylesheet = Stylesheet::from_document(xml_doc, &work);
    let mut style_diags = stylesheet.diagnostics;
    let default_style = ResolvedStyle::default();
    let root_style = stylesheet.resolve(svg_root, &default_style, &mut style_diags);

    let mut root_group = SvgGroup {
        name: metadata.title.clone().or_else(|| element_label(svg_root)),
        visible: root_style.display != DisplayMode::None
            && root_style.visibility == VisibilityMode::Visible,
        ..SvgGroup::default()
    };

    let mut walker = DomWalker {
        ctx,
        doc: xml_doc,
        id_map: &id_map,
        stylesheet: &stylesheet,
        style_diags: &mut style_diags,
        work: &work,
        counts: &mut counts,
        active_use_ids: Vec::new(),
        total_curves: 0,
    };

    // Check filter/event attributes on root `<svg>` itself.
    walker.inspect_filters_and_events(svg_root);

    let root_transform = Affine2::FLIP_Y.concat(root_matrix);
    walker.walk_children(
        svg_root,
        root_transform,
        root_viewport,
        &root_style,
        0,
        &mut root_group,
    )?;

    fold_style_diagnostics(walker.style_diags, walker.counts);

    Ok(ParsedSvg {
        metadata,
        root_group,
        counts,
    })
}

fn extract_root_metadata(
    root: Node<'_, '_>,
    doctype: Option<String>,
    counts: &mut LossCounts,
) -> (SvgMetadata, Affine2, ViewportSize) {
    let mut meta = SvgMetadata {
        version_attr: root
            .attribute("version")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        base_profile: root
            .attribute("baseProfile")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        doctype,
        width_raw: root
            .attribute("width")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        height_raw: root
            .attribute("height")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        ..SvgMetadata::default()
    };

    for child in root.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "title" if meta.title.is_none() => {
                meta.title = child
                    .text()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
            }
            "desc" if meta.description.is_none() => {
                meta.description = child
                    .text()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
            }
            _ => {}
        }
    }

    let parsed_w = parse_optional_root_length(meta.width_raw.as_deref(), counts);
    let parsed_h = parse_optional_root_length(meta.height_raw.as_deref(), counts);

    let width_mm = parsed_w.and_then(LengthValue::to_mm).filter(|&v| v > 0.0);
    let height_mm = parsed_h.and_then(LengthValue::to_mm).filter(|&v| v > 0.0);
    meta.width_mm = width_mm;
    meta.height_mm = height_mm;

    if let Some(w) = parsed_w {
        meta.unit_label = Some(w.unit.label());
    } else if let Some(h) = parsed_h {
        meta.unit_label = Some(h.unit.label());
    }

    let view_box = root.attribute("viewBox").and_then(|raw| {
        let parsed = parse_view_box(raw);
        if parsed.is_none() {
            counts.attribute_malformed = counts
                .attribute_malformed
                .checked_add(1)
                .unwrap_or(counts.attribute_malformed);
        }
        parsed
    });
    meta.view_box = view_box;

    let aspect =
        root.attribute("preserveAspectRatio")
            .map_or(PreserveAspectRatio::default(), |raw| {
                if let Some(parsed) = parse_preserve_aspect_ratio(raw) {
                    parsed
                } else {
                    counts.attribute_malformed = counts
                        .attribute_malformed
                        .checked_add(1)
                        .unwrap_or(counts.attribute_malformed);
                    PreserveAspectRatio::default()
                }
            });

    let has_physical_unit = parsed_w.is_some_and(|l| l.unit.is_physical())
        || parsed_h.is_some_and(|l| l.unit.is_physical());

    let (matrix, viewport) = match (view_box, width_mm, height_mm) {
        (Some(vb), Some(w_mm), Some(h_mm)) => {
            if !has_physical_unit {
                meta.units_assumed_px = true;
            }
            let mat = Affine2::from_view_box(0.0, 0.0, w_mm, h_mm, vb, aspect)
                .unwrap_or(Affine2::scale(MM_PER_PX, MM_PER_PX));
            (
                mat,
                ViewportSize {
                    width: Some(vb.width),
                    height: Some(vb.height),
                },
            )
        }
        (Some(vb), Some(w_mm), None) if vb.width > 0.0 => {
            if !has_physical_unit {
                meta.units_assumed_px = true;
            }
            let s = w_mm / vb.width;
            let h_mm = vb.height * s;
            meta.height_mm = Some(h_mm);
            let mat = Affine2::from_view_box(0.0, 0.0, w_mm, h_mm, vb, aspect)
                .unwrap_or(Affine2::scale(MM_PER_PX, MM_PER_PX));
            (
                mat,
                ViewportSize {
                    width: Some(vb.width),
                    height: Some(vb.height),
                },
            )
        }
        (Some(vb), None, Some(h_mm)) if vb.height > 0.0 => {
            if !has_physical_unit {
                meta.units_assumed_px = true;
            }
            let s = h_mm / vb.height;
            let w_mm = vb.width * s;
            meta.width_mm = Some(w_mm);
            let mat = Affine2::from_view_box(0.0, 0.0, w_mm, h_mm, vb, aspect)
                .unwrap_or(Affine2::scale(MM_PER_PX, MM_PER_PX));
            (
                mat,
                ViewportSize {
                    width: Some(vb.width),
                    height: Some(vb.height),
                },
            )
        }
        (Some(vb), _, _) => {
            meta.units_assumed_px = true;
            let w_mm = vb.width * MM_PER_PX;
            let h_mm = vb.height * MM_PER_PX;
            let mat = Affine2::from_view_box(0.0, 0.0, w_mm, h_mm, vb, aspect)
                .unwrap_or(Affine2::scale(MM_PER_PX, MM_PER_PX));
            (
                mat,
                ViewportSize {
                    width: Some(vb.width),
                    height: Some(vb.height),
                },
            )
        }
        (None, w_mm, h_mm) => {
            // Without viewBox, user units are CSS px (96 DPI). Explicit physical
            // units on child attributes still scale via user_units_factor() * MM_PER_PX
            // to exact millimeters.
            let vp_w = w_mm.map(|v| v / MM_PER_PX);
            let vp_h = h_mm.map(|v| v / MM_PER_PX);
            (
                Affine2::scale(MM_PER_PX, MM_PER_PX),
                ViewportSize {
                    width: vp_w,
                    height: vp_h,
                },
            )
        }
    };

    // Apply optional root `<svg transform="...">` (valid in SVG 2).
    let final_matrix = if let Some(raw_tf) = root.attribute("transform") {
        match parse_transform_list(raw_tf) {
            Ok(tf) => matrix.concat(tf),
            Err(_) => {
                counts.transform_malformed = counts
                    .transform_malformed
                    .checked_add(1)
                    .unwrap_or(counts.transform_malformed);
                matrix
            }
        }
    } else {
        matrix
    };

    (meta, final_matrix, viewport)
}

fn parse_optional_root_length(raw: Option<&str>, counts: &mut LossCounts) -> Option<LengthValue> {
    let raw = raw?;
    let Some(parsed) = parse_length(raw) else {
        counts.attribute_malformed = counts
            .attribute_malformed
            .checked_add(1)
            .unwrap_or(counts.attribute_malformed);
        return None;
    };
    if matches!(parsed.unit, LengthUnit::Percent | LengthUnit::Unsupported) {
        counts.unit_unresolved = counts
            .unit_unresolved
            .checked_add(1)
            .unwrap_or(counts.unit_unresolved);
        return None;
    }
    Some(parsed)
}

fn index_ids<'a>(
    doc: &'a Document<'_>,
    work: &WorkBudget,
    counts: &mut LossCounts,
) -> BTreeMap<&'a str, NodeId> {
    let mut map = BTreeMap::new();
    for node in doc.descendants() {
        if !node.is_element() {
            continue;
        }
        if !work.charge() || map.len() >= MAX_INDEXED_IDS {
            counts.work_capped = true;
            break;
        }
        let id = node
            .attribute("id")
            .or_else(|| node.attribute((XML_NS, "id")))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(id) = id {
            if let std::collections::btree_map::Entry::Vacant(slot) = map.entry(id) {
                slot.insert(node.id());
            } else {
                counts.duplicate_ids = counts
                    .duplicate_ids
                    .checked_add(1)
                    .unwrap_or(counts.duplicate_ids);
            }
        }
    }
    map
}

struct DomWalker<'a, 'doc> {
    ctx: &'a DecodeContext<'a>,
    doc: &'a Document<'doc>,
    id_map: &'a BTreeMap<&'a str, NodeId>,
    stylesheet: &'a Stylesheet,
    style_diags: &'a mut StyleDiagnostics,
    work: &'a WorkBudget,
    counts: &'a mut LossCounts,
    active_use_ids: Vec<&'a str>,
    total_curves: usize,
}

struct WalkFrame<'s> {
    matrix: Affine2,
    viewport: ViewportSize,
    style: &'s ResolvedStyle,
    depth: usize,
    from_use: bool,
}

impl<'a, 'doc> DomWalker<'a, 'doc> {
    fn walk_children(
        &mut self,
        parent: Node<'a, 'doc>,
        matrix: Affine2,
        viewport: ViewportSize,
        parent_style: &ResolvedStyle,
        depth: usize,
        group: &mut SvgGroup,
    ) -> Result<(), CodecError> {
        for child in parent.children().filter(Node::is_element) {
            if self.counts.work_capped {
                break;
            }
            let frame = WalkFrame {
                matrix,
                viewport,
                style: parent_style,
                depth,
                from_use: false,
            };
            self.walk_element(child, &frame, group)?;
        }
        Ok(())
    }

    fn walk_element(
        &mut self,
        node: Node<'a, 'doc>,
        frame: &WalkFrame<'_>,
        group: &mut SvgGroup,
    ) -> Result<(), CodecError> {
        let parent_matrix = frame.matrix;
        let viewport = frame.viewport;
        let parent_style = frame.style;
        let depth = frame.depth;
        let from_use = frame.from_use;
        if !self.work.charge() || depth >= MAX_DOM_DEPTH {
            self.counts.work_capped = true;
            return Ok(());
        }
        let _guard = self.ctx.enter_nested("SVG element traversal")?;

        // Ignore foreign-namespace elements (e.g. `sodipodi:namedview`, `rdf:RDF`).
        if let Some(ns) = node.tag_name().namespace() {
            if !ns.is_empty() && ns != SVG_NS {
                return Ok(());
            }
        }

        let tag = node.tag_name().name();
        let entry = self
            .counts
            .element_counts
            .entry(tag.to_owned())
            .or_insert(0);
        if let Some(next) = entry.checked_add(1) {
            *entry = next;
        }

        self.inspect_filters_and_events(node);
        let elem_style = self
            .stylesheet
            .resolve(node, parent_style, self.style_diags);
        let appearance = elem_style.to_appearance();

        if !from_use && elem_style.display == DisplayMode::None {
            if tag == "g" && is_layer_group(node) {
                group.children.push(SvgGroup {
                    name: element_label(node),
                    is_layer: true,
                    visible: false,
                    ..SvgGroup::default()
                });
            }
            return Ok(());
        }

        let elem_matrix = self.compose_element_transform(node, parent_matrix);

        match tag {
            "defs" => {
                self.counts.defs_count = self
                    .counts
                    .defs_count
                    .checked_add(1)
                    .unwrap_or(self.counts.defs_count);
                // Scan descendants inside `<defs>` to record paint servers, filters, scripts, etc.
                self.inventory_defs_losses(node);
            }
            "symbol" => {
                if from_use {
                    let next_depth = depth.checked_add(1).ok_or_else(|| {
                        CodecError::Malformed("SVG nesting depth overflow".into())
                    })?;
                    self.walk_children(
                        node,
                        elem_matrix,
                        viewport,
                        &elem_style,
                        next_depth,
                        group,
                    )?;
                } else {
                    self.inventory_defs_losses(node);
                }
            }
            "g" => {
                let is_layer = is_layer_group(node);
                let mut child_group = SvgGroup {
                    name: element_label(node),
                    is_layer,
                    visible: elem_style.visibility == VisibilityMode::Visible,
                    ..SvgGroup::default()
                };
                let next_depth = depth
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("SVG nesting depth overflow".into()))?;
                self.walk_children(
                    node,
                    elem_matrix,
                    viewport,
                    &elem_style,
                    next_depth,
                    &mut child_group,
                )?;
                if !child_group.is_empty_recursive() || child_group.has_layers_recursive() {
                    group.children.push(child_group);
                }
            }
            "a" | "switch" => {
                let next_depth = depth
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("SVG nesting depth overflow".into()))?;
                self.walk_children(node, elem_matrix, viewport, &elem_style, next_depth, group)?;
            }
            "svg" => {
                let (nested_matrix, nested_viewport) =
                    self.nested_svg_viewport(node, elem_matrix, viewport);
                let mut child_group = SvgGroup {
                    name: element_label(node),
                    is_layer: is_layer_group(node),
                    visible: elem_style.visibility == VisibilityMode::Visible,
                    ..SvgGroup::default()
                };
                let next_depth = depth
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("SVG nesting depth overflow".into()))?;
                self.walk_children(
                    node,
                    nested_matrix,
                    nested_viewport,
                    &elem_style,
                    next_depth,
                    &mut child_group,
                )?;
                if !child_group.is_empty_recursive() || child_group.has_layers_recursive() {
                    group.children.push(child_group);
                }
            }
            "use" => {
                self.expand_use(node, elem_matrix, viewport, &elem_style, depth, group)?;
            }
            "line" => self.lower_line(node, elem_matrix, viewport, appearance, group),
            "rect" => self.lower_rect(
                node,
                elem_matrix,
                viewport,
                appearance,
                elem_style.fill_rule,
                group,
            ),
            "circle" => self.lower_circle(
                node,
                elem_matrix,
                viewport,
                appearance,
                elem_style.fill_rule,
                group,
            ),
            "ellipse" => self.lower_ellipse(
                node,
                elem_matrix,
                viewport,
                appearance,
                elem_style.fill_rule,
                group,
            ),
            "polyline" => self.lower_poly(
                node,
                elem_matrix,
                false,
                appearance,
                elem_style.fill_rule,
                group,
            ),
            "polygon" => self.lower_poly(
                node,
                elem_matrix,
                true,
                appearance,
                elem_style.fill_rule,
                group,
            ),
            "path" => self.lower_path(node, elem_matrix, appearance, elem_style.fill_rule, group),
            "style" => {}
            "linearGradient" | "radialGradient" | "pattern" | "solidColor" | "meshgradient" => {
                self.counts.paint_server_count = self
                    .counts
                    .paint_server_count
                    .checked_add(1)
                    .unwrap_or(self.counts.paint_server_count);
            }
            "filter" | "clipPath" | "mask" | "marker" => {
                self.counts.filter_count = self
                    .counts
                    .filter_count
                    .checked_add(1)
                    .unwrap_or(self.counts.filter_count);
            }
            "text" => {
                let extracted = extract_text(
                    node,
                    elem_matrix,
                    viewport,
                    &elem_style,
                    self.stylesheet,
                    self.style_diags,
                );
                self.counts.unit_unresolved = self
                    .counts
                    .unit_unresolved
                    .checked_add(extracted.unit_unresolved)
                    .unwrap_or(self.counts.unit_unresolved);
                self.counts.attribute_malformed = self
                    .counts
                    .attribute_malformed
                    .checked_add(extracted.attribute_malformed)
                    .unwrap_or(self.counts.attribute_malformed);
                if extracted.saw_text_path {
                    self.counts.text_count = self
                        .counts
                        .text_count
                        .checked_add(1)
                        .unwrap_or(self.counts.text_count);
                }
                if let Some(txt) = extracted.text {
                    group.texts.push(txt);
                }
            }
            "textPath" => {
                self.counts.text_count = self
                    .counts
                    .text_count
                    .checked_add(1)
                    .unwrap_or(self.counts.text_count);
            }
            "image" | "foreignObject" => {
                self.counts.image_count = self
                    .counts
                    .image_count
                    .checked_add(1)
                    .unwrap_or(self.counts.image_count);
            }
            "script" | "animate" | "animateTransform" | "animateMotion" | "animateColor"
            | "set" => {
                self.counts.script_count = self
                    .counts
                    .script_count
                    .checked_add(1)
                    .unwrap_or(self.counts.script_count);
            }
            "title" | "desc" | "metadata" => {}
            _ => {}
        }
        Ok(())
    }

    fn inventory_defs_losses(&mut self, root: Node<'a, 'doc>) {
        for desc in root.descendants().skip(1).filter(Node::is_element) {
            if !self.work.charge() {
                self.counts.work_capped = true;
                break;
            }
            if let Some(ns) = desc.tag_name().namespace() {
                if !ns.is_empty() && ns != SVG_NS {
                    continue;
                }
            }
            match desc.tag_name().name() {
                "style" => {}
                "linearGradient" | "radialGradient" | "pattern" | "solidColor" | "meshgradient" => {
                    self.counts.paint_server_count = self
                        .counts
                        .paint_server_count
                        .checked_add(1)
                        .unwrap_or(self.counts.paint_server_count);
                }
                "filter" | "clipPath" | "mask" | "marker" => {
                    self.counts.filter_count = self
                        .counts
                        .filter_count
                        .checked_add(1)
                        .unwrap_or(self.counts.filter_count);
                }
                "script" => {
                    self.counts.script_count = self
                        .counts
                        .script_count
                        .checked_add(1)
                        .unwrap_or(self.counts.script_count);
                }
                _ => {}
            }
        }
    }

    fn inspect_filters_and_events(&mut self, node: Node<'a, 'doc>) {
        let mut saw_event = false;
        let mut saw_filter_ref = false;
        for attr in node.attributes() {
            let name = attr.name();
            if name.starts_with("on") && name.len() > 2 {
                saw_event = true;
            } else if matches!(
                name,
                "filter" | "clip-path" | "mask" | "marker-start" | "marker-mid" | "marker-end"
            ) {
                saw_filter_ref = true;
            }
        }
        if saw_filter_ref {
            self.counts.filter_count = self
                .counts
                .filter_count
                .checked_add(1)
                .unwrap_or(self.counts.filter_count);
        }
        if saw_event {
            self.counts.script_count = self
                .counts
                .script_count
                .checked_add(1)
                .unwrap_or(self.counts.script_count);
        }
    }

    fn compose_element_transform(&mut self, node: Node<'a, 'doc>, parent: Affine2) -> Affine2 {
        let Some(raw) = node.attribute("transform") else {
            return parent;
        };
        match parse_transform_list(raw) {
            Ok(tf) => parent.concat(tf),
            Err(_) => {
                self.counts.transform_malformed = self
                    .counts
                    .transform_malformed
                    .checked_add(1)
                    .unwrap_or(self.counts.transform_malformed);
                parent
            }
        }
    }

    fn nested_svg_viewport(
        &mut self,
        node: Node<'a, 'doc>,
        matrix: Affine2,
        parent_vp: ViewportSize,
    ) -> (Affine2, ViewportSize) {
        let x = self.attr_length_or(node, "x", parent_vp.width, 0.0);
        let y = self.attr_length_or(node, "y", parent_vp.height, 0.0);
        let w = self.attr_length_opt(node, "width", parent_vp.width);
        let h = self.attr_length_opt(node, "height", parent_vp.height);
        let vb = node.attribute("viewBox").and_then(|raw| {
            let parsed = parse_view_box(raw);
            if parsed.is_none() {
                self.counts.attribute_malformed = self
                    .counts
                    .attribute_malformed
                    .checked_add(1)
                    .unwrap_or(self.counts.attribute_malformed);
            }
            parsed
        });
        let aspect = node
            .attribute("preserveAspectRatio")
            .and_then(parse_preserve_aspect_ratio)
            .unwrap_or_default();

        match (vb, w, h) {
            (Some(vb), Some(vp_w), Some(vp_h)) => {
                let local = Affine2::from_view_box(x, y, vp_w, vp_h, vb, aspect)
                    .unwrap_or(Affine2::translate(x, y));
                (
                    matrix.concat(local),
                    ViewportSize {
                        width: Some(vb.width),
                        height: Some(vb.height),
                    },
                )
            }
            _ => (
                matrix.concat(Affine2::translate(x, y)),
                ViewportSize {
                    width: w.or(parent_vp.width),
                    height: h.or(parent_vp.height),
                },
            ),
        }
    }

    fn expand_use(
        &mut self,
        node: Node<'a, 'doc>,
        matrix: Affine2,
        viewport: ViewportSize,
        use_style: &ResolvedStyle,
        depth: usize,
        group: &mut SvgGroup,
    ) -> Result<(), CodecError> {
        let href = node
            .attribute("href")
            .or_else(|| node.attribute((XLINK_NS, "href")))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let Some(href) = href else {
            return Ok(());
        };
        let Some(target_id) = href.strip_prefix('#') else {
            self.counts.use_external = self
                .counts
                .use_external
                .checked_add(1)
                .unwrap_or(self.counts.use_external);
            return Ok(());
        };
        if self.active_use_ids.contains(&target_id) {
            self.counts.use_cycle = self
                .counts
                .use_cycle
                .checked_add(1)
                .unwrap_or(self.counts.use_cycle);
            return Ok(());
        }
        if self.active_use_ids.len() >= MAX_USE_DEPTH
            || self.counts.use_expansions >= MAX_USE_EXPANSIONS
        {
            self.counts.use_capped = true;
            return Ok(());
        }
        let Some(&target_node_id) = self.id_map.get(target_id) else {
            self.counts.use_unresolved = self
                .counts
                .use_unresolved
                .checked_add(1)
                .unwrap_or(self.counts.use_unresolved);
            return Ok(());
        };
        let target_node = self.doc.get_node(target_node_id);
        let Some(target_node) = target_node else {
            self.counts.use_unresolved = self
                .counts
                .use_unresolved
                .checked_add(1)
                .unwrap_or(self.counts.use_unresolved);
            return Ok(());
        };

        self.counts.use_expansions = self
            .counts
            .use_expansions
            .checked_add(1)
            .unwrap_or(self.counts.use_expansions);

        let x = self.attr_length_or(node, "x", viewport.width, 0.0);
        let y = self.attr_length_or(node, "y", viewport.height, 0.0);
        let mut use_matrix = matrix.concat(Affine2::translate(x, y));
        let mut use_viewport = viewport;

        // If referencing a `<symbol>` with `viewBox`, apply symbol viewport scaling.
        if target_node.tag_name().name() == "symbol" {
            if let Some(vb) = target_node.attribute("viewBox").and_then(parse_view_box) {
                let w = self
                    .attr_length_opt(node, "width", viewport.width)
                    .unwrap_or(vb.width);
                let h = self
                    .attr_length_opt(node, "height", viewport.height)
                    .unwrap_or(vb.height);
                let aspect = target_node
                    .attribute("preserveAspectRatio")
                    .and_then(parse_preserve_aspect_ratio)
                    .unwrap_or_default();
                if let Some(sym_mat) = Affine2::from_view_box(0.0, 0.0, w, h, vb, aspect) {
                    use_matrix = use_matrix.concat(sym_mat);
                    use_viewport = ViewportSize {
                        width: Some(vb.width),
                        height: Some(vb.height),
                    };
                }
            }
        }

        self.active_use_ids.push(target_id);
        let next_depth = depth
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("SVG nesting depth overflow".into()))?;
        let use_frame = WalkFrame {
            matrix: use_matrix,
            viewport: use_viewport,
            style: use_style,
            depth: next_depth,
            from_use: true,
        };
        let result = self.walk_element(target_node, &use_frame, group);
        self.active_use_ids.pop();
        result
    }

    fn push_curve(
        &mut self,
        group: &mut SvgGroup,
        curve: LoweredCurve,
        appearance: ResolvedAppearance,
    ) -> Option<usize> {
        if self.total_curves >= MAX_LOWERED_CURVES {
            self.counts.work_capped = true;
            return None;
        }
        let index = group.curves.len();
        group.curves.push(curve);
        group.curve_styles.push(appearance);
        if let Some(next) = self.total_curves.checked_add(1) {
            self.total_curves = next;
        }
        Some(index)
    }

    fn emit_line(
        &mut self,
        matrix: Affine2,
        p0: [f64; 2],
        p1: [f64; 2],
        appearance: ResolvedAppearance,
        group: &mut SvgGroup,
    ) -> Option<LoopEdge> {
        let (Some(start), Some(end)) = (matrix.apply_point(p0), matrix.apply_point(p1)) else {
            self.counts.geometry_degenerate = self
                .counts
                .geometry_degenerate
                .checked_add(1)
                .unwrap_or(self.counts.geometry_degenerate);
            return None;
        };
        let len = (end[0] - start[0]).portable_hypot(end[1] - start[1]);
        if len <= MIN_CURVE_EXTENT {
            self.counts.geometry_degenerate = self
                .counts
                .geometry_degenerate
                .checked_add(1)
                .unwrap_or(self.counts.geometry_degenerate);
            return None;
        }
        let idx = self.push_curve(group, LoweredCurve::Line { start, end }, appearance)?;
        Some(LoopEdge {
            curve_index: idx,
            reversed: false,
        })
    }

    fn emit_conic(
        &mut self,
        matrix: Affine2,
        center: [f64; 2],
        radii: [f64; 2],
        arc: (f64, Option<(f64, f64)>),
        appearance: ResolvedAppearance,
        group: &mut SvgGroup,
    ) -> Option<LoopEdge> {
        let (x_rot_rad, arc_angles) = arc;
        match transform_conic(matrix, center, radii[0], radii[1], x_rot_rad, arc_angles) {
            TransformedConic::Circle { center, radius } => {
                let idx =
                    self.push_curve(group, LoweredCurve::Circle { center, radius }, appearance)?;
                Some(LoopEdge {
                    curve_index: idx,
                    reversed: false,
                })
            }
            TransformedConic::Arc {
                center,
                radius,
                start,
                end,
                reversed,
            } => {
                let idx = self.push_curve(
                    group,
                    LoweredCurve::Arc {
                        center,
                        radius,
                        start,
                        end,
                    },
                    appearance,
                )?;
                Some(LoopEdge {
                    curve_index: idx,
                    reversed,
                })
            }
            TransformedConic::Ellipse {
                center,
                major,
                radii,
                range,
                reversed,
            } => {
                let idx = self.push_curve(
                    group,
                    LoweredCurve::Ellipse {
                        center,
                        major,
                        radii,
                        range,
                    },
                    appearance,
                )?;
                Some(LoopEdge {
                    curve_index: idx,
                    reversed,
                })
            }
            TransformedConic::Line { start, end } => {
                let idx = self.push_curve(group, LoweredCurve::Line { start, end }, appearance)?;
                Some(LoopEdge {
                    curve_index: idx,
                    reversed: false,
                })
            }
            TransformedConic::Degenerate => {
                self.counts.geometry_degenerate = self
                    .counts
                    .geometry_degenerate
                    .checked_add(1)
                    .unwrap_or(self.counts.geometry_degenerate);
                None
            }
        }
    }

    fn lower_line(
        &mut self,
        node: Node<'a, 'doc>,
        matrix: Affine2,
        viewport: ViewportSize,
        appearance: ResolvedAppearance,
        group: &mut SvgGroup,
    ) {
        let x1 = self.attr_length_or(node, "x1", viewport.width, 0.0);
        let y1 = self.attr_length_or(node, "y1", viewport.height, 0.0);
        let x2 = self.attr_length_or(node, "x2", viewport.width, 0.0);
        let y2 = self.attr_length_or(node, "y2", viewport.height, 0.0);
        // discarded-value: open `<line>` does not emit a closed loop
        let _ = self.emit_line(matrix, [x1, y1], [x2, y2], appearance, group);
    }

    fn lower_rect(
        &mut self,
        node: Node<'a, 'doc>,
        matrix: Affine2,
        viewport: ViewportSize,
        appearance: ResolvedAppearance,
        fill_rule: crate::css::FillRule,
        group: &mut SvgGroup,
    ) {
        let x = self.attr_length_or(node, "x", viewport.width, 0.0);
        let y = self.attr_length_or(node, "y", viewport.height, 0.0);
        let Some(w) = self.attr_length_opt(node, "width", viewport.width) else {
            return;
        };
        let Some(h) = self.attr_length_opt(node, "height", viewport.height) else {
            return;
        };
        if w <= 0.0 || h <= 0.0 {
            self.counts.geometry_degenerate = self
                .counts
                .geometry_degenerate
                .checked_add(1)
                .unwrap_or(self.counts.geometry_degenerate);
            return;
        }
        let rx_attr = self.attr_length_opt(node, "rx", viewport.width);
        let ry_attr = self.attr_length_opt(node, "ry", viewport.height);
        let (mut rx, mut ry) = match (rx_attr, ry_attr) {
            (Some(rx), Some(ry)) => (rx, ry),
            (Some(rx), None) => (rx, rx),
            (None, Some(ry)) => (ry, ry),
            (None, None) => (0.0, 0.0),
        };
        if rx < 0.0 || ry < 0.0 {
            self.counts.attribute_malformed = self
                .counts
                .attribute_malformed
                .checked_add(1)
                .unwrap_or(self.counts.attribute_malformed);
            rx = rx.max(0.0);
            ry = ry.max(0.0);
        }
        rx = rx.min(0.5 * w);
        ry = ry.min(0.5 * h);

        let mut loop_edges = Vec::new();
        if rx <= MIN_CURVE_EXTENT || ry <= MIN_CURVE_EXTENT {
            let corners = [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
            for (start, end) in [
                (corners[0], corners[1]),
                (corners[1], corners[2]),
                (corners[2], corners[3]),
                (corners[3], corners[0]),
            ] {
                if let Some(edge) = self.emit_line(matrix, start, end, appearance, group) {
                    loop_edges.push(edge);
                }
            }
        } else {
            // Top straight edge
            if w - 2.0 * rx > MIN_CURVE_EXTENT {
                if let Some(edge) =
                    self.emit_line(matrix, [x + rx, y], [x + w - rx, y], appearance, group)
                {
                    loop_edges.push(edge);
                }
            }
            // Top-right corner
            if let Some(edge) = self.emit_conic(
                matrix,
                [x + w - rx, y + ry],
                [rx, ry],
                (0.0, Some((-FRAC_PI_2, FRAC_PI_2))),
                appearance,
                group,
            ) {
                loop_edges.push(edge);
            }
            // Right straight edge
            if h - 2.0 * ry > MIN_CURVE_EXTENT {
                if let Some(edge) = self.emit_line(
                    matrix,
                    [x + w, y + ry],
                    [x + w, y + h - ry],
                    appearance,
                    group,
                ) {
                    loop_edges.push(edge);
                }
            }
            // Bottom-right corner
            if let Some(edge) = self.emit_conic(
                matrix,
                [x + w - rx, y + h - ry],
                [rx, ry],
                (0.0, Some((0.0, FRAC_PI_2))),
                appearance,
                group,
            ) {
                loop_edges.push(edge);
            }
            // Bottom straight edge
            if w - 2.0 * rx > MIN_CURVE_EXTENT {
                if let Some(edge) = self.emit_line(
                    matrix,
                    [x + w - rx, y + h],
                    [x + rx, y + h],
                    appearance,
                    group,
                ) {
                    loop_edges.push(edge);
                }
            }
            // Bottom-left corner
            if let Some(edge) = self.emit_conic(
                matrix,
                [x + rx, y + h - ry],
                [rx, ry],
                (0.0, Some((FRAC_PI_2, FRAC_PI_2))),
                appearance,
                group,
            ) {
                loop_edges.push(edge);
            }
            // Left straight edge
            if h - 2.0 * ry > MIN_CURVE_EXTENT {
                if let Some(edge) =
                    self.emit_line(matrix, [x, y + h - ry], [x, y + ry], appearance, group)
                {
                    loop_edges.push(edge);
                }
            }
            // Top-left corner
            if let Some(edge) = self.emit_conic(
                matrix,
                [x + rx, y + ry],
                [rx, ry],
                (0.0, Some((PI, FRAC_PI_2))),
                appearance,
                group,
            ) {
                loop_edges.push(edge);
            }
        }

        if !loop_edges.is_empty() && matrix.is_invertible() {
            let start = group.loops.len();
            group.loops.push(make_loop(loop_edges));
            classify_and_orient_loops(&group.curves, &mut group.loops[start..], fill_rule);
        }
    }

    fn lower_circle(
        &mut self,
        node: Node<'a, 'doc>,
        matrix: Affine2,
        viewport: ViewportSize,
        appearance: ResolvedAppearance,
        fill_rule: crate::css::FillRule,
        group: &mut SvgGroup,
    ) {
        let cx = self.attr_length_or(node, "cx", viewport.width, 0.0);
        let cy = self.attr_length_or(node, "cy", viewport.height, 0.0);
        let Some(r) = self.attr_length_opt(node, "r", viewport.diagonal()) else {
            return;
        };
        if r <= 0.0 {
            self.counts.geometry_degenerate = self
                .counts
                .geometry_degenerate
                .checked_add(1)
                .unwrap_or(self.counts.geometry_degenerate);
            return;
        }
        if let Some(edge) =
            self.emit_conic(matrix, [cx, cy], [r, r], (0.0, None), appearance, group)
        {
            if matrix.is_invertible() {
                let start = group.loops.len();
                group.loops.push(make_loop(vec![edge]));
                classify_and_orient_loops(&group.curves, &mut group.loops[start..], fill_rule);
            }
        }
    }

    fn lower_ellipse(
        &mut self,
        node: Node<'a, 'doc>,
        matrix: Affine2,
        viewport: ViewportSize,
        appearance: ResolvedAppearance,
        fill_rule: crate::css::FillRule,
        group: &mut SvgGroup,
    ) {
        let cx = self.attr_length_or(node, "cx", viewport.width, 0.0);
        let cy = self.attr_length_or(node, "cy", viewport.height, 0.0);
        let Some(rx) = self.attr_length_opt(node, "rx", viewport.width) else {
            return;
        };
        let Some(ry) = self.attr_length_opt(node, "ry", viewport.height) else {
            return;
        };
        if rx <= 0.0 || ry <= 0.0 {
            self.counts.geometry_degenerate = self
                .counts
                .geometry_degenerate
                .checked_add(1)
                .unwrap_or(self.counts.geometry_degenerate);
            return;
        }
        if let Some(edge) =
            self.emit_conic(matrix, [cx, cy], [rx, ry], (0.0, None), appearance, group)
        {
            if matrix.is_invertible() {
                let start = group.loops.len();
                group.loops.push(make_loop(vec![edge]));
                classify_and_orient_loops(&group.curves, &mut group.loops[start..], fill_rule);
            }
        }
    }

    fn lower_poly(
        &mut self,
        node: Node<'a, 'doc>,
        matrix: Affine2,
        closed: bool,
        appearance: ResolvedAppearance,
        fill_rule: crate::css::FillRule,
        group: &mut SvgGroup,
    ) {
        let Some(raw) = node.attribute("points") else {
            return;
        };
        let (points, malformed, capped) = parse_points_list(raw, self.work);
        if malformed {
            self.counts.attribute_malformed = self
                .counts
                .attribute_malformed
                .checked_add(1)
                .unwrap_or(self.counts.attribute_malformed);
        }
        if capped {
            self.counts.work_capped = true;
        }
        if points.len() < 2 {
            return;
        }
        let mut loop_edges = Vec::new();
        for pair in points.windows(2) {
            if let Some(edge) = self.emit_line(matrix, pair[0], pair[1], appearance, group) {
                loop_edges.push(edge);
            }
        }
        if closed {
            if let (Some(&first), Some(&last)) = (points.first(), points.last()) {
                let d = (first[0] - last[0]).portable_hypot(first[1] - last[1]);
                if d > MIN_CURVE_EXTENT {
                    if let Some(edge) = self.emit_line(matrix, last, first, appearance, group) {
                        loop_edges.push(edge);
                    }
                }
            }
            if loop_edges.len() >= 2 && matrix.is_invertible() {
                let start = group.loops.len();
                group.loops.push(make_loop(loop_edges));
                classify_and_orient_loops(&group.curves, &mut group.loops[start..], fill_rule);
            }
        }
    }

    fn lower_path(
        &mut self,
        node: Node<'a, 'doc>,
        matrix: Affine2,
        appearance: ResolvedAppearance,
        fill_rule: crate::css::FillRule,
        group: &mut SvgGroup,
    ) {
        let Some(raw) = node.attribute("d") else {
            return;
        };
        let parsed = parse_path_data(raw, self.work);
        if parsed.malformed {
            self.counts.path_malformed = self
                .counts
                .path_malformed
                .checked_add(1)
                .unwrap_or(self.counts.path_malformed);
        }
        if parsed.capped {
            self.counts.work_capped = true;
        }

        let loop_start = group.loops.len();
        for subpath in parsed.subpaths {
            let mut loop_edges = Vec::new();
            for segment in subpath.segments {
                let edge = match segment {
                    PathSegment::Line { start, end } => {
                        self.emit_line(matrix, start, end, appearance, group)
                    }
                    PathSegment::Quadratic { p0, p1, p2 } => {
                        self.emit_quadratic(matrix, p0, p1, p2, appearance, group)
                    }
                    PathSegment::Cubic { p0, p1, p2, p3 } => {
                        self.emit_cubic(matrix, [p0, p1, p2, p3], appearance, group)
                    }
                    PathSegment::EllipticalArc {
                        center,
                        rx,
                        ry,
                        x_axis_rotation_rad,
                        theta1,
                        delta_theta,
                    } => self.emit_conic(
                        matrix,
                        center,
                        [rx, ry],
                        (x_axis_rotation_rad, Some((theta1, delta_theta))),
                        appearance,
                        group,
                    ),
                };
                if let Some(edge) = edge {
                    loop_edges.push(edge);
                }
            }
            if subpath.closed && !loop_edges.is_empty() && matrix.is_invertible() {
                group.loops.push(make_loop(loop_edges));
            }
        }
        if group.loops.len() > loop_start {
            classify_and_orient_loops(&group.curves, &mut group.loops[loop_start..], fill_rule);
        }
    }

    fn emit_quadratic(
        &mut self,
        matrix: Affine2,
        p0: [f64; 2],
        p1: [f64; 2],
        p2: [f64; 2],
        appearance: ResolvedAppearance,
        group: &mut SvgGroup,
    ) -> Option<LoopEdge> {
        let (Some(q0), Some(q1), Some(q2)) = (
            matrix.apply_point(p0),
            matrix.apply_point(p1),
            matrix.apply_point(p2),
        ) else {
            self.counts.geometry_degenerate = self
                .counts
                .geometry_degenerate
                .checked_add(1)
                .unwrap_or(self.counts.geometry_degenerate);
            return None;
        };
        let chord = (q1[0] - q0[0]).portable_hypot(q1[1] - q0[1])
            + (q2[0] - q1[0]).portable_hypot(q2[1] - q1[1]);
        if chord <= MIN_CURVE_EXTENT {
            self.counts.geometry_degenerate = self
                .counts
                .geometry_degenerate
                .checked_add(1)
                .unwrap_or(self.counts.geometry_degenerate);
            return None;
        }
        let idx = self.push_curve(
            group,
            LoweredCurve::QuadraticBezier {
                poles: [q0, q1, q2],
            },
            appearance,
        )?;
        Some(LoopEdge {
            curve_index: idx,
            reversed: false,
        })
    }

    fn emit_cubic(
        &mut self,
        matrix: Affine2,
        poles: [[f64; 2]; 4],
        appearance: ResolvedAppearance,
        group: &mut SvgGroup,
    ) -> Option<LoopEdge> {
        let [p0, p1, p2, p3] = poles;
        let (Some(q0), Some(q1), Some(q2), Some(q3)) = (
            matrix.apply_point(p0),
            matrix.apply_point(p1),
            matrix.apply_point(p2),
            matrix.apply_point(p3),
        ) else {
            self.counts.geometry_degenerate = self
                .counts
                .geometry_degenerate
                .checked_add(1)
                .unwrap_or(self.counts.geometry_degenerate);
            return None;
        };
        let chord = (q1[0] - q0[0]).portable_hypot(q1[1] - q0[1])
            + (q2[0] - q1[0]).portable_hypot(q2[1] - q1[1])
            + (q3[0] - q2[0]).portable_hypot(q3[1] - q2[1]);
        if chord <= MIN_CURVE_EXTENT {
            self.counts.geometry_degenerate = self
                .counts
                .geometry_degenerate
                .checked_add(1)
                .unwrap_or(self.counts.geometry_degenerate);
            return None;
        }
        let idx = self.push_curve(
            group,
            LoweredCurve::CubicBezier {
                poles: [q0, q1, q2, q3],
            },
            appearance,
        )?;
        Some(LoopEdge {
            curve_index: idx,
            reversed: false,
        })
    }

    fn attr_length_opt(
        &mut self,
        node: Node<'a, 'doc>,
        name: &str,
        percent_basis: Option<f64>,
    ) -> Option<f64> {
        let raw = node.attribute(name)?;
        let Some(len) = parse_length(raw) else {
            self.counts.attribute_malformed = self
                .counts
                .attribute_malformed
                .checked_add(1)
                .unwrap_or(self.counts.attribute_malformed);
            return None;
        };
        match len.to_user_units(percent_basis) {
            Ok(val) => Some(val),
            Err(LengthResolveError::UnresolvedUnit) => {
                self.counts.unit_unresolved = self
                    .counts
                    .unit_unresolved
                    .checked_add(1)
                    .unwrap_or(self.counts.unit_unresolved);
                None
            }
            Err(LengthResolveError::NonFinite) => {
                self.counts.attribute_malformed = self
                    .counts
                    .attribute_malformed
                    .checked_add(1)
                    .unwrap_or(self.counts.attribute_malformed);
                None
            }
        }
    }

    fn attr_length_or(
        &mut self,
        node: Node<'a, 'doc>,
        name: &str,
        percent_basis: Option<f64>,
        default: f64,
    ) -> f64 {
        self.attr_length_opt(node, name, percent_basis)
            .unwrap_or(default)
    }
}

/// Converts aggregated [`LossCounts`] + metadata flags into structured [`LossNote`]s.
pub(crate) fn collect_losses(
    parsed: &ParsedSvg,
    version_unknown: bool,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let mut losses = Vec::new();
    let c = &parsed.counts;

    if version_unknown {
        let raw = parsed.metadata.version_attr.as_deref().unwrap_or("unknown");
        losses.push(SvgLossCode::VersionUnknown.note(format!(
            "SVG version `{raw}` is not a recognized W3C SVG edition; decoded under SVG 2.0 grammar"
        )));
    }
    if parsed.metadata.units_assumed_px {
        losses.push(SvgLossCode::UnitsAssumed.note(
            "unitless or pixel SVG coordinates converted to millimeters using W3C CSS 96 DPI (25.4/96 mm/px)",
        ));
    }
    if c.unit_unresolved > 0 {
        losses.push(SvgLossCode::UnitUnresolved.note(format!(
            "{} relative or viewport-dependent length attribute(s) could not be resolved to physical millimeters",
            c.unit_unresolved
        )));
    }
    if c.transform_malformed > 0 {
        losses.push(SvgLossCode::TransformMalformed.note(format!(
            "{} malformed SVG `transform` attribute(s) ignored",
            c.transform_malformed
        )));
    }
    if c.path_malformed > 0 {
        losses.push(SvgLossCode::PathMalformed.note(format!(
            "{} `<path d=\"...\">` attribute(s) contained malformed syntax; valid prefix retained",
            c.path_malformed
        )));
    }
    if c.attribute_malformed > 0 {
        losses.push(SvgLossCode::AttributeMalformed.note(format!(
            "{} malformed numeric, `points`, or `viewBox` attribute(s) encountered",
            c.attribute_malformed
        )));
    }
    if c.geometry_degenerate > 0 {
        losses.push(SvgLossCode::GeometryDegenerate.note(format!(
            "{} zero-length, zero-radius, or singular-transformed curve(s) omitted",
            c.geometry_degenerate
        )));
    }
    if c.use_cycle > 0 {
        losses.push(SvgLossCode::UseCycleDetected.note(format!(
            "{} cyclic `<use>` reference(s) detected and stopped",
            c.use_cycle
        )));
    }
    if c.use_unresolved > 0 {
        losses.push(SvgLossCode::UseUnresolved.note(format!(
            "{} `<use>` element(s) referenced an undefined fragment `#id`",
            c.use_unresolved
        )));
    }
    if c.use_external > 0 {
        losses.push(SvgLossCode::UseExternalRef.note(format!(
            "{} `<use>` element(s) referenced an external URI outside this SVG document",
            c.use_external
        )));
    }
    if c.use_capped {
        losses.push(SvgLossCode::UseExpansionCapped.note(format!(
            "`<use>` expansion stopped at depth {MAX_USE_DEPTH} or expansion budget {MAX_USE_EXPANSIONS}"
        )));
    }
    if c.work_capped {
        losses.push(
            SvgLossCode::WorkCapped
                .note("SVG traversal or curve extraction stopped at the decode work ceiling"),
        );
    }
    if c.style_count > 0 {
        losses.push(SvgLossCode::StyleNotTransferred.note(format!(
            "{} unprojected CSS `<style>` rule, property, or unrecognized color occurrence(s) not transferred",
            c.style_count
        )));
    }
    if c.paint_server_count > 0 {
        losses.push(SvgLossCode::PaintServerNotTransferred.note(format!(
            "{} gradient, pattern, or paint-server definition(s) not transferred",
            c.paint_server_count
        )));
    }
    if c.filter_count > 0 {
        losses.push(SvgLossCode::FilterNotTransferred.note(format!(
            "{} filter, clipPath, mask, or marker definition/reference(s) not transferred",
            c.filter_count
        )));
    }
    if c.text_count > 0 {
        losses.push(SvgLossCode::TextNotTransferred.note(format!(
            "{} `<textPath>` element(s) not transferred as vector geometry or sketch text",
            c.text_count
        )));
    }
    if c.image_count > 0 {
        losses.push(SvgLossCode::ImageNotTransferred.note(format!(
            "{} raster `<image>` or `<foreignObject>` element(s) not transferred",
            c.image_count
        )));
    }
    if c.script_count > 0 {
        losses.push(SvgLossCode::ScriptNotTransferred.note(format!(
            "{} `<script>`, animation, or event-handler construct(s) ignored",
            c.script_count
        )));
    }
    if c.duplicate_ids > 0 {
        losses.push(SvgLossCode::SyntaxNoncanonical.note(format!(
            "{} duplicate element `id` attribute(s) ignored; first definition retained",
            c.duplicate_ids
        )));
    }
    losses
}

fn fold_style_diagnostics(diags: &StyleDiagnostics, counts: &mut LossCounts) {
    let style_losses = diags
        .unprojected_props
        .checked_add(diags.unknown_colors)
        .and_then(|v| v.checked_add(diags.unsupported_css))
        .and_then(|v| v.checked_add(usize::from(diags.style_capped)))
        .unwrap_or(diags.unprojected_props);
    counts.style_count = counts
        .style_count
        .checked_add(style_losses)
        .unwrap_or(counts.style_count);
    counts.paint_server_count = counts
        .paint_server_count
        .checked_add(diags.paint_servers)
        .unwrap_or(counts.paint_server_count);
}

fn is_layer_group(node: Node<'_, '_>) -> bool {
    node.attribute((INKSCAPE_NS, "groupmode"))
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("layer"))
        || node.attribute((INKSCAPE_NS, "label")).is_some()
        || node.attribute("id").is_some()
        || node.attribute((XML_NS, "id")).is_some()
}

fn element_label(node: Node<'_, '_>) -> Option<String> {
    node.attribute((INKSCAPE_NS, "label"))
        .or_else(|| node.attribute("id"))
        .or_else(|| node.attribute((XML_NS, "id")))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// Skips UTF-8 BOM, whitespace, XML declarations/PIs, comments, and DOCTYPE.
/// Returns `(remaining_bytes, saw_svg_doctype)`.
fn skip_xml_prologue(mut bytes: &[u8]) -> Option<(&[u8], bool)> {
    bytes = bytes.strip_prefix(UTF8_BOM).unwrap_or(bytes);
    let mut saw_svg_doctype = false;
    for _ in 0..MAX_PROLOGUE_SKIP {
        bytes = trim_ascii_start(bytes);
        if let Some(after) = bytes.strip_prefix(b"<?") {
            let end = find_subslice(after, b"?>")?;
            bytes = after.get(end.checked_add(2)?..)?;
            continue;
        }
        if let Some(after) = bytes.strip_prefix(b"<!--") {
            let end = find_subslice(after, b"-->")?;
            bytes = after.get(end.checked_add(3)?..)?;
            continue;
        }
        if bytes.len() >= 9 && bytes[..9].eq_ignore_ascii_case(b"<!DOCTYPE") {
            let (doctype_body, rest) = skip_doctype(bytes)?;
            if contains_subslice(doctype_body, b"DTD SVG")
                || contains_subslice(doctype_body, b"svg11.dtd")
                || contains_subslice(doctype_body, b"svg10.dtd")
            {
                saw_svg_doctype = true;
            }
            bytes = rest;
            continue;
        }
        return Some((bytes, saw_svg_doctype));
    }
    None
}

fn skip_doctype(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut i = 9usize;
    let mut bracket_depth = 0usize;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => quote = Some(b),
                b'[' => bracket_depth = bracket_depth.checked_add(1)?,
                b']' if bracket_depth > 0 => bracket_depth = bracket_depth.checked_sub(1)?,
                b'>' if bracket_depth == 0 => {
                    let body = bytes.get(..=i)?;
                    let rest = bytes.get(i.checked_add(1)?..)?;
                    return Some((body, rest));
                }
                _ => {}
            }
        }
        i = i.checked_add(1)?;
    }
    None
}

fn extract_doctype(text: &str) -> Option<String> {
    let mut bytes = text.as_bytes();
    for _ in 0..MAX_PROLOGUE_SKIP {
        bytes = trim_ascii_start(bytes);
        if let Some(after) = bytes.strip_prefix(b"<?") {
            let end = find_subslice(after, b"?>")?;
            bytes = after.get(end.checked_add(2)?..)?;
            continue;
        }
        if let Some(after) = bytes.strip_prefix(b"<!--") {
            let end = find_subslice(after, b"-->")?;
            bytes = after.get(end.checked_add(3)?..)?;
            continue;
        }
        if bytes.len() >= 9 && bytes[..9].eq_ignore_ascii_case(b"<!DOCTYPE") {
            let (body, _) = skip_doctype(bytes)?;
            let s = std::str::from_utf8(body).ok()?.trim();
            let truncated: String = s
                .chars()
                .take(MAX_DOCTYPE_BYTES)
                .map(|ch| if is_svg_whitespace(ch) { ' ' } else { ch })
                .collect();
            return Some(truncated);
        }
        break;
    }
    None
}

/// Matches `<svg` or `<prefix:svg` followed by `>`, `/`, or ASCII whitespace.
/// Returns `(optional_prefix, remaining_after_tag_name)`.
fn match_svg_opening_tag(bytes: &[u8]) -> Option<(Option<&[u8]>, &[u8])> {
    let rest = bytes.strip_prefix(b"<")?;
    let name_end = rest
        .iter()
        .position(|&b| matches!(b, b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n'))?;
    let name = rest.get(..name_end)?;
    let tail = rest.get(name_end..)?;
    if name == b"svg" {
        return Some((None, tail));
    }
    let colon = name.iter().position(|&b| b == b':')?;
    let prefix = name.get(..colon)?;
    let local = name.get(colon.checked_add(1)?..)?;
    if local == b"svg" && is_valid_ncname(prefix) {
        Some((Some(prefix), tail))
    } else {
        None
    }
}

fn is_valid_ncname(bytes: &[u8]) -> bool {
    let Some((&first, rest)) = bytes.split_first() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    rest.iter()
        .all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

/// Scans opening-tag attributes for `xmlns="..."` (when `prefix` is `None`) or
/// `xmlns:<prefix>="..."` (when `prefix` is `Some`).
fn extract_xmlns_for_prefix<'a>(mut attrs: &'a [u8], prefix: Option<&[u8]>) -> Option<&'a [u8]> {
    while !attrs.is_empty() {
        attrs = trim_ascii_start(attrs);
        if attrs.is_empty() || attrs[0] == b'/' || attrs[0] == b'>' {
            break;
        }
        let name_end = attrs
            .iter()
            .position(|&b| b == b'=' || b.is_ascii_whitespace() || b == b'/' || b == b'>')
            .unwrap_or(attrs.len());
        let name = attrs.get(..name_end)?;
        attrs = trim_ascii_start(attrs.get(name_end..)?);
        let Some(after_eq) = attrs.strip_prefix(b"=") else {
            // Skip malformed token without '='.
            let next_space = attrs
                .iter()
                .position(u8::is_ascii_whitespace)
                .unwrap_or(attrs.len());
            attrs = attrs.get(next_space..).unwrap_or(&[]);
            continue;
        };
        attrs = trim_ascii_start(after_eq);
        let Some((&quote, after_quote)) = attrs.split_first() else {
            break;
        };
        if quote != b'"' && quote != b'\'' {
            break;
        }
        let val_end = after_quote.iter().position(|&b| b == quote)?;
        let value = after_quote.get(..val_end)?;
        attrs = after_quote.get(val_end.checked_add(1)?..).unwrap_or(&[]);

        let matches_target = match prefix {
            None => name == b"xmlns",
            Some(p) => name
                .strip_prefix(b"xmlns:")
                .is_some_and(|declared| declared == p),
        };
        if matches_target {
            return Some(value);
        }
    }
    None
}

fn trim_ascii_start(mut bytes: &[u8]) -> &[u8] {
    while let Some((&first, rest)) = bytes.split_first() {
        if first.is_ascii_whitespace() {
            bytes = rest;
        } else {
            break;
        }
    }
    bytes
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    find_subslice(haystack, needle).is_some()
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::codec::Confidence;

    use super::detect;

    fn detect_bytes(data: &[u8]) -> Confidence {
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(data, &arena, &DecodePolicy::default()).expect("ctx");
        let res = detect(root);
        ctx.finish_session().expect("finish");
        res
    }

    #[test]
    fn detects_svg_variants_and_rejects_non_svg_xml() {
        assert_eq!(
            detect_bytes(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"),
            Confidence::High
        );
        assert_eq!(
            detect_bytes(
                b"\xef\xbb\xbf<?xml version=\"1.0\"?>\n<!-- comment -->\n<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd\">\n<svg width=\"10mm\" height=\"10mm\"/>"
            ),
            Confidence::High
        );
        assert_eq!(
            detect_bytes(b"<svg:svg xmlns:svg=\"http://www.w3.org/2000/svg\"/>"),
            Confidence::High
        );
        assert_eq!(
            detect_bytes(b"<svg width=\"100\" height=\"100\"></svg>"),
            Confidence::Medium
        );

        // Non-SVG XML documents must be rejected cleanly.
        for foreign in [
            b"<?xml version=\"1.0\"?><Model_3dxml xmlns=\"http://www.3ds.com/xsd/3DXML\"/>"
                .as_slice(),
            b"<?xml version=\"1.0\"?><QIFDocument xmlns=\"http://qifstandards.org/xsd/qif3\"/>",
            b"<?xml version=\"1.0\"?><EDMDDataSet/>",
            b"<?xml version=\"1.0\"?><uos xmlns=\"http://www.iso.org/iso/10303/28/2\"/>",
            b"<?xml version=\"1.0\"?><ifcXML/>",
            b"<!DOCTYPE html><html><body><svg></svg></body></html>",
            b"<svg xmlns=\"http://example.com/not-svg\"/>",
            b"<svg:svg xmlns:svg=\"http://example.com/not-svg\"/>",
            b"<svg_other/>",
            b"{\"format\":\"cadir\"}",
            b"ISO-10303-21;\nHEADER;",
        ] {
            assert_eq!(
                detect_bytes(foreign),
                Confidence::No,
                "should reject: {}",
                String::from_utf8_lossy(foreign)
            );
        }
    }
}
