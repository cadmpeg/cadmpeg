// SPDX-License-Identifier: Apache-2.0
//! Top-level dispatch for Bentley `MicroStation` DGN V7 and V8 codecs.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_container::compound::ledger::StreamLedger;
use cadmpeg_core::decode::{ArenaClass, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Confidence, DecodeBody, Decoded};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::ExternalDocument;
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{CadIr, ContainerKind, ContainerSummary, SourceFidelity};

use crate::dialect::{self, DgnVersion};
use crate::loss::DgnLossCode;
use crate::v8::insert_attr;
use crate::{v7, v7_elements, v7_lower, v8};

fn root_definition_id() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("dgn", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    )
}

pub(crate) fn detect(ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<Confidence, CodecError> {
    if v8::detect(ctx, prefix)? == Confidence::High {
        return Ok(Confidence::High);
    }
    if v7::is_v7(prefix.window()) {
        return Ok(Confidence::High);
    }
    Ok(Confidence::No)
}

pub(crate) fn inspect(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    if v8::is_v8_candidate(ctx, root)? {
        return v8::summary(ctx, root);
    }
    if let Some(tcb) = v7::parse_tcb(root) {
        let mut losses = Vec::new();
        let scan = v7::scan_elements(root, &tcb, &mut losses);
        let mut declared = vec![
            (
                cadmpeg_core::nonblank_const!("dimension"),
                tcb.dimension.to_string(),
            ),
            (
                cadmpeg_core::nonblank_const!("element_count"),
                scan.element_count.to_string(),
            ),
        ];
        if let Some(unit) = &tcb.master_unit_label {
            declared.push((cadmpeg_core::nonblank_const!("master_unit"), unit.clone()));
        }
        return Ok(ContainerSummary::new(
            dialect::layers(DgnVersion::V7, declared),
            ContainerKind::Flat,
            v7::container_entries(root, &tcb),
            losses,
            Vec::new(),
        ));
    }
    Err(CodecError::WrongFormat(
        "Bentley MicroStation DGN V7 or V8 signature is absent".into(),
    ))
}

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    if v8::is_v8_candidate(ctx, root)? {
        return decode_v8(ctx, root);
    }
    if let Some(tcb) = v7::parse_tcb(root) {
        return decode_v7(ctx, root, &tcb);
    }
    Err(CodecError::WrongFormat(
        "Bentley MicroStation DGN V7 or V8 signature is absent".into(),
    ))
}

fn decode_v7(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    tcb: &v7::V7Tcb,
) -> Result<Decoded, CodecError> {
    let mut losses: Vec<LossNote> = Vec::new();
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    let mut declared: Vec<(NonBlankString, String)> = Vec::new();
    let mut ir = CadIr::empty();
    let units = v7::resolve_working_units(tcb);

    insert_attr(
        &mut attributes,
        cadmpeg_core::nonblank_const!("dgn.version"),
        DgnVersion::V7.as_str().to_owned(),
    );
    insert_attr(
        &mut attributes,
        cadmpeg_core::nonblank_const!("dgn.v7.dimension"),
        tcb.dimension.to_string(),
    );
    declared.push((
        cadmpeg_core::nonblank_const!("dimension"),
        tcb.dimension.to_string(),
    ));
    insert_attr(
        &mut attributes,
        cadmpeg_core::nonblank_const!("dgn.v7.tcb_level"),
        tcb.level.to_string(),
    );
    insert_attr(
        &mut attributes,
        cadmpeg_core::nonblank_const!("dgn.v7.tcb_bytes"),
        tcb.element_len.to_string(),
    );
    insert_attr(
        &mut attributes,
        cadmpeg_core::nonblank_const!("dgn.v7.sub_per_master"),
        tcb.sub_per_master.to_string(),
    );
    insert_attr(
        &mut attributes,
        cadmpeg_core::nonblank_const!("dgn.v7.uor_per_sub"),
        tcb.uor_per_sub.to_string(),
    );
    insert_attr(
        &mut attributes,
        cadmpeg_core::nonblank_const!("dgn.v7.mm_per_master"),
        units.mm_per_master.to_string(),
    );
    if let Some(mu) = &tcb.master_unit_label {
        insert_attr(
            &mut attributes,
            cadmpeg_core::nonblank_const!("dgn.v7.master_unit"),
            mu.clone(),
        );
        declared.push((cadmpeg_core::nonblank_const!("master_unit"), mu.clone()));
    }
    if let Some(su) = &tcb.sub_unit_label {
        insert_attr(
            &mut attributes,
            cadmpeg_core::nonblank_const!("dgn.v7.sub_unit"),
            su.clone(),
        );
    }
    if let Some([x, y, z]) = tcb.global_origin_uor {
        insert_attr(
            &mut attributes,
            cadmpeg_core::nonblank_const!("dgn.v7.global_origin_uor"),
            format!("{x},{y},{z}"),
        );
    }
    if let Some([x, y, z]) = tcb.global_origin_master {
        insert_attr(
            &mut attributes,
            cadmpeg_core::nonblank_const!("dgn.v7.global_origin_master"),
            format!("{x},{y},{z}"),
        );
    }

    if !ctx.container_only() {
        if !units.unit_label_recognized {
            losses.push(DgnLossCode::MetadataUnreadable.note(
                "V7 TCB master unit label is missing or unrecognized; falling back to 1.0 mm per master unit",
            ));
        }
        if !units.scale_valid {
            losses.push(DgnLossCode::MetadataUnreadable.note(
                "V7 TCB working-unit product (sub_per_master * uor_per_sub) is zero or non-finite; falling back to 1.0 UOR per master unit",
            ));
        }

        let parsed = v7_elements::parse_elements(root, tcb, &mut losses);
        insert_attr(
            &mut attributes,
            cadmpeg_core::nonblank_const!("dgn.v7.element_count"),
            parsed.element_count.to_string(),
        );
        insert_attr(
            &mut attributes,
            cadmpeg_core::nonblank_const!("dgn.v7.graphic_element_count"),
            parsed.graphic_count.to_string(),
        );
        insert_attr(
            &mut attributes,
            cadmpeg_core::nonblank_const!("dgn.v7.deleted_element_count"),
            parsed.deleted_count.to_string(),
        );
        insert_attr(
            &mut attributes,
            cadmpeg_core::nonblank_const!("dgn.v7.color_table_present"),
            parsed.color_table_present.to_string(),
        );
        insert_attr(
            &mut attributes,
            cadmpeg_core::nonblank_const!("dgn.v7.has_eof_sentinel"),
            parsed.has_eof_sentinel.to_string(),
        );
        if !parsed.element_types.is_empty() {
            let types: Vec<String> = parsed.element_types.iter().map(u8::to_string).collect();
            insert_attr(
                &mut attributes,
                cadmpeg_core::nonblank_const!("dgn.v7.element_types"),
                types.join(","),
            );
        }

        let mut lower_failures = 0usize;
        let mut pending_notes: Vec<String> = Vec::new();
        if ctx.depth().scope().holds(ArenaClass::Model) && !parsed.elements.is_empty() {
            let lowered = v7_lower::lower_elements(
                ctx,
                &mut ir,
                &root_definition_id(),
                units,
                &parsed.color_table,
                &parsed.elements,
            )?;
            lower_failures = lowered.lower_failures;
            pending_notes = lowered.pending_notes;
            insert_attr(
                &mut attributes,
                cadmpeg_core::nonblank_const!("dgn.v7.lowered_bodies"),
                lowered.lowered_bodies.to_string(),
            );
            insert_attr(
                &mut attributes,
                cadmpeg_core::nonblank_const!("dgn.v7.lowered_point_clouds"),
                lowered.lowered_point_clouds.to_string(),
            );
            insert_attr(
                &mut attributes,
                cadmpeg_core::nonblank_const!("dgn.v7.lowered_tessellations"),
                lowered.lowered_tessellations.to_string(),
            );
            insert_attr(
                &mut attributes,
                cadmpeg_core::nonblank_const!("dgn.v7.lowered_annotations"),
                lowered.lowered_annotations.to_string(),
            );
            insert_attr(
                &mut attributes,
                cadmpeg_core::nonblank_const!("dgn.v7.lowered_occurrences"),
                lowered.lowered_occurrences.to_string(),
            );
        }

        if parsed.unsupported_count > 0 {
            let types: Vec<String> = parsed.unsupported_types.iter().map(u8::to_string).collect();
            losses.push(DgnLossCode::ElementsPending.note(format!(
                "V7 element stream contains {} unsupported graphic element(s) of type(s) {}",
                parsed.unsupported_count,
                types.join(",")
            )));
        }
        if parsed.malformed_count > 0 {
            losses.push(DgnLossCode::ElementsPending.note(format!(
                "V7 element stream contains {} malformed graphic element(s) that could not be decoded",
                parsed.malformed_count
            )));
        }
        for note in pending_notes {
            losses.push(DgnLossCode::ElementsPending.note(note));
        }
        if lower_failures > 0 {
            losses.push(DgnLossCode::ElementsPending.note(format!(
                "V7 element lowering skipped {lower_failures} graphic element(s) that could not be lowered into CADIR"
            )));
        }
    }

    ir.source = Some(SourceMeta::classified(
        dialect::layers(DgnVersion::V7, declared),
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

fn decode_v8(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let snapshot = v8::open(ctx, root)?;
    let mut ledger = StreamLedger::default();
    ledger.inventory_damaged(&snapshot, "dgn", &cadmpeg_ir::stream_name!("dgn:"))?;
    let mut losses: Vec<LossNote> =
        v8::deviation_losses(&snapshot, |id| ledger.failure(id).is_some()).collect();
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    let mut declared: Vec<(NonBlankString, String)> = Vec::new();
    let mut ir = CadIr::empty();

    insert_attr(
        &mut attributes,
        cadmpeg_core::nonblank_const!("dgn.version"),
        DgnVersion::V8.as_str().to_owned(),
    );

    if !ctx.container_only() {
        v8::read_headers(ctx, &snapshot, &mut attributes, &mut declared, &mut losses)?;
        v8::read_models(ctx, &snapshot, &mut attributes, &mut losses)?;
        let preview_attached = if ctx.depth().scope().holds(ArenaClass::Model) {
            v8::read_property_sets(ctx, &snapshot, &mut attributes, Some(&mut ir), &mut losses)?
        } else {
            v8::read_property_sets(ctx, &snapshot, &mut attributes, None, &mut losses)?
        };
        if preview_attached {
            // discarded-value: stating the root definition on `ir` is the whole effect
            let _ =
                ir.state_root_definition(ctx, root_definition_id(), ExternalDocument::default())?;
        }
        v8::record_pending_streams(&snapshot, &mut attributes, &mut losses);
    }

    ir.source = Some(SourceMeta::classified(
        dialect::layers(DgnVersion::V8, declared),
        attributes,
    ));
    let mut source_fidelity = SourceFidelity::for_root(root);
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
    body.losses = losses;
    GivenUpPart::commit_all(
        ledger.give_ups(ctx, false)?,
        ctx,
        &mut ir,
        &mut source_fidelity,
        &mut body.losses,
    )?;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}
