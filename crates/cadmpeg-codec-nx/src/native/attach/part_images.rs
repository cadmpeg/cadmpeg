// SPDX-License-Identifier: Apache-2.0
//! The pictures that were put into a part.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{ArenaClass, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::StreamHandle;
use cadmpeg_ir::assets::{Asset, AssetId};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::UnknownId;
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use crate::container::{part_image_name, EntryContent};
use crate::ids::IdScope;
use crate::loss::NxLossCode;
use crate::scan::Scan;

/// Whether the chunks of a PNG image fill `bytes` up to its `IEND`.
fn is_png(bytes: &[u8]) -> bool {
    const SIGNATURE: usize = 8;
    const CHECKSUM: usize = 4;
    if cadmpeg_core::image::png_size(bytes).is_none() {
        return false;
    }
    let mut chunks = View::over_retained(bytes.get(SIGNATURE..).unwrap_or_default());
    while let Some((length, kind)) = chunks.u32_be().zip(chunks.array::<4>()) {
        let length = cadmpeg_core::decode::index_from_u32(length).checked_add(CHECKSUM);
        if length.and_then(|length| chunks.take(length)).is_none() {
            return false;
        }
        if &kind == b"IEND" {
            return chunks.unread().is_empty();
        }
    }
    false
}

fn media_type(bytes: &[u8]) -> Option<&'static str> {
    if is_png(bytes) {
        return Some("image/png");
    }
    cadmpeg_core::image::JpegFrame::read(bytes).map(|_| "image/jpeg")
}

pub(super) fn attach(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    scan: &Scan<'_>,
    annotations: &mut AnnotationBuilder,
    unknowns: &mut Vec<UnknownRecord>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if ctx.container_only() {
        return Ok(());
    }
    let stream = StreamHandle::new(cadmpeg_ir::stream_name!("nx:container"));
    let mut names = Vec::new();
    for (ordinal, entry) in scan
        .container
        .entries
        .iter()
        .filter(|entry| entry.content() == EntryContent::PartImage)
        .enumerate()
    {
        let name = part_image_name(&entry.name);
        let Some((source_offset, bytes)) = entry.payload_in(&scan.container.data) else {
            losses.push(NxLossCode::ContainerNoncanonical.note(format!(
                "Part image '{}' has no readable payload.",
                entry.name
            )));
            continue;
        };
        let Some(media_type) = media_type(bytes) else {
            let id: UnknownId =
                IdScope::container().id(&cadmpeg_ir::identity_component!("part-image"), ordinal);
            annotations.note(&id, &stream, source_offset, Some("PART_IMAGE_UNREAD"));
            annotations.exactness(&id, Exactness::ByteExact);
            let data = ctx.retained_copy(bytes, "retain NX part image of an unknown form")?;
            super::push_native_unknown(
                ctx,
                unknowns,
                UnknownRecord::retained(id, source_offset, data, Vec::new())
                    .with_untyped([ArenaClass::Model]),
            )?;
            losses.push(NxLossCode::ImageNotTransferred.note(format!(
                "Part image '{}' is neither a complete PNG nor a JPEG image and is kept as an unknown record.",
                entry.name
            )));
            continue;
        };
        let id: AssetId =
            IdScope::container().id(&cadmpeg_ir::identity_component!("part-image"), ordinal);
        annotations.note(&id, &stream, source_offset, Some("PART_IMAGE"));
        annotations.exactness(&id, Exactness::ByteExact);
        for field in ["id", "name", "media_type"] {
            annotations
                .derived(&id, field)
                .map_err(cadmpeg_core::CodecError::from)?;
        }
        ir.model.assets.push(
            Asset::embed(
                ctx,
                "retain NX part image",
                id,
                name,
                Some(media_type),
                bytes,
            )?
            .ok_or_else(|| CodecError::malformed("asset data must not be empty"))?,
        );
        names.extend(name);
    }
    if !names.is_empty() {
        losses.push(NxLossCode::ImagePlacementNotTransferred.note(format!(
            "The places of {} NX part image(s) in the model are not transferred: {}.",
            names.len(),
            names.join(", ")
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::media_type;
    use crate::test_support::test_bytes::png_image;

    #[test]
    fn an_image_states_its_own_form() {
        let png = png_image(3, 2);
        assert_eq!(media_type(&png), Some("image/png"));
        let jpeg = [
            0xff, 0xd8, 0xff, 0xc0, 0, 11, 8, 0, 2, 0, 3, 1, 1, 0x11, 0, 0xff, 0xd9,
        ];
        assert_eq!(media_type(&jpeg), Some("image/jpeg"));
        // Bytes behind the last chunk, a cut in each place, and another form.
        assert_eq!(media_type(&[png.as_slice(), &[0]].concat()), None);
        for len in 0..png.len() {
            assert_eq!(media_type(&png[..len]), None, "{len}");
        }
        assert_eq!(media_type(b"GIF89a"), None);
    }
}
