// SPDX-License-Identifier: Apache-2.0
//! Bounded PNG preview extraction from the Revit `RevitPreview4.0` stream.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::{Asset, AssetContent, AssetData, AssetId};
use cadmpeg_ir::CadIr;

// resource-cap: MAX_PREVIEW_BYTES = 2
pub(crate) const MAX_PREVIEW_BYTES: u64 = 4 * 1024 * 1024;

// resource-cap: MAX_PNG_CHUNKS = 2
const MAX_PNG_CHUNKS: usize = 4096;

const REVIT_ARCHIVE_MAGIC: u32 = 0x0522_1962;
use cadmpeg_ir::assets::PNG_MAGIC as PNG_SIGNATURE;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreviewImage<'a> {
    pub(crate) png_bytes: &'a [u8],
    pub(crate) width: u32,
    pub(crate) height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PreviewError {
    InvalidHeader,
    MissingPng,
    InvalidPng(&'static str),
}

pub(crate) fn extract(stream: View<'_>) -> Result<PreviewImage<'_>, PreviewError> {
    let bytes = stream.window();
    let mut header = stream;
    let Some(magic) = header.u32_le() else {
        return Err(PreviewError::InvalidHeader);
    };
    if magic != REVIT_ARCHIVE_MAGIC {
        return Err(PreviewError::InvalidHeader);
    }

    let png_offset = bytes
        .windows(PNG_SIGNATURE.len())
        .position(|window| window == PNG_SIGNATURE)
        .ok_or(PreviewError::MissingPng)?;

    let declared_len = png_offset
        .checked_sub(4)
        .and_then(|at| View::u32_le_at(bytes, at))
        .and_then(|len| usize::try_from(len).ok());

    let png_start = stream
        .start()
        .checked_add(png_offset)
        .ok_or(PreviewError::MissingPng)?;
    let png_view = stream
        .child(png_start, stream.end())
        .ok_or(PreviewError::MissingPng)?;
    let (png_end, width, height) = parse_png_extent(png_view)?;

    if let Some(expected_len) = declared_len {
        if expected_len != png_end {
            return Err(PreviewError::InvalidPng(
                "Revit preview length prefix disagrees with PNG IEND extent",
            ));
        }
    }

    let png_bytes = bytes
        .get(
            png_offset
                ..png_offset
                    .checked_add(png_end)
                    .ok_or(PreviewError::InvalidPng("PNG extent overflow"))?,
        )
        .ok_or(PreviewError::InvalidPng("PNG slice out of bounds"))?;
    Ok(PreviewImage {
        png_bytes,
        width,
        height,
    })
}

fn parse_png_extent(mut cursor: View<'_>) -> Result<(usize, u32, u32), PreviewError> {
    let Some(sig) = cursor.take(PNG_SIGNATURE.len()) else {
        return Err(PreviewError::InvalidPng("truncated PNG signature"));
    };
    if sig != PNG_SIGNATURE {
        return Err(PreviewError::InvalidPng("invalid PNG signature"));
    }

    let mut width = 0_u32;
    let mut height = 0_u32;
    let mut saw_ihdr = false;

    for _ in 0..MAX_PNG_CHUNKS {
        let Some(chunk_len) = cursor.u32_be() else {
            return Err(PreviewError::InvalidPng("truncated PNG chunk length"));
        };
        let Some(chunk_type) = cursor.array::<4>() else {
            return Err(PreviewError::InvalidPng("truncated PNG chunk type"));
        };
        let len_usize = usize::try_from(chunk_len)
            .map_err(|_| PreviewError::InvalidPng("PNG chunk length overflow"))?;
        let Some(chunk_data) = cursor.take(len_usize) else {
            return Err(PreviewError::InvalidPng("truncated PNG chunk data"));
        };
        if cursor.skip(4).is_none() {
            return Err(PreviewError::InvalidPng("truncated PNG chunk CRC"));
        }

        if !saw_ihdr {
            if &chunk_type != b"IHDR" || chunk_data.len() != 13 {
                return Err(PreviewError::InvalidPng("PNG must begin with 13-byte IHDR"));
            }
            let mut ihdr = View::over_retained(chunk_data);
            width = ihdr
                .u32_be()
                .ok_or(PreviewError::InvalidPng("truncated IHDR width"))?;
            height = ihdr
                .u32_be()
                .ok_or(PreviewError::InvalidPng("truncated IHDR height"))?;
            if width == 0 || height == 0 {
                return Err(PreviewError::InvalidPng("PNG dimensions must be non-zero"));
            }
            saw_ihdr = true;
        } else if &chunk_type == b"IEND" {
            if len_usize != 0 {
                return Err(PreviewError::InvalidPng("PNG IEND chunk must be empty"));
            }
            return Ok((cursor.read_len(), width, height));
        }
    }

    Err(PreviewError::InvalidPng(
        "PNG chunk count exceeds admission cap before IEND",
    ))
}

pub(crate) fn attach_asset(
    ctx: &DecodeContext<'_>,
    preview: &PreviewImage<'_>,
    ir: &mut CadIr,
) -> Result<Result<(), String>, CodecError> {
    let length = u64_from_index(preview.png_bytes.len());
    if let Err(limit) = ctx.admit_optional(length, 1, "admit Revit preview asset") {
        return Ok(Err(format!(
            "the {} budget cannot hold the Revit preview image",
            limit.dimension.as_str()
        )));
    }
    let data = AssetData::new(preview.png_bytes.to_vec())
        .ok_or_else(|| CodecError::Malformed("asset data must not be empty".into()))?;
    let asset = Asset::try_new(
        AssetId::compose(
            &cadmpeg_ir::identity_namespace!("rvt", "document", "asset"),
            cadmpeg_ir::identity_key!("preview"),
        ),
        Some("document preview".into()),
        Some("image/png".into()),
        AssetContent::Embedded { data },
        None,
    )
    .map_err(CodecError::Malformed)?;
    ir.model.assets.push(asset);
    Ok(Ok(()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{build_revit_preview_stream, minimal_png};

    #[test]
    fn extracts_valid_png_preview_and_dimensions() {
        let png = minimal_png(16, 12);
        let stream = build_revit_preview_stream(&png);
        let preview = extract(View::over_retained(&stream)).expect("preview extracts");
        assert_eq!(preview.width, 16);
        assert_eq!(preview.height, 12);
        assert_eq!(preview.png_bytes, png.as_slice());
    }

    #[test]
    fn rejects_wrong_magic_and_mismatched_length() {
        let png = minimal_png(8, 8);
        let mut bad_magic = build_revit_preview_stream(&png);
        bad_magic[0] = 0x00;
        assert_eq!(
            extract(View::over_retained(&bad_magic)),
            Err(PreviewError::InvalidHeader)
        );

        let mut bad_len = build_revit_preview_stream(&png);
        let pos = bad_len
            .windows(PNG_SIGNATURE.len())
            .position(|window| window == PNG_SIGNATURE)
            .unwrap();
        let wrong = u32::try_from(png.len() + 4).unwrap().to_le_bytes();
        bad_len[pos - 4..pos].copy_from_slice(&wrong);
        assert!(matches!(
            extract(View::over_retained(&bad_len)),
            Err(PreviewError::InvalidPng(_))
        ));
    }
}
