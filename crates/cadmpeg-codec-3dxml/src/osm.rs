// SPDX-License-Identifier: Apache-2.0
//! The feature file of a rendering domain: an `<Osm>` document whose
//! `RenderingFeature` states each rendering parameter as an `<Attr>`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use crate::xml_util::{self, MaterialTargetRef};

// resource-cap: MAX_RENDERING_ATTRS = 4
const MAX_RENDERING_ATTRS: usize = 256;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum AttrValue {
    Number(f64),
    Flag(bool),
    Vector([f64; 3]),
    /// A reference to another object, the picture of a texture.
    Target(MaterialTargetRef),
}

/// The attributes of one rendering feature, in file order.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct Rendering {
    pub(crate) attrs: Vec<(String, AttrValue)>,
    /// Names of attributes whose value could not be read.
    pub(crate) unread: Vec<String>,
}

impl Rendering {
    pub(crate) fn get(&self, name: &str) -> Option<&AttrValue> {
        self.attrs
            .iter()
            .find(|(attr, _)| attr == name)
            .map(|(_, value)| value)
    }

    pub(crate) fn number(&self, name: &str) -> Option<f64> {
        match self.get(name)? {
            AttrValue::Number(value) => Some(*value),
            _ => None,
        }
    }
}

/// Reads the rendering feature of a document; `None` for any other payload.
pub(crate) fn parse(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Option<Rendering>, CodecError> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Ok(None);
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if !text.trim_start().starts_with('<') {
        return Ok(None);
    }
    let document = match ctx.parse_xml(text, "3DXML rendering feature") {
        Ok(document) => document,
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => return Err(error),
        Err(_) => return Ok(None),
    };
    let root = document.root_element();
    if root.tag_name().name() != "Osm" {
        return Ok(None);
    }
    let Some(feature) = root.children().find(|node| {
        node.tag_name().name() == "Feature" && node.attribute("Alias") == Some("RenderingFeature")
    }) else {
        return Ok(None);
    };
    let mut rendering = Rendering::default();
    let mut seen = 0_usize;
    for node in feature
        .children()
        .filter(|node| node.tag_name().name() == "Attr")
    {
        if seen >= MAX_RENDERING_ATTRS {
            rendering.unread.push("attributes beyond limit".to_owned());
            break;
        }
        seen = seen.checked_add(1).unwrap_or(MAX_RENDERING_ATTRS);
        let Some(name) = xml_util::attr_non_empty(node, "Name") else {
            rendering.unread.push("(unnamed attribute)".to_owned());
            continue;
        };
        let value = node.attribute("Value").unwrap_or("").trim();
        match value_of(node.attribute("Type"), value) {
            Some(value) => rendering.attrs.push((name, value)),
            None => rendering.unread.push(name),
        }
    }
    Ok(Some(rendering))
}

fn value_of(kind: Option<&str>, value: &str) -> Option<AttrValue> {
    match kind? {
        "boolean" => xml_util::parse_bool_flag(value).map(AttrValue::Flag),
        "external" => {
            (!value.is_empty()).then(|| AttrValue::Target(xml_util::parse_urn_reference(value)))
        }
        "int" | "double" => {
            let finite = |text: &str| {
                text.trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|value| value.is_finite())
            };
            match value
                .strip_prefix('[')
                .and_then(|value| value.strip_suffix(']'))
            {
                Some(list) => {
                    let mut parts = list.split(',').map(finite);
                    let vector = [parts.next()??, parts.next()??, parts.next()??];
                    parts.next().is_none().then_some(AttrValue::Vector(vector))
                }
                None => finite(value).map(AttrValue::Number),
            }
        }
        _ => None,
    }
}
