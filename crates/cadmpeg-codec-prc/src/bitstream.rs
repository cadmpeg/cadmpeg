// SPDX-License-Identifier: Apache-2.0
//! Bounded MSB-first ISO 14739-1 PRC bitstream primitives, compressed IEEE-754
//! double decoder, and schema-entry skipper.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;

/// Maximum byte length of a single string decoded from a PRC bitstream.
// resource-cap: MAX_BITSTREAM_STRING_BYTES = 2
pub(crate) const MAX_BITSTREAM_STRING_BYTES: usize = 4_096;

/// Maximum schema entries skipped before an entity section payload.
// resource-cap: MAX_SCHEMA_ENTRIES = 2
pub(crate) const MAX_SCHEMA_ENTRIES: usize = 256;

/// Maximum delta tokens skipped inside one schema entry.
// resource-cap: MAX_SCHEMA_TOKENS_PER_ENTRY = 2
pub(crate) const MAX_SCHEMA_TOKENS_PER_ENTRY: usize = 1_024;

/// Maximum IEEE-754 double values admitted into the bitstream history table.
// resource-cap: MAX_DOUBLE_DICT_ENTRIES = 2
pub(crate) const MAX_DOUBLE_DICT_ENTRIES: usize = 1_024;

/// MSB-first ISO 14739-1 bitstream reader over an in-memory buffer.
///
/// Tracks the compressed IEEE-754 double dictionary used by dictionary-indexed
/// repeat references and byte-difference mantissa/exponent coding.
pub(crate) struct BitReader<'a> {
    bytes: &'a [u8],
    bit_pos: usize,
    double_history: Vec<f64>,
}

impl<'a> BitReader<'a> {
    pub(crate) const fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            bit_pos: 0,
            double_history: Vec::new(),
        }
    }

    /// Returns `true` when at most 7 bits remain and every remaining bit is zero
    /// (byte-alignment padding at the end of a bitstream).
    pub(crate) fn is_only_zero_padding(&self) -> bool {
        const LOW_MASKS: [u8; 9] = [0x00, 0x01, 0x03, 0x07, 0x0f, 0x1f, 0x3f, 0x7f, 0xff];
        let Some(total_bits) = self.bytes.len().checked_mul(8) else {
            return false;
        };
        let Some(remaining) = total_bits.checked_sub(self.bit_pos) else {
            return true;
        };
        if remaining == 0 {
            return true;
        }
        if remaining >= 8 {
            return false;
        }
        let byte_index = self.bit_pos >> 3;
        let Some(&last_byte) = self.bytes.get(byte_index) else {
            return true;
        };
        let mask = LOW_MASKS.get(remaining).copied().unwrap_or(0xff);
        (last_byte & mask) == 0
    }

    pub(crate) fn read_bit(&mut self) -> Result<bool, CodecError> {
        const BIT_MASKS: [u8; 8] = [0x80, 0x40, 0x20, 0x10, 0x08, 0x04, 0x02, 0x01];
        let byte_index = self.bit_pos >> 3;
        let mask = BIT_MASKS
            .get(self.bit_pos & 7)
            .copied()
            .ok_or_else(|| CodecError::Malformed("PRC bit offset out of range".into()))?;
        let byte = *self
            .bytes
            .get(byte_index)
            .ok_or_else(|| CodecError::Malformed("truncated PRC bitstream".into()))?;
        self.bit_pos = self
            .bit_pos
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("PRC bitstream position overflow".into()))?;
        Ok((byte & mask) != 0)
    }

    pub(crate) fn read_byte(&mut self) -> Result<u8, CodecError> {
        let mut value = 0_u8;
        for _ in 0..8 {
            value <<= 1;
            if self.read_bit()? {
                value |= 1;
            }
        }
        Ok(value)
    }

    /// Reads an MSB-first fixed-width unsigned integer (`1..=32` bits).
    pub(crate) fn read_u32_fixed(&mut self, bit_count: u8) -> Result<u32, CodecError> {
        if bit_count == 0 || bit_count > 32 {
            return Err(CodecError::Malformed(format!(
                "invalid PRC fixed bit width {bit_count}"
            )));
        }
        let mut value = 0_u32;
        for _ in 0..bit_count {
            value <<= 1;
            if self.read_bit()? {
                value |= 1;
            }
        }
        Ok(value)
    }

    pub(crate) fn read_u32(&mut self) -> Result<u32, CodecError> {
        let mut value = 0_u32;
        let mut shift = 0_u32;
        while self.read_bit()? {
            if shift >= 32 {
                return Err(CodecError::Malformed(
                    "PRC unsigned integer exceeds 32 bits".into(),
                ));
            }
            let byte = self.read_byte()?;
            let shifted = u32::from(byte).checked_shl(shift).ok_or_else(|| {
                CodecError::Malformed("PRC unsigned integer exceeds 32 bits".into())
            })?;
            value |= shifted;
            shift = shift.checked_add(8).ok_or_else(|| {
                CodecError::Malformed("PRC unsigned integer exceeds 32 bits".into())
            })?;
        }
        Ok(value)
    }

    pub(crate) fn skip_u32(&mut self) -> Result<(), CodecError> {
        self.read_u32().map(|_| ())
    }

    pub(crate) fn read_i32(&mut self) -> Result<i32, CodecError> {
        let mut raw = 0_u32;
        let mut shift = 0_u32;
        let mut last = 0_u8;
        while self.read_bit()? {
            if shift >= 32 {
                return Err(CodecError::Malformed(
                    "PRC signed integer exceeds 32 bits".into(),
                ));
            }
            last = self.read_byte()?;
            let shifted = u32::from(last).checked_shl(shift).ok_or_else(|| {
                CodecError::Malformed("PRC signed integer exceeds 32 bits".into())
            })?;
            raw |= shifted;
            shift = shift.checked_add(8).ok_or_else(|| {
                CodecError::Malformed("PRC signed integer exceeds 32 bits".into())
            })?;
        }
        if shift > 0 && shift < 32 && (last & 0x80) != 0 {
            let sign_mask = (!0_u32)
                .checked_shl(shift)
                .ok_or_else(|| CodecError::Malformed("PRC signed integer shift overflow".into()))?;
            raw |= sign_mask;
        }
        let signed = if (raw & 0x8000_0000) != 0 {
            i64::from(raw)
                .checked_sub(1_i64 << 32)
                .ok_or_else(|| CodecError::Malformed("PRC signed integer overflow".into()))?
        } else {
            i64::from(raw)
        };
        i32::try_from(signed)
            .map_err(|_| CodecError::Malformed("PRC signed integer out of i32 range".into()))
    }

    pub(crate) fn read_uuid(&mut self) -> Result<[u32; 4], CodecError> {
        Ok([
            self.read_u32()?,
            self.read_u32()?,
            self.read_u32()?,
            self.read_u32()?,
        ])
    }

    pub(crate) fn skip_string(&mut self) -> Result<(), CodecError> {
        self.read_string().map(|_| ())
    }

    pub(crate) fn read_string(&mut self) -> Result<String, CodecError> {
        if !self.read_bit()? {
            return Ok(String::new());
        }
        let length_u32 = self.read_u32()?;
        let length = usize::try_from(length_u32)
            .map_err(|_| CodecError::Malformed("PRC string length overflows usize".into()))?;
        if length > MAX_BITSTREAM_STRING_BYTES {
            return Err(CodecError::Malformed(format!(
                "PRC string length {length} exceeds {MAX_BITSTREAM_STRING_BYTES}"
            )));
        }
        let mut buf = Vec::with_capacity(length);
        for _ in 0..length {
            buf.push(self.read_byte()?);
        }
        Ok(String::from_utf8_lossy(&buf).into_owned())
    }

    /// Reads an ISO 14739-1 string carrying a leading `same_as_current` bit.
    pub(crate) fn read_string_cached(
        &mut self,
        current: &mut String,
    ) -> Result<String, CodecError> {
        if self.read_bit()? {
            return Ok(current.clone());
        }
        let text = self.read_string()?;
        current.clone_from(&text);
        Ok(text)
    }

    /// Reads an optional non-empty string (`present: bool`, then `read_string`).
    pub(crate) fn read_optional_string(&mut self) -> Result<Option<String>, CodecError> {
        if !self.read_bit()? {
            return Ok(None);
        }
        let text = self.read_string()?;
        if text.is_empty() {
            Ok(None)
        } else {
            Ok(Some(text))
        }
    }

    /// Decodes an ISO 14739-1 compressed IEEE-754 double value.
    ///
    /// Prefix coding:
    /// - `0` => `0.0`
    /// - `1 0 0` => `+1.0`
    /// - `1 0 1` => `-1.0`
    /// - `1 1 0 0` => dictionary repeat (`u32` index into history table)
    /// - `1 1 0 1` => full big-endian IEEE-754 64-bit value (pushed to history)
    /// - `1 1 1 0` => byte-difference mantissa/exponent coding from last history value
    /// - `1 1 1 1` => byte-difference mantissa/exponent coding from indexed history value
    ///
    /// Non-finite values (`NaN`, `±Inf`) and out-of-range dictionary indices
    /// are rejected with [`CodecError::Malformed`].
    pub(crate) fn read_double(&mut self) -> Result<f64, CodecError> {
        if !self.read_bit()? {
            return Ok(0.0);
        }
        if !self.read_bit()? {
            return if self.read_bit()? { Ok(-1.0) } else { Ok(1.0) };
        }
        let mode = self.read_u32_fixed(2)?;
        match mode {
            0 => {
                let raw_idx = self.read_u32()?;
                let idx = usize::try_from(raw_idx).map_err(|_| {
                    CodecError::Malformed("PRC double dictionary index overflows usize".into())
                })?;
                self.double_history.get(idx).copied().ok_or_else(|| {
                    CodecError::Malformed(format!(
                        "PRC double dictionary index {idx} out of range (len {})",
                        self.double_history.len()
                    ))
                })
            }
            1 => {
                let mut bytes = [0_u8; 8];
                for slot in &mut bytes {
                    *slot = self.read_byte()?;
                }
                // endian-exception: reconstructed-scalar
                let value = f64::from_be_bytes(bytes);
                self.push_finite_double(value)
            }
            2 => {
                let base = self.double_history.last().copied().unwrap_or(0.0);
                let value = self.read_byte_diff_double(base)?;
                self.push_finite_double(value)
            }
            3 => {
                let raw_idx = self.read_u32()?;
                let idx = usize::try_from(raw_idx).map_err(|_| {
                    CodecError::Malformed("PRC double dictionary index overflows usize".into())
                })?;
                let base = self.double_history.get(idx).copied().ok_or_else(|| {
                    CodecError::Malformed(format!(
                        "PRC double dictionary base index {idx} out of range (len {})",
                        self.double_history.len()
                    ))
                })?;
                let value = self.read_byte_diff_double(base)?;
                self.push_finite_double(value)
            }
            _ => Err(CodecError::Malformed("invalid PRC double mode".into())),
        }
    }

    fn read_byte_diff_double(&mut self, base: f64) -> Result<f64, CodecError> {
        let mask = self.read_byte()?;
        let mut bytes = base.to_be_bytes();
        for (i, slot) in bytes.iter_mut().enumerate() {
            let bit = u32::try_from(i)
                .ok()
                .and_then(|shift| 1_u8.checked_shl(shift))
                .unwrap_or(0);
            if (mask & bit) != 0 {
                *slot = self.read_byte()?;
            }
        }
        // endian-exception: reconstructed-scalar
        Ok(f64::from_be_bytes(bytes))
    }

    fn push_finite_double(&mut self, value: f64) -> Result<f64, CodecError> {
        if !value.is_finite() {
            return Err(CodecError::Malformed(
                "PRC bitstream encodes non-finite IEEE-754 double".into(),
            ));
        }
        if self.double_history.len() >= MAX_DOUBLE_DICT_ENTRIES {
            return Err(CodecError::Malformed(format!(
                "PRC double dictionary exceeds {MAX_DOUBLE_DICT_ENTRIES} entries"
            )));
        }
        self.double_history.push(value);
        Ok(value)
    }

    pub(crate) fn read_vec3(&mut self) -> Result<[f64; 3], CodecError> {
        Ok([
            self.read_double()?,
            self.read_double()?,
            self.read_double()?,
        ])
    }

    pub(crate) fn read_rgb(&mut self) -> Result<[f64; 3], CodecError> {
        let rgb = self.read_vec3()?;
        for &c in &rgb {
            if !c.is_finite() || !(0.0..=1.0).contains(&c) {
                return Err(CodecError::Malformed(format!(
                    "PRC RGB color component {c} outside [0.0, 1.0]"
                )));
            }
        }
        Ok(rgb)
    }

    /// Reads an optional `u32` index (`present: bool`, then `u32`).
    pub(crate) fn read_optional_u32(&mut self) -> Result<Option<u32>, CodecError> {
        if self.read_bit()? {
            Ok(Some(self.read_u32()?))
        } else {
            Ok(None)
        }
    }

    /// Reads an optional `bool` flag (`present: bool`, then `bool`).
    pub(crate) fn read_optional_bool(&mut self) -> Result<Option<bool>, CodecError> {
        if self.read_bit()? {
            Ok(Some(self.read_bit()?))
        } else {
            Ok(None)
        }
    }

    /// Skips ISO 14739-1 schema delta records preceding an entity stream.
    ///
    /// Each schema entry consists of `(entity_type: u32, token_count: u32,
    /// tokens: [u32; token_count])`.
    pub(crate) fn skip_schema_entries(&mut self, count: u32) -> Result<(), CodecError> {
        let entry_count = usize::try_from(count)
            .map_err(|_| CodecError::Malformed("PRC schema entry count overflows usize".into()))?;
        if entry_count > MAX_SCHEMA_ENTRIES {
            return Err(CodecError::Malformed(format!(
                "PRC section declares {count} schema entries, exceeding {MAX_SCHEMA_ENTRIES}"
            )));
        }
        for _ in 0..entry_count {
            let _entity_type = self.read_u32()?;
            let token_count_u32 = self.read_u32()?;
            let token_count = usize::try_from(token_count_u32).map_err(|_| {
                CodecError::Malformed("PRC schema token count overflows usize".into())
            })?;
            if token_count > MAX_SCHEMA_TOKENS_PER_ENTRY {
                return Err(CodecError::Malformed(format!(
                    "PRC schema entry declares {token_count} tokens, exceeding {MAX_SCHEMA_TOKENS_PER_ENTRY}"
                )));
            }
            for _ in 0..token_count {
                self.skip_u32()?;
            }
        }
        Ok(())
    }
}
