// SPDX-License-Identifier: Apache-2.0
//! Ordered vertex slot table for one dual face during topology reconstruction.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

#[derive(Clone)]
pub(super) struct FaceSlots {
    vertices: Vec<Option<usize>>,
    empty: usize,
}

impl FaceSlots {
    pub(super) fn new(ctx: &DecodeContext<'_>, degree: usize) -> Result<Self, CodecError> {
        Ok(Self {
            vertices: ctx.alloc_filled(degree, None, "JT face vertex slots")?,
            empty: degree,
        })
    }

    pub(super) fn fill(&mut self, slot: usize, value: usize) -> Option<()> {
        match self.vertices.get_mut(slot)? {
            target @ None => {
                let next_empty = self.empty.checked_sub(1)?;
                *target = Some(value);
                self.empty = next_empty;
            }
            Some(existing) if *existing == value => {}
            Some(_) => return None,
        }
        Some(())
    }

    pub(super) fn empty(&self) -> usize {
        self.empty
    }
}

impl std::ops::Deref for FaceSlots {
    type Target = [Option<usize>];

    fn deref(&self) -> &Self::Target {
        &self.vertices
    }
}
