// SPDX-License-Identifier: Apache-2.0
//! The points of a sketch's curves, with the point entities that the records
//! of the curves name.

use std::borrow::Cow;

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::design::curve_points::{AmbiguousPoint, CurvePoints};
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::stated_relation::{CurvePoint, Place};

use crate::design_read::sketches::SketchEntity;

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

pub(super) fn curve_points<'a>(
    ctx: &DecodeContext<'_>,
    entities: &[&'a SketchEntity],
    places: impl IntoIterator<Item = Place<'a, SketchEntityId>>,
    linear: f64,
) -> Result<(CurvePoints<'a>, Vec<AmbiguousText>), ResourceLimit> {
    let mut points = CurvePoints::new(
        entities
            .iter()
            .map(|entity| (entity.id(), entity.geometry.planar_curve().map(Cow::Owned))),
    );
    let ambiguous = points.stand(ctx, linear, |curve, place, point| {
        recorded(entities[curve], place, entities[point]).then_some(())
    })?;
    points.locate(ctx, places)?;
    Ok((points, ambiguous.iter().map(ambiguous_text).collect()))
}

/// The description of a point that several entities hold alike, and the ids
/// of the curve and its candidate point entities.
#[derive(Debug, Clone)]
pub(in crate::design_v11) struct AmbiguousText {
    pub(in crate::design_v11) curve: String,
    pub(in crate::design_v11) candidates: Vec<String>,
    pub(in crate::design_v11) text: String,
}

fn ambiguous_text(at: &AmbiguousPoint<'_>) -> AmbiguousText {
    let candidates = at
        .entities
        .iter()
        .map(|entity| entity.as_str())
        .collect::<Vec<_>>();
    AmbiguousText {
        text: format!(
            "the {} of {} ({})",
            at.point.name(),
            at.curve,
            candidates.join(", ")
        ),
        curve: at.curve.as_str().to_owned(),
        candidates: candidates.into_iter().map(str::to_owned).collect(),
    }
}
