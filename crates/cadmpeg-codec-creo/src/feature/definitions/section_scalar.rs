// SPDX-License-Identifier: Apache-2.0
//! The scalar lane of a stored section: `dimtab_ptr` and `var_arr` values and
//! saved-section slots.

use cadmpeg_core::decode::View;

use crate::scalar;

/// Read one section scalar and return its value and the next offset.
///
/// A token of the lane that states no value keeps its width. A token that ends
/// after `end`, or that is not of the lane, takes one byte and states no value.
pub(super) fn section_scalar(
    payload: &[u8],
    offset: usize,
    end: usize,
    cache: &scalar::ScalarCache,
) -> (Option<f64>, usize) {
    let Some(window) = payload.get(offset..end) else {
        return (None, offset);
    };
    let Some(&head) = window.first() else {
        return (None, offset);
    };
    if let Some(width) = token_width(head) {
        return match window.get(..width) {
            Some(token) => (token_value(token), offset + width),
            None => (None, offset + 1),
        };
    }
    scalar::decode_in_lane(payload, offset, cache)
        .filter(|&(_, next)| next <= end)
        .map_or((None, offset + 1), |(value, next)| (Some(value), next))
}

/// The byte count of the token that `head` opens, the head included.
fn token_width(head: u8) -> Option<usize> {
    match head {
        0x00..=0x02 => Some(usize::from(head) + 3),
        0x04 | 0x0d..=0x18 => Some(1),
        0x19..=0x4a => {
            let base = if head < 0x32 { 0x19 } else { 0x32 };
            Some(match (head - base) % 5 {
                0 => 8,
                1 | 2 => 3,
                3 => 4,
                _ => 7,
            })
        }
        0x4b..=0xdf => Some(7),
        0xea | 0xee => Some(4),
        0xec => Some(8),
        0xed => Some(9),
        _ => None,
    }
}

fn token_value(token: &[u8]) -> Option<f64> {
    match token {
        [selector] => constant(*selector),
        [0x00..=0x02, selector, low @ ..] => {
            let mut raw = constant(*selector)?.to_be_bytes();
            let kept = raw.len().checked_sub(low.len())?;
            raw.get_mut(kept..)?.copy_from_slice(low);
            // endian-exception: reconstructed-scalar
            Some(f64::from_be_bytes(raw)).filter(|value| value.is_finite())
        }
        // No section states the value of these two forms.
        [0xa4, ..] => None,
        [head, ..] if matches!(scalar::grouped_ieee_variant(*head), Some((_, 3))) => None,
        _ => {
            let mut view = View::over_retained(token);
            let head = view.u8()?;
            scalar::frame_scalar(head, &mut view)
        }
    }
}

/// The value of a one-byte constant. `11` to `17` are angles in radians.
fn constant(selector: u8) -> Option<f64> {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    match selector {
        0x04 => Some(f64::from_bits(0x3fef_ffff_ffff_ffff)),
        0x0d => Some(0.25),
        0x0e => Some(0.5),
        0x0f => Some(1.0),
        0x10 => Some(-1.0),
        0x11 => Some(PI),
        0x12 => Some(FRAC_PI_2),
        0x13 => Some(TAU),
        0x14 => Some(3.0 * FRAC_PI_2),
        0x15 => Some(-PI),
        0x16 => Some(-FRAC_PI_2),
        0x17 => Some(-TAU),
        0x18 => Some(0.0),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
