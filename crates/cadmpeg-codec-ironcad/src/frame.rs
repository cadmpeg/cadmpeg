// SPDX-License-Identifier: Apache-2.0
//! Compressed stream frame.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_container::compression::inflate_zlib_exact;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, ExpandSpec, View};
use cadmpeg_core::CodecError;

use crate::layout::frame_header as header;

pub(crate) const LEGACY_BLOCK_SIZE: u32 = 0x10000;

pub(crate) struct Frame<'a> {
    pub(crate) payload: View<'a>,
    pub(crate) block_size: u32,
    pub(crate) trailing: usize,
}

pub(crate) fn is_framed(bytes: &[u8]) -> bool {
    View::u32_le_at(bytes, 0) == Some(header::MAGIC_VALUE)
}

pub(crate) fn payload<'a>(
    ctx: &DecodeContext<'a>,
    stream: View<'_>,
) -> Result<Frame<'a>, CodecError> {
    let mut cursor = stream;
    if cursor.req_u32_le()? != header::MAGIC_VALUE {
        return Err(CodecError::Malformed("frame magic is absent".into()));
    }
    let block_size = cursor.req_u32_le()?;
    let payload_length = cursor.req_u64_le()?;
    let mut compressed_length = cursor.req_u32_le()?;
    let length = usize::try_from(payload_length)
        .map_err(|_| CodecError::Malformed("frame payload length does not fit memory".into()))?;
    let block_bytes = usize::try_from(block_size)
        .map_err(|_| CodecError::Malformed("frame block size does not fit memory".into()))?;
    let count = block_count(length, block_bytes)?;
    let mut blocks = Vec::new();
    for index in 0..count {
        if index > 0 {
            // Legacy 0x10000-block frames can keep an older payload_length
            // high-water mark while writing only the blocks needed by the
            // active stream.
            if block_size == LEGACY_BLOCK_SIZE && cursor.unread().is_empty() {
                break;
            }
            compressed_length = cursor.req_u32_le()?;
        }
        blocks.push(block(ctx, &mut cursor, compressed_length, block_size)?);
    }
    let trailing = cursor.unread().len();
    let inflated = blocks
        .len()
        .checked_mul(block_bytes)
        .ok_or_else(|| CodecError::Malformed("frame inflated length overflows memory".into()))?;
    let available = length.min(inflated);
    if let [only] = blocks.as_slice() {
        let end = only
            .start()
            .checked_add(available)
            .ok_or_else(|| CodecError::Malformed("frame payload end overflows memory".into()))?;
        let payload = only
            .child(only.start(), end)
            .ok_or_else(|| CodecError::Malformed("frame payload escapes its block".into()))?;
        return Ok(Frame {
            payload,
            block_size,
            trailing,
        });
    }
    let mut writer = ctx.begin_expand(ExpandSpec::Exact(u64_from_index(available)))?;
    let mut remaining = available;
    for block in &blocks {
        let take = remaining.min(block.window().len());
        let slice = block
            .window()
            .get(..take)
            .ok_or_else(|| CodecError::Malformed("frame block shorter than slice length".into()))?;
        writer.write(slice)?;
        remaining = remaining
            .checked_sub(take)
            .ok_or_else(|| CodecError::Malformed("frame write exceeded remaining bytes".into()))?;
    }
    Ok(Frame {
        payload: writer.finalize()?,
        block_size,
        trailing,
    })
}

fn block_count(length: usize, block_bytes: usize) -> Result<usize, CodecError> {
    let full = length
        .checked_div(block_bytes)
        .ok_or_else(|| CodecError::Malformed("frame block size is zero".into()))?;
    let rem = length
        .checked_rem(block_bytes)
        .ok_or_else(|| CodecError::Malformed("frame block size is zero".into()))?;
    let count = if rem == 0 {
        full
    } else {
        full.checked_add(1)
            .ok_or_else(|| CodecError::Malformed("frame block count overflows memory".into()))?
    };
    Ok(count.max(1))
}

fn block<'a>(
    ctx: &DecodeContext<'a>,
    cursor: &mut View<'_>,
    compressed_length: u32,
    block_size: u32,
) -> Result<View<'a>, CodecError> {
    let compressed = cursor
        .counted(u64::from(compressed_length), 1)
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "frame compressed length {compressed_length} exceeds the stream"
            ))
        })?;
    let source = cursor.req_take_child(compressed.get())?;
    Ok(inflate_zlib_exact(
        ctx,
        source,
        ExpandSpec::Exact(u64::from(block_size)),
    )?)
}

#[cfg(test)]
mod tests;
