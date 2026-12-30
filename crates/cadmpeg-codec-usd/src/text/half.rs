// SPDX-License-Identifier: Apache-2.0
//! The binary16 form of a `half` component (spec §2.6, §9.7).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

/// The binary16 value nearest to `value`, ties to even.
pub(crate) fn encode(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = u16::try_from((bits >> 16) & 0x8000).unwrap_or(0);
    encode_finite(bits, sign).unwrap_or(sign | 0x7C00)
}

fn encode_finite(bits: u32, sign: u16) -> Option<u16> {
    let exponent = i32::try_from((bits >> 23) & 0xFF).ok()?;
    let mantissa = bits & 0x007F_FFFF;
    if exponent == 0xFF {
        let nan = if mantissa == 0 { 0 } else { 0x0200 };
        return Some(sign | 0x7C00 | nan);
    }
    let unbiased = exponent.checked_sub(127)?;
    if unbiased > 15 {
        return Some(sign | 0x7C00);
    }
    let (shift, implicit) = if unbiased >= -14 {
        (13_u32, (1_u32 << 23) | mantissa)
    } else {
        let extra = u32::try_from((-14_i32).checked_sub(unbiased)?).ok()?;
        if extra > 11 {
            return Some(sign);
        }
        (13_u32.checked_add(extra)?, (1_u32 << 23) | mantissa)
    };
    let shifted = implicit.checked_shr(shift)?;
    let remainder = implicit & (1_u32.checked_shl(shift)?.checked_sub(1)?);
    let halfway = 1_u32.checked_shl(shift.checked_sub(1)?)?;
    let rounded = if remainder > halfway || (remainder == halfway && shifted & 1 == 1) {
        shifted.checked_add(1)?
    } else {
        shifted
    };
    let magnitude = if unbiased >= -14 {
        let biased = u32::try_from(unbiased.checked_add(15)?).ok()?;
        biased
            .checked_shl(10)?
            .checked_add(rounded.checked_sub(1_u32 << 10)?)?
    } else {
        rounded
    };
    Some(sign | u16::try_from(magnitude).unwrap_or(0x7C00))
}

pub(crate) fn decode(bits: u16) -> f64 {
    let sign = if bits & 0x8000 == 0 { 1.0 } else { -1.0 };
    let exponent = (bits >> 10) & 0x1F;
    let mantissa = f64::from(bits & 0x3FF);
    let magnitude = match exponent {
        0 => mantissa * 2.0_f64.powi(-24),
        0x1F if mantissa == 0.0 => f64::INFINITY,
        0x1F => f64::NAN,
        _ => match i32::from(exponent).checked_sub(25) {
            Some(power) => (mantissa + 1024.0) * 2.0_f64.powi(power),
            None => f64::NAN,
        },
    };
    sign * magnitude
}

#[cfg(test)]
mod tests;
