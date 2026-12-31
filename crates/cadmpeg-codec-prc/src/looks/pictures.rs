// SPDX-License-Identifier: Apache-2.0
//! Validation, resource bounds, and embedding for PRC picture entries (`703`).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_container::compression::inflate_zlib_exact_owned;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, ExpandSpec, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::{Asset, AssetId, JPEG_MAGIC, PNG_MAGIC};
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::PrcLossCode;
use crate::model::globals::Picture;

/// `EPRCPictureDataFormat` values.
const FORMAT_PNG: u32 = 0;
const FORMAT_JPEG: u32 = 1;
const FORMAT_RGB_BYTE: u32 = 2;
const FORMAT_RGBA_BYTE: u32 = 3;
const FORMAT_GREY_BYTE: u32 = 4;
const FORMAT_GREYA_BYTE: u32 = 5;

/// Maximum single picture width or height in pixels.
// resource-cap: MAX_PICTURE_DIMENSION = 1
const MAX_PICTURE_DIMENSION: u32 = 8192;

/// Maximum byte size of a single stored or decoded picture payload.
// resource-cap: MAX_PICTURE_BYTES = 1
const MAX_PICTURE_BYTES: usize = 32 * 1024 * 1024;

/// Maximum cumulative picture bytes retained per PRC stream.
// resource-cap: MAX_TOTAL_PICTURE_BYTES = 1
const MAX_TOTAL_PICTURE_BYTES: usize = 128 * 1024 * 1024;

/// Maximum number of picture entries admitted per file structure.
// resource-cap: MAX_PICTURES_PER_FS = 1
pub(super) const MAX_PICTURES_PER_FS: usize = 4096;

/// Maximum DEFLATE expansion ratio accepted for raw pixel payloads.
// resource-cap: MAX_RAW_INFLATE_RATIO = 1
const MAX_RAW_INFLATE_RATIO: usize = 1032;

/// Human-readable label for a PRC picture format code.
const fn picture_format_name(format: u32) -> &'static str {
    match format {
        FORMAT_PNG => "PNG",
        FORMAT_JPEG => "JPEG",
        FORMAT_RGB_BYTE => "RGB",
        FORMAT_RGBA_BYTE => "RGBA",
        FORMAT_GREY_BYTE => "GREY",
        FORMAT_GREYA_BYTE => "GREYA",
        _ => "unknown",
    }
}

/// Reads and checks a PNG header and chunk framing without decoding pixel data.
/// Returns `(width, height, channels)` when valid.
fn validate_png(data: &[u8]) -> Result<(u32, u32, u8), String> {
    if data.len() < 33 || !data.starts_with(&PNG_MAGIC) {
        return Err("missing or truncated PNG signature".to_owned());
    }
    let ihdr_len = read_u32_be(data, 8)?;
    if ihdr_len != 13 || data.get(12..16) != Some(b"IHDR".as_slice()) {
        return Err("invalid PNG IHDR chunk".to_owned());
    }
    let width = read_u32_be(data, 16)?;
    let height = read_u32_be(data, 20)?;
    let bit_depth = *data
        .get(24)
        .ok_or_else(|| "truncated PNG IHDR".to_owned())?;
    let color_type = *data
        .get(25)
        .ok_or_else(|| "truncated PNG IHDR".to_owned())?;
    if width == 0 || height == 0 || width > MAX_PICTURE_DIMENSION || height > MAX_PICTURE_DIMENSION
    {
        return Err(format!("PNG dimensions {width}x{height} out of bounds"));
    }
    let channels = match (color_type, bit_depth) {
        (0, 1 | 2 | 4 | 8 | 16) => 1,
        (2, 8 | 16) => 3,
        (3, 1 | 2 | 4 | 8) => 4,
        (4, 8 | 16) => 2,
        (6, 8 | 16) => 4,
        _ => {
            return Err(format!(
                "unsupported PNG color type {color_type} bit depth {bit_depth}"
            ));
        }
    };
    let bytes_per_sample = if bit_depth == 16 { 2usize } else { 1usize };
    let decoded_bytes = usize::try_from(width)
        .ok()
        .and_then(|w| w.checked_mul(usize::try_from(height).ok()?))
        .and_then(|px| px.checked_mul(usize::from(channels)))
        .and_then(|s| s.checked_mul(bytes_per_sample))
        .ok_or_else(|| "PNG decoded size overflows".to_owned())?;
    if decoded_bytes > MAX_PICTURE_BYTES {
        return Err(format!(
            "PNG decoded size {decoded_bytes} exceeds limit {MAX_PICTURE_BYTES}",
        ));
    }

    // Walk chunk lengths and require a terminating IEND chunk.
    let mut pos: usize = 8;
    let mut saw_iend = false;
    let mut saw_idat = false;
    while pos < data.len() {
        let len_u32 = read_u32_be(data, pos)?;
        let len = usize::try_from(len_u32).map_err(|_| "PNG chunk length overflows".to_owned())?;
        let tag = data
            .get(
                pos.checked_add(4).ok_or("PNG offset overflow")?
                    ..pos.checked_add(8).ok_or("PNG offset overflow")?,
            )
            .ok_or_else(|| "truncated PNG chunk tag".to_owned())?;
        let next = pos
            .checked_add(12)
            .and_then(|v| v.checked_add(len))
            .ok_or_else(|| "PNG chunk offset overflows".to_owned())?;
        if next > data.len() {
            return Err("truncated PNG chunk body".to_owned());
        }
        if tag == b"IDAT" {
            saw_idat = true;
        }
        pos = next;
        if tag == b"IEND" {
            saw_iend = true;
            break;
        }
    }
    if !saw_idat || !saw_iend {
        return Err("PNG missing IDAT or IEND chunk".to_owned());
    }
    Ok((width, height, channels))
}

/// Walks JPEG marker segments and validates the SOF frame header.
/// Returns `(width, height, components)` when valid.
fn validate_jpeg(data: &[u8]) -> Result<(u32, u32, u8), String> {
    if data.len() < 4 || !data.starts_with(&JPEG_MAGIC) {
        return Err("missing or truncated JPEG signature".to_owned());
    }
    let mut pos: usize = 2;
    let mut dims: Option<(u32, u32, u8)> = None;
    let mut saw_sos = false;
    while let Some(next_pos) = pos.checked_add(1) {
        let Some(&b0) = data.get(pos) else {
            break;
        };
        if b0 != 0xFF {
            return Err("invalid JPEG marker alignment".to_owned());
        }
        let Some(&marker) = data.get(next_pos) else {
            return Err("truncated JPEG marker".to_owned());
        };
        if marker == 0xFF {
            pos = next_pos;
            continue;
        }
        if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            pos = pos.checked_add(2).ok_or("JPEG offset overflow")?;
            continue;
        }
        if marker == 0xD9 {
            break;
        }
        let len_pos = pos.checked_add(2).ok_or("JPEG offset overflow")?;
        let seg_len = usize::from(read_u16_be(data, len_pos)?);
        if seg_len < 2 {
            return Err("invalid JPEG segment length".to_owned());
        }
        let seg_end = len_pos
            .checked_add(seg_len)
            .ok_or("JPEG segment offset overflow")?;
        if seg_end > data.len() {
            return Err("truncated JPEG segment".to_owned());
        }
        if (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
            if seg_len < 8 {
                return Err("truncated JPEG SOF segment".to_owned());
            }
            let height = u32::from(read_u16_be(
                data,
                len_pos.checked_add(3).ok_or("JPEG offset overflow")?,
            )?);
            let width = u32::from(read_u16_be(
                data,
                len_pos.checked_add(5).ok_or("JPEG offset overflow")?,
            )?);
            let components = *data
                .get(len_pos.checked_add(7).ok_or("JPEG offset overflow")?)
                .ok_or("truncated JPEG SOF")?;
            if width == 0
                || height == 0
                || width > MAX_PICTURE_DIMENSION
                || height > MAX_PICTURE_DIMENSION
            {
                return Err(format!("JPEG dimensions {width}x{height} out of bounds"));
            }
            if !matches!(components, 1 | 3 | 4) {
                return Err(format!("unsupported JPEG component count {components}"));
            }
            let decoded_bytes = usize::try_from(width)
                .ok()
                .and_then(|w| w.checked_mul(usize::try_from(height).ok()?))
                .and_then(|px| px.checked_mul(usize::from(components)))
                .ok_or_else(|| "JPEG decoded size overflows".to_owned())?;
            if decoded_bytes > MAX_PICTURE_BYTES {
                return Err(format!(
                    "JPEG decoded size {decoded_bytes} exceeds limit {MAX_PICTURE_BYTES}",
                ));
            }
            dims = Some((width, height, components));
        }
        if marker == 0xDA {
            saw_sos = true;
            break;
        }
        pos = seg_end;
    }
    let Some((width, height, components)) = dims else {
        return Err("JPEG missing SOF frame header".to_owned());
    };
    if !saw_sos {
        return Err("JPEG missing SOS scan header".to_owned());
    }
    Ok((width, height, components))
}

/// Inputs for validating and embedding one PRC `Picture` (`703`).
pub(super) struct PictureRequest<'a> {
    pub(super) stream_view: View<'a>,
    /// Offset added to each entry in `uncompressed_files` to convert it from
    /// `FileStructureHeader`-relative to `stream_view.start()`-relative.
    pub(super) base_offset: usize,
    pub(super) uncompressed_files: &'a [(usize, u32)],
    pub(super) picture: &'a Picture,
    pub(super) asset_id: AssetId,
    pub(super) label: &'a str,
}

/// Validates and embeds one PRC `Picture` (`703`) from `req.stream_view`.
/// PNG and JPEG payloads are handed over byte-for-byte after header validation.
/// Raw pixel formats (`2`–`5`) are validated as DEFLATE-compressed or raw
/// bottom-first bytes, flipped top-first, and wrapped in a lossless PNG.
/// A broken or oversized picture records a loss note and returns `Ok(None)`.
pub(super) fn check_and_embed_picture(
    ctx: &DecodeContext<'_>,
    req: &PictureRequest<'_>,
    total_bytes: &mut usize,
    losses: &mut Vec<LossNote>,
) -> Result<Option<Asset>, CodecError> {
    let stream_view = req.stream_view;
    let uncompressed_files = req.uncompressed_files;
    let picture = req.picture;
    let asset_id = req.asset_id.clone();
    let label = req.label;
    let fmt = picture.format;
    if picture.biased_uncompressed_file_index == 0 {
        losses.push(PrcLossCode::PictureUnreadable.note(format!(
            "{label} references uncompressed file index 0 (none)"
        )));
        return Ok(None);
    }
    let Some(file_idx) = picture
        .biased_uncompressed_file_index
        .checked_sub(1)
        .and_then(|v| usize::try_from(v).ok())
    else {
        losses.push(
            PrcLossCode::PictureUnreadable
                .note(format!("{label} uncompressed file index overflows")),
        );
        return Ok(None);
    };
    let Some(&(offset, size)) = uncompressed_files.get(file_idx) else {
        losses.push(PrcLossCode::PictureUnreadable.note(format!(
            "{label} references missing uncompressed file index {file_idx}"
        )));
        return Ok(None);
    };
    let Ok(size_usize) = usize::try_from(size) else {
        losses.push(
            PrcLossCode::PictureLimitExceeded.note(format!("{label} payload size overflows")),
        );
        return Ok(None);
    };
    if size_usize == 0 || size_usize > MAX_PICTURE_BYTES {
        losses.push(PrcLossCode::PictureLimitExceeded.note(format!(
            "{label} payload size {size_usize} exceeds limit {MAX_PICTURE_BYTES}",
        )));
        return Ok(None);
    }
    let Some(abs_offset) = req.base_offset.checked_add(offset) else {
        losses.push(PrcLossCode::PictureUnreadable.note(format!(
            "{label} byte offset {}+{offset} overflows",
            req.base_offset
        )));
        return Ok(None);
    };
    let Some(end) = abs_offset.checked_add(size_usize) else {
        losses.push(PrcLossCode::PictureUnreadable.note(format!(
            "{label} byte range {abs_offset}+{size_usize} overflows"
        )));
        return Ok(None);
    };
    let Some(block_view) = crate::prc::relative_child(stream_view, abs_offset, end) else {
        losses.push(PrcLossCode::PictureUnreadable.note(format!(
            "{label} byte range {abs_offset}..{end} lies outside the PRC stream"
        )));
        return Ok(None);
    };
    let raw_block = block_view.window();

    let (bytes_to_embed, media_type) = match fmt {
        FORMAT_PNG => match validate_png(raw_block) {
            Ok(_) => (raw_block.to_vec(), "image/png"),
            Err(reason) => {
                losses.push(
                    PrcLossCode::PictureUnreadable
                        .note(format!("{label} invalid PNG payload: {reason}")),
                );
                return Ok(None);
            }
        },
        FORMAT_JPEG => match validate_jpeg(raw_block) {
            Ok(_) => (raw_block.to_vec(), "image/jpeg"),
            Err(reason) => {
                losses.push(
                    PrcLossCode::PictureUnreadable
                        .note(format!("{label} invalid JPEG payload: {reason}")),
                );
                return Ok(None);
            }
        },
        FORMAT_RGB_BYTE | FORMAT_RGBA_BYTE | FORMAT_GREY_BYTE | FORMAT_GREYA_BYTE => {
            let channels: u8 = match fmt {
                FORMAT_RGB_BYTE => 3,
                FORMAT_RGBA_BYTE => 4,
                FORMAT_GREY_BYTE => 1,
                _ => 2,
            };
            let w = picture.pixel_width;
            let h = picture.pixel_height;
            if w == 0 || h == 0 {
                losses.push(PrcLossCode::PictureUnreadable.note(format!(
                    "{label} raw {} picture states no size",
                    picture_format_name(fmt)
                )));
                return Ok(None);
            }
            if w > MAX_PICTURE_DIMENSION || h > MAX_PICTURE_DIMENSION {
                losses.push(PrcLossCode::PictureLimitExceeded.note(format!(
                    "{label} raw {} dimensions {w}x{h} pass the limit",
                    picture_format_name(fmt)
                )));
                return Ok(None);
            }
            let Some(expected) = usize::try_from(w)
                .ok()
                .and_then(|wu| wu.checked_mul(usize::try_from(h).ok()?))
                .and_then(|px| px.checked_mul(usize::from(channels)))
            else {
                losses.push(
                    PrcLossCode::PictureLimitExceeded
                        .note(format!("{label} raw pixel byte count overflows")),
                );
                return Ok(None);
            };
            if expected == 0 || expected > MAX_PICTURE_BYTES {
                losses.push(PrcLossCode::PictureLimitExceeded.note(format!(
                    "{label} raw pixel byte count {expected} exceeds limit {MAX_PICTURE_BYTES}",
                )));
                return Ok(None);
            }
            let max_from_ratio = raw_block.len().checked_mul(MAX_RAW_INFLATE_RATIO);
            let pixels = if max_from_ratio.is_some_and(|cap| expected <= cap) {
                match inflate_zlib_exact_owned(
                    ctx,
                    block_view,
                    ExpandSpec::Exact(u64_from_index(expected)),
                ) {
                    Ok(buf) => buf,
                    Err(_) if raw_block.len() == expected => raw_block.to_vec(),
                    Err(err) => {
                        losses.push(PrcLossCode::PictureUnreadable.note(format!(
                            "{label} raw {} payload failed inflate ({err:?}) and length {} != {expected}",
                            picture_format_name(fmt),
                            raw_block.len()
                        )));
                        return Ok(None);
                    }
                }
            } else if raw_block.len() == expected {
                raw_block.to_vec()
            } else {
                losses.push(PrcLossCode::PictureLimitExceeded.note(format!(
                    "{label} raw {} expansion ratio exceeds {MAX_RAW_INFLATE_RATIO}",
                    picture_format_name(fmt)
                )));
                return Ok(None);
            };
            let png = encode_raw_bottom_first_as_png(w, h, channels, &pixels);
            let Some(png) = png else {
                losses.push(PrcLossCode::PictureUnreadable.note(format!(
                    "{label} raw {} pixel buffer could not be wrapped as PNG",
                    picture_format_name(fmt)
                )));
                return Ok(None);
            };
            (png, "image/png")
        }
        other => {
            losses.push(PrcLossCode::PictureFormatUnsupported.note(format!(
                "{label} uses unsupported PRC picture format {other}"
            )));
            return Ok(None);
        }
    };

    let Some(new_total) = total_bytes.checked_add(bytes_to_embed.len()) else {
        losses.push(
            PrcLossCode::PictureLimitExceeded
                .note(format!("{label} total retained picture bytes overflow")),
        );
        return Ok(None);
    };
    if new_total > MAX_TOTAL_PICTURE_BYTES {
        losses.push(PrcLossCode::PictureLimitExceeded.note(format!(
            "{label} exceeds cumulative picture limit {MAX_TOTAL_PICTURE_BYTES}",
        )));
        return Ok(None);
    }

    let name = if picture.base.name.trim().is_empty() {
        None
    } else {
        Some(picture.base.name.as_str())
    };
    let Some(asset) = Asset::embed(
        ctx,
        "retain PRC picture asset",
        asset_id,
        name,
        Some(media_type),
        &bytes_to_embed,
    )?
    else {
        return Ok(None);
    };
    *total_bytes = new_total;
    Ok(Some(asset))
}

/// Encodes bottom-first 8-bit raw pixels (`1` = grey, `2` = grey+alpha,
/// `3` = RGB, `4` = RGBA) into a lossless top-first PNG.
fn encode_raw_bottom_first_as_png(
    width: u32,
    height: u32,
    channels: u8,
    pixels: &[u8],
) -> Option<Vec<u8>> {
    let color_type: u8 = match channels {
        1 => 0,
        2 => 4,
        3 => 2,
        4 => 6,
        _ => return None,
    };
    let w = usize::try_from(width).ok()?;
    let h = usize::try_from(height).ok()?;
    let row_bytes = w.checked_mul(usize::from(channels))?;
    if pixels.len() != row_bytes.checked_mul(h)? {
        return None;
    }
    let filtered_len = h.checked_mul(row_bytes.checked_add(1)?)?;
    let mut scanlines = Vec::with_capacity(filtered_len);
    for row in (0..h).rev() {
        let start = row.checked_mul(row_bytes)?;
        let end = start.checked_add(row_bytes)?;
        scanlines.push(0u8);
        scanlines.extend_from_slice(pixels.get(start..end)?);
    }

    let zlib_data = wrap_zlib_stored(&scanlines)?;
    let mut out = Vec::with_capacity(zlib_data.len().checked_add(64)?);
    out.extend_from_slice(&PNG_MAGIC);

    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = color_type;
    push_png_chunk(&mut out, *b"IHDR", &ihdr)?;
    push_png_chunk(&mut out, *b"IDAT", &zlib_data)?;
    push_png_chunk(&mut out, *b"IEND", &[])?;
    Some(out)
}

fn push_png_chunk(out: &mut Vec<u8>, tag: [u8; 4], data: &[u8]) -> Option<()> {
    let len = u32::try_from(data.len()).ok()?;
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&tag);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc32(tag.iter().chain(data)).to_be_bytes());
    Some(())
}

/// A zlib stream of uncompressed DEFLATE blocks.
fn wrap_zlib_stored(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![0x78, 0x01];
    let mut blocks = data.chunks(usize::from(u16::MAX)).peekable();
    while let Some(block) = blocks.next() {
        let len = u16::try_from(block.len()).ok()?;
        out.push(u8::from(blocks.peek().is_none()));
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(block);
    }
    out.extend_from_slice(&adler32(data)?.to_be_bytes());
    Some(out)
}

fn adler32(data: &[u8]) -> Option<u32> {
    const MODULUS: u32 = 65_521;
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = a.checked_add(u32::from(byte))? % MODULUS;
        b = b.checked_add(a)? % MODULUS;
    }
    Some(b << 16 | a)
}

/// The CRC-32 that PNG chunks carry.
fn crc32<'a>(bytes: impl Iterator<Item = &'a u8>) -> u32 {
    !bytes.fold(u32::MAX, |crc, &byte| {
        (0..8).fold(crc ^ u32::from(byte), |crc, _| {
            let shifted = crc >> 1;
            if crc & 1 == 1 {
                shifted ^ 0xEDB8_8320
            } else {
                shifted
            }
        })
    })
}

fn read_u16_be(data: &[u8], pos: usize) -> Result<u16, String> {
    View::u16_be_at(data, pos).ok_or_else(|| "truncated u16".to_owned())
}

fn read_u32_be(data: &[u8], pos: usize) -> Result<u32, String> {
    View::u32_be_at(data, pos).ok_or_else(|| "truncated u32".to_owned())
}
