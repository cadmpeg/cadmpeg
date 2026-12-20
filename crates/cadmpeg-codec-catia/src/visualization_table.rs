// SPDX-License-Identifier: Apache-2.0
//! Indexed visualization-point tables whose counts use `count()`.

use cadmpeg_core::decode::View;

use crate::layout::indexed_visualization_point_row as point_row;

/// `ff ff 02 00 01`. The following counts use `count()`.
pub(crate) const TOKEN: [u8; 5] = [0xff, 0xff, 0x02, 0x00, 0x01];

const ATTRIBUTE_PREFIX: [u8; 3] = [0x01, 0x00, 0x01];

/// One `count()` table at `token`, or a recognized header whose walk does not close.
pub(crate) enum CountedTable {
    /// Reconstructed coordinates as binary32 bit patterns, and the first byte after the table.
    Rows {
        coordinates: Vec<[u32; 3]>,
        end: usize,
    },
    /// The header is present and does not yield a coordinate table.
    Unreadable,
}

/// Decode one table, dropping a header that does not close.
pub(crate) fn decode_counted_point_table(source: &[u8], token: usize) -> Option<Vec<[u32; 3]>> {
    match counted_table(source, token)? {
        CountedTable::Rows { coordinates, .. } => Some(coordinates),
        CountedTable::Unreadable => None,
    }
}

/// Decode the `count()` table at `token`.
///
/// After the two counts, either `00 00 00 mode` or the mode-0 attribute
/// prefix `01 00 01 k` (`k` is 1 or 2), `entry_count * k` finite binary32
/// words, and `00`. Those words are not coordinates.
pub(crate) fn counted_table(source: &[u8], token: usize) -> Option<CountedTable> {
    let mut position = token.checked_add(TOKEN.len())?;
    let count = read_counted(source, &mut position)?;
    let secondary = read_counted(source, &mut position)?;
    let unread = source.len().checked_sub(position)?;
    let control_bytes = count.checked_add(3)? / 4;
    if count == 0 || secondary > count || control_bytes > unread {
        return None;
    }
    let mode = if has_prefix(source, position, &ATTRIBUTE_PREFIX) {
        let width = *source.get(position.checked_add(3)?)?;
        if width != 1 && width != 2 {
            return None;
        }
        let words = count.checked_mul(usize::from(width))?;
        let values = position.checked_add(4)?;
        let term = values.checked_add(words.checked_mul(4)?)?;
        if source.get(term).is_none() {
            return Some(CountedTable::Unreadable);
        }
        if *source.get(term)? != 0 {
            return Some(CountedTable::Unreadable);
        }
        let mut at = values;
        for _ in 0..words {
            let Some(word) = View::f32_le_at(source, at) else {
                return Some(CountedTable::Unreadable);
            };
            if !word.is_finite() {
                return Some(CountedTable::Unreadable);
            }
            let Some(next) = at.checked_add(4) else {
                return Some(CountedTable::Unreadable);
            };
            at = next;
        }
        position = term.checked_add(1)?;
        0
    } else if has_prefix(source, position, &[0, 0, 0]) {
        let mode = *source.get(position.checked_add(3)?)?;
        position = position.checked_add(4)?;
        mode
    } else {
        return None;
    };
    let decoded = match mode {
        0 => decode_compressed_coordinates(source, &mut position, count),
        1 if count - secondary <= 1 => decode_raw_coordinates(source, &mut position, count),
        _ => return Some(CountedTable::Unreadable),
    };
    match decoded {
        Some(coordinates) => Some(CountedTable::Rows {
            coordinates,
            end: position,
        }),
        None => Some(CountedTable::Unreadable),
    }
}

fn read_counted(bytes: &[u8], position: &mut usize) -> Option<usize> {
    let first = *bytes.get(*position)?;
    *position = position.checked_add(1)?;
    if first != 0xff {
        return Some(usize::from(first));
    }
    let value = View::u32_le_at(bytes, *position)?;
    *position = position.checked_add(4)?;
    usize::try_from(value).ok()
}

fn has_prefix(bytes: &[u8], position: usize, prefix: &[u8]) -> bool {
    position
        .checked_add(prefix.len())
        .and_then(|end| bytes.get(position..end))
        == Some(prefix)
}

fn decode_raw_coordinates(
    source: &[u8],
    position: &mut usize,
    count: usize,
) -> Option<Vec<[u32; 3]>> {
    let mut coordinates = Vec::new();
    for _ in 0..count {
        let x = View::f32_le_at(source, *position)?;
        let y = View::f32_le_at(source, position.checked_add(point_row::Y)?)?;
        let z = View::f32_le_at(source, position.checked_add(point_row::Z)?)?;
        if !x.is_finite() || !y.is_finite() || !z.is_finite() {
            return None;
        }
        coordinates.push([x.to_bits(), y.to_bits(), z.to_bits()]);
        *position = position.checked_add(point_row::LEN)?;
    }
    Some(coordinates)
}

fn decode_compressed_coordinates(
    source: &[u8],
    position: &mut usize,
    count: usize,
) -> Option<Vec<[u32; 3]>> {
    let packed_len = count.checked_add(3)? / 4;
    let controls = *position;
    *position = position.checked_add(packed_len)?;
    let scalar_count = read_counted(source, position)?;
    let scalars = *position;
    let mut coordinates = Vec::new();
    let mut previous = [0.0f32; 3].map(f32::to_bits);
    let mut used = 0usize;
    for index in 0..count {
        let packed = *source.get(controls.checked_add(index / 4)?)?;
        let code = (packed >> (2 * (index % 4))) & 3;
        let mut read_scalar = || -> Option<u32> {
            if used >= scalar_count {
                return None;
            }
            let at = scalars.checked_add(used.checked_mul(4)?)?;
            used = used.checked_add(1)?;
            let value = View::f32_le_at(source, at)?;
            value.is_finite().then_some(value.to_bits())
        };
        let point = match code {
            0 => [read_scalar()?, read_scalar()?, read_scalar()?],
            1 => previous,
            2 => [previous[0], previous[1], read_scalar()?],
            3 => [previous[0], read_scalar()?, read_scalar()?],
            _ => return None,
        };
        previous = point;
        coordinates.push(point);
    }
    if used != scalar_count {
        return None;
    }
    *position = scalars.checked_add(scalar_count.checked_mul(4)?)?;
    Some(coordinates)
}
