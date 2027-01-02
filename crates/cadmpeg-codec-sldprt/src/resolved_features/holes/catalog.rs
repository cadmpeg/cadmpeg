// SPDX-License-Identifier: Apache-2.0
//! The Hole Wizard data record: end condition, hole family and catalogue
//! designation (§2).

use cadmpeg_core::decode::View;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ops::dressup::{StandardSize, UnplacedSize};

use crate::carchive::rules::feature::hole_data;
use crate::framed_string::text_at;
use crate::layout::{hole_wizard_data_header as header, hole_wizard_second_data_form as second};
use cadmpeg_core::mfc_string::MARKER as STRING_MARKER;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EndCondition {
    Blind,
    ThroughAll,
    UpToNext,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TypeEnd {
    Stops,
    Through,
}

impl TypeEnd {
    fn of(hole_type: u32) -> Option<Self> {
        match hole_type {
            200 | 202 | 220 | 224 | 240 | 243 | 244 => Some(Self::Stops),
            210 | 211 | 214 | 230 | 232 | 234 | 254 | 255 => Some(Self::Through),
            _ => None,
        }
    }

    fn of_end(end: EndCondition) -> Self {
        match end {
            EndCondition::Blind => Self::Stops,
            EndCondition::ThroughAll | EndCondition::UpToNext => Self::Through,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Family {
    Drilled,
    Counterbore,
    Countersink,
    Tapped,
    CounterboreSlot,
    Slot,
}

impl Family {
    pub(crate) fn is_slot(self) -> bool {
        matches!(self, Self::CounterboreSlot | Self::Slot)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Field<T> {
    Unstated,
    Stated(T),
    Conflicting,
}

impl<T: PartialEq> Field<T> {
    fn of(value: Option<T>) -> Self {
        value.map_or(Self::Unstated, Self::Stated)
    }

    fn merge(self, other: Self) -> Self {
        match (self, other) {
            (Self::Conflicting, _) | (_, Self::Conflicting) => Self::Conflicting,
            (Self::Unstated, field) | (field, Self::Unstated) => field,
            (Self::Stated(left), Self::Stated(right)) if left == right => Self::Stated(left),
            (Self::Stated(_), Self::Stated(_)) => Self::Conflicting,
        }
    }

    pub(crate) fn value(self) -> Option<T> {
        match self {
            Self::Stated(value) => Some(value),
            Self::Unstated | Self::Conflicting => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HoleData {
    pub(crate) end: Field<EndCondition>,
    pub(crate) type_end: Field<TypeEnd>,
    pub(crate) family: Field<Family>,
    pub(crate) designation: Field<StandardSize>,
    /// The parts of designations that name no standard.
    pub(crate) unplaced: Field<UnplacedSize>,
}

impl HoleData {
    pub(crate) const UNSTATED: Self = Self {
        end: Field::Unstated,
        type_end: Field::Unstated,
        family: Field::Unstated,
        designation: Field::Unstated,
        unplaced: Field::Unstated,
    };

    pub(crate) fn checked(mut self) -> Self {
        if let (Field::Stated(end), Field::Stated(type_end)) = (&self.end, &self.type_end) {
            if TypeEnd::of_end(*end) != *type_end {
                self.end = Field::Conflicting;
            }
        }
        self
    }

    pub(crate) fn merge(self, other: Self) -> Self {
        Self {
            end: self.end.merge(other.end),
            type_end: self.type_end.merge(other.type_end),
            family: self.family.merge(other.family),
            designation: self.designation.merge(other.designation),
            unplaced: self.unplaced.merge(other.unplaced),
        }
    }
}

fn text(bytes: &mut &[u8]) -> Option<String> {
    let (value, end) = text_at(bytes, 0)?;
    *bytes = bytes.get(end..)?;
    Some(value)
}

fn end_condition(bytes: &[u8]) -> Option<EndCondition> {
    if View::u16_le_at(bytes, header::ZERO)? != header::ZERO_VALUE {
        return None;
    }
    match View::u32_le_at(bytes, header::END_CONDITION)? {
        0 => Some(EndCondition::Blind),
        1 => Some(EndCondition::ThroughAll),
        2 => Some(EndCondition::UpToNext),
        _ => None,
    }
}

/// The catalogue size of a standard, a type and a size designation, or without
/// a standard the parts that have no place in one.
pub(crate) fn standard_size(
    [standard, kind, size]: [String; 3],
) -> (Option<StandardSize>, UnplacedSize) {
    StandardSize::of_parts(
        NonBlankString::new(standard),
        NonBlankString::new(kind),
        NonBlankString::new(size),
        None,
    )
}

fn record(bytes: &[u8], offset: usize) -> Option<HoleData> {
    let data_header = bytes.get(offset.checked_sub(header::LEN)?..offset)?;
    if !hole_data::data_header_valid(data_header) {
        return None;
    }
    let in_second_form = offset
        .checked_sub(second::LEN)
        .and_then(|start| bytes.get(start..offset))
        .is_some_and(hole_data::is_second_form);
    let mut tail = bytes.get(offset..)?;
    text(&mut tail)?;
    text(&mut tail)?;
    let hole_type = View::u32_le_at(tail, 0)?;
    let family = View::u32_le_at(tail, 4)?;
    if !hole_data::THIRD_WORDS.contains(&View::u32_le_at(tail, 8)?) {
        return None;
    }
    tail = tail.get(12..)?;
    let standard = text(&mut tail)?;
    let kind = text(&mut tail)?;
    let size = text(&mut tail)?;
    let (designation, unplaced) = standard_size([standard, kind, size]);
    Some(HoleData {
        end: Field::of(end_condition(data_header).filter(|_| !in_second_form)),
        type_end: Field::of(TypeEnd::of(hole_type)),
        family: Field::of(match family {
            0 => Some(Family::Drilled),
            1 => Some(Family::Counterbore),
            2 => Some(Family::Countersink),
            3 => Some(Family::Tapped),
            7 => Some(Family::CounterboreSlot),
            9 => Some(Family::Slot),
            _ => None,
        }),
        designation: Field::of(designation),
        unplaced: Field::of((unplaced != UnplacedSize::default()).then_some(unplaced)),
    })
}

pub(crate) fn read(bytes: &[u8]) -> HoleData {
    bytes
        .windows(3)
        .enumerate()
        .filter(|(_, tag)| *tag == STRING_MARKER)
        .filter_map(|(offset, _)| record(bytes, offset))
        .fold(HoleData::UNSTATED, HoleData::merge)
}

#[cfg(test)]
mod tests;
