// SPDX-License-Identifier: Apache-2.0
//! ZW3D document decode.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{CadIr, SourceFidelity};

use crate::container::{self, MAX_BODY_SCAN_BYTES};
use crate::dialect;
use crate::loss::Zw3dLossCode;

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let work = WorkBudget::new(MAX_BODY_SCAN_BYTES.min(root.window().len().max(1)));
    let opened = container::open(ctx, root, !ctx.container_only(), &work)?;
    let mut losses = opened.losses.clone();
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    let declared = container::declared_entries(&opened.header);

    attributes.insert(
        cadmpeg_core::nonblank_const!("zw3d.header_family"),
        opened.header.family.label().to_owned(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("zw3d.magic"),
        opened.header.family.magic_tag().to_owned(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("zw3d.preamble_bytes"),
        opened.header.preamble_len.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("zw3d.body_bytes"),
        opened.body_len.to_string(),
    );
    if let Some(ref field) = opened.header.line2_field {
        attributes.insert(
            cadmpeg_core::nonblank_const!("zw3d.header.line2"),
            field.clone(),
        );
    }
    if let Some(ref field) = opened.header.line3_field {
        attributes.insert(
            cadmpeg_core::nonblank_const!("zw3d.header.line3"),
            field.clone(),
        );
    }
    if let Some(ref field) = opened.header.line4_field {
        attributes.insert(
            cadmpeg_core::nonblank_const!("zw3d.header.line4"),
            field.clone(),
        );
    }

    if !ctx.container_only() {
        if !opened.marker_counts.is_empty() {
            let names: Vec<&str> = opened.marker_counts.keys().copied().collect();
            attributes.insert(
                cadmpeg_core::nonblank_const!("zw3d.markers"),
                names.join(","),
            );
            if opened.marker_counts.contains_key("WINDOWSNT") {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("zw3d.platform_hint"),
                    "WINDOWSNT".to_owned(),
                );
            }
            for (marker, count) in &opened.marker_counts {
                let key = match *marker {
                    "CGAT" => cadmpeg_core::nonblank_const!("zw3d.marker.cgat.count"),
                    "DMAT" => cadmpeg_core::nonblank_const!("zw3d.marker.dmat.count"),
                    "PMIDMAT" => cadmpeg_core::nonblank_const!("zw3d.marker.pmidmat.count"),
                    "WINDOWSNT" => cadmpeg_core::nonblank_const!("zw3d.marker.windowsnt.count"),
                    "ZWSOFT" => cadmpeg_core::nonblank_const!("zw3d.marker.zwsoft.count"),
                    _ => continue,
                };
                attributes.insert(key, count.to_string());
            }
        }

        if !opened.previews.is_empty() {
            let mut formats = BTreeSet::new();
            let mut total_bytes = 0_u64;
            for preview in &opened.previews {
                formats.insert(preview.format);
                total_bytes = total_bytes.checked_add(preview.len).ok_or_else(|| {
                    CodecError::Malformed("ZW3D preview byte total overflow".to_owned())
                })?;
            }
            let fmt_list: Vec<&str> = formats.into_iter().collect();
            attributes.insert(
                cadmpeg_core::nonblank_const!("zw3d.preview_count"),
                opened.previews.len().to_string(),
            );
            attributes.insert(
                cadmpeg_core::nonblank_const!("zw3d.preview_formats"),
                fmt_list.join(","),
            );
            attributes.insert(
                cadmpeg_core::nonblank_const!("zw3d.preview_bytes"),
                total_bytes.to_string(),
            );
        }

        losses.push(
            Zw3dLossCode::DirectoryPending
                .note("ZW3D multi-object and section directory decoding is pending"),
        );
        losses.push(
            Zw3dLossCode::MetadataPending.note(
                "ZW3D preamble field semantics and object metadata record decoding are pending",
            ),
        );
        if opened.previews.is_empty() {
            losses.push(Zw3dLossCode::PreviewPending.note(
                "no verified embedded PNG or BMP preview image found; ZW3D-specific preview framing is pending",
            ));
        }
        losses.push(Zw3dLossCode::BodyPending.note(
            "ZW3D Overdrive geometry, topology, assembly structure, and feature history decoding are pending",
        ));
    }

    let mut ir = CadIr::empty();
    ir.source = Some(SourceMeta::classified(
        dialect::layers(opened.header.family, declared),
        attributes,
    ));
    let source_fidelity = SourceFidelity::for_root(root);
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
    body.losses = losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}
