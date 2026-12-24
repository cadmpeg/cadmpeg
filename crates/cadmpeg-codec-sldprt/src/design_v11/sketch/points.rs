// SPDX-License-Identifier: Apache-2.0
//! The points of a sketch's curves, with the point entities that the records
//! of the curves name.

use std::borrow::Cow;

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::design::curve_points::{AmbiguousPoint, CurvePoints};
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::stated_relation::{CurvePoint, Place};

use super::curves::planar_curve;
use crate::design_read::sketches::SketchEntity;

/// Whether `candidate` is the record that `curve` names at `place`. Any
/// point at the center of a curve that names no center record is.
fn recorded(curve: &SketchEntity, place: CurvePoint, candidate: &SketchEntity) -> bool {
    if candidate.projection_instance() != curve.projection_instance() {
        return false;
    }
    let record = match (place, curve.endpoint_refs.as_slice(), &curve.center_ref) {
        (CurvePoint::Start, [start, _], _) => start,
        (CurvePoint::End, [_, end], _) => end,
        (CurvePoint::Center, _, Some(center)) => center,
        (CurvePoint::Center, _, None) => return true,
        _ => return false,
    };
    candidate.native_ref.as_ref() == Some(record)
}

/// The points of the curves of `entities`: the entities that stand there
/// within `linear`, and the points that `places` name. The second value names
/// each point where several entities stand alike, with those entities.
pub(super) fn curve_points<'a>(
    ctx: &DecodeContext<'_>,
    entities: &[&'a SketchEntity],
    places: impl IntoIterator<Item = Place<'a, SketchEntityId>>,
    linear: f64,
) -> Result<(CurvePoints<'a>, Vec<String>), ResourceLimit> {
    let mut points = CurvePoints::new(
        entities
            .iter()
            .map(|entity| (entity.id(), planar_curve(&entity.geometry).map(Cow::Owned))),
    );
    let ambiguous = points.stand(ctx, linear, |curve, place, point| {
        recorded(entities[curve], place, entities[point]).then_some(())
    })?;
    points.locate(ctx, places)?;
    Ok((points, ambiguous.iter().map(ambiguous_text).collect()))
}

fn ambiguous_text(at: &AmbiguousPoint<'_>) -> String {
    let candidates = at
        .entities
        .iter()
        .map(|entity| entity.as_str())
        .collect::<Vec<_>>();
    format!(
        "the {} of {} ({})",
        at.point.name(),
        at.curve,
        candidates.join(", ")
    )
}
