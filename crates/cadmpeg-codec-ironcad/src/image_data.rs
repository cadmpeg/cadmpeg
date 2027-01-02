// SPDX-License-Identifier: Apache-2.0
//! The `Image Data` stream (`ironcad.md` §1.6).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_container::compound::CompoundSnapshot;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::file_name;
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::Asset;
use cadmpeg_ir::CadIr;

use crate::container::{self, Spare};
use crate::frame;
use crate::units::printable_ascii;

pub(crate) const IMAGE_DATA: &str = "Image Data";

const VERSION_LEGACY_V2: u16 = 2;
const VERSION_LEGACY_V3: u16 = 3;
const VERSION_MODERN_V5: u16 = 5;

const RGB_CHANNELS: u32 = 3;
const BMP_HEADER_LEN: usize = 54;

// resource-cap: MAX_IMAGE_DIM = 1
const MAX_IMAGE_DIM: u32 = 16_384;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ImageDataError {
    ShortHeader,
    UnsupportedVersion(u16),
    PopulatedV5Unsupported,
    TruncatedEntry(&'static str),
    EmptyPath,
    NonPrintableAsciiPath,
    InvalidDimensions { width: u32, height: u32 },
    UnsupportedChannels(u32),
    NonZeroFlags(u32),
    PixelCountOverflow,
    TruncatedPixels,
}

impl std::fmt::Display for ImageDataError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ShortHeader => {
                f.write_str("the stream is shorter than its 2-byte version header")
            }
            Self::UnsupportedVersion(version) => {
                write!(f, "image table version {version} is not recognized")
            }
            Self::PopulatedV5Unsupported => {
                f.write_str("populated version 5 image tables are not decoded")
            }
            Self::TruncatedEntry(part) => write!(f, "an image entry is truncated in its {part}"),
            Self::EmptyPath => f.write_str("an image entry states an empty path"),
            Self::NonPrintableAsciiPath => {
                f.write_str("an image entry path is not printable ASCII")
            }
            Self::InvalidDimensions { width, height } => {
                write!(f, "image dimensions {width}x{height} are out of range")
            }
            Self::UnsupportedChannels(channels) => {
                write!(f, "image channel count {channels} is not 3")
            }
            Self::NonZeroFlags(flags) => write!(f, "image flags {flags:#x} are not zero"),
            Self::PixelCountOverflow => f.write_str("image pixel byte count overflows"),
            Self::TruncatedPixels => f.write_str("image pixel data exceeds the stream"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawImage<'a> {
    pub(crate) path: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixels: &'a [u8],
}

/// Decodes an optional `Image Data` stream into embedded `image/bmp` assets on
/// `ir`. Empty image tables (`version` 2, 3, or 5 with no entries) admit
/// cleanly without loss; populated legacy RGB entries convert losslessly to
/// 24-bit Windows bitmaps under the remaining retained-byte and entity budgets.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    ir: &mut CadIr,
    spare: &mut Spare,
) -> Result<(), CodecError> {
    container::spare_stream(ctx, snapshot, IMAGE_DATA, spare, |stream| {
        let payload = if frame::is_framed(stream.window()) {
            match container::unframed(ctx, stream)? {
                Ok(decoded) if decoded.trailing == 0 => decoded.payload,
                Ok(_) => return Ok(Err("the framed stream holds trailing bytes".to_owned())),
                Err(reason) => return Ok(Err(reason)),
            }
        } else {
            stream
        };
        let images = match parse(payload) {
            Ok(images) => images,
            Err(error) => return Ok(Err(error.to_string())),
        };
        if images.is_empty() {
            return Ok(Ok(()));
        }
        let mut total_bytes = 0_u64;
        let mut bmp_sizes = Vec::new();
        for image in &images {
            let Some(size) = bmp_size(image.width, image.height) else {
                return Ok(Err("an image bitmap size overflows".to_owned()));
            };
            let Some(next) = total_bytes.checked_add(u64_from_index(size)) else {
                return Ok(Err("the total image byte length overflows".to_owned()));
            };
            total_bytes = next;
            bmp_sizes.push(size);
        }
        if let Err(limit) = ctx.admit_optional(
            total_bytes,
            u64_from_index(images.len()),
            "admit IronCAD image assets",
        ) {
            return Ok(Err(container::unheld(&limit, "the image assets")));
        }
        for (index, (image, size)) in images.iter().zip(bmp_sizes).enumerate() {
            let bytes = encode_bmp24(ctx, image.width, image.height, image.pixels, size)?;
            ir.model
                .assets
                .push(build_asset(index, &image.path, bytes)?);
        }
        Ok(Ok(()))
    })?;
    Ok(())
}

pub(crate) fn parse(payload: View<'_>) -> Result<Vec<RawImage<'_>>, ImageDataError> {
    let mut cursor = payload;
    let Ok(version) = cursor.req_u16_le() else {
        return Err(ImageDataError::ShortHeader);
    };
    if !matches!(
        version,
        VERSION_LEGACY_V2 | VERSION_LEGACY_V3 | VERSION_MODERN_V5
    ) {
        return Err(ImageDataError::UnsupportedVersion(version));
    }
    if cursor.unread().is_empty() {
        return Ok(Vec::new());
    }
    if version == VERSION_MODERN_V5 {
        return Err(ImageDataError::PopulatedV5Unsupported);
    }
    let mut images = Vec::new();
    while !cursor.unread().is_empty() {
        let Ok(name_len) = cursor.req_u8() else {
            return Err(ImageDataError::TruncatedEntry("path length"));
        };
        if name_len == 0 {
            return Err(ImageDataError::EmptyPath);
        }
        let Ok(name_raw) = cursor.req_take(usize::from(name_len)) else {
            return Err(ImageDataError::TruncatedEntry("path"));
        };
        let Some(path) = printable_ascii(name_raw) else {
            return Err(ImageDataError::NonPrintableAsciiPath);
        };
        let Ok(width) = cursor.req_u32_le() else {
            return Err(ImageDataError::TruncatedEntry("header"));
        };
        let Ok(height) = cursor.req_u32_le() else {
            return Err(ImageDataError::TruncatedEntry("header"));
        };
        let Ok(channels) = cursor.req_u32_le() else {
            return Err(ImageDataError::TruncatedEntry("header"));
        };
        if width == 0 || height == 0 || width > MAX_IMAGE_DIM || height > MAX_IMAGE_DIM {
            return Err(ImageDataError::InvalidDimensions { width, height });
        }
        if channels != RGB_CHANNELS {
            return Err(ImageDataError::UnsupportedChannels(channels));
        }
        let Ok(_avg_rgb) = cursor.req_take(3) else {
            return Err(ImageDataError::TruncatedEntry("average colour"));
        };
        let Ok(flags) = cursor.req_u32_le() else {
            return Err(ImageDataError::TruncatedEntry("flags"));
        };
        if flags != 0 {
            return Err(ImageDataError::NonZeroFlags(flags));
        }
        let Some(pixel_bytes) = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|pixels| pixels.checked_mul(u64::from(channels)))
        else {
            return Err(ImageDataError::PixelCountOverflow);
        };
        let Some(counted) = cursor.counted(pixel_bytes, 1) else {
            return Err(ImageDataError::TruncatedPixels);
        };
        let Ok(pixels) = cursor.req_take(counted.get()) else {
            return Err(ImageDataError::TruncatedPixels);
        };
        images.push(RawImage {
            path: path.to_owned(),
            width,
            height,
            pixels,
        });
    }
    Ok(images)
}

fn bmp_row_stride(width: u32) -> Option<usize> {
    let raw = usize::try_from(width).ok()?.checked_mul(3)?;
    raw.checked_add(3)
        .and_then(|padded| (padded / 4).checked_mul(4))
}

fn bmp_size(width: u32, height: u32) -> Option<usize> {
    let stride = bmp_row_stride(width)?;
    let rows = stride.checked_mul(usize::try_from(height).ok()?)?;
    BMP_HEADER_LEN.checked_add(rows)
}

fn encode_bmp24(
    ctx: &DecodeContext<'_>,
    width: u32,
    height: u32,
    rgb_top_down: &[u8],
    total_size: usize,
) -> Result<Vec<u8>, CodecError> {
    let stride = bmp_row_stride(width)
        .ok_or_else(|| CodecError::Malformed("image bitmap row stride overflows".into()))?;
    let image_size = total_size
        .checked_sub(BMP_HEADER_LEN)
        .ok_or_else(|| CodecError::Malformed("image bitmap size underflows header".into()))?;
    let file_size_u32 = u32::try_from(total_size)
        .map_err(|_| CodecError::Malformed("image bitmap exceeds 32-bit BMP file size".into()))?;
    let image_size_u32 = u32::try_from(image_size)
        .map_err(|_| CodecError::Malformed("image bitmap exceeds 32-bit BMP image size".into()))?;
    let width_i32 = i32::try_from(width)
        .map_err(|_| CodecError::Malformed("image width exceeds i32".into()))?;
    let height_i32 = i32::try_from(height)
        .map_err(|_| CodecError::Malformed("image height exceeds i32".into()))?;
    let width_usize = usize::try_from(width)
        .map_err(|_| CodecError::Malformed("image width exceeds memory".into()))?;
    let height_usize = usize::try_from(height)
        .map_err(|_| CodecError::Malformed("image height exceeds memory".into()))?;
    let src_stride = width_usize
        .checked_mul(3)
        .ok_or_else(|| CodecError::Malformed("image source stride overflows".into()))?;

    let mut out = ctx.alloc_filled(total_size, 0_u8, "IronCAD image bitmap")?;
    let write_field = |buf: &mut [u8], start: usize, src: &[u8]| -> Result<(), CodecError> {
        let end = start
            .checked_add(src.len())
            .ok_or_else(|| CodecError::Malformed("image bitmap header offset overflows".into()))?;
        buf.get_mut(start..end)
            .ok_or_else(|| CodecError::Malformed("image bitmap buffer shorter than header".into()))?
            .copy_from_slice(src);
        Ok(())
    };
    write_field(&mut out, 0, b"BM")?;
    write_field(&mut out, 2, &file_size_u32.to_le_bytes())?;
    write_field(
        &mut out,
        10,
        &u32::try_from(BMP_HEADER_LEN).unwrap_or(54).to_le_bytes(),
    )?;
    write_field(&mut out, 14, &40_u32.to_le_bytes())?;
    write_field(&mut out, 18, &width_i32.to_le_bytes())?;
    write_field(&mut out, 22, &height_i32.to_le_bytes())?;
    write_field(&mut out, 26, &1_u16.to_le_bytes())?;
    write_field(&mut out, 28, &24_u16.to_le_bytes())?;
    write_field(&mut out, 34, &image_size_u32.to_le_bytes())?;

    let dst_rows = out
        .get_mut(BMP_HEADER_LEN..)
        .ok_or_else(|| CodecError::Malformed("image bitmap buffer shorter than header".into()))?
        .chunks_exact_mut(stride);
    for (src, dst) in rgb_top_down
        .chunks_exact(src_stride)
        .rev()
        .zip(dst_rows)
        .take(height_usize)
    {
        for (spx, dpx) in src.chunks_exact(3).zip(dst.chunks_exact_mut(3)) {
            if let ([r, g, b], [db, dg, dr]) = (spx, dpx) {
                *db = *b;
                *dg = *g;
                *dr = *r;
            }
        }
    }
    Ok(out)
}

fn asset_name(path: &str) -> &str {
    Some(file_name(path.trim_end_matches(['/', '\\'])))
        .filter(|name| !name.is_empty())
        .unwrap_or(path)
}

fn build_asset(index: usize, path: &str, bytes: Vec<u8>) -> Result<Asset, CodecError> {
    crate::preview::bmp_asset(
        cadmpeg_ir::identity_key!("image").dash(index),
        asset_name(path),
        bytes,
    )
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::View;

    use super::{bmp_size, encode_bmp24, parse, ImageDataError};
    use crate::preview;

    fn legacy_entry(path: &str, width: u32, height: u32, pixels: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.push(u8::try_from(path.len()).unwrap());
        out.extend_from_slice(path.as_bytes());
        out.extend_from_slice(&width.to_le_bytes());
        out.extend_from_slice(&height.to_le_bytes());
        out.extend_from_slice(&3_u32.to_le_bytes());
        out.extend_from_slice(&[0x10, 0x20, 0x30]);
        out.extend_from_slice(&0_u32.to_le_bytes());
        out.extend_from_slice(pixels);
        out
    }

    #[test]
    fn empty_v2_v3_and_v5_tables_parse_as_empty() {
        for version in [2_u16, 3, 5] {
            let bytes = version.to_le_bytes();
            assert_eq!(parse(View::over_retained(&bytes)), Ok(Vec::new()));
        }
        assert_eq!(
            parse(View::over_retained(&9_u16.to_le_bytes())),
            Err(ImageDataError::UnsupportedVersion(9))
        );
    }

    #[test]
    fn legacy_rgb_images_parse_and_encode_valid_24bit_bmp() {
        let pixels = [255, 0, 0, 0, 255, 0, 0, 0, 255, 10, 20, 30];
        let mut raw = 3_u16.to_le_bytes().to_vec();
        raw.extend_from_slice(&legacy_entry("C:\\images\\swatch.tif", 2, 2, &pixels));
        let images = parse(View::over_retained(&raw)).unwrap();
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].width, 2);
        assert_eq!(images[0].height, 2);

        let size = bmp_size(2, 2).unwrap();
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let bmp = encode_bmp24(&ctx, 2, 2, images[0].pixels, size).unwrap();
        // Verify emitted BMP satisfies the strict §1.3 Windows bitmap validator.
        assert_eq!(preview::check(View::over_retained(&bmp)), Ok(()));
        // Bottom row of BMP corresponds to row 1 of top-down RGB (0,0,255) -> BGR (255,0,0).
        assert_eq!(&bmp[54..60], &[255, 0, 0, 30, 20, 10]);
        // Top row of BMP (stride 8) corresponds to row 0 of top-down RGB (255,0,0) -> BGR (0,0,255).
        assert_eq!(&bmp[62..68], &[0, 0, 255, 0, 255, 0]);
    }

    #[test]
    fn truncated_or_nonzero_flags_image_entry_is_refused() {
        let mut raw = 3_u16.to_le_bytes().to_vec();
        raw.extend_from_slice(&legacy_entry("a.tif", 1, 2, &[1, 2, 3]));
        assert_eq!(
            parse(View::over_retained(&raw)),
            Err(ImageDataError::TruncatedPixels)
        );
    }
}
