// SPDX-License-Identifier: Apache-2.0
//! Mate records of a `Contents/Config-N-MatesList` section
//! (`docs/formats/sldprt.md` §11.3).
//!
//! The section is a part of an MFC `CArchive` object graph. The reader does not
//! walk the graph. It finds each mate by the shape of its head and reads the
//! fields at fixed distances from the end of the mate name.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{IdentityKey, OccurrenceId};
use cadmpeg_ir::scalar::FiniteReal;
use serde::Serialize;

use crate::framed_string::read_framed_string;
use crate::layout::mate_angle_tail as angle_tail;
use crate::layout::mate_concentric_tail as concentric_tail;
use crate::layout::mate_distance_tail as distance_tail;
use crate::layout::mate_list_compact_header as compact_header;
use crate::layout::mate_list_header as list_header;
use crate::layout::mate_name_tail as name_tail;
use crate::layout::mate_operand_head as operand_head;
use crate::layout::mate_parameter_value as parameter_value;

use super::METRES_TO_MILLIMETRES;

pub(super) mod sides;

/// The native arena that holds the mate records.
pub(super) const ARENA: &str = "assembly_mates";

/// Class-name prefix of a mate record.
const CLASS_PREFIX: &[u8] = b"moMate";
/// The longest class name the reader admits.
// resource-cap: MAX_CLASS_NAME = 1
const MAX_CLASS_NAME: usize = 64;
/// Opening of a new-class tag.
const NEW_CLASS: [u8; 2] = [0xff, 0xff];
/// Marker of a framed string.
const STRING_MARKER: [u8; 3] = [0xff, 0xfe, 0xff];
/// The bit that marks a class reference tag.
const CLASS_REFERENCE: u16 = 0x8000;
/// The mate classes whose value is the record's `D1` parameter.
const DISTANCE_CLASS: &str = "moMateDistanceDim_c";
const ANGLE_CLASS: &str = "moMatePlanarAngleDim_c";
/// The mate class whose record ends with the rotation lock.
const CONCENTRIC_CLASS: &str = "moMateConcentric";
/// A framed string that holds `D1`.
const VALUE_PARAMETER_NAME: [u8; 8] = [0xff, 0xfe, 0xff, 0x02, b'D', 0, b'1', 0];

/// The relative sense a mate states for its references.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum MateAlignment {
    /// The record states no sense.
    None,
    /// The same sense.
    Aligned,
    /// Opposite senses.
    AntiAligned,
}

/// One component instance a mate names.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct MateComponent {
    /// The stored text, `<instance name>@<assembly name>`.
    pub(super) instance: String,
    /// The occurrence of that instance name in the assembly of the document.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) occurrence: Option<OccurrenceId>,
}

/// One mate in native terms.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct MateRecord {
    pub(super) id: String,
    /// `N` of the `Contents/Config-N-MatesList` section.
    pub(super) configuration: u32,
    /// The position of the mate in its list.
    pub(super) ordinal: u32,
    /// The identifier the mate record stores.
    pub(super) source_id: u32,
    pub(super) name: String,
    /// The mate class name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) class: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) suppressed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) alignment: Option<MateAlignment>,
    /// The item count of the operand list. A reference to geometry of the
    /// assembly itself is not in that list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) operand_count: Option<u32>,
    /// The component instances the record names, in stored order.
    pub(super) components: Vec<MateComponent>,
    /// The value of a distance mate, in millimetres.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) distance: Option<FiniteReal>,
    /// The value of an angle mate, in radians.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) angle: Option<FiniteReal>,
    /// Whether the dimension of a distance or angle mate is flipped.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) dimension_flip: Option<bool>,
    /// Whether a concentric mate locks the rotation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) lock_rotation: Option<bool>,
    /// The sides of the record, in stored order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) sides: Vec<sides::MateSide>,
}

/// The mates read from the mate lists of a document.
#[derive(Debug, Default)]
pub(super) struct Mates {
    pub(super) records: Vec<MateRecord>,
    /// Each fact the reader did not read, in section order.
    pub(super) unread: Vec<String>,
    /// The mates whose dimension flip is read, in section order.
    pub(super) flips_assumed: Vec<String>,
}

/// The occurrence of each instance name that the assembly of the document
/// places, or `None` where two instances share the name.
pub(super) type InstanceNames = BTreeMap<String, Option<OccurrenceId>>;

/// The head of one mate record in a list.
struct Head {
    /// The offset of the record's class tag.
    start: usize,
    /// The offset after the mate name.
    name_end: usize,
    name: String,
    source_id: u32,
    class: ClassTag,
}

/// How a record states its class.
enum ClassTag {
    /// The class is declared here, with this name.
    Declared(String),
    /// A reference to a class declared earlier, by its map index.
    Reference(u16),
}

/// The operand-list head of a record.
struct Operands {
    alignment: u16,
    count: u32,
}

/// Read the mates of the list of configuration `configuration` into `mates`.
pub(super) fn read_list(
    ctx: &DecodeContext<'_>,
    configuration: u32,
    bytes: &[u8],
    instances: &InstanceNames,
    mates: &mut Mates,
) -> Result<(), CodecError> {
    let list = format!("mate list {configuration}");
    let heads = heads(ctx, bytes)?;
    let compact = bytes.len() == compact_header::LEN
        || bytes.get(compact_header::LEN..compact_header::LEN + NEW_CLASS.len())
            == Some(NEW_CLASS.as_slice());
    let (base, declared, header_len) = if compact {
        (
            None,
            View::u16_le_at(bytes, compact_header::MATE_COUNT),
            compact_header::LEN,
        )
    } else {
        (
            View::u32_le_at(bytes, list_header::CLASS_MAP_BASE),
            View::u16_le_at(bytes, list_header::MATE_COUNT),
            list_header::LEN,
        )
    };
    let Some(declared) = declared else {
        mates
            .unread
            .push(format!("{list}: the header is cut short"));
        return Ok(());
    };
    if heads.len() != usize::from(declared) {
        mates.unread.push(format!(
            "{list}: the header counts {declared} mate(s) and {} are found",
            heads.len()
        ));
    }
    // The first record declares the first class of the list, which takes the
    // map index that the header states. A later declaration takes an index the
    // reader does not count, so a reference resolves only to the first class,
    // or to the one other mate class declared before it.
    let first_reference = heads
        .first()
        .filter(|head| head.start == header_len)
        .and_then(|head| match &head.class {
            ClassTag::Declared(name) => base
                .and_then(|base| u16::try_from(base).ok())
                .filter(|base| *base < CLASS_REFERENCE - 1)
                .map(|base| (base | CLASS_REFERENCE, name.clone())),
            ClassTag::Reference(_) => None,
        });
    // A compact list states no class-map index, so the reader finds and reads
    // its sides but resolves no class reference to the first wrapper class.
    let mut sides = heads
        .first()
        .and_then(|head| sides::SideReader::new(bytes, base, head));
    let mut later_classes = Vec::<String>::new();
    for (index, head) in heads.iter().enumerate() {
        ctx.charge_entities(1, "read SolidWorks mate record")?;
        let ordinal = u32::try_from(index)
            .map_err(|_| CodecError::malformed("SolidWorks mate ordinal exceeds u32"))?;
        let end = heads.get(index + 1).map_or(bytes.len(), |next| next.start);
        let label = format!("{list} mate {}", head.name);
        let class = match &head.class {
            ClassTag::Declared(name) => {
                let first = first_reference.as_ref().map(|(_, first)| first);
                if first != Some(name) && !later_classes.contains(name) {
                    later_classes.push(name.clone());
                }
                Some(name.clone())
            }
            ClassTag::Reference(tag) => match (&first_reference, later_classes.as_slice()) {
                (Some((first_tag, name)), _) if first_tag == tag => Some(name.clone()),
                (Some(_), [only]) => Some(only.clone()),
                _ => None,
            },
        };
        if class.is_none() {
            mates.unread.push(format!("{label}: mate class"));
        }

        let operands = operands(bytes, head.name_end, end);
        let suppressed = bytes
            .get(..end)
            .and_then(|record| record.get(head.name_end + name_tail::SUPPRESSED))
            .and_then(|value| match value {
                0 => Some(false),
                1 => Some(true),
                _ => None,
            });
        if suppressed.is_none() {
            mates.unread.push(format!("{label}: suppression"));
        }
        let (mut alignment, mut operand_count) = (None, None);
        match &operands {
            Some(operands) => {
                operand_count = Some(operands.count);
                alignment = match operands.alignment {
                    0 => Some(MateAlignment::None),
                    1 => Some(MateAlignment::Aligned),
                    2 => Some(MateAlignment::AntiAligned),
                    _ => None,
                };
                if alignment.is_none() {
                    mates.unread.push(format!("{label}: alignment"));
                }
            }
            None => mates
                .unread
                .push(format!("{label}: alignment and operand count")),
        }

        let components = instance_texts(ctx, bytes, head.name_end, end)?
            .into_iter()
            .map(|instance| {
                let occurrence = instance
                    .split_once('@')
                    .and_then(|(name, _)| instances.get(name))
                    .cloned()
                    .flatten();
                if occurrence.is_none() {
                    mates
                        .unread
                        .push(format!("{label}: occurrence of {instance}"));
                }
                MateComponent {
                    instance,
                    occurrence,
                }
            })
            .collect::<Vec<_>>();
        // An operand without a component name is geometry of the assembly or
        // a form the reader does not know.
        if let Some(count) = operand_count {
            let named = u64_from_index(components.len());
            if named != u64::from(count) {
                mates.unread.push(format!(
                    "{label}: {count} operand(s) and {named} component name(s)"
                ));
            }
        }

        let record = bytes.get(head.name_end..end).unwrap_or_default();
        let (mut distance, mut angle) = (None, None);
        let (mut dimension_flip, mut lock_rotation) = (None, None);
        match class.as_deref() {
            Some(DISTANCE_CLASS) => {
                distance = parameter(bytes, head.name_end, end)
                    .and_then(|metres| FiniteReal::new(metres * METRES_TO_MILLIMETRES));
                if distance.is_none() {
                    mates.unread.push(format!("{label}: distance"));
                }
                dimension_flip = distance_flip(record);
                if dimension_flip.is_none() {
                    mates.unread.push(format!("{label}: dimension flip"));
                }
            }
            Some(ANGLE_CLASS) => {
                angle = parameter(bytes, head.name_end, end).and_then(FiniteReal::new);
                if angle.is_none() {
                    mates.unread.push(format!("{label}: angle"));
                }
                dimension_flip = angle_flip(record);
                if dimension_flip.is_none() {
                    mates.unread.push(format!("{label}: dimension flip"));
                }
            }
            Some(CONCENTRIC_CLASS) => {
                lock_rotation = rotation_lock(record);
                if lock_rotation.is_none() {
                    mates.unread.push(format!("{label}: rotation lock"));
                }
            }
            _ => {}
        }
        if dimension_flip.is_some() {
            mates.flips_assumed.push(label.clone());
        }

        let listed = operand_count.and_then(|count| usize::try_from(count).ok());
        let sides = match (&mut sides, listed) {
            (Some(reader), Some(listed)) => reader.read(ctx, bytes, head.name_end, end, listed)?,
            _ => Vec::new(),
        };
        for (side, stored) in sides.iter().enumerate() {
            if stored.class.is_none() {
                mates.unread.push(format!(
                    "{label}: wrapper class of side {}",
                    side.saturating_add(1)
                ));
            }
        }

        let key = IdentityKey::encode_segment(&format!("{configuration}-{ordinal}"));
        mates.records.push(MateRecord {
            id: format!("sldprt:assembly:mate#{}", key.as_str()),
            configuration,
            ordinal,
            source_id: head.source_id,
            name: head.name.clone(),
            class,
            suppressed,
            alignment,
            operand_count,
            components,
            distance,
            angle,
            dimension_flip,
            lock_rotation,
            sides,
        });
    }
    Ok(())
}

/// The offsets of the framed-string markers in `start..end`.
fn markers(bytes: &[u8], start: usize, end: usize) -> impl Iterator<Item = usize> + '_ {
    bytes
        .get(start..end)
        .unwrap_or_default()
        .windows(STRING_MARKER.len())
        .enumerate()
        .filter(|(_, window)| *window == STRING_MARKER)
        .map(move |(offset, _)| start + offset)
}

/// The framed string at `offset` and the offset after it, or `None` for bytes
/// that frame no string.
fn string_at(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    offset: usize,
) -> Result<Option<(String, usize)>, CodecError> {
    let Some(rest) = bytes.get(offset..) else {
        return Ok(None);
    };
    let mut view = View::over_retained(rest);
    match read_framed_string(ctx, &mut view) {
        Ok(Some(text)) => Ok(Some((text.value, offset + view.position()))),
        Ok(None) => Ok(None),
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Err(_) => Ok(None),
    }
}

/// The record heads of a list, in stored order.
///
/// A head is a class tag, a class reference to the name object, the mate name,
/// and the name tail. A record whose class is a reference must also hold the
/// operand-list head, which tells it from another named object.
fn heads(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<Vec<Head>, CodecError> {
    let mut heads = Vec::new();
    for offset in markers(bytes, 0, bytes.len()) {
        let Some(tag_end) = offset.checked_sub(2) else {
            continue;
        };
        if !View::u16_le_at(bytes, tag_end).is_some_and(is_class_reference) {
            continue;
        }
        let Some(&units) = bytes.get(offset + STRING_MARKER.len()) else {
            continue;
        };
        if units == 0 || units == u8::MAX {
            continue;
        }
        let name_end = offset + STRING_MARKER.len() + 1 + 2 * usize::from(units);
        if !has_name_tail(bytes, name_end) {
            continue;
        }
        let Some(source_id) = View::u32_le_at(bytes, name_end + name_tail::SOURCE_ID) else {
            continue;
        };
        // A parameter has the same name tail and the identifier `-1`.
        if source_id == u32::MAX {
            continue;
        }
        let (start, class) = if let Some((start, name)) = declaration_ending_at(bytes, tag_end) {
            (start, ClassTag::Declared(name))
        } else {
            let Some(start) = tag_end.checked_sub(2) else {
                continue;
            };
            let Some(tag) = View::u16_le_at(bytes, start).filter(|tag| is_class_reference(*tag))
            else {
                continue;
            };
            if operands(bytes, name_end, bytes.len()).is_none() {
                continue;
            }
            (start, ClassTag::Reference(tag))
        };
        let Some((name, _)) = string_at(ctx, bytes, offset)? else {
            continue;
        };
        heads.push(Head {
            start,
            name_end,
            name,
            source_id,
            class,
        });
    }
    Ok(heads)
}

fn is_class_reference(tag: u16) -> bool {
    tag & CLASS_REFERENCE != 0 && tag != u16::MAX
}

fn has_name_tail(bytes: &[u8], name_end: usize) -> bool {
    View::u32_le_at(bytes, name_end + name_tail::MARK) == Some(name_tail::MARK_VALUE)
        && View::u32_le_at(bytes, name_end + name_tail::ZERO) == Some(name_tail::ZERO_VALUE)
}

/// The mate class declared by the new-class tag that ends at `end`, with the
/// offset of the tag.
fn declaration_ending_at(bytes: &[u8], end: usize) -> Option<(usize, String)> {
    (CLASS_PREFIX.len()..=MAX_CLASS_NAME).find_map(|length| {
        // The tag is `ff ff`, a schema word, a length word, and the name.
        let start = end.checked_sub(length + 6)?;
        if bytes.get(start..start + NEW_CLASS.len())? != NEW_CLASS
            || usize::from(View::u16_le_at(bytes, start + 4)?) != length
        {
            return None;
        }
        let name = bytes.get(start + 6..end)?;
        if !name.starts_with(CLASS_PREFIX)
            || !name
                .iter()
                .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
        {
            return None;
        }
        Some((start, std::str::from_utf8(name).ok()?.to_owned()))
    })
}

/// The operand-list head of the record whose name ends at `name_end`, or
/// `None` where the record does not have the form of §11.3.
fn operands(bytes: &[u8], name_end: usize, end: usize) -> Option<Operands> {
    let record = bytes.get(..end)?;
    let head = name_end + name_tail::LEN;
    let zero_pair = head + operand_head::ZERO_PAIR;
    if record.get(zero_pair..zero_pair + operand_head::ZERO_PAIR_VALUE.len())?
        != operand_head::ZERO_PAIR_VALUE
        || *record.get(head + operand_head::FLAG)? > 1
        || View::u32_le_at(record, head + operand_head::ZERO)? != operand_head::ZERO_VALUE
        // The first operand follows the head.
        || record.len() <= head + operand_head::LEN
    {
        return None;
    }
    let count = View::u32_le_at(record, head + operand_head::COUNT)?;
    // Each operand holds at least its two-byte class tag.
    if count == 0 || u64::from(count) > u64_from_index((end - head) / 2) {
        return None;
    }
    Some(Operands {
        alignment: View::u16_le_at(record, head + operand_head::ALIGNMENT)?,
        count,
    })
}

/// The component instance texts of a record: each framed string with one `@`
/// whose instance name ends in `-<number>`. A text with two `@` names a
/// feature of an instance.
fn instance_texts(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    start: usize,
    end: usize,
) -> Result<Vec<String>, CodecError> {
    let mut texts = Vec::new();
    for offset in markers(bytes, start, end) {
        let Some((text, _)) = string_at(ctx, bytes, offset)? else {
            continue;
        };
        if is_instance_text(&text) {
            texts.push(text);
        }
    }
    Ok(texts)
}

/// Whether `text` is `<instance name>@<assembly name>` with an instance name
/// that ends in `-<number>`.
fn is_instance_text(text: &str) -> bool {
    let Some((instance, assembly)) = text.split_once('@') else {
        return false;
    };
    let numbered = instance.rsplit_once('-').is_some_and(|(name, number)| {
        !name.is_empty() && !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
    });
    numbered && !assembly.is_empty() && !assembly.contains('@')
}

/// The value of the one `D1` parameter of a record.
fn parameter(bytes: &[u8], start: usize, end: usize) -> Option<f64> {
    let record = bytes.get(..end)?;
    let mut values = markers(record, start, end).filter_map(|offset| {
        if record.get(offset..offset + VALUE_PARAMETER_NAME.len())? != VALUE_PARAMETER_NAME {
            return None;
        }
        let name_end = offset + VALUE_PARAMETER_NAME.len();
        if !has_name_tail(record, name_end)
            || View::u32_le_at(record, name_end + name_tail::SOURCE_ID)? != u32::MAX
        {
            return None;
        }
        View::f64_le_at(record, name_end + parameter_value::VALUE)
    });
    let value = values.next()?;
    values.next().is_none().then_some(value)
}

/// The last `length` bytes of a record.
fn tail(record: &[u8], length: usize) -> Option<&[u8]> {
    record.get(record.len().checked_sub(length)?..)
}

/// The rotation lock at the end of a concentric record.
fn rotation_lock(record: &[u8]) -> Option<bool> {
    let tail = tail(record, concentric_tail::LEN)?;
    if tail.get(concentric_tail::EMPTY_STRINGS..concentric_tail::LOCK_ROTATION)?
        != concentric_tail::EMPTY_STRINGS_VALUE
        || View::u32_le_at(tail, concentric_tail::END_MARK)? != concentric_tail::END_MARK_VALUE
    {
        return None;
    }
    match View::u32_le_at(tail, concentric_tail::LOCK_ROTATION)? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// The dimension flip near the end of a distance record. The stored word is
/// `1` for a dimension that is not flipped.
fn distance_flip(record: &[u8]) -> Option<bool> {
    let tail = tail(record, distance_tail::LEN)?;
    if tail.get(distance_tail::CLOSE..distance_tail::LEN)? != distance_tail::CLOSE_VALUE {
        return None;
    }
    flipped(u32::from(View::u16_le_at(tail, distance_tail::UNFLIPPED)?))
}

/// The dimension flip near the end of an angle record. The stored word is
/// `1` for a dimension that is not flipped.
fn angle_flip(record: &[u8]) -> Option<bool> {
    let tail = tail(record, angle_tail::LEN)?;
    if View::u32_le_at(tail, angle_tail::LEAD)? != angle_tail::LEAD_VALUE
        || tail.get(angle_tail::UNIT_PAIR..angle_tail::LEN)? != angle_tail::UNIT_PAIR_VALUE
    {
        return None;
    }
    flipped(View::u32_le_at(tail, angle_tail::UNFLIPPED)?)
}

fn flipped(unflipped: u32) -> Option<bool> {
    match unflipped {
        0 => Some(true),
        1 => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
