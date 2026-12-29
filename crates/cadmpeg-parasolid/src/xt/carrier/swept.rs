// SPDX-License-Identifier: Apache-2.0
//! Inverse evaluation of linear sweeps, axis revolutions and their offsets.

use super::geometry_work::GeometryWorkBudget;
use super::offset::{model_surface_foot, refine_offset_surface_parameters_with_index_and_budget};
use crate::precision::MM_PER_METRE;
use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::swept::{SweepMotion, SweptSurface};
use cadmpeg_ir::eval::{curve_derivative, finite_or_refusal, model_curve_point_by_id};
use cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::period::nearest_turn;
use cadmpeg_ir::math::{Point2, Point3};

/// The `SWEPT_SURF` scale, in metres, of a section without curvature.
const STRAIGHT_SECTION_SCALE: f64 = 1.0e4;

const SCALE_RELATIVE_TOLERANCE: f64 = 1.0e-9;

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
    let foot = model_surface_foot(index, surface, point, start, None, geometry_budget)?;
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

/// Whether a `SWEPT_SURF` scale, in metres, is the least curvature radius of
/// its section (`parasolid.md` §6.1).
pub(crate) fn scale_is_section_radius(
    admission: EvaluationAdmission<'_, '_>,
    section: &SolvedCurveGeometry,
    scale: f64,
) -> Result<bool, ResourceLimit> {
    let samples = match section {
        SolvedCurveGeometry::Line(_)
        | SolvedCurveGeometry::Circle(_)
        | SolvedCurveGeometry::Ellipse(_) => vec![vec![0.0]],
        SolvedCurveGeometry::Nurbs(nurbs) => {
            let Some(domain) = nurbs_curve_parameter_domain(nurbs) else {
                return Ok(false);
            };
            let [start, end] = domain.endpoints();
            let span_midpoints = nurbs
                .knots()
                .windows(2)
                .filter(|span| start <= span[0] && span[0] < span[1] && span[1] <= end)
                .map(|span| span[0].midpoint(span[1]))
                .collect();
            vec![span_midpoints, vec![start, end]]
        }
        _ => return Ok(false),
    };
    let scale = scale * MM_PER_METRE;
    'samples: for parameters in samples {
        let mut least = STRAIGHT_SECTION_SCALE * MM_PER_METRE;
        for parameter in parameters {
            let Some(radius) = curvature_radius(admission, section, parameter)? else {
                continue 'samples;
            };
            least = least.min(radius);
        }
        if (scale - least).abs() <= SCALE_RELATIVE_TOLERANCE * least {
            return Ok(true);
        }
    }
    Ok(false)
}

fn curvature_radius(
    admission: EvaluationAdmission<'_, '_>,
    curve: &SolvedCurveGeometry,
    parameter: f64,
) -> Result<Option<f64>, ResourceLimit> {
    let Some(first) = finite_or_refusal(curve_derivative(
        admission,
        curve,
        parameter,
        cadmpeg_ir::eval::CurveDerivative::First,
    ))?
    else {
        return Ok(None);
    };
    let Some(second) = finite_or_refusal(curve_derivative(
        admission,
        curve,
        parameter,
        cadmpeg_ir::eval::CurveDerivative::Second,
    ))?
    else {
        return Ok(None);
    };
    let (first, second) = (first.get(), second.get());
    let speed = first.norm();
    let radius = speed * speed * speed / first.cross(second).norm();
    Ok((!radius.is_nan()).then_some(radius))
}

#[cfg(test)]
mod tests;
