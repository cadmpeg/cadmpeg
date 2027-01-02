// SPDX-License-Identifier: Apache-2.0
//! Decode source attribute chains into typed attribute values, colors, names,
//! and transforms.

#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use crate::ids::{brep_id, IdFormat};
use crate::sab::{AttributeBase, Record, Token};
use crate::units::LEN_TO_MM;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::ids::{AttributeId, IdentityComponent, UnknownId};
use cadmpeg_ir::topology::Color;
use std::collections::HashMap;
use std::ops::ControlFlow;

pub(super) fn collect_attributes<'r>(
    first: i64,
    target: &AttributeTarget,
    mut lookup: impl FnMut(i64) -> Option<&'r Record>,
    mut mark_emitted: impl FnMut(i64) -> bool,
    out: &mut Vec<SourceAttribute>,
    id_cache: &mut super::dense::IdCache,
    format: IdFormat,
) -> Result<(), cadmpeg_core::CodecError> {
    for (index, record) in attribute_chain(first, &mut lookup) {
        if mark_emitted(index) {
            out.push(source_attribute(record, target.clone(), id_cache, format)?);
        }
    }
    Ok(())
}

pub(crate) fn attribute_chain<'r>(
    first: i64,
    mut lookup: impl FnMut(i64) -> Option<&'r Record>,
) -> impl Iterator<Item = (i64, &'r Record)> {
    const INLINE: usize = 8;
    let mut next = Some(first);
    let mut inline = [0_i64; INLINE];
    let mut given = 0_usize;
    let mut overflow = crate::fast_hash::FastSet::<i64>::default();
    std::iter::from_fn(move || {
        let current = next.take()?;
        if inline
            .get(..given.min(INLINE))
            .is_some_and(|seen| seen.contains(&current))
            || (given >= INLINE && !overflow.insert(current))
        {
            return None;
        }
        if let Some(slot) = inline.get_mut(given) {
            *slot = current;
        }
        if given < INLINE {
            if let Some(next) = given.checked_add(1) {
                given = next;
            }
        }
        let record = lookup(current)?;
        next = attribute_next(record);
        Some((current, record))
    })
}

/// The next record in an attribute chain.
pub fn attribute_next(record: &Record) -> Option<i64> {
    record.ref_at(AttributeBase::of(record)?.next_chunk())
}

/// The topology or parent-attribute owner of a current or legacy attribute.
pub fn attribute_owner(record: &Record) -> Option<i64> {
    record.ref_at(AttributeBase::of(record)?.owner_chunk()?)
}

/// One link of the chain from an attribute to the entity that it describes.
/// `host` is the answer for the record where the record is such an entity, and
/// a parent attribute leads on to its own owner.
pub(super) fn host_or_parent<T>(
    host: Option<T>,
    record: Option<&Record>,
) -> ControlFlow<Option<T>, i64> {
    if host.is_some() {
        return ControlFlow::Break(host);
    }
    record
        .filter(|record| record.is_attribute())
        .and_then(attribute_owner)
        .map_or(ControlFlow::Break(None), ControlFlow::Continue)
}

/// The numeric record-index key of an attribute id
/// (`<format>:brep:attribute#<index>`), used to key records derived from that
/// attribute.
#[inline]
pub fn attribute_key(attribute: &SourceAttribute) -> &str {
    let s = attribute.id.as_str();
    let bytes = s.as_bytes();
    let mut i: usize = bytes.len();
    while let Some(prev) = i.checked_sub(1) {
        if bytes.get(prev) == Some(&b'#') {
            return s.get(i..).unwrap_or(s);
        }
        i = prev;
    }
    s
}

/// [`scoped_source_attribute`] with the identities of a whole record table.
pub(super) fn source_attribute(
    record: &Record,
    target: AttributeTarget,
    id_cache: &mut super::dense::IdCache,
    format: IdFormat,
) -> Result<SourceAttribute, cadmpeg_core::CodecError> {
    let id = brep_id!(format, AttributeId, "attribute", record.index);
    scoped_source_attribute(record, id, target, |index| {
        id_cache.for_raw_index(index).as_str().to_owned()
    })
}

/// The neutral attribute of an attribute record. `reference` gives the identity
/// that a record reference names.
pub(super) fn scoped_source_attribute(
    record: &Record,
    id: AttributeId,
    target: AttributeTarget,
    reference: impl FnMut(i64) -> String,
) -> Result<SourceAttribute, cadmpeg_core::CodecError> {
    scoped_source_attribute_tokens(record, record.chunks(), id, target, reference)
}

/// Like [`scoped_source_attribute`], but retains `Token::Ident` / `SubIdent`
/// tokens from `record.tokens` (for records whose text form carries unprefixed
/// counted strings that lex as `(integer length, identifier)` pairs).
pub(super) fn scoped_source_attribute_all_tokens(
    record: &Record,
    id: AttributeId,
    target: AttributeTarget,
    reference: impl FnMut(i64) -> String,
) -> Result<SourceAttribute, cadmpeg_core::CodecError> {
    scoped_source_attribute_tokens(record, record.tokens.iter(), id, target, reference)
}

fn scoped_source_attribute_tokens<'a>(
    record: &Record,
    tokens: impl Iterator<Item = &'a Token>,
    id: AttributeId,
    target: AttributeTarget,
    mut reference: impl FnMut(i64) -> String,
) -> Result<SourceAttribute, cadmpeg_core::CodecError> {
    let mut values = Vec::new();
    values.try_reserve_exact(record.tokens.len()).map_err(|_| {
        cadmpeg_core::CodecError::malformed("attribute value buffer allocation failed")
    })?;
    for token in tokens {
        let value = attribute_value(token, &mut reference).ok_or_else(|| {
            cadmpeg_core::CodecError::malformed(format_args!(
                "attribute record {} ({}) holds a non-finite number",
                record.index, record.name
            ))
        })?;
        values.push(Some(value));
    }
    Ok(SourceAttribute {
        values,
        ..SourceAttribute::new(id, target.into(), record.name.clone())
    })
}

fn attribute_value(
    token: &Token,
    mut format_ref: impl FnMut(i64) -> String,
) -> Option<AttributeValue> {
    Some(match token {
        Token::Char(value) => AttributeValue::Integer(i64::from(*value)),
        Token::Short(value) => AttributeValue::Integer(i64::from(*value)),
        Token::Long(value) | Token::Enum(value) | Token::Int64(value) => {
            AttributeValue::Integer(*value)
        }
        Token::Float(value) => AttributeValue::float(f64::from(*value))?,
        Token::Double(value) => AttributeValue::float(*value)?,
        Token::Str(value) => AttributeValue::String(value.to_owned()),
        Token::True => AttributeValue::Boolean(true),
        Token::False => AttributeValue::Boolean(false),
        Token::Ref(value) => AttributeValue::Reference(format_ref(*value)),
        Token::SubtypeOpen => AttributeValue::String("subtype_open".into()),
        Token::SubtypeClose => AttributeValue::String("subtype_close".into()),
        Token::Position(value) | Token::Vector3(value) => AttributeValue::vector(*value)?,
        Token::Vector2(value) => AttributeValue::vector(*value)?,
        Token::Ident(value) | Token::SubIdent(value) => {
            AttributeValue::String(value.as_str().to_owned())
        }
    })
}

/// Decode a native transform record into an IR affine transform that maps a
/// point `p` to `scale · R · p + t`, with the translation `t` in millimetres.
pub fn decode_transform(record: &Record) -> Option<cadmpeg_ir::transform::Transform> {
    let mut vectors = record.tokens.iter().filter_map(|token| match token {
        Token::Position(value) | Token::Vector3(value) => Some(*value),
        _ => None,
    });
    let scale = record
        .tokens
        .iter()
        .filter_map(|token| match token {
            Token::Double(value) => Some(*value),
            _ => None,
        })
        .next_back()?;
    let (Some(x), Some(y), Some(z), Some(translation), None) = (
        vectors.next(),
        vectors.next(),
        vectors.next(),
        vectors.next(),
        vectors.next(),
    ) else {
        return None;
    };
    if !(scale.is_finite() && scale > 0.0) {
        return None;
    }
    let [x0, x1, x2] = x;
    let [y0, y1, y2] = y;
    let [z0, z1, z2] = z;
    let [t0, t1, t2] = translation;
    cadmpeg_ir::transform::Transform::affine([
        [scale * x0, scale * y0, scale * z0, t0 * LEN_TO_MM],
        [scale * x1, scale * y1, scale * z1, t1 * LEN_TO_MM],
        [scale * x2, scale * y2, scale * z2, t2 * LEN_TO_MM],
    ])
}

/// Storage form and payload-field location of an exact direct-color attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectColorCarrier {
    /// Three normalized f64 channel fields.
    NormalizedRgb {
        /// Payload-field indices of red, green, and blue.
        fields: [usize; 3],
    },
    /// One Autodesk method-and-color packed integer field.
    AutodeskTrueColor {
        /// Payload-field index of the packed integer.
        field: usize,
    },
    /// One decimal-text packed RGB field.
    DecimalRgb {
        /// Payload-field index of the decimal text.
        field: usize,
    },
}

/// A decoded exact direct-color attribute and the carrier that supplied it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DirectAttributeColor {
    /// Opaque neutral RGB color.
    pub color: Color,
    /// Native payload form and field location.
    pub carrier: DirectColorCarrier,
}

fn packed_u32(value: i64) -> Option<u32> {
    u32::try_from(value)
        .ok()
        .or_else(|| i32::try_from(value).ok().map(i32::cast_unsigned))
}

fn packed_rgb(packed: u32) -> Option<Color> {
    let red = u8::try_from((packed >> 16) & 0xff).ok()?;
    let green = u8::try_from((packed >> 8) & 0xff).ok()?;
    let blue = u8::try_from(packed & 0xff).ok()?;
    Some(Color::from_rgba8(red, green, blue, 255))
}

fn direct_attribute_color(record: &Record) -> Option<DirectAttributeColor> {
    let payload = AttributeBase::of(record)?.payload_chunk();
    match record.name.as_str() {
        "rgb_color-st-attrib" => {
            let mut channels = record.chunks().enumerate().skip(payload).filter_map(
                |(field, token)| match token {
                    Token::Double(value) => Some((field, *value)),
                    _ => None,
                },
            );
            let channels = [
                channels.next(),
                channels.next(),
                channels.next(),
                channels.next(),
                channels.next(),
            ];
            let [(r_field, r), (g_field, g), (b_field, b)] = match channels {
                [Some(red), Some(green), Some(blue), None, None] => [red, green, blue],
                [Some(red), Some(green), Some(blue), Some((_, 1.0)), None] => [red, green, blue],
                _ => return None,
            };
            if ![r, g, b]
                .into_iter()
                .all(|value| (0.0..=1.0).contains(&value))
            {
                return None;
            }
            Some(DirectAttributeColor {
                color: Color::new(r, g, b, 1.0)?,
                carrier: DirectColorCarrier::NormalizedRgb {
                    fields: [r_field, g_field, b_field],
                },
            })
        }
        "truecolor-adesk-attrib" => {
            let (field, packed) = record
                .chunks()
                .enumerate()
                .skip(payload)
                .filter_map(|(field, token)| match token {
                    Token::Int64(value) | Token::Long(value) => Some((field, *value)),
                    _ => None,
                })
                .last()?;
            let packed = packed_u32(packed)?;
            if packed >> 24 != 0xc2 {
                return None;
            }
            Some(DirectAttributeColor {
                color: packed_rgb(packed)?,
                carrier: DirectColorCarrier::AutodeskTrueColor { field },
            })
        }
        "entatt_color-bt-attrib" => {
            let (field, text) = record
                .chunks()
                .enumerate()
                .skip(payload)
                .filter_map(|(field, token)| match token {
                    Token::Str(value) => Some((field, value.as_str())),
                    _ => None,
                })
                .last()?;
            if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            let packed = text
                .parse::<u32>()
                .ok()
                .filter(|value| *value <= 0xff_ffff)?;
            Some(DirectAttributeColor {
                color: packed_rgb(packed)?,
                carrier: DirectColorCarrier::DecimalRgb { field },
            })
        }
        _ => None,
    }
}

/// The first well-formed exact direct-color carrier on an attribute chain.
pub fn attribute_chain_color_carrier<'a>(
    entity: &Record,
    by_index: impl FnMut(i64) -> Option<&'a Record>,
) -> Option<(&'a Record, DirectAttributeColor)> {
    attribute_chain(entity.ref_at(0)?, by_index)
        .find_map(|(_, record)| direct_attribute_color(record).map(|color| (record, color)))
}

/// The first well-formed exact direct color on `entity`'s attribute chain.
pub fn attribute_chain_color(
    entity: &Record,
    by_index: &HashMap<i64, &Record, impl std::hash::BuildHasher>,
) -> Option<Color> {
    attribute_chain_color_carrier(entity, |index| by_index.get(&index).copied())
        .map(|(_, decoded)| decoded.color)
}

/// The first non-empty name attribute on `entity`'s attribute chain.
pub fn attribute_chain_name(
    entity: &Record,
    by_index: &HashMap<i64, &Record, impl std::hash::BuildHasher>,
) -> Option<String> {
    attribute_chain_name_text(entity, by_index).map(str::to_owned)
}

pub(crate) fn attribute_chain_name_text<'a>(
    entity: &Record,
    by_index: &HashMap<i64, &'a Record, impl std::hash::BuildHasher>,
) -> Option<&'a str> {
    attribute_chain_name_with(entity, |index| by_index.get(&index).copied())
}

pub(super) fn attribute_chain_name_with<'a>(
    entity: &Record,
    by_index: impl FnMut(i64) -> Option<&'a Record>,
) -> Option<&'a str> {
    attribute_chain(entity.ref_at(0)?, by_index)
        .filter(|(_, record)| record.name == "string_attrib-name_attrib-gen-attrib")
        .find_map(|(_, record)| {
            let mut values = record.tokens.iter().rev().filter_map(|token| match token {
                Token::Str(value) => Some(value.as_str()),
                _ => None,
            });
            let value = values.next()?;
            (values.next() == Some("name") && !value.is_empty()).then_some(value)
        })
}

pub(super) const UNNAMED_RECORD: &str = "untyped-record";

/// The kind that a preserved record has in its identity.
pub(super) fn unknown_record_kind(
    rec: &Record,
) -> Result<IdentityComponent, cadmpeg_core::CodecError> {
    let head = if rec.head().is_empty() {
        UNNAMED_RECORD
    } else {
        rec.head()
    };
    IdentityComponent::try_new(head.to_owned()).map_err(|error| {
        cadmpeg_core::CodecError::malformed(format_args!(
            "invalid ASM source identity component: {error}"
        ))
    })
}

/// The `UnknownId` for a preserved carrier record. Shared by the passthrough
/// `UnknownRecord` and any `SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown)` that links to it, so the
/// reference resolves under validation.
pub fn unknown_record_id(
    rec: &Record,
    format: IdFormat,
) -> Result<UnknownId, cadmpeg_core::CodecError> {
    let kind = unknown_record_kind(rec)?;
    Ok(UnknownId::from(format.try_brep_identity(&kind, rec.index)?))
}

#[cfg(test)]
mod tests {
    use super::decode_transform;
    use crate::sab::{Record, Token};

    fn transform_record(scale: f64, x: [f64; 3]) -> Record {
        Record {
            index: 0,
            name: "transform".into(),
            tokens: vec![
                Token::Vector3(x),
                Token::Vector3([0.0, 1.0, 0.0]),
                Token::Vector3([0.0, 0.0, 1.0]),
                Token::Position([0.0, 0.0, 0.0]),
                Token::Double(scale),
            ]
            .into(),
            offset: 0,
            len: 0,
        }
    }

    #[test]
    fn transform_scale_multiplies_the_linear_block_and_leaves_the_translation() {
        let mut record = transform_record(10.0, [1.0, 0.0, 0.0]);
        let mut tokens = record.tokens.to_vec();
        tokens[3] = Token::Position([3.0, -2.0, 1.0]);
        record.tokens = tokens.into();
        let rows = decode_transform(&record).unwrap().affine_rows();
        assert_eq!(
            rows,
            [
                [10.0, 0.0, 0.0, 30.0],
                [0.0, 10.0, 0.0, -20.0],
                [0.0, 0.0, 10.0, 10.0],
            ]
        );
    }
}
