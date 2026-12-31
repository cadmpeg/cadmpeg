// SPDX-License-Identifier: Apache-2.0
//! Shared block, layout, and model-space ownership index built from
//! [`DwgDatabase`] before any geometry, solid, media, proxy, or annotation
//! mapping pass runs.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::ids::ProductDefinitionId;

use crate::ids;
use crate::model::{DwgDatabase, ObjectPayload, ObjectRecord};
use crate::record::CommonData;

/// Returns `true` when `name` is the model-space or a paper-space block name.
pub(crate) fn is_space_block_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("*MODEL_SPACE")
        || name
            .get(..12)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("*PAPER_SPACE"))
}

/// Classified block/layout ownership map shared across all mapping stages.
#[derive(Debug, Default)]
pub(crate) struct DefinitionIndex {
    pub(crate) model_space_h: u64,
    pub(crate) paper_space_h: u64,
    pub(crate) space_blocks: BTreeSet<u64>,
    pub(crate) layout_handle_by_block: BTreeMap<u64, u64>,
    pub(crate) def_by_block: BTreeMap<u64, ProductDefinitionId>,
}

impl DefinitionIndex {
    /// Classifies `*Model_Space`, paper-space layouts, and reusable blocks.
    pub(crate) fn build(db: &DwgDatabase, display_only: &BTreeSet<u64>) -> Self {
        let model_space_h = db.header.block_record_mspace.unwrap_or(0);
        let paper_space_h = db.header.block_record_pspace.unwrap_or(0);
        let mut space_blocks: BTreeSet<u64> = BTreeSet::new();
        let mut layout_handle_by_block: BTreeMap<u64, u64> = BTreeMap::new();
        if model_space_h != 0 {
            space_blocks.insert(model_space_h);
        }
        if paper_space_h != 0 {
            space_blocks.insert(paper_space_h);
        }
        for &idx in &db.layouts {
            let rec = &db.objects[idx.index()];
            if let ObjectPayload::Layout(lay) = &rec.payload {
                if !lay.name.eq_ignore_ascii_case("MODEL") {
                    if let Some(bh) = lay.block_header_handle.filter(|&h| h != 0) {
                        layout_handle_by_block.insert(bh, rec.handle);
                        space_blocks.insert(bh);
                    }
                }
            }
        }
        let mut block_handles: Vec<u64> = Vec::with_capacity(db.blocks.len());
        for &idx in &db.blocks {
            let rec = &db.objects[idx.index()];
            if let ObjectPayload::BlockHeader(entry) = &rec.payload {
                block_handles.push(rec.handle);
                if is_space_block_name(&entry.name) {
                    space_blocks.insert(rec.handle);
                    if entry
                        .name
                        .get(..12)
                        .is_some_and(|p| p.eq_ignore_ascii_case("*PAPER_SPACE"))
                    {
                        if let Some(lh) = entry.layout_handle.filter(|&h| h != 0) {
                            layout_handle_by_block.entry(rec.handle).or_insert(lh);
                        }
                    }
                }
            }
        }
        let mut def_by_block: BTreeMap<u64, ProductDefinitionId> = BTreeMap::new();
        let root_id = ids::root_definition_id();
        if model_space_h != 0 {
            def_by_block.insert(model_space_h, root_id);
        }
        for (&blk_h, &lay_h) in &layout_handle_by_block {
            if blk_h != model_space_h {
                def_by_block.insert(blk_h, ids::layout_definition_id(db.object_key(lay_h)));
            }
        }
        for blk_h in block_handles {
            if !space_blocks.contains(&blk_h) && !display_only.contains(&blk_h) {
                def_by_block.insert(blk_h, ids::block_definition_id(db.object_key(blk_h)));
            }
        }
        Self {
            model_space_h,
            paper_space_h,
            space_blocks,
            layout_handle_by_block,
            def_by_block,
        }
    }

    /// Returns the owning `ProductDefinitionId` for an entity record.
    pub(crate) fn owner_def_for_record(&self, rec: &ObjectRecord) -> ProductDefinitionId {
        if let CommonData::Entity(ent) = &rec.common {
            if let Some(oh) = ent.owner.filter(|&h| h != 0) {
                if oh == self.model_space_h {
                    return ids::root_definition_id();
                }
                if let Some(id) = self.def_by_block.get(&oh) {
                    return id.clone();
                }
                return ids::root_definition_id();
            }
            if ent.entmode == 1 && self.paper_space_h != 0 {
                if let Some(id) = self.def_by_block.get(&self.paper_space_h) {
                    return id.clone();
                }
            }
        }
        ids::root_definition_id()
    }

    /// Returns `true` when `owner_h` names a reusable block definition rather
    /// than model space or a paper-space layout.
    pub(crate) fn is_reusable_block_owner(&self, owner_h: u64) -> bool {
        owner_h != 0
            && owner_h != self.model_space_h
            && !self.space_blocks.contains(&owner_h)
            && self.def_by_block.contains_key(&owner_h)
    }
}
