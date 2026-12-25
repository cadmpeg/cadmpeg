// SPDX-License-Identifier: Apache-2.0
//! The contours of a sketch, and whether a feature uses each of them.

use std::collections::BTreeSet;

use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::regions::chains::{chains, Chain};
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::math::Point2;

use super::record::{SketchRecord, Unread};

/// A point within this of an end or of a center lies there: the linear
/// tolerance of a model.
pub(super) const POINT_MM: f64 = 1.0e-3;

/// The curves of a contour.
enum Contour<'s> {
    /// One run of curves. A feature that uses one of them uses each.
    Run(Vec<&'s SketchEntityId>),
    /// Curves with a joint of more than two. A feature can use a part of them.
    Branched(Vec<&'s SketchEntityId>),
}

/// Whether a feature whose profile is `sketch` uses each of its contours. The
/// feature generates a face or an edge from each element of `generators`. A
/// feature uses the only run of a sketch, and a run from which it generates.
pub(crate) fn each_used(sketch: &SketchRecord, generators: &BTreeSet<&SketchEntityId>) -> bool {
    match contours(sketch).as_deref() {
        None | Some([]) => false,
        Some([Contour::Run(_)]) => true,
        Some(contours) => contours.iter().all(|contour| match contour {
            Contour::Run(curves) => curves.iter().any(|curve| generators.contains(curve)),
            Contour::Branched(curves) => curves.iter().all(|curve| generators.contains(curve)),
        }),
    }
}

/// The contours of the curves that a profile uses. `None` where a curve, its
/// mark, or its ends are not read.
fn contours(sketch: &SketchRecord) -> Option<Vec<Contour<'_>>> {
    if sketch.unread == Unread::Curve || !sketch.splines.is_empty() {
        return None;
    }
    let curves = sketch
        .curves
        .iter()
        .map(|curve| (&curve.id, Some(&curve.curve), curve.construction));
    let projections = sketch
        .projections
        .iter()
        .map(|element| (&element.id, element.curve.as_ref(), element.construction));
    let mut contours = Vec::new();
    let mut joints = PointGrid::<Point2, 2>::new(POINT_MM);
    let (mut open, mut ends) = (Vec::new(), Vec::new());
    for (id, curve, construction) in curves.chain(projections) {
        let curve = curve?;
        if matches!(curve, PlanarCurve::Point(_)) || construction? {
            continue;
        }
        if curve.closes() {
            contours.push(Contour::Run(vec![id]));
        } else {
            open.push(id);
            ends.push(curve.ends()?.map(|end| joints.weld(end.get())));
        }
    }
    contours.extend(chains(&ends).into_iter().map(|chain| match chain {
        Chain::Closed(links) | Chain::Open(links) => {
            Contour::Run(links.iter().map(|link| open[link.curve]).collect())
        }
        Chain::Branched(curves) => {
            Contour::Branched(curves.into_iter().map(|curve| open[curve]).collect())
        }
    }));
    Some(contours)
}

#[cfg(test)]
mod tests;
