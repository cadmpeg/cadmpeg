// SPDX-License-Identifier: Apache-2.0
//! Integrity checksums used in `AutoCAD` `.dwg` headers and section pages.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

const CRC16_POLY: u16 = 0xA001;
const CRC32_POLY: u32 = 0xEDB8_8320;
const ADLER_MOD: u64 = 0xFFF1;
const ADLER_CHUNK_LEN: usize = 0x15B0;

/// Computes the reflected 16-bit DWG CRC (`0xA001` polynomial) over `bytes`.
pub(crate) fn crc16_dwg(seed: u16, bytes: &[u8]) -> u16 {
    let mut crc = seed;
    for &byte in bytes {
        crc ^= u16::from(byte);
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ CRC16_POLY;
            } else {
                crc >>= 1;
            }
        }
    }
    crc
}

/// Returns the R13-R15 header CRC XOR mask for `locator_count` (3..=6).
pub(crate) const fn r13_header_crc_xor(locator_count: u32) -> Option<u16> {
    match locator_count {
        3 => Some(0xA598),
        4 => Some(0x8101),
        5 => Some(0x3CC4),
        6 => Some(0x8461),
        _ => None,
    }
}

/// Computes the reflected IEEE CRC-32 (`0xEDB8_8320` polynomial) over `bytes`.
pub(crate) fn crc32_ieee(bytes: &[u8]) -> u32 {
    let mut crc: u32 = !0;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ CRC32_POLY;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

/// Computes the R2004+ DWG Adler-style section page checksum over `bytes`.
pub(crate) fn adler_dwg(seed: u32, bytes: &[u8]) -> u32 {
    let mut sum1 = u64::from(seed & 0xFFFF);
    let mut sum2 = u64::from(seed >> 16);

    for chunk in bytes.chunks(ADLER_CHUNK_LEN) {
        for &byte in chunk {
            // wrapping-exception: Adler chunk length 0x15B0 bounds sum1 < 1.5e6 and sum2 < 4.5e9 << u64::MAX
            sum1 = sum1.wrapping_add(u64::from(byte));
            // wrapping-exception: Adler chunk length 0x15B0 bounds sum1 < 1.5e6 and sum2 < 4.5e9 << u64::MAX
            sum2 = sum2.wrapping_add(sum1);
        }
        sum1 %= ADLER_MOD;
        sum2 %= ADLER_MOD;
    }

    let lo = u32::try_from(sum1 & 0xFFFF).unwrap_or(0);
    let hi = u32::try_from(sum2 & 0xFFFF).unwrap_or(0);
    (hi << 16) | lo
}

#[cfg(test)]
mod tests {
    use super::{adler_dwg, crc16_dwg, crc32_ieee, r13_header_crc_xor};

    #[test]
    fn crc16_matches_standard_check_value() {
        // Reflected CRC-16/ARC (poly 0xA001, init 0) of "123456789" is 0xBB3D.
        assert_eq!(crc16_dwg(0, b"123456789"), 0xBB3D);
        assert_eq!(r13_header_crc_xor(3), Some(0xA598));
        assert_eq!(r13_header_crc_xor(6), Some(0x8461));
        assert_eq!(r13_header_crc_xor(7), None);
    }

    #[test]
    fn crc32_matches_ieee_check_value() {
        assert_eq!(crc32_ieee(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn adler_dwg_chains_across_header_and_payload() {
        let whole = adler_dwg(0, b"abcdef");
        let chained = adler_dwg(adler_dwg(0, b"abc"), b"def");
        assert_eq!(whole, chained);
        assert_eq!(adler_dwg(0, &[]), 0);
        // For [1, 2, 3]: s1 = 6, s2 = 1 + 3 + 6 = 10 -> (10 << 16) | 6.
        assert_eq!(adler_dwg(0, &[1, 2, 3]), (10 << 16) | 6);
    }
}
