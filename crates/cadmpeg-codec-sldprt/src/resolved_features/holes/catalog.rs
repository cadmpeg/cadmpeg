// SPDX-License-Identifier: Apache-2.0
//! The Hole Wizard data record: end condition, hole family and catalogue
//! designation (§2).

use cadmpeg_core::decode::View;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::dressup::StandardSize;

use crate::layout::hole_wizard_data_header as header;

/// The end condition that the data header states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EndCondition {
    Blind,
    ThroughAll,
    UpToNext,
}

/// The hole family that the second control word states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Family {
    Drilled,
    Counterbore,
    Countersink,
    Tapped,
}

/// One field of the data records of a hole.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Field<T> {
    /// No record states the field.
    Unstated,
    /// Every record that states the field states this value.
    Stated(T),
    /// Two records state different values.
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

    /// The value that the records agree on.
    pub(crate) fn value(self) -> Option<T> {
        match self {
            Self::Stated(value) => Some(value),
            Self::Unstated | Self::Conflicting => None,
        }
    }
}

/// What the data records of a hole state, field by field.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HoleData {
    pub(crate) end: Field<EndCondition>,
    pub(crate) family: Field<Family>,
    pub(crate) designation: Field<StandardSize>,
}

impl HoleData {
    /// What no record states.
    pub(crate) const UNSTATED: Self = Self {
        end: Field::Unstated,
        family: Field::Unstated,
        designation: Field::Unstated,
    };

    /// The fields of `self` and `other`, each merged on its own.
    pub(crate) fn merge(self, other: Self) -> Self {
        Self {
            end: self.end.merge(other.end),
            family: self.family.merge(other.family),
            designation: self.designation.merge(other.designation),
        }
    }
}

fn text(bytes: &mut &[u8]) -> Option<String> {
    let tail = bytes.strip_prefix(&[0xff, 0xfe, 0xff])?;
    let (&length, mut tail) = tail.split_first()?;
    let length = if length == 0xff {
        let length = usize::from(View::u16_le_at(tail, 0)?);
        tail = tail.get(2..)?;
        length
    } else {
        usize::from(length)
    };
    let end = length.checked_mul(2)?;
    let units = tail.get(..end)?;
    let value = std::char::decode_utf16(super::super::names::utf16_units(units))
        .collect::<Result<String, _>>()
        .ok()?;
    *bytes = tail.get(end..)?;
    Some(value)
}

/// The end condition that the data header `bytes` states.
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

/// The record whose first parameter name starts at `offset` of `bytes`.
fn record(bytes: &[u8], offset: usize) -> Option<HoleData> {
    let data_header = bytes.get(offset.checked_sub(header::LEN)?..offset)?;
    if View::u32_le_at(data_header, header::ONE)? != header::ONE_VALUE {
        return None;
    }
    let mut tail = bytes.get(offset..)?;
    text(&mut tail)?;
    text(&mut tail)?;
    let family = View::u32_le_at(tail, 4)?;
    if View::u32_le_at(tail, 8)? != 0 {
        return None;
    }
    tail = tail.get(12..)?;
    let standard = text(&mut tail)?;
    let kind = text(&mut tail)?;
    let size = text(&mut tail)?;
    let designation = NonBlankString::new(standard).map(|standard| StandardSize {
        standard,
        kind: NonBlankString::new(kind),
        size: NonBlankString::new(size).map(Dimension::Literal),
        class: None,
    });
    Some(HoleData {
        end: Field::of(end_condition(data_header)),
        family: Field::of(match family {
            0 => Some(Family::Drilled),
            1 => Some(Family::Counterbore),
            2 => Some(Family::Countersink),
            3 => Some(Family::Tapped),
            _ => None,
        }),
        designation: Field::of(designation),
    })
}

/// The data records in `bytes`, merged field by field.
pub(crate) fn read(bytes: &[u8]) -> HoleData {
    bytes
        .windows(3)
        .enumerate()
        .filter(|(_, tag)| *tag == [0xff, 0xfe, 0xff])
        .filter_map(|(offset, _)| record(bytes, offset))
        .fold(HoleData::UNSTATED, HoleData::merge)
}

#[cfg(test)]
mod tests;
