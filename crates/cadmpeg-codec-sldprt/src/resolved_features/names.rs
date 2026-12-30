//! Object name and class declaration records.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{is_class_token, NAME_MARKER};
use crate::declaration::{schema_one_declarations, Declaration};
use crate::framed_string::text_range;
use crate::records::ObjectId;
use crate::records::{FeatureInputClass, FeatureInputName, FeatureInputOperandKind};
use std::ops::Range;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;

fn record_id(family: &'static str, lane_key: &str, offset: usize) -> String {
    format!("sldprt:feature-input:{family}#{lane_key}:{offset}")
}

pub(super) fn operand_kind_name(kind: FeatureInputOperandKind) -> NonBlankString {
    match kind {
        FeatureInputOperandKind::D6 => cadmpeg_core::nonblank_literal!("d6"),
        FeatureInputOperandKind::E1 => cadmpeg_core::nonblank_literal!("e1"),
        FeatureInputOperandKind::Native(tag) => {
            let [first, second] = tag.value().to_le_bytes();
            NonBlankString::prefixed(
                cadmpeg_core::text::NonWhitespaceChar::hex_digit(first.rotate_right(4) & 0x0f),
                format_args!("{:x}{second:02x}", first & 0x0f),
            )
        }
    }
}

pub(crate) fn object_names(
    _ctx: &DecodeContext<'_>,
    payload: &[u8],
    parent: &str,
) -> Result<Vec<FeatureInputName>, cadmpeg_core::CodecError> {
    let lane_key = parent.rsplit_once('#').map_or(parent, |(_, key)| key);
    let mut names = Vec::new();
    for (offset, object_id, units) in payload_name_candidates(payload) {
        let decoded =
            match cadmpeg_core::decode::utf16le_text(units, units.chunks_exact(2).len(), false) {
                Ok(text) => text,
                Err(cadmpeg_core::CodecError::Malformed(_)) => continue,
                Err(error) => return Err(error),
            };
        if decoded.chars().any(char::is_control) {
            continue;
        }
        let ordinal = u32::try_from(names.len()).map_err(|_| {
            cadmpeg_core::CodecError::malformed("SLDPRT feature input name ordinal overflows u32")
        })?;
        names.push(FeatureInputName {
            id: record_id("name", lane_key, offset),
            parent: parent.to_owned(),
            ordinal,
            offset: u64_from_index(offset),
            object_id,
            value: decoded,
        });
    }
    Ok(names)
}

fn decimal_matches(text: &str, value: usize) -> bool {
    !text.is_empty()
        && (text == "0" || !text.starts_with('0'))
        && text.bytes().all(|byte| byte.is_ascii_digit())
        && text.parse::<usize>() == Ok(value)
}

fn native_id_matches(id: &str, family: &str, lane_key: &str, offset: usize) -> bool {
    id.strip_prefix(family)
        .and_then(|tail| tail.strip_prefix(lane_key))
        .and_then(|tail| tail.strip_prefix(':'))
        .is_some_and(|tail| decimal_matches(tail, offset))
}

/// The marker that opens every object-name record of a lane: the lane's
/// name class token, then the UTF-16 name prefix.
pub(crate) fn name_marker(payload: &[u8]) -> [u8; 5] {
    let mut name_marker = [0; 5];
    name_marker.copy_from_slice(NAME_MARKER);
    if let Some(token) = name_class_token(payload) {
        name_marker[..2].copy_from_slice(&token.to_le_bytes());
    }
    name_marker
}

/// The most UTF-16 code units of an object's name.
const NAME_UNITS_MAX: usize = 128;

/// The code units of the name behind the two bytes of the class token at `token_at`.
pub(super) fn object_name(payload: &[u8], token_at: usize) -> Option<Range<usize>> {
    text_range(payload, token_at.checked_add(size_of::<u16>())?).filter(|text| {
        text.len()
            .checked_div(2)
            .is_some_and(|units| (1..=NAME_UNITS_MAX).contains(&units))
    })
}

/// Where the name behind the class token at `token_at` ends.
pub(super) fn name_end(payload: &[u8], token_at: usize) -> Option<usize> {
    text_range(payload, token_at.checked_add(size_of::<u16>())?).map(|text| text.end)
}

fn payload_name_candidates(
    payload: &[u8],
) -> impl Iterator<Item = (usize, Option<ObjectId>, &[u8])> {
    let finder = memchr::memmem::Finder::new(&name_marker(payload)).into_owned();
    let mut cursor = 0usize;
    std::iter::from_fn(move || {
        let relative = finder.find(payload.get(cursor..)?)?;
        let offset = cursor.checked_add(relative)?;
        cursor = offset.checked_add(1)?;
        Some(offset)
    })
    .filter_map(move |offset| {
        let text = object_name(payload, offset)?;
        let units = payload.get(text.clone())?;
        let object_id = text
            .end
            .checked_add(8)
            .and_then(|position| View::u32_le_at(payload, position))
            .and_then(|value| ObjectId::try_from(value).ok());
        Some((offset, object_id, units))
    })
}

fn payload_names(payload: &[u8]) -> impl Iterator<Item = (usize, Option<ObjectId>, &[u8])> {
    payload_name_candidates(payload).filter(|(_, _, units)| {
        std::char::decode_utf16(cadmpeg_core::decode::utf16le_units(units))
            .all(|character| character.is_ok_and(|character| !character.is_control()))
    })
}

fn records_match_expected<A, E>(
    parent: &str,
    family: &str,
    actual: &[A],
    mut expected: impl Iterator<Item = E>,
    meta: impl Fn(&A) -> (&str, &str, u32, u64),
    matches_extra: impl Fn(&A, E) -> (usize, bool),
) -> bool {
    let lane_key = parent.rsplit_once('#').map_or(parent, |(_, key)| key);
    let matches = actual.iter().enumerate().all(|(ordinal, record)| {
        expected.next().is_some_and(|item| {
            let (id, record_parent, record_ordinal, record_offset) = meta(record);
            let (offset, extra_ok) = matches_extra(record, item);
            native_id_matches(id, family, lane_key, offset)
                && record_parent == parent
                && u32::try_from(ordinal) == Ok(record_ordinal)
                && u64::try_from(offset) == Ok(record_offset)
                && extra_ok
        })
    });
    matches && expected.next().is_none()
}

pub(crate) fn class_declarations_match(
    payload: &[u8],
    parent: &str,
    classes: &[FeatureInputClass],
) -> bool {
    records_match_expected(
        parent,
        "sldprt:feature-input:class#",
        classes,
        schema_one_declarations(payload),
        |actual| (&actual.id, &actual.parent, actual.ordinal, actual.offset),
        |actual, Declaration { offset, name, .. }| (offset, actual.name == name),
    )
}

pub(crate) fn object_names_structure_match(
    payload: &[u8],
    parent: &str,
    names: &[FeatureInputName],
) -> bool {
    records_match_expected(
        parent,
        "sldprt:feature-input:name#",
        names,
        payload_names(payload),
        |actual| (&actual.id, &actual.parent, actual.ordinal, actual.offset),
        |actual, (offset, object_id, _)| (offset, actual.object_id == object_id),
    )
}

pub(crate) fn first_object_name_value_mismatch<'a>(
    payload: &'a [u8],
    names: &'a [FeatureInputName],
) -> Option<(usize, &'a FeatureInputName, &'a [u8])> {
    names
        .iter()
        .zip(payload_names(payload))
        .enumerate()
        .find_map(|(index, (actual, (_, _, units)))| {
            let expected = std::char::decode_utf16(cadmpeg_core::decode::utf16le_units(units));
            if actual.value.chars().eq(expected.filter_map(Result::ok)) {
                None
            } else {
                Some((index, actual, units))
            }
        })
}

/// Lane-scoped repeated-class token carried by every feature-name record.
///
/// The token is established by the first name record in the lane: the first
/// class declaration directly followed by a repeated-class token and the
/// UTF-16 name prefix `ff fe ff`.
fn name_class_token(payload: &[u8]) -> Option<u16> {
    schema_one_declarations(payload).find_map(|declaration| {
        let token_offset = declaration.body()?;
        let token = View::u16_le_at(payload, token_offset)?;
        if !is_class_token(token) {
            return None;
        }
        object_name(payload, token_offset).map(|_| token)
    })
}

pub(crate) fn class_declarations(
    payload: &[u8],
    parent: &str,
) -> Result<Vec<FeatureInputClass>, cadmpeg_core::CodecError> {
    let lane_key = parent.rsplit_once('#').map_or(parent, |(_, key)| key);
    let mut classes = Vec::new();
    for (ordinal, declaration) in schema_one_declarations(payload).enumerate() {
        let ordinal = u32::try_from(ordinal).map_err(|_| {
            cadmpeg_core::CodecError::malformed("SLDPRT feature input class ordinal overflows u32")
        })?;
        classes.push(FeatureInputClass {
            id: record_id("class", lane_key, declaration.offset),
            parent: parent.to_owned(),
            ordinal,
            offset: u64_from_index(declaration.offset),
            name: declaration.name.to_owned(),
        });
    }
    Ok(classes)
}

pub(super) fn configuration(section: &str) -> Option<String> {
    configuration_span(section).map(|span| section[span].to_owned())
}

pub(crate) fn renumbered_section(section: &str, configuration: &str) -> Option<String> {
    let span = configuration_span(section)?;
    Some(format!(
        "{}{configuration}{}",
        &section[..span.start],
        &section[span.end..]
    ))
}

fn configuration_span(section: &str) -> Option<std::ops::Range<usize>> {
    let start = section.find("Config-")?.checked_add("Config-".len())?;
    let tail = &section[start..];
    let end = tail
        .find("-ResolvedFeatures")
        .or_else(|| tail.find('/'))
        .unwrap_or(tail.len());
    start
        .checked_add(end)
        .filter(|_| end > 0)
        .map(|stop| start..stop)
}
