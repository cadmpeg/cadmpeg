// SPDX-License-Identifier: Apache-2.0
//! Parse Spatial ACIS `BinaryFile` headers.
//!
//! The admitted ACIS 217 and 218 streams use the 32-bit SAB header layout:
//! a 15-byte `ACIS BinaryFile` magic, four little-endian `u32` words, three
//! `0x07`-tagged strings, and three `0x06`-tagged tolerance doubles. The SAB
//! record stream begins immediately after the doubles.
#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use crate::kernel_header::RefWidth;
use crate::sab::{lex, Lexed};
use cadmpeg_core::decode::View;

use crate::kernel_header::{read_string_region, BinaryHeader, KernelFamily, KernelHeader};
use crate::layout::acisheader_binaryfile4 as acis_bf4;

/// Exact binary ACIS magic, without a width suffix.
pub const MAGIC: &[u8; 15] = b"ACIS BinaryFile";

/// Whether `bytes` starts with the binary ACIS magic and at least one header
/// byte follows it.
pub fn has_acis_magic(bytes: &[u8]) -> bool {
    bytes.len() >= 16 && bytes.starts_with(MAGIC)
}

/// Parse the shared kernel metadata from a 32-bit ACIS binary header.
pub fn parse(bytes: &[u8]) -> Option<BinaryHeader> {
    if !has_acis_magic(bytes) {
        return None;
    }
    let mut header = KernelHeader {
        save_format_version: View::u32_le_at(bytes, acis_bf4::SAVE_FORMAT_VERSION),
        entity_count: View::u32_le_at(bytes, acis_bf4::ENTITY_COUNT).map(u64::from),
        flags: View::u32_le_at(bytes, acis_bf4::FLAGS).map(u64::from),
        product_family: None,
        product_version: None,
        save_date: None,
        scale: None,
        linear: None,
        angular: None,
    };
    let region = read_string_region(bytes, acis_bf4::LEN);
    let [family, version, date] = region.text();
    let [scale, linear, angular] = region.doubles;
    header.product_family = family;
    header.product_version = version;
    header.save_date = date;
    header.scale = scale;
    header.linear = linear;
    header.angular = angular;
    Some(BinaryHeader {
        family: KernelFamily::Acis,
        width: RefWidth::Four,
        metadata: header,
    })
}

const KEY_FLAG_FALSE: u8 = 0x0b;
const KEY_FLAG_TRUE: u8 = 0x0a;

pub(crate) fn skip_key(bytes: &[u8], position: usize) -> usize {
    let Some(next) = position.checked_add(1) else {
        return position;
    };
    match bytes.get(position) {
        Some(&KEY_FLAG_FALSE) => next,
        Some(&KEY_FLAG_TRUE) => match lex(bytes, next, RefWidth::Four) {
            Ok((Lexed::Str(_), end)) => end,
            _ => position,
        },
        _ => position,
    }
}

#[cfg(test)]
mod tests {
    use super::{parse, MAGIC};

    #[test]
    fn parses_32_bit_acis_header_and_record_boundary() {
        let mut bytes = Vec::from(MAGIC.as_slice());
        for value in [21_800_u32, 0, 2, 13] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for value in ["Inventor", "ASM 218.0 synthetic", "Synthetic"] {
            bytes.push(0x07);
            bytes.push(u8::try_from(value.len()).expect("short string"));
            bytes.extend_from_slice(value.as_bytes());
        }
        for value in [10.0_f64, 1.0e-6, 1.0e-10] {
            bytes.push(0x06);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        let record_start = bytes.len();
        bytes.extend_from_slice(&[0x0d, 9]);
        bytes.extend_from_slice(b"asmheader");
        bytes.push(0x11);
        let history_start = bytes.len();
        bytes.extend_from_slice(&[0x0d, 11]);
        bytes.extend_from_slice(b"delta_state");

        let header = parse(&bytes).expect("ACIS header");
        assert_eq!(header.width.bytes(), 4);
        assert_eq!(header.metadata.save_format_version, Some(21_800));
        assert_eq!(header.metadata.entity_count, Some(2));
        assert_eq!(header.metadata.flags, Some(13));
        assert_eq!(header.record_stream_start(&bytes), Some(record_start));
        assert_eq!(header.solved_record_limit(&bytes), Some(history_start));
    }

    #[test]
    fn extended_history_boundary_resolves_interned_names() {
        let mut bytes = Vec::from(MAGIC.as_slice());
        for value in [1_500_u32, 0, 1, 1] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for value in ["ACIS", "15.0 synthetic", "Synthetic"] {
            bytes.push(0x07);
            bytes.push(u8::try_from(value.len()).expect("short string"));
            bytes.extend_from_slice(value.as_bytes());
        }
        for value in [10.0_f64, 1.0e-6, 1.0e-10] {
            bytes.push(0x06);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        // Extended header key string: absent (0x0b = false).
        bytes.push(0x0b);
        let record_start = bytes.len();
        let mut first = b"point%".to_vec();
        first.extend_from_slice(&1_u32.to_le_bytes());
        bytes.push(0x0d);
        bytes.push(u8::try_from(first.len()).expect("short name"));
        bytes.extend_from_slice(&first);
        bytes.push(0x11);
        let history_start = bytes.len();
        let mut boundary = b"delta_state%".to_vec();
        boundary.extend_from_slice(&2_u32.to_le_bytes());
        bytes.push(0x0d);
        bytes.push(u8::try_from(boundary.len()).expect("short name"));
        bytes.extend_from_slice(&boundary);
        bytes.push(0x11);

        let header = parse(&bytes).expect("extended ACIS header");
        assert!(header.metadata.has_extended_records());
        assert_eq!(header.record_stream_start(&bytes), Some(record_start));
        assert_eq!(header.solved_record_limit(&bytes), Some(history_start));
    }

    #[test]
    fn truncated_acis_and_asm_headers_never_panic() {
        for magic in [
            b"ACIS BinaryFile".as_slice(),
            b"ASM BinaryFile4".as_slice(),
            b"ASM BinaryFile8".as_slice(),
        ] {
            let mut full = magic.to_vec();
            full.extend_from_slice(&[0; 32]);
            full.extend_from_slice(&[0x07, 0xff, b'a']);
            for len in 0..=full.len() {
                if let Some(header) = crate::kernel_header::BinaryHeader::parse(&full[..len]) {
                    assert_eq!(header.record_stream_start(&full[..len]), None);
                    assert_eq!(header.solved_record_limit(&full[..len]), None);
                }
                let _ = crate::asm_header::has_asm_magic(&full[..len]);
                let _ = crate::asm_header::record_count(&full[..len]);
            }
        }
    }
}
