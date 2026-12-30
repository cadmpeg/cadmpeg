// SPDX-License-Identifier: Apache-2.0
//! IDF container inspection and document decode into [`cadmpeg_ir::CadIr`].

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::container::{ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{CadIr, ContainerKind, ContainerSummary, SourceFidelity};

use crate::dialect;
use crate::lower;
use crate::parser::{self, OutlineSectionKind, ParsedIdf, MAX_PARSE_WORK};

pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let work = work_budget(root.window().len())?;
    let parsed = parser::parse(ctx, root, false, &work)?;
    let declared = parsed.declared_entries();

    let entries = parsed
        .sections
        .iter()
        .map(|sec| {
            let mut attrs = BTreeMap::new();
            attrs.insert("records".to_owned(), sec.record_count.to_string());
            attrs.insert("closed".to_owned(), sec.closed.to_string());
            ContainerEntry {
                name: sec.name.clone(),
                role: section_role(&sec.name),
                storage: EntryStorage::verbatim(VerbatimLabel::Stored, 0),
                attributes: attrs,
            }
        })
        .collect();

    let notes = vec![format!(
        "IDF {} {} ({} section(s), {} outline(s), {} hole(s), {} placement(s), {} footprint(s))",
        parsed.header.file_kind.label(),
        parsed.header.version_raw,
        parsed.sections.len(),
        parsed.outlines.len(),
        parsed.drilled_holes.len(),
        parsed.placements.len(),
        parsed.footprints.len(),
    )];

    Ok(ContainerSummary::new(
        dialect::layers(parsed.header.file_kind, parsed.header.version, declared),
        ContainerKind::Flat,
        entries,
        parsed.losses,
        notes,
    ))
}

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let work = work_budget(root.window().len())?;
    let parsed = parser::parse(ctx, root, ctx.container_only(), &work)?;
    let declared = parsed.declared_entries();
    let mut losses = parsed.losses.clone();
    let mut attributes = build_source_attributes(&parsed, ctx.container_only());

    let mut ir = CadIr::empty();
    let transferred = if ctx.container_only() {
        false
    } else {
        let emitted = lower::lower(ctx, &parsed, &mut ir, &mut losses)?;
        attributes.insert(
            cadmpeg_core::nonblank_const!("idf.lowered_sketch_count"),
            ir.design.sketches.len().to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("idf.lowered_sketch_entity_count"),
            ir.design.sketch_entities.len().to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("idf.lowered_occurrence_count"),
            ir.model.occurrences.len().to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("idf.lowered_body_count"),
            ir.geometry.bodies.len().to_string(),
        );
        emitted
    };

    ir.source = Some(SourceMeta::classified(
        dialect::layers(parsed.header.file_kind, parsed.header.version, declared),
        attributes,
    ));
    let source_fidelity = SourceFidelity::for_root(root);
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), transferred));
    body.losses = losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

fn work_budget(len: usize) -> Result<WorkBudget, CodecError> {
    let scaled = len
        .checked_mul(2)
        .ok_or_else(|| CodecError::Malformed("IDF input length overflow".to_owned()))?;
    Ok(WorkBudget::new(MAX_PARSE_WORK.max(scaled)))
}

fn build_source_attributes(
    parsed: &ParsedIdf,
    container_only: bool,
) -> BTreeMap<NonBlankString, String> {
    let mut attrs = BTreeMap::new();
    attrs.insert(
        cadmpeg_core::nonblank_const!("idf.file_type"),
        parsed.header.file_kind.label().to_owned(),
    );
    attrs.insert(
        cadmpeg_core::nonblank_const!("idf.version"),
        parsed.header.version_raw.clone(),
    );
    attrs.insert(
        cadmpeg_core::nonblank_const!("idf.version_class"),
        parsed.header.version.label().to_owned(),
    );
    if let Some(sys) = &parsed.header.source_system {
        attrs.insert(
            cadmpeg_core::nonblank_const!("idf.source_system"),
            sys.clone(),
        );
    }
    if let Some(date) = &parsed.header.date {
        attrs.insert(cadmpeg_core::nonblank_const!("idf.date"), date.clone());
    }
    if let Some(file_ver) = parsed.header.file_version {
        attrs.insert(
            cadmpeg_core::nonblank_const!("idf.file_version"),
            file_ver.to_string(),
        );
    }
    if let Some(board_name) = &parsed.header.board_name {
        attrs.insert(
            cadmpeg_core::nonblank_const!("idf.board_name"),
            board_name.clone(),
        );
    }
    if let Some(units) = parsed.header.units {
        attrs.insert(
            cadmpeg_core::nonblank_const!("idf.units"),
            units.label().to_owned(),
        );
        attrs.insert(
            cadmpeg_core::nonblank_const!("idf.unit_scale_mm"),
            units.to_mm().to_string(),
        );
    }
    attrs.insert(
        cadmpeg_core::nonblank_const!("idf.section_count"),
        parsed.sections.len().to_string(),
    );
    if !parsed.sections.is_empty() {
        let names = parsed
            .sections
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>()
            .join(",");
        attrs.insert(cadmpeg_core::nonblank_const!("idf.sections"), names);
    }

    if !container_only {
        let board_outlines = parsed
            .outlines
            .iter()
            .filter(|o| {
                matches!(
                    o.kind,
                    OutlineSectionKind::BoardOutline | OutlineSectionKind::PanelOutline
                )
            })
            .count();
        let keepouts = parsed
            .outlines
            .iter()
            .filter(|o| o.kind.is_ecad_constraint())
            .count();
        attrs.insert(
            cadmpeg_core::nonblank_const!("idf.outline_count"),
            parsed.outlines.len().to_string(),
        );
        attrs.insert(
            cadmpeg_core::nonblank_const!("idf.board_outline_count"),
            board_outlines.to_string(),
        );
        attrs.insert(
            cadmpeg_core::nonblank_const!("idf.keepout_region_count"),
            keepouts.to_string(),
        );
        attrs.insert(
            cadmpeg_core::nonblank_const!("idf.drilled_hole_count"),
            parsed.drilled_holes.len().to_string(),
        );
        attrs.insert(
            cadmpeg_core::nonblank_const!("idf.placement_count"),
            parsed.placements.len().to_string(),
        );
        attrs.insert(
            cadmpeg_core::nonblank_const!("idf.footprint_count"),
            parsed.footprints.len().to_string(),
        );
        if !parsed.notes.is_empty() {
            attrs.insert(
                cadmpeg_core::nonblank_const!("idf.note_count"),
                parsed.notes.len().to_string(),
            );
        }
        if !parsed.unknown_sections.is_empty() {
            attrs.insert(
                cadmpeg_core::nonblank_const!("idf.unknown_section_count"),
                parsed.unknown_sections.len().to_string(),
            );
        }
    }

    attrs
}

fn section_role(name: &str) -> ContainerRole {
    match name {
        "HEADER" | "NOTES" => ContainerRole::Metadata,
        "BOARD_OUTLINE" | "PANEL_OUTLINE" | "OTHER_OUTLINE" | "ROUTE_OUTLINE" | "PLACE_OUTLINE"
        | "ROUTE_KEEPOUT" | "VIA_KEEPOUT" | "PLACE_KEEPOUT" | "PLACE_REGION" | "DRILLED_HOLES"
        | "PLACEMENT" | "ELECTRICAL" | "MECHANICAL" => ContainerRole::ModelData,
        _ => ContainerRole::Auxiliary,
    }
}
