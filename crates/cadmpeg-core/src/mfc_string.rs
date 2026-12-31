// SPDX-License-Identifier: Apache-2.0
//! The frame of an MFC archive's UTF-16LE `CString`.
//!
//! The marker `ff fe ff`, a count frame, and the counted code units. A count
//! byte below `ff` is the unit count; `ff` selects a little-endian `u16`
//! count, and `ffff` selects a little-endian `u32` count. Each codec decodes
//! the units under its own rules.

use std::ops::Range;

use crate::decode::{bounded_len, ParseError, View};

/// The bytes that open a UTF-16LE `CString`.
pub const MARKER: [u8; 3] = [0xff, 0xfe, 0xff];
const WIDE_COUNT: u8 = 0xff;
const FAR_COUNT: u16 = 0xffff;
/// The `CString` of no code units.
pub const EMPTY: [u8; 4] = [0xff, 0xfe, 0xff, 0];

/// The count of bytes before the code units of a `CString` of `units` units:
/// the marker and the count frame.
#[must_use]
pub fn head_len(units: usize) -> usize {
    let count = if units < usize::from(WIDE_COUNT) {
        1
    } else if units < usize::from(FAR_COUNT) {
        3
    } else {
        7
    };
    MARKER.len() + count
}

/// The count of code units, read from the count frame after [`MARKER`].
///
/// # Errors
///
/// Returns an error when the view ends inside the frame.
pub fn unit_count(view: &mut View<'_>) -> Result<u64, ParseError> {
    let first = view.req_u8()?;
    if first != WIDE_COUNT {
        return Ok(u64::from(first));
    }
    let second = view.req_u16_le()?;
    if second != FAR_COUNT {
        return Ok(u64::from(second));
    }
    Ok(u64::from(view.req_u32_le()?))
}

/// The bytes of a `CString` that holds `units`, or `None` when their count
/// exceeds `u32::MAX`.
#[must_use]
pub fn encode_units(units: &[u16]) -> Option<Vec<u8>> {
    let mut encoded = MARKER.to_vec();
    let len = units.len();
    if let Some(count) = u8::try_from(len).ok().filter(|&count| count < WIDE_COUNT) {
        encoded.push(count);
    } else if let Some(count) = u16::try_from(len).ok().filter(|&count| count < FAR_COUNT) {
        encoded.push(WIDE_COUNT);
        encoded.extend_from_slice(&count.to_le_bytes());
    } else {
        let count = u32::try_from(len).ok()?;
        encoded.push(WIDE_COUNT);
        encoded.extend_from_slice(&FAR_COUNT.to_le_bytes());
        encoded.extend_from_slice(&count.to_le_bytes());
    }
    encoded.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
    Some(encoded)
}

/// The code units of the `CString` whose marker is at `at`, when its count
/// stays inside `bytes`.
#[must_use]
pub fn text_range(bytes: &[u8], at: usize) -> Option<Range<usize>> {
    if !bytes.get(at..)?.starts_with(&MARKER) {
        return None;
    }
    let mut view = View::over_retained(bytes);
    view.seek(at.checked_add(MARKER.len())?)?;
    let units = bounded_len(unit_count(&mut view).ok()?, 2, view.remaining())?;
    let start = view.position();
    Some(start..start.checked_add(units.checked_mul(2)?)?)
}

#[cfg(test)]
mod tests {
    use super::{encode_units, head_len, text_range, EMPTY};

    #[test]
    fn each_count_frame_reads_back() {
        for units in [0, 1, 0xfe, 0xff, 0x1234, 0xfffe, 0xffff, 0x1_0000] {
            let bytes = encode_units(&vec![0x41; units]).unwrap();
            let header = bytes.len() - 2 * units;
            assert_eq!(text_range(&bytes, 0), Some(header..bytes.len()), "{units}");
            assert_eq!(head_len(units), header, "{units}");
        }
        assert_eq!(encode_units(&[]), Some(EMPTY.to_vec()));
    }
}
