// SPDX-License-Identifier: Apache-2.0
//! The `Preview` stream: one Windows bitmap file (§1.3).

use cadmpeg_container::compound::CompoundSnapshot;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, ParseError, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::{Asset, AssetContent, AssetData, AssetId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::layout::preview_bitmap_header as header;
use crate::loss::IronCadLossCode;

/// The stream that holds the scene preview.
pub(crate) const PREVIEW: &str = "Preview";

/// Colour-table entries of an 8-bit preview.
const PALETTE_ENTRIES: u64 = 256;

/// Bytes of one colour-table entry.
const PALETTE_ENTRY_LEN: u64 = 4;

/// The first check of §1.3 that a `Preview` stream fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    Truncated,
    Signature,
    FileSize,
    Reserved,
    HeaderSize,
    Width,
    ZeroHeight,
    TopDown,
    Planes,
    BitCount,
    Compression,
    ColoursUsed,
    PixelOffset,
    ImageSize,
    PixelRows,
}

impl Refusal {
    /// The check, as the pending note names it.
    pub(crate) fn check(self) -> &'static str {
        match self {
            Self::Truncated => "the stream is shorter than the 54-byte bitmap header",
            Self::Signature => "the bitmap signature is not `BM`",
            Self::FileSize => "`file_size` differs from the stream length",
            Self::Reserved => "the reserved words are not zero",
            Self::HeaderSize => "`header_size` is not 40",
            Self::Width => "`width` is not greater than 0",
            Self::ZeroHeight => "`height` is 0",
            Self::TopDown => "`height` is negative, so the rows are stored top-down",
            Self::Planes => "`planes` is not 1",
            Self::BitCount => "`bit_count` is not 8 or 24",
            Self::Compression => "`compression` is not 0",
            Self::ColoursUsed => "`colours_used` is not 0",
            Self::PixelOffset => "`pixel_offset` does not follow the colour table",
            Self::ImageSize => "`image_size` differs from the byte length of the pixel rows",
            Self::PixelRows => "the pixel rows do not end at the end of the stream",
        }
    }
}

/// The fields of the 54-byte bitmap header that the checks read.
struct Fields {
    signature: [u8; 2],
    file_size: u32,
    reserved: [u8; 4],
    pixel_offset: u32,
    header_size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bit_count: u16,
    compression: u32,
    image_size: u32,
    colours_used: u32,
}

impl Fields {
    fn read(view: &mut View<'_>) -> Result<Self, ParseError> {
        let signature = [view.req_u8()?, view.req_u8()?];
        let file_size = view.req_u32_le()?;
        let reserved = [
            view.req_u8()?,
            view.req_u8()?,
            view.req_u8()?,
            view.req_u8()?,
        ];
        let pixel_offset = view.req_u32_le()?;
        let header_size = view.req_u32_le()?;
        let width = view.req_i32_le()?;
        let height = view.req_i32_le()?;
        let planes = view.req_u16_le()?;
        let bit_count = view.req_u16_le()?;
        let compression = view.req_u32_le()?;
        let image_size = view.req_u32_le()?;
        let _x_pixels_per_metre = view.req_i32_le()?;
        let _y_pixels_per_metre = view.req_i32_le()?;
        let colours_used = view.req_u32_le()?;
        let _colours_important = view.req_u32_le()?;
        Ok(Self {
            signature,
            file_size,
            reserved,
            pixel_offset,
            header_size,
            width,
            height,
            planes,
            bit_count,
            compression,
            image_size,
            colours_used,
        })
    }
}

/// Checks that `stream` holds one bitmap file of the form of §1.3, from its
/// first byte to its last.
pub(crate) fn check(stream: View<'_>) -> Result<(), Refusal> {
    let length = u64_from_index(stream.remaining());
    let mut view = stream;
    let fields = Fields::read(&mut view).map_err(|_| Refusal::Truncated)?;
    if fields.signature != header::SIGNATURE_VALUE {
        return Err(Refusal::Signature);
    }
    if u64::from(fields.file_size) != length {
        return Err(Refusal::FileSize);
    }
    if fields.reserved != header::RESERVED_VALUE {
        return Err(Refusal::Reserved);
    }
    if fields.header_size != header::HEADER_SIZE_VALUE {
        return Err(Refusal::HeaderSize);
    }
    let width = u64::try_from(fields.width)
        .ok()
        .filter(|width| *width > 0)
        .ok_or(Refusal::Width)?;
    let height = match fields.height {
        0 => return Err(Refusal::ZeroHeight),
        height if height < 0 => return Err(Refusal::TopDown),
        height => u64::from(height.unsigned_abs()),
    };
    if fields.planes != header::PLANES_VALUE {
        return Err(Refusal::Planes);
    }
    let palette = match fields.bit_count {
        8 => PALETTE_ENTRIES,
        24 => 0,
        _ => return Err(Refusal::BitCount),
    };
    if fields.compression != header::COMPRESSION_VALUE {
        return Err(Refusal::Compression);
    }
    if fields.colours_used != header::COLOURS_USED_VALUE {
        return Err(Refusal::ColoursUsed);
    }
    let table_end = palette * PALETTE_ENTRY_LEN + u64_from_index(header::LEN);
    if u64::from(fields.pixel_offset) != table_end {
        return Err(Refusal::PixelOffset);
    }
    let rows = width
        .checked_mul(u64::from(fields.bit_count))
        .and_then(|bits| bits.checked_add(31))
        .map(|bits| bits / 32 * 4)
        .and_then(|row| row.checked_mul(height))
        .ok_or(Refusal::PixelRows)?;
    if u64::from(fields.image_size) != rows {
        return Err(Refusal::ImageSize);
    }
    if table_end.checked_add(rows) != Some(length) {
        return Err(Refusal::PixelRows);
    }
    Ok(())
}

/// States the `Preview` stream of `snapshot` as the document preview asset of
/// `ir`. A `Preview` that does not open, fails a check of §1.3, or whose copy
/// the retained-byte budget cannot hold is charged with the reason. An empty
/// or damaged `Preview` is left to the stream inventory.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some(entry) = snapshot.stream(PREVIEW) else {
        return Ok(());
    };
    let length = entry.logical_size();
    if length == 0 || entry.chain_error().is_some() {
        return Ok(());
    }
    let pending = |reason: &str| {
        IronCadLossCode::SceneStreamsPending.note(format!(
            "stream `{PREVIEW}` of {length} bytes is not decoded: {reason}"
        ))
    };
    let stream = match ctx.run_part(|| snapshot.open_part(ctx, entry))? {
        Ok(stream) => stream,
        Err(error) => {
            losses.push(pending(&format!("the stream does not open ({error})")));
            return Ok(());
        }
    };
    if let Err(refusal) = check(stream) {
        losses.push(pending(refusal.check()));
        return Ok(());
    }
    if ctx.retained_bytes_available() < length {
        losses.push(pending(
            "the retained-byte budget left by the scene cannot hold the preview asset",
        ));
        return Ok(());
    }
    ir.model.assets.push(asset(ctx, stream.window())?);
    Ok(())
}

/// The document preview asset that holds `bytes`.
pub(crate) fn asset(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<Asset, CodecError> {
    ctx.charge_entities(1, "admit IronCAD preview asset entity")?;
    ctx.retain_bytes(u64_from_index(bytes.len()), "retain IronCAD preview asset")?;
    Asset::try_new(
        AssetId::compose(
            &cadmpeg_ir::identity_namespace!("ironcad", "document", "asset"),
            cadmpeg_ir::identity_key!("preview"),
        ),
        Some("document preview".into()),
        Some("image/bmp".into()),
        AssetContent::Embedded {
            data: AssetData::new(bytes.to_vec())
                .ok_or_else(|| CodecError::Malformed("asset data must not be empty".into()))?,
        },
        None,
    )
    .map_err(CodecError::Malformed)
}

#[cfg(test)]
mod tests;
