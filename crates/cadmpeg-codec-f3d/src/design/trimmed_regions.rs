// SPDX-License-Identifier: Apache-2.0
//! Neutral regions of the trimmed boundaries that the profile binders find.

use super::profiles::SketchProfileBoundaryUse;
use super::sketches::SketchEntity;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::regions::Arrangements;
use cadmpeg_ir::design::selection::SketchRegion;
use std::ops::Deref;

/// The arrangements of the planar sketches of one document.
#[derive(Debug)]
pub(crate) struct TrimmedRegions {
    /// The linear tolerance of the document, in millimetres.
    tolerance: f64,
    neutral: Arrangements,
    /// The arrangements at the tolerance of the document, where that joins
    /// more points than the neutral one.
    coarse: Option<Arrangements>,
}

impl TrimmedRegions {
    pub(crate) fn within(tolerance: f64) -> Self {
        let neutral = Arrangements::default();
        let coarse = Arrangements::within(tolerance);
        Self {
            tolerance,
            coarse: (coarse.tolerance() > neutral.tolerance()).then_some(coarse),
            neutral,
        }
    }

    pub(crate) fn tolerance(&self) -> f64 {
        self.tolerance
    }

    /// The region that `outer` and `holes` bound in `sketch`, where each use
    /// runs whole pieces of its curve. The neutral tolerance comes first,
    /// because a reader of the region cuts the curves again at it.
    pub(crate) fn region<H>(
        &self,
        entities: &[SketchEntity],
        sketch: &SketchId,
        outer: &[SketchProfileBoundaryUse],
        holes: &[H],
    ) -> Option<SketchRegion>
    where
        H: Deref<Target = [SketchProfileBoundaryUse]>,
    {
        [Some(&self.neutral), self.coarse.as_ref()]
            .into_iter()
            .flatten()
            .find_map(|arrangements| {
                let arrangement = arrangements.get(entities, sketch).ok()?;
                arrangement.region(outer, holes).ok()
            })
    }
}

#[cfg(test)]
mod tests;
