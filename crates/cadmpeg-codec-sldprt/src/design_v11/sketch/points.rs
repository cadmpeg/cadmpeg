// SPDX-License-Identifier: Apache-2.0
//! The points of a sketch's curves, with the point entities that the records
//! of the curves name.

use std::borrow::Cow;

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::design::curve_points::{AmbiguousPoint, CurvePoints};
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EntityDefinition, EntityRole, Planar, PlanarCurve,
};
use cadmpeg_ir::design::stated_relation::{CurvePoint, Place};
use cadmpeg_ir::scalar::FinitePoint2;

use crate::design_read::sketches::{SketchEntity, SketchGeometryDefinition};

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

/// The fit points of a spline whose curve the file does not store.
pub(super) fn fit_points(entity: &SketchEntity) -> &[FinitePoint2] {
    match entity.geometry.definition() {
        SketchGeometryDefinition::Interpolated { fit } => fit,
        _ => &[],
    }
}

/// Whether a spline ends at its first fit point.
pub(super) fn closes(fit: &[FinitePoint2]) -> bool {
    fit.len() > 2 && fit.first() == fit.last()
}

/// State on the points of the sketch which fit point of a spline each one is. The last fit point of
/// a closed spline is its first one.
pub(super) fn name_fit_points(
    entities: &[&SketchEntity],
    stated: &mut [cadmpeg_ir::design::ops::sketch::SketchEntity<Planar>],
) {
    for spline in entities {
        let fit = fit_points(spline);
        let open = fit.split_last().filter(|_| closes(fit));
        let fit = open.map_or(fit, |(_, before)| before);
        for (index, place) in (0_u32..).zip(fit) {
            let stands = |definition: &EntityDefinition<Planar>| matches!(definition, EntityDefinition::Free(PlanarCurve::Point(at)) if at == place);
            let point = stated.iter_mut().find(|entity| stands(&entity.definition));
            if let Some(point) = point {
                point.roles.push(EntityRole {
                    of: spline.id().clone(),
                    role: DefiningRole::Fit(index),
                });
            }
        }
    }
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
