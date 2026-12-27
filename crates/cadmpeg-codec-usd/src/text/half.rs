// SPDX-License-Identifier: Apache-2.0
//! The binary16 form of a `half` component (spec §2.6, §9.7).

/// The binary16 value nearest to `value`, ties to even.
pub(crate) fn encode(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = u16::try_from((bits >> 16) & 0x8000).unwrap_or(0);
    let exponent = i32::try_from((bits >> 23) & 0xFF).unwrap_or(0);
    let mantissa = bits & 0x007F_FFFF;
    if exponent == 0xFF {
        let nan = if mantissa == 0 { 0 } else { 0x0200 };
        return sign | 0x7C00 | nan;
    }
    let unbiased = exponent - 127;
    if unbiased > 15 {
        return sign | 0x7C00;
    }
    let (shift, implicit) = if unbiased >= -14 {
        (13, (1 << 23) | mantissa)
    } else {
        let extra = u32::try_from(-14 - unbiased).unwrap_or(32);
        if extra > 11 {
            return sign;
        }
        (13 + extra, (1 << 23) | mantissa)
    };
    let shifted = implicit >> shift;
    let remainder = implicit & ((1 << shift) - 1);
    let halfway = 1 << (shift - 1);
    let rounded = if remainder > halfway || (remainder == halfway && shifted & 1 == 1) {
        shifted + 1
    } else {
        shifted
    };
    let magnitude = if unbiased >= -14 {
        let biased = u32::try_from(unbiased + 15).unwrap_or(0);
        (biased << 10) + (rounded - (1 << 10))
    } else {
        rounded
    };
    sign | u16::try_from(magnitude).unwrap_or(0x7C00)
}

pub(crate) fn decode(bits: u16) -> f64 {
    let sign = if bits & 0x8000 == 0 { 1.0 } else { -1.0 };
    let exponent = (bits >> 10) & 0x1F;
    let mantissa = f64::from(bits & 0x3FF);
    let magnitude = match exponent {
        0 => mantissa * 2.0_f64.powi(-24),
        0x1F if mantissa == 0.0 => f64::INFINITY,
        0x1F => f64::NAN,
        _ => (mantissa + 1024.0) * 2.0_f64.powi(i32::from(exponent) - 25),
    };
    sign * magnitude
}

#[cfg(test)]
mod tests;
