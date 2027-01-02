// SPDX-License-Identifier: Apache-2.0
//! The place of a hem's fold against its edge, on the end of a base flange of
//! an open profile.
//!
//! The sheet of such a flange ends at the open ends of its profile sketch, and
//! the final body states the fold. A fold whose outer face reaches the end is
//! tangent to the side face, and a fold that starts at the end is at the edge.

use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ops::sheet_metal::BendPosition;
use cadmpeg_ir::design::ops::sketch::{Planar, PlanarCurve, SketchEntity};
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::math::{Point2, Point3, Vector3};

use super::{cylinder, edges, planes_beside, Inputs, EPS_END, EPS_PARALLEL};
use crate::design_read::DesignRead;
use crate::design_v11::edge_flange::SketchFrame;
use crate::resolved_features::base_flanges::BaseFlange;
use crate::resolved_features::hems::{Edge, Fold, MadeFace, CLOSING_FACE};
use crate::sole::sole;

/// What the place of a fold is read from besides the body.
pub(in crate::design_v11) struct Sketches<'a> {
    pub(in crate::design_v11) base_flanges: &'a [BaseFlange],
    pub(in crate::design_v11) entities: &'a [SketchEntity<Planar>],
    pub(in crate::design_v11) stated: &'a DesignRead,
}

/// The place of the fold of a hem that folds `edge`.
pub(super) fn place(
    features: &[Feature],
    brep: &TopologyRecords<'_>,
    inputs: &Inputs<'_>,
    fold: &Fold,
    edge: &Edge,
) -> Option<BendPosition> {
    let closing = sole(
        edge.faces
            .iter()
            .filter(|face| face.code == Some(CLOSING_FACE)),
    )?;
    let ends = sheet_ends(features, inputs, *closing)?;
    let mut place = None;
    for (face, radius) in super::cylinders(brep, inputs.identities, fold.source) {
        if super::is_inner(radius, fold) {
            continue;
        }
        let here = against(brep, face, fold, &ends)?;
        if place.is_some_and(|known| known != here) {
            return None;
        }
        place = Some(here);
    }
    place
}

/// The place of the outer cylinder `face` of `fold` against the one of `ends` that it meets.
fn against(
    brep: &TopologyRecords<'_>,
    face: &FaceId,
    fold: &Fold,
    ends: &[Point3],
) -> Option<BendPosition> {
    let cylinder = cylinder(brep, face)?;
    let (axis, outer) = (*cylinder.frame().axis().as_raw(), cylinder.radius().get());
    let origin = cylinder.origin().get();
    let thickness = outer - fold.radius * crate::stored::NATIVE_TO_IR;
    let sheet = edges(brep, face);
    let mut places = Vec::new();
    for plane in planes_beside(brep, &sheet) {
        let normal = *plane.frame().axis().as_raw();
        let height = |point: Point3| normal.dot(point.vector_from(plane.origin().get())).abs();
        if normal.dot(axis).abs() > EPS_PARALLEL || (height(origin) - outer).abs() > EPS_END {
            continue;
        }
        let along: Vector3 = axis.cross(normal);
        let beside = ends
            .iter()
            .filter(|end| height(**end) <= thickness + EPS_END);
        for end in beside {
            let offset = along.dot(end.vector_from(origin)).abs();
            if offset <= EPS_END {
                places.push(BendPosition::AtEdge);
            } else if (offset - outer).abs() <= EPS_END {
                places.push(BendPosition::TangentToSide);
            }
        }
    }
    let first = *places.first()?;
    places.iter().all(|place| *place == first).then_some(first)
}

/// The open ends, in the model, of the lines of the profile sketch of the base flange that made
/// `closing`. `None` where that sketch is not read or holds another curve.
fn sheet_ends(features: &[Feature], inputs: &Inputs<'_>, closing: MadeFace) -> Option<Vec<Point3>> {
    let maker = sole(
        (inputs.histories.iter())
            .flat_map(|history| &history.features)
            .filter(|record| record.source_value() == Some(closing.producer)),
    )?;
    let mut flanges = inputs.sketches.base_flanges.iter();
    let profile = flanges
        .find(|flange| flange.feature == maker.id)?
        .profile
        .as_deref()?;
    let sketch = &features[super::position(features, profile)?];
    let FeatureOperation::Sketch(sketch) = &sketch.definition.operation else {
        return None;
    };
    let mut records = inputs.sketches.stated.sketches.iter();
    let record = records.find(|record| &record.id == sketch)?;
    let frame = SketchFrame::of(&record.placement)?;
    let curves = crate::design_v11::profile_check::curves(sketch, inputs.sketches.entities).ok()?;
    let points = curves
        .values()
        .map(|curve| match curve {
            PlanarCurve::Line { start, end } => Some([start.get(), end.get()]),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?
        .concat();
    let ends = open_ends(&points).map(|point| {
        let [x, y, z] = frame.place(point);
        Point3::new(x, y, z)
    });
    Some(ends.collect())
}

/// The points that stand once among `points`, the two ends of each line.
fn open_ends(points: &[Point2]) -> impl Iterator<Item = Point2> + '_ {
    let near = |a: Point2, b: Point2| (a.u - b.u).hypot(a.v - b.v) <= EPS_END;
    let open = move |point: &Point2| {
        let mut others = points.iter().filter(|other| near(*point, **other));
        others.next().is_some() && others.next().is_none()
    };
    points.iter().copied().filter(open)
}

#[cfg(test)]
mod tests;
