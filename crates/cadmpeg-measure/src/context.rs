// SPDX-License-Identifier: Apache-2.0
//! The session context, model index and work slice one item measures under.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::index::ModelIndex;

use crate::budget::ItemBudget;
use crate::failure::Measure;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Work {
    Row,
    Body,
    Orientation,
    Box,
}

#[derive(Clone, Copy)]
pub(crate) struct Eval<'a, 'ir> {
    pub(crate) ctx: &'a DecodeContext<'a>,
    pub(crate) index: &'a ModelIndex<'ir>,
    pub(crate) work: &'a ItemBudget<'a>,
}

impl Eval<'_, '_> {
    #[inline]
    pub(crate) fn charge(&self, units: usize) -> Measure<()> {
        self.work.charge(units)
    }
}
