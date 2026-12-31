// SPDX-License-Identifier: Apache-2.0
//! MSB-first ISO 14739-1 bitstream reader, prefix-coded doubles, Huffman
//! arrays, and schema extension evaluator.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod double;
pub(crate) mod schema;

use std::fmt;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

/// Maximum admitted length of a single PRC string in bytes.
// resource-cap: MAX_STRING_BYTES = 2
pub(crate) const MAX_STRING_BYTES: usize = 16 * 1024 * 1024;

/// Maximum elements admitted for an array whose entries may consume zero bits
/// (for example a single-symbol zero-length Huffman code).
// resource-cap: MAX_ZERO_BIT_ELEMENTS = 2
pub(crate) const MAX_ZERO_BIT_ELEMENTS: usize = 1 << 24;

/// Error returned while decoding an ISO 14739-1 bitstream, always carrying the
/// bit offset within the inflated section.
#[derive(Debug)]
pub(crate) enum BitError {
    /// Unexpected end of bitstream.
    Truncated { bit_pos: usize, detail: String },
    /// Invalid field encoding, value, or tag.
    Invalid { bit_pos: usize, detail: String },
    /// Unsupported entity or schema construct.
    Unsupported { bit_pos: usize, detail: String },
    /// Decode budget or resource limit exceeded.
    Limit(CodecError),
}

impl BitError {
    pub(crate) fn truncated(bit_pos: usize, detail: impl Into<String>) -> Self {
        Self::Truncated {
            bit_pos,
            detail: detail.into(),
        }
    }

    pub(crate) fn invalid(bit_pos: usize, detail: impl Into<String>) -> Self {
        Self::Invalid {
            bit_pos,
            detail: detail.into(),
        }
    }

    pub(crate) fn unsupported(bit_pos: usize, detail: impl Into<String>) -> Self {
        Self::Unsupported {
            bit_pos,
            detail: detail.into(),
        }
    }
}

impl fmt::Display for BitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated { bit_pos, detail } => {
                write!(f, "PRC bitstream truncated at bit {bit_pos}: {detail}")
            }
            Self::Invalid { bit_pos, detail } => {
                write!(f, "PRC bitstream invalid at bit {bit_pos}: {detail}")
            }
            Self::Unsupported { bit_pos, detail } => {
                write!(f, "PRC bitstream unsupported at bit {bit_pos}: {detail}")
            }
            Self::Limit(err) => write!(f, "{err}"),
        }
    }
}

impl From<CodecError> for BitError {
    fn from(err: CodecError) -> Self {
        Self::Limit(err)
    }
}

impl From<BitError> for CodecError {
    fn from(err: BitError) -> Self {
        match err {
            BitError::Limit(limit) => limit,
            other => Self::Malformed(other.to_string()),
        }
    }
}

/// Decoded compressed entity type tag used inside compressed B-rep streams.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CompressedEntityTag {
    /// True when the tag names a compressed curve; false for a compressed face.
    pub(crate) is_curve: bool,
    /// ISO 14739-1 compressed entity subtype identifier.
    pub(crate) kind: u8,
}

/// MSB-first bit cursor over one inflated ISO 14739-1 section payload.
pub(crate) struct BitReader<'a> {
    data: &'a [u8],
    bit_pos: usize,
    total_bits: usize,
}

impl<'a> BitReader<'a> {
    /// Creates a reader positioned at bit 0 of `data`.
    pub(crate) fn new(data: &'a [u8]) -> Self {
        let total_bits = data.len().checked_mul(8).unwrap_or(0);
        Self {
            data,
            bit_pos: 0,
            total_bits,
        }
    }

    /// Current bit offset from the start of the section.
    #[inline]
    pub(crate) const fn bit_pos(&self) -> usize {
        self.bit_pos
    }

    /// Total number of bits in the underlying byte slice.
    #[inline]
    pub(crate) const fn total_bits(&self) -> usize {
        self.total_bits
    }

    /// Number of unread bits remaining.
    #[inline]
    pub(crate) const fn bits_left(&self) -> usize {
        match self.total_bits.checked_sub(self.bit_pos) {
            Some(rem) => rem,
            None => 0,
        }
    }

    /// Moves the cursor to `bit_pos`.
    pub(crate) fn seek(&mut self, bit_pos: usize) -> Result<(), BitError> {
        if bit_pos > self.total_bits {
            return Err(BitError::truncated(bit_pos, "seek past end of section"));
        }
        self.bit_pos = bit_pos;
        Ok(())
    }

    /// Advances the cursor by `bit_count` bits without decoding them.
    pub(crate) fn skip(&mut self, bit_count: usize) -> Result<(), BitError> {
        let next = self
            .bit_pos
            .checked_add(bit_count)
            .ok_or_else(|| BitError::truncated(self.bit_pos, "skip offset overflow"))?;
        if next > self.total_bits {
            return Err(BitError::truncated(
                self.bit_pos,
                format!("cannot skip {bit_count} bits ({} left)", self.bits_left()),
            ));
        }
        self.bit_pos = next;
        Ok(())
    }

    /// Returns true when every unread bit to the end of the section is zero.
    pub(crate) fn is_only_zero_padding(&self) -> bool {
        if self.bit_pos >= self.total_bits {
            return true;
        }
        let mut byte_idx = self.bit_pos >> 3;
        let bit_off = self.bit_pos & 7;
        if bit_off != 0 {
            let mask = 0xFF_u8 >> bit_off;
            if let Some(&b) = self.data.get(byte_idx) {
                if (b & mask) != 0 {
                    return false;
                }
            }
            let Some(next_idx) = byte_idx.checked_add(1) else {
                return true;
            };
            byte_idx = next_idx;
        }
        self.data
            .get(byte_idx..)
            .is_some_and(|tail| tail.iter().all(|&b| b == 0))
    }

    /// Returns remaining bit count when any unread bit is non-zero, or `0`
    /// when only zero padding remains.
    pub(crate) fn trailing_nonzero_bits(&self) -> usize {
        if self.is_only_zero_padding() {
            0
        } else {
            self.bits_left()
        }
    }

    /// Reads one bit as a boolean (`0` = false, `1` = true).
    #[inline]
    pub(crate) fn read_bool(&mut self) -> Result<bool, BitError> {
        let pos = self.bit_pos;
        if pos >= self.total_bits {
            return Err(BitError::truncated(pos, "expected 1 bit"));
        }
        let byte_idx = pos >> 3;
        let shift = 7usize
            .checked_sub(pos & 7)
            .ok_or_else(|| BitError::invalid(pos, "bit offset out of range"))?;
        let Some(&byte) = self.data.get(byte_idx) else {
            return Err(BitError::truncated(pos, "byte index out of range"));
        };
        let Some(next_pos) = pos.checked_add(1) else {
            return Err(BitError::truncated(pos, "bit position overflow"));
        };
        self.bit_pos = next_pos;
        Ok(((byte >> shift) & 1) != 0)
    }

    /// Reads `count` bits (`0..=32`) MSB-first into a `u32`.
    #[inline]
    pub(crate) fn read_bits(&mut self, count: u32) -> Result<u32, BitError> {
        if count == 0 {
            return Ok(0);
        }
        if count > 32 {
            return Err(BitError::invalid(
                self.bit_pos,
                format!("bit width {count} exceeds 32"),
            ));
        }
        let count_usize = usize::try_from(count)
            .map_err(|_| BitError::invalid(self.bit_pos, "bit width overflows usize"))?;
        if self.bits_left() < count_usize {
            return Err(BitError::truncated(
                self.bit_pos,
                format!("expected {count} bits ({} left)", self.bits_left()),
            ));
        }
        let mut out: u32 = 0;
        let mut rem = count_usize;
        let mut pos = self.bit_pos;
        while rem > 0 {
            let bi = pos >> 3;
            let bo = pos & 7;
            let avail = 8usize
                .checked_sub(bo)
                .ok_or_else(|| BitError::invalid(pos, "bit offset out of range"))?;
            let take = rem.min(avail);
            let shift = avail
                .checked_sub(take)
                .ok_or_else(|| BitError::invalid(pos, "bit shift underflow"))?;
            let mask_shift = 8usize
                .checked_sub(take)
                .ok_or_else(|| BitError::invalid(pos, "bit mask shift underflow"))?;
            let mask = u32::from(0xFF_u8 >> mask_shift);
            let Some(&byte) = self.data.get(bi) else {
                return Err(BitError::truncated(pos, "byte index out of range"));
            };
            let piece = (u32::from(byte) >> shift) & mask;
            out = if take == 32 {
                piece
            } else {
                (out << take) | piece
            };
            pos = pos
                .checked_add(take)
                .ok_or_else(|| BitError::truncated(pos, "bit position overflow"))?;
            rem = rem
                .checked_sub(take)
                .ok_or_else(|| BitError::invalid(pos, "bit remaining count underflow"))?;
        }
        self.bit_pos = pos;
        Ok(out)
    }

    /// Reads one unsigned byte (8 bits MSB-first).
    #[inline]
    pub(crate) fn read_u8(&mut self) -> Result<u8, BitError> {
        u8::try_from(self.read_bits(8)?)
            .map_err(|_| BitError::invalid(self.bit_pos, "byte value overflow"))
    }

    /// Reads one signed byte (8 bits MSB-first, two's complement).
    #[inline]
    pub(crate) fn read_i8(&mut self) -> Result<i8, BitError> {
        Ok(i8::from_ne_bytes([self.read_u8()?]))
    }

    /// Reads one little-endian 16-bit unsigned integer stored as two bytes.
    pub(crate) fn read_u16_le(&mut self) -> Result<u16, BitError> {
        let lo = self.read_u8()?;
        let hi = self.read_u8()?;
        // endian-exception: reconstructed-scalar
        Ok(u16::from_le_bytes([lo, hi]))
    }

    /// Reads one little-endian IEEE-754 binary32 value stored as four bytes.
    pub(crate) fn read_f32_le(&mut self) -> Result<f32, BitError> {
        let b0 = self.read_u8()?;
        let b1 = self.read_u8()?;
        let b2 = self.read_u8()?;
        let b3 = self.read_u8()?;
        // endian-exception: reconstructed-scalar
        Ok(f32::from_le_bytes([b0, b1, b2, b3]))
    }

    /// Reads `count` whole bytes (aligned or unaligned) into a new `Vec<u8>`.
    pub(crate) fn read_bytes(
        &mut self,
        ctx: Option<&DecodeContext<'_>>,
        count: usize,
    ) -> Result<Vec<u8>, BitError> {
        let bits_needed = count
            .checked_mul(8)
            .ok_or_else(|| BitError::truncated(self.bit_pos, "byte count overflows bits"))?;
        if self.bits_left() < bits_needed {
            return Err(BitError::truncated(
                self.bit_pos,
                format!("expected {count} bytes ({} bits left)", self.bits_left()),
            ));
        }
        if let Some(c) = ctx {
            c.charge_entities(
                cadmpeg_core::decode::u64_from_index(count),
                "PRC byte array",
            )?;
        }
        if self.bit_pos.trailing_zeros() >= 3 {
            let start = self.bit_pos >> 3;
            let end = start
                .checked_add(count)
                .ok_or_else(|| BitError::truncated(self.bit_pos, "byte slice overflow"))?;
            let slice = self
                .data
                .get(start..end)
                .ok_or_else(|| BitError::truncated(self.bit_pos, "byte slice out of bounds"))?;
            self.bit_pos = self
                .bit_pos
                .checked_add(bits_needed)
                .ok_or_else(|| BitError::truncated(self.bit_pos, "bit position overflow"))?;
            return Ok(slice.to_vec());
        }
        let mut out = Vec::new();
        out.try_reserve_exact(count)
            .map_err(|_| BitError::invalid(self.bit_pos, "byte array allocation failed"))?;
        for _ in 0..count {
            out.push(self.read_u8()?);
        }
        Ok(out)
    }

    /// Reads an ISO 14739-1 continuation-bit unsigned 32-bit integer
    /// (up to four little-endian bytes, each preceded by a `1` bit, terminated
    /// by a `0` bit).
    #[inline]
    pub(crate) fn read_u32(&mut self) -> Result<u32, BitError> {
        let start = self.bit_pos;
        let mut val: u32 = 0;
        let mut count: u32 = 0;
        while self.read_bool()? {
            if count >= 4 {
                return Err(BitError::invalid(start, "u32 varint exceeds 4 bytes"));
            }
            let byte = u32::from(self.read_u8()?);
            let shift = count
                .checked_mul(8)
                .ok_or_else(|| BitError::invalid(start, "u32 varint shift overflow"))?;
            val |= byte << shift;
            count = count
                .checked_add(1)
                .ok_or_else(|| BitError::invalid(start, "u32 varint count overflow"))?;
        }
        Ok(val)
    }

    /// Peeks the next `u32` varint without advancing the cursor.
    pub(crate) fn peek_u32(&mut self) -> Result<u32, BitError> {
        let saved = self.bit_pos;
        let val = self.read_u32()?;
        self.bit_pos = saved;
        Ok(val)
    }

    /// Reads an ISO 14739-1 continuation-bit signed 32-bit integer,
    /// sign-extended from bit 7 of the last byte emitted.
    #[inline]
    pub(crate) fn read_i32(&mut self) -> Result<i32, BitError> {
        let start = self.bit_pos;
        let mut val: u32 = 0;
        let mut count: u32 = 0;
        while self.read_bool()? {
            if count >= 4 {
                return Err(BitError::invalid(start, "i32 varint exceeds 4 bytes"));
            }
            let byte = u32::from(self.read_u8()?);
            let shift = count
                .checked_mul(8)
                .ok_or_else(|| BitError::invalid(start, "i32 varint shift overflow"))?;
            val |= byte << shift;
            count = count
                .checked_add(1)
                .ok_or_else(|| BitError::invalid(start, "i32 varint count overflow"))?;
        }
        if count == 0 {
            return Ok(0);
        }
        if count < 4 {
            let bit_width = count
                .checked_mul(8)
                .ok_or_else(|| BitError::invalid(start, "i32 varint width overflow"))?;
            let sign_shift = bit_width
                .checked_sub(1)
                .ok_or_else(|| BitError::invalid(start, "i32 varint sign shift underflow"))?;
            let sign_mask = 1u32 << sign_shift;
            if (val & sign_mask) != 0 {
                let width_mask = (1u32 << bit_width)
                    .checked_sub(1)
                    .ok_or_else(|| BitError::invalid(start, "i32 varint mask underflow"))?;
                let high_mask = !width_mask;
                val |= high_mask;
            }
        }
        Ok(i32::from_ne_bytes(val.to_ne_bytes()))
    }

    /// Reads an ISO 14739-1 compressed IEEE-754 binary64 value.
    #[inline]
    pub(crate) fn read_double(&mut self) -> Result<f64, BitError> {
        double::read_double(self)
    }

    /// Reads a 2D vector of two compressed doubles.
    pub(crate) fn read_vec2(&mut self) -> Result<[f64; 2], BitError> {
        Ok([self.read_double()?, self.read_double()?])
    }

    /// Reads a 3D vector of three compressed doubles.
    pub(crate) fn read_vec3(&mut self) -> Result<[f64; 3], BitError> {
        Ok([
            self.read_double()?,
            self.read_double()?,
            self.read_double()?,
        ])
    }

    /// Validates an array count against the remaining bits assuming each item
    /// takes at least `min_bits_each` bits.
    pub(crate) fn read_length(&mut self, min_bits_each: usize) -> Result<usize, BitError> {
        let start = self.bit_pos;
        let count_u32 = self.read_u32()?;
        let count = usize::try_from(count_u32)
            .map_err(|_| BitError::invalid(start, "array count overflows usize"))?;
        if min_bits_each > 0 {
            let max_fit = self.bits_left().checked_div(min_bits_each).unwrap_or(0);
            if count > max_fit {
                return Err(BitError::truncated(
                    start,
                    format!(
                        "array count {count} exceeds {} bits left ({min_bits_each} bits/item)",
                        self.bits_left()
                    ),
                ));
            }
        } else if count > MAX_ZERO_BIT_ELEMENTS {
            return Err(BitError::invalid(
                start,
                format!("array count {count} exceeds zero-bit element cap"),
            ));
        }
        Ok(count)
    }

    /// Reads an unsigned integer stored in `bit_count` bits (`0..=32`).
    pub(crate) fn read_u32_varbits(&mut self, bit_count: u32) -> Result<u32, BitError> {
        self.read_bits(bit_count)
    }

    /// Reads a sign bit followed by `bit_count - 1` magnitude bits (`0..=32`).
    pub(crate) fn read_i32_varbits(&mut self, bit_count: u32) -> Result<i32, BitError> {
        if bit_count > 32 {
            return Err(BitError::invalid(
                self.bit_pos,
                format!("signed variable-bit width {bit_count} exceeds 32"),
            ));
        }
        if bit_count == 0 {
            return Ok(0);
        }
        let negative = self.read_bool()?;
        let mag = if bit_count == 1 {
            0
        } else {
            let mag_bits = bit_count
                .checked_sub(1)
                .ok_or_else(|| BitError::invalid(self.bit_pos, "varbit width underflow"))?;
            self.read_bits(mag_bits)?
        };
        if !negative {
            return i32::try_from(mag)
                .map_err(|_| BitError::invalid(self.bit_pos, "positive varbit exceeds i32"));
        }
        let mag_i64 = i64::from(mag);
        let negated = mag_i64
            .checked_neg()
            .ok_or_else(|| BitError::invalid(self.bit_pos, "negative varbit overflow"))?;
        i32::try_from(negated)
            .map_err(|_| BitError::invalid(self.bit_pos, "negative varbit exceeds i32"))
    }

    /// Reads a 5-bit width followed by an unsigned integer of that width.
    pub(crate) fn read_nbits_then_u32(&mut self) -> Result<u32, BitError> {
        let width = self.read_bits(5)?;
        self.read_bits(width)
    }

    /// Reads a quantized double: sign bit plus `bit_count - 1` magnitude bits
    /// scaled by `tolerance` (`1..=32`).
    pub(crate) fn read_double_varbits(
        &mut self,
        bit_count: u32,
        tolerance: f64,
    ) -> Result<f64, BitError> {
        if bit_count == 0 || bit_count > 32 {
            return Err(BitError::invalid(
                self.bit_pos,
                format!("double variable-bit width {bit_count} out of 1..=32"),
            ));
        }
        let negative = self.read_bool()?;
        if bit_count == 1 {
            return Ok(if negative { -0.0 } else { 0.0 });
        }
        let mag_bits = bit_count
            .checked_sub(1)
            .ok_or_else(|| BitError::invalid(self.bit_pos, "double varbit width underflow"))?;
        let mag = self.read_bits(mag_bits)?;
        let val = f64::from(mag) * tolerance;
        Ok(if negative { -val } else { val })
    }

    /// Reads three quantized doubles of width `bit_count` scaled by `tolerance`.
    pub(crate) fn read_point_varbits(
        &mut self,
        bit_count: u32,
        tolerance: f64,
    ) -> Result<[f64; 3], BitError> {
        Ok([
            self.read_double_varbits(bit_count, tolerance)?,
            self.read_double_varbits(bit_count, tolerance)?,
            self.read_double_varbits(bit_count, tolerance)?,
        ])
    }

    /// Reads a compressed entity type tag (`curve` flag, then 2/4-bit kind).
    pub(crate) fn read_compressed_entity_type(&mut self) -> Result<CompressedEntityTag, BitError> {
        let start = self.bit_pos;
        if !self.read_bool()? {
            let face = u8::try_from(self.read_bits(4)?)
                .map_err(|_| BitError::invalid(start, "compressed face tag overflow"))?;
            if face > 14 {
                return Err(BitError::invalid(
                    start,
                    format!("compressed face tag {face} out of 0..=14"),
                ));
            }
            return Ok(CompressedEntityTag {
                is_curve: false,
                kind: face,
            });
        }
        let curve = self.read_bits(2)?;
        if curve < 3 {
            let kind = u8::try_from(curve)
                .map_err(|_| BitError::invalid(start, "compressed curve tag overflow"))?;
            return Ok(CompressedEntityTag {
                is_curve: true,
                kind,
            });
        }
        let rare = self.read_bits(2)?;
        let kind = match rare {
            0 => 12,
            1 => 13,
            other => {
                return Err(BitError::invalid(
                    start,
                    format!("unknown extended compressed curve tag 3/{other}"),
                ));
            }
        };
        Ok(CompressedEntityTag {
            is_curve: true,
            kind,
        })
    }

    /// Reads a compressed 128-bit UUID (four continuation-bit `u32` words).
    pub(crate) fn read_uuid_compressed(&mut self) -> Result<[u32; 4], BitError> {
        Ok([
            self.read_u32()?,
            self.read_u32()?,
            self.read_u32()?,
            self.read_u32()?,
        ])
    }

    /// Reads a PRC string (presence bit, length in bytes, UTF-8 with Latin-1
    /// fallback for legacy bytes).
    pub(crate) fn read_string(
        &mut self,
        ctx: Option<&DecodeContext<'_>>,
    ) -> Result<String, BitError> {
        if !self.read_bool()? {
            return Ok(String::new());
        }
        let start = self.bit_pos;
        let len = self.read_length(8)?;
        if len > MAX_STRING_BYTES {
            return Err(BitError::invalid(
                start,
                format!("string length {len} exceeds {MAX_STRING_BYTES}"),
            ));
        }
        let raw = self.read_bytes(ctx, len)?;
        Ok(match String::from_utf8(raw) {
            Ok(s) => s,
            Err(err) => err.into_bytes().into_iter().map(char::from).collect(),
        })
    }

    /// Advances past a PRC string without allocating it.
    pub(crate) fn skip_string(&mut self) -> Result<(), BitError> {
        if !self.read_bool()? {
            return Ok(());
        }
        let start = self.bit_pos;
        let len = self.read_length(8)?;
        if len > MAX_STRING_BYTES {
            return Err(BitError::invalid(
                start,
                format!("string length {len} exceeds {MAX_STRING_BYTES}"),
            ));
        }
        let bits = len
            .checked_mul(8)
            .ok_or_else(|| BitError::truncated(start, "string bit length overflow"))?;
        self.skip(bits)
    }

    /// Reads a `UserData` block (`bit_count: u32`, followed by `bit_count` raw
    /// bits) and returns the bit count without retaining opaque bytes.
    pub(crate) fn read_user_data(&mut self) -> Result<u32, BitError> {
        let start = self.bit_pos;
        let bits_u32 = self.read_u32()?;
        let bits = usize::try_from(bits_u32)
            .map_err(|_| BitError::invalid(start, "UserData bit count overflows usize"))?;
        self.skip(bits)?;
        Ok(bits_u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_writer::BitWriter;

    #[test]
    fn round_trips_varints_strings_and_primitives() {
        let mut w = BitWriter::new();
        w.write_bool(true);
        w.write_bool(false);
        w.write_u8(0xA5);
        w.write_i8(-42);
        w.write_u16_le(0x1234);
        w.write_u32_le(0xDEAD_BEEF);
        w.write_f32_le(3.25);
        for u in [0u32, 1, 127, 255, 256, 65_535, 0x1234_5678, u32::MAX] {
            w.write_u32(u);
        }
        for i in [
            0i32,
            -1,
            1,
            -128,
            127,
            -129,
            128,
            -32_768,
            32_767,
            i32::MIN,
            i32::MAX,
        ] {
            w.write_i32(i);
        }
        w.write_string("");
        w.write_string("hello-prc");
        w.write_user_data(&[true, false, true]);

        let bytes = w.finish();
        let mut r = BitReader::new(&bytes);
        assert!(r.read_bool().unwrap());
        assert!(!r.read_bool().unwrap());
        assert_eq!(r.read_u8().unwrap(), 0xA5);
        assert_eq!(r.read_i8().unwrap(), -42);
        assert_eq!(r.read_u16_le().unwrap(), 0x1234);
        assert_eq!(
            [r.read_u16_le().unwrap(), r.read_u16_le().unwrap()],
            [0xBEEF, 0xDEAD]
        );
        assert_eq!(r.read_f32_le().unwrap(), 3.25);
        for u in [0u32, 1, 127, 255, 256, 65_535, 0x1234_5678, u32::MAX] {
            assert_eq!(r.read_u32().unwrap(), u);
        }
        for i in [
            0i32,
            -1,
            1,
            -128,
            127,
            -129,
            128,
            -32_768,
            32_767,
            i32::MIN,
            i32::MAX,
        ] {
            assert_eq!(r.read_i32().unwrap(), i);
        }
        assert_eq!(r.read_string(None).unwrap(), "");
        assert_eq!(r.read_string(None).unwrap(), "hello-prc");
        assert_eq!(r.read_user_data().unwrap(), 3);
        assert!(r.is_only_zero_padding());
    }

    #[test]
    fn rejects_truncated_stream_and_oversized_counts() {
        let mut r = BitReader::new(&[]);
        assert!(matches!(
            r.read_bool(),
            Err(BitError::Truncated { bit_pos: 0, .. })
        ));

        let mut w = BitWriter::new();
        w.write_u32(100);
        let bytes = w.finish();
        let mut r = BitReader::new(&bytes);
        assert!(matches!(r.read_length(8), Err(BitError::Truncated { .. })));

        // Five consecutive continuation bits exceed 4-byte u32 encoding.
        let mut bad = BitWriter::new();
        for _ in 0..4 {
            bad.write_bool(true);
            bad.write_u8(1);
        }
        bad.write_bool(true);
        let bad_bytes = bad.finish();
        let mut r = BitReader::new(&bad_bytes);
        assert!(matches!(r.read_u32(), Err(BitError::Invalid { .. })));
    }
}
