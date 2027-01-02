// SPDX-License-Identifier: Apache-2.0
//! ISO 32000-1 §7.4.4.2 `LZWDecode` filter with configurable `EarlyChange`.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::{DecodeContext, ExpandSpec, View};
use cadmpeg_core::CodecError;

const CLEAR_CODE: u16 = 256;
const EOD_CODE: u16 = 257;
const FIRST_DICT_CODE: usize = 258;
// resource-cap: MAX_DICT_SIZE = 2
const MAX_DICT_SIZE: usize = 4_096;

/// Decodes an LZW-compressed PDF stream under `ctx` expansion limits.
pub(crate) fn decode_lzw<'a>(
    ctx: &DecodeContext<'a>,
    input: &[u8],
    early_change: bool,
) -> Result<View<'a>, CodecError> {
    let mut writer = ctx.begin_expand(ExpandSpec::Unknown)?;
    let mut bits = MsbBitReader::new(input);
    let mut table: Vec<Vec<u8>> = Vec::new();
    table
        .try_reserve_exact(MAX_DICT_SIZE)
        .map_err(|_| CodecError::Malformed("LZW dictionary allocation failed".into()))?;
    reset_table(&mut table);

    let mut code_size: u8 = 9;
    let mut prev: Option<Vec<u8>> = None;
    let mut out_chunk = Vec::new();
    out_chunk
        .try_reserve_exact(8_192)
        .map_err(|_| CodecError::Malformed("LZW output chunk allocation failed".into()))?;

    while let Some(code) = bits.read_bits(code_size) {
        if code == EOD_CODE {
            break;
        }
        if code == CLEAR_CODE {
            reset_table(&mut table);
            code_size = 9;
            prev = None;
            continue;
        }
        let code_idx = usize::from(code);
        let entry = if let Some(existing) = table.get(code_idx) {
            existing.clone()
        } else if code_idx == table.len() {
            let Some(ref p) = prev else {
                return Err(CodecError::Malformed(
                    "LZW stream references dictionary entry before initialization".into(),
                ));
            };
            let first = *p
                .first()
                .ok_or_else(|| CodecError::Malformed("empty LZW previous entry".into()))?;
            let mut next = p.clone();
            next.push(first);
            next
        } else {
            return Err(CodecError::malformed(format_args!(
                "LZW code {code_idx} exceeds dictionary length {}",
                table.len()
            )));
        };

        if let Some(ref p) = prev {
            if table.len() < MAX_DICT_SIZE {
                let first = *entry
                    .first()
                    .ok_or_else(|| CodecError::Malformed("empty LZW decoded entry".into()))?;
                let mut combined = p.clone();
                combined.push(first);
                table.push(combined);
                if let Some(threshold) = table.len().checked_add(usize::from(early_change)) {
                    if threshold == 512 && code_size < 10 {
                        code_size = 10;
                    } else if threshold == 1_024 && code_size < 11 {
                        code_size = 11;
                    } else if threshold == 2_048 && code_size < 12 {
                        code_size = 12;
                    }
                }
            }
        }

        out_chunk.extend_from_slice(&entry);
        if out_chunk.len() >= 8_192 {
            writer.write(&out_chunk)?;
            out_chunk.clear();
        }
        prev = Some(entry);
    }

    if !out_chunk.is_empty() {
        writer.write(&out_chunk)?;
    }
    writer.finalize()
}

fn reset_table(table: &mut Vec<Vec<u8>>) {
    table.clear();
    for byte in 0_u8..=u8::MAX {
        table.push(vec![byte]);
    }
    // Reserve slots 256 (CLEAR) and 257 (EOD).
    table.push(Vec::new());
    table.push(Vec::new());
    debug_assert_eq!(table.len(), FIRST_DICT_CODE);
}

struct MsbBitReader<'a> {
    data: &'a [u8],
    pos: usize,
    acc: u32,
    bits_in_acc: u8,
}

impl<'a> MsbBitReader<'a> {
    const fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            acc: 0,
            bits_in_acc: 0,
        }
    }

    fn read_bits(&mut self, count: u8) -> Option<u16> {
        while self.bits_in_acc < count {
            let byte = *self.data.get(self.pos)?;
            self.pos = self.pos.checked_add(1)?;
            self.acc = (self.acc << 8) | u32::from(byte);
            self.bits_in_acc = self.bits_in_acc.checked_add(8)?;
        }
        let shift = self.bits_in_acc.checked_sub(count)?;
        let mask = 1_u32.checked_shl(u32::from(count))?.checked_sub(1)?;
        let value = (self.acc >> shift) & mask;
        self.bits_in_acc = shift;
        if shift == 0 {
            self.acc = 0;
        } else {
            let rem_mask = 1_u32.checked_shl(u32::from(shift))?.checked_sub(1)?;
            self.acc &= rem_mask;
        }
        u16::try_from(value).ok()
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    use super::decode_lzw;

    #[test]
    fn decodes_iso_32000_lzw_sequence_with_clear_and_eod() {
        // Encode: CLEAR(256), 45, 45, 45, 45, 45, 65, 45, 45, 45, 66, EOD(257)
        // Expected: [45, 45, 45, 45, 45, 65, 45, 45, 45, 66] (from ISO 32000-1 §7.4.4.2 example).
        // Codes (9-bit MSB-first): 256, 45, 258, 258, 65, 259, 66, 257.
        let codes = [256_u16, 45, 258, 258, 65, 259, 66, 257];
        let mut buf = Vec::new();
        let mut acc = 0_u32;
        let mut bits = 0_u8;
        for code in codes {
            acc = (acc << 9) | u32::from(code);
            bits += 9;
            while bits >= 8 {
                bits -= 8;
                buf.push(u8::try_from((acc >> bits) & 0xff).unwrap());
            }
        }
        if bits > 0 {
            buf.push(u8::try_from((acc << (8 - bits)) & 0xff).unwrap());
        }
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&buf, &arena, &DecodePolicy::default()).unwrap();
        let decoded = decode_lzw(&ctx, &buf, true).unwrap();
        assert_eq!(
            decoded.window(),
            vec![45, 45, 45, 45, 45, 65, 45, 45, 45, 66]
        );
        ctx.finish_session().unwrap();
    }
}
