// SPDX-License-Identifier: Apache-2.0
//! Historical topology selections, recipe operands, and incidence records.

pub mod body_recipe;
pub mod construction;
pub mod edge_identity;
pub mod edge_recipe;
pub mod entity_selection;
pub mod extrude_selection;
pub mod face;
pub mod fillet;
pub mod historical_context;
pub mod sketch_profile;

use crate::records::frame_chain::RecordFrameChain;
use fillet::HistoricalBinding;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecipeOperandFrame {
    pub(crate) chain: RecordFrameChain,
    pub(crate) recipe_index_delta: u32,
    pub(crate) recipe_record_byte_offset: u64,
    pub(crate) next_byte_offset: u64,
}

impl RecipeOperandFrame {
    pub(crate) fn try_new(
        record_index: u32,
        byte_offset: u64,
        recipe_index_delta: u32,
        recipe_record_byte_offset: u64,
        next_byte_offset: u64,
    ) -> Result<Self, String> {
        let chain = RecordFrameChain::try_new(record_index, byte_offset, recipe_index_delta, 0)?;
        Ok(Self {
            chain,
            recipe_index_delta,
            recipe_record_byte_offset,
            next_byte_offset,
        })
    }

    pub(crate) fn record_index(&self) -> u32 {
        self.chain.index(0)
    }

    pub(crate) fn byte_offset(&self) -> u64 {
        self.chain.offset(0)
    }

    pub(crate) fn recipe_record_index(&self) -> u32 {
        self.chain.index(self.recipe_index_delta)
    }

    pub(crate) fn recipe_record_byte_offset(&self) -> u64 {
        self.recipe_record_byte_offset
    }

    pub(crate) fn recipe_prefix_offset(&self) -> u64 {
        self.recipe_record_byte_offset + 11
    }

    pub(crate) fn next_byte_offset(&self) -> u64 {
        self.next_byte_offset
    }
}

#[derive(Serialize)]
pub(crate) struct LocalIdentityWireRef<'a> {
    pub(crate) id: &'a str,
    pub(crate) group_record_index: u32,
    pub(crate) group_member_ordinal: u32,
    pub(crate) record_index: u32,
    pub(crate) byte_offset: u64,
    pub(crate) class_tag: &'a str,
    pub(crate) local_id: u64,
    pub(crate) local_id_offset: u64,
    pub(crate) asset_id: &'a str,
    pub(crate) asset_id_offset: u64,
    pub(crate) context_id: &'a str,
    pub(crate) context_id_offset: u64,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub(crate) historical: Option<&'a HistoricalBinding>,
}
