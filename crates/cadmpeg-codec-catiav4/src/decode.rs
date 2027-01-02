// SPDX-License-Identifier: Apache-2.0
//! CATIA V4 `.model` document decode.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{CadIr, SourceFidelity};

use crate::container::{self, MAX_SCAN_WORK};
use crate::dialect;
use crate::loss::CatiaV4LossCode;

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let work = WorkBudget::new(MAX_SCAN_WORK.max(root.window().len()));
    let opened = container::open(ctx, root, !ctx.container_only(), &work)?;
    let mut losses = opened.losses.clone();
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    let declared = container::declared_entries(&opened.header);

    attributes.insert(
        cadmpeg_core::nonblank_const!("catiav4.framing"),
        opened.header.kind.label().to_owned(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("catiav4.header_version"),
        opened.header.header_version.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("catiav4.platform_code"),
        opened.header.platform_code.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("catiav4.chunk_count"),
        opened.chunks.len().to_string(),
    );
    if let Some(name) = &opened.header.model_name {
        attributes.insert(
            cadmpeg_core::nonblank_const!("catiav4.model_name"),
            name.clone(),
        );
    }
    if let Some(model_id) = &opened.header.model_id {
        attributes.insert(
            cadmpeg_core::nonblank_const!("catiav4.model_id"),
            model_id.clone(),
        );
    }
    if let Some(charset) = &opened.header.charset_tag {
        attributes.insert(
            cadmpeg_core::nonblank_const!("catiav4.charset_tag"),
            charset.clone(),
        );
    }

    if let Some(ctrl) = &opened.control {
        attributes.insert(
            cadmpeg_core::nonblank_const!("catiav4.control_length"),
            ctrl.declared_len.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("catiav4.data_capacity_bytes"),
            ctrl.data_capacity_bytes.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("catiav4.index_capacity_bytes"),
            ctrl.index_capacity_bytes.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("catiav4.data_words"),
            ctrl.data_words.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("catiav4.index_words"),
            ctrl.index_words.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("catiav4.header_plane_count"),
            ctrl.plane_count.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("catiav4.header_surface_count"),
            ctrl.surface_count.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("catiav4.header_face_count"),
            ctrl.face_count.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("catiav4.header_volume_count"),
            ctrl.volume_count.to_string(),
        );
        if let Some(scale) = ctrl.scale_factor {
            attributes.insert(
                cadmpeg_core::nonblank_const!("catiav4.scale_factor"),
                format!("{scale}"),
            );
        }
        if let (Some(w), Some(h)) = (ctrl.sheet_width, ctrl.sheet_height) {
            if w > 0.0 && h > 0.0 {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("catiav4.sheet_width"),
                    format!("{w}"),
                );
                attributes.insert(
                    cadmpeg_core::nonblank_const!("catiav4.sheet_height"),
                    format!("{h}"),
                );
            }
        }
    }

    if let Some(data_tag) = opened
        .chunks
        .get(1)
        .and_then(|c| c.trailer_tag.as_ref())
        .and_then(|t| container::ascii_trimmed(t))
    {
        attributes.insert(
            cadmpeg_core::nonblank_const!("catiav4.data_trailer"),
            data_tag,
        );
    }
    if let Some(index_tag) = opened
        .chunks
        .get(2)
        .and_then(|c| c.trailer_tag.as_ref())
        .and_then(|t| container::ascii_trimmed(t))
    {
        attributes.insert(
            cadmpeg_core::nonblank_const!("catiav4.index_trailer"),
            index_tag,
        );
    }

    if !ctx.container_only() {
        if let Some(inv) = &opened.inventory {
            attributes.insert(
                cadmpeg_core::nonblank_const!("catiav4.record_count"),
                inv.record_count.to_string(),
            );
            attributes.insert(
                cadmpeg_core::nonblank_const!("catiav4.named_element_count"),
                inv.named_element_count.to_string(),
            );
            attributes.insert(
                cadmpeg_core::nonblank_const!("catiav4.body_count"),
                inv.body_count.to_string(),
            );
            if !inv.body_names.is_empty() {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("catiav4.body_names"),
                    inv.body_names.join(","),
                );
            }
            if let Some(release) = &inv.basic.release {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("catiav4.release"),
                    release.clone(),
                );
            }
            if let Some(user) = &inv.basic.creator_user {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("catiav4.creator_user"),
                    user.clone(),
                );
            }
            if let Some(ts) = &inv.basic.modified_timestamp {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("catiav4.modified_timestamp"),
                    ts.clone(),
                );
            }
            if !inv.capability_tags.is_empty() {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("catiav4.capability_tags"),
                    inv.capability_tags.join(","),
                );
            }
            for (key, prefix) in [
                (cadmpeg_core::nonblank_const!("catiav4.curve_count"), "CRV"),
                (
                    cadmpeg_core::nonblank_const!("catiav4.surface_count"),
                    "SUR",
                ),
                (cadmpeg_core::nonblank_const!("catiav4.face_count"), "FAC"),
                (cadmpeg_core::nonblank_const!("catiav4.volume_count"), "VOL"),
                (cadmpeg_core::nonblank_const!("catiav4.plane_count"), "PLN"),
            ] {
                if let Some(count) = inv.prefix_counts.get(prefix) {
                    attributes.insert(key, count.to_string());
                }
            }

            let geom_count = ["VOL", "FAC", "SUR", "CRV", "PLN"]
                .into_iter()
                .map(|prefix| inv.prefix_counts.get(prefix).copied().unwrap_or(0))
                .try_fold(0u64, u64::checked_add);
            match geom_count {
                Some(count) if count > 0 || inv.body_count > 0 || inv.record_count > 0 => {
                    losses.push(CatiaV4LossCode::GeometryPending.note(format!(
                        "data chunk contains {} record(s) ({} named element(s), {count} geometric element(s)); B-rep and wireframe geometry decoding is pending",
                        inv.record_count, inv.named_element_count
                    )));
                }
                Some(_) => {}
                None => {
                    losses.push(CatiaV4LossCode::GeometryPending.note(format!(
                        "data chunk contains {} record(s) ({} named element(s), geometric element count overflowed u64); B-rep and wireframe geometry decoding is pending",
                        inv.record_count, inv.named_element_count
                    )));
                }
            }
        }

        if let Some(index_chunk) = opened.chunks.get(2) {
            if index_chunk.payload_len > 0 {
                losses.push(CatiaV4LossCode::IndexPending.note(format!(
                    "index chunk holds {} byte(s); directory index table decoding is pending",
                    index_chunk.payload_len
                )));
            }
        }
    }

    let mut ir = CadIr::empty();
    ir.source = Some(SourceMeta::classified(
        dialect::layers(opened.header.kind, declared),
        attributes,
    ));
    let mut source_fidelity = SourceFidelity::for_root(root);
    GivenUpPart::commit_all(
        opened.given_up,
        ctx,
        &mut ir,
        &mut source_fidelity,
        &mut losses,
    )?;
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
    body.losses = losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}
