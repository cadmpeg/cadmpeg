// SPDX-License-Identifier: Apache-2.0
//! Mate records of a `Contents/Config-N-MatesList` section
//! (`docs/formats/sldprt.md` §11.3).
//!
//! The section is a part of an MFC `CArchive` object graph. The reader does not
//! walk the graph. It finds each mate by the shape of its head and reads the
//! fields at fixed distances from the end of the mate name.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{IdentityKey, OccurrenceId};
use cadmpeg_ir::scalar::FiniteReal;
use serde::Serialize;

use crate::declaration::declarations;
use crate::framed_string::string_at;
use crate::layout::mate_angle_tail as angle_tail;
use crate::layout::mate_concentric_tail as concentric_tail;
use crate::layout::mate_distance_tail as distance_tail;
use crate::layout::mate_list_compact_header as compact_header;
use crate::layout::mate_list_header as list_header;
use crate::layout::mate_name_tail as name_tail;
use crate::layout::mate_operand_head as operand_head;
use crate::layout::mate_parameter_value as parameter_value;
use crate::sole::sole;
use crate::stored::mate_operand_head;
use crate::stored::NATIVE_TO_IR;
use crate::word::{is_class_token, CLASS_TAG_BIT};
use cadmpeg_core::mfc_string::{text_range, MARKER as STRING_MARKER};

pub(super) mod sides;

pub(super) const ARENA: &str = "assembly_mates";

const CLASS_PREFIX: &str = "moMate";
const NEW_CLASS: [u8; 2] = [0xff, 0xff];
const DISTANCE_CLASS: &str = "moMateDistanceDim_c";
const ANGLE_CLASS: &str = "moMatePlanarAngleDim_c";
const CONCENTRIC_CLASS: &str = "moMateConcentric";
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

#[derive(Debug, Default)]
pub(super) struct Mates {
    pub(super) records: Vec<MateRecord>,
    pub(super) unread: Vec<String>,
    pub(super) flips_assumed: Vec<String>,
    pub(super) classes_assumed: Vec<String>,
}

pub(super) type InstanceNames = BTreeMap<String, Option<OccurrenceId>>;

struct Head {
    start: usize,
    name_end: usize,
    name: String,
    source_id: u32,
    class: ClassTag,
}

enum ClassTag {
    Declared(String),
    Reference(u16),
}

/// The classes a list declares, for its later references to them. The reader
/// does not count the class map, so it knows one class index from the list
/// header: that of the first class. A later class has a greater index, and the
/// indices of the later classes ascend in the order of their declarations.
#[derive(Default)]
struct DeclaredClasses {
    first: Option<(u32, String)>,
    later: Vec<String>,
    /// The index of each later class that a reference has named, with the
    /// position of that class in `later`.
    named: BTreeMap<u32, usize>,
}

impl DeclaredClasses {
    fn declare(&mut self, name: &str) {
        let first = self.first.as_ref().map(|(_, first)| first.as_str());
        if first != Some(name) && !self.later.iter().any(|later| later == name) {
            self.later.push(name.to_owned());
        }
    }

    /// The class that a reference to `index` names, and whether the reader
    /// assumed it. It assumes a later class where the declarations so far and
    /// the classes already named leave one.
    fn referenced(&mut self, index: u32) -> Option<(String, bool)> {
        let (first_index, first) = self.first.as_ref()?;
        if index <= *first_index {
            return (index == *first_index).then(|| (first.clone(), false));
        }
        let at = match self.named.get(&index) {
            Some(at) => *at,
            None => {
                let named = &self.named;
                let at = sole((0..self.later.len()).filter(|at| {
                    named
                        .iter()
                        .all(|(other, named)| named != at && (named < at) == (*other < index))
                }))?;
                self.named.insert(index, at);
                at
            }
        };
        Some((self.later.get(at)?.clone(), true))
    }
}

struct Operands {
    alignment: u16,
    count: u32,
}

pub(super) fn read_list(
    ctx: &DecodeContext<'_>,
    configuration: u32,
    bytes: &[u8],
    instances: &InstanceNames,
    mates: &mut Mates,
) -> Result<(), CodecError> {
    const COMPACT_HEADER_END: usize = compact_header::LEN + NEW_CLASS.len();
    let list = format!("mate list {configuration}");
    let heads = heads(ctx, bytes)?;
    let compact = bytes.len() == compact_header::LEN
        || bytes.get(compact_header::LEN..COMPACT_HEADER_END) == Some(NEW_CLASS.as_slice());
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
    let first_reference = heads
        .first()
        .filter(|head| head.start == header_len)
        .and_then(|head| match &head.class {
            ClassTag::Declared(name) => base
                .and_then(|base| u16::try_from(base).ok())
                .filter(|base| *base < CLASS_TAG_BIT - 1)
                .map(|base| (u32::from(base | CLASS_TAG_BIT), name.clone())),
            ClassTag::Reference(_) => None,
        });
    let mut sides = heads
        .first()
        .and_then(|head| sides::SideReader::new(bytes, base, head));
    let mut classes = DeclaredClasses {
        first: first_reference,
        ..DeclaredClasses::default()
    };
    for (index, head) in heads.iter().enumerate() {
        ctx.charge_entities(1, "read SolidWorks mate record")?;
        let ordinal = u32::try_from(index)
            .map_err(|_| CodecError::malformed("SolidWorks mate ordinal exceeds u32"))?;
        let end = index
            .checked_add(1)
            .and_then(|next| heads.get(next))
            .map_or(bytes.len(), |next| next.start);
        let label = format!("{list} mate {}", head.name);
        let class = match &head.class {
            ClassTag::Declared(name) => {
                classes.declare(name);
                Some(name.clone())
            }
            ClassTag::Reference(tag) => {
                classes.referenced(u32::from(*tag)).map(|(name, assumed)| {
                    if assumed {
                        mates.classes_assumed.push(format!("{label}: mate class"));
                    }
                    name
                })
            }
        };
        if class.is_none() {
            mates.unread.push(format!("{label}: mate class"));
        }

        let operands = operands(bytes, head.name_end, end);
        let suppressed = bytes
            .get(..end)
            .and_then(|record| {
                head.name_end
                    .checked_add(name_tail::SUPPRESSED)
                    .and_then(|at| record.get(at))
            })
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
                    .and_then(|metres| FiniteReal::new(metres * NATIVE_TO_IR));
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
        let (sides, assumed_sides) = match (&mut sides, listed) {
            (Some(reader), Some(listed)) => reader.read(ctx, bytes, head.name_end, end, listed)?,
            _ => (Vec::new(), Vec::new()),
        };
        for number in assumed_sides {
            mates
                .classes_assumed
                .push(format!("{label}: wrapper class of side {number}"));
        }
        for (stored, number) in sides.iter().zip(1..) {
            if stored.class.is_none() {
                mates
                    .unread
                    .push(format!("{label}: wrapper class of side {number}"));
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

fn markers(bytes: &[u8], start: usize, end: usize) -> impl Iterator<Item = usize> + '_ {
    bytes
        .get(start..end)
        .unwrap_or_default()
        .windows(STRING_MARKER.len())
        .enumerate()
        .filter(|(_, window)| *window == STRING_MARKER)
        .filter_map(move |(offset, _)| start.checked_add(offset))
}

fn heads(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<Vec<Head>, CodecError> {
    let mut heads = Vec::new();
    let declared = declarations(bytes)
        .filter(|declaration| declaration.name.starts_with(CLASS_PREFIX))
        .filter_map(|declaration| Some((declaration.body()?, declaration)))
        .collect::<HashMap<_, _>>();
    for offset in markers(bytes, 0, bytes.len()) {
        let Some(tag_end) = offset.checked_sub(2) else {
            continue;
        };
        if !View::u16_le_at(bytes, tag_end).is_some_and(is_class_token) {
            continue;
        }
        let Some(text) = text_range(bytes, offset).filter(|text| !text.is_empty()) else {
            continue;
        };
        let name_end = text.end;
        if !has_name_tail(bytes, name_end) {
            continue;
        }
        let Some(source_id) = name_end
            .checked_add(name_tail::SOURCE_ID)
            .and_then(|at| View::u32_le_at(bytes, at))
        else {
            continue;
        };
        if source_id == u32::MAX {
            continue;
        }
        let (start, class) = if let Some(declaration) = declared.get(&tag_end) {
            (
                declaration.offset,
                ClassTag::Declared(declaration.name.to_owned()),
            )
        } else {
            let Some(start) = tag_end.checked_sub(2) else {
                continue;
            };
            let Some(tag) = View::u16_le_at(bytes, start).filter(|tag| is_class_token(*tag)) else {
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

fn has_name_tail(bytes: &[u8], name_end: usize) -> bool {
    let Some(mark) = name_end.checked_add(name_tail::MARK) else {
        return false;
    };
    let Some(zero) = name_end.checked_add(name_tail::ZERO) else {
        return false;
    };
    View::u32_le_at(bytes, mark) == Some(name_tail::MARK_VALUE)
        && View::u32_le_at(bytes, zero) == Some(name_tail::ZERO_VALUE)
}

/// The operand-list head of the record whose name ends at `name_end`, or
/// `None` where the record does not have the form of §11.3.
fn operands(bytes: &[u8], name_end: usize, end: usize) -> Option<Operands> {
    let record = bytes.get(..end)?;
    let head = name_end.checked_add(name_tail::LEN)?;
    if record.len() <= head.checked_add(operand_head::LEN)? {
        return None;
    }
    let (alignment, count) = mate_operand_head(record.get(head..)?)?;
    let remaining = end.checked_sub(head)?;
    if u64::from(count)
        .checked_mul(2)
        .is_none_or(|needed| needed > u64_from_index(remaining))
    {
        return None;
    }
    Some(Operands { alignment, count })
}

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

fn is_instance_text(text: &str) -> bool {
    let Some((instance, assembly)) = text.split_once('@') else {
        return false;
    };
    let numbered = instance.rsplit_once('-').is_some_and(|(name, number)| {
        !name.is_empty() && !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
    });
    numbered && !assembly.is_empty() && !assembly.contains('@')
}

fn parameter(bytes: &[u8], start: usize, end: usize) -> Option<f64> {
    let record = bytes.get(..end)?;
    let values = markers(record, start, end).filter_map(|offset| {
        let name_end = offset.checked_add(VALUE_PARAMETER_NAME.len())?;
        if record.get(offset..name_end)? != VALUE_PARAMETER_NAME {
            return None;
        }
        let source_id_at = name_end.checked_add(name_tail::SOURCE_ID)?;
        if !has_name_tail(record, name_end) || View::u32_le_at(record, source_id_at)? != u32::MAX {
            return None;
        }
        let value_at = name_end.checked_add(parameter_value::VALUE)?;
        View::f64_le_at(record, value_at)
    });
    sole(values)
}

fn tail(record: &[u8], length: usize) -> Option<&[u8]> {
    record.get(record.len().checked_sub(length)?..)
}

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

fn distance_flip(record: &[u8]) -> Option<bool> {
    let tail = tail(record, distance_tail::LEN)?;
    if tail.get(distance_tail::CLOSE..distance_tail::LEN)? != distance_tail::CLOSE_VALUE {
        return None;
    }
    flipped(u32::from(View::u16_le_at(tail, distance_tail::UNFLIPPED)?))
}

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
