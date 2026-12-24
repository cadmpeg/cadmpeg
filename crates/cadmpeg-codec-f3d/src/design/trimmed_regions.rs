// SPDX-License-Identifier: Apache-2.0
//! Neutral regions of the trimmed boundaries that the profile binders find.

use super::geometry::whole_curve_range;
use super::profiles::SketchProfileBoundaryUse;
use super::sketches::{SketchEntity, SketchGeometry};
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::regions::Arrangements;
use cadmpeg_ir::design::selection::{BoundaryUse, SketchRegion};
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
    /// because a reader of the region cuts the curves again at it. Rings that
    /// name an ellipse and use every curve whole need no arrangement.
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
            .or_else(|| whole_ellipse_region(entities, sketch, outer, holes))
    }
}

/// The region of rings that name an ellipse and use every curve whole. `None`
/// for any other rings.
fn whole_ellipse_region<H>(
    entities: &[SketchEntity],
    sketch: &SketchId,
    outer: &[SketchProfileBoundaryUse],
    holes: &[H],
) -> Option<SketchRegion>
where
    H: Deref<Target = [SketchProfileBoundaryUse]>,
{
    let mut names_ellipse = false;
    let mut whole_ring = |ring: &[SketchProfileBoundaryUse]| {
        ring.iter()
            .map(|usage| {
                let entity = entities
                    .iter()
                    .find(|entity| entity.sketch == *sketch && *entity.id() == usage.entity)?;
                names_ellipse |= matches!(
                    entity.geometry,
                    SketchGeometry::Curve(PlanarCurve::Ellipse { .. })
                );
                (whole_curve_range(&entity.geometry)? == usage.parameter_range.endpoints())
                    .then(|| BoundaryUse::whole(usage.entity.clone()))
            })
            .collect::<Option<Vec<_>>>()
    };
    let region = SketchRegion {
        outer: whole_ring(outer)?,
        holes: holes
            .iter()
            .map(|hole| whole_ring(hole))
            .collect::<Option<_>>()?,
    };
    names_ellipse.then_some(region)
}

#[cfg(test)]
mod tests;
