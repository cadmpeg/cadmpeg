// SPDX-License-Identifier: Apache-2.0
//! Bounds-checked MSB-first bit-stream reader for `AutoCAD` `.dwg` records
//! (R13 through R2018+).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use crate::dialect::DwgVersion;

/// Maximum single string length (in characters or UTF-16 code units) admitted
/// when reading a DWG text field.
// resource-cap: MAX_BIT_STRING_LEN = 2
const MAX_BIT_STRING_LEN: usize = 1024 * 1024;

/// Maximum byte length admitted for one Extended Entity Data (`EED`) block.
// resource-cap: MAX_EED_BLOCK_BYTES = 2
const MAX_EED_BLOCK_BYTES: usize = 65_535;

/// Maximum number of `EED` blocks admitted on one object record.
// resource-cap: MAX_EED_BLOCKS = 1
const MAX_EED_BLOCKS: usize = 256;

/// Error returned by checked [`BitReader`] operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BitError {
    /// Read attempted past the end of the active bit window.
    Eof,
    /// Invalid compact code (for example `BB == 3` in a `BD` double).
    InvalidCode,
    /// Handle byte length exceeded 8 or code exceeded 14.
    InvalidHandle,
    /// Modular integer exceeded its encoded width limit.
    InvalidModular,
    /// Declared string or byte-run length exceeded safety bounds.
    InvalidLength,
    /// Bit-offset arithmetic overflowed `usize`.
    LengthOverflow,
}

impl core::fmt::Display for BitError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Eof => f.write_str("unexpected end of bit stream"),
            Self::InvalidCode => f.write_str("invalid compact bit code"),
            Self::InvalidHandle => f.write_str("invalid handle reference"),
            Self::InvalidModular => f.write_str("invalid modular integer"),
            Self::InvalidLength => f.write_str("declared length exceeds bound"),
            Self::LengthOverflow => f.write_str("bit offset overflow"),
        }
    }
}

/// Raw handle reference parsed by [`BitReader::read_h`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct RawHandle {
    /// Reference code (`0..=14`); `6`, `8`, `0xA`, `0xC` are relative.
    pub(crate) code: u8,
    /// Byte count of the encoded value (`0..=8`).
    pub(crate) size: u8,
    /// Encoded big-endian unsigned integer value.
    pub(crate) value: u64,
}

impl RawHandle {
    /// Resolves this handle against `ref_handle` (the enclosing object handle).
    pub(crate) const fn resolve(self, ref_handle: u64) -> u64 {
        match self.code {
            // wrapping-exception: DWG relative handle offsets wrap modulo 2^64
            0x6 => ref_handle.wrapping_add(1),
            // wrapping-exception: DWG relative handle offsets wrap modulo 2^64
            0x8 => ref_handle.wrapping_sub(1),
            // wrapping-exception: DWG relative handle offsets wrap modulo 2^64
            0xA => ref_handle.wrapping_add(self.value),
            // wrapping-exception: DWG relative handle offsets wrap modulo 2^64
            0xC => ref_handle.wrapping_sub(self.value),
            _ => self.value,
        }
    }
}

/// Color value decoded from `CMC` or `ENC` fields.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct DwgColor {
    /// Raw ACI index (`0` `ByBlock`, `256` `ByLayer`, `1..=255` palette).
    pub(crate) index: u16,
    /// Raw true-color / method word (`0xC2` true RGB, `0xC3` ACI, etc.).
    pub(crate) rgb: u32,
    /// Color flags (`0x20` alpha, `0x40` book handle, `0x80` RGB in `ENC`).
    pub(crate) flag: u8,
    /// Optional transparency word (`ENC` flag `0x20`).
    pub(crate) alpha_raw: Option<u32>,
    /// Optional color name.
    pub(crate) name: Option<String>,
    /// Optional color book name.
    pub(crate) book_name: Option<String>,
}

impl DwgColor {
    /// Returns the color method byte encoded in the top byte of `rgb` on R2004+.
    pub(crate) const fn method_byte(&self) -> u8 {
        let [_, _, _, method] = self.rgb.to_le_bytes();
        method
    }

    /// Returns `true` when this color inherits `ByLayer` across R13–R2018+.
    pub(crate) const fn is_bylayer(&self) -> bool {
        match self.method_byte() {
            0xC0 => true,
            0xC1..=0xC3 => false,
            _ => self.index == 256,
        }
    }

    /// Returns `true` when this color inherits `ByBlock` across R13–R2018+.
    pub(crate) const fn is_byblock(&self) -> bool {
        match self.method_byte() {
            0xC1 => true,
            0xC0 | 0xC2 | 0xC3 => false,
            _ => self.index == 0,
        }
    }

    /// Returns the resolved ACI index (`0` = `ByBlock`, `256` = `ByLayer`, `1..=255` = palette),
    /// or `None` when the color encodes true RGB (`0xC2`).
    pub(crate) fn resolved_aci(&self) -> Option<u16> {
        let [aci, _, _, _] = self.rgb.to_le_bytes();
        match self.method_byte() {
            0xC0 => Some(256),
            0xC1 => Some(0),
            0xC2 => None,
            0xC3 => Some(u16::from(aci)),
            _ => Some(self.index),
        }
    }

    /// Returns the explicit 24-bit RGB triple when encoded with method `0xC2`.
    pub(crate) const fn true_rgb(&self) -> Option<[u8; 3]> {
        if self.method_byte() == 0xC2 {
            let [b, g, r, _] = self.rgb.to_le_bytes();
            Some([r, g, b])
        } else {
            None
        }
    }
}

/// Extended Entity Data (`EED`) chunk attached to an object record header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EedChunk {
    /// Registered application handle (`APPID`).
    pub(crate) app_handle: RawHandle,
    /// Raw payload bytes.
    pub(crate) bytes: Vec<u8>,
}

/// `TIMEBLL` timestamp (`days` Julian day, `ms` milliseconds in day).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct TimeBll {
    /// Whole days.
    pub(crate) days: u32,
    /// Milliseconds within day.
    pub(crate) ms: u32,
}

/// Bounded MSB-first bit-stream cursor over a byte slice.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BitReader<'a> {
    data: &'a [u8],
    bit_pos: usize,
    bit_end: usize,
    version: DwgVersion,
    codepage: u16,
    replaced_text: bool,
}

fn checked_bit_len(byte_len: usize) -> Result<usize, BitError> {
    byte_len.checked_mul(8).ok_or(BitError::LengthOverflow)
}

impl<'a> BitReader<'a> {
    /// Creates a reader covering `[0, data.len() * 8)` bits.
    pub(crate) fn new(
        data: &'a [u8],
        version: DwgVersion,
        codepage: u16,
    ) -> Result<Self, BitError> {
        let bit_end = checked_bit_len(data.len())?;
        Ok(Self {
            data,
            bit_pos: 0,
            bit_end,
            version,
            codepage,
            replaced_text: false,
        })
    }

    /// Creates a reader restricted to `[bit_start, bit_end)`.
    pub(crate) fn window(
        data: &'a [u8],
        bit_start: usize,
        bit_end: usize,
        version: DwgVersion,
        codepage: u16,
    ) -> Result<Self, BitError> {
        let max_bits = checked_bit_len(data.len())?;
        if bit_start > bit_end || bit_end > max_bits {
            return Err(BitError::Eof);
        }
        Ok(Self {
            data,
            bit_pos: bit_start,
            bit_end,
            version,
            codepage,
            replaced_text: false,
        })
    }

    /// Current bit offset from the start of the backing slice.
    pub(crate) const fn position(&self) -> usize {
        self.bit_pos
    }

    /// Exclusive ending bit offset.
    pub(crate) const fn end(&self) -> usize {
        self.bit_end
    }

    /// Number of unread bits remaining in the active window.
    pub(crate) const fn remaining(&self) -> usize {
        match self.bit_end.checked_sub(self.bit_pos) {
            Some(rem) => rem,
            None => 0,
        }
    }

    /// Underlying backing slice.
    #[cfg(test)]
    pub(crate) const fn bytes(&self) -> &'a [u8] {
        self.data
    }

    /// Repositions the cursor within `[0, bit_end]`.
    pub(crate) fn seek(&mut self, bit_pos: usize) -> Result<(), BitError> {
        if bit_pos > self.bit_end {
            return Err(BitError::Eof);
        }
        self.bit_pos = bit_pos;
        Ok(())
    }

    /// Skips `bits` unread bits.
    pub(crate) fn skip_bits(&mut self, bits: usize) -> Result<(), BitError> {
        let next = self
            .bit_pos
            .checked_add(bits)
            .ok_or(BitError::LengthOverflow)?;
        if next > self.bit_end {
            return Err(BitError::Eof);
        }
        self.bit_pos = next;
        Ok(())
    }

    /// Aligns the cursor forward to the next byte boundary if not already aligned.
    #[cfg(test)]
    pub(crate) fn align_byte(&mut self) -> Result<(), BitError> {
        let rem = self.bit_pos & 7;
        if rem != 0 {
            let pad = 8_usize.checked_sub(rem).ok_or(BitError::LengthOverflow)?;
            self.skip_bits(pad)?;
        }
        Ok(())
    }

    /// Reads `n` bits (`0..=64`) in MSB-first order.
    pub(crate) fn read_bits(&mut self, n: u8) -> Result<u64, BitError> {
        let count = usize::from(n);
        if count > 64 {
            return Err(BitError::InvalidLength);
        }
        let end = self
            .bit_pos
            .checked_add(count)
            .ok_or(BitError::LengthOverflow)?;
        if end > self.bit_end {
            return Err(BitError::Eof);
        }
        let mut out: u64 = 0;
        let mut pos = self.bit_pos;
        let mut left = count;
        while left > 0 {
            let byte_idx = pos >> 3;
            let bit_off = pos & 7;
            let take = 8_usize
                .checked_sub(bit_off)
                .ok_or(BitError::LengthOverflow)?
                .min(left);
            let byte = *self.data.get(byte_idx).ok_or(BitError::Eof)?;
            let take_u8 = u8::try_from(take).map_err(|_| BitError::LengthOverflow)?;
            let shift_usize = 8_usize
                .checked_sub(bit_off)
                .and_then(|v| v.checked_sub(take))
                .ok_or(BitError::LengthOverflow)?;
            let shift = u32::try_from(shift_usize).map_err(|_| BitError::LengthOverflow)?;
            let mask = if take_u8 == 8 {
                0xFF_u8
            } else {
                1_u8.checked_shl(u32::from(take_u8))
                    .and_then(|v| v.checked_sub(1))
                    .ok_or(BitError::LengthOverflow)?
            };
            let chunk = u64::from(byte.checked_shr(shift).ok_or(BitError::LengthOverflow)? & mask);
            out = out
                .checked_shl(u32::from(take_u8))
                .ok_or(BitError::LengthOverflow)?
                | chunk;
            pos = pos.checked_add(take).ok_or(BitError::LengthOverflow)?;
            left = left.checked_sub(take).ok_or(BitError::LengthOverflow)?;
        }
        self.bit_pos = end;
        Ok(out)
    }

    /// Reads one `B` bit as `bool`.
    pub(crate) fn read_b(&mut self) -> Result<bool, BitError> {
        Ok(self.read_bits(1)? != 0)
    }

    /// Reads a 2-bit `BB` code (`0..=3`).
    pub(crate) fn read_bb(&mut self) -> Result<u8, BitError> {
        u8::try_from(self.read_bits(2)?).map_err(|_| BitError::InvalidCode)
    }

    /// Reads a 4-bit nibble (`4BITS`).
    pub(crate) fn read_4bits(&mut self) -> Result<u8, BitError> {
        u8::try_from(self.read_bits(4)?).map_err(|_| BitError::InvalidCode)
    }

    /// Reads one raw byte (`RC`).
    pub(crate) fn read_rc(&mut self) -> Result<u8, BitError> {
        if self.bit_pos.trailing_zeros() >= 3 {
            let end = self
                .bit_pos
                .checked_add(8)
                .ok_or(BitError::LengthOverflow)?;
            if end > self.bit_end {
                return Err(BitError::Eof);
            }
            let b = *self.data.get(self.bit_pos >> 3).ok_or(BitError::Eof)?;
            self.bit_pos = end;
            return Ok(b);
        }
        u8::try_from(self.read_bits(8)?).map_err(|_| BitError::Eof)
    }

    /// Reads `len` raw bytes (`TF`) into a newly allocated vector.
    pub(crate) fn read_bytes(&mut self, len: usize) -> Result<Vec<u8>, BitError> {
        let bits = len.checked_mul(8).ok_or(BitError::LengthOverflow)?;
        let end = self
            .bit_pos
            .checked_add(bits)
            .ok_or(BitError::LengthOverflow)?;
        if end > self.bit_end {
            return Err(BitError::Eof);
        }
        if self.bit_pos.trailing_zeros() >= 3 {
            let mut start_byte = self.bit_pos >> 3;
            let slice = cadmpeg_core::bytes::take_at_checked(self.data, &mut start_byte, len)
                .map_err(|error| match error {
                    cadmpeg_core::bytes::RangeError::Truncated => BitError::Eof,
                    _ => BitError::LengthOverflow,
                })?;
            self.bit_pos = end;
            return Ok(slice.to_vec());
        }
        let mut out = Vec::new();
        out.try_reserve_exact(len)
            .map_err(|_| BitError::InvalidLength)?;
        for _ in 0..len {
            out.push(self.read_rc()?);
        }
        Ok(out)
    }

    /// Reads a fixed-size byte array `[u8; N]`.
    pub(crate) fn read_array<const N: usize>(&mut self) -> Result<[u8; N], BitError> {
        let mut out = [0_u8; N];
        let bits = N.checked_mul(8).ok_or(BitError::LengthOverflow)?;
        let end = self
            .bit_pos
            .checked_add(bits)
            .ok_or(BitError::LengthOverflow)?;
        if end > self.bit_end {
            return Err(BitError::Eof);
        }
        if self.bit_pos.trailing_zeros() >= 3 {
            let mut start = self.bit_pos >> 3;
            let slice = cadmpeg_core::bytes::take_at_checked(self.data, &mut start, N).map_err(
                |error| match error {
                    cadmpeg_core::bytes::RangeError::Truncated => BitError::Eof,
                    _ => BitError::LengthOverflow,
                },
            )?;
            out.copy_from_slice(slice);
            self.bit_pos = end;
            return Ok(out);
        }
        for slot in &mut out {
            *slot = self.read_rc()?;
        }
        Ok(out)
    }

    /// Reads a little-endian raw short (`RS`).
    pub(crate) fn read_rs(&mut self) -> Result<u16, BitError> {
        let bytes = self.read_array::<2>()?;
        // endian-exception: reconstructed-scalar
        Ok(u16::from_le_bytes(bytes))
    }

    /// Reads a big-endian raw short (`RS_BE`).
    #[cfg(test)]
    pub(crate) fn read_rs_be(&mut self) -> Result<u16, BitError> {
        let bytes = self.read_array::<2>()?;
        Ok(u16::from_be_bytes(bytes))
    }

    /// Reads a little-endian raw long (`RL`).
    pub(crate) fn read_rl(&mut self) -> Result<u32, BitError> {
        let bytes = self.read_array::<4>()?;
        // endian-exception: reconstructed-scalar
        Ok(u32::from_le_bytes(bytes))
    }

    /// Reads a little-endian raw 64-bit integer (`RLL`).
    pub(crate) fn read_rll(&mut self) -> Result<u64, BitError> {
        let bytes = self.read_array::<8>()?;
        // endian-exception: reconstructed-scalar
        Ok(u64::from_le_bytes(bytes))
    }

    /// Reads a little-endian IEEE 754 double (`RD`).
    pub(crate) fn read_rd(&mut self) -> Result<f64, BitError> {
        let bytes = self.read_array::<8>()?;
        // endian-exception: reconstructed-scalar
        Ok(f64::from_le_bytes(bytes))
    }

    /// Reads a compact bit-short (`BS`).
    pub(crate) fn read_bs(&mut self) -> Result<u16, BitError> {
        match self.read_bb()? {
            0 => self.read_rs(),
            1 => Ok(u16::from(self.read_rc()?)),
            2 => Ok(0),
            _ => Ok(256),
        }
    }

    /// Reads a signed compact bit-short (`BSd`).
    pub(crate) fn read_bs_signed(&mut self) -> Result<i16, BitError> {
        let raw = self.read_bs()?.to_le_bytes();
        // endian-exception: reconstructed-scalar
        Ok(i16::from_le_bytes(raw))
    }

    /// Reads a compact bit-long (`BL`).
    pub(crate) fn read_bl(&mut self) -> Result<u32, BitError> {
        match self.read_bb()? {
            0 => self.read_rl(),
            1 => Ok(u32::from(self.read_rc()?)),
            2 => Ok(0),
            _ => Err(BitError::InvalidCode),
        }
    }

    /// Reads a signed compact bit-long (`BLd`).
    pub(crate) fn read_bl_signed(&mut self) -> Result<i32, BitError> {
        let raw = self.read_bl()?.to_le_bytes();
        // endian-exception: reconstructed-scalar
        Ok(i32::from_le_bytes(raw))
    }

    /// Reads a compact bit-long-long (`BLL`: fixed 3-bit length + LE bytes).
    pub(crate) fn read_bll(&mut self) -> Result<u64, BitError> {
        let len = self.read_bits(3)?;
        let mut out: u64 = 0;
        for idx in 0..len {
            let b = u64::from(self.read_rc()?);
            let bit_shift = idx.checked_mul(8).ok_or(BitError::LengthOverflow)?;
            let shift = u32::try_from(bit_shift).map_err(|_| BitError::LengthOverflow)?;
            out |= b.checked_shl(shift).ok_or(BitError::LengthOverflow)?;
        }
        Ok(out)
    }

    /// Reads a compact bit-double (`BD`).
    pub(crate) fn read_bd(&mut self) -> Result<f64, BitError> {
        match self.read_bb()? {
            0 => self.read_rd(),
            1 => Ok(1.0),
            2 => Ok(0.0),
            _ => Err(BitError::InvalidCode),
        }
    }

    /// Reads a bit-double with default (`DD`), preserving high-order bytes of `default`.
    pub(crate) fn read_dd(&mut self, default: f64) -> Result<f64, BitError> {
        match self.read_bb()? {
            0 => Ok(default),
            1 => {
                let mut raw = default.to_le_bytes();
                let patch = self.read_array::<4>()?;
                raw[..4].copy_from_slice(&patch);
                // endian-exception: reconstructed-scalar
                Ok(f64::from_le_bytes(raw))
            }
            2 => {
                let mut raw = default.to_le_bytes();
                let patch = self.read_array::<6>()?;
                raw[4] = patch[0];
                raw[5] = patch[1];
                raw[0] = patch[2];
                raw[1] = patch[3];
                raw[2] = patch[4];
                raw[3] = patch[5];
                // endian-exception: reconstructed-scalar
                Ok(f64::from_le_bytes(raw))
            }
            _ => self.read_rd(),
        }
    }

    /// Reads a bit-thickness (`BT`).
    pub(crate) fn read_bt(&mut self) -> Result<f64, BitError> {
        if self.version.is_at_least_r2000() && self.read_b()? {
            return Ok(0.0);
        }
        self.read_bd()
    }

    /// Reads a bit-extrusion (`BE`).
    pub(crate) fn read_be(&mut self) -> Result<[f64; 3], BitError> {
        if self.version.is_at_least_r2000() && self.read_b()? {
            return Ok([0.0, 0.0, 1.0]);
        }
        let x = self.read_bd()?;
        let y = self.read_bd()?;
        let mut z = self.read_bd()?;
        if x == 0.0 && y == 0.0 {
            z = if z <= 0.0 { -1.0 } else { 1.0 };
        }
        Ok([x, y, z])
    }

    /// Reads two raw doubles (`2RD`).
    pub(crate) fn read_2rd(&mut self) -> Result<[f64; 2], BitError> {
        Ok([self.read_rd()?, self.read_rd()?])
    }

    /// Reads two bit-doubles (`2BD`).
    pub(crate) fn read_2bd(&mut self) -> Result<[f64; 2], BitError> {
        Ok([self.read_bd()?, self.read_bd()?])
    }

    /// Reads three raw doubles (`3RD`).
    pub(crate) fn read_3rd(&mut self) -> Result<[f64; 3], BitError> {
        Ok([self.read_rd()?, self.read_rd()?, self.read_rd()?])
    }

    /// Reads three bit-doubles (`3BD`).
    pub(crate) fn read_3bd(&mut self) -> Result<[f64; 3], BitError> {
        Ok([self.read_bd()?, self.read_bd()?, self.read_bd()?])
    }

    /// Reads a `TIMEBLL` pair (`days`, `ms`).
    pub(crate) fn read_timebll(&mut self) -> Result<TimeBll, BitError> {
        Ok(TimeBll {
            days: self.read_bl()?,
            ms: self.read_bl()?,
        })
    }

    /// Reads a signed modular char (`MC`, up to 5 bytes).
    pub(crate) fn read_mc(&mut self) -> Result<i32, BitError> {
        const MC_MAX_POS: u64 = 0x7FFF_FFFF;
        const MC_MIN_MAG: u64 = 0x8000_0000;
        let mut acc: u64 = 0;
        let mut shift: u32 = 0;
        for _ in 0..5 {
            let b = self.read_rc()?;
            if (b & 0x80) == 0 {
                let negative = (b & 0x40) != 0;
                acc |= u64::from(b & 0x3F)
                    .checked_shl(shift)
                    .ok_or(BitError::InvalidModular)?;
                if negative && acc == MC_MIN_MAG {
                    return Ok(i32::MIN);
                }
                if acc > MC_MAX_POS {
                    return Err(BitError::InvalidModular);
                }
                let mag = i32::try_from(acc).map_err(|_| BitError::InvalidModular)?;
                return if negative {
                    mag.checked_neg().ok_or(BitError::InvalidModular)
                } else {
                    Ok(mag)
                };
            }
            acc |= u64::from(b & 0x7F)
                .checked_shl(shift)
                .ok_or(BitError::InvalidModular)?;
            shift = shift.checked_add(7).ok_or(BitError::InvalidModular)?;
        }
        Err(BitError::InvalidModular)
    }

    /// Reads an unsigned modular char (`UMC`, up to 10 bytes).
    pub(crate) fn read_umc(&mut self) -> Result<u64, BitError> {
        let mut acc: u64 = 0;
        let mut shift: u32 = 0;
        for _ in 0..10 {
            let b = self.read_rc()?;
            if shift == 63 && b > 1 {
                return Err(BitError::InvalidModular);
            }
            acc |= u64::from(b & 0x7F)
                .checked_shl(shift)
                .ok_or(BitError::InvalidModular)?;
            if (b & 0x80) == 0 {
                return Ok(acc);
            }
            shift = shift.checked_add(7).ok_or(BitError::InvalidModular)?;
        }
        Err(BitError::InvalidModular)
    }

    /// Reads a modular short (`MS`, up to two 16-bit LE words).
    pub(crate) fn read_ms(&mut self) -> Result<u32, BitError> {
        let mut acc: u32 = 0;
        let mut shift: u32 = 0;
        for _ in 0..2 {
            let word = self.read_rs()?;
            acc |= u32::from(word & 0x7FFF)
                .checked_shl(shift)
                .ok_or(BitError::InvalidModular)?;
            if (word & 0x8000) == 0 {
                return Ok(acc);
            }
            shift = shift.checked_add(15).ok_or(BitError::InvalidModular)?;
        }
        Err(BitError::InvalidModular)
    }

    /// Reads an R2010+ compact object type (`BOT` / `OT`).
    pub(crate) fn read_bot(&mut self) -> Result<u16, BitError> {
        match self.read_bb()? {
            0 => Ok(u16::from(self.read_rc()?)),
            1 => u16::from(self.read_rc()?)
                .checked_add(0x1F0)
                .ok_or(BitError::LengthOverflow),
            _ => self.read_rs(),
        }
    }

    /// Reads an object type code (`BS` through R2007, `BOT` from R2010+).
    pub(crate) fn read_object_type(&mut self) -> Result<u16, BitError> {
        if self.version.is_at_least_r2010() {
            self.read_bot()
        } else {
            self.read_bs()
        }
    }

    /// Reads a handle reference (`H`).
    pub(crate) fn read_h(&mut self) -> Result<RawHandle, BitError> {
        let tag = self.read_rc()?;
        let code = (tag >> 4) & 0x0F;
        let size = tag & 0x0F;
        if size > 8 || code > 14 {
            return Err(BitError::InvalidHandle);
        }
        let mut value: u64 = 0;
        for _ in 0..size {
            value = (value << 8) | u64::from(self.read_rc()?);
        }
        Ok(RawHandle { code, size, value })
    }

    /// Reads a single-byte codepage-encoded string (`TV`).
    pub(crate) fn read_tv(&mut self) -> Result<String, BitError> {
        let len = usize::from(self.read_bs()?);
        if len > MAX_BIT_STRING_LEN {
            return Err(BitError::InvalidLength);
        }
        let raw = self.read_bytes(len)?;
        Ok(decode_codepage_bytes(&raw, self.codepage))
    }

    /// Whether a string read so far held an unpaired surrogate, which its
    /// text states as U+FFFD.
    pub(crate) const fn replaced_text(&self) -> bool {
        self.replaced_text
    }

    /// Reads a UTF-16LE string (`TU`).
    pub(crate) fn read_tu(&mut self) -> Result<String, BitError> {
        let units = usize::from(self.read_bs()?);
        if units > MAX_BIT_STRING_LEN {
            return Err(BitError::InvalidLength);
        }
        let byte_len = units.checked_mul(2).ok_or(BitError::LengthOverflow)?;
        let raw = self.read_bytes(byte_len)?;
        self.utf16_text(&raw, units)
    }

    /// The UTF-16LE text of `units` code units of `raw`, up to the first NUL.
    /// An unpaired surrogate reads as U+FFFD and marks the reader.
    pub(crate) fn utf16_text(&mut self, raw: &[u8], units: usize) -> Result<String, BitError> {
        if let Ok(text) = cadmpeg_core::decode::utf16le_text(raw, units, true) {
            return Ok(text);
        }
        self.replaced_text = true;
        cadmpeg_core::decode::utf16le_lossy_text(raw, units, true)
            .map_err(|_| BitError::InvalidLength)
    }

    /// Reads a version-dependent string (`TV` before R2007, `TU` from R2007+).
    pub(crate) fn read_t(&mut self) -> Result<String, BitError> {
        if self.version.is_at_least_r2007() {
            self.read_tu()
        } else {
            self.read_tv()
        }
    }

    /// Reads a `CMC` color value, reading optional name strings from `str_reader`
    /// on R2007+ when present.
    pub(crate) fn read_cmc(
        &mut self,
        str_reader: Option<&mut BitReader<'_>>,
    ) -> Result<DwgColor, BitError> {
        let index = self.read_bs()?;
        let mut color = DwgColor {
            index,
            ..DwgColor::default()
        };
        if self.version.is_at_least_r2004() {
            color.rgb = self.read_bl()?;
            color.flag = self.read_rc()?;
            if color.flag < 4 {
                if self.version.is_at_least_r2007() {
                    if let Some(sr) = str_reader {
                        if (color.flag & 1) != 0 {
                            color.name = Some(sr.read_t()?);
                        }
                        if (color.flag & 2) != 0 {
                            color.book_name = Some(sr.read_t()?);
                        }
                    }
                } else {
                    if (color.flag & 1) != 0 {
                        color.name = Some(self.read_t()?);
                    }
                    if (color.flag & 2) != 0 {
                        color.book_name = Some(self.read_t()?);
                    }
                }
            }
        }
        Ok(color)
    }

    /// Reads an `ENC` entity color value (R2004+).
    pub(crate) fn read_enc(
        &mut self,
        str_reader: Option<&mut BitReader<'_>>,
    ) -> Result<DwgColor, BitError> {
        let raw = self.read_bs()?;
        let flag = u8::try_from((raw >> 8) & 0xFF).unwrap_or(0);
        let index = raw & 0x01FF;
        let mut rgb = 0_u32;
        if (flag & 0x40) == 0 && (flag & 0x80) != 0 {
            rgb = self.read_bl()?;
        }
        let alpha_raw = if (flag & 0x20) != 0 {
            Some(self.read_bl()?)
        } else {
            None
        };
        let (mut name, mut book_name) = (None, None);
        if let Some(sr) = str_reader.filter(|_| self.version.is_at_least_r2007()) {
            if (flag & 0x41) == 0x41 {
                name = Some(sr.read_t()?);
            }
            if (flag & 0x42) == 0x42 {
                book_name = Some(sr.read_t()?);
            }
        } else {
            if (flag & 0x41) == 0x41 {
                name = Some(self.read_tv()?);
            }
            if (flag & 0x42) == 0x42 {
                book_name = Some(self.read_tv()?);
            }
        }
        Ok(DwgColor {
            index,
            rgb,
            flag,
            alpha_raw,
            name,
            book_name,
        })
    }

    /// Reads zero or more Extended Entity Data (`EED`) blocks terminated by size `0`.
    pub(crate) fn read_eed(&mut self, max_record_bytes: usize) -> Result<Vec<EedChunk>, BitError> {
        let mut blocks = Vec::new();
        for _ in 0..MAX_EED_BLOCKS {
            let size_u16 = self.read_bs()?;
            if size_u16 == 0 {
                return Ok(blocks);
            }
            let size = usize::from(size_u16);
            if size > MAX_EED_BLOCK_BYTES || size > max_record_bytes {
                return Err(BitError::InvalidLength);
            }
            let app_handle = self.read_h()?;
            let bytes = self.read_bytes(size)?;
            blocks.push(EedChunk { app_handle, bytes });
        }
        Err(BitError::InvalidLength)
    }

    /// Reads a preview length (`RL` through R2007, `BLL` from R2010+).
    pub(crate) fn read_preview_size(&mut self) -> Result<usize, BitError> {
        let raw = if self.version.is_at_least_r2010() {
            self.read_bll()?
        } else {
            u64::from(self.read_rl()?)
        };
        usize::try_from(raw).map_err(|_| BitError::InvalidLength)
    }
}

/// Decodes a NUL-terminated single-byte string using the drawing codepage.
pub(crate) fn decode_codepage_bytes(raw: &[u8], codepage: u16) -> String {
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    let slice = raw.get(..end).unwrap_or(&[]);
    if slice.is_empty() {
        return String::new();
    }
    let encoding = encoding_for_codepage(codepage);
    let (decoded, _, _) = encoding.decode(slice);
    decoded.into_owned()
}

fn encoding_for_codepage(codepage: u16) -> &'static encoding_rs::Encoding {
    match codepage {
        0 | 45 => encoding_rs::UTF_8,
        1 | 2 | 30 => encoding_rs::WINDOWS_1252,
        3 => encoding_rs::ISO_8859_2,
        4 => encoding_rs::ISO_8859_3,
        5 => encoding_rs::ISO_8859_4,
        6 => encoding_rs::ISO_8859_5,
        7 => encoding_rs::ISO_8859_6,
        8 => encoding_rs::ISO_8859_7,
        9 => encoding_rs::ISO_8859_8,
        10 | 33 => encoding_rs::WINDOWS_1254,
        22 | 38 => encoding_rs::SHIFT_JIS,
        23 => encoding_rs::MACINTOSH,
        24 | 41 => encoding_rs::BIG5,
        25 | 40 | 42 => encoding_rs::EUC_KR,
        27 => encoding_rs::IBM866,
        28 => encoding_rs::WINDOWS_1250,
        29 => encoding_rs::WINDOWS_1251,
        31 | 39 => encoding_rs::GBK,
        32 => encoding_rs::WINDOWS_1253,
        34 => encoding_rs::WINDOWS_1255,
        35 => encoding_rs::WINDOWS_1256,
        36 => encoding_rs::WINDOWS_1257,
        37 => encoding_rs::WINDOWS_874,
        44 => encoding_rs::WINDOWS_1258,
        _ => encoding_rs::WINDOWS_1252,
    }
}

/// Minimal MSB-first bit writer for synthetic unit and integration test fixtures.
#[cfg(test)]
#[derive(Clone)]
pub(crate) struct BitWriter {
    buf: Vec<u8>,
    bit_len: usize,
    version: DwgVersion,
}

#[cfg(test)]
impl BitWriter {
    pub(crate) fn new(version: DwgVersion) -> Self {
        Self {
            buf: Vec::new(),
            bit_len: 0,
            version,
        }
    }

    pub(crate) fn bit_len(&self) -> usize {
        self.bit_len
    }

    pub(crate) fn finish(self) -> Vec<u8> {
        self.buf
    }

    pub(crate) fn write_bits(&mut self, value: u64, count: u8) {
        for i in (0..count).rev() {
            let bit = u8::try_from((value >> u32::from(i)) & 1).unwrap_or(0);
            let byte_i = self.bit_len >> 3;
            let shift = 7 - (self.bit_len & 7);
            if byte_i == self.buf.len() {
                self.buf.push(0);
            }
            self.buf[byte_i] |= bit << shift;
            self.bit_len += 1;
        }
    }

    pub(crate) fn write_b(&mut self, v: bool) {
        self.write_bits(u64::from(v), 1);
    }

    pub(crate) fn write_bb(&mut self, v: u8) {
        self.write_bits(u64::from(v & 3), 2);
    }

    pub(crate) fn write_rc(&mut self, v: u8) {
        self.write_bits(u64::from(v), 8);
    }

    pub(crate) fn write_bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_rc(b);
        }
    }

    pub(crate) fn write_rs(&mut self, v: u16) {
        self.write_bytes(&v.to_le_bytes());
    }

    pub(crate) fn write_rs_be(&mut self, v: u16) {
        self.write_bytes(&v.to_be_bytes());
    }

    pub(crate) fn write_rl(&mut self, v: u32) {
        self.write_bytes(&v.to_le_bytes());
    }

    pub(crate) fn write_rd(&mut self, v: f64) {
        self.write_bytes(&v.to_le_bytes());
    }

    pub(crate) fn write_bs(&mut self, v: u16) {
        if v == 0 {
            self.write_bb(2);
        } else if v == 256 {
            self.write_bb(3);
        } else if v < 256 {
            self.write_bb(1);
            self.write_rc(u8::try_from(v).unwrap_or(0));
        } else {
            self.write_bb(0);
            self.write_rs(v);
        }
    }

    pub(crate) fn write_bl(&mut self, v: u32) {
        if v == 0 {
            self.write_bb(2);
        } else if v < 256 {
            self.write_bb(1);
            self.write_rc(u8::try_from(v).unwrap_or(0));
        } else {
            self.write_bb(0);
            self.write_rl(v);
        }
    }

    pub(crate) fn write_bll(&mut self, mut v: u64) {
        let mut bytes = Vec::new();
        while v > 0 {
            bytes.push(u8::try_from(v & 0xFF).unwrap_or(0));
            v >>= 8;
        }
        let cnt = u8::try_from(bytes.len()).unwrap_or(0);
        self.write_bits(u64::from(cnt), 3);
        self.write_bytes(&bytes);
    }

    pub(crate) fn write_bd(&mut self, v: f64) {
        if v == 0.0 {
            self.write_bb(2);
        } else if v == 1.0 {
            self.write_bb(1);
        } else {
            self.write_bb(0);
            self.write_rd(v);
        }
    }

    pub(crate) fn write_ms(&mut self, v: u32) {
        if v > 0x7FFF {
            let lo = u16::try_from((v & 0x7FFF) | 0x8000).unwrap_or(0);
            let hi = u16::try_from(v >> 15).unwrap_or(0);
            self.write_rs(lo);
            self.write_rs(hi);
        } else {
            self.write_rs(u16::try_from(v).unwrap_or(0));
        }
    }

    pub(crate) fn write_umc(&mut self, mut v: u64) {
        while v > 0x7F {
            self.write_rc(u8::try_from((v & 0x7F) | 0x80).unwrap_or(0));
            v >>= 7;
        }
        self.write_rc(u8::try_from(v).unwrap_or(0));
    }

    pub(crate) fn write_mc(&mut self, v: i32) {
        let negative = v < 0;
        let mut mag = u64::from(v.unsigned_abs());
        let mut bytes = Vec::new();
        loop {
            let low = u8::try_from(mag & 0x7F).unwrap_or(0);
            mag >>= 7;
            bytes.push(low);
            if mag == 0 {
                break;
            }
        }
        if let Some(&last) = bytes.last() {
            if (last & 0x40) != 0 {
                bytes.push(0);
            }
        }
        let last_idx = bytes.len() - 1;
        for (idx, b) in bytes.into_iter().enumerate() {
            let mut out = b;
            if idx == last_idx {
                if negative {
                    out |= 0x40;
                }
            } else {
                out |= 0x80;
            }
            self.write_rc(out);
        }
    }

    pub(crate) fn write_bot(&mut self, v: u16) {
        if v < 256 {
            self.write_bb(0);
            self.write_rc(u8::try_from(v).unwrap_or(0));
        } else if (0x1F0..=0x2EF).contains(&v) {
            self.write_bb(1);
            self.write_rc(u8::try_from(v - 0x1F0).unwrap_or(0));
        } else {
            self.write_bb(2);
            self.write_rs(v);
        }
    }

    pub(crate) fn write_h(&mut self, code: u8, value: u64) {
        let mut be = [0_u8; 8];
        be.copy_from_slice(&value.to_be_bytes());
        let start = be.iter().position(|&b| b != 0).unwrap_or(8);
        let size = u8::try_from(8 - start).unwrap_or(0);
        self.write_rc((code << 4) | size);
        self.write_bytes(&be[start..]);
    }

    pub(crate) fn write_tv(&mut self, s: &str) {
        let mut bytes = s.as_bytes().to_vec();
        bytes.push(0);
        self.write_bs(u16::try_from(bytes.len()).unwrap_or(0));
        self.write_bytes(&bytes);
    }

    pub(crate) fn write_tu(&mut self, s: &str) {
        let units: Vec<u16> = s.encode_utf16().chain(core::iter::once(0)).collect();
        self.write_bs(u16::try_from(units.len()).unwrap_or(0));
        for u in units {
            self.write_rs(u);
        }
    }

    pub(crate) fn write_t(&mut self, s: &str) {
        if self.version.is_at_least_r2007() {
            self.write_tu(s);
        } else {
            self.write_tv(s);
        }
    }

    pub(crate) fn write_align_byte(&mut self) {
        let rem = self.bit_len & 7;
        if rem != 0 {
            self.write_bits(0, u8::try_from(8 - rem).unwrap_or(0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_core_bit_primitives_and_rejects_truncation() {
        let mut w = BitWriter::new(DwgVersion::Ac1032);
        w.write_b(true);
        w.write_bb(2);
        w.write_bs(0);
        w.write_bs(42);
        w.write_bs(256);
        w.write_bs(1234);
        w.write_bl(99_999);
        w.write_bll(0x0102_0304);
        w.write_bd(0.0);
        w.write_bd(1.0);
        w.write_bd(3.5);
        w.write_ms(0x8123);
        w.write_umc(0x4000);
        w.write_mc(-1234);
        w.write_mc(567);
        w.write_bot(19);
        w.write_bot(500);
        w.write_h(0x5, 0x1A2B);
        w.write_tv("hi");
        w.write_tu("ok");
        w.write_rs_be(0x1234);
        w.write_t("tval");
        let buf = w.finish();

        let mut r = BitReader::new(&buf, DwgVersion::Ac1032, 30).unwrap();
        assert_eq!(r.end(), buf.len() * 8);
        assert_eq!(r.bytes().len(), buf.len());
        assert!(r.read_b().unwrap());
        assert_eq!(r.read_bb().unwrap(), 2);
        assert_eq!(r.read_bs().unwrap(), 0);
        assert_eq!(r.read_bs().unwrap(), 42);
        assert_eq!(r.read_bs().unwrap(), 256);
        assert_eq!(r.read_bs().unwrap(), 1234);
        assert_eq!(r.read_bl().unwrap(), 99_999);
        assert_eq!(r.read_bll().unwrap(), 0x0102_0304);
        assert_eq!(r.read_bd().unwrap(), 0.0);
        assert_eq!(r.read_bd().unwrap(), 1.0);
        assert_eq!(r.read_bd().unwrap(), 3.5);
        assert_eq!(r.read_ms().unwrap(), 0x8123);
        assert_eq!(r.read_umc().unwrap(), 0x4000);
        assert_eq!(r.read_mc().unwrap(), -1234);
        assert_eq!(r.read_mc().unwrap(), 567);
        assert_eq!(r.read_bot().unwrap(), 19);
        assert_eq!(r.read_bot().unwrap(), 500);
        let h = r.read_h().unwrap();
        assert_eq!(h.code, 5);
        assert_eq!(h.resolve(0), 0x1A2B);
        assert_eq!(r.read_tv().unwrap(), "hi");
        assert_eq!(r.read_tu().unwrap(), "ok");
        assert_eq!(r.read_rs_be().unwrap(), 0x1234);
        assert_eq!(r.read_t().unwrap(), "tval");
        assert_eq!(r.read_b(), Err(BitError::Eof));
    }

    #[test]
    fn resolves_relative_handles_and_rejects_bad_codes() {
        assert_eq!(
            RawHandle {
                code: 0x6,
                size: 0,
                value: 0
            }
            .resolve(10),
            11
        );
        assert_eq!(
            RawHandle {
                code: 0x8,
                size: 0,
                value: 0
            }
            .resolve(10),
            9
        );
        assert_eq!(
            RawHandle {
                code: 0xA,
                size: 1,
                value: 4
            }
            .resolve(10),
            14
        );
        assert_eq!(
            RawHandle {
                code: 0xC,
                size: 1,
                value: 3
            }
            .resolve(10),
            7
        );
        assert_eq!(
            RawHandle {
                code: 0x5,
                size: 1,
                value: 99
            }
            .resolve(10),
            99
        );

        let mut bad_bd = BitWriter::new(DwgVersion::Ac1015);
        bad_bd.write_bb(3);
        let bytes = bad_bd.finish();
        assert_eq!(
            BitReader::new(&bytes, DwgVersion::Ac1015, 30)
                .unwrap()
                .read_bd(),
            Err(BitError::InvalidCode)
        );
    }

    #[test]
    fn reads_dd_with_default_bytes() {
        let default = 12.345_f64;
        let mut w = BitWriter::new(DwgVersion::Ac1018);
        w.write_bb(0);
        let b = default.to_le_bytes();
        w.write_bb(1);
        w.write_bytes(&[0x11, 0x22, 0x33, 0x44]);
        let bytes = w.finish();
        let mut r = BitReader::new(&bytes, DwgVersion::Ac1018, 30).unwrap();
        assert_eq!(r.read_dd(default).unwrap(), default);
        let mut expected = b;
        expected[..4].copy_from_slice(&[0x11, 0x22, 0x33, 0x44]);
        assert_eq!(r.read_dd(default).unwrap(), f64::from_le_bytes(expected));
    }

    #[test]
    fn reads_extended_primitives_and_alignment() {
        let mut w = BitWriter::new(DwgVersion::Ac1024);
        w.write_b(false); // 3B = 0
        w.write_bits(0b1010, 4); // 4BITS
        w.write_align_byte();
        w.write_bytes(&0x0102_0304_0506_0708_u64.to_le_bytes()); // RLL
        w.write_bs(u16::from_ne_bytes((-5_i16).to_ne_bytes())); // BSd
        w.write_bl(u32::from_ne_bytes((-9_i32).to_ne_bytes())); // BLd
        w.write_b(true);
        w.write_b(false); // 3B = 2
        w.write_bytes(&[0x34, 0x12]); // 3BLL = 0x1234
        w.write_b(true); // BT = 0
        w.write_b(true); // BE = [0, 0, 1]
        w.write_bd(2.0);
        w.write_bd(3.0); // 2BD
        w.write_rd(1.0);
        w.write_rd(2.0);
        w.write_rd(3.0); // 3RD
        let bytes = w.finish();

        let mut r = BitReader::new(&bytes, DwgVersion::Ac1024, 30).unwrap();
        let _ = r.read_b().unwrap();
        assert_eq!(r.read_4bits().unwrap(), 0b1010);
        r.align_byte().unwrap();
        assert_eq!(r.read_rll().unwrap(), 0x0102_0304_0506_0708);
        assert_eq!(r.read_bs_signed().unwrap(), -5);
        assert_eq!(r.read_bl_signed().unwrap(), -9);
        assert!(r.read_b().unwrap());
        assert!(!r.read_b().unwrap());
        assert_eq!(r.read_rc().unwrap(), 0x34);
        assert_eq!(r.read_rc().unwrap(), 0x12);
        assert_eq!(r.read_bt().unwrap(), 0.0);
        assert_eq!(r.read_be().unwrap(), [0.0, 0.0, 1.0]);
        assert_eq!(r.read_2bd().unwrap(), [2.0, 3.0]);
        assert_eq!(r.read_3rd().unwrap(), [1.0, 2.0, 3.0]);
    }

    #[test]
    fn read_cmc_without_string_stream_ignores_r2007_names() {
        let mut w = BitWriter::new(DwgVersion::Ac1021);
        w.write_bs(5); // ACI
        w.write_bl(0xC300_0005); // rgb
        w.write_rc(0x03); // name + book flags set
        w.write_rc(0xAB); // sentinel byte in data stream immediately after CMC
        let bytes = w.finish();
        let mut r = BitReader::new(&bytes, DwgVersion::Ac1021, 30).unwrap();
        let c = r.read_cmc(None).unwrap();
        assert_eq!(c.index, 5);
        assert!(c.name.is_none());
        assert!(c.book_name.is_none());
        assert_eq!(r.read_rc().unwrap(), 0xAB);
    }

    #[test]
    fn checked_bit_len_rejects_overflow() {
        let max_bytes = usize::MAX / 8;
        assert_eq!(checked_bit_len(max_bytes), Ok(max_bytes * 8));
        assert_eq!(
            checked_bit_len(max_bytes + 1),
            Err(BitError::LengthOverflow)
        );
        assert_eq!(checked_bit_len(usize::MAX), Err(BitError::LengthOverflow));
    }

    #[test]
    fn a_string_with_an_unpaired_surrogate_is_recorded_as_replaced() {
        // A bit short of one unit, then the lone high surrogate D800.
        let bytes = [0x40, 0x40, 0x36, 0x00];
        let mut reader = BitReader::new(&bytes, DwgVersion::Ac1032, 30).unwrap();
        assert!(!reader.replaced_text());
        assert_eq!(reader.read_tu().unwrap(), "\u{fffd}");
        assert!(reader.replaced_text());
    }
}
