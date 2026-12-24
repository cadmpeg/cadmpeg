// SPDX-License-Identifier: Apache-2.0
//! The points of the length dimensions of a feature (`docs/formats/sldprt.md` §2): the parameter
//! objects of a `ResolvedFeatures` stream and of its `Config-N` stream write them after the value.

use cadmpeg_core::decode::View;

use super::terminations::dimension_points;

/// The header between the name of a parameter object and its value.
const HEADER: [u8; 22] = [
    0, 0, 0, 0, 0, 0, 0, 0x40, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0xff, 0xfe, 0xff, 0, 0, 0,
];
/// The marker of a counted Unicode string; a u8 count of code units follows it.
const STRING: [u8; 3] = [0xff, 0xfe, 0xff];
/// The most code units of a dimension name.
const NAME_MAX: usize = 64;

/// A length dimension that writes the points between which it is measured, in metres.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MeasuredLength {
    pub(crate) name: String,
    /// The object identifier of the parameter.
    pub(crate) object: u32,
    pub(crate) start: [f64; 3],
    pub(crate) end: [f64; 3],
}

/// The length dimensions of `payload` that write their points, in stream order. The points of
/// each lie apart by its value.
pub(crate) fn measured_lengths(payload: &[u8]) -> Vec<MeasuredLength> {
    memchr::memmem::find_iter(payload, &HEADER)
        .filter_map(|header| {
            let value_at = header + HEADER.len();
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
                    value_at + crate::layout::extrusion_depth_dimension_travel::OBJECT_ID,
                )?,
                start,
                end,
            })
        })
        .collect()
}

/// The relative difference of a dimension's value from the distance of its points.
const EPS_MEASURED: f64 = 1.0e-6;

/// The counted string that ends at `end`.
fn name_before(payload: &[u8], end: usize) -> Option<String> {
    (1..=NAME_MAX).find_map(|units| {
        let text = end.checked_sub(2 * units)?;
        let start = text.checked_sub(STRING.len() + 1)?;
        let counted = payload.get(start..start + STRING.len())? == STRING
            && payload.get(text - 1).copied().map(usize::from) == Some(units);
        if !counted {
            return None;
        }
        let units = (0..units).map(|unit| View::u16_le_at(payload, text + 2 * unit));
        let units = units.collect::<Option<Vec<_>>>()?;
        char::decode_utf16(units)
            .collect::<Result<String, _>>()
            .ok()
    })
}

/// The one of `lengths` named `name` that belongs to the feature `feature`: the identifiers of a
/// feature's parameters lie between that of the feature before it, `before`, and its own.
pub(crate) fn of_feature<'a>(
    lengths: &'a [MeasuredLength],
    name: &str,
    before: u32,
    feature: u32,
) -> Option<&'a MeasuredLength> {
    let mut owned = lengths
        .iter()
        .filter(|length| length.name == name && before < length.object && length.object < feature);
    let first = owned.next()?;
    owned
        .all(|other| (other.start, other.end) == (first.start, first.end))
        .then_some(first)
}

#[cfg(test)]
mod tests;
