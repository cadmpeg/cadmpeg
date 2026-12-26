// SPDX-License-Identifier: Apache-2.0
//! Document preview extraction from top-level `TDMD:dprv` (and pre-TDMD `pd`)
//! user-data records into an embedded CADIR document preview asset.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::assets::{Asset, AssetId};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::VwxLossCode;
use crate::records::{kind, RecordTree};
use crate::tables::Tdmd;

use super::offsets::{image_media_type, trim_image_tail, u16_at, u32_at};

const PREVIEW_ASSET_ID: &str = "vwx:document:asset#preview";
const PREVIEW_OP: &str = "vwx.preview";
const TAG_DPRV: [u8; 4] = *b"dprv";
const TAG_PD: [u8; 2] = *b"pd";
const FMT_JPEG_REV: [u8; 4] = *b"gepj";
const FMT_PNG_REV: [u8; 4] = *b" gnp";

/// Extracted preview image bytes and IANA media type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PreviewImage<'a> {
    bytes: &'a [u8],
    media_type: &'static str,
}

fn decode_preview_field(field_bytes: &[u8]) -> Option<PreviewImage<'_>> {
    if field_bytes.len() <= 8 {
        return None;
    }
    let _flag = u32_at(field_bytes, 0)?;
    let fmt = &field_bytes[4..8];
    let expected_media = if fmt == FMT_JPEG_REV {
        "image/jpeg"
    } else if fmt == FMT_PNG_REV {
        "image/png"
    } else {
        return None;
    };
    let raw = &field_bytes[8..];
    let detected = image_media_type(raw)?;
    if detected != expected_media {
        return None;
    }
    let trimmed = trim_image_tail(raw, detected);
    (!trimmed.is_empty()).then_some(PreviewImage {
        bytes: trimmed,
        media_type: detected,
    })
}

/// Find the top-level preview user-data record and embed it as a document
/// preview [`Asset`]. Records a non-fatal loss if a preview record is
/// damaged, exceeds retention limits, or is absent.
pub(super) fn emit_preview(
    ctx: &DecodeContext<'_>,
    tree: &RecordTree<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    for idx in tree.roots() {
        let Some(rec) = tree.get(idx) else {
            continue;
        };
        if rec.rec_type() != kind::USER_DATA {
            continue;
        }
        let payload = rec.payload();
        let preview = match Tdmd::parse(payload) {
            Some(tdmd) if tdmd.key == TAG_DPRV => {
                tdmd.field_at(0).and_then(|f| decode_preview_field(f.bytes))
            }
            Some(_) => continue,
            None if payload.starts_with(&TAG_PD) => extract_pre_tdmd_preview(payload),
            None => continue,
        };
        let Some(preview) = preview else {
            losses.push(
                VwxLossCode::PreviewUnavailable
                    .note("document preview record could not be decoded"),
            );
            return;
        };
        let Ok(id) = AssetId::mint(PREVIEW_ASSET_ID) else {
            return;
        };
        match Asset::embed(
            ctx,
            PREVIEW_OP,
            id,
            Some("preview"),
            Some(preview.media_type),
            preview.bytes,
        ) {
            Ok(Some(asset)) => {
                ir.model.assets.push(asset);
            }
            Ok(None) => {
                losses.push(
                    VwxLossCode::PreviewUnavailable.note("document preview payload was empty"),
                );
            }
            Err(_) => {
                losses.push(
                    VwxLossCode::PreviewUnavailable
                        .note("document preview exceeded decode retention budget"),
                );
            }
        }
        return;
    }
    losses.push(
        VwxLossCode::PreviewUnavailable.note("document carries no recognized preview image record"),
    );
}

fn extract_pre_tdmd_preview(payload: &[u8]) -> Option<PreviewImage<'_>> {
    if payload.len() < 26 || payload[..2] != TAG_PD {
        return None;
    }
    let foff = usize::try_from(u32_at(payload, 8)?).ok()?;
    let field_hdr = 8usize.checked_add(foff)?;
    let _ft = u16_at(payload, field_hdr)?;
    let fc = usize::try_from(u32_at(payload, field_hdr.checked_add(2)?)?).ok()?;
    let val_start = field_hdr.checked_add(6)?;
    let val_end = val_start.checked_add(fc)?;
    decode_preview_field(payload.get(val_start..val_end)?)
}
