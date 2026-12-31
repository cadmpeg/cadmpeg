// SPDX-License-Identifier: Apache-2.0
//! The points of the length dimensions of a feature (`docs/formats/sldprt.md` §2): the parameter
//! objects of a `ResolvedFeatures` stream and of its `Config-N` stream write them after the value.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::sole::unanimous_by;
use cadmpeg_core::decode::{utf16le, View};

use super::terminations::dimension_points;

const HEADER: [u8; 22] = [
    0, 0, 0, 0, 0, 0, 0, 0x40, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0xff, 0xfe, 0xff, 0, 0, 0,
];
const NAME_MAX: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MeasuredLength {
    pub(crate) name: String,
    pub(crate) object: u32,
    pub(crate) start: [f64; 3],
    pub(crate) end: [f64; 3],
}

pub(crate) fn measured_lengths(payload: &[u8]) -> Vec<MeasuredLength> {
    memchr::memmem::find_iter(payload, &HEADER)
        .filter_map(|header| {
            let value_at = header.checked_add(HEADER.len())?;
            let value = View::f64_le_at(payload, value_at).filter(|value| *value > 0.0)?;
            let (start, end, _) = dimension_points(payload, value_at)?;
            let span = (0..3).map(|axis| (end[axis] - start[axis]).powi(2));
            let span = span.sum::<f64>().sqrt();
            if (span - value).abs() > EPS_MEASURED * value {
                return None;
            }
            Some(MeasuredLength {
                name: name_before(payload, header)?,
                object: View::u32_le_at(
                    payload,
                    value_at
                        .checked_add(crate::layout::extrusion_depth_dimension_travel::OBJECT_ID)?,
                )?,
                start,
                end,
            })
        })
        .collect()
}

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

pub(crate) fn of_feature<'a>(
    lengths: &'a [MeasuredLength],
    name: &str,
    before: u32,
    feature: u32,
) -> Option<&'a MeasuredLength> {
    let owned = lengths
        .iter()
        .filter(|length| length.name == name && before < length.object && length.object < feature);
    unanimous_by(owned, |other, first| {
        (other.start, other.end) == (first.start, first.end)
    })
}

#[cfg(test)]
mod tests;
