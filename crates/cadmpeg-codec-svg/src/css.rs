// SPDX-License-Identifier: Apache-2.0
//! Bounded W3C CSS `<style>` cascade, compact color parsing, and SVG
//! presentation-property resolution.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::WorkBudget;
use roxmltree::{Document, Node};

use crate::units::is_svg_whitespace;

/// Maximum UTF-8 bytes accepted from a single `<style>` block.
// resource-cap: MAX_STYLE_BYTES = 2
const MAX_STYLE_BYTES: usize = 65_536;

/// Maximum total CSS rules parsed across one SVG document.
// resource-cap: MAX_CSS_RULES = 2
const MAX_CSS_RULES: usize = 4_096;

/// Maximum comma-separated selectors accepted on one CSS rule.
// resource-cap: MAX_CSS_SELECTORS_PER_RULE = 1
const MAX_CSS_SELECTORS_PER_RULE: usize = 64;

/// Maximum declarations accepted inside one CSS rule or inline `style` attribute.
// resource-cap: MAX_CSS_DECLS_PER_RULE = 1
const MAX_CSS_DECLS_PER_RULE: usize = 128;

/// Maximum nesting depth when skipping unsupported `@` at-rules.
// resource-cap: MAX_CSS_NESTING_DEPTH = 1
const MAX_CSS_NESTING_DEPTH: usize = 16;

/// Maximum UTF-8 bytes accepted from an inline `style="..."` attribute.
// resource-cap: MAX_STYLE_ATTR_BYTES = 1
const MAX_STYLE_ATTR_BYTES: usize = 8_192;

/// Maximum CSS classes matched on one compound selector.
// resource-cap: MAX_SELECTOR_CLASSES = 1
const MAX_SELECTOR_CLASSES: usize = 16;

/// Maximum attribute selectors matched on one compound selector.
// resource-cap: MAX_SELECTOR_ATTRS = 1
const MAX_SELECTOR_ATTRS: usize = 16;

/// Maximum compound selectors chained in one complex selector.
// resource-cap: MAX_SELECTOR_DEPTH = 1
const MAX_SELECTOR_DEPTH: usize = 32;

/// Maximum ancestor elements walked while matching a descendant combinator.
// resource-cap: MAX_SELECTOR_ANCESTORS = 1
const MAX_SELECTOR_ANCESTORS: usize = 128;

/// Maximum backtracking steps allowed when matching one complex selector.
// resource-cap: MAX_SELECTOR_MATCH_STEPS = 1
const MAX_SELECTOR_MATCH_STEPS: usize = 256;

/// W3C SVG namespace URI.
const SVG_NS: &str = "http://www.w3.org/2000/svg";
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";

/// 8-bit RGBA color value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Rgba {
    pub(crate) r: u8,
    pub(crate) g: u8,
    pub(crate) b: u8,
    pub(crate) a: u8,
}

impl Rgba {
    pub(crate) const BLACK: Self = Self {
        r: 0,
        g: 0,
        b: 0,
        a: 255,
    };

    /// Multiplies this color's alpha channel by `factor` (clamped to `[0.0, 1.0]`).
    pub(crate) fn with_opacity(self, factor: f64) -> Self {
        let clamped = if factor.is_finite() {
            factor.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let a = clamp_to_u8(f64::from(self.a) * clamped);
        Self { a, ..self }
    }
}

/// Parsed SVG paint value for `fill` or `stroke`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Paint {
    None,
    Color(Rgba),
    CurrentColor,
    Server,
    Unknown,
}

/// SVG `fill-rule` property.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum FillRule {
    #[default]
    NonZero,
    EvenOdd,
}

/// SVG `text-anchor` property.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum TextAnchor {
    #[default]
    Start,
    Middle,
    End,
}

/// SVG `display` property (simplified to rendered vs suppressed).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum DisplayMode {
    #[default]
    Inline,
    None,
}

/// SVG `visibility` property.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum VisibilityMode {
    #[default]
    Visible,
    Hidden,
}

/// Compact appearance payload attached to lowered geometry and text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ResolvedAppearance {
    pub(crate) color: Option<Rgba>,
    pub(crate) visible: bool,
}

impl Default for ResolvedAppearance {
    fn default() -> Self {
        Self {
            color: None,
            visible: true,
        }
    }
}

/// Inherited and element-level SVG styling state after CSS cascade resolution.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ResolvedStyle {
    pub(crate) fill: Paint,
    pub(crate) stroke: Paint,
    pub(crate) color: Rgba,
    pub(crate) fill_opacity: f64,
    pub(crate) stroke_opacity: f64,
    pub(crate) effective_opacity: f64,
    pub(crate) fill_rule: FillRule,
    pub(crate) display: DisplayMode,
    pub(crate) visibility: VisibilityMode,
    pub(crate) font_family: Option<String>,
    pub(crate) font_size: Option<String>,
    pub(crate) text_anchor: TextAnchor,
}

impl Default for ResolvedStyle {
    fn default() -> Self {
        Self {
            fill: Paint::Color(Rgba::BLACK),
            stroke: Paint::None,
            color: Rgba::BLACK,
            fill_opacity: 1.0,
            stroke_opacity: 1.0,
            effective_opacity: 1.0,
            fill_rule: FillRule::NonZero,
            display: DisplayMode::Inline,
            visibility: VisibilityMode::Visible,
            font_family: None,
            font_size: None,
            text_anchor: TextAnchor::Start,
        }
    }
}

impl ResolvedStyle {
    /// Resolves the primary CADIR appearance color (preferring explicit stroke,
    /// falling back to explicit fill) combined with effective opacity.
    pub(crate) fn to_appearance(&self) -> ResolvedAppearance {
        let stroke_rgba = match self.stroke {
            Paint::Color(c) => Some(c.with_opacity(self.effective_opacity * self.stroke_opacity)),
            Paint::CurrentColor => Some(
                self.color
                    .with_opacity(self.effective_opacity * self.stroke_opacity),
            ),
            Paint::None | Paint::Server | Paint::Unknown => None,
        };
        let fill_rgba = match self.fill {
            Paint::Color(c) => Some(c.with_opacity(self.effective_opacity * self.fill_opacity)),
            Paint::CurrentColor => Some(
                self.color
                    .with_opacity(self.effective_opacity * self.fill_opacity),
            ),
            Paint::None | Paint::Server | Paint::Unknown => None,
        };
        let color = stroke_rgba.or(fill_rgba);
        let visible =
            self.display != DisplayMode::None && self.visibility == VisibilityMode::Visible;
        ResolvedAppearance { color, visible }
    }
}

/// CSS selector specificity `(id_count, class_and_attr_count, tag_count)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Specificity(usize, usize, usize);

/// Combinator linking a compound selector to its ancestor compound selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Combinator {
    None,
    Descendant,
    Child,
}

/// Attribute match operator supported in `[attr...]`.
#[derive(Debug, Clone, PartialEq, Eq)]
enum AttrMatcher {
    Exists,
    Equals(String),
    Includes(String),
}

/// One CSS attribute selector (`[attr]`, `[attr="val"]`, `[attr~="val"]`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct AttrSelector {
    name: String,
    matcher: AttrMatcher,
}

impl AttrSelector {
    fn matches(&self, node: Node<'_, '_>) -> bool {
        let actual = if self.name == "xml:id" {
            node.attribute((XML_NS, "id"))
        } else {
            node.attribute(self.name.as_str())
        };
        match &self.matcher {
            AttrMatcher::Exists => actual.is_some(),
            AttrMatcher::Equals(expected) => actual == Some(expected.as_str()),
            AttrMatcher::Includes(word) => {
                if word.is_empty() || word.chars().any(is_svg_whitespace) {
                    return false;
                }
                actual.is_some_and(|val| val.split(is_svg_whitespace).any(|tok| tok == word))
            }
        }
    }
}

/// One compound CSS selector supporting tag, `*`, `.class`, `#id`, and `[attr...]`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct CompoundSelector {
    tag: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
    attrs: Vec<AttrSelector>,
    universal: bool,
}

impl CompoundSelector {
    fn specificity(&self) -> Specificity {
        let id_count = usize::from(self.id.is_some());
        let class_attr_count = self
            .classes
            .len()
            .checked_add(self.attrs.len())
            .unwrap_or(self.classes.len());
        let tag_count = usize::from(self.tag.is_some());
        Specificity(id_count, class_attr_count, tag_count)
    }

    fn matches(&self, node: Node<'_, '_>) -> bool {
        if !self.universal
            && self.tag.is_none()
            && self.id.is_none()
            && self.classes.is_empty()
            && self.attrs.is_empty()
        {
            return false;
        }
        if let Some(tag) = &self.tag {
            if !node.tag_name().name().eq_ignore_ascii_case(tag) {
                return false;
            }
        }
        if let Some(id) = &self.id {
            let node_id = node
                .attribute("id")
                .or_else(|| node.attribute((XML_NS, "id")))
                .map(str::trim);
            if node_id != Some(id.as_str()) {
                return false;
            }
        }
        if !self.classes.is_empty() {
            let node_classes = node.attribute("class").unwrap_or("");
            for required in &self.classes {
                let found = node_classes
                    .split(is_svg_whitespace)
                    .any(|token| token == required.as_str());
                if !found {
                    return false;
                }
            }
        }
        for attr in &self.attrs {
            if !attr.matches(node) {
                return false;
            }
        }
        true
    }
}

/// Complex CSS selector supporting descendant (`A B`) and direct-child (`A > B`)
/// combinators over [`CompoundSelector`] parts.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ComplexSelector {
    parts: Vec<(Combinator, CompoundSelector)>,
}

impl ComplexSelector {
    fn specificity(&self) -> Specificity {
        let mut ids = 0usize;
        let mut classes_attrs = 0usize;
        let mut tags = 0usize;
        for (_, part) in &self.parts {
            let s = part.specificity();
            ids = ids.checked_add(s.0).unwrap_or(ids);
            classes_attrs = classes_attrs.checked_add(s.1).unwrap_or(classes_attrs);
            tags = tags.checked_add(s.2).unwrap_or(tags);
        }
        Specificity(ids, classes_attrs, tags)
    }

    fn matches(&self, node: Node<'_, '_>) -> bool {
        let Some(last_idx) = self.parts.len().checked_sub(1) else {
            return false;
        };
        let mut steps = 0usize;
        match_complex_from(&self.parts, last_idx, node, &mut steps)
    }
}

fn match_complex_from(
    parts: &[(Combinator, CompoundSelector)],
    idx: usize,
    node: Node<'_, '_>,
    steps: &mut usize,
) -> bool {
    if *steps >= MAX_SELECTOR_MATCH_STEPS {
        return false;
    }
    *steps = steps.checked_add(1).unwrap_or(*steps);
    let Some((combinator, compound)) = parts.get(idx) else {
        return false;
    };
    if !compound.matches(node) {
        return false;
    }
    if idx == 0 {
        return true;
    }
    let Some(prev_idx) = idx.checked_sub(1) else {
        return false;
    };
    match combinator {
        Combinator::Child => {
            let Some(parent) = node.parent_element() else {
                return false;
            };
            match_complex_from(parts, prev_idx, parent, steps)
        }
        Combinator::Descendant => {
            let mut walked = 0usize;
            let mut cursor = node.parent_element();
            while let Some(ancestor) = cursor {
                if walked >= MAX_SELECTOR_ANCESTORS || *steps >= MAX_SELECTOR_MATCH_STEPS {
                    return false;
                }
                walked = walked.checked_add(1).unwrap_or(walked);
                if match_complex_from(parts, prev_idx, ancestor, steps) {
                    return true;
                }
                cursor = ancestor.parent_element();
            }
            false
        }
        Combinator::None => false,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Declaration {
    property: String,
    value: String,
    important: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CssRule {
    selector: ComplexSelector,
    specificity: Specificity,
    source_order: usize,
    declarations: Vec<Declaration>,
}

/// Diagnostic counters reported while parsing `<style>` sheets and applying declarations.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StyleDiagnostics {
    pub(crate) unprojected_props: usize,
    pub(crate) unknown_colors: usize,
    pub(crate) paint_servers: usize,
    pub(crate) unsupported_css: usize,
    pub(crate) style_capped: bool,
}

/// Parsed document stylesheet collection ordered by source appearance.
#[derive(Debug, Default, Clone)]
pub(crate) struct Stylesheet {
    rules: Vec<CssRule>,
    next_order: usize,
    pub(crate) diagnostics: StyleDiagnostics,
}

const PRESENTATION_ATTRS: &[&str] = &[
    "color",
    "fill",
    "stroke",
    "stroke-width",
    "stroke-dasharray",
    "stroke-dashoffset",
    "stroke-linecap",
    "stroke-linejoin",
    "opacity",
    "fill-opacity",
    "stroke-opacity",
    "fill-rule",
    "display",
    "visibility",
    "font-family",
    "font-size",
    "text-anchor",
];

impl Stylesheet {
    /// Collects and parses every `<style>` element in `doc` under `work` and
    /// explicit resource caps.
    pub(crate) fn from_document(doc: &Document<'_>, work: &WorkBudget) -> Self {
        let mut sheet = Self::default();
        for node in doc.descendants() {
            if !node.is_element() {
                continue;
            }
            if !work.charge() {
                sheet.diagnostics.style_capped = true;
                break;
            }
            if let Some(ns) = node.tag_name().namespace() {
                if !ns.is_empty() && ns != SVG_NS {
                    continue;
                }
            }
            if node.tag_name().name() != "style" {
                continue;
            }
            let mut css = String::new();
            let mut truncated = false;
            for child in node.children() {
                if let Some(text) = child.text() {
                    if css
                        .len()
                        .checked_add(text.len())
                        .is_none_or(|n| n > MAX_STYLE_BYTES)
                    {
                        if let Some(remaining) = MAX_STYLE_BYTES.checked_sub(css.len()) {
                            let mut end = remaining;
                            while end > 0 && !text.is_char_boundary(end) {
                                let Some(prev) = end.checked_sub(1) else {
                                    break;
                                };
                                end = prev;
                            }
                            if let Some(prefix) = text.get(..end) {
                                css.push_str(prefix);
                            }
                        }
                        truncated = true;
                        break;
                    }
                    css.push_str(text);
                }
            }
            if truncated {
                sheet.diagnostics.style_capped = true;
                sheet.bump_unsupported();
            }
            sheet.parse_css(&css, work);
            if sheet.rules.len() >= MAX_CSS_RULES {
                sheet.diagnostics.style_capped = true;
                break;
            }
        }
        sheet
    }

    fn parse_css(&mut self, raw: &str, work: &WorkBudget) {
        let cleaned = strip_css_comments(raw, &mut self.diagnostics);
        let bytes = cleaned.as_bytes();
        let mut pos = 0usize;

        while pos < bytes.len() {
            if !work.charge() || self.rules.len() >= MAX_CSS_RULES {
                self.diagnostics.style_capped = true;
                break;
            }
            pos = skip_ws(bytes, pos);
            if pos >= bytes.len() {
                break;
            }

            // Skip unsupported `@` at-rules safely.
            if bytes.get(pos) == Some(&b'@') {
                self.bump_unsupported();
                pos = skip_at_rule(bytes, pos, &mut self.diagnostics);
                continue;
            }

            // Find opening `{` for this rule block.
            let Some(open_rel) = find_byte_from(bytes, pos, b'{') else {
                // Stray non-whitespace trailing tokens.
                self.bump_unsupported();
                break;
            };
            let open_idx = open_rel;
            let Some(close_idx) = find_matching_brace(bytes, open_idx) else {
                self.bump_unsupported();
                break;
            };

            let selector_str = cleaned.get(pos..open_idx).unwrap_or("").trim();
            let body_start = open_idx.checked_add(1).unwrap_or(bytes.len());
            let body_str = cleaned.get(body_start..close_idx).unwrap_or("");
            pos = close_idx.checked_add(1).unwrap_or(bytes.len());

            if selector_str.is_empty() {
                continue;
            }
            let declarations = parse_declaration_block(body_str, &mut self.diagnostics);
            if declarations.is_empty() {
                continue;
            }

            let mut sel_count = 0usize;
            for part in split_selector_list(selector_str) {
                if sel_count >= MAX_CSS_SELECTORS_PER_RULE || self.rules.len() >= MAX_CSS_RULES {
                    self.diagnostics.style_capped = true;
                    break;
                }
                sel_count = sel_count.checked_add(1).unwrap_or(sel_count);
                let Some(selector) = parse_complex_selector(part) else {
                    self.bump_unsupported();
                    continue;
                };
                let specificity = selector.specificity();
                let source_order = self.next_order;
                self.next_order = self.next_order.checked_add(1).unwrap_or(self.next_order);
                self.rules.push(CssRule {
                    selector,
                    specificity,
                    source_order,
                    declarations: declarations.clone(),
                });
            }
        }
    }

    /// Resolves the cascaded [`ResolvedStyle`] for `node`, inheriting from `parent`.
    ///
    /// Cascade order (lowest to highest priority):
    /// 1. Inherited properties from `parent` (note: `display` and `opacity`
    ///    are not directly inherited; `effective_opacity` multiplies down)
    /// 2. Presentation attributes on `node`
    /// 3. Matching `<style>` rules ordered by `(specificity, source_order)`
    /// 4. Inline `style="..."` declarations
    ///
    /// Within CSS declarations (layers 3 and 4), `!important` declarations
    /// outrank normal declarations (`inline !important` > `<style> !important`
    /// > `inline normal` > `<style> normal` > presentation attributes > inherited).
    pub(crate) fn resolve(
        &self,
        node: Node<'_, '_>,
        parent: &ResolvedStyle,
        diagnostics: &mut StyleDiagnostics,
    ) -> ResolvedStyle {
        // (important, origin, specificity, source_order)
        // origin: 0 = presentation attr, 1 = <style> rule, 2 = inline style
        type Priority = (bool, u8, Specificity, usize);

        let mut style = ResolvedStyle {
            fill: parent.fill,
            stroke: parent.stroke,
            color: parent.color,
            fill_opacity: parent.fill_opacity,
            stroke_opacity: parent.stroke_opacity,
            effective_opacity: parent.effective_opacity,
            fill_rule: parent.fill_rule,
            display: DisplayMode::Inline,
            visibility: parent.visibility,
            font_family: parent.font_family.clone(),
            font_size: parent.font_size.clone(),
            text_anchor: parent.text_anchor,
        };

        // Gather all candidate declarations with a total priority key.
        let mut candidates: Vec<(Priority, String, String)> = Vec::new();
        let mut local_order = 0usize;

        // Layer 2: presentation attributes.
        for &attr_name in PRESENTATION_ATTRS {
            if let Some(raw_val) = node.attribute(attr_name) {
                let order = local_order;
                local_order = local_order.checked_add(1).unwrap_or(local_order);
                candidates.push((
                    (false, 0, Specificity(0, 0, 0), order),
                    attr_name.to_owned(),
                    raw_val.trim().to_owned(),
                ));
            }
        }

        // Layer 3: matching `<style>` rules.
        for rule in &self.rules {
            if rule.selector.matches(node) {
                for decl in &rule.declarations {
                    candidates.push((
                        (decl.important, 1, rule.specificity, rule.source_order),
                        decl.property.clone(),
                        decl.value.clone(),
                    ));
                }
            }
        }

        // Layer 4: inline `style="..."` attribute.
        if let Some(inline_raw) = node.attribute("style") {
            let capped = if inline_raw.len() > MAX_STYLE_ATTR_BYTES {
                diagnostics.style_capped = true;
                let mut end = MAX_STYLE_ATTR_BYTES;
                while end > 0 && !inline_raw.is_char_boundary(end) {
                    let Some(prev) = end.checked_sub(1) else {
                        break;
                    };
                    end = prev;
                }
                inline_raw.get(..end).unwrap_or("")
            } else {
                inline_raw
            };
            let cleaned = strip_css_comments(capped, diagnostics);
            for decl in parse_declaration_block(&cleaned, diagnostics) {
                let order = local_order;
                local_order = local_order.checked_add(1).unwrap_or(local_order);
                candidates.push((
                    (decl.important, 2, Specificity(0, 0, 0), order),
                    decl.property,
                    decl.value,
                ));
            }
        }

        // Sort lowest priority first so later writes win cleanly.
        candidates.sort_by_key(|(prio, _, _)| *prio);

        let mut element_opacity: Option<f64> = None;
        for (_, prop, val) in candidates {
            apply_property(&mut style, &mut element_opacity, &prop, &val, diagnostics);
        }

        if let Some(op) = element_opacity {
            style.effective_opacity = (parent.effective_opacity * op).clamp(0.0, 1.0);
        }

        style
    }

    fn bump_unsupported(&mut self) {
        self.diagnostics.unsupported_css = self
            .diagnostics
            .unsupported_css
            .checked_add(1)
            .unwrap_or(self.diagnostics.unsupported_css);
    }
}

fn apply_property(
    style: &mut ResolvedStyle,
    element_opacity: &mut Option<f64>,
    prop: &str,
    val: &str,
    diagnostics: &mut StyleDiagnostics,
) {
    let trimmed = val.trim();
    if trimmed.is_empty() {
        return;
    }
    match prop {
        "fill" => {
            let paint = parse_css_color(trimmed);
            record_paint_diag(paint, diagnostics);
            style.fill = paint;
        }
        "stroke" => {
            let paint = parse_css_color(trimmed);
            record_paint_diag(paint, diagnostics);
            style.stroke = paint;
        }
        "color" => match parse_css_color(trimmed) {
            Paint::Color(c) => style.color = c,
            Paint::Unknown => {
                diagnostics.unknown_colors = diagnostics
                    .unknown_colors
                    .checked_add(1)
                    .unwrap_or(diagnostics.unknown_colors);
            }
            Paint::Server => {
                diagnostics.paint_servers = diagnostics
                    .paint_servers
                    .checked_add(1)
                    .unwrap_or(diagnostics.paint_servers);
            }
            Paint::None | Paint::CurrentColor => {}
        },
        "opacity" => {
            if let Some(v) = parse_opacity(trimmed) {
                *element_opacity = Some(v);
            } else {
                bump_unprojected(diagnostics);
            }
        }
        "fill-opacity" => {
            if let Some(v) = parse_opacity(trimmed) {
                style.fill_opacity = v;
            } else {
                bump_unprojected(diagnostics);
            }
        }
        "stroke-opacity" => {
            if let Some(v) = parse_opacity(trimmed) {
                style.stroke_opacity = v;
            } else {
                bump_unprojected(diagnostics);
            }
        }
        "fill-rule" => {
            if trimmed.eq_ignore_ascii_case("evenodd") {
                style.fill_rule = FillRule::EvenOdd;
            } else if trimmed.eq_ignore_ascii_case("nonzero") {
                style.fill_rule = FillRule::NonZero;
            } else {
                bump_unprojected(diagnostics);
            }
        }
        "display" => {
            if trimmed.eq_ignore_ascii_case("none") {
                style.display = DisplayMode::None;
            } else {
                style.display = DisplayMode::Inline;
            }
        }
        "visibility" => {
            if trimmed.eq_ignore_ascii_case("hidden") || trimmed.eq_ignore_ascii_case("collapse") {
                style.visibility = VisibilityMode::Hidden;
            } else if trimmed.eq_ignore_ascii_case("visible") {
                style.visibility = VisibilityMode::Visible;
            } else {
                bump_unprojected(diagnostics);
            }
        }
        "font-family" => {
            let cleaned = parse_primary_font_family(trimmed);
            if let Some(family) = cleaned {
                style.font_family = Some(family);
            }
        }
        "font-size" => {
            style.font_size = Some(trimmed.to_owned());
        }
        "text-anchor" => {
            if trimmed.eq_ignore_ascii_case("start") {
                style.text_anchor = TextAnchor::Start;
            } else if trimmed.eq_ignore_ascii_case("middle") {
                style.text_anchor = TextAnchor::Middle;
            } else if trimmed.eq_ignore_ascii_case("end") {
                style.text_anchor = TextAnchor::End;
            } else {
                bump_unprojected(diagnostics);
            }
        }
        // Unprojected stroke/style attributes are recorded honestly as losses.
        _ => {
            bump_unprojected(diagnostics);
        }
    }
}

fn record_paint_diag(paint: Paint, diagnostics: &mut StyleDiagnostics) {
    match paint {
        Paint::Server => {
            diagnostics.paint_servers = diagnostics
                .paint_servers
                .checked_add(1)
                .unwrap_or(diagnostics.paint_servers);
        }
        Paint::Unknown => {
            diagnostics.unknown_colors = diagnostics
                .unknown_colors
                .checked_add(1)
                .unwrap_or(diagnostics.unknown_colors);
        }
        Paint::None | Paint::Color(_) | Paint::CurrentColor => {}
    }
}

fn bump_unprojected(diagnostics: &mut StyleDiagnostics) {
    diagnostics.unprojected_props = diagnostics
        .unprojected_props
        .checked_add(1)
        .unwrap_or(diagnostics.unprojected_props);
}

fn parse_primary_font_family(raw: &str) -> Option<String> {
    let first = raw.split(',').next()?.trim();
    let unquoted = first
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| first.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
        .unwrap_or(first)
        .trim();
    (!unquoted.is_empty()).then(|| unquoted.to_owned())
}

fn parse_opacity(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    if let Some(pct) = trimmed.strip_suffix('%') {
        let v: f64 = pct.trim().parse().ok()?;
        return v.is_finite().then_some((v / 100.0).clamp(0.0, 1.0));
    }
    let v: f64 = trimmed.parse().ok()?;
    v.is_finite().then_some(v.clamp(0.0, 1.0))
}

/// Parses numeric CSS colors (`#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`,
/// `rgb(...)`, `rgba(...)`, `hsl(...)`, `hsla(...)`, including CSS Color 4
/// space-separated `/ alpha` syntax), paint keywords (`none`, `transparent`,
/// `currentColor`, `url(...)`), and the compact core set of basic color names.
pub(crate) fn parse_css_color(raw: &str) -> Paint {
    let s = raw.trim();
    if s.is_empty() {
        return Paint::Unknown;
    }
    if s.eq_ignore_ascii_case("none") {
        return Paint::None;
    }
    if s.eq_ignore_ascii_case("transparent") {
        return Paint::Color(Rgba {
            r: 0,
            g: 0,
            b: 0,
            a: 0,
        });
    }
    if s.eq_ignore_ascii_case("currentcolor") {
        return Paint::CurrentColor;
    }
    if s.get(..4)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("url("))
    {
        return Paint::Server;
    }
    if let Some(hex) = s.strip_prefix('#') {
        return parse_hex_color(hex).map_or(Paint::Unknown, Paint::Color);
    }
    if let Some(inner) = strip_ci_func(s, "rgb") {
        return parse_rgb_func(inner, false).map_or(Paint::Unknown, Paint::Color);
    }
    if let Some(inner) = strip_ci_func(s, "rgba") {
        return parse_rgb_func(inner, true).map_or(Paint::Unknown, Paint::Color);
    }
    if let Some(inner) = strip_ci_func(s, "hsl") {
        return parse_hsl_func(inner, false).map_or(Paint::Unknown, Paint::Color);
    }
    if let Some(inner) = strip_ci_func(s, "hsla") {
        return parse_hsl_func(inner, true).map_or(Paint::Unknown, Paint::Color);
    }
    parse_basic_color_name(s).map_or(Paint::Unknown, Paint::Color)
}

fn parse_hex_color(hex: &str) -> Option<Rgba> {
    let b = hex.as_bytes();
    match b.len() {
        3 => Some(Rgba {
            r: hex_nibble_byte(b[0])?,
            g: hex_nibble_byte(b[1])?,
            b: hex_nibble_byte(b[2])?,
            a: 255,
        }),
        4 => Some(Rgba {
            r: hex_nibble_byte(b[0])?,
            g: hex_nibble_byte(b[1])?,
            b: hex_nibble_byte(b[2])?,
            a: hex_nibble_byte(b[3])?,
        }),
        6 => Some(Rgba {
            r: hex_pair_byte(b[0], b[1])?,
            g: hex_pair_byte(b[2], b[3])?,
            b: hex_pair_byte(b[4], b[5])?,
            a: 255,
        }),
        8 => Some(Rgba {
            r: hex_pair_byte(b[0], b[1])?,
            g: hex_pair_byte(b[2], b[3])?,
            b: hex_pair_byte(b[4], b[5])?,
            a: hex_pair_byte(b[6], b[7])?,
        }),
        _ => None,
    }
}

fn hex_val(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => byte.checked_sub(b'0'),
        b'a'..=b'f' => byte.checked_sub(b'a')?.checked_add(10),
        b'A'..=b'F' => byte.checked_sub(b'A')?.checked_add(10),
        _ => None,
    }
}

fn hex_nibble_byte(byte: u8) -> Option<u8> {
    let n = hex_val(byte)?;
    n.checked_mul(17)
}

fn hex_pair_byte(hi: u8, lo: u8) -> Option<u8> {
    let h = hex_val(hi)?.checked_mul(16)?;
    let l = hex_val(lo)?;
    h.checked_add(l)
}

fn strip_ci_func<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let prefix_len = name.len();
    let head = s.get(..prefix_len)?;
    if !head.eq_ignore_ascii_case(name) {
        return None;
    }
    let after_name = s.get(prefix_len..)?;
    let inner = after_name.strip_prefix('(')?.strip_suffix(')')?;
    Some(inner)
}

fn parse_rgb_func(inner: &str, require_or_allow_alpha: bool) -> Option<Rgba> {
    // Support both legacy comma syntax `rgb(255, 0, 128)` / `rgba(255, 0, 128, 0.5)`
    // and CSS Color 4 space syntax `rgb(255 0 128 / 50%)`.
    let (rgb_part, alpha_part) = if let Some((left, right)) = inner.split_once('/') {
        (left.trim(), Some(right.trim()))
    } else {
        (inner.trim(), None)
    };

    let channels: Vec<&str> = if rgb_part.contains(',') {
        rgb_part.split(',').map(str::trim).collect()
    } else {
        rgb_part
            .split(is_svg_whitespace)
            .filter(|t| !t.is_empty())
            .collect()
    };

    let (r_tok, g_tok, b_tok, a_tok) = match (channels.as_slice(), alpha_part) {
        ([r, g, b], a) => (*r, *g, *b, a),
        ([r, g, b, a], None) if require_or_allow_alpha || rgb_part.contains(',') => {
            (*r, *g, *b, Some(*a))
        }
        _ => return None,
    };

    let r = parse_rgb_channel(r_tok)?;
    let g = parse_rgb_channel(g_tok)?;
    let b = parse_rgb_channel(b_tok)?;
    let a = match a_tok {
        Some(tok) => {
            let f = parse_opacity(tok)?;
            clamp_to_u8(f * 255.0)
        }
        None => 255,
    };
    Some(Rgba { r, g, b, a })
}

fn parse_rgb_channel(tok: &str) -> Option<u8> {
    let trimmed = tok.trim();
    let val = if let Some(pct) = trimmed.strip_suffix('%') {
        let p: f64 = pct.trim().parse().ok()?;
        if !p.is_finite() {
            return None;
        }
        (p * 255.0) / 100.0
    } else {
        let n: f64 = trimmed.parse().ok()?;
        if !n.is_finite() {
            return None;
        }
        n
    };
    Some(clamp_to_u8(val))
}

fn parse_hsl_func(inner: &str, require_or_allow_alpha: bool) -> Option<Rgba> {
    // Support both legacy comma syntax `hsl(120, 100%, 50%)` / `hsla(120, 100%, 50%, 0.5)`
    // and CSS Color 4 space syntax `hsl(120deg 100% 50% / 50%)`.
    let (hsl_part, alpha_part) = if let Some((left, right)) = inner.split_once('/') {
        (left.trim(), Some(right.trim()))
    } else {
        (inner.trim(), None)
    };

    let channels: Vec<&str> = if hsl_part.contains(',') {
        hsl_part.split(',').map(str::trim).collect()
    } else {
        hsl_part
            .split(is_svg_whitespace)
            .filter(|t| !t.is_empty())
            .collect()
    };

    let (h_tok, s_tok, l_tok, a_tok) = match (channels.as_slice(), alpha_part) {
        ([h, s, l], a) => (*h, *s, *l, a),
        ([h, s, l, a], None) if require_or_allow_alpha || hsl_part.contains(',') => {
            (*h, *s, *l, Some(*a))
        }
        _ => return None,
    };

    let h = parse_hue_degrees(h_tok)?;
    let s = parse_hsl_percent(s_tok)?;
    let l = parse_hsl_percent(l_tok)?;
    let a = match a_tok {
        Some(tok) => {
            let f = parse_opacity(tok)?;
            clamp_to_u8(f * 255.0)
        }
        None => 255,
    };
    Some(hsl_to_rgba(h, s, l, a))
}

fn parse_hue_degrees(tok: &str) -> Option<f64> {
    let t = tok.trim();
    let lower = t.to_ascii_lowercase();
    let deg = if let Some(num) = lower.strip_suffix("deg") {
        num.trim().parse::<f64>().ok()?
    } else if let Some(num) = lower.strip_suffix("grad") {
        num.trim().parse::<f64>().ok()? * 0.9
    } else if let Some(num) = lower.strip_suffix("rad") {
        num.trim().parse::<f64>().ok()?.to_degrees()
    } else if let Some(num) = lower.strip_suffix("turn") {
        num.trim().parse::<f64>().ok()? * 360.0
    } else {
        t.parse::<f64>().ok()?
    };
    deg.is_finite().then(|| f64::rem_euclid(deg, 360.0))
}

fn parse_hsl_percent(tok: &str) -> Option<f64> {
    let trimmed = tok.trim();
    let num_str = trimmed.strip_suffix('%').unwrap_or(trimmed).trim();
    let pct: f64 = num_str.parse().ok()?;
    pct.is_finite().then_some((pct / 100.0).clamp(0.0, 1.0))
}

fn hsl_to_rgba(h_deg: f64, sat: f64, light: f64, alpha: u8) -> Rgba {
    let chroma = (1.0 - (2.0 * light - 1.0).abs()) * sat;
    let h_prime = f64::rem_euclid(h_deg, 360.0) / 60.0;
    let mid_component = chroma * (1.0 - (f64::rem_euclid(h_prime, 2.0) - 1.0).abs());
    let offset = light - 0.5 * chroma;
    let (r1, g1, b1) = if h_prime < 1.0 {
        (chroma, mid_component, 0.0)
    } else if h_prime < 2.0 {
        (mid_component, chroma, 0.0)
    } else if h_prime < 3.0 {
        (0.0, chroma, mid_component)
    } else if h_prime < 4.0 {
        (0.0, mid_component, chroma)
    } else if h_prime < 5.0 {
        (mid_component, 0.0, chroma)
    } else {
        (chroma, 0.0, mid_component)
    };
    Rgba {
        r: clamp_to_u8((r1 + offset) * 255.0),
        g: clamp_to_u8((g1 + offset) * 255.0),
        b: clamp_to_u8((b1 + offset) * 255.0),
        a: alpha,
    }
}

fn clamp_to_u8(val: f64) -> u8 {
    let mut rem = if val.is_finite() {
        val.round().clamp(0.0, 255.0)
    } else {
        0.0
    };
    let mut byte = 0u8;
    for bit in [128u8, 64, 32, 16, 8, 4, 2, 1] {
        let f = f64::from(bit);
        if rem >= f {
            byte |= bit;
            rem -= f;
        }
    }
    byte
}

/// Compact core set of basic CSS color names (intentionally excludes the full
/// 147-entry X11 color table).
fn parse_basic_color_name(name: &str) -> Option<Rgba> {
    let (r, g, b) = match name.to_ascii_lowercase().as_str() {
        "black" => (0, 0, 0),
        "white" => (255, 255, 255),
        "red" => (255, 0, 0),
        "green" => (0, 128, 0),
        "blue" => (0, 0, 255),
        "yellow" => (255, 255, 0),
        "cyan" | "aqua" => (0, 255, 255),
        "magenta" | "fuchsia" => (255, 0, 255),
        "gray" | "grey" => (128, 128, 128),
        "silver" => (192, 192, 192),
        "maroon" => (128, 0, 0),
        "olive" => (128, 128, 0),
        "lime" => (0, 255, 0),
        "teal" => (0, 128, 128),
        "navy" => (0, 0, 128),
        "purple" => (128, 0, 128),
        "orange" => (255, 165, 0),
        _ => return None,
    };
    Some(Rgba { r, g, b, a: 255 })
}

fn strip_css_comments(raw: &str, diagnostics: &mut StyleDiagnostics) -> String {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes.get(i) == Some(&b'/')
            && bytes.get(i.checked_add(1).unwrap_or(bytes.len())) == Some(&b'*')
        {
            let search_start = i.checked_add(2).unwrap_or(bytes.len());
            let Some(end_rel) = bytes
                .get(search_start..)
                .and_then(|s| s.windows(2).position(|w| w == b"*/"))
            else {
                // Unterminated comment runs to EOF.
                diagnostics.unsupported_css = diagnostics
                    .unsupported_css
                    .checked_add(1)
                    .unwrap_or(diagnostics.unsupported_css);
                break;
            };
            i = search_start
                .checked_add(end_rel)
                .and_then(|v| v.checked_add(2))
                .unwrap_or(bytes.len());
            out.push(' ');
            continue;
        }
        let ch_slice = raw.get(i..).unwrap_or("");
        let Some(ch) = ch_slice.chars().next() else {
            break;
        };
        out.push(ch);
        i = i.checked_add(ch.len_utf8()).unwrap_or(bytes.len());
    }
    out
}

fn skip_ws(bytes: &[u8], mut pos: usize) -> usize {
    while let Some(&b) = bytes.get(pos) {
        if b.is_ascii_whitespace() {
            pos = match pos.checked_add(1) {
                Some(next) => next,
                None => break,
            };
        } else {
            break;
        }
    }
    pos
}

fn find_byte_from(bytes: &[u8], start: usize, needle: u8) -> Option<usize> {
    let offset = bytes.get(start..)?.iter().position(|&b| b == needle)?;
    start.checked_add(offset)
}

fn find_matching_brace(bytes: &[u8], open_idx: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = open_idx;
    let mut quote: Option<u8> = None;
    while let Some(&b) = bytes.get(i) {
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => quote = Some(b),
                b'{' => depth = depth.checked_add(1)?,
                b'}' => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            }
        }
        i = i.checked_add(1)?;
    }
    None
}

fn skip_at_rule(bytes: &[u8], start: usize, diagnostics: &mut StyleDiagnostics) -> usize {
    let mut i = start;
    let mut depth = 0usize;
    let mut quote: Option<u8> = None;
    while let Some(&b) = bytes.get(i) {
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => quote = Some(b),
                b';' if depth == 0 => return i.checked_add(1).unwrap_or(bytes.len()),
                b'{' => {
                    let Some(next_depth) = depth.checked_add(1) else {
                        diagnostics.style_capped = true;
                        return bytes.len();
                    };
                    if next_depth > MAX_CSS_NESTING_DEPTH {
                        diagnostics.style_capped = true;
                        return bytes.len();
                    }
                    depth = next_depth;
                }
                b'}' if depth > 0 => {
                    if let Some(next_depth) = depth.checked_sub(1) {
                        depth = next_depth;
                    }
                    if depth == 0 {
                        return i.checked_add(1).unwrap_or(bytes.len());
                    }
                }
                _ => {}
            }
        }
        i = match i.checked_add(1) {
            Some(next) => next,
            None => return bytes.len(),
        };
    }
    bytes.len()
}

fn split_selector_list(raw: &str) -> Vec<&str> {
    let bytes = raw.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut bracket_depth = 0usize;
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    let mut i = 0usize;
    while let Some(&b) = bytes.get(i) {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == q {
                quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => quote = Some(b),
                b'[' => {
                    bracket_depth = bracket_depth.checked_add(1).unwrap_or(bracket_depth);
                }
                b']' if bracket_depth > 0 => {
                    if let Some(next_depth) = bracket_depth.checked_sub(1) {
                        bracket_depth = next_depth;
                    }
                }
                b',' if bracket_depth == 0 => {
                    if let Some(slice) = raw.get(start..i) {
                        parts.push(slice);
                    }
                    start = i.checked_add(1).unwrap_or(bytes.len());
                }
                _ => {}
            }
        }
        i = match i.checked_add(1) {
            Some(next) => next,
            None => break,
        };
    }
    if let Some(tail) = raw.get(start..) {
        parts.push(tail);
    }
    parts
}

fn parse_complex_selector(raw: &str) -> Option<ComplexSelector> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }

    let bytes = s.as_bytes();
    let mut i = 0usize;
    let mut parts: Vec<(Combinator, CompoundSelector)> = Vec::new();
    let mut pending_comb = Combinator::None;

    while i < bytes.len() {
        let mut saw_ws = false;
        while let Some(&b) = bytes.get(i) {
            if b.is_ascii_whitespace() {
                saw_ws = true;
                i = i.checked_add(1)?;
            } else {
                break;
            }
        }
        if i >= bytes.len() {
            break;
        }
        if bytes.get(i) == Some(&b'>') {
            if parts.is_empty() || pending_comb == Combinator::Child {
                return None;
            }
            pending_comb = Combinator::Child;
            i = i.checked_add(1)?;
            while let Some(&b) = bytes.get(i) {
                if b.is_ascii_whitespace() {
                    i = i.checked_add(1)?;
                } else {
                    break;
                }
            }
            if i >= bytes.len() || bytes.get(i) == Some(&b'>') {
                return None;
            }
        } else if !parts.is_empty() && saw_ws && pending_comb == Combinator::None {
            pending_comb = Combinator::Descendant;
        }

        if parts.len() >= MAX_SELECTOR_DEPTH {
            return None;
        }

        let (compound, next_i) = parse_compound_selector(s, i)?;
        let comb = if parts.is_empty() {
            Combinator::None
        } else {
            pending_comb
        };
        parts.push((comb, compound));
        pending_comb = Combinator::None;
        i = next_i;
    }

    if parts.is_empty() || pending_comb != Combinator::None {
        return None;
    }
    Some(ComplexSelector { parts })
}

fn parse_compound_selector(s: &str, start: usize) -> Option<(CompoundSelector, usize)> {
    let bytes = s.as_bytes();
    let mut i = start;
    let mut sel = CompoundSelector {
        tag: None,
        id: None,
        classes: Vec::new(),
        attrs: Vec::new(),
        universal: false,
    };
    let mut saw_any = false;

    while let Some(&b) = bytes.get(i) {
        if b.is_ascii_whitespace() || b == b'>' {
            break;
        }
        match b {
            b'+' | b'~' | b':' | b']' => return None,
            b'*' if !saw_any => {
                sel.universal = true;
                saw_any = true;
                i = i.checked_add(1)?;
            }
            b'#' => {
                let id_start = i.checked_add(1)?;
                let id_end = scan_ident_end(s, id_start);
                let ident = s.get(id_start..id_end)?;
                if ident.is_empty() {
                    return None;
                }
                sel.id = Some(ident.to_owned());
                saw_any = true;
                i = id_end;
            }
            b'.' => {
                let cls_start = i.checked_add(1)?;
                let cls_end = scan_ident_end(s, cls_start);
                let ident = s.get(cls_start..cls_end)?;
                if ident.is_empty() || sel.classes.len() >= MAX_SELECTOR_CLASSES {
                    return None;
                }
                sel.classes.push(ident.to_owned());
                saw_any = true;
                i = cls_end;
            }
            b'[' => {
                if sel.attrs.len() >= MAX_SELECTOR_ATTRS {
                    return None;
                }
                let (attr, next_i) = parse_attr_selector(s, i)?;
                sel.attrs.push(attr);
                saw_any = true;
                i = next_i;
            }
            _ if !saw_any => {
                let tag_end = scan_ident_end(s, i);
                let ident = s.get(i..tag_end)?;
                if ident.is_empty() {
                    return None;
                }
                sel.tag = Some(ident.to_owned());
                saw_any = true;
                i = tag_end;
            }
            _ => return None,
        }
    }

    saw_any.then_some((sel, i))
}

fn parse_attr_selector(s: &str, open_idx: usize) -> Option<(AttrSelector, usize)> {
    let bytes = s.as_bytes();
    let mut i = open_idx.checked_add(1)?;
    i = skip_ws(bytes, i);
    let name_start = i;
    while let Some(&b) = bytes.get(i) {
        if b.is_ascii_whitespace() || matches!(b, b']' | b'=' | b'~' | b'|' | b'^' | b'$' | b'*') {
            break;
        }
        i = i.checked_add(1)?;
    }
    let name = s.get(name_start..i)?.trim();
    if name.is_empty() {
        return None;
    }
    i = skip_ws(bytes, i);
    match bytes.get(i) {
        Some(&b']') => {
            let next = i.checked_add(1)?;
            Some((
                AttrSelector {
                    name: name.to_owned(),
                    matcher: AttrMatcher::Exists,
                },
                next,
            ))
        }
        Some(&b'=') => {
            i = i.checked_add(1)?;
            let (val, after_val) = parse_attr_value(s, i)?;
            let close = skip_ws(bytes, after_val);
            if bytes.get(close) != Some(&b']') {
                return None;
            }
            Some((
                AttrSelector {
                    name: name.to_owned(),
                    matcher: AttrMatcher::Equals(val),
                },
                close.checked_add(1)?,
            ))
        }
        Some(&b'~') => {
            let eq_idx = i.checked_add(1)?;
            if bytes.get(eq_idx) != Some(&b'=') {
                return None;
            }
            i = eq_idx.checked_add(1)?;
            let (val, after_val) = parse_attr_value(s, i)?;
            let close = skip_ws(bytes, after_val);
            if bytes.get(close) != Some(&b']') {
                return None;
            }
            Some((
                AttrSelector {
                    name: name.to_owned(),
                    matcher: AttrMatcher::Includes(val),
                },
                close.checked_add(1)?,
            ))
        }
        _ => None,
    }
}

fn parse_attr_value(s: &str, start: usize) -> Option<(String, usize)> {
    let bytes = s.as_bytes();
    let mut i = skip_ws(bytes, start);
    match bytes.get(i) {
        Some(&q @ (b'"' | b'\'')) => {
            i = i.checked_add(1)?;
            let mut val = String::new();
            while let Some(&b) = bytes.get(i) {
                if b == b'\\' {
                    let esc_idx = i.checked_add(1)?;
                    let rest = s.get(esc_idx..)?;
                    let ch = rest.chars().next()?;
                    val.push(ch);
                    i = esc_idx.checked_add(ch.len_utf8())?;
                    continue;
                }
                if b == q {
                    return Some((val, i.checked_add(1)?));
                }
                let rest = s.get(i..)?;
                let ch = rest.chars().next()?;
                val.push(ch);
                i = i.checked_add(ch.len_utf8())?;
            }
            None
        }
        Some(_) => {
            let val_start = i;
            while let Some(&b) = bytes.get(i) {
                if b.is_ascii_whitespace() || b == b']' {
                    break;
                }
                i = i.checked_add(1)?;
            }
            let val = s.get(val_start..i)?;
            (!val.is_empty()).then(|| (val.to_owned(), i))
        }
        None => None,
    }
}

fn scan_ident_end(s: &str, start: usize) -> usize {
    let bytes = s.as_bytes();
    let mut i = start;
    while let Some(&b) = bytes.get(i) {
        if b.is_ascii_whitespace()
            || matches!(
                b,
                b'.' | b'#' | b'*' | b'[' | b']' | b'>' | b'+' | b'~' | b':'
            )
        {
            break;
        }
        i = match i.checked_add(1) {
            Some(next) => next,
            None => break,
        };
    }
    i
}

fn parse_declaration_block(body: &str, diagnostics: &mut StyleDiagnostics) -> Vec<Declaration> {
    let mut out = Vec::new();
    for part in body.split(';') {
        if out.len() >= MAX_CSS_DECLS_PER_RULE {
            diagnostics.style_capped = true;
            break;
        }
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((raw_prop, raw_val)) = trimmed.split_once(':') else {
            diagnostics.unsupported_css = diagnostics
                .unsupported_css
                .checked_add(1)
                .unwrap_or(diagnostics.unsupported_css);
            continue;
        };
        let prop = raw_prop.trim().to_ascii_lowercase();
        if prop.is_empty() {
            continue;
        }
        let (val, important) = strip_important(raw_val.trim());
        if val.is_empty() {
            continue;
        }
        out.push(Declaration {
            property: prop,
            value: val.to_owned(),
            important,
        });
    }
    out
}

fn strip_important(raw: &str) -> (&str, bool) {
    let trimmed = raw.trim();
    if let Some(idx) = trimmed.rfind('!') {
        let after = trimmed
            .get(idx.checked_add(1).unwrap_or(trimmed.len())..)
            .unwrap_or("")
            .trim();
        if after.eq_ignore_ascii_case("important") {
            let before = trimmed.get(..idx).unwrap_or("").trim();
            return (before, true);
        }
    }
    (trimmed, false)
}
