// SPDX-License-Identifier: Apache-2.0
//! Shared leaf `XML` parsing helpers and color/URN value types for
//! `cadmpeg-codec-3dxml`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::topology::Color;
use cadmpeg_ir::transform::Transform;
use roxmltree::Node;

pub(crate) const URN_3DXML_PREFIX: &str = "urn:3DXML:";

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

/// Converts a parsed RGBA colour to a neutral colour, returning whether an
/// alpha outside `[0, 1]` was dropped.
pub(crate) fn rgba_to_ir_color(color: RgbaColor) -> Option<(Color, bool)> {
    Color::with_alpha_or_opaque(color.r, color.g, color.b, color.a)
}

/// `RelativeMatrix` and `RelativePosition` hold the images of the x, y and z
/// axes, then the translation in millimetres.
pub(crate) fn matrix_to_transform(m: [f64; 12]) -> Option<Transform> {
    let [ux, uy, uz, vx, vy, vz, wx, wy, wz, tx, ty, tz] = m;
    Transform::affine([[ux, vx, wx, tx], [uy, vy, wy, ty], [uz, vz, wz, tz]])
}

pub(crate) fn parse_surface_color(surface_attrs: Node<'_, '_>) -> ColorParse {
    let mut saw_color = false;
    for child in surface_attrs.children().filter(Node::is_element) {
        if child.tag_name().name() == "Color" {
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

/// A parsed `urn:3DXML:` reference.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct UrnTarget<'a> {
    pub(crate) document: Option<&'a str>,
    pub(crate) id: &'a str,
    pub(crate) is_representation: bool,
}

/// Reads `N`, `urn:3DXML:Reference:loc:N`, `urn:3DXML:Representation:loc:N`,
/// `urn:3DXML:Reference:ext:<document>#N`, and `urn:3DXML:<document>#N`.
pub(crate) fn parse_urn_target(raw: &str) -> UrnTarget<'_> {
    let raw = raw.trim();
    let Some(rest) = raw.strip_prefix(URN_3DXML_PREFIX) else {
        return UrnTarget {
            document: None,
            id: raw,
            is_representation: false,
        };
    };
    let (rest, is_representation) = if let Some(after) = rest.strip_prefix("Reference:") {
        (after, false)
    } else if let Some(after) = rest.strip_prefix("Representation:") {
        (after, true)
    } else {
        (rest, false)
    };
    if let Some(id) = rest.strip_prefix("loc:") {
        return UrnTarget {
            document: None,
            id: id.trim(),
            is_representation,
        };
    }
    match rest.strip_prefix("ext:").unwrap_or(rest).rsplit_once('#') {
        Some((document, id)) => {
            let document = document.trim();
            UrnTarget {
                document: (!document.is_empty()).then_some(document),
                id: id.trim(),
                is_representation,
            }
        }
        None => UrnTarget {
            document: None,
            id: raw,
            is_representation,
        },
    }
}

pub(crate) fn parse_urn_reference(raw: &str) -> MaterialTargetRef {
    let target = parse_urn_target(raw);
    if target.document.is_some()
        || raw
            .trim()
            .strip_prefix(URN_3DXML_PREFIX)
            .is_some_and(|rest| {
                rest.starts_with("Reference:loc:") || rest.starts_with("Representation:loc:")
            })
    {
        return MaterialTargetRef {
            document: target.document.map(str::to_owned),
            fragment: target.id.to_owned(),
        };
    }
    let trimmed = raw.trim();
    let without_urn = trimmed.strip_prefix(URN_3DXML_PREFIX).unwrap_or(trimmed);
    MaterialTargetRef {
        document: None,
        fragment: without_urn.trim().to_owned(),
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
    let target = parse_urn_target(raw);
    if let Some(document) = target.document {
        return document.to_owned();
    }
    let trimmed = raw.trim();
    trimmed
        .strip_prefix(URN_3DXML_PREFIX)
        .unwrap_or(trimmed)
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

pub(crate) fn increment_usize(counter: &mut usize) {
    *counter = counter.checked_add(1).unwrap_or(*counter);
}

pub(crate) fn contains_ascii_ignore_case(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle))
}

/// Assigns unique keys derived from a stem without unbounded key growth.
#[derive(Default)]
pub(crate) struct UniqueKeys {
    used: BTreeSet<String>,
    next: BTreeMap<String, usize>,
}

impl UniqueKeys {
    pub(crate) fn take(&mut self, stem: &str, sep: char) -> String {
        if self.used.insert(stem.to_owned()) {
            return stem.to_owned();
        }
        let counter = self.next.entry(stem.to_owned()).or_insert(1);
        loop {
            let current = *counter;
            let candidate = format!("{stem}{sep}{current}");
            if let Some(next) = current.checked_add(1) {
                *counter = next;
            }
            if self.used.insert(candidate.clone()) {
                return candidate;
            }
        }
    }
}

pub(crate) fn trimmed_text(node: Node<'_, '_>) -> Option<String> {
    let text = node.text()?.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_owned())
    }
}

/// Whether a member name is that of a CATIA geometry or drawing document.
pub(crate) fn is_authored_catia_member(name: &str) -> bool {
    std::path::Path::new(name)
        .extension()
        .is_some_and(|extension| {
            ["catpart", "catshape", "catproduct", "catdrawing"]
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

#[cfg(test)]
mod alpha_tests {
    use super::{parse_rgba_color_node, rgba_to_ir_color, ColorParse};

    #[test]
    fn a_wrong_alpha_keeps_red_green_and_blue() {
        let document =
            roxmltree::Document::parse(r#"<c red="0.1" green="0.2" blue="0.3" alpha="1.2"/>"#)
                .unwrap();
        let ColorParse::Color(color) = parse_rgba_color_node(document.root_element()) else {
            panic!("a colour");
        };
        assert_eq!(
            rgba_to_ir_color(color).map(|(color, refused)| (color.b(), color.a(), refused)),
            Some((0.3, 1.0, true))
        );
    }

    #[test]
    fn unique_keys_stay_bounded_under_repeated_collisions() {
        let mut keys = super::UniqueKeys::default();
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..100 {
            let key = keys.take("same", '_');
            assert!(
                key.len() <= "same_100".len(),
                "key grew unexpectedly: {key}"
            );
            assert!(seen.insert(key));
        }
    }
}
