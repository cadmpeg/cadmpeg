// SPDX-License-Identifier: Apache-2.0
//! Inverse evaluation of linear sweeps, axis revolutions and their offsets.

use super::geometry_work::GeometryWorkBudget;
use super::offset::{model_surface_foot, refine_offset_surface_parameters_with_index_and_budget};
use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::eval::model_curve_point_by_id;
use cadmpeg_ir::eval::swept::{SweepMotion, SweptSurface};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::period::nearest_turn;
use cadmpeg_ir::math::{Point2, Point3};

pub(super) fn swept_surface_parameters_with_index_and_budget(
    index: &ModelIndex<'_>,
    surface: &SurfaceId,
    point: Point3,
    seed: Option<Point2>,
    fit_tolerance: f64,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, ResourceLimit> {
    if !point.is_finite() || !fit_tolerance.is_finite() || fit_tolerance < 0.0 {
        return Ok(None);
    }
    let Some(swept) = SweptSurface::of(index, surface) else {
        return Ok(None);
    };
    if geometry_budget.exhausted() {
        return Ok(None);
    }
    let admission = EvaluationAdmission::Decode(geometry_budget.ctx);
    let start = match (seed.filter(Point2::is_finite), swept.motion) {
        (Some(seed), SweepMotion::Line(_)) => Some(seed),
        (Some(seed), SweepMotion::Turn { .. }) => {
            let place = admission.within_work_slice(geometry_budget, |admission| {
                model_curve_point_by_id(admission, index, swept.directrix, seed.v)
            });
            finite_or_refusal(place)?.map(|place| {
                let (_, turn) = swept.motion.reach(place.get(), point);
                let turn = turn.unwrap_or(seed.u);
                Point2::new(nearest_turn(turn, seed.u, std::f64::consts::TAU), seed.v)
            })
        }
        (None, _) => {
            let start = admission.within_work_slice(geometry_budget, |admission| {
                swept.seed(admission, index, surface, point)
            });
            finite_or_refusal(start)?
                .flatten()
                .map(|[u, v]| Point2::new(u, v))
        }
    };
    let Some(start) = start else {
        return Ok(None);
    };
    let foot = model_surface_foot(
        index,
        surface,
        point,
        start,
        None,
        fit_tolerance,
        geometry_budget,
    )?;
    if let Some((parameters, _)) = foot.filter(|(_, distance)| *distance <= fit_tolerance) {
        return Ok(Some(parameters));
    }
    if swept.offset == 0.0 {
        return Ok(None);
    }
    refine_offset_surface_parameters_with_index_and_budget(
        index,
        surface,
        point,
        start,
        fit_tolerance,
        geometry_budget,
    )
}

#[cfg(test)]
mod tests;
