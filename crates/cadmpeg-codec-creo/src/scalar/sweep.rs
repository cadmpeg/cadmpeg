// SPDX-License-Identifier: Apache-2.0
//! Scalars in complete angular two-chart and analytic-envelope streams.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{
    decode_stateful_scalar_run, grouped_lattice_literal, named_constant, replace_constant_tail,
    ScalarCache, StatefulScalarKind,
};
use cadmpeg_core::decode::View;

pub(crate) fn angle(token: u8) -> Option<f64> {
    matches!(token, 0x11..=0x17)
        .then(|| named_constant(token))
        .flatten()
}

pub(crate) fn run(
    body: &[u8],
    cursor: usize,
    previous: Option<f64>,
    cache: &ScalarCache,
) -> Option<(f64, usize, usize)> {
    let mut view = View::over_retained(body).child(cursor, body.len())?;
    let token = view.u8()?;
    if let Some(value) = angle(token) {
        return Some((value, 1, cursor.checked_add(1)?));
    }
    if token == 0x04 {
        return Some((named_constant(0x04)?, 1, cursor.checked_add(1)?));
    }
    if token == 0x00 {
        let literal = view.u8()?;
        let base = matches!(literal, 0x03 | 0x04 | 0x0c..=0x18)
            .then(|| named_constant(literal))
            .flatten()?;
        let value = replace_constant_tail(base, &mut view, 1)?;
        return Some((value, 1, cursor.checked_add(3)?));
    }
    if matches!(token, 0x19 | 0x1a | 0x1b | 0x1d | 0x1e | 0x32 | 0x33 | 0x41) {
        let (value, end) = grouped_lattice_literal(body, cursor)?;
        return Some((value, 1, end));
    }
    if token == 0xea {
        let mut image = [0; 8];
        image[..3].copy_from_slice(view.take(3)?);
        return Some((View::f64_be_at(&image, 0)?, 1, cursor.checked_add(4)?));
    }
    if token == 0xeb {
        let mut image = [0; 8];
        image[..4].copy_from_slice(view.take(4)?);
        let end = cursor.checked_add(5)?;
        return View::f64_be_at(&image, 0)
            .filter(|value| value.is_finite())
            .map(|value| (value, 1, end));
    }
    if token == 0xec {
        let mut image = [0; 8];
        image[..7].copy_from_slice(view.take(7)?);
        let end = cursor.checked_add(8)?;
        return View::f64_be_at(&image, 0)
            .filter(|value| value.is_finite())
            .map(|value| (value, 1, end));
    }
    if token == 0xee {
        let explicit = view.array::<3>()?;
        matches!(explicit[2], 0x99 | 0xff).then_some(())?;
        let mut image = [explicit[2]; 8];
        image[..3].copy_from_slice(&explicit);
        let end = cursor.checked_add(4)?;
        return View::f64_be_at(&image, 0)
            .filter(|value| value.is_finite())
            .map(|value| (value, 1, end));
    }
    decode_stateful_scalar_run(body, cursor, previous, cache, StatefulScalarKind::Pcurve)
}

#[cfg(test)]
mod tests {
    use super::run;
    use crate::scalar::ScalarCache;

    #[test]
    fn angular_stream_reads_seven_byte_zero_padded_and_repeated_fill_floats() {
        let cache = ScalarCache::default();
        let ec = [0xec, 0x39, 0xd3, 0x6a, 0x57, 0xd0, 0x0c, 0x00];
        assert_eq!(
            run(&ec, 0, None, &cache),
            Some((f64::from_bits(0x39d3_6a57_d00c_0000), 1, 8))
        );
        let ec_nonzero_last = [0xec, 0x3f, 0xf0, 0x00, 0x00, 0x00, 0x00, 0x01];
        assert_eq!(
            run(&ec_nonzero_last, 0, None, &cache),
            Some((f64::from_bits(0x3ff0_0000_0000_0100), 1, 8))
        );
        assert!(run(&ec[..7], 0, None, &cache).is_none());
        let ec_inf = [0xec, 0x7f, 0xf0, 0x00, 0x00, 0x00, 0x00, 0x00];
        assert!(run(&ec_inf, 0, None, &cache).is_none());

        let ee_99 = [0xee, 0x3b, 0x29, 0x99];
        assert_eq!(
            run(&ee_99, 0, None, &cache),
            Some((f64::from_bits(0x3b29_9999_9999_9999), 1, 4))
        );
        let ee_neg_99 = [0xee, 0xbb, 0x09, 0x99];
        assert_eq!(
            run(&ee_neg_99, 0, None, &cache),
            Some((f64::from_bits(0xbb09_9999_9999_9999), 1, 4))
        );
        let ee_ff = [0xee, 0xbf, 0xef, 0xff];
        assert_eq!(
            run(&ee_ff, 0, None, &cache),
            Some((f64::from_bits(0xbfef_ffff_ffff_ffff), 1, 4))
        );
        assert!(run(&[0xee, 0x3b, 0x29, 0x00], 0, None, &cache).is_none());
        assert!(run(&[0xee, 0x7f, 0xf0, 0xff], 0, None, &cache).is_none());
        assert!(run(&ee_99[..3], 0, None, &cache).is_none());
    }
}
