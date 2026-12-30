// SPDX-License-Identifier: Apache-2.0
//! The scalar lane of a stored section: `dimtab_ptr` and `var_arr` values and
//! saved-section slots.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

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
    let advance_one = || match offset.checked_add(1) {
        Some(next) => (None, next),
        None => (None, end),
    };
    if let Some(width) = token_width(head) {
        return match window.get(..width).zip(offset.checked_add(width)) {
            Some((token, next)) => (token_value(token), next),
            None => advance_one(),
        };
    }
    match scalar::decode_in_lane(payload, offset, cache).filter(|&(_, next)| next <= end) {
        Some((value, next)) => (Some(value), next),
        None => advance_one(),
    }
}

/// The byte count of the token that `head` opens, the head included.
fn token_width(head: u8) -> Option<usize> {
    match head {
        0x00..=0x02 => usize::from(head).checked_add(3),
        0x04 | 0x0d..=0x18 => Some(1),
        0x19..=0x4a => {
            let base = if head < 0x32 { 0x19 } else { 0x32 };
            Some(match head.checked_sub(base)?.checked_rem(5)? {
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
            let mut low_bytes = View::over_retained(low);
            scalar::replace_constant_tail(constant(*selector)?, &mut low_bytes, low.len())
                .filter(|value| value.is_finite())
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

/// The value of a constant that is a one-byte token of this lane.
fn constant(selector: u8) -> Option<f64> {
    if token_width(selector) != Some(1) {
        return None;
    }
    scalar::named_constant(selector)
}

#[cfg(test)]
mod tests;
