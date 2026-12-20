// SPDX-License-Identifier: Apache-2.0
//! Inverse evaluation of linear sweeps and of offsets of linear sweeps.
//!
//! A linear sweep translates its directrix along the sweep direction `d`,
//! so its normal is perpendicular to `d` and its offset is the sweep of the
//! offset directrix along the same `d`. For each directrix parameter `u`, the
//! sweep parameter of a point `p` is therefore `(p - C(u)) · d / |d|²` on the
//! sweep and on every offset of it, and a search over `u` alone seeds the
//! inverse.

use super::geometry_work::GeometryWorkBudget;
use super::offset::refine_offset_surface_parameters_with_index_and_budget;
use super::revolution::refine_surface_parameters;
use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::{
    finite_or_refusal, model_curve_point_by_id, model_surface_point_by_id,
    nurbs_curve_parameter_domain,
};
use cadmpeg_ir::geometry::{
    procedural_surfaces::ProceduralSurfaceDefinition, SolvedCurveGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::{Point2, Point3, Vector3};

/// Directrix samples per directrix control point in the unseeded search.
const SWEEP_DIRECTRIX_SAMPLES_PER_CONTROL_POINT: usize = 2;

/// Fewest directrix samples of a NURBS directrix in the unseeded search.
const MIN_SWEEP_DIRECTRIX_SAMPLES: usize = 16;

/// Most directrix samples of a NURBS directrix in the unseeded search.
// resource-cap: MAX_SWEEP_DIRECTRIX_SAMPLES = 4
const MAX_SWEEP_DIRECTRIX_SAMPLES: usize = 256;

/// Directrix samples over one turn of a circle or ellipse directrix.
const SWEEP_CONIC_DIRECTRIX_SAMPLES: usize = 16;

/// Offset-chain links followed from a surface to its linear sweep.
// resource-cap: MAX_SWEEP_OFFSET_DEPTH = 2
const MAX_SWEEP_OFFSET_DEPTH: usize = 8;

/// The directrix and direction of the linear sweep a surface is, or offsets.
struct SweepFrame<'a> {
    directrix: &'a CurveId,
    direction: Vector3,
    offset: bool,
}

impl SweepFrame<'_> {
    /// The sweep parameter that brings the directrix point `directrix` to
    /// the plane through `point` perpendicular to the sweep direction.
    fn sweep_parameter(&self, directrix: Point3, point: Point3) -> f64 {
        let displacement = Vector3::new(
            point.x - directrix.x,
            point.y - directrix.y,
            point.z - directrix.z,
        );
        displacement.dot(self.direction) / self.direction.dot(self.direction)
    }
}

fn sweep_frame<'a>(index: &'a ModelIndex<'_>, surface: &SurfaceId) -> Option<SweepFrame<'a>> {
    let mut current = index.surfaces(surface.as_str(), StandardIndex)?;
    let mut offset = false;
    for _ in 0..MAX_SWEEP_OFFSET_DEPTH {
        let SurfaceGeometry::Procedural { construction, .. } = &current.geometry else {
            return None;
        };
        let procedural = index.procedural_surfaces(construction.as_str(), StandardIndex)?;
        match procedural.definition() {
            ProceduralSurfaceDefinition::LinearSweep(sweep) => {
                return Some(SweepFrame {
                    directrix: sweep.directrix(),
                    direction: sweep.direction().get(),
                    offset,
                });
            }
            ProceduralSurfaceDefinition::Offset(definition) => {
                offset = true;
                current = index.surfaces(definition.support().as_str(), StandardIndex)?;
            }
            _ => return None,
        }
    }
    None
}

/// The directrix parameters the unseeded search samples: evenly spaced over
/// the knot domain of a NURBS directrix and over one turn of a circle or
/// ellipse. A line directrix sweeps a plane, which one Newton step inverts
/// from any start.
fn directrix_samples(index: &ModelIndex<'_>, directrix: &CurveId) -> Option<Vec<f64>> {
    let curve = index.curves(directrix.as_str(), StandardIndex)?;
    let ([start, end], samples) = match curve.geometry.solved()? {
        SolvedCurveGeometry::Line(_) => return Some(vec![0.0]),
        SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_) => (
            [0.0, std::f64::consts::TAU],
            SWEEP_CONIC_DIRECTRIX_SAMPLES + 1,
        ),
        SolvedCurveGeometry::Nurbs(nurbs) => (
            nurbs_curve_parameter_domain(nurbs)?.endpoints(),
            nurbs
                .pole_count()
                .checked_mul(SWEEP_DIRECTRIX_SAMPLES_PER_CONTROL_POINT)
                .map_or(MAX_SWEEP_DIRECTRIX_SAMPLES, |samples| {
                    samples.clamp(MIN_SWEEP_DIRECTRIX_SAMPLES, MAX_SWEEP_DIRECTRIX_SAMPLES)
                }),
        ),
        _ => return None,
    };
    let intervals = cadmpeg_core::convert::f64_from_index(samples - 1)?;
    (0..samples)
        .map(|sample| {
            let ordinal = cadmpeg_core::convert::f64_from_index(sample)?;
            cadmpeg_ir::math::interpolate(start, end, ordinal / intervals)
                .map(cadmpeg_ir::scalar::FiniteReal::get)
        })
        .collect()
}

fn evaluate(
    index: &ModelIndex<'_>,
    surface: &SurfaceId,
    parameters: Point2,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point3>, ResourceLimit> {
    Ok(finite_or_refusal(
        EvaluationAdmission::Decode(geometry_budget.ctx).within_work_slice(
            geometry_budget,
            |admission| {
                model_surface_point_by_id(admission, index, surface, parameters.u, parameters.v)
            },
        ),
    )?
    .map(cadmpeg_ir::units::FinitePoint3::get))
}

/// The sampled start whose surface point is nearest `point`, each sample
/// taking the sweep parameter of its directrix point.
fn nearest_sampled_start(
    index: &ModelIndex<'_>,
    surface: &SurfaceId,
    frame: &SweepFrame<'_>,
    point: Point3,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, ResourceLimit> {
    let Some(samples) = directrix_samples(index, frame.directrix) else {
        return Ok(None);
    };
    let mut best: Option<(Point2, f64)> = None;
    for parameter in samples {
        let Some(directrix) = finite_or_refusal(
            EvaluationAdmission::Decode(geometry_budget.ctx)
                .within_work_slice(geometry_budget, |admission| {
                    model_curve_point_by_id(admission, index, frame.directrix, parameter)
                }),
        )?
        .map(cadmpeg_ir::units::FinitePoint3::get) else {
            if geometry_budget.exhausted() {
                return Ok(None);
            }
            continue;
        };
        let start = Point2::new(parameter, frame.sweep_parameter(directrix, point));
        if !start.is_finite() {
            continue;
        }
        let Some(image) = evaluate(index, surface, start, geometry_budget)? else {
            if geometry_budget.exhausted() {
                return Ok(None);
            }
            continue;
        };
        let distance = Point3::distance(image, point);
        if distance.is_finite() && best.is_none_or(|(_, best)| distance < best) {
            best = Some((start, distance));
        }
    }
    Ok(best.map(|(start, _)| start))
}

/// Surface parameters of `point` on a linear sweep, or on an offset of one,
/// whose image lies within `fit_tolerance` of `point`. A seed is the start;
/// without a seed, the nearest sampled directrix parameter with its sweep
/// parameter is the start. Any other surface returns `None` without
/// evaluation.
pub(super) fn linear_sweep_surface_parameters_with_index_and_budget(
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
    let Some(frame) = sweep_frame(index, surface) else {
        return Ok(None);
    };
    if geometry_budget.exhausted() {
        return Ok(None);
    }
    let start = match seed.filter(Point2::is_finite) {
        Some(seed) => seed,
        None => {
            let Some(start) =
                nearest_sampled_start(index, surface, &frame, point, geometry_budget)?
            else {
                return Ok(None);
            };
            start
        }
    };
    let refined =
        refine_surface_parameters(index, surface, point, start, fit_tolerance, geometry_budget)?;
    if refined.is_some() || !frame.offset {
        return Ok(refined);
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
