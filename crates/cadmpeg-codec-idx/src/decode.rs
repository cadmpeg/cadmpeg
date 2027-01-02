// SPDX-License-Identifier: Apache-2.0
//! `ProSTEP` iViP EDMD / IDX document decode orchestration.

#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{CadIr, SourceFidelity};

use crate::container;
use crate::dialect;
use crate::loss::IdxLossCode;
use crate::lower::{self, LowerSummary};
use crate::xml::{ItemKind, ParsedIdx, ProcessChangeRef};

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let parsed = container::parse_root(ctx, root, ctx.container_only())?;
    let mut losses = parsed.losses.clone();
    if parsed.header.version.is_none() {
        losses.push(container::unknown_version_loss(&parsed));
    }

    if let Some(ref tx) = parsed.process_instruction.kind {
        if tx.is_incremental_or_request() {
            losses.push(IdxLossCode::IncrementalTransaction.note(format!(
                "IDX `{}` transaction ({} change element(s), {} accept(s), {} reject(s)) negotiation semantics are not modeled in CADIR",
                tx.label(),
                parsed.process_instruction.change_count,
                parsed.process_instruction.accept_count,
                parsed.process_instruction.reject_count,
            )));
        }
    }

    let mut ir = CadIr::empty();
    let lower_summary = if ctx.container_only() {
        LowerSummary::default()
    } else {
        lower::lower_into_ir(&parsed, &mut ir, &mut losses)
    };

    let mut attributes = BTreeMap::new();
    record_source_attributes(
        &parsed,
        lower_summary,
        ctx.container_only(),
        &mut attributes,
    );

    let declared = container::collect_declared(&parsed);
    ir.source = Some(SourceMeta::classified(
        dialect::layers(parsed.header.version, declared),
        attributes,
    ));
    ir.finalize();

    let mut body = DecodeBody::new(DecodeTransfer::at(
        ctx.depth(),
        ir.has_transferred_geometry(),
    ));
    body.losses = losses;

    Ok(Decoded {
        ir,
        source_fidelity: SourceFidelity::for_root(root),
        body,
    })
}

fn record_source_attributes(
    parsed: &ParsedIdx,
    lower_summary: LowerSummary,
    container_only: bool,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    if let Some(ref ver) = parsed.header.version_raw {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.version"),
            ver.clone(),
        );
    }
    if let Some(ref desc) = parsed.header.description {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.description"),
            desc.clone(),
        );
    }
    if let Some(ref name) = parsed.header.creator_name {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.creator_name"),
            name.clone(),
        );
    }
    if let Some(ref company) = parsed.header.creator_company {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.creator_company"),
            company.clone(),
        );
    }
    if let Some(ref system) = parsed.header.creator_system {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.creator_system"),
            system.clone(),
        );
    }
    if let Some(ref pp) = parsed.header.post_processor {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.post_processor"),
            pp.clone(),
        );
    }
    if let Some(ref ppv) = parsed.header.post_processor_version {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.post_processor_version"),
            ppv.clone(),
        );
    }
    if let Some(ref unit) = parsed.header.global_unit_token {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.global_unit_length"),
            unit.clone(),
        );
    }
    insert_attr(
        attributes,
        cadmpeg_core::nonblank_const!("idx.effective_unit"),
        parsed.effective_unit().canonical_label.to_owned(),
    );
    if let Some(ref created) = parsed.header.creation_date_time {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.creation_date_time"),
            created.clone(),
        );
    }
    if let Some(ref modified) = parsed.header.modified_date_time {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.modified_date_time"),
            modified.clone(),
        );
    }
    if let Some(baseline) = parsed.header.baseline_flag {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.baseline"),
            baseline.to_string(),
        );
    }
    if let Some(ref ns) = parsed.header.default_namespace {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.namespace"),
            ns.clone(),
        );
    }
    if let Some(ref tx) = parsed.process_instruction.kind {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.transaction_type"),
            tx.label().to_owned(),
        );
    }
    if let Some(ref tid) = parsed.process_instruction.transaction_id {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.transaction_id"),
            tid.clone(),
        );
    }
    if let Some(ref desc) = parsed.process_instruction.description {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.transaction_description"),
            desc.clone(),
        );
    }
    if let Some(ref actor) = parsed.process_instruction.actor {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.transaction_actor"),
            actor.clone(),
        );
    }
    if let Some(state) = parsed.process_instruction.state_label() {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.transaction_state"),
            state.to_owned(),
        );
    }
    if parsed.process_instruction.change_count > 0 {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.transaction_change_count"),
            parsed.process_instruction.change_count.to_string(),
        );
    }
    if !parsed.process_instruction.new_items.is_empty() {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.transaction_new_item_count"),
            parsed.process_instruction.new_items.len().to_string(),
        );
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.transaction_new_item_ids"),
            format_change_refs(&parsed.process_instruction.new_items),
        );
    }
    if !parsed.process_instruction.modified_items.is_empty() {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.transaction_modified_item_count"),
            parsed.process_instruction.modified_items.len().to_string(),
        );
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.transaction_modified_item_ids"),
            format_change_refs(&parsed.process_instruction.modified_items),
        );
    }
    if !parsed.process_instruction.deleted_items.is_empty() {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.transaction_deleted_item_count"),
            parsed.process_instruction.deleted_items.len().to_string(),
        );
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.transaction_deleted_item_ids"),
            format_change_refs(&parsed.process_instruction.deleted_items),
        );
    }
    if parsed.process_instruction.accept_count > 0 {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.transaction_accept_count"),
            parsed.process_instruction.accept_count.to_string(),
        );
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.transaction_accept_ids"),
            format_change_refs(&parsed.process_instruction.accepts),
        );
    }
    if parsed.process_instruction.reject_count > 0 {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.transaction_reject_count"),
            parsed.process_instruction.reject_count.to_string(),
        );
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.transaction_reject_ids"),
            format_change_refs(&parsed.process_instruction.rejects),
        );
    }
    let id_seqs = format_identifier_sequences(parsed);
    if !id_seqs.is_empty() {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.transaction_identifier_sequences"),
            id_seqs,
        );
    }

    if !container_only {
        let assembly_count = parsed
            .items
            .iter()
            .filter(|i| i.kind == ItemKind::Assembly)
            .count();
        let single_count = parsed
            .items
            .iter()
            .filter(|i| i.kind == ItemKind::Single)
            .count();
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.item_count"),
            parsed.items.len().to_string(),
        );
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.assembly_item_count"),
            assembly_count.to_string(),
        );
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.single_item_count"),
            single_count.to_string(),
        );
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.shape_element_count"),
            parsed.shape_elements.len().to_string(),
        );
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.geometric_model_count"),
            parsed.models.len().to_string(),
        );
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.curve_count"),
            parsed.curves.len().to_string(),
        );
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.occurrence_count"),
            lower_summary.occurrences.to_string(),
        );
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.solid_body_count"),
            lower_summary.solid_bodies.to_string(),
        );
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("idx.wire_body_count"),
            lower_summary.wire_bodies.to_string(),
        );
        if lower_summary.cutout_shapes > 0 {
            insert_attr(
                attributes,
                cadmpeg_core::nonblank_const!("idx.cutout_shape_count"),
                lower_summary.cutout_shapes.to_string(),
            );
        }
        if lower_summary.subtracted_cutout_shapes > 0 {
            insert_attr(
                attributes,
                cadmpeg_core::nonblank_const!("idx.subtracted_cutout_count"),
                lower_summary.subtracted_cutout_shapes.to_string(),
            );
        }
        if lower_summary.keepout_shapes > 0 {
            insert_attr(
                attributes,
                cadmpeg_core::nonblank_const!("idx.keepout_shape_count"),
                lower_summary.keepout_shapes.to_string(),
            );
        }
        if lower_summary.stackup_items > 0 {
            insert_attr(
                attributes,
                cadmpeg_core::nonblank_const!("idx.stackup.count"),
                lower_summary.stackup_items.to_string(),
            );
        }
        if lower_summary.bend_area_items > 0 {
            insert_attr(
                attributes,
                cadmpeg_core::nonblank_const!("idx.bend_area.count"),
                lower_summary.bend_area_items.to_string(),
            );
        }
    }
}

fn format_change_refs(refs: &[ProcessChangeRef]) -> String {
    let mut labels = Vec::new();
    for entry in refs.iter().take(64) {
        let label = entry
            .target_ref
            .as_deref()
            .or(entry.xml_id.as_deref())
            .or_else(|| {
                entry
                    .identifier
                    .as_ref()
                    .and_then(|id| id.number.as_deref())
            });
        if let Some(tok) = label {
            if !tok.is_empty() && !labels.iter().any(|existing| existing == tok) {
                labels.push(tok.to_owned());
            }
        }
    }
    labels.join(",")
}

fn format_identifier_sequences(parsed: &ParsedIdx) -> String {
    let pi = &parsed.process_instruction;
    let mut entries = Vec::new();
    for entry in pi
        .new_items
        .iter()
        .chain(&pi.modified_items)
        .chain(&pi.deleted_items)
        .chain(&pi.accepts)
        .chain(&pi.rejects)
        .take(64)
    {
        let Some(ref ident) = entry.identifier else {
            continue;
        };
        let Some(ref seq) = ident.sequence else {
            continue;
        };
        let label = ident
            .number
            .as_deref()
            .or(entry.target_ref.as_deref())
            .or(entry.xml_id.as_deref())
            .unwrap_or("item");
        let token = format!("{label}:seq={seq}");
        if !entries.iter().any(|existing| existing == &token) {
            entries.push(token);
        }
    }
    entries.join(",")
}

fn insert_attr(
    attributes: &mut BTreeMap<NonBlankString, String>,
    key: NonBlankString,
    value: String,
) {
    if !value.is_empty() {
        attributes.insert(key, value);
    }
}
