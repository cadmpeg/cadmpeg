// SPDX-License-Identifier: Apache-2.0
//! The session context, model index and work slice one item measures under.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::index::ModelIndex;

use crate::budget::ItemBudget;
use crate::failure::{Measure, MeasureFailure};
use crate::reason::UnavailableReason;

/// What a measurement computes for each face and edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Work {
    /// Every quantity of a face or edge row.
    Row,
    /// Quantities needed to assemble body rows: area, box, full flux,
    /// orientation and witnesses, without face-only carrier or extent rows.
    Body,
    /// What orientation findings read: boundaries, regions and orientation
    /// readings, edge lengths, and, for a face that needs fluxes, its area
    /// readings and fluxes.
    Orientation,
    /// What body boxes read: edge boxes and lengths, boundaries, regions,
    /// orientation readings and witnesses.
    Box,
}

/// What one item's evaluator calls run under.
#[derive(Clone, Copy)]
pub(crate) struct Eval<'a, 'ir> {
    pub(crate) ctx: &'a DecodeContext<'a>,
    pub(crate) index: &'a ModelIndex<'ir>,
    pub(crate) work: &'a ItemBudget<'a>,
}

impl Eval<'_, '_> {
    /// Charge `units` of work to the item slice.
    #[inline]
    pub(crate) fn charge(&self, units: usize) -> Measure<()> {
        self.work.charge(units)
    }

    /// Work units consumed since an earlier `self.work.slice().consumed()` reading.
    #[inline]
    pub(crate) fn consumed_since(&self, before: usize) -> Measure<usize> {
        self.work
            .slice()
            .consumed()
            .checked_sub(before)
            .ok_or_else(|| {
                MeasureFailure::unavailable(
                    UnavailableReason::EvaluationNoValue,
                    None,
                    "work consumption moved backward",
                )
            })
    }
}
