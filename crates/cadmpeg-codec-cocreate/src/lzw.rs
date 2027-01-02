// SPDX-License-Identifier: Apache-2.0
//! Bounded pure-Rust Unix `compress` (`.Z`, `1F 9D`) LZW decompressor used for
//! legacy compressed `CoCreate` / `SolidDesigner` packages and bundles.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::{DecodeContext, ExpandSpec, View, WorkBudget};
use cadmpeg_core::CodecError;

const LZW_MAGIC: [u8; 2] = [0x1f, 0x9d];
const LZW_BLOCK_MODE_MASK: u8 = 0x80;
const LZW_RESERVED_MASK: u8 = 0x60;
const LZW_BITS_MASK: u8 = 0x1f;
const LZW_MIN_BITS: u8 = 9;
const LZW_MAX_BITS: u8 = 16;
const LZW_CLEAR_CODE: u16 = 256;
const LZW_FIRST_LITERAL_END: u16 = 256;
const LZW_FLUSH_CHUNK: usize = 4096;

// resource-cap: MAX_LZW_PROBE_STEPS = 4
const MAX_LZW_PROBE_STEPS: usize = 32_768;

// resource-cap: MAX_LZW_WORK_STEPS = 4
const MAX_LZW_WORK_STEPS: usize = 4_000_000;

/// Returns whether `source` opens with a valid POSIX `compress` (`1F 9D`) header.
pub(crate) fn is_compress_lzw(source: &[u8]) -> bool {
    parse_header(source).is_some()
}

#[derive(Debug, Clone, Copy)]
struct LzwHeader {
    max_bits: u8,
    block_mode: bool,
}

fn parse_header(source: &[u8]) -> Option<LzwHeader> {
    if source.get(0..2) != Some(LZW_MAGIC.as_slice()) {
        return None;
    }
    let flags = *source.get(2)?;
    if (flags & LZW_RESERVED_MASK) != 0 {
        return None;
    }
    let max_bits = flags & LZW_BITS_MASK;
    if !(LZW_MIN_BITS..=LZW_MAX_BITS).contains(&max_bits) {
        return None;
    }
    Some(LzwHeader {
        max_bits,
        block_mode: (flags & LZW_BLOCK_MODE_MASK) != 0,
    })
}

/// Expands up to `max_out` leading bytes of a Unix `compress` LZW stream for
/// format detection. Malformed or non-LZW inputs return `None`.
pub(crate) fn lzw_probe(source: &[u8], max_out: usize) -> Option<Vec<u8>> {
    let header = parse_header(source)?;
    if max_out == 0 {
        return Some(Vec::new());
    }
    let work = WorkBudget::new(MAX_LZW_PROBE_STEPS);
    let mut out = Vec::new();
    let payload = source.get(3..)?;
    let result = decode_lzw_into(payload, header, &work, |chunk| {
        let Some(remaining) = max_out.checked_sub(out.len()) else {
            return Ok(false);
        };
        let take = chunk.len().min(remaining);
        if let Some(prefix) = chunk.get(..take) {
            out.extend_from_slice(prefix);
        }
        Ok(out.len() < max_out)
    });
    match result {
        Ok(()) => Some(out),
        Err(_) if !out.is_empty() => Some(out),
        Err(_) => None,
    }
}

/// Expands a Unix `compress` (`1F 9D`) LZW stream under `DecodeContext`
/// expansion limits and `WorkBudget`.
pub(crate) fn inflate_lzw<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'_>,
) -> Result<View<'a>, CodecError> {
    let bytes = source.window();
    let header = parse_header(bytes)
        .ok_or_else(|| CodecError::Malformed("invalid Unix compress LZW header".into()))?;
    let payload = bytes
        .get(3..)
        .ok_or_else(|| CodecError::Malformed("truncated Unix compress LZW header".into()))?;
    let mut writer = ctx.begin_expand(ExpandSpec::Unknown)?;
    let work = WorkBudget::new(MAX_LZW_WORK_STEPS);
    decode_lzw_into(payload, header, &work, |chunk| {
        writer.write(chunk)?;
        Ok(true)
    })?;
    writer.finalize()
}

struct GroupBitReader<'a> {
    data: &'a [u8],
    group_start: usize,
    bit_offset: usize,
    codes_in_group: usize,
}

impl<'a> GroupBitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            group_start: 0,
            bit_offset: 0,
            codes_in_group: 0,
        }
    }

    fn discard_group(&mut self, code_bits: u8) {
        if self.codes_in_group > 0 {
            let group_bytes = usize::from(code_bits);
            self.group_start = self
                .group_start
                .checked_add(group_bytes)
                .unwrap_or(self.data.len());
            self.bit_offset = 0;
            self.codes_in_group = 0;
        }
    }

    fn read_code(&mut self, code_bits: u8) -> Option<u16> {
        let bits = usize::from(code_bits);
        let group_bytes = bits;
        let total_bit = self.bit_offset;
        let start_byte = self.group_start.checked_add(total_bit / 8)?;
        let needed_bits = (total_bit % 8).checked_add(bits)?;
        let needed_bytes = needed_bits.div_ceil(8);
        let end_byte = start_byte.checked_add(needed_bytes)?;
        if end_byte > self.data.len() {
            return None;
        }
        let mut acc: u32 = 0;
        for (idx, &byte) in self.data.get(start_byte..end_byte)?.iter().enumerate() {
            let shift = u32::try_from(idx.checked_mul(8)?).ok()?;
            acc |= u32::from(byte).checked_shl(shift)?;
        }
        let shift = u32::try_from(total_bit % 8).ok()?;
        let mask = 1_u32.checked_shl(u32::from(code_bits))?.checked_sub(1)?;
        let code = u16::try_from(acc.checked_shr(shift)? & mask).ok()?;

        self.bit_offset = total_bit.checked_add(bits)?;
        self.codes_in_group = self.codes_in_group.checked_add(1)?;
        if self.codes_in_group == 8 {
            self.group_start = self
                .group_start
                .checked_add(group_bytes)
                .unwrap_or(self.data.len());
            self.bit_offset = 0;
            self.codes_in_group = 0;
        }
        Some(code)
    }
}

fn code_max_value(code_bits: u8) -> Result<usize, CodecError> {
    1_usize
        .checked_shl(u32::from(code_bits))
        .and_then(|limit| limit.checked_sub(1))
        .ok_or_else(|| CodecError::Malformed("LZW bit width overflow".into()))
}

fn decode_lzw_into(
    payload: &[u8],
    header: LzwHeader,
    work: &WorkBudget,
    mut sink: impl FnMut(&[u8]) -> Result<bool, CodecError>,
) -> Result<(), CodecError> {
    let max_table_len = 1_usize
        .checked_shl(u32::from(header.max_bits))
        .ok_or_else(|| CodecError::Malformed("LZW max_bits shift overflow".into()))?;
    let mut reader = GroupBitReader::new(payload);
    let mut code_bits: u8 = LZW_MIN_BITS;
    let mut max_code: usize = code_max_value(code_bits)?;
    let initial_next: usize = if header.block_mode { 257 } else { 256 };

    let mut prefixes: Vec<u16> = Vec::new();
    let mut suffixes: Vec<u8> = Vec::new();
    let mut stack: Vec<u8> = Vec::new();
    let mut pending: Vec<u8> = Vec::new();

    let mut prev_code: Option<u16> = None;
    let mut prev_first: u8 = 0;

    loop {
        if !work.charge() {
            return Err(CodecError::Malformed(
                "Unix compress LZW stream exceeded decode work budget".into(),
            ));
        }

        let next_code = initial_next
            .checked_add(prefixes.len())
            .ok_or_else(|| CodecError::Malformed("LZW table size overflow".into()))?;
        if next_code > max_code && code_bits < header.max_bits {
            reader.discard_group(code_bits);
            code_bits = code_bits
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("LZW bit width overflow".into()))?;
            max_code = code_max_value(code_bits)?;
        }

        let Some(code) = reader.read_code(code_bits) else {
            break;
        };

        if header.block_mode && code == LZW_CLEAR_CODE {
            reader.discard_group(code_bits);
            prefixes.clear();
            suffixes.clear();
            code_bits = LZW_MIN_BITS;
            max_code = code_max_value(code_bits)?;
            prev_code = None;
            continue;
        }

        let code_usize = usize::from(code);
        let cur_next = initial_next
            .checked_add(prefixes.len())
            .ok_or_else(|| CodecError::Malformed("LZW table size overflow".into()))?;
        if code_usize > cur_next {
            return Err(CodecError::malformed(format_args!(
                "LZW code {code} exceeds current dictionary size {cur_next}"
            )));
        }

        stack.clear();
        let mut walk = code;
        if code_usize == cur_next {
            let Some(previous) = prev_code else {
                return Err(CodecError::Malformed(
                    "LZW stream opens with an undefined dictionary code".into(),
                ));
            };
            stack.push(prev_first);
            walk = previous;
        }

        let mut steps: usize = 0;
        while walk >= LZW_FIRST_LITERAL_END {
            if !work.charge() || steps >= max_table_len {
                return Err(CodecError::Malformed(
                    "LZW dictionary chain exceeded bounds".into(),
                ));
            }
            steps = steps
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("LZW chain counter overflow".into()))?;
            let Some(table_idx) = usize::from(walk).checked_sub(initial_next) else {
                return Err(CodecError::Malformed(
                    "LZW code references reserved clear entry".into(),
                ));
            };
            let Some(&suffix) = suffixes.get(table_idx) else {
                return Err(CodecError::Malformed(
                    "LZW suffix index out of range".into(),
                ));
            };
            let Some(&prefix) = prefixes.get(table_idx) else {
                return Err(CodecError::Malformed(
                    "LZW prefix index out of range".into(),
                ));
            };
            stack.push(suffix);
            walk = prefix;
        }

        let first_byte = u8::try_from(walk)
            .map_err(|_| CodecError::Malformed("LZW literal byte out of range".into()))?;
        stack.push(first_byte);

        for &byte in stack.iter().rev() {
            pending.push(byte);
            if pending.len() >= LZW_FLUSH_CHUNK {
                let keep_going = sink(&pending)?;
                pending.clear();
                if !keep_going {
                    return Ok(());
                }
            }
        }

        if let Some(previous) = prev_code {
            if cur_next < max_table_len {
                prefixes.push(previous);
                suffixes.push(first_byte);
            }
        }
        prev_code = Some(code);
        prev_first = first_byte;
    }

    if !pending.is_empty() && !sink(&pending)? {
        return Ok(());
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn encode_lzw_for_test(input: &[u8]) -> Vec<u8> {
    let mut out = vec![0x1f, 0x9d, 0x90]; // block mode, max 16 bits
    if input.is_empty() {
        return out;
    }
    let mut table: std::collections::HashMap<(u16, u8), u16> = std::collections::HashMap::new();
    let mut code_bits: u8 = 9;
    let mut max_code: u16 = (1_u16 << 9) - 1;
    let mut next_code: u16 = 257;

    let mut group_buf: Vec<u8> = Vec::new();
    let mut bit_pos: usize = 0;
    let mut codes_in_group: usize = 0;

    let flush_group = |out: &mut Vec<u8>,
                       group_buf: &mut Vec<u8>,
                       bit_pos: &mut usize,
                       codes_in_group: &mut usize,
                       bits: u8| {
        if *codes_in_group > 0 {
            let group_bytes = usize::from(bits);
            group_buf.resize(group_bytes, 0);
            out.extend_from_slice(group_buf);
            group_buf.clear();
            *bit_pos = 0;
            *codes_in_group = 0;
        }
    };

    let write_code = |code: u16,
                      bits: u8,
                      out: &mut Vec<u8>,
                      group_buf: &mut Vec<u8>,
                      bit_pos: &mut usize,
                      codes_in_group: &mut usize| {
        let bits_usize = usize::from(bits);
        let needed_bytes = (*bit_pos + bits_usize).div_ceil(8);
        if group_buf.len() < needed_bytes {
            group_buf.resize(needed_bytes, 0);
        }
        let byte_idx = *bit_pos / 8;
        let bit_rem = *bit_pos % 8;
        let shifted = u32::from(code) << bit_rem;
        for (i, byte) in shifted.to_le_bytes().into_iter().enumerate() {
            if byte_idx + i < group_buf.len() {
                group_buf[byte_idx + i] |= byte;
            }
        }
        *bit_pos += bits_usize;
        *codes_in_group += 1;
        if *codes_in_group == 8 {
            flush_group(out, group_buf, bit_pos, codes_in_group, bits);
        }
    };

    let mut prefix = u16::from(input[0]);
    for &byte in &input[1..] {
        if let Some(&existing) = table.get(&(prefix, byte)) {
            prefix = existing;
        } else {
            write_code(
                prefix,
                code_bits,
                &mut out,
                &mut group_buf,
                &mut bit_pos,
                &mut codes_in_group,
            );
            if next_code > max_code && code_bits < 16 {
                flush_group(
                    &mut out,
                    &mut group_buf,
                    &mut bit_pos,
                    &mut codes_in_group,
                    code_bits,
                );
                code_bits += 1;
                max_code = u16::try_from((1_u32 << code_bits) - 1).expect("max_code");
            }
            if next_code < u16::MAX {
                table.insert((prefix, byte), next_code);
                next_code += 1;
            }
            prefix = u16::from(byte);
        }
    }
    write_code(
        prefix,
        code_bits,
        &mut out,
        &mut group_buf,
        &mut bit_pos,
        &mut codes_in_group,
    );
    if codes_in_group > 0 {
        out.extend_from_slice(&group_buf);
    }
    out
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    use super::{encode_lzw_for_test, inflate_lzw, is_compress_lzw, lzw_probe};

    #[test]
    fn roundtrips_synthetic_lzw_stream() {
        let payload = b"SD-Package 3.0\nproduct: Creo Elements/Direct Modeling 20.5\n".repeat(40);
        let compressed = encode_lzw_for_test(&payload);
        assert!(is_compress_lzw(&compressed));
        assert!(compressed.len() < payload.len());

        let probed = lzw_probe(&compressed, 64).expect("probe");
        assert_eq!(probed, &payload[..64]);

        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&compressed, &arena, &DecodePolicy::default())
                .expect("root");
        let inflated = inflate_lzw(&ctx, root).expect("inflate");
        assert_eq!(inflated.window(), payload.as_slice());
        ctx.finish_session().expect("session");
    }

    #[test]
    fn rejects_invalid_lzw_headers() {
        assert!(!is_compress_lzw(b""));
        assert!(!is_compress_lzw(b"\x1f\x8b\x08"));
        assert!(!is_compress_lzw(b"\x1f\x9d\x08")); // bits < 9
        assert!(!is_compress_lzw(b"\x1f\x9d\x11")); // bits > 16
        assert!(!is_compress_lzw(b"\x1f\x9d\x2c")); // reserved bit set
    }

    #[test]
    fn rejects_oversized_lzw_bit_widths_without_shift_panic() {
        use super::{code_max_value, decode_lzw_into, GroupBitReader, LzwHeader};
        use cadmpeg_core::decode::WorkBudget;

        let mut reader = GroupBitReader::new(&[0xff; 8]);
        assert_eq!(reader.read_code(32), None);
        assert!(code_max_value(64).is_err());

        let work = WorkBudget::new(16);
        let result = decode_lzw_into(
            &[],
            LzwHeader {
                max_bits: 64,
                block_mode: false,
            },
            &work,
            |_| Ok(true),
        );
        assert!(result.is_err());
    }
}
