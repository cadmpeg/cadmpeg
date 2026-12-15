// SPDX-License-Identifier: Apache-2.0
//! Inverse evaluation of axis revolutions and of offsets of axis revolutions.
//!
//! A point on a revolution of a directrix about an axis has the same axial
//! height and axis distance as the directrix point it revolves. The angular
//! parameter is the signed angle between the two radial vectors about the
//! axis. An offset of a revolution is the revolution of the offset directrix,
//! so the same meridian search seeds it.

use super::geometry_work::GeometryWorkBudget;
use super::offset::refine_offset_surface_parameters_with_index_and_budget;
use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::{
    finite_or_refusal, model_curve_point_by_id, model_surface_partials_by_id,
    model_surface_point_by_id, nurbs_curve_parameter_domain,
};
use cadmpeg_ir::geometry::{
    procedural_surfaces::ProceduralSurfaceDefinition, SolvedCurveGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::solve::least_squares_step;
use cadmpeg_ir::math::{Point2, Point3, Vector3};

/// Directrix samples per directrix control point in the unseeded meridian
/// search.
const REVOLUTION_DIRECTRIX_SAMPLES_PER_CONTROL_POINT: usize = 2;

/// Fewest directrix samples in the unseeded meridian search.
const MIN_REVOLUTION_DIRECTRIX_SAMPLES: usize = 16;

/// Most directrix samples in the unseeded meridian search.
// resource-cap: MAX_REVOLUTION_DIRECTRIX_SAMPLES = 4
const MAX_REVOLUTION_DIRECTRIX_SAMPLES: usize = 256;

/// Directrix samples over one turn of a circle or ellipse directrix.
const REVOLUTION_CONIC_DIRECTRIX_SAMPLES: usize = 16;

/// Newton iterations of one revolution parameter refinement.
const REVOLUTION_NEWTON_ITERATIONS: usize = 32;

/// Step halvings of one Newton line search.
const REVOLUTION_LINE_SEARCH_STEPS: usize = 8;

/// Offset-chain links followed from a surface to its axis revolution.
// resource-cap: MAX_REVOLUTION_OFFSET_DEPTH = 2
const MAX_REVOLUTION_OFFSET_DEPTH: usize = 8;

/// The axis and directrix of the axis revolution a surface is, or offsets.
struct RevolutionFrame<'a> {
    directrix: &'a CurveId,
    origin: Point3,
    axis: Vector3,
    offset: bool,
}

impl RevolutionFrame<'_> {
    /// Axial height and radial vector of `point`.
    fn meridian(&self, point: Point3) -> (f64, Vector3) {
        let displacement = Vector3::new(
            point.x - self.origin.x,
            point.y - self.origin.y,
            point.z - self.origin.z,
        );
        let height = self.axis.dot(displacement);
        let radial = Vector3::new(
            displacement.x - height * self.axis.x,
            displacement.y - height * self.axis.y,
            displacement.z - height * self.axis.z,
        );
        (height, radial)
    }
}

fn revolution_frame<'a>(
    index: &'a ModelIndex<'_>,
    surface: &SurfaceId,
) -> Option<RevolutionFrame<'a>> {
    let mut current = index.surfaces(surface.as_str(), StandardIndex)?;
    let mut offset = false;
    for _ in 0..MAX_REVOLUTION_OFFSET_DEPTH {
        let SurfaceGeometry::Procedural { construction, .. } = &current.geometry else {
            return None;
        };
        let procedural = index.procedural_surfaces(construction.as_str(), StandardIndex)?;
        match procedural.definition() {
            ProceduralSurfaceDefinition::AxisRevolution(revolution) => {
                let axis = *revolution.axis_direction().as_raw();
                let norm = axis.norm();
                if !norm.is_finite() || norm == 0.0 {
                    return None;
                }
                return Some(RevolutionFrame {
                    directrix: revolution.directrix(),
                    origin: revolution.axis_origin().get(),
                    axis: Vector3::new(axis.x / norm, axis.y / norm, axis.z / norm),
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

fn directrix_point(
    index: &ModelIndex<'_>,
    frame: &RevolutionFrame<'_>,
    parameter: f64,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point3>, ResourceLimit> {
    Ok(finite_or_refusal(
        EvaluationAdmission::Decode(geometry_budget.ctx)
            .within_work_slice(geometry_budget, |admission| {
                model_curve_point_by_id(admission, index, frame.directrix, parameter)
            }),
    )?
    .map(cadmpeg_ir::units::FinitePoint3::get))
}

/// The meridian distance of the directrix point at `parameter` from
/// `target`, or `None` when the directrix does not evaluate there.
fn meridian_distance(
    index: &ModelIndex<'_>,
    frame: &RevolutionFrame<'_>,
    target: (f64, f64),
    parameter: f64,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<f64>, ResourceLimit> {
    let Some(point) = directrix_point(index, frame, parameter, geometry_budget)? else {
        return Ok(None);
    };
    let (height, radial) = frame.meridian(point);
    let distance = (height - target.0).hypot(radial.norm() - target.1);
    Ok(distance.is_finite().then_some(distance))
}

/// The directrix parameters the unseeded meridian search compares: evenly
/// spaced over the knot domain of a NURBS directrix and over one turn of a
/// circle or ellipse. A line directrix gives the parameters where its
/// meridian point reaches the target height, reaches the target axis
/// distance, and comes nearest the axis.
fn directrix_candidates(
    index: &ModelIndex<'_>,
    frame: &RevolutionFrame<'_>,
    target: (f64, f64),
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Vec<f64>>, ResourceLimit> {
    let Some(curve) = index.curves(frame.directrix.as_str(), StandardIndex) else {
        return Ok(None);
    };
    let ([start, end], samples) = match curve.geometry.solved() {
        Some(SolvedCurveGeometry::Nurbs(nurbs)) => {
            let Some(domain) = nurbs_curve_parameter_domain(nurbs) else {
                return Ok(None);
            };
            (
                domain.endpoints(),
                nurbs
                    .pole_count()
                    .checked_mul(REVOLUTION_DIRECTRIX_SAMPLES_PER_CONTROL_POINT)
                    .map_or(MAX_REVOLUTION_DIRECTRIX_SAMPLES, |samples| {
                        samples.clamp(
                            MIN_REVOLUTION_DIRECTRIX_SAMPLES,
                            MAX_REVOLUTION_DIRECTRIX_SAMPLES,
                        )
                    }),
            )
        }
        Some(SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_)) => (
            [0.0, std::f64::consts::TAU],
            REVOLUTION_CONIC_DIRECTRIX_SAMPLES + 1,
        ),
        Some(SolvedCurveGeometry::Line(_)) => {
            return line_directrix_candidates(index, frame, target, geometry_budget);
        }
        _ => return Ok(None),
    };
    let Some(intervals) = cadmpeg_core::convert::f64_from_index(samples - 1) else {
        return Ok(None);
    };
    Ok((0..samples)
        .map(|sample| {
            let ordinal = cadmpeg_core::convert::f64_from_index(sample)?;
            cadmpeg_ir::math::interpolate(start, end, ordinal / intervals)
                .map(cadmpeg_ir::scalar::FiniteReal::get)
        })
        .collect())
}

/// The line parameters where the meridian point of a line directrix reaches
/// the target height, reaches the target axis distance, and comes nearest
/// the axis.
fn line_directrix_candidates(
    index: &ModelIndex<'_>,
    frame: &RevolutionFrame<'_>,
    target: (f64, f64),
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Vec<f64>>, ResourceLimit> {
    let Some((origin, unit)) = directrix_point(index, frame, 0.0, geometry_budget)?
        .zip(directrix_point(index, frame, 1.0, geometry_budget)?)
    else {
        return Ok(None);
    };
    let (height, radial) = frame.meridian(origin);
    let (unit_height, unit_radial) = frame.meridian(unit);
    let rise = unit_height - height;
    let drift = Vector3::new(
        unit_radial.x - radial.x,
        unit_radial.y - radial.y,
        unit_radial.z - radial.z,
    );
    let mut candidates = Vec::new();
    if rise != 0.0 {
        candidates.push((target.0 - height) / rise);
    }
    let drift_squared = drift.dot(drift);
    if drift_squared > 0.0 {
        let nearest = -radial.dot(drift) / drift_squared;
        candidates.push(nearest);
        let closest_squared = radial.dot(radial) - nearest * nearest * drift_squared;
        let reach_squared = (target.1 * target.1 - closest_squared) / drift_squared;
        if reach_squared >= 0.0 {
            let reach = reach_squared.sqrt();
            candidates.extend([nearest - reach, nearest + reach]);
        }
    }
    candidates.retain(|parameter| parameter.is_finite());
    Ok(Some(candidates))
}

/// The directrix parameter whose meridian point is nearest the meridian
/// point of `target`, among the candidates of `directrix_candidates`.
fn nearest_directrix_parameter(
    index: &ModelIndex<'_>,
    frame: &RevolutionFrame<'_>,
    target: (f64, f64),
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<f64>, ResourceLimit> {
    let Some(candidates) = directrix_candidates(index, frame, target, geometry_budget)? else {
        return Ok(None);
    };
    let mut best: Option<(f64, f64)> = None;
    for parameter in candidates {
        let Some(distance) = meridian_distance(index, frame, target, parameter, geometry_budget)?
        else {
            if geometry_budget.exhausted() {
                return Ok(None);
            }
            continue;
        };
        if best.is_none_or(|(_, best)| distance < best) {
            best = Some((parameter, distance));
        }
    }
    Ok(best.map(|(parameter, _)| parameter))
}

/// The angle that revolves `from` onto `to` about the frame axis, nearest
/// `near` modulo a full turn.
fn revolution_angle(
    frame: &RevolutionFrame<'_>,
    from: Vector3,
    to: Vector3,
    near: Option<f64>,
) -> Option<f64> {
    if from.norm() == 0.0 || to.norm() == 0.0 {
        return near;
    }
    let angle = frame.axis.dot(from.cross(to)).portable_atan2(from.dot(to));
    if !angle.is_finite() {
        return None;
    }
    let Some(near) = near.filter(|near| near.is_finite()) else {
        return Some(angle);
    };
    let turns = ((near - angle) / std::f64::consts::TAU).round();
    Some(angle + turns * std::f64::consts::TAU)
}

/// Refine `seed` by damped Gauss-Newton steps on `surface` and return
/// it when its image lies within `fit_tolerance` of `point`.
pub(super) fn refine_surface_parameters(
    index: &ModelIndex<'_>,
    surface: &SurfaceId,
    point: Point3,
    seed: Point2,
    fit_tolerance: f64,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, ResourceLimit> {
    let evaluate = |parameters: Point2| -> Result<Option<Point3>, ResourceLimit> {
        Ok(finite_or_refusal(
            EvaluationAdmission::Decode(geometry_budget.ctx).within_work_slice(
                geometry_budget,
                |admission| {
                    model_surface_point_by_id(admission, index, surface, parameters.u, parameters.v)
                },
            ),
        )?
        .map(cadmpeg_ir::units::FinitePoint3::get))
    };
    let mut parameters = seed;
    for _ in 0..REVOLUTION_NEWTON_ITERATIONS {
        if !geometry_budget.charge() {
            return Ok(None);
        }
        let Some(partials) = finite_or_refusal(
            EvaluationAdmission::Decode(geometry_budget.ctx).within_work_slice(
                geometry_budget,
                |admission| {
                    model_surface_partials_by_id(
                        admission,
                        index,
                        surface,
                        parameters.u,
                        parameters.v,
                    )
                },
            ),
        )?
        else {
            return Ok(None);
        };
        let partials = partials.into_raw();
        let residual = Vector3::new(
            partials.point.x - point.x,
            partials.point.y - point.y,
            partials.point.z - point.z,
        );
        let current = residual.norm();
        if current <= fit_tolerance {
            return Ok(Some(parameters));
        }
        let Some((step_u, step_v)) = cadmpeg_ir::units::FiniteVector3::new(partials.du)
            .zip(cadmpeg_ir::units::FiniteVector3::new(partials.dv))
            .and_then(|(du, dv)| least_squares_step(du, dv, residual))
        else {
            return Ok(None);
        };
        let (step_u, step_v) = (step_u.get(), step_v.get());
        let mut scale = 1.0;
        let mut accepted = None;
        for _ in 0..REVOLUTION_LINE_SEARCH_STEPS {
            let candidate =
                Point2::new(parameters.u - scale * step_u, parameters.v - scale * step_v);
            if let Some(image) = evaluate(candidate)? {
                let distance = Point3::distance(image, point);
                if distance.is_finite() && distance < current {
                    accepted = Some(candidate);
                    break;
                }
            }
            if geometry_budget.exhausted() {
                return Ok(None);
            }
            scale *= 0.5;
        }
        let Some(candidate) = accepted else {
            return Ok(None);
        };
        parameters = candidate;
    }
    Ok(evaluate(parameters)?
        .is_some_and(|image| Point3::distance(image, point) <= fit_tolerance)
        .then_some(parameters))
}

/// Surface parameters of `point` on an axis revolution, or on an offset of
/// one, whose image lies within `fit_tolerance` of `point`. A seed selects
/// the directrix branch and the angular turn; without a seed, the nearest
/// sampled directrix meridian point selects the branch. Any other surface
/// returns `None` without evaluation.
pub(super) fn axis_revolution_surface_parameters_with_index_and_budget(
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
    let Some(frame) = revolution_frame(index, surface) else {
        return Ok(None);
    };
    if geometry_budget.exhausted() {
        return Ok(None);
    }
    let (height, radial) = frame.meridian(point);
    let directrix_parameter = match seed.filter(Point2::is_finite) {
        Some(seed) => seed.v,
        None => {
            let Some(parameter) = nearest_directrix_parameter(
                index,
                &frame,
                (height, radial.norm()),
                geometry_budget,
            )?
            else {
                return Ok(None);
            };
            parameter
        }
    };
    let Some(directrix) = directrix_point(index, &frame, directrix_parameter, geometry_budget)?
    else {
        return Ok(None);
    };
    let (_, directrix_radial) = frame.meridian(directrix);
    let Some(angle) = revolution_angle(&frame, directrix_radial, radial, seed.map(|seed| seed.u))
    else {
        return Ok(None);
    };
    let start = Point2::new(angle, directrix_parameter);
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
