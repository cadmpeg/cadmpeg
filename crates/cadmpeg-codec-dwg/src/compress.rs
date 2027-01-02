// SPDX-License-Identifier: Apache-2.0
//! Bounded pure-Rust decompression and Reed-Solomon deinterleaving for `AutoCAD`
//! `.dwg` system pages (R2004/R2010/R2013/R2018 and R2007).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::{
    index_from_u64, u64_from_index, DecodeContext, ExpandSpec, View, WorkBudget,
};
use cadmpeg_core::CodecError;

/// Maximum uncompressed size admitted for a single DWG system page (page map or
/// section map).
// resource-cap: MAX_SYSTEM_PAGE_UNCOMPRESSED_BYTES = 2
pub(crate) const MAX_SYSTEM_PAGE_UNCOMPRESSED_BYTES: u64 = 16 * 1024 * 1024;

/// Maximum run of zero-extension bytes in an R2004 LZ77 length field.
// resource-cap: MAX_LZ_EXTENSION_BYTES = 1
const MAX_LZ_EXTENSION_BYTES: usize = 65_536;

/// Reed-Solomon codeword length for R2007 pages.
pub(crate) const RS_CODEWORD_LEN: usize = 255;

/// Reed-Solomon data bytes per block for R2007 system pages (`RS(255, 239)`).
pub(crate) const RS_SYSTEM_DATA_LEN: usize = 239;

/// Reed-Solomon data bytes per block for R2007 data pages (`RS(255, 251)`).
pub(crate) const RS_DATA_LEN: usize = 251;

/// Outcome of bounded system-page decompression.
#[derive(Debug)]
pub(crate) enum ExpandOutcome<'a> {
    Expanded(View<'a>),
    Unreadable(String),
    WorkCapped,
}

/// Decompresses an R2004/R2010/R2013/R2018 LZ77 stream into a session arena
/// [`View`] bounded by `expected_len`, [`DecodeContext`] expansion limits, and
/// `work`.
pub(crate) fn decompress_r2004<'a>(
    ctx: &DecodeContext<'a>,
    src: View<'_>,
    expected_len: u64,
    work: &WorkBudget,
) -> Result<ExpandOutcome<'a>, CodecError> {
    if expected_len > MAX_SYSTEM_PAGE_UNCOMPRESSED_BYTES {
        return Ok(ExpandOutcome::Unreadable(format!(
            "R2004 system page decompressed size ({expected_len} bytes) exceeds limit ({MAX_SYSTEM_PAGE_UNCOMPRESSED_BYTES} bytes)"
        )));
    }
    let per_expand = ctx.per_expand_allowance();
    if expected_len > per_expand {
        return Ok(ExpandOutcome::Unreadable(format!(
            "R2004 system page decompressed size ({expected_len} bytes) exceeds per-expand allowance ({per_expand} bytes)"
        )));
    }
    let Some(expected_usize) = index_from_u64(expected_len) else {
        return Ok(ExpandOutcome::Unreadable(
            "R2004 system page decompressed size exceeds addressable memory".to_owned(),
        ));
    };

    let mut scratch = Vec::new();
    match decompress_r2004_into(src, expected_usize, &mut scratch, work) {
        DecompressStep::Ok => {}
        DecompressStep::Unreadable(reason) => return Ok(ExpandOutcome::Unreadable(reason)),
        DecompressStep::WorkCapped => return Ok(ExpandOutcome::WorkCapped),
    }

    let mut writer = ctx.begin_expand(ExpandSpec::Exact(u64_from_index(scratch.len())))?;
    writer.write(&scratch)?;
    let view = writer.finalize()?;
    Ok(ExpandOutcome::Expanded(view))
}

/// Decompresses an R2007 (`AC1021`) LZ77 stream into a session arena [`View`]
/// bounded by `expected_len`, [`DecodeContext`] expansion limits, and `work`.
pub(crate) fn decompress_r2007<'a>(
    ctx: &DecodeContext<'a>,
    src: View<'_>,
    expected_len: u64,
    work: &WorkBudget,
) -> Result<ExpandOutcome<'a>, CodecError> {
    if expected_len > MAX_SYSTEM_PAGE_UNCOMPRESSED_BYTES {
        return Ok(ExpandOutcome::Unreadable(format!(
            "R2007 system page decompressed size ({expected_len} bytes) exceeds limit ({MAX_SYSTEM_PAGE_UNCOMPRESSED_BYTES} bytes)"
        )));
    }
    let per_expand = ctx.per_expand_allowance();
    if expected_len > per_expand {
        return Ok(ExpandOutcome::Unreadable(format!(
            "R2007 system page decompressed size ({expected_len} bytes) exceeds per-expand allowance ({per_expand} bytes)"
        )));
    }
    let Some(expected_usize) = index_from_u64(expected_len) else {
        return Ok(ExpandOutcome::Unreadable(
            "R2007 system page decompressed size exceeds addressable memory".to_owned(),
        ));
    };

    let mut scratch = Vec::new();
    match decompress_r2007_into(src, expected_usize, &mut scratch, work) {
        DecompressStep::Ok => {}
        DecompressStep::Unreadable(reason) => return Ok(ExpandOutcome::Unreadable(reason)),
        DecompressStep::WorkCapped => return Ok(ExpandOutcome::WorkCapped),
    }

    let mut writer = ctx.begin_expand(ExpandSpec::Exact(u64_from_index(scratch.len())))?;
    writer.write(&scratch)?;
    let view = writer.finalize()?;
    Ok(ExpandOutcome::Expanded(view))
}

/// Decompresses the fixed 272-byte (`0x110`) R2007 file header directly into a
/// caller buffer for lightweight header detection and opening.
pub(crate) fn decompress_r2007_fixed(
    src: View<'_>,
    expected_len: usize,
    work: &WorkBudget,
) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    match decompress_r2007_into(src, expected_len, &mut out, work) {
        DecompressStep::Ok if out.len() == expected_len => Some(out),
        _ => None,
    }
}

/// Decompresses an R2004 data page payload into `out`, bounded by `max_len`.
pub(crate) fn decompress_r2004_page(
    src: &[u8],
    max_len: usize,
    out: &mut Vec<u8>,
    work: &WorkBudget,
) -> Result<(), String> {
    out.clear();
    match decompress_r2004_into(View::over_retained(src), max_len, out, work) {
        DecompressStep::Ok => Ok(()),
        DecompressStep::Unreadable(reason) => Err(reason),
        DecompressStep::WorkCapped => {
            Err("R2004 data page decompression reached work bound".to_owned())
        }
    }
}

/// Decompresses an R2007 data page payload into `out`, bounded by `max_len`.
pub(crate) fn decompress_r2007_page(
    src: &[u8],
    max_len: usize,
    out: &mut Vec<u8>,
    work: &WorkBudget,
) -> Result<(), String> {
    out.clear();
    match decompress_r2007_into(View::over_retained(src), max_len, out, work) {
        DecompressStep::Ok => Ok(()),
        DecompressStep::Unreadable(reason) => Err(reason),
        DecompressStep::WorkCapped => {
            Err("R2007 data page decompression reached work bound".to_owned())
        }
    }
}

/// Deinterleaves `block_count` systematic Reed-Solomon `(255, data_len)`
/// interleaved codewords from `src` into contiguous data bytes.
///
/// The caller must bound `block_count` against `src.len() / 255` and any
/// per-input byte ceiling before calling.
pub(crate) fn rs_deinterleave(src: &[u8], block_count: usize, data_len: usize) -> Option<Vec<u8>> {
    if block_count == 0 || data_len == 0 || data_len > RS_CODEWORD_LEN {
        return None;
    }
    let required_src = block_count.checked_mul(RS_CODEWORD_LEN)?;
    if src.len() < required_src {
        return None;
    }
    let total_out = block_count.checked_mul(data_len)?;
    let mut out = Vec::new();
    out.try_reserve_exact(total_out).ok()?;
    for block in 0..block_count {
        for sym in 0..data_len {
            let idx = sym.checked_mul(block_count)?.checked_add(block)?;
            out.push(*src.get(idx)?);
        }
    }
    Some(out)
}

enum DecompressStep {
    Ok,
    Unreadable(String),
    WorkCapped,
}

fn decompress_r2004_into(
    mut cursor: View<'_>,
    max_output: usize,
    out: &mut Vec<u8>,
    work: &WorkBudget,
) -> DecompressStep {
    if cursor.is_empty() {
        return DecompressStep::Ok;
    }
    let Some(first) = cursor.u8() else {
        return DecompressStep::Ok;
    };

    let mut opcode = if (first & 0xF0) == 0 {
        let Some(lit_len) = read_r2004_literal_len(&mut cursor, first) else {
            return DecompressStep::Unreadable("truncated R2004 initial literal length".to_owned());
        };
        if let Some(step) = copy_r2004_literals(&mut cursor, lit_len, max_output, out, work) {
            return step;
        }
        let Some(next) = cursor.u8() else {
            return DecompressStep::Ok;
        };
        next
    } else {
        first
    };

    loop {
        if !work.charge() {
            return DecompressStep::WorkCapped;
        }
        let (comp_len, comp_offset, mut lit_count) = match opcode {
            0x11 => return DecompressStep::Ok,
            0x10 => {
                let Some(long_len) = read_r2004_long_len(&mut cursor) else {
                    return DecompressStep::Unreadable(
                        "truncated R2004 long match length".to_owned(),
                    );
                };
                let Some(comp_len) = long_len.checked_add(9) else {
                    return DecompressStep::Unreadable("R2004 match length overflow".to_owned());
                };
                let Some((off, lit)) = read_r2004_two_byte_offset(&mut cursor) else {
                    return DecompressStep::Unreadable(
                        "truncated R2004 two-byte offset".to_owned(),
                    );
                };
                let Some(comp_offset) = off.checked_add(0x3FFF) else {
                    return DecompressStep::Unreadable("R2004 match offset overflow".to_owned());
                };
                (comp_len, comp_offset, lit)
            }
            0x12..=0x1F => {
                let Some(comp_len) = usize::from(opcode & 0x0F).checked_add(2) else {
                    return DecompressStep::Unreadable("R2004 match length overflow".to_owned());
                };
                let Some((off, lit)) = read_r2004_two_byte_offset(&mut cursor) else {
                    return DecompressStep::Unreadable(
                        "truncated R2004 two-byte offset".to_owned(),
                    );
                };
                let Some(comp_offset) = off.checked_add(0x3FFF) else {
                    return DecompressStep::Unreadable("R2004 match offset overflow".to_owned());
                };
                (comp_len, comp_offset, lit)
            }
            0x20 => {
                let Some(long_len) = read_r2004_long_len(&mut cursor) else {
                    return DecompressStep::Unreadable(
                        "truncated R2004 long match length".to_owned(),
                    );
                };
                let Some(comp_len) = long_len.checked_add(0x21) else {
                    return DecompressStep::Unreadable("R2004 match length overflow".to_owned());
                };
                let Some((off, lit)) = read_r2004_two_byte_offset(&mut cursor) else {
                    return DecompressStep::Unreadable(
                        "truncated R2004 two-byte offset".to_owned(),
                    );
                };
                (comp_len, off, lit)
            }
            0x21..=0x3F => {
                let Some(comp_len) = usize::from(opcode).checked_sub(0x1E) else {
                    return DecompressStep::Unreadable("R2004 match length underflow".to_owned());
                };
                let Some((off, lit)) = read_r2004_two_byte_offset(&mut cursor) else {
                    return DecompressStep::Unreadable(
                        "truncated R2004 two-byte offset".to_owned(),
                    );
                };
                (comp_len, off, lit)
            }
            0x40..=0xFF => {
                let Some(comp_len) = usize::from((opcode & 0xF0) >> 4).checked_sub(1) else {
                    return DecompressStep::Unreadable("R2004 match length underflow".to_owned());
                };
                let Some(opcode2) = cursor.u8() else {
                    return DecompressStep::Unreadable(
                        "truncated R2004 short-match offset byte".to_owned(),
                    );
                };
                let comp_offset = (usize::from(opcode2) << 2) | usize::from((opcode & 0x0C) >> 2);
                let lit = usize::from(opcode & 0x03);
                (comp_len, comp_offset, lit)
            }
            0x00..=0x0F => {
                return DecompressStep::Unreadable(format!(
                    "unexpected R2004 compression opcode 0x{opcode:02x}"
                ));
            }
        };

        let Some(back_dist) = comp_offset.checked_add(1) else {
            return DecompressStep::Unreadable("R2004 back-reference distance overflow".to_owned());
        };
        if let Some(step) = copy_back_ref(out, back_dist, comp_len, max_output, work) {
            return step;
        }

        if lit_count == 0 {
            let Some(next) = cursor.u8() else {
                return DecompressStep::Ok;
            };
            if (next & 0xF0) == 0 {
                let Some(len) = read_r2004_literal_len(&mut cursor, next) else {
                    return DecompressStep::Unreadable(
                        "truncated R2004 extended literal length".to_owned(),
                    );
                };
                lit_count = len;
            } else {
                opcode = next;
                continue;
            }
        }

        if let Some(step) = copy_r2004_literals(&mut cursor, lit_count, max_output, out, work) {
            return step;
        }
        let Some(next) = cursor.u8() else {
            return DecompressStep::Ok;
        };
        opcode = next;
    }
}

fn read_r2004_literal_len(cursor: &mut View<'_>, first: u8) -> Option<usize> {
    if first == 0 {
        let mut total: usize = 0x0F;
        let mut zeros: usize = 0;
        loop {
            let b = cursor.u8()?;
            if b == 0 {
                zeros = zeros.checked_add(1)?;
                if zeros > MAX_LZ_EXTENSION_BYTES {
                    return None;
                }
                total = total.checked_add(0xFF)?;
            } else {
                return total.checked_add(usize::from(b))?.checked_add(3);
            }
        }
    } else if first <= 0x0F {
        usize::from(first).checked_add(3)
    } else {
        None
    }
}

fn read_r2004_long_len(cursor: &mut View<'_>) -> Option<usize> {
    let mut total: usize = 0;
    let mut zeros: usize = 0;
    loop {
        let b = cursor.u8()?;
        if b == 0 {
            zeros = zeros.checked_add(1)?;
            if zeros > MAX_LZ_EXTENSION_BYTES {
                return None;
            }
            total = total.checked_add(0xFF)?;
        } else {
            return total.checked_add(usize::from(b));
        }
    }
}

fn read_r2004_two_byte_offset(cursor: &mut View<'_>) -> Option<(usize, usize)> {
    let b1 = cursor.u8()?;
    let b2 = cursor.u8()?;
    let offset = usize::from(b1 >> 2) | (usize::from(b2) << 6);
    let lit = usize::from(b1 & 0x03);
    Some((offset, lit))
}

fn copy_r2004_literals(
    cursor: &mut View<'_>,
    lit_len: usize,
    max_output: usize,
    out: &mut Vec<u8>,
    work: &WorkBudget,
) -> Option<DecompressStep> {
    let Some(new_len) = out.len().checked_add(lit_len) else {
        return Some(DecompressStep::Unreadable(
            "R2004 decompressed length overflow".to_owned(),
        ));
    };
    if new_len > max_output {
        return Some(DecompressStep::Unreadable(format!(
            "R2004 decompressed output ({new_len} bytes) exceeds declared size ({max_output} bytes)"
        )));
    }
    if !work.charge_by(lit_len) {
        return Some(DecompressStep::WorkCapped);
    }
    let Some(bytes) = cursor.take(lit_len) else {
        return Some(DecompressStep::Unreadable(
            "truncated R2004 literal run".to_owned(),
        ));
    };
    out.extend_from_slice(bytes);
    None
}

fn copy_back_ref(
    out: &mut Vec<u8>,
    back_dist: usize,
    length: usize,
    max_output: usize,
    work: &WorkBudget,
) -> Option<DecompressStep> {
    if back_dist == 0 || back_dist > out.len() {
        return Some(DecompressStep::Unreadable(format!(
            "LZ77 back-reference distance {back_dist} exceeds output length {}",
            out.len()
        )));
    }
    let Some(new_len) = out.len().checked_add(length) else {
        return Some(DecompressStep::Unreadable(
            "LZ77 decompressed length overflow".to_owned(),
        ));
    };
    if new_len > max_output {
        return Some(DecompressStep::Unreadable(format!(
            "LZ77 decompressed output ({new_len} bytes) exceeds declared size ({max_output} bytes)"
        )));
    }
    if !work.charge_by(length) {
        return Some(DecompressStep::WorkCapped);
    }
    for _ in 0..length {
        let Some(src_idx) = out.len().checked_sub(back_dist) else {
            return Some(DecompressStep::Unreadable(
                "LZ77 back-reference index underflow".to_owned(),
            ));
        };
        let Some(&byte) = out.get(src_idx) else {
            return Some(DecompressStep::Unreadable(
                "LZ77 back-reference out of bounds".to_owned(),
            ));
        };
        out.push(byte);
    }
    None
}

fn decompress_r2007_into(
    mut cursor: View<'_>,
    max_output: usize,
    out: &mut Vec<u8>,
    work: &WorkBudget,
) -> DecompressStep {
    if cursor.is_empty() {
        return DecompressStep::Ok;
    }
    let Some(first) = cursor.unread().first().copied() else {
        return DecompressStep::Ok;
    };
    let mut length: usize = 0;
    if (first >> 4) == 2 {
        if cursor.skip(3).is_none() {
            return DecompressStep::Unreadable("truncated R2007 initial header".to_owned());
        }
        let Some(len_byte) = cursor.u8() else {
            return DecompressStep::Unreadable("truncated R2007 initial literal length".to_owned());
        };
        length = usize::from(len_byte & 0x07);
    }

    while !cursor.is_empty() {
        if !work.charge() {
            return DecompressStep::WorkCapped;
        }
        if length == 0 {
            let Some(op) = cursor.u8() else {
                return DecompressStep::Ok;
            };
            let Some(lit) = read_r2007_literal_len(&mut cursor, op) else {
                return DecompressStep::Unreadable("truncated R2007 literal length".to_owned());
            };
            length = lit;
        }

        let Some(new_len) = out.len().checked_add(length) else {
            return DecompressStep::Unreadable("R2007 decompressed length overflow".to_owned());
        };
        if new_len > max_output {
            return DecompressStep::Unreadable(format!(
                "R2007 literal run ({new_len} bytes) exceeds declared size ({max_output} bytes)"
            ));
        }
        if !work.charge_by(length) {
            return DecompressStep::WorkCapped;
        }
        let Some(lit_src) = cursor.take(length) else {
            return DecompressStep::Unreadable("truncated R2007 literal payload".to_owned());
        };
        if !copy_r2007_compressed_chunk(lit_src, out) {
            return DecompressStep::Unreadable("invalid R2007 literal chunk".to_owned());
        }

        if cursor.is_empty() {
            return DecompressStep::Ok;
        }
        let Some(mut opcode) = cursor.u8() else {
            return DecompressStep::Ok;
        };

        loop {
            if !work.charge() {
                return DecompressStep::WorkCapped;
            }
            let Some((comp_len, back_dist, next_op)) = read_r2007_instruction(&mut cursor, opcode)
            else {
                return DecompressStep::Unreadable("truncated R2007 match instruction".to_owned());
            };
            opcode = next_op;

            if let Some(step) = copy_back_ref(out, back_dist, comp_len, max_output, work) {
                return step;
            }

            length = usize::from(opcode & 0x07);
            if length != 0 || cursor.is_empty() {
                break;
            }
            let Some(&peek) = cursor.unread().first() else {
                break;
            };
            if (peek >> 4) == 0 {
                break;
            }
            let Some(next) = cursor.u8() else {
                break;
            };
            opcode = if (next >> 4) == 15 { next & 0x0F } else { next };
        }
    }

    DecompressStep::Ok
}

fn read_r2007_literal_len(cursor: &mut View<'_>, opcode: u8) -> Option<usize> {
    let mut length = usize::from(opcode).checked_add(8)?;
    if length == 0x17 {
        let extra = cursor.u8()?;
        length = length.checked_add(usize::from(extra))?;
        if extra == 0xFF {
            let mut steps: usize = 0;
            loop {
                let word = cursor.u16_le()?;
                length = length.checked_add(usize::from(word))?;
                if word != 0xFFFF {
                    break;
                }
                steps = steps.checked_add(1)?;
                if steps > MAX_LZ_EXTENSION_BYTES {
                    return None;
                }
            }
        }
    }
    Some(length)
}

fn read_r2007_instruction(cursor: &mut View<'_>, opcode: u8) -> Option<(usize, usize, u8)> {
    match opcode >> 4 {
        0 => {
            let base_len = usize::from(opcode & 0x0F).checked_add(0x13)?;
            let b1 = cursor.u8()?;
            let next_op = cursor.u8()?;
            let comp_len = base_len.checked_add(usize::from((next_op >> 3) & 0x10))?;
            let dist = (usize::from(next_op & 0x78) << 5)
                .checked_add(1)?
                .checked_add(usize::from(b1))?;
            Some((comp_len, dist, next_op))
        }
        1 => {
            let comp_len = usize::from(opcode & 0x0F).checked_add(3)?;
            let b1 = cursor.u8()?;
            let next_op = cursor.u8()?;
            let dist = (usize::from(next_op & 0xF8) << 5)
                .checked_add(1)?
                .checked_add(usize::from(b1))?;
            Some((comp_len, dist, next_op))
        }
        2 => {
            let mut dist = usize::from(cursor.u16_le()?);
            let mut comp_len = usize::from(opcode & 0x07);
            if (opcode & 0x08) == 0 {
                let next_op = cursor.u8()?;
                comp_len = comp_len.checked_add(usize::from(next_op & 0xF8))?;
                Some((comp_len, dist, next_op))
            } else {
                dist = dist.checked_add(1)?;
                let mid = cursor.u8()?;
                let next_op = cursor.u8()?;
                comp_len = comp_len
                    .checked_add(usize::from(mid) << 3)?
                    .checked_add(usize::from(next_op & 0xF8) << 8)?
                    .checked_add(0x100)?;
                Some((comp_len, dist, next_op))
            }
        }
        _ => {
            let comp_len = usize::from(opcode >> 4);
            let low = usize::from(opcode & 0x0F);
            let next_op = cursor.u8()?;
            let dist = (usize::from(next_op & 0xF8) << 1)
                .checked_add(low)?
                .checked_add(1)?;
            Some((comp_len, dist, next_op))
        }
    }
}

fn copy_r2007_compressed_chunk(src: &[u8], out: &mut Vec<u8>) -> bool {
    let mut rest = src;
    while rest.len() >= 32 {
        let Some((head, tail)) = rest.split_at_checked(32) else {
            return false;
        };
        if !copy_r2007_1_to_32(head, out) {
            return false;
        }
        rest = tail;
    }
    if !rest.is_empty() {
        return copy_r2007_1_to_32(rest, out);
    }
    true
}

/// Applies the R2007 literal byte-order permutation (1..=32 bytes).
fn copy_r2007_1_to_32(chunk: &[u8], out: &mut Vec<u8>) -> bool {
    // Each entry lists `(offset, len)` sub-slices in output order, where sub-slices
    // of length 2 or 3 are reversed and 4-byte sub-slices are copied verbatim.
    match chunk.len() {
        1 => push_slice(chunk, 0, 1, out),
        2 => push_slice(chunk, 1, 1, out) && push_slice(chunk, 0, 1, out),
        3 => {
            push_slice(chunk, 2, 1, out)
                && push_slice(chunk, 1, 1, out)
                && push_slice(chunk, 0, 1, out)
        }
        4 => push_slice(chunk, 0, 4, out),
        5 => push_slice(chunk, 4, 1, out) && push_slice(chunk, 0, 4, out),
        6 => {
            push_slice(chunk, 5, 1, out)
                && push_slice(chunk, 1, 4, out)
                && push_slice(chunk, 0, 1, out)
        }
        7 => {
            copy_sub(chunk, 5, 2, out)
                && push_slice(chunk, 1, 4, out)
                && push_slice(chunk, 0, 1, out)
        }
        8 => push_slice(chunk, 0, 4, out) && push_slice(chunk, 4, 4, out),
        9 => push_slice(chunk, 8, 1, out) && copy_sub(chunk, 0, 8, out),
        10 => {
            push_slice(chunk, 9, 1, out)
                && copy_sub(chunk, 1, 8, out)
                && push_slice(chunk, 0, 1, out)
        }
        11 => {
            copy_sub(chunk, 9, 2, out) && copy_sub(chunk, 1, 8, out) && push_slice(chunk, 0, 1, out)
        }
        12 => push_slice(chunk, 8, 4, out) && copy_sub(chunk, 0, 8, out),
        13 => {
            push_slice(chunk, 12, 1, out)
                && push_slice(chunk, 8, 4, out)
                && copy_sub(chunk, 0, 8, out)
        }
        14 => {
            push_slice(chunk, 13, 1, out)
                && push_slice(chunk, 9, 4, out)
                && copy_sub(chunk, 1, 8, out)
                && push_slice(chunk, 0, 1, out)
        }
        15 => {
            copy_sub(chunk, 13, 2, out)
                && push_slice(chunk, 9, 4, out)
                && copy_sub(chunk, 1, 8, out)
                && push_slice(chunk, 0, 1, out)
        }
        16 => copy_sub(chunk, 8, 8, out) && copy_sub(chunk, 0, 8, out),
        17 => {
            copy_sub(chunk, 9, 8, out) && push_slice(chunk, 8, 1, out) && copy_sub(chunk, 0, 8, out)
        }
        18 => {
            push_slice(chunk, 17, 1, out)
                && copy_sub(chunk, 1, 16, out)
                && push_slice(chunk, 0, 1, out)
        }
        19 => copy_sub(chunk, 16, 3, out) && copy_sub(chunk, 0, 16, out),
        20 => push_slice(chunk, 16, 4, out) && copy_sub(chunk, 0, 16, out),
        21 => {
            push_slice(chunk, 20, 1, out)
                && push_slice(chunk, 16, 4, out)
                && copy_sub(chunk, 0, 16, out)
        }
        22 => {
            copy_sub(chunk, 20, 2, out)
                && push_slice(chunk, 16, 4, out)
                && copy_sub(chunk, 0, 16, out)
        }
        23 => {
            copy_sub(chunk, 20, 3, out)
                && push_slice(chunk, 16, 4, out)
                && copy_sub(chunk, 0, 16, out)
        }
        24 => copy_sub(chunk, 16, 8, out) && copy_sub(chunk, 0, 16, out),
        25 => {
            copy_sub(chunk, 17, 8, out)
                && push_slice(chunk, 16, 1, out)
                && copy_sub(chunk, 0, 16, out)
        }
        26 => {
            push_slice(chunk, 25, 1, out)
                && copy_sub(chunk, 17, 8, out)
                && push_slice(chunk, 16, 1, out)
                && copy_sub(chunk, 0, 16, out)
        }
        27 => {
            copy_sub(chunk, 25, 2, out)
                && copy_sub(chunk, 17, 8, out)
                && push_slice(chunk, 16, 1, out)
                && copy_sub(chunk, 0, 16, out)
        }
        28 => {
            push_slice(chunk, 24, 4, out)
                && copy_sub(chunk, 16, 8, out)
                && copy_sub(chunk, 0, 16, out)
        }
        29 => {
            push_slice(chunk, 28, 1, out)
                && push_slice(chunk, 24, 4, out)
                && copy_sub(chunk, 16, 8, out)
                && copy_sub(chunk, 0, 16, out)
        }
        30 => {
            copy_sub(chunk, 28, 2, out)
                && push_slice(chunk, 24, 4, out)
                && copy_sub(chunk, 16, 8, out)
                && copy_sub(chunk, 0, 16, out)
        }
        31 => {
            push_slice(chunk, 30, 1, out)
                && push_slice(chunk, 26, 4, out)
                && copy_sub(chunk, 18, 8, out)
                && copy_sub(chunk, 2, 16, out)
                && copy_sub(chunk, 0, 2, out)
        }
        32 => copy_sub(chunk, 16, 16, out) && copy_sub(chunk, 0, 16, out),
        _ => false,
    }
}

fn push_slice(chunk: &[u8], start: usize, len: usize, out: &mut Vec<u8>) -> bool {
    let Some(end) = start.checked_add(len) else {
        return false;
    };
    let Some(slice) = chunk.get(start..end) else {
        return false;
    };
    out.extend_from_slice(slice);
    true
}

fn copy_sub(chunk: &[u8], start: usize, len: usize, out: &mut Vec<u8>) -> bool {
    let Some(end) = start.checked_add(len) else {
        return false;
    };
    let Some(slice) = chunk.get(start..end) else {
        return false;
    };
    copy_r2007_1_to_32(slice, out)
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View, WorkBudget};

    use super::{
        decompress_r2004, decompress_r2007, decompress_r2007_fixed, rs_deinterleave, ExpandOutcome,
        RS_CODEWORD_LEN, RS_SYSTEM_DATA_LEN,
    };

    #[test]
    fn r2004_decompresses_literals_and_overlapping_match() {
        // Initial literal run: byte 0x01 -> 4 bytes ("ABCD"),
        // then opcode 0x22 -> comp_len = 0x22 - 0x1E = 4, two-byte offset (0x0C, 0x00) => offset=3, lit=0
        // (back_dist = 4, repeats "ABCD"), then terminator 0x11.
        let compressed = [0x01, b'A', b'B', b'C', b'D', 0x22, 0x0C, 0x00, 0x11];
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&compressed, &arena, &DecodePolicy::default()).unwrap();
        let work = WorkBudget::new(1024);
        let outcome = decompress_r2004(&ctx, View::over_retained(&compressed), 8, &work).unwrap();
        match outcome {
            ExpandOutcome::Expanded(view) => assert_eq!(view.window(), b"ABCDABCD"),
            other => panic!("expected Expanded, got {other:?}"),
        }
        ctx.finish_session().unwrap();
    }

    #[test]
    fn r2004_rejects_out_of_bounds_back_ref_and_work_cap() {
        // Initial literal "ABCD" (4 bytes), then back-ref distance 8 (> 4).
        let bad = [0x01, b'A', b'B', b'C', b'D', 0x22, 0x1C, 0x00, 0x11];
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&bad, &arena, &DecodePolicy::default()).unwrap();
        let work = WorkBudget::new(1024);
        let outcome = decompress_r2004(&ctx, View::over_retained(&bad), 16, &work).unwrap();
        assert!(matches!(outcome, ExpandOutcome::Unreadable(_)));

        let tight_work = WorkBudget::new(1);
        let capped = decompress_r2004(&ctx, View::over_retained(&bad), 16, &tight_work).unwrap();
        assert!(matches!(capped, ExpandOutcome::WorkCapped));
        ctx.finish_session().unwrap();
    }

    #[test]
    fn r2007_decompresses_initial_literal_and_back_ref() {
        // First opcode 0x20: skip 2 bytes, then length byte 0x04 -> 4 literal bytes "ABCD".
        // Then match opcode 0x40 -> comp_len = 4, low offset = 0, next_op = 0x00 (dist=1, lit=0)
        //Wait: opcode 0x43 => hi=4 (len=4), low=3, next_op=0x00 => dist = 0 + 3 + 1 = 4, lit=0.
        let compressed = [0x20, 0x00, 0x00, 0x04, b'A', b'B', b'C', b'D', 0x43, 0x00];
        let work = WorkBudget::new(1024);
        let out = decompress_r2007_fixed(View::over_retained(&compressed), 8, &work).unwrap();
        assert_eq!(out, b"ABCDABCD");

        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&compressed, &arena, &DecodePolicy::default()).unwrap();
        let outcome = decompress_r2007(&ctx, View::over_retained(&compressed), 8, &work).unwrap();
        match outcome {
            ExpandOutcome::Expanded(view) => assert_eq!(view.window(), b"ABCDABCD"),
            other => panic!("expected Expanded, got {other:?}"),
        }
        ctx.finish_session().unwrap();
    }

    #[test]
    fn rs_deinterleave_reconstructs_systematic_blocks() {
        let blocks = 3;
        let mut interleaved = vec![0_u8; blocks * RS_CODEWORD_LEN];
        for b in 0..blocks {
            for i in 0..RS_SYSTEM_DATA_LEN {
                interleaved[i * blocks + b] = u8::try_from((b * 37 + i) & 0xFF).unwrap();
            }
        }
        let decoded = rs_deinterleave(&interleaved, blocks, RS_SYSTEM_DATA_LEN).unwrap();
        assert_eq!(decoded.len(), blocks * RS_SYSTEM_DATA_LEN);
        for b in 0..blocks {
            for i in 0..RS_SYSTEM_DATA_LEN {
                assert_eq!(
                    decoded[b * RS_SYSTEM_DATA_LEN + i],
                    u8::try_from((b * 37 + i) & 0xFF).unwrap()
                );
            }
        }
    }
}
