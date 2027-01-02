// SPDX-License-Identifier: Apache-2.0
//! Top-level orchestration for `AutoCAD` `.dwg` solids, regions, bodies,
//! ACIS-backed surfaces, solid history, and associative surface definitions.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

pub(crate) mod decode_acis;
pub(crate) mod history;
pub(crate) mod parser;
pub(crate) mod scale;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::CadIr;

use crate::acds::AcdsStorage;
use crate::entities::solids::decode_acis::{
    decode_acis_stream, omit_inconsistent_pcurves, DrawingScale, SolidSink,
};
use crate::entities::solids::history::SolidHistoryData;
use crate::entities::solids::parser::{AcisPayload, SolidEntityData};
use crate::ids;
use crate::loss::DwgLossCode;
use crate::model::{DwgDatabase, ObjectPayload};

/// Aggregate statistics emitted as document attributes after mapping solids.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SolidsStats {
    pub(crate) entities_seen: usize,
    pub(crate) bodies_emitted: usize,
    pub(crate) regions_emitted: usize,
    pub(crate) surfaces_emitted: usize,
    pub(crate) empty_entities: usize,
    pub(crate) failed_entities: usize,
    pub(crate) wire_bodies: usize,
    pub(crate) acds_asm_matched: usize,
    pub(crate) acds_asm_unmatched: usize,
    pub(crate) acds_thumbnails: usize,
    pub(crate) acds_blob_pages: usize,
    pub(crate) history_records: usize,
    pub(crate) assoc_surface_records: usize,
}

/// Decodes all parsed `3DSOLID`, `REGION`, `BODY`, and surface entities in `db`
/// into exact neutral B-rep bodies attached once to their owning block or space.
pub(crate) fn map_solids(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    db: &DwgDatabase,
    acds: Option<&AcdsStorage<'_>>,
    display_only: &BTreeSet<u64>,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<SolidsStats, CodecError> {
    let mut stats = SolidsStats::default();
    let (_, _, mm_per_unit, units_unstated) = db.resolved_units();
    let mut consumed_acds_handles = BTreeSet::new();
    let mut attached_bodies = BTreeSet::new();
    let mut history_counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut assoc_counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut decoded_sources: Vec<(
        String,
        crate::entities::solids::parser::SolidEntityKind,
        u64,
    )> = Vec::new();
    let mut surface_tail_count = 0_usize;

    if let Some(storage) = acds {
        stats.acds_thumbnails = storage.thumbnail_count;
        stats.acds_blob_pages = storage.blob_page_count;
        for (label, count) in &storage.other_records {
            if label != "AcDb_Thumbnail_Schema" {
                losses.push(DwgLossCode::AcisStorageOtherRecord.note(format!(
                    "AcDb:AcDsPrototype_1b contains {count} auxiliary record(s) of kind {label}"
                )));
            }
        }
    }

    // Build owner-handle lookup for existing block/layout product definitions.
    let model_space_handle = db.header.block_record_mspace.filter(|&h| h != 0);
    let paper_space_handle = db.header.block_record_pspace.filter(|&h| h != 0);
    let mut block_names: HashMap<u64, (String, Option<u64>)> = HashMap::new();
    for &blk_idx in &db.blocks {
        if let Some(rec) = db.objects.get(blk_idx.index()) {
            if let ObjectPayload::BlockHeader(entry) = &rec.payload {
                block_names.insert(rec.handle, (entry.name.clone(), entry.layout_handle));
            }
        }
    }
    let mut layout_by_block: HashMap<u64, u64> = HashMap::new();
    for &lay_idx in &db.layouts {
        if let Some(rec) = db.objects.get(lay_idx.index()) {
            if let ObjectPayload::Layout(lay) = &rec.payload {
                if !lay.name.eq_ignore_ascii_case("MODEL") {
                    if let Some(bh) = lay.block_header_handle.filter(|&h| h != 0) {
                        layout_by_block.insert(bh, rec.handle);
                    }
                }
            }
        }
    }

    let mut def_index: HashMap<ProductDefinitionId, usize> = ir
        .model
        .product_definitions
        .iter()
        .enumerate()
        .map(|(i, pd)| (pd.id.clone(), i))
        .collect();

    for rec in &db.objects {
        if let ObjectPayload::Slice(boxed) = &rec.payload {
            if let Some(hist) = boxed.downcast_ref::<SolidHistoryData>() {
                if hist.kind.is_assoc_surface() {
                    stats.assoc_surface_records =
                        stats.assoc_surface_records.checked_add(1).ok_or_else(|| {
                            CodecError::Malformed("assoc surface count overflow".to_owned())
                        })?;
                    let count = assoc_counts.entry(hist.kind.label()).or_insert(0);
                    *count = count.checked_add(1).ok_or_else(|| {
                        CodecError::Malformed("assoc surface kind count overflow".to_owned())
                    })?;
                } else {
                    stats.history_records =
                        stats.history_records.checked_add(1).ok_or_else(|| {
                            CodecError::Malformed("solid history count overflow".to_owned())
                        })?;
                    let count = history_counts.entry(hist.kind.label()).or_insert(0);
                    *count = count.checked_add(1).ok_or_else(|| {
                        CodecError::Malformed("solid history kind count overflow".to_owned())
                    })?;
                }
                continue;
            }
            let Some(solid) = boxed.downcast_ref::<SolidEntityData>() else {
                continue;
            };
            if let Some(oh) = solid.owner_handle.or_else(|| rec.common.owner()) {
                if display_only.contains(&oh) {
                    continue;
                }
            }
            stats.entities_seen = stats
                .entities_seen
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("solid entity count overflow".to_owned()))?;
            if solid.surface_tail_unparsed {
                surface_tail_count = surface_tail_count.checked_add(1).ok_or_else(|| {
                    CodecError::Malformed("surface tail count overflow".to_owned())
                })?;
            }

            let external_payload = if matches!(solid.acis, AcisPayload::ExternalAcDs) {
                acds.and_then(|s| s.asm_bytes_for_handle(solid.handle))
                    .map(|bytes| -> Result<AcisPayload, CodecError> {
                        consumed_acds_handles.insert(solid.handle);
                        stats.acds_asm_matched =
                            stats.acds_asm_matched.checked_add(1).ok_or_else(|| {
                                CodecError::Malformed("AcDs match count overflow".to_owned())
                            })?;
                        Ok(AcisPayload::SabV2(bytes.to_vec()))
                    })
                    .transpose()?
            } else {
                None
            };

            let payload = match (&solid.acis, external_payload.as_ref()) {
                (AcisPayload::ExternalAcDs, Some(ext)) => ext,
                (AcisPayload::ExternalAcDs, None) => {
                    stats.empty_entities =
                        stats.empty_entities.checked_add(1).ok_or_else(|| {
                            CodecError::Malformed("empty solid count overflow".to_owned())
                        })?;
                    losses.push(DwgLossCode::SolidEmpty.note(format!(
                        "{} handle 0x{:x} has no ACIS/ASM stream in AcDb:AcDsPrototype_1b",
                        solid.kind.label(),
                        solid.handle
                    )));
                    continue;
                }
                (AcisPayload::Empty, _) => {
                    stats.empty_entities =
                        stats.empty_entities.checked_add(1).ok_or_else(|| {
                            CodecError::Malformed("empty solid count overflow".to_owned())
                        })?;
                    losses.push(DwgLossCode::SolidEmpty.note(format!(
                        "{} handle 0x{:x} declares empty ACIS geometry",
                        solid.kind.label(),
                        solid.handle
                    )));
                    continue;
                }
                (inline, _) => inline,
            };

            let summary = decode_acis_stream(
                ctx,
                ir,
                solid.handle,
                solid.kind,
                payload,
                DrawingScale {
                    mm_per_unit,
                    units_unstated,
                },
                SolidSink { losses, given_up },
            )?;

            let Some(summary) = summary else {
                stats.failed_entities = stats.failed_entities.checked_add(1).ok_or_else(|| {
                    CodecError::Malformed("failed solid count overflow".to_owned())
                })?;
                continue;
            };
            decoded_sources.push((
                format!("dwg:brep/h{:x}/", solid.handle),
                solid.kind,
                solid.handle,
            ));

            if solid.kind.is_region() && summary.region_non_sheet > 0 {
                losses.push(DwgLossCode::AcisDecodePartial.note(format!(
                    "REGION handle 0x{:x} classified {} body(s) as non-sheet",
                    solid.handle, summary.region_non_sheet
                )));
            }

            let entmode = match &rec.common {
                crate::record::CommonData::Entity(e) => e.entmode,
                crate::record::CommonData::Object(_) => 0,
            };
            let effective_owner = solid.owner_handle.filter(|&h| h != 0).or(if entmode == 1 {
                paper_space_handle
            } else {
                None
            });
            let owner_def_id = resolve_owner_definition_id(
                db,
                effective_owner,
                model_space_handle,
                &block_names,
                &layout_by_block,
            );
            let owner_idx = ensure_owner_definition(
                ir,
                &mut def_index,
                owner_def_id,
                effective_owner,
                &block_names,
            );

            for body_id in summary.body_ids {
                if attached_bodies.insert(body_id.clone()) {
                    if let Some(pd) = ir.model.product_definitions.get_mut(owner_idx) {
                        pd.bodies.push(body_id);
                    }
                    stats.bodies_emitted =
                        stats.bodies_emitted.checked_add(1).ok_or_else(|| {
                            CodecError::Malformed("solid body count overflow".to_owned())
                        })?;
                    if solid.kind.is_region() {
                        stats.regions_emitted =
                            stats.regions_emitted.checked_add(1).ok_or_else(|| {
                                CodecError::Malformed("region count overflow".to_owned())
                            })?;
                    } else if solid.kind.is_surface() {
                        stats.surfaces_emitted =
                            stats.surfaces_emitted.checked_add(1).ok_or_else(|| {
                                CodecError::Malformed("surface count overflow".to_owned())
                            })?;
                    }
                }
            }
            stats.wire_bodies = stats
                .wire_bodies
                .checked_add(summary.wire_body_count)
                .ok_or_else(|| CodecError::Malformed("wire body count overflow".to_owned()))?;
        }
    }

    omit_inconsistent_pcurves(ctx, ir, &decoded_sources, losses)?;

    if let Some(storage) = acds {
        let unmatched = storage
            .asm_handle_count()
            .checked_sub(consumed_acds_handles.len())
            .ok_or_else(|| CodecError::Malformed("AcDs unmatched count underflow".to_owned()))?;
        if unmatched > 0 {
            stats.acds_asm_unmatched = unmatched;
            losses.push(DwgLossCode::AcisStorageOtherRecord.note(format!(
                "AcDb:AcDsPrototype_1b contains {unmatched} ACIS/ASM payload(s) with no matching solid entity"
            )));
        }
    }

    if surface_tail_count > 0 {
        losses.push(DwgLossCode::AssocSurfaceNotTransferred.note(format!(
            "{surface_tail_count} surface entity(s) kept their exact B-rep; procedural sweep/revolve/loft options were not transferred"
        )));
    }

    for (label, count) in history_counts {
        losses.push(DwgLossCode::SolidHistoryNotTransferred.note(format!(
            "{count} {label} solid-history object(s) not transferred as design history"
        )));
    }
    for (label, count) in assoc_counts {
        losses.push(DwgLossCode::AssocSurfaceNotTransferred.note(format!(
            "{count} {label} associative surface action object(s) not transferred as design history"
        )));
    }

    Ok(stats)
}

fn resolve_owner_definition_id(
    db: &DwgDatabase,
    owner_handle: Option<u64>,
    model_space_handle: Option<u64>,
    block_names: &HashMap<u64, (String, Option<u64>)>,
    layout_by_block: &HashMap<u64, u64>,
) -> ProductDefinitionId {
    let Some(owner) = owner_handle.filter(|&h| h != 0) else {
        return ids::root_definition_id();
    };
    if model_space_handle == Some(owner) {
        return ids::root_definition_id();
    }
    if let Some(&lh) = layout_by_block.get(&owner) {
        return ids::layout_definition_id(db.object_key(lh));
    }
    if let Some((name, layout_handle)) = block_names.get(&owner) {
        if name.eq_ignore_ascii_case("*Model_Space") {
            return ids::root_definition_id();
        }
        if let Some(lh) = layout_handle.filter(|&h| h != 0) {
            if name
                .get(..12)
                .is_some_and(|p| p.eq_ignore_ascii_case("*PAPER_SPACE"))
            {
                return ids::layout_definition_id(db.object_key(lh));
            }
        }
        return ids::block_definition_id(db.object_key(owner));
    }
    ids::root_definition_id()
}

fn ensure_owner_definition(
    ir: &mut CadIr,
    def_index: &mut HashMap<ProductDefinitionId, usize>,
    id: ProductDefinitionId,
    owner_handle: Option<u64>,
    block_names: &HashMap<u64, (String, Option<u64>)>,
) -> usize {
    if let Some(&idx) = def_index.get(&id) {
        return idx;
    }
    let source_name = owner_handle
        .and_then(|h| block_names.get(&h))
        .map(|(n, _)| n.clone());
    let unit_system = ir
        .model
        .product_definitions
        .first()
        .and_then(|p| p.units.clone());
    let pd = ProductDefinition {
        kind: None,
        source_name,
        units: unit_system,
        ..ProductDefinition::new(id.clone(), Storage::Embedded)
    };
    let idx = ir.model.product_definitions.len();
    ir.model.product_definitions.push(pd);
    def_index.insert(id, idx);
    idx
}
