// SPDX-License-Identifier: Apache-2.0

use crate::compression::explode_dcl_member_owned;
use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodePolicy, ExpandSpec, ResourceDimension,
};
use cadmpeg_core::CodecError;

/// The DCL reference member: uncoded literals, a 1 KiB dictionary, two
/// literals and one overlapping copy.
const AIAIAIAIAIAIA: &[u8] = &[0x00, 0x04, 0x82, 0x24, 0x25, 0x8f, 0x80, 0x7f];

fn explode(bytes: &[u8], spec: ExpandSpec) -> Result<(Vec<u8>, usize), CodecError> {
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::service())?;
    explode_dcl_member_owned(&ctx, root, spec)
}

/// An LSB-first bit writer: the first bit written is the lowest bit of the
/// first byte.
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

    /// `value` in `count` bits, lowest bit first.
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

    /// A prefix code as stored: its bits in order, each inverted.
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
    let (output, consumed) =
        explode(AIAIAIAIAIAIA, ExpandSpec::Exact(13)).expect("the reference member explodes");
    assert_eq!(output, b"AIAIAIAIAIAIA");
    assert_eq!(consumed, AIAIAIAIAIAIA.len());
}

#[test]
fn bytes_after_the_end_marker_are_not_read() {
    let mut bytes = AIAIAIAIAIAIA.to_vec();
    bytes.extend_from_slice(b"suffix");
    let (output, consumed) = explode(&bytes, ExpandSpec::Unknown).expect("the member explodes");
    assert_eq!(output, b"AIAIAIAIAIAIA");
    assert_eq!(consumed, AIAIAIAIAIAIA.len());
}

/// Three uncoded literals, then a copy of length 3 (length symbol 0, code
/// `00`) from distance 3 (distance symbol 0, code `00`, and the four low bits
/// 2 of the 1 KiB dictionary).
#[test]
fn uncoded_literals_and_a_copy_explode() {
    let mut bits = Bits::member(0, 4);
    for byte in *b"abc" {
        bits.literal(byte);
    }
    bits.value(1, 1);
    bits.code("11");
    bits.code("11");
    bits.value(2, 4);
    let (output, _) = explode(&bits.end(), ExpandSpec::Unknown).expect("the member explodes");
    assert_eq!(output, b"abcabc");
}

/// Coded literals: the space has the canonical code `0000` and `e` the code
/// `00100`.
#[test]
fn coded_literals_explode() {
    let mut bits = Bits::member(1, 6);
    bits.value(0, 1);
    bits.code("1111");
    bits.value(0, 1);
    bits.code("11011");
    let (output, _) = explode(&bits.end(), ExpandSpec::Unknown).expect("the member explodes");
    assert_eq!(output, b" e");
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
            explode(&bytes, ExpandSpec::Unknown),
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
        explode(&bits.end(), ExpandSpec::Unknown),
        Err(CodecError::Malformed(message))
            if message.contains("distance 2 reaches before the start of the 1-byte output")
    ));
}

#[test]
fn a_member_without_its_end_marker_is_refused() {
    for end in [1, 5, AIAIAIAIAIAIA.len() - 1] {
        assert!(matches!(
            explode(&AIAIAIAIAIAIA[..end], ExpandSpec::Unknown),
            Err(CodecError::Malformed(message)) if message == "truncated DCL implode member"
        ));
    }
}

#[test]
fn the_output_is_held_to_the_expansion_limits() {
    assert!(explode(AIAIAIAIAIAIA, ExpandSpec::Exact(12)).is_err());
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_decompressed_bytes_per_expand = 12;
    let (ctx, root) = DecodeContext::from_root_bytes(AIAIAIAIAIAIA, &arena, &policy).expect("root");
    let error = explode_dcl_member_owned(&ctx, root, ExpandSpec::Unknown)
        .expect_err("the per-expansion limit refuses the output");
    assert!(matches!(error, CodecError::ResourceLimit(limit)
        if limit.dimension == ResourceDimension::DecompressedBytes && limit.limit == 12));
}
