// SPDX-License-Identifier: Apache-2.0
//! Historical topology selections, recipe operands, and incidence records.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RecipeOperandFrame {
    chain: RecordFrameChain,
    recipe_index_delta: u32,
    recipe_record_byte_offset: u64,
    next_byte_offset: u64,
}

impl RecipeOperandFrame {
    pub(super) fn try_new(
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

    pub(super) fn record_index(&self) -> u32 {
        self.chain.index(0)
    }

    pub(super) fn byte_offset(&self) -> u64 {
        self.chain.offset(0)
    }

    pub(super) fn recipe_record_index(&self) -> u32 {
        self.chain.index(self.recipe_index_delta)
    }

    pub(super) fn recipe_record_byte_offset(&self) -> u64 {
        self.recipe_record_byte_offset
    }

    pub(super) fn recipe_prefix_offset(&self) -> u64 {
        self.recipe_record_byte_offset
            .checked_add(11)
            .unwrap_or(self.recipe_record_byte_offset)
    }

    pub(super) fn next_byte_offset(&self) -> u64 {
        self.next_byte_offset
    }
}
