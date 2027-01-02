// SPDX-License-Identifier: Apache-2.0
//! The count token and the coordinate blocks of a visualization-point table.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{bounded_len, View, WorkBudget};

/// `count()`: one byte, or `ff` followed by the count as `u32le`.
pub fn parse_count(bytes: &[u8], position: &mut usize) -> Option<usize> {
    let first = *bytes.get(*position)?;
    *position = position.checked_add(1)?;
    if first != 0xff {
        return Some(usize::from(first));
    }
    let value = View::u32_le_at(bytes, *position)?;
    *position = position.checked_add(4)?;
    usize::try_from(value).ok()
}

/// The control code of a row that repeats the row before it. The first row
/// repeats the origin.
pub const REPEATED_ROW: u8 = 1;

/// The control code of row `index`: two bits for each row, the lowest first.
pub fn row_control(source: &[u8], controls: usize, index: usize) -> Option<u8> {
    let packed = *source.get(controls.checked_add(index / 4)?)?;
    let shift = match index % 4 {
        0 => 0_u32,
        1 => 2_u32,
        2 => 4_u32,
        _ => 6_u32,
    };
    Some(packed.checked_shr(shift)? & 3)
}

/// The rows of a coordinate block that stores only the coordinates that differ
/// from the row before. `scalar_count` reads how many coordinates it stores.
pub fn compressed_rows(
    source: &[u8],
    position: &mut usize,
    count: usize,
    scalar_count: impl FnOnce(&[u8], &mut usize) -> Option<usize>,
    budget: &WorkBudget,
) -> Option<Vec<[f32; 3]>> {
    let controls = *position;
    *position = position.checked_add(count.checked_add(3)? / 4)?;
    let scalar_count = scalar_count(source, position)?;
    let scalars = *position;
    let remaining = source.len().checked_sub(scalars)?;
    bounded_len(u64::try_from(scalar_count).ok()?, 4, remaining)?;
    let mut rows = Vec::new();
    let mut previous = [0.0f32; 3];
    let mut used = 0usize;
    for index in 0..count {
        if !budget.charge() {
            return None;
        }
        let mut read_scalar = || -> Option<f32> {
            if used >= scalar_count {
                return None;
            }
            let at = scalars.checked_add(used.checked_mul(4)?)?;
            used = used.checked_add(1)?;
            View::f32_le_at(source, at).filter(|value| value.is_finite())
        };
        let row = match row_control(source, controls, index)? {
            0 => [read_scalar()?, read_scalar()?, read_scalar()?],
            REPEATED_ROW => previous,
            2 => [previous[0], previous[1], read_scalar()?],
            3 => [previous[0], read_scalar()?, read_scalar()?],
            _ => return None,
        };
        previous = row;
        rows.push(row);
    }
    if used != scalar_count {
        return None;
    }
    *position = scalars.checked_add(scalar_count.checked_mul(4)?)?;
    Some(rows)
}
