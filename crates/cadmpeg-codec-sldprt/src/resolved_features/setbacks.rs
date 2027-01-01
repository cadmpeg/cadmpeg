// SPDX-License-Identifier: Apache-2.0
//! The points of the length dimensions of a feature (`docs/formats/sldprt.md` §2): the parameter
//! objects of a `ResolvedFeatures` stream and of its `Config-N` stream write them after the value.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::sole::unanimous_by;
use cadmpeg_core::decode::{utf16le, View};

use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::UnitVector3;

use super::terminations::dimension_points;
use crate::layout::extrusion_displayed_dimension_points as displayed;
use crate::layout::extrusion_draft_dimension_points as draft_layout;
use crate::stored::triple;

const HEADER: [u8; 22] = [
    0, 0, 0, 0, 0, 0, 0, 0x40, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0xff, 0xfe, 0xff, 0, 0, 0,
];
const EMPTY_NAME: [u8; 4] = [0xff, 0xfe, 0xff, 0];
const NAME_MAX: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MeasuredLength {
    pub(crate) name: String,
    pub(crate) object: u32,
    pub(crate) start: [f64; 3],
    pub(crate) end: [f64; 3],
    pub(crate) value: f64,
}

impl MeasuredLength {
    /// Whether the points lie the value of the dimension apart.
    pub(crate) fn spans_value(&self) -> bool {
        let span = (0..3).map(|axis| (self.end[axis] - self.start[axis]).powi(2));
        self.fits(span.sum::<f64>().sqrt())
    }

    /// Whether `length` is the value of the dimension.
    pub(crate) fn fits(&self, length: f64) -> bool {
        (length - self.value).abs() <= EPS_MEASURED * self.value
    }
}

pub(crate) fn measured_lengths(payload: &[u8]) -> Vec<MeasuredLength> {
    memchr::memmem::find_iter(payload, &HEADER)
        .filter_map(|header| {
            let value_at = header.checked_add(HEADER.len())?;
            let value = View::f64_le_at(payload, value_at).filter(|value| *value > 0.0)?;
            let (start, end) = dimension_points(payload, value_at)
                .map(|(start, end, _)| (start, end))
                .or_else(|| displayed_points(payload.get(value_at..)?))?;
            Some(MeasuredLength {
                name: name_before(payload, header)?,
                object: View::u32_le_at(
                    payload,
                    value_at
                        .checked_add(crate::layout::extrusion_depth_dimension_travel::OBJECT_ID)?,
                )?,
                start,
                end,
                value,
            })
        })
        .collect()
}

/// The points of a length dimension that writes its display in place (`sldprt.md` §2), from its
/// value on.
fn displayed_points(bytes: &[u8]) -> Option<([f64; 3], [f64; 3])> {
    let ones = |at: usize| {
        let one = |at: usize| View::f64_le_at(bytes, at) == Some(1.0);
        one(at) && at.checked_add(8).is_some_and(one)
    };
    let unnamed = |at: usize, count: usize| {
        let names = bytes.get(at..).unwrap_or_default();
        let empty = names.chunks(EMPTY_NAME.len()).take(count);
        empty.filter(|name| *name == EMPTY_NAME).count() == count
    };
    let zeros = bytes.get(displayed::ZERO_BEFORE_POINTS..displayed::START_POINT)?;
    let framed = bytes.get(displayed::ZERO_AFTER_VALUE) == Some(&0)
        && bytes.get(displayed::DISPLAY_FLAG) == Some(&1)
        && ones(displayed::DISPLAY_SCALE)
        && unnamed(displayed::NAMES, 2)
        && bytes.get(displayed::REPEATED_FLAG) == Some(&1)
        && ones(displayed::REPEATED_SCALE)
        && unnamed(displayed::MORE_NAMES, 3)
        && zeros.iter().all(|byte| *byte == 0);
    framed.then_some(())?;
    let point = |field: usize| triple(bytes, field);
    Some((point(displayed::START_POINT)?, point(displayed::END_POINT)?))
}

/// The three points of the angle dimension of an extrusion's draft.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DraftPoints {
    pub(crate) name: String,
    pub(crate) object: u32,
    pub(crate) travel: [f64; 3],
    pub(crate) wall: [f64; 3],
    pub(crate) profile: [f64; 3],
}

/// The points of each angle dimension of `payload` whose points enclose its value.
pub(crate) fn draft_points(payload: &[u8]) -> Vec<DraftPoints> {
    memchr::memmem::find_iter(payload, &HEADER)
        .filter_map(|header| {
            let at = header.checked_add(HEADER.len())?;
            let bytes = payload.get(at..)?;
            let value = View::f64_le_at(bytes, draft_layout::VALUE)?;
            let zero = |from: usize, to: usize| {
                let bytes = bytes.get(from..to);
                bytes.is_some_and(|bytes| bytes.iter().all(|byte| *byte == 0))
            };
            if !zero(draft_layout::TRAILER_ZERO_PREFIX, draft_layout::OBJECT_ID)
                || !zero(draft_layout::ZERO_BEFORE_POINTS, draft_layout::TRAVEL_POINT)
            {
                return None;
            }
            let point = |field: usize| triple(bytes, field);
            let travel = point(draft_layout::TRAVEL_POINT)?;
            let wall = point(draft_layout::WALL_POINT)?;
            let profile = point(draft_layout::PROFILE_POINT)?;
            let from = |end: [f64; 3]| {
                UnitVector3::normalized(Point3::from(end).vector_from(Point3::from(profile)))
            };
            let (along, off) = (from(travel)?, from(wall)?);
            let cosine = along.as_raw().dot(*off.as_raw());
            let enclosed = along.as_raw().cross(*off.as_raw()).norm().atan2(cosine);
            (value > 0.0 && (enclosed - value).abs() <= EPS_ENCLOSED * value).then_some(())?;
            Some(DraftPoints {
                name: name_before(payload, header)?,
                object: View::u32_le_at(bytes, draft_layout::OBJECT_ID)?,
                travel,
                wall,
                profile,
            })
        })
        .collect()
}

/// How far the angle of the points can lie from the value, as a part of the value: the point along
/// the wall lies above a neighbour of the point of the profile.
const EPS_ENCLOSED: f64 = 0.02;
const EPS_MEASURED: f64 = 1.0e-6;

fn name_before(payload: &[u8], end: usize) -> Option<String> {
    (1..=NAME_MAX).find_map(|units| {
        let offset = cadmpeg_core::mfc_string::MARKER
            .len()
            .checked_add(1)?
            .checked_add(units.checked_mul(2)?)?;
        let start = end.checked_sub(offset)?;
        let range = cadmpeg_core::mfc_string::text_range(payload, start)?;
        if range.end != end || !(1..=NAME_MAX).contains(&(range.len() / 2)) {
            return None;
        }
        utf16le(payload.get(range)?)
    })
}

/// A parameter object that holds points under its number.
pub(crate) trait Numbered {
    fn name(&self) -> &str;
    fn object(&self) -> u32;
    fn same_points(&self, other: &Self) -> bool;
}

impl Numbered for MeasuredLength {
    fn name(&self) -> &str {
        &self.name
    }

    fn object(&self) -> u32 {
        self.object
    }

    fn same_points(&self, other: &Self) -> bool {
        (self.start, self.end) == (other.start, other.end)
    }
}

impl Numbered for DraftPoints {
    fn name(&self) -> &str {
        &self.name
    }

    fn object(&self) -> u32 {
        self.object
    }

    fn same_points(&self, other: &Self) -> bool {
        (self.travel, self.wall, self.profile) == (other.travel, other.wall, other.profile)
    }
}

/// The parameter `name` of the objects that the stream of a feature numbers in `objects`.
pub(crate) fn of_objects<'a, T: Numbered>(
    parameters: &'a [T],
    name: &str,
    objects: &[u32],
) -> Option<&'a T> {
    let owned = parameters
        .iter()
        .filter(|parameter| parameter.name() == name && objects.contains(&parameter.object()));
    unanimous_by(owned, |other, first| other.same_points(first))
}

pub(crate) fn of_feature<'a>(
    lengths: &'a [MeasuredLength],
    name: &str,
    before: u32,
    feature: u32,
) -> Option<&'a MeasuredLength> {
    let owned = lengths
        .iter()
        .filter(|length| length.name == name && before < length.object && length.object < feature);
    unanimous_by(owned, |other, first| other.same_points(first))
}

#[cfg(test)]
mod tests;
