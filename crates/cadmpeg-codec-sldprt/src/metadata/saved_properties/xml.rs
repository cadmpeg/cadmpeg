// SPDX-License-Identifier: Apache-2.0
//! The XML form of a saved property set.

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::AttributeValue;
use std::borrow::Cow;

use super::{Alias, Root, SavedValue, Stored, Table, USER_DEFINED_FMTID};

const VALUE_NAMESPACE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes";

pub(super) fn table(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    root: &Root,
) -> Result<Table, CodecError> {
    let text = xml_text(ctx, payload)?;
    let document = ctx.parse_xml(text.as_ref(), "decode saved-property XML")?;
    let element = document.root_element();
    if element.tag_name().name() != root.name
        || element.tag_name().namespace() != Some(root.namespace)
    {
        return Err(form("root element"));
    }
    let mut sections = element
        .children()
        .filter(|node| node.is_element() && node.tag_name().name() == "propertySection")
        .filter(|node| node.attribute("fmtid").is_some_and(user_defined_fmtid));
    let section = sections
        .next()
        .ok_or_else(|| form("carrier without a UserDefinedProperties set"))?;
    if sections.next().is_some() {
        return Err(CodecError::malformed(
            "saved-property XML repeats its property set",
        ));
    }
    if !in_no_namespace(section) {
        return Err(form("section namespace"));
    }
    let nodes = || section.children().filter(roxmltree::Node::is_element);
    let is_value = |node: &roxmltree::Node<'_, '_>| node.tag_name().name() == "property";
    let mut table = Table {
        values: ctx.alloc_filled(
            nodes().filter(is_value).count(),
            SavedValue {
                pid: 0,
                stored: Stored::Unread,
                formula: false,
            },
            "allocate saved XML values",
        )?,
        aliases: ctx.alloc_filled(
            nodes().filter(|node| alias(*node).is_some()).count(),
            Alias {
                pid: 0,
                name: String::new(),
            },
            "allocate saved XML aliases",
        )?,
    };
    let mut values = table.values.iter_mut();
    let mut aliases = table.aliases.iter_mut();
    for node in nodes() {
        if !in_no_namespace(node) {
            return Err(form("record namespace"));
        }
        if !is_value(&node) && node.tag_name().name() != "propertyNameDictionaryElement" {
            return Err(form("record"));
        }
        let pid = node
            .attribute("pid")
            .and_then(|pid| pid.parse().ok())
            .ok_or_else(|| CodecError::malformed("saved-property record has no valid PID"))?;
        if is_value(&node) {
            if let Some(value) = values.next() {
                *value = SavedValue {
                    pid,
                    stored: stored(ctx, node)?,
                    formula: node
                        .attribute("IsEquation")
                        .is_some_and(|stated| stated != "False"),
                };
            }
        }
        if let Some(name) = alias(node) {
            ctx.retain_bytes(u64_from_index(name.len()), "retain saved XML alias")?;
            if let Some(slot) = aliases.next() {
                *slot = Alias {
                    name: name.to_owned(),
                    pid,
                };
            }
        }
    }
    Ok(table)
}

fn alias<'a>(node: roxmltree::Node<'a, '_>) -> Option<&'a str> {
    node.attribute("name").filter(|name| !name.is_empty())
}

fn in_no_namespace(node: roxmltree::Node<'_, '_>) -> bool {
    node.tag_name().namespace().is_none_or(str::is_empty)
}

fn xml_text<'a>(ctx: &DecodeContext<'_>, bytes: &'a [u8]) -> Result<Cow<'a, str>, CodecError> {
    if let Some(body) = bytes.strip_prefix(&[0xff, 0xfe]) {
        if body.len() % 2 != 0 {
            return Err(CodecError::malformed(
                "saved-property XML has truncated UTF16 text",
            ));
        }
        let maximum = (body.len() / 2)
            .checked_mul(3)
            .ok_or_else(|| CodecError::malformed("saved-property XML text length overflow"))?;
        ctx.retain_bytes(u64_from_index(maximum), "admit saved XML UTF16 text")?;
        return ctx
            .utf16le_text(body, body.len() / 2, false, "decode saved XML UTF16 text")
            .map(Cow::Owned);
    }
    std::str::from_utf8(bytes)
        .map(Cow::Borrowed)
        .map_err(|_| CodecError::malformed("saved-property XML has no supported text encoding"))
}

fn user_defined_fmtid(text: &str) -> bool {
    text.strip_prefix('{')
        .and_then(|text| text.strip_suffix('}'))
        .unwrap_or(text)
        .eq_ignore_ascii_case(USER_DEFINED_FMTID)
}

/// What the property record `node` stores in its one typed child. An `FPVals`
/// element beside it caches the evaluation of a formula.
fn stored(ctx: &DecodeContext<'_>, node: roxmltree::Node<'_, '_>) -> Result<Stored, CodecError> {
    let typed = crate::sole::sole(
        node.children()
            .filter(roxmltree::Node::is_element)
            .filter(|child| !(child.tag_name().name() == "FPVals" && in_no_namespace(*child))),
    );
    let Some(typed) = typed
        .filter(|child| child.tag_name().namespace() == Some(VALUE_NAMESPACE))
        .filter(|child| !child.children().any(|part| part.is_element()))
    else {
        return Ok(Stored::Unread);
    };
    let texts = || {
        typed
            .children()
            .filter(roxmltree::Node::is_text)
            .filter_map(|child| child.text())
    };
    let nil = match typed.tag_name().name() {
        "empty" => Some("empty"),
        "null" => Some("null"),
        _ => None,
    };
    if let Some(kind) = nil {
        let blank = texts().all(|text| text.bytes().all(|byte| b" \t\r\n".contains(&byte)));
        return Ok(if blank && states_only_space(typed) {
            Stored::Nil(kind)
        } else {
            Stored::Unread
        });
    }
    let length = texts()
        .try_fold(0usize, |size, text| size.checked_add(text.len()))
        .ok_or_else(|| CodecError::malformed("saved XML text length overflow"))?;
    ctx.retain_bytes(u64_from_index(length), "retain saved XML scalar")?;
    Ok(scalar(typed.tag_name().name(), texts().collect()))
}

/// Whether `node` has no attribute but an `xml:space` declaration.
fn states_only_space(node: roxmltree::Node<'_, '_>) -> bool {
    node.attributes().all(|attribute| {
        attribute.name() == "space" && attribute.namespace() == Some(roxmltree::NS_XML_URI)
    })
}

/// The scalar that `value` states as the variant type `kind`.
fn scalar(kind: &str, value: String) -> Stored {
    fn integer<T: std::str::FromStr>(text: &str) -> Option<AttributeValue>
    where
        i64: TryFrom<T>,
    {
        let value = text.parse::<T>().ok()?;
        i64::try_from(value).ok().map(AttributeValue::Integer)
    }
    let text = value.trim();
    match kind {
        "lpstr" => Stored::scalar("lpstr", AttributeValue::String(value)),
        "lpwstr" => Stored::scalar("lpwstr", AttributeValue::String(value)),
        "bstr" => Stored::scalar("bstr", AttributeValue::String(value)),
        "i1" => Stored::scalar("i1", integer::<i8>(text)),
        "i2" => Stored::scalar("i2", integer::<i16>(text)),
        "i4" => Stored::scalar("i4", integer::<i32>(text)),
        "i8" => Stored::scalar("i8", integer::<i64>(text)),
        "int" => Stored::scalar("int", integer::<i32>(text)),
        "ui1" => Stored::scalar("ui1", integer::<u8>(text)),
        "ui2" => Stored::scalar("ui2", integer::<u16>(text)),
        "ui4" => Stored::scalar("ui4", integer::<u32>(text)),
        "ui8" => Stored::scalar("ui8", integer::<u64>(text)),
        "uint" => Stored::scalar("uint", integer::<u32>(text)),
        "r4" => Stored::scalar(
            "r4",
            text.parse::<f32>()
                .ok()
                .and_then(|value| AttributeValue::float(f64::from(value))),
        ),
        "r8" => Stored::scalar("r8", text.parse().ok().and_then(AttributeValue::float)),
        "bool" => Stored::scalar("bool", flag(text).map(AttributeValue::Boolean)),
        _ => Stored::Unread,
    }
}

fn flag(text: &str) -> Option<bool> {
    let is_one_of = |words: [&str; 3]| words.iter().any(|word| text.eq_ignore_ascii_case(word));
    if is_one_of(["true", "yes", "1"]) {
        Some(true)
    } else {
        is_one_of(["false", "no", "0"]).then_some(false)
    }
}

/// A stored form the decoder does not read, as opposed to malformed content.
fn form(what: &str) -> CodecError {
    CodecError::NotImplemented(format!("saved-property XML {what} is not read"))
}
