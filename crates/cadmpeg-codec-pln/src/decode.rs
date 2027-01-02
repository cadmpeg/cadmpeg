// SPDX-License-Identifier: Apache-2.0
//! Graphisoft `ArchiCAD` `.pln` / `.pla` document decode.

#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{CadIr, SourceFidelity};

use crate::container::{
    self, KIND_AUX_DIR, KIND_CLUSTER_DESC, KIND_DIR_PRIMARY, KIND_INDEX_SECONDARY, KIND_ROOT,
    MAX_CONTAINER_WORK,
};
use crate::dialect::{self, PlnGeneration};
use crate::loss::PlnLossCode;

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let work = WorkBudget::new(MAX_CONTAINER_WORK.max(root.window().len()));
    let opened = container::open(ctx, root, !ctx.container_only(), &work)?;
    let mut losses = opened.losses.clone();
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    let declared = container::declared_entries(&opened);

    attributes.insert(
        cadmpeg_core::nonblank_const!("pln.container_generation"),
        opened.generation.label().to_owned(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("pln.file_bytes"),
        opened.file_len.to_string(),
    );

    if let Some(hdr) = opened.header {
        attributes.insert(
            cadmpeg_core::nonblank_const!("pln.block_align"),
            hdr.block_align.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("pln.container_version"),
            hdr.format_version.to_string(),
        );
        let [f0, f1] = hdr.flags;
        attributes.insert(
            cadmpeg_core::nonblank_const!("pln.header_flags"),
            format!("0x{f0:02x}{f1:02x}"),
        );
    }

    if let Some(tag) = opened.legacy_endian_tag {
        attributes.insert(
            cadmpeg_core::nonblank_const!("pln.legacy_tag"),
            String::from_utf8_lossy(&tag).into_owned(),
        );
    }

    if let Some(root_blk) = opened.root_block {
        attributes.insert(
            cadmpeg_core::nonblank_const!("pln.root_guid"),
            container::format_guid(root_blk.block_guid),
        );
        if let Some(val) = root_blk.schema_or_build {
            attributes.insert(
                cadmpeg_core::nonblank_const!("pln.root_header_word"),
                format!("0x{val:08x}"),
            );
        }
        if let Some(sec_guid) = root_blk.secondary_guid {
            attributes.insert(
                cadmpeg_core::nonblank_const!("pln.secondary_guid"),
                container::format_guid(sec_guid),
            );
        }
    }

    if opened.generation == PlnGeneration::RofFdbV2 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("pln.top_level_bl_count"),
            opened.top_level_bl_count.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("pln.zblk_count"),
            opened.zblk_records.len().to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("pln.distinct_block_kinds"),
            opened.kind_counts.len().to_string(),
        );
        if opened.trailing_bytes > 0 {
            attributes.insert(
                cadmpeg_core::nonblank_const!("pln.trailing_bytes"),
                opened.trailing_bytes.to_string(),
            );
        }
        if opened.noncanonical_count > 0 {
            attributes.insert(
                cadmpeg_core::nonblank_const!("pln.noncanonical_count"),
                opened.noncanonical_count.to_string(),
            );
        }
        if opened.scan_capped {
            attributes.insert(
                cadmpeg_core::nonblank_const!("pln.scan_capped"),
                "true".to_owned(),
            );
        }
        for (key, kind) in [
            (
                cadmpeg_core::nonblank_const!("pln.kind_fde8_count"),
                KIND_ROOT,
            ),
            (
                cadmpeg_core::nonblank_const!("pln.kind_fde9_count"),
                KIND_DIR_PRIMARY,
            ),
            (
                cadmpeg_core::nonblank_const!("pln.kind_fdea_count"),
                KIND_CLUSTER_DESC,
            ),
            (
                cadmpeg_core::nonblank_const!("pln.kind_fdeb_count"),
                KIND_INDEX_SECONDARY,
            ),
            (
                cadmpeg_core::nonblank_const!("pln.kind_ffdc_count"),
                KIND_AUX_DIR,
            ),
        ] {
            if let Some(&count) = opened.kind_counts.get(&kind) {
                attributes.insert(key, count.to_string());
            }
        }
    }

    if !ctx.container_only() {
        match opened.generation {
            PlnGeneration::RofFdbV2 => {
                if opened.inner_bl_count > 0 {
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("pln.inner_bl_count"),
                        opened.inner_bl_count.to_string(),
                    );
                }
                if opened.total_expanded_bytes > 0 {
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("pln.zblk_expanded_bytes"),
                        opened.total_expanded_bytes.to_string(),
                    );
                }
                if opened.inner_qlz_count > 0 {
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("pln.inner_qlz_count"),
                        opened.inner_qlz_count.to_string(),
                    );
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("pln.inner_qlz_ok_count"),
                        opened.inner_qlz_ok_count.to_string(),
                    );
                }
                if opened.embedded_png_count > 0 {
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("pln.embedded_png_count"),
                        opened.embedded_png_count.to_string(),
                    );
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("pln.embedded_png_bytes"),
                        opened.embedded_png_bytes.to_string(),
                    );
                    if let Some((w, h)) = opened.embedded_png_dimensions {
                        attributes.insert(
                            cadmpeg_core::nonblank_const!("pln.embedded_png_dimensions"),
                            format!("{w}x{h}"),
                        );
                    }
                }
                if opened.preview_jpeg_count > 0 {
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("pln.preview_cache_jpeg_count"),
                        opened.preview_jpeg_count.to_string(),
                    );
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("pln.preview_cache_jpeg_bytes"),
                        opened.preview_jpeg_bytes.to_string(),
                    );
                }
                losses.push(PlnLossCode::DatabasePending.note(
                    "ROF FDB BL block database, attributes, GDL library parts, and 3D geometry decoding are pending",
                ));
            }
            PlnGeneration::Legacy => {
                losses.push(PlnLossCode::LegacyPending.note(
                    "legacy ArchiCAD 6-9 project container detected; body and geometry decoding are pending",
                ));
            }
        }
    }

    let mut ir = CadIr::empty();
    ir.source = Some(SourceMeta::classified(
        dialect::layers(opened.generation, declared),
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
