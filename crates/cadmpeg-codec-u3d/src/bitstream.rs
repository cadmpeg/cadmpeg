// SPDX-License-Identifier: Apache-2.0
//! Clean-room ECMA-363 §9.10 adaptive arithmetic bitstream reader.
//!
//! Reads bit-reversed 32-bit little-endian words using 16-bit `high`, `low`,
//! and `code` registers with E1/E2/E3 (underflow) renormalization. Supports
//! static fixed-width contexts (`STATIC_FULL + N`) and adaptive dynamic
//! histogram contexts with escape symbol `0` and frequency halving at
//! `FREQ_HALVING_THRESHOLD` (`0x1FFF`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{View, WorkBudget};

/// Half of the 16-bit arithmetic coding interval (`0x8000`).
pub(crate) const HALF: u32 = 0x0000_8000;
/// Quarter of the 16-bit arithmetic coding interval (`0x4000`).
pub(crate) const QUARTER: u32 = 0x0000_4000;
/// Mask for the lower 14 bits (`0x3FFF`), used in E3 underflow scaling.
pub(crate) const NOT_THREE_QUARTER: u32 = 0x0000_3FFF;
/// Mask for the 16-bit interval registers (`0xFFFF`).
pub(crate) const INTERVAL_MASK: u32 = 0x0000_FFFF;
/// Boundary separating dynamic contexts (`< STATIC_FULL`) from static
/// fixed-width contexts (`STATIC_FULL + N`).
pub(crate) const STATIC_FULL: u32 = 0x0000_0400;
/// Cumulative frequency threshold before halving counts in a dynamic context
/// (ECMA-363 §9.10).
pub(crate) const FREQ_HALVING_THRESHOLD: u32 = 0x0000_1FFF;

/// Maximum distinct dynamic arithmetic contexts admitted per bitstream.
// resource-cap: MAX_AC_CONTEXTS = 2
const MAX_AC_CONTEXTS: usize = 4_096;
/// Maximum distinct symbols tracked inside one dynamic context histogram.
// resource-cap: MAX_AC_SYMBOLS_PER_CONTEXT = 2
const MAX_AC_SYMBOLS_PER_CONTEXT: usize = 65_536;
/// Maximum zero-padded virtual bits readable past the end of the payload
/// while flushing the final arithmetic symbol.
// resource-cap: MAX_AC_EOF_FLUSH_BITS = 2
const MAX_AC_EOF_FLUSH_BITS: usize = 64;
/// Maximum arithmetic renormalization/symbol work steps per bitstream.
// resource-cap: MAX_AC_WORK = 4
pub(crate) const MAX_AC_WORK: usize = 1 << 22;

/// Error returned when an arithmetic bitstream is truncated, malformed, or
/// exceeds safety bounds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BitStreamError(pub(crate) String);

impl std::fmt::Display for BitStreamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Adaptive frequency histogram for one ECMA-363 §9.10 dynamic context.
///
/// Entry `0` is always the escape symbol (`ESCAPE_SYMBOL`) with frequency at
/// least `1`. Real values `v` are stored as symbol `v + 1` (represented here as
/// keyed entries `(value, count)` starting at index `1`).
#[derive(Debug, Clone)]
pub(crate) struct DynamicContext {
    escape_count: u32,
    entries: Vec<(u32, u32)>,
    total: u32,
}

impl Default for DynamicContext {
    fn default() -> Self {
        Self::new()
    }
}

impl DynamicContext {
    /// Creates a new dynamic context containing only the escape symbol.
    pub(crate) const fn new() -> Self {
        Self {
            escape_count: 1,
            entries: Vec::new(),
            total: 1,
        }
    }

    /// Total cumulative frequency across escape and all seen symbols.
    pub(crate) const fn total(&self) -> u32 {
        self.total
    }

    /// Looks up the symbol whose cumulative interval contains `freq`.
    ///
    /// Returns `(None, 0, escape_count)` for the escape symbol, or
    /// `(Some(value), cum_low, count)` for a previously seen value.
    pub(crate) fn lookup_by_freq(
        &self,
        freq: u32,
    ) -> Result<(Option<u32>, u32, u32), BitStreamError> {
        if freq < self.escape_count {
            return Ok((None, 0, self.escape_count));
        }
        let mut cum = self.escape_count;
        for &(value, count) in &self.entries {
            let next_cum = cum
                .checked_add(count)
                .ok_or_else(|| BitStreamError("arithmetic cumulative frequency overflow".into()))?;
            if freq < next_cum {
                return Ok((Some(value), cum, count));
            }
            cum = next_cum;
        }
        Err(BitStreamError(format!(
            "arithmetic frequency {freq} outside context total {}",
            self.total
        )))
    }

    /// Records an occurrence of `value`, inserting it if unseen and halving
    /// counts when `total` would exceed [`FREQ_HALVING_THRESHOLD`].
    pub(crate) fn add_symbol(&mut self, value: u32) -> Result<(), BitStreamError> {
        if self.total >= FREQ_HALVING_THRESHOLD {
            self.halve_counts()?;
        }
        if let Some((_, count)) = self.entries.iter_mut().find(|(v, _)| *v == value) {
            *count = count
                .checked_add(1)
                .ok_or_else(|| BitStreamError("arithmetic symbol count overflow".into()))?;
        } else {
            if self.entries.len() >= MAX_AC_SYMBOLS_PER_CONTEXT {
                return Err(BitStreamError(format!(
                    "arithmetic context exceeded {MAX_AC_SYMBOLS_PER_CONTEXT} symbols"
                )));
            }
            self.entries.push((value, 1));
        }
        self.total = self
            .total
            .checked_add(1)
            .ok_or_else(|| BitStreamError("arithmetic total frequency overflow".into()))?;
        Ok(())
    }

    /// Halves every frequency count while preserving a minimum count of `1`
    /// for the escape symbol and all seen symbols.
    fn halve_counts(&mut self) -> Result<(), BitStreamError> {
        self.escape_count = (self.escape_count >> 1).max(1);
        let mut new_total = self.escape_count;
        for (_, count) in &mut self.entries {
            *count = (*count >> 1).max(1);
            new_total = new_total
                .checked_add(*count)
                .ok_or_else(|| BitStreamError("arithmetic halved total overflow".into()))?;
        }
        self.total = new_total;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn lookup_symbol(&self, target: Option<u32>) -> (u32, u32) {
        let Some(value) = target else {
            return (0, self.escape_count);
        };
        let mut cum = self.escape_count;
        for &(v, count) in &self.entries {
            if v == value {
                return (cum, count);
            }
            cum = cum.checked_add(count).expect("test total bounded");
        }
        (0, self.escape_count)
    }

    #[cfg(test)]
    pub(crate) fn contains(&self, value: u32) -> bool {
        self.entries.iter().any(|(v, _)| *v == value)
    }
}

/// Bounded ECMA-363 §9.10 adaptive arithmetic bitstream reader.
pub(crate) struct BitStreamReader<'a> {
    data: &'a [u8],
    byte_pos: usize,
    bit_buf: u32,
    bits_left: u8,
    eof_zero_bits: usize,
    compressed: bool,
    initialized: bool,
    high: u32,
    low: u32,
    code: u32,
    contexts: BTreeMap<u32, DynamicContext>,
    budget: &'a WorkBudget,
}

impl<'a> BitStreamReader<'a> {
    /// Creates a reader over `data`. When `compressed` is `true`, dynamic
    /// and uniform symbol reads use the 16-bit arithmetic coder.
    pub(crate) const fn new(data: &'a [u8], compressed: bool, budget: &'a WorkBudget) -> Self {
        Self {
            data,
            byte_pos: 0,
            bit_buf: 0,
            bits_left: 0,
            eof_zero_bits: 0,
            compressed,
            initialized: false,
            high: INTERVAL_MASK,
            low: 0,
            code: 0,
            contexts: BTreeMap::new(),
            budget,
        }
    }

    fn charge(&self) -> Result<(), BitStreamError> {
        if self.budget.charge() {
            Ok(())
        } else {
            Err(BitStreamError(
                "arithmetic bitstream work budget exceeded".into(),
            ))
        }
    }

    /// Reads the next bit from bit-reversed 32-bit little-endian words.
    fn next_bit(&mut self) -> Result<u32, BitStreamError> {
        if self.bits_left == 0 {
            if self.byte_pos >= self.data.len() {
                let next_eof = self
                    .eof_zero_bits
                    .checked_add(1)
                    .ok_or_else(|| BitStreamError("arithmetic EOF flush overflow".into()))?;
                if next_eof > MAX_AC_EOF_FLUSH_BITS {
                    return Err(BitStreamError(
                        "unexpected end of arithmetic bitstream".into(),
                    ));
                }
                self.eof_zero_bits = next_eof;
                return Ok(0);
            }
            let mut word_bytes = [0_u8; 4];
            let remaining = self
                .data
                .len()
                .checked_sub(self.byte_pos)
                .ok_or_else(|| BitStreamError("arithmetic byte cursor overflow".into()))?;
            let copy_len = remaining.min(4);
            let end = self
                .byte_pos
                .checked_add(copy_len)
                .ok_or_else(|| BitStreamError("arithmetic byte end overflow".into()))?;
            let slice = self
                .data
                .get(self.byte_pos..end)
                .ok_or_else(|| BitStreamError("arithmetic input slice out of bounds".into()))?;
            if let Some(dst) = word_bytes.get_mut(..copy_len) {
                dst.copy_from_slice(slice);
            }
            self.byte_pos = end;
            // ECMA-363 §9.10: reverse bits of each 32-bit little-endian word
            // so bit 0 of the word shifts out first from the MSB position.
            let word = View::u32_le_at(&word_bytes, 0).ok_or_else(|| {
                BitStreamError("failed to decode 32-bit little-endian bitstream word".into())
            })?;
            self.bit_buf = word.reverse_bits();
            self.bits_left = 32;
        }
        let bit = (self.bit_buf >> 31) & 1;
        self.bit_buf <<= 1;
        self.bits_left = self
            .bits_left
            .checked_sub(1)
            .ok_or_else(|| BitStreamError("arithmetic bit buffer underflow".into()))?;
        Ok(bit)
    }

    fn ensure_initialized(&mut self) -> Result<(), BitStreamError> {
        if self.compressed && !self.initialized {
            let mut code = 0_u32;
            for _ in 0..16 {
                let bit = self.next_bit()?;
                code = (code << 1) | bit;
            }
            self.code = code;
            self.high = INTERVAL_MASK;
            self.low = 0;
            self.initialized = true;
        }
        Ok(())
    }

    /// Reads an unsigned `bit_count`-bit integer (`0..=32`) directly from the
    /// raw bit-reversed stream without touching arithmetic interval registers.
    pub(crate) fn read_raw_bits(&mut self, bit_count: u8) -> Result<u32, BitStreamError> {
        if bit_count > 32 {
            return Err(BitStreamError(format!(
                "raw bit read width {bit_count} exceeds 32"
            )));
        }
        let mut value = 0_u32;
        for _ in 0..bit_count {
            self.charge()?;
            let bit = self.next_bit()?;
            value = (value << 1) | bit;
        }
        Ok(value)
    }

    /// Reads a raw 32-bit unsigned integer (in compressed mode, decoded via
    /// four uniform 8-bit arithmetic symbols so the lookahead registers stay
    /// synchronized).
    pub(crate) fn read_u32(&mut self) -> Result<u32, BitStreamError> {
        if !self.compressed {
            return self.read_raw_bits(32);
        }
        let mut value = 0_u32;
        for shift in [0_u32, 8, 16, 24] {
            let byte = self.decode_uniform_symbol(256)?;
            value |= byte << shift;
        }
        Ok(value)
    }

    /// Reads an unsigned integer using an ECMA-363 context identifier.
    ///
    /// - `context >= STATIC_FULL`: static fixed-width context `STATIC_FULL + N`
    ///   (`1 <= N <= 32`) reading a raw `N`-bit unsigned integer.
    /// - `context < STATIC_FULL`: dynamic adaptive histogram context with
    ///   escape symbol `0`.
    pub(crate) fn read_compressed_u32(&mut self, context: u32) -> Result<u32, BitStreamError> {
        if context >= STATIC_FULL {
            let bits = context
                .checked_sub(STATIC_FULL)
                .ok_or_else(|| BitStreamError("static context underflow".into()))?;
            let bit_count = u8::try_from(bits)
                .map_err(|_| BitStreamError(format!("static context width {bits} exceeds 32")))?;
            if bit_count == 0 || bit_count > 32 {
                return Err(BitStreamError(format!(
                    "static context width {bit_count} outside 1..=32"
                )));
            }
            return self.read_raw_bits(bit_count);
        }

        if !self.compressed {
            return self.read_raw_bits(32);
        }

        self.ensure_initialized()?;
        self.charge()?;

        if !self.contexts.contains_key(&context) {
            if self.contexts.len() >= MAX_AC_CONTEXTS {
                return Err(BitStreamError(format!(
                    "arithmetic context count exceeded {MAX_AC_CONTEXTS}"
                )));
            }
            self.contexts.insert(context, DynamicContext::new());
        }

        let (total, decoded, cum_low, sym_freq) = {
            let ctx = self
                .contexts
                .get(&context)
                .ok_or_else(|| BitStreamError("missing arithmetic context".into()))?;
            let total = ctx.total();
            let freq = self.current_code_freq(total)?;
            let (decoded, cum_low, sym_freq) = ctx.lookup_by_freq(freq)?;
            (total, decoded, cum_low, sym_freq)
        };

        self.update_interval(cum_low, sym_freq, total)?;

        let value = match decoded {
            Some(existing) => existing,
            None => self.read_u32()?,
        };

        if let Some(ctx) = self.contexts.get_mut(&context) {
            ctx.add_symbol(value)?;
        }
        Ok(value)
    }

    /// Reads a signed 32-bit integer encoded as a sign bit (using `sign_ctx`)
    /// followed by a magnitude (using `mag_ctx`).
    pub(crate) fn read_compressed_i32(
        &mut self,
        sign_ctx: u32,
        mag_ctx: u32,
    ) -> Result<i32, BitStreamError> {
        let sign = if self.compressed {
            self.read_compressed_u32(sign_ctx)?
        } else {
            self.read_raw_bits(1)?
        };
        let mag = self.read_compressed_u32(mag_ctx)?;
        if sign == 0 {
            i32::try_from(mag)
                .map_err(|_| BitStreamError(format!("signed magnitude {mag} overflows i32")))
        } else {
            let mag_i64 = i64::from(mag);
            let neg = mag_i64
                .checked_neg()
                .ok_or_else(|| BitStreamError("signed magnitude negation overflow".into()))?;
            i32::try_from(neg)
                .map_err(|_| BitStreamError(format!("negative value {neg} overflows i32")))
        }
    }

    fn decode_uniform_symbol(&mut self, range: u32) -> Result<u32, BitStreamError> {
        if range == 0 || range > u32::from(u16::MAX) {
            return Err(BitStreamError(format!(
                "uniform arithmetic range {range} outside 1..=65535"
            )));
        }
        self.ensure_initialized()?;
        self.charge()?;
        let freq = self.current_code_freq(range)?;
        if freq >= range {
            return Err(BitStreamError(format!(
                "uniform arithmetic frequency {freq} outside 0..{range}"
            )));
        }
        self.update_interval(freq, 1, range)?;
        Ok(freq)
    }

    fn current_code_freq(&self, total: u32) -> Result<u32, BitStreamError> {
        if self.code < self.low || self.code > self.high {
            return Err(BitStreamError(format!(
                "arithmetic code 0x{:04x} outside [0x{:04x}, 0x{:04x}]",
                self.code, self.low, self.high
            )));
        }
        if total == 0 {
            return Err(BitStreamError("arithmetic context total is zero".into()));
        }
        let range = u64::from(self.high)
            .checked_sub(u64::from(self.low))
            .and_then(|d| d.checked_add(1))
            .ok_or_else(|| BitStreamError("arithmetic interval range overflow".into()))?;
        let num = u64::from(self.code)
            .checked_sub(u64::from(self.low))
            .and_then(|d| d.checked_add(1))
            .and_then(|d| d.checked_mul(u64::from(total)))
            .and_then(|d| d.checked_sub(1))
            .ok_or_else(|| BitStreamError("arithmetic frequency numerator overflow".into()))?;
        let freq_u64 = num
            .checked_div(range)
            .ok_or_else(|| BitStreamError("arithmetic zero range division".into()))?;
        u32::try_from(freq_u64)
            .map_err(|_| BitStreamError("arithmetic decoded frequency exceeds u32".into()))
    }

    fn update_interval(
        &mut self,
        cum_low: u32,
        sym_freq: u32,
        total: u32,
    ) -> Result<(), BitStreamError> {
        let range = u64::from(self.high)
            .checked_sub(u64::from(self.low))
            .and_then(|d| d.checked_add(1))
            .ok_or_else(|| BitStreamError("arithmetic interval range overflow".into()))?;
        let cum_high = u64::from(cum_low)
            .checked_add(u64::from(sym_freq))
            .ok_or_else(|| BitStreamError("arithmetic cumulative high overflow".into()))?;
        let total_u64 = u64::from(total);
        let high_off = range
            .checked_mul(cum_high)
            .and_then(|n| n.checked_div(total_u64))
            .and_then(|n| n.checked_sub(1))
            .ok_or_else(|| BitStreamError("arithmetic high update overflow".into()))?;
        let low_off = range
            .checked_mul(u64::from(cum_low))
            .and_then(|n| n.checked_div(total_u64))
            .ok_or_else(|| BitStreamError("arithmetic low update overflow".into()))?;

        let new_high = u64::from(self.low)
            .checked_add(high_off)
            .ok_or_else(|| BitStreamError("arithmetic high register overflow".into()))?;
        let new_low = u64::from(self.low)
            .checked_add(low_off)
            .ok_or_else(|| BitStreamError("arithmetic low register overflow".into()))?;
        if new_high > u64::from(INTERVAL_MASK) || new_low > new_high {
            return Err(BitStreamError(format!(
                "invalid arithmetic interval [0x{new_low:x}, 0x{new_high:x}]"
            )));
        }
        self.high = u32::try_from(new_high)
            .map_err(|_| BitStreamError("arithmetic high exceeds u32".into()))?;
        self.low = u32::try_from(new_low)
            .map_err(|_| BitStreamError("arithmetic low exceeds u32".into()))?;

        loop {
            self.charge()?;
            if (self.high & HALF) == (self.low & HALF) {
                // E1 / E2 renormalization: matching MSB shifts out of both bounds.
                self.high = ((self.high << 1) | 1) & INTERVAL_MASK;
                self.low = (self.low << 1) & INTERVAL_MASK;
                let bit = self.next_bit()?;
                self.code = ((self.code << 1) | bit) & INTERVAL_MASK;
            } else if (self.low & QUARTER) != 0 && (self.high & QUARTER) == 0 {
                // E3 underflow renormalization: interval straddles 0x8000 inside
                // [0x4000, 0xBFFF]. Subtract QUARTER before doubling.
                self.low = (self.low & NOT_THREE_QUARTER) << 1;
                self.high = (((self.high & NOT_THREE_QUARTER) << 1) | HALF | 1) & INTERVAL_MASK;
                let shifted = self
                    .code
                    .checked_sub(QUARTER)
                    .ok_or_else(|| BitStreamError("arithmetic E3 code underflow".into()))?;
                let bit = self.next_bit()?;
                self.code = ((shifted << 1) | bit) & INTERVAL_MASK;
            } else {
                break;
            }
        }
        Ok(())
    }

    /// Number of bytes already consumed from the input buffer (excluding EOF
    /// flush bits).
    #[cfg(test)]
    pub(crate) const fn bytes_consumed(&self) -> usize {
        self.byte_pos
    }
}
