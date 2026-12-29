// SPDX-License-Identifier: Apache-2.0
//! Scalars in complete angular two-chart and analytic-envelope streams.

use super::{decode_stateful_scalar_run, ScalarCache, StatefulScalarKind};
use cadmpeg_core::decode::View;

pub(crate) fn angle(token: u8) -> Option<f64> {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    match token {
        0x11 => Some(PI),
        0x12 => Some(FRAC_PI_2),
        0x13 => Some(TAU),
        0x14 => Some(3.0 * FRAC_PI_2),
        0x15 => Some(-PI),
        0x16 => Some(-FRAC_PI_2),
        0x17 => Some(-2.0 * PI),
        _ => None,
    }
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
        return Some((value, 1, cursor + 1));
    }
    if token == 0x04 {
        return Some((f64::from_bits(0x3fef_ffff_ffff_ffff), 1, cursor + 1));
    }
    if token == 0x00 {
        let literal = view.u8()?;
        let value = angle(literal).or(match literal {
            0x03 => Some(0.125),
            0x04 => Some(f64::from_bits(0x3fef_ffff_ffff_ffff)),
            0x0c => Some(0.1),
            0x0d => Some(0.25),
            0x0e => Some(0.5),
            0x0f => Some(1.0),
            0x10 => Some(-1.0),
            0x18 => Some(0.0),
            _ => None,
        })?;
        let low = view.u8()?;
        return Some((
            f64::from_bits((value.to_bits() & !0xff) | u64::from(low)),
            1,
            cursor + 3,
        ));
    }
    if token == 0x41 {
        let mut image = [0; 8];
        image[0] = 0xbf;
        image[1..].copy_from_slice(view.take(7)?);
        return Some((View::f64_be_at(&image, 0)?, 1, cursor + 8));
    }
    if matches!(token, 0x19 | 0x32) {
        let mut image = [0; 8];
        image[0] = if token == 0x19 { 0x3c } else { 0xbc };
        image[1..].copy_from_slice(view.take(7)?);
        return Some((View::f64_be_at(&image, 0)?, 1, cursor + 8));
    }
    if token == 0x1d {
        let mut image = [0; 8];
        image[0] = 0x3c;
        image[1..7].copy_from_slice(view.take(6)?);
        return Some((View::f64_be_at(&image, 0)?, 1, cursor + 7));
    }
    if token == 0x1e {
        let mut image = [0; 8];
        image[0] = 0x3d;
        image[1..].copy_from_slice(view.take(7)?);
        return Some((View::f64_be_at(&image, 0)?, 1, cursor + 8));
    }
    if token == 0xea {
        let mut image = [0; 8];
        image[..3].copy_from_slice(view.take(3)?);
        return Some((View::f64_be_at(&image, 0)?, 1, cursor + 4));
    }
    if token == 0xeb {
        let mut image = [0; 8];
        image[..4].copy_from_slice(view.take(4)?);
        return View::f64_be_at(&image, 0)
            .filter(|value| value.is_finite())
            .map(|value| (value, 1, cursor + 5));
    }
    if token == 0xec {
        let mut image = [0; 8];
        image[..7].copy_from_slice(view.take(7)?);
        return View::f64_be_at(&image, 0)
            .filter(|value| value.is_finite())
            .map(|value| (value, 1, cursor + 8));
    }
    if token == 0xee {
        let explicit = view.array::<3>()?;
        matches!(explicit[2], 0x99 | 0xff).then_some(())?;
        let mut image = [explicit[2]; 8];
        image[..3].copy_from_slice(&explicit);
        return View::f64_be_at(&image, 0)
            .filter(|value| value.is_finite())
            .map(|value| (value, 1, cursor + 4));
    }
    if matches!(token, 0x1a | 0x1b | 0x33) {
        let mut image = [0; 8];
        image[0] = if token == 0x33 { 0xbc } else { 0x3c };
        image[1] = view.u8()?;
        image[2] = view.u8()?;
        if matches!(token, 0x1a | 0x33) {
            let fill = image[2];
            image[3..].fill(fill);
        }
        return Some((View::f64_be_at(&image, 0)?, 1, cursor + 3));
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
