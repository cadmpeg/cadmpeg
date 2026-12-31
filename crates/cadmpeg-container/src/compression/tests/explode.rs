// SPDX-License-Identifier: Apache-2.0

use crate::compression::explode_dcl_owned;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
use cadmpeg_core::CodecError;

const AIAIAIAIAIAIA: &[u8] = &[0x00, 0x04, 0x82, 0x24, 0x25, 0x8f, 0x80, 0x7f];

fn explode(bytes: &[u8]) -> Result<Vec<u8>, CodecError> {
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::service())?;
    explode_dcl_owned(&ctx, root)
}

#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    written: usize,
}

impl Bits {
    fn member(literal_mode: u8, dictionary: u8) -> Self {
        let mut bits = Self::default();
        bits.value(u32::from(literal_mode), 8);
        bits.value(u32::from(dictionary), 8);
        bits
    }

    fn value(&mut self, value: u32, count: usize) {
        for index in 0..count {
            if self.written.is_multiple_of(8) {
                self.bytes.push(0);
            }
            if (value >> index) & 1 == 1 {
                *self.bytes.last_mut().unwrap() |= 1 << (self.written % 8);
            }
            self.written += 1;
        }
    }

    fn code(&mut self, stored: &str) {
        for bit in stored.bytes() {
            self.value(u32::from(bit == b'1'), 1);
        }
    }

    fn literal(&mut self, byte: u8) {
        self.value(0, 1);
        self.value(u32::from(byte), 8);
    }

    /// The end marker: a copy flag, length symbol 15 (canonical code
    /// `1111111`) and the extra bits 255, so the length 264 + 255 = 519.
    fn end(mut self) -> Vec<u8> {
        self.value(1, 1);
        self.code("0000000");
        self.value(255, 8);
        self.bytes
    }
}

#[test]
fn the_reference_member_explodes() {
    let output = explode(AIAIAIAIAIAIA).expect("the reference member explodes");
    assert_eq!(output, b"AIAIAIAIAIAIA");
}

#[test]
fn bytes_after_the_end_marker_are_not_read() {
    let mut bytes = AIAIAIAIAIAIA.to_vec();
    bytes.extend_from_slice(b"suffix");
    let output = explode(&bytes).expect("the member explodes");
    assert_eq!(output, b"AIAIAIAIAIAIA");
}

/// A copy of length 2 (length symbol 1, code `010`) takes two low distance
/// bits whatever the dictionary: distance symbol 0 and the low bits 1 make
/// the distance 2.
#[test]
fn a_copy_of_length_two_takes_two_low_distance_bits() {
    let mut bits = Bits::member(0, 6);
    for byte in *b"ab" {
        bits.literal(byte);
    }
    bits.value(1, 1);
    bits.code("101");
    bits.code("11");
    bits.value(1, 2);
    let output = explode(&bits.end()).expect("the member explodes");
    assert_eq!(output, b"abab");
}

/// Distance symbol 1 (code `0100`) with the four low bits 3 of the 1 KiB
/// dictionary makes the distance 16 + 3 + 1 = 20.
#[test]
fn a_distance_symbol_above_zero_explodes() {
    let mut bits = Bits::member(0, 4);
    let literals: Vec<u8> = (b'a'..=b't').collect();
    for &byte in &literals {
        bits.literal(byte);
    }
    bits.value(1, 1);
    bits.code("11");
    bits.code("1011");
    bits.value(3, 4);
    let output = explode(&bits.end()).expect("the member explodes");
    assert_eq!(&output[..20], literals.as_slice());
    assert_eq!(&output[20..], b"abc");
}

#[test]
fn coded_literals_explode() {
    let mut bits = Bits::member(1, 6);
    for stored in ["1111", "11011", "100011"] {
        bits.value(0, 1);
        bits.code(stored);
    }
    let output = explode(&bits.end()).expect("the member explodes");
    assert_eq!(output, b" eA");
}

#[test]
fn a_header_outside_the_format_is_refused() {
    for (header, expected) in [
        ([2, 4], "literal mode 2"),
        ([0, 3], "dictionary code 3"),
        ([1, 7], "dictionary code 7"),
    ] {
        let mut bytes = header.to_vec();
        bytes.extend_from_slice(&AIAIAIAIAIAIA[2..]);
        assert!(matches!(
            explode(&bytes),
            Err(CodecError::Malformed(message)) if message.contains(expected)
        ));
    }
}

#[test]
fn a_copy_before_the_start_of_the_output_is_refused() {
    let mut bits = Bits::member(0, 4);
    bits.literal(b'a');
    bits.value(1, 1);
    bits.code("11");
    bits.code("11");
    bits.value(1, 4);
    assert!(matches!(
        explode(&bits.end()),
        Err(CodecError::Malformed(message))
            if message.contains("distance 2 reaches before the start of the 1-byte output")
    ));
}

#[test]
fn a_member_without_its_end_marker_is_refused() {
    for end in [1, 5, AIAIAIAIAIAIA.len() - 1] {
        assert!(matches!(
            explode(&AIAIAIAIAIAIA[..end]),
            Err(CodecError::Malformed(message)) if message == "truncated DCL implode member"
        ));
    }
}

#[test]
fn the_output_is_held_to_the_expansion_limits() {
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_decompressed_bytes_per_expand = 12;
    let (ctx, root) = DecodeContext::from_root_bytes(AIAIAIAIAIAIA, &arena, &policy).expect("root");
    let error =
        explode_dcl_owned(&ctx, root).expect_err("the per-expansion limit refuses the output");
    assert!(matches!(error, CodecError::ResourceLimit(limit)
        if limit.dimension == ResourceDimension::DecompressedBytes && limit.limit == 12));
}

#[test]
fn dcl_bits_reads_across_byte_boundaries_and_rejects_wide_reads() {
    let mut bits = crate::compression::DclBits::new(&[0b1011_0101, 0b1100_1010]);
    assert_eq!(bits.take(0).expect("zero-bit read"), 0);
    assert_eq!(bits.take(3).expect("first 3 bits"), 0b101);
    assert_eq!(bits.take(8).expect("byte-crossing 8 bits"), 0b0101_0110);
    assert_eq!(bits.take(5).expect("remaining 5 bits"), 0b11001);
    assert!(matches!(
        bits.take(1),
        Err(CodecError::Malformed(message)) if message == "truncated DCL implode member"
    ));

    let mut wide = crate::compression::DclBits::new(&[0xff, 0xff]);
    assert!(matches!(
        wide.take(9),
        Err(CodecError::Malformed(message)) if message == "DCL bit read width overflow"
    ));
}
