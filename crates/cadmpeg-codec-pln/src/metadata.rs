// SPDX-License-Identifier: Apache-2.0
//! Embedded preview asset and inner `QuickLZ` stream inspection for `BL` blocks.

#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use cadmpeg_core::decode::{index_from_u32, u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::PlnLossCode;
use crate::quicklz;

/// Block kind that carries an embedded PNG image.
pub(crate) const KIND_EMBEDDED_PNG: u16 = 0x00C2;
/// Block kind that carries MIME-tagged preview cache JPEG entries.
pub(crate) const KIND_PREVIEW_CACHE: u16 = 0x0112;

/// Maximum decompressed bytes accepted for a single `QuickLZ` chunk.
// resource-cap: MAX_QLZ_CHUNK_BYTES = 1
pub(crate) const MAX_QLZ_CHUNK_BYTES: usize = 16 * 1024 * 1024;

use cadmpeg_ir::assets::{JPEG_MAGIC, PNG_MAGIC};
const PNG_IEND: &[u8; 4] = b"IEND";
const MIME_JPEG: &[u8] = b"\x0aimage/jpeg";

/// Maximum preview-cache JPEG entries counted in a single `0x0112` block.
// resource-cap: MAX_PREVIEW_CACHE_JPEGS = 2
const MAX_PREVIEW_CACHE_JPEGS: usize = 4_096;

/// Accumulated payload inspection counters and losses for a container scan.
#[derive(Debug, Default)]
pub(crate) struct PayloadStats {
    pub(crate) inner_qlz_count: usize,
    pub(crate) inner_qlz_ok_count: usize,
    pub(crate) embedded_png_count: usize,
    pub(crate) embedded_png_dimensions: Option<(u32, u32)>,
    pub(crate) embedded_png_bytes: usize,
    pub(crate) preview_jpeg_count: usize,
    pub(crate) preview_jpeg_bytes: u64,
    pub(crate) losses: Vec<LossNote>,
}

/// Inspects a single `BL` block for inner `QuickLZ` streams, embedded PNG
/// images (`0x00C2`), and MIME-tagged preview cache JPEGs (`0x0112`).
pub(crate) fn inspect_bl_block(
    ctx: &DecodeContext<'_>,
    offset: u64,
    kind: u16,
    block: &[u8],
    stats: &mut PayloadStats,
) -> Result<(), CodecError> {
    if let Some(slice) = inner_qlz_slice(block) {
        if let Some(next_count) = stats.inner_qlz_count.checked_add(1) {
            stats.inner_qlz_count = next_count;
        }
        match ctx.run_part(|| {
            quicklz::decompress_level1(ctx, slice, MAX_QLZ_CHUNK_BYTES).map_err(|err| match err {
                quicklz::QlzError::Context(ce) => ce,
                other => CodecError::malformed(other),
            })
        })? {
            Ok(_) => {
                if let Some(next_ok) = stats.inner_qlz_ok_count.checked_add(1) {
                    stats.inner_qlz_ok_count = next_ok;
                }
            }
            Err(err) => {
                stats
                    .losses
                    .push(PlnLossCode::CompressionUnreadable.note(format!(
                        "inner QuickLZ stream in BL kind 0x{kind:04x} at offset 0x{offset:x} failed: {err}"
                    )));
            }
        }
    }

    if kind == KIND_EMBEDDED_PNG {
        match find_embedded_png(block) {
            Some(png) => {
                if let Some(next_count) = stats.embedded_png_count.checked_add(1) {
                    stats.embedded_png_count = next_count;
                }
                if let Some(next_bytes) = stats.embedded_png_bytes.checked_add(png.len) {
                    stats.embedded_png_bytes = next_bytes;
                }
                if stats.embedded_png_dimensions.is_none() {
                    stats.embedded_png_dimensions = png.dimensions;
                }
            }
            None => {
                stats
                    .losses
                    .push(PlnLossCode::PreviewUnreadable.note(format!(
                        "BL kind 0x{kind:04x} at offset 0x{offset:x} did not contain a valid embedded PNG"
                    )));
            }
        }
    }

    if kind == KIND_PREVIEW_CACHE {
        let (count, bytes_sum) = scan_preview_cache_jpegs(block);
        if let Some(next_count) = stats.preview_jpeg_count.checked_add(count) {
            stats.preview_jpeg_count = next_count;
        }
        if let Some(next_bytes) = stats.preview_jpeg_bytes.checked_add(bytes_sum) {
            stats.preview_jpeg_bytes = next_bytes;
        }
    }
    Ok(())
}

fn inner_qlz_slice(block: &[u8]) -> Option<&[u8]> {
    if block.len() < 46 {
        return None;
    }
    let flag = *block.get(37)?;
    if !matches!(flag, 0x44..=0x47) {
        return None;
    }
    let hdr_c = usize::from(View::u16_le_at(block, 27)?);
    let hdr_d = View::u32_le_at(block, 29)?;
    let tail = block.get(37..)?;
    let parsed = quicklz::parse_header(tail).ok()?;
    if parsed.level == 1
        && parsed.compressed_size == hdr_c
        && u64_from_index(parsed.decompressed_size) == u64::from(hdr_d)
    {
        tail.get(..parsed.compressed_size)
    } else {
        None
    }
}

struct EmbeddedPngInfo {
    len: usize,
    dimensions: Option<(u32, u32)>,
}

fn find_embedded_png(block: &[u8]) -> Option<EmbeddedPngInfo> {
    let pos = block
        .windows(PNG_MAGIC.len())
        .position(|w| w == PNG_MAGIC)?;
    let png = block.get(pos..)?;
    if png.len() < 33 {
        return None;
    }
    let declared_len = match pos.checked_sub(4) {
        Some(off) => index_from_u32(View::u32_le_at(block, off)?),
        None => png.len(),
    };
    let bounded = if declared_len >= 33 && declared_len <= png.len() {
        png.get(..declared_len)?
    } else {
        png
    };
    if !bounded.windows(PNG_IEND.len()).any(|w| w == PNG_IEND) {
        return None;
    }
    let dimensions = if bounded.get(12..16) == Some(b"IHDR") {
        let w = View::u32_be_at(bounded, 16)?;
        let h = View::u32_be_at(bounded, 20)?;
        Some((w, h))
    } else {
        None
    };
    Some(EmbeddedPngInfo {
        len: bounded.len(),
        dimensions,
    })
}

fn scan_preview_cache_jpegs(block: &[u8]) -> (usize, u64) {
    let mut count = 0_usize;
    let mut total_bytes = 0_u64;
    let mut cursor = 0_usize;
    while count < MAX_PREVIEW_CACHE_JPEGS {
        let Some(hay) = block.get(cursor..) else {
            break;
        };
        let Some(rel) = hay.windows(MIME_JPEG.len()).position(|w| w == MIME_JPEG) else {
            break;
        };
        let Some(len_off) = cursor
            .checked_add(rel)
            .and_then(|pos| pos.checked_add(MIME_JPEG.len()))
        else {
            break;
        };
        let Some(jpeg_len_u32) = View::u32_le_at(block, len_off) else {
            break;
        };
        let jpeg_len = index_from_u32(jpeg_len_u32);
        let Some(data_start) = len_off.checked_add(4) else {
            break;
        };
        let Some(data_end) = data_start.checked_add(jpeg_len) else {
            break;
        };
        if let Some(jpeg) = block.get(data_start..data_end) {
            if jpeg.starts_with(&JPEG_MAGIC) {
                let Some(next_count) = count.checked_add(1) else {
                    break;
                };
                count = next_count;
                if let Some(next_total) = total_bytes.checked_add(u64_from_index(jpeg_len)) {
                    total_bytes = next_total;
                }
                cursor = data_end;
                continue;
            }
        }
        cursor = data_start;
    }
    (count, total_bytes)
}
