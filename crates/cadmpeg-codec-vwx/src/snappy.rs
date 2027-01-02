// SPDX-License-Identifier: Apache-2.0
//! Bounded pure-Rust decoder for `Snappy`-framed `Vectorworks` body streams.
//!
//! A compressed `Vectorworks` body consists of zero or more back-to-back
//! blocks, each framed as a little-endian `u32` compressed byte length
//! followed by a raw `Snappy` block stream.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::{
    index_from_u32, u64_from_index, DecodeContext, ExpandSpec, View, WorkBudget,
};
use cadmpeg_core::CodecError;

/// Maximum encoded varint bytes for a 32-bit `Snappy` uncompressed length.
// resource-cap: MAX_SNAPPY_VARINT_BYTES = 1
const MAX_SNAPPY_VARINT_BYTES: usize = 5;

/// Maximum uncompressed bytes a valid raw `Snappy` block of `compressed_len`
/// bytes can emit.
///
/// After at least 1 byte for the length varint and 2 bytes for the initial
/// literal (1 output byte), each 3-byte copy-2 element emits at most 64 bytes;
/// 1 or 2 trailing bytes add at most 1 (literal extension) or 11 (copy-1).
fn max_snappy_uncompressed(compressed_len: u64) -> Option<u64> {
    let Some(rem) = compressed_len.checked_sub(3) else {
        return Some(0);
    };
    let tail: u64 = match rem % 3 {
        0 => 0,
        1 => 1,
        _ => 11,
    };
    (rem / 3)
        .checked_mul(64)
        .and_then(|n| n.checked_add(1))
        .and_then(|n| n.checked_add(tail))
}

/// Result of walking the `u32` LE block framing without decompressing payloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FramingSummary {
    pub(crate) block_count: usize,
    pub(crate) complete: bool,
}

/// Outcome of expanding a `Snappy`-framed body stream into a decode view.
#[derive(Debug)]
pub(crate) enum ExpandOutcome<'a> {
    Expanded(View<'a>),
    Unreadable(String),
    WorkCapped,
}

/// Counts `u32` LE length-prefixed `Snappy` blocks without decompressing them.
pub(crate) fn inspect_framing(body: View<'_>) -> FramingSummary {
    let mut cursor = body;
    let mut block_count: usize = 0;
    while !cursor.is_empty() {
        let Some(compressed_len) = cursor.u32_le() else {
            return FramingSummary {
                block_count,
                complete: false,
            };
        };
        if compressed_len == 0 {
            return FramingSummary {
                block_count,
                complete: false,
            };
        }
        let len = index_from_u32(compressed_len);
        if cursor.skip(len).is_none() {
            return FramingSummary {
                block_count,
                complete: false,
            };
        }
        let Some(next) = block_count.checked_add(1) else {
            return FramingSummary {
                block_count,
                complete: false,
            };
        };
        block_count = next;
    }
    FramingSummary {
        block_count,
        complete: true,
    }
}

/// Decompresses a sequence of `u32` LE length-prefixed raw `Snappy` blocks
/// into a session arena [`View`] under both [`DecodeContext`] expansion limits
/// and `work`.
pub(crate) fn decompress_stream<'a>(
    ctx: &DecodeContext<'a>,
    body: View<'_>,
    work: &WorkBudget,
) -> Result<ExpandOutcome<'a>, CodecError> {
    let total_uncompressed = match validate_and_sum_blocks(body, work) {
        BlockPlan::Valid(total) => total,
        BlockPlan::Unreadable(reason) => return Ok(ExpandOutcome::Unreadable(reason)),
        BlockPlan::WorkCapped => return Ok(ExpandOutcome::WorkCapped),
    };

    let per_expand = ctx.per_expand_allowance();
    if total_uncompressed > per_expand {
        return Ok(ExpandOutcome::Unreadable(format!(
            "declared Snappy body size ({total_uncompressed} bytes) exceeds per-expand allowance ({per_expand} bytes)"
        )));
    }

    let mut writer = ctx.begin_expand(ExpandSpec::Exact(total_uncompressed))?;
    let mut cursor = body;
    let mut scratch: Vec<u8> = Vec::new();
    let mut block_index: usize = 0;

    while !cursor.is_empty() {
        if !work.charge() {
            return Ok(ExpandOutcome::WorkCapped);
        }
        let Some(compressed_len) = cursor.u32_le() else {
            return Ok(ExpandOutcome::Unreadable(format!(
                "truncated Snappy block length header at block {block_index}"
            )));
        };
        let len = index_from_u32(compressed_len);
        let Some(block_bytes) = cursor.take(len) else {
            return Ok(ExpandOutcome::Unreadable(format!(
                "truncated Snappy block payload at block {block_index}"
            )));
        };
        scratch.clear();
        match decompress_block(View::over_retained(block_bytes), &mut scratch, work) {
            BlockOutcome::Ok => {}
            BlockOutcome::Unreadable(reason) => {
                return Ok(ExpandOutcome::Unreadable(format!(
                    "Snappy block {block_index} is unreadable: {reason}"
                )));
            }
            BlockOutcome::WorkCapped => return Ok(ExpandOutcome::WorkCapped),
        }
        writer.write(&scratch)?;
        let Some(next) = block_index.checked_add(1) else {
            return Ok(ExpandOutcome::Unreadable(
                "Snappy block count overflow".to_owned(),
            ));
        };
        block_index = next;
    }

    let view = writer.finalize()?;
    Ok(ExpandOutcome::Expanded(view))
}

enum BlockPlan {
    Valid(u64),
    Unreadable(String),
    WorkCapped,
}

fn validate_and_sum_blocks(body: View<'_>, work: &WorkBudget) -> BlockPlan {
    let mut cursor = body;
    let mut total: u64 = 0;
    let mut block_index: usize = 0;
    while !cursor.is_empty() {
        if !work.charge() {
            return BlockPlan::WorkCapped;
        }
        let Some(compressed_len) = cursor.u32_le() else {
            return BlockPlan::Unreadable(format!(
                "truncated Snappy block header at block {block_index}"
            ));
        };
        if compressed_len == 0 {
            return BlockPlan::Unreadable(format!(
                "zero-length Snappy block frame at block {block_index}"
            ));
        }
        let len = index_from_u32(compressed_len);
        let Some(block_bytes) = cursor.take(len) else {
            return BlockPlan::Unreadable(format!(
                "Snappy block {block_index} declares {compressed_len} compressed bytes past end of body"
            ));
        };
        let mut block_view = View::over_retained(block_bytes);
        let Some(uncompressed_len) = read_varint_u32(&mut block_view) else {
            return BlockPlan::Unreadable(format!(
                "invalid Snappy uncompressed length varint at block {block_index}"
            ));
        };
        let block_u64 = u64::from(uncompressed_len);
        if let Some(max_output) =
            max_snappy_uncompressed(u64::from(compressed_len)).filter(|&bound| block_u64 > bound)
        {
            return BlockPlan::Unreadable(format!(
                "Snappy block {block_index} declares {block_u64} uncompressed bytes above format bound {max_output}"
            ));
        }
        let Some(next_total) = total.checked_add(block_u64) else {
            return BlockPlan::Unreadable("Snappy total uncompressed length overflow".to_owned());
        };
        total = next_total;
        let Some(next_index) = block_index.checked_add(1) else {
            return BlockPlan::Unreadable("Snappy block count overflow".to_owned());
        };
        block_index = next_index;
    }
    BlockPlan::Valid(total)
}

enum BlockOutcome {
    Ok,
    Unreadable(&'static str),
    WorkCapped,
}

fn decompress_block(mut input: View<'_>, out: &mut Vec<u8>, work: &WorkBudget) -> BlockOutcome {
    let max_output = max_snappy_uncompressed(u64_from_index(input.remaining()));
    let Some(expected_u32) = read_varint_u32(&mut input) else {
        return BlockOutcome::Unreadable("invalid uncompressed length varint");
    };
    if max_output.is_some_and(|bound| u64::from(expected_u32) > bound) {
        return BlockOutcome::Unreadable("block uncompressed length exceeds format bound");
    }
    let expected_len = index_from_u32(expected_u32);
    if expected_len > out.capacity() {
        let Some(additional) = expected_len.checked_sub(out.len()) else {
            return BlockOutcome::Unreadable("Snappy reservation length overflow");
        };
        if out.try_reserve(additional).is_err() {
            return BlockOutcome::Unreadable("out of memory while reserving Snappy block");
        }
    }

    while !input.is_empty() {
        if !work.charge() {
            return BlockOutcome::WorkCapped;
        }
        let Some(tag) = input.u8() else {
            return BlockOutcome::Unreadable("unexpected end of Snappy block");
        };
        let kind = tag & 0x03;
        if kind == 0 {
            let Some(lit_len) = read_literal_length(tag, &mut input) else {
                return BlockOutcome::Unreadable("invalid Snappy literal length");
            };
            let Some(new_len) = out.len().checked_add(lit_len) else {
                return BlockOutcome::Unreadable("Snappy output length overflow");
            };
            if new_len > expected_len {
                return BlockOutcome::Unreadable("Snappy literal exceeds declared block length");
            }
            let Some(literal) = input.take(lit_len) else {
                return BlockOutcome::Unreadable("truncated Snappy literal bytes");
            };
            out.extend_from_slice(literal);
        } else {
            let Some((copy_len, offset)) = read_copy_spec(kind, tag, &mut input) else {
                return BlockOutcome::Unreadable("truncated Snappy copy descriptor");
            };
            if offset == 0 || offset > out.len() {
                return BlockOutcome::Unreadable("invalid Snappy backreference offset");
            }
            let Some(new_len) = out.len().checked_add(copy_len) else {
                return BlockOutcome::Unreadable("Snappy copy output length overflow");
            };
            if new_len > expected_len {
                return BlockOutcome::Unreadable("Snappy copy exceeds declared block length");
            }
            let Some(src_start) = out.len().checked_sub(offset) else {
                return BlockOutcome::Unreadable("invalid Snappy backreference offset");
            };
            if offset >= copy_len {
                let Some(src_end) = src_start.checked_add(copy_len) else {
                    return BlockOutcome::Unreadable("Snappy backreference index overflow");
                };
                out.extend_from_within(src_start..src_end);
            } else {
                let mut remaining = copy_len;
                while remaining > 0 {
                    let Some(avail) = out.len().checked_sub(src_start) else {
                        return BlockOutcome::Unreadable("invalid Snappy backreference offset");
                    };
                    let take = remaining.min(avail);
                    let Some(src_end) = src_start.checked_add(take) else {
                        return BlockOutcome::Unreadable("Snappy backreference index overflow");
                    };
                    out.extend_from_within(src_start..src_end);
                    let Some(next_remaining) = remaining.checked_sub(take) else {
                        return BlockOutcome::Unreadable("Snappy copy length underflow");
                    };
                    remaining = next_remaining;
                }
            }
        }
    }

    if out.len() != expected_len {
        return BlockOutcome::Unreadable(
            "Snappy decoded length differs from declared block length",
        );
    }
    BlockOutcome::Ok
}

fn read_varint_u32(input: &mut View<'_>) -> Option<u32> {
    const LAST_SNAPPY_VARINT_INDEX: usize = MAX_SNAPPY_VARINT_BYTES - 1;
    let mut value: u32 = 0;
    for byte_index in 0..MAX_SNAPPY_VARINT_BYTES {
        let byte = input.u8()?;
        let shift = u32::try_from(byte_index).ok()?.checked_mul(7)?;
        if byte_index == LAST_SNAPPY_VARINT_INDEX && (byte & 0xf0) != 0 {
            return None;
        }
        value |= u32::from(byte & 0x7f).checked_shl(shift)?;
        if (byte & 0x80) == 0 {
            return Some(value);
        }
    }
    None
}

fn read_literal_length(tag: u8, input: &mut View<'_>) -> Option<usize> {
    let tag_len = tag >> 2;
    let len_minus_one: u32 = if tag_len < 60 {
        u32::from(tag_len)
    } else {
        match tag_len {
            60 => u32::from(input.u8()?),
            61 => u32::from(input.u16_le()?),
            62 => {
                let b0 = u32::from(input.u8()?);
                let b1 = u32::from(input.u8()?);
                let b2 = u32::from(input.u8()?);
                b0 | (b1 << 8) | (b2 << 16)
            }
            63 => input.u32_le()?,
            _ => return None,
        }
    };
    let len = len_minus_one.checked_add(1)?;
    Some(index_from_u32(len))
}

fn read_copy_spec(kind: u8, tag: u8, input: &mut View<'_>) -> Option<(usize, usize)> {
    match kind {
        1 => {
            let copy_len = usize::from((tag >> 2) & 0x07).checked_add(4)?;
            let low = usize::from(input.u8()?);
            let high = usize::from(tag & 0xe0) << 3;
            Some((copy_len, high | low))
        }
        2 => {
            let copy_len = usize::from(tag >> 2).checked_add(1)?;
            let offset = usize::from(input.u16_le()?);
            Some((copy_len, offset))
        }
        3 => {
            let copy_len = usize::from(tag >> 2).checked_add(1)?;
            let offset = index_from_u32(input.u32_le()?);
            Some((copy_len, offset))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View, WorkBudget};

    use super::{decompress_stream, inspect_framing, ExpandOutcome};
    use crate::test_support::{snappy_block_from_literal, snappy_rle_block};

    #[test]
    fn decompresses_literal_and_overlapping_copy_blocks() {
        let mut stream = Vec::new();
        let blk1 = snappy_block_from_literal(b"hello world ");
        stream.extend_from_slice(&u32::try_from(blk1.len()).unwrap().to_le_bytes());
        stream.extend_from_slice(&blk1);
        let blk2 = snappy_rle_block(b"abcd", 12);
        stream.extend_from_slice(&u32::try_from(blk2.len()).unwrap().to_le_bytes());
        stream.extend_from_slice(&blk2);

        let framing = inspect_framing(View::over_retained(&stream));
        assert!(framing.complete);
        assert_eq!(framing.block_count, 2);

        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&stream, &arena, &DecodePolicy::default()).unwrap();
        let work = WorkBudget::new(1024);
        let outcome = decompress_stream(&ctx, root, &work).unwrap();
        let ExpandOutcome::Expanded(view) = outcome else {
            panic!("expected expanded view, got {outcome:?}");
        };
        assert_eq!(view.window(), b"hello world abcdabcdabcd");
        ctx.finish_session().unwrap();
    }

    #[test]
    fn rejects_corrupt_backreference_without_fusing_session() {
        // Declares 4 uncompressed bytes, followed by copy-1 with offset 1 on empty output.
        let corrupt_block = [4_u8, 0x01, 0x01];
        let mut stream = Vec::new();
        stream.extend_from_slice(&u32::try_from(corrupt_block.len()).unwrap().to_le_bytes());
        stream.extend_from_slice(&corrupt_block);

        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&stream, &arena, &DecodePolicy::default()).unwrap();
        let work = WorkBudget::new(1024);
        let outcome = decompress_stream(&ctx, root, &work).unwrap();
        assert!(matches!(outcome, ExpandOutcome::Unreadable(_)));
        ctx.finish_session().unwrap();
    }

    #[test]
    fn bounds_block_uncompressed_length_by_compressed_size() {
        assert_eq!(super::max_snappy_uncompressed(0), Some(0));
        assert_eq!(super::max_snappy_uncompressed(1), Some(0));
        assert_eq!(super::max_snappy_uncompressed(2), Some(0));
        assert_eq!(super::max_snappy_uncompressed(3), Some(1));
        assert_eq!(super::max_snappy_uncompressed(4), Some(2));
        assert_eq!(super::max_snappy_uncompressed(5), Some(12));
        assert_eq!(super::max_snappy_uncompressed(6), Some(65));
        assert_eq!(super::max_snappy_uncompressed(7), Some(66));
        assert_eq!(super::max_snappy_uncompressed(8), Some(76));
        assert_eq!(super::max_snappy_uncompressed(u64::MAX), None);

        // 6-byte block declaring 16 MiB must fail pre-validation before expansion.
        let hostile_block = [0x80_u8, 0x80, 0x80, 0x08, 0x00, b'A'];
        let mut stream = Vec::new();
        stream.extend_from_slice(&u32::try_from(hostile_block.len()).unwrap().to_le_bytes());
        stream.extend_from_slice(&hostile_block);

        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&stream, &arena, &DecodePolicy::default()).unwrap();
        let work = WorkBudget::new(1024);
        let outcome = decompress_stream(&ctx, root, &work).unwrap();
        let ExpandOutcome::Unreadable(reason) = outcome else {
            panic!("expected unreadable outcome, got {outcome:?}");
        };
        assert!(reason.contains("format bound"), "{reason}");
        ctx.finish_session().unwrap();
    }
}
