// SPDX-License-Identifier: Apache-2.0
//! Shared leaf `XML` parsing helpers and color/URN value types for
//! `cadmpeg-codec-3dxml`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use roxmltree::Node;

pub(crate) const URN_3DXML_PREFIX: &str = "urn:3DXML:";
pub(crate) const URN_3DXC_PREFIX: &str = "urn:3DXC:";

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RgbaColor {
    pub(crate) r: f64,
    pub(crate) g: f64,
    pub(crate) b: f64,
    pub(crate) a: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MaterialTargetRef {
    pub(crate) document: Option<String>,
    pub(crate) fragment: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum ColorParse {
    Absent,
    Color(RgbaColor),
    Invalid,
}

pub(crate) fn parse_surface_color(surface_attrs: Node<'_, '_>) -> ColorParse {
    let mut saw_color = false;
    for child in surface_attrs.children().filter(Node::is_element) {
        if matches!(child.tag_name().name(), "Color" | "RGBAColorType") {
            saw_color = true;
            match parse_rgba_color_node(child) {
                ColorParse::Color(color) => return ColorParse::Color(color),
                ColorParse::Invalid => return ColorParse::Invalid,
                ColorParse::Absent => {}
            }
        }
    }
    if saw_color {
        ColorParse::Invalid
    } else {
        ColorParse::Absent
    }
}

pub(crate) fn parse_line_color(line_attrs: Node<'_, '_>) -> ColorParse {
    parse_surface_color(line_attrs)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum WidthParse {
    Absent,
    Width(f64),
    /// A width is stated and none of them is a positive number.
    Invalid,
}

pub(crate) fn parse_line_width(line_attrs: Node<'_, '_>) -> WidthParse {
    let attribute = attr_non_empty(line_attrs, "width")
        .or_else(|| attr_non_empty(line_attrs, "thickness"))
        .or_else(|| attr_non_empty(line_attrs, "lineWidth"));
    let children = line_attrs
        .children()
        .filter(|child| {
            child.is_element()
                && matches!(
                    child.tag_name().name(),
                    "LineWidth" | "Thickness" | "Width" | "LineThickness"
                )
        })
        .filter_map(|child| attr_non_empty(child, "value").or_else(|| trimmed_text(child)));
    let mut stated = attribute.into_iter().chain(children).peekable();
    if stated.peek().is_none() {
        return WidthParse::Absent;
    }
    stated
        .filter_map(|text| text.parse::<f64>().ok())
        .find(|width| width.is_finite() && *width > 0.0)
        .map_or(WidthParse::Invalid, WidthParse::Width)
}

pub(crate) fn parse_rgba_color_node(node: Node<'_, '_>) -> ColorParse {
    let (Some(r_raw), Some(g_raw), Some(b_raw)) = (
        attr_non_empty(node, "red"),
        attr_non_empty(node, "green"),
        attr_non_empty(node, "blue"),
    ) else {
        return ColorParse::Absent;
    };
    let (Ok(r), Ok(g), Ok(b)) = (
        r_raw.parse::<f64>(),
        g_raw.parse::<f64>(),
        b_raw.parse::<f64>(),
    ) else {
        return ColorParse::Invalid;
    };
    let a = match attr_non_empty(node, "alpha") {
        Some(a_raw) => match a_raw.parse::<f64>() {
            Ok(val) => val,
            Err(_) => return ColorParse::Invalid,
        },
        None => 1.0,
    };
    if !r.is_finite()
        || !g.is_finite()
        || !b.is_finite()
        || !a.is_finite()
        || !(0.0..=1.0).contains(&r)
        || !(0.0..=1.0).contains(&g)
        || !(0.0..=1.0).contains(&b)
    {
        return ColorParse::Invalid;
    }
    ColorParse::Color(RgbaColor { r, g, b, a })
}

pub(crate) fn parse_urn_reference(raw: &str) -> MaterialTargetRef {
    let trimmed = raw.trim();
    let without_urn = trimmed
        .strip_prefix(URN_3DXML_PREFIX)
        .or_else(|| trimmed.strip_prefix(URN_3DXC_PREFIX))
        .unwrap_or(trimmed);
    if let Some((doc, frag)) = without_urn.split_once('#') {
        let doc = doc.trim();
        let frag = frag.trim();
        MaterialTargetRef {
            document: if doc.is_empty() {
                None
            } else {
                Some(doc.to_owned())
            },
            fragment: frag.to_owned(),
        }
    } else {
        MaterialTargetRef {
            document: None,
            fragment: without_urn.trim().to_owned(),
        }
    }
}

pub(crate) fn parse_bool_flag(raw: &str) -> Option<bool> {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("true") || trimmed == "1" {
        Some(true)
    } else if trimmed.eq_ignore_ascii_case("false") || trimmed == "0" {
        Some(false)
    } else {
        None
    }
}

pub(crate) fn normalize_associated_target(raw: &str) -> String {
    let trimmed = raw.trim();
    let without_urn = trimmed
        .strip_prefix(URN_3DXML_PREFIX)
        .or_else(|| trimmed.strip_prefix(URN_3DXC_PREFIX))
        .unwrap_or(trimmed);
    without_urn
        .split('#')
        .next()
        .unwrap_or("")
        .trim()
        .to_owned()
}

pub(crate) fn attr_non_empty(node: Node<'_, '_>, name: &str) -> Option<String> {
    node.attribute(name)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

pub(crate) fn attr_xsi_type(node: Node<'_, '_>) -> Option<String> {
    node.attributes()
        .find(|attr| attr.name() == "type")
        .map(|attr| attr.value().trim().to_owned())
        .filter(|value| !value.is_empty())
}

pub(crate) fn increment_u64(counter: &mut u64) {
    *counter = counter.checked_add(1).unwrap_or(*counter);
}

pub(crate) fn trimmed_text(node: Node<'_, '_>) -> Option<String> {
    let text = node.text()?.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_owned())
    }
}

#[cfg(test)]
mod alpha_tests {
    use super::{parse_rgba_color_node, ColorParse};

    #[test]
    fn a_wrong_alpha_keeps_red_green_and_blue() {
        let document =
            roxmltree::Document::parse(r#"<c red="0.1" green="0.2" blue="0.3" alpha="1.2"/>"#)
                .unwrap();
        let ColorParse::Color(color) = parse_rgba_color_node(document.root_element()) else {
            panic!("a colour");
        };
        assert_eq!(
            crate::tessellation::rgba_to_ir_color(color).map(|(color, refused)| (
                color.b(),
                color.a(),
                refused
            )),
            Some((0.3, 1.0, true))
        );
    }
}
