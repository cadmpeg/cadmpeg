// SPDX-License-Identifier: Apache-2.0
//! Surfaces that a curve sweeps along a line or around an axis, and chains of
//! offsets over a surface.
//!
//! A sweep moves its directrix without a change of shape. The distance of a
//! point from the path of one directrix point has a closed form, so a search
//! along the directrix alone seeds the inverse of the surface. An offset of a
//! sweep is the sweep of the offset directrix by the same motion.

use super::admission::EvaluationAdmission;
use super::edge_range::{
    closed_turn, model_curve_interval, model_curve_period, parameter_geometry, whole_range,
};
use super::{model_curve_point_by_id, model_surface_point_by_id, EvaluationFailure};
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::geometry::{
    ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use crate::ids::{CurveId, SurfaceId};
use crate::index::{ModelIndex, StandardIndex};
use crate::math::portable::Portable;
use crate::math::{Point3, Vector3};
use crate::scalar::interpolate;
use crate::scalar::FinitePoint3;
use crate::scalar::FiniteReal;
use cadmpeg_core::convert::f64_from_index;
use std::convert::Infallible;

/// Most offsets between an offset surface and its base.
// resource-cap: MAX_OFFSET_DEPTH = 2
pub const MAX_OFFSET_DEPTH: usize = 64;

const SEED_INTERVALS: usize = 16;

// resource-cap: MAX_SEED_INTERVALS = 4
const MAX_SEED_INTERVALS: usize = 256;

/// The least share of its area that an offset keeps before it has collapsed.
const COLLAPSED_SHARE: f64 = 1.0e-10;

/// The least sine between two partials that span a tangent plane.
const LEAST_PARTIAL_SINE: f64 = 1.0e-12;

/// One surface of a chain of offsets.
pub enum OffsetStep<'a, Id: ?Sized, T> {
    /// The end of the chain.
    Base(T),
    /// An offset over `support`.
    Offset {
        /// The surface below.
        support: &'a Id,
        /// The signed distance along the normal of `support`.
        distance: f64,
    },
    /// A surface that ends the chain without a base.
    Stop,
}

/// The base of the chain of offsets that starts at `start`, and the distance
/// of `start` from it. `None` for a chain of more than `most` surfaces.
///
/// # Errors
///
/// Returns the first error of `step`.
pub fn walk_offset_lineage<'a, Id: ?Sized, T, E>(
    start: &'a Id,
    most: usize,
    mut step: impl FnMut(&'a Id) -> Result<OffsetStep<'a, Id, T>, E>,
) -> Result<Option<(T, f64)>, E> {
    let mut current = start;
    let mut total = 0.0_f64;
    for _ in 0..most {
        match step(current)? {
            OffsetStep::Base(base) => return Ok(total.is_finite().then_some((base, total))),
            OffsetStep::Offset { support, distance } => {
                total += distance;
                current = support;
            }
            OffsetStep::Stop => return Ok(None),
        }
    }
    Ok(None)
}

/// The surface below every offset of `surface`, and the distance of `surface`
/// from it.
#[must_use]
pub fn offset_base<'ir>(
    index: &ModelIndex<'ir>,
    surface: &SurfaceId,
) -> Option<(&'ir Surface, f64)> {
    let start = &index.surfaces(surface.as_str(), StandardIndex)?.id;
    let Ok(base) = walk_offset_lineage(start, MAX_OFFSET_DEPTH + 1, |current| {
        let construction = index.procedural_surface_for_surface(current.as_str(), StandardIndex);
        let offset =
            construction.and_then(|construction| construction.definition().uniform_offset());
        Ok::<_, Infallible>(match offset {
            Some((support, distance)) => OffsetStep::Offset {
                support,
                distance: distance.get(),
            },
            None => index
                .surfaces(current.as_str(), StandardIndex)
                .map_or(OffsetStep::Stop, OffsetStep::Base),
        })
    });
    base
}

/// One period of each parameter of `surface` that repeats, as its construction
/// states it, else as its solved form does. An offset has the parameters of the
/// surface below.
#[must_use]
pub fn model_surface_periods(index: &ModelIndex<'_>, surface: &SurfaceId) -> [Option<f64>; 2] {
    let Some((base, _)) = offset_base(index, surface) else {
        return [None, None];
    };
    let definition = index
        .procedural_surface_for_surface(base.id.as_str(), StandardIndex)
        .map(ProceduralSurface::definition);
    let solved = base
        .geometry
        .solved()
        .map(SolvedSurfaceGeometry::parameter_periods);
    match (&base.geometry, definition) {
        (SurfaceGeometry::Procedural { .. }, Some(definition)) => {
            construction_periods(index, definition).or(solved)
        }
        _ => solved,
    }
    .unwrap_or([None, None])
}

/// The periods of a sweep and of a blend. The first parameter of a blend is the
/// parameter of its spine.
fn construction_periods(
    index: &ModelIndex<'_>,
    definition: &ProceduralSurfaceDefinition,
) -> Option<[Option<f64>; 2]> {
    let width = |[low, high]: [f64; 2]| high - low;
    let along =
        |directrix| model_curve_period(index, directrix).map(|period| width(period.endpoints()));
    match definition {
        ProceduralSurfaceDefinition::LinearSweep(sweep) => Some([along(sweep.directrix()), None]),
        ProceduralSurfaceDefinition::AxisRevolution(sweep) => {
            Some([Some(std::f64::consts::TAU), along(sweep.directrix())])
        }
        ProceduralSurfaceDefinition::Blend(blend) => {
            let spine = index.curves(blend.spine().as_ref()?.as_str(), StandardIndex)?;
            let turn = closed_turn(
                EvaluationAdmission::Standard,
                parameter_geometry(index, &spine.id)?,
            );
            Some([Some(width(turn.ok()??)), None])
        }
        _ => None,
    }
}

/// Whether an offset with the first partials `offset` has the sides of its
/// base, whose first partials at the same parameters are `base`. An offset
/// past a centre of curvature of its base does not.
///
/// The base gives no answer where its partials span no plane.
#[must_use]
pub fn offset_keeps_sides([du, dv]: [Vector3; 2], offset: [Vector3; 2]) -> bool {
    let chart = |vector: Vector3| {
        let ([x, y, z], exponent) = crate::scalar::FiniteVector3::new(vector)?.binade_chart()?;
        Some((Vector3::new(x.get(), y.get(), z.get()), exponent))
    };
    let (Some((u, eu)), Some((v, ev))) = (chart(du), chart(dv)) else {
        return true;
    };
    let normal = u.cross(v);
    let area = normal.norm();
    if area.is_nan() || area <= LEAST_PARTIAL_SINE * u.norm() * v.norm() {
        return true;
    }
    let normal = normal.scale(1.0 / area);
    let (Some((ou, eou)), Some((ov, eov))) = (chart(offset[0]), chart(offset[1])) else {
        return false;
    };
    let [[uu, uv], [vu, vv]] = [ou, ov].map(|partial| {
        [
            partial.cross(v).dot(normal) / area,
            u.cross(partial).dot(normal) / area,
        ]
    });
    let shift_u = eou - eu;
    let shift_v = eov - ev;
    let trace_positive = if uu == 0.0 || vv == 0.0 {
        uu + vv > 0.0
    } else {
        let top = shift_u.max(shift_v);
        crate::math::power_of_two_product(uu, shift_u - top)
            + crate::math::power_of_two_product(vv, shift_v - top)
            > 0.0
    };
    trace_positive
        && crate::math::power_of_two_product(uu * vv - uv * vu, shift_u + shift_v) > COLLAPSED_SHARE
}

/// The motion of a sweep.
#[derive(Clone, Copy, Debug)]
pub enum SweepMotion {
    /// Along the vector, of any length, by multiples of it.
    Line(Vector3),
    /// Around an axis, by an angle.
    Turn {
        /// A point of the axis.
        origin: Point3,
        /// The unit direction of the axis.
        axis: Vector3,
    },
}

impl SweepMotion {
    /// How far the path of `from` stays from `target`, and the motion that
    /// brings `from` nearest to it. No motion where one of them is on the axis,
    /// because each angle is as good.
    #[must_use]
    pub fn reach(self, from: Point3, target: Point3) -> (f64, Option<f64>) {
        match self {
            Self::Line(direction) => {
                let arm = target.vector_from(from);
                let moved = arm.dot(direction) / direction.dot(direction);
                ((arm - direction.scale(moved)).norm(), Some(moved))
            }
            Self::Turn { origin, axis } => {
                let [(from_height, from_radial), (height, radial)] =
                    [from, target].map(|point| height_and_radial(point, origin, axis));
                let gap = (height - from_height).portable_hypot(radial.norm() - from_radial.norm());
                let (sine, cosine) = (axis.dot(from_radial.cross(radial)), from_radial.dot(radial));
                let turns = sine != 0.0 || cosine != 0.0;
                (gap, turns.then(|| sine.portable_atan2(cosine)))
            }
        }
    }
}

/// A linear sweep or an axis revolution, or an offset of one.
#[derive(Clone, Copy, Debug)]
pub struct SweptSurface<'ir> {
    /// The curve that moves.
    pub directrix: &'ir CurveId,
    /// How it moves.
    pub motion: SweepMotion,
    /// The signed distance of the surface from the sweep.
    pub offset: f64,
}

impl<'ir> SweptSurface<'ir> {
    /// The sweep of the stored surface `surface`.
    #[must_use]
    pub fn of(index: &ModelIndex<'ir>, surface: &SurfaceId) -> Option<Self> {
        let (base, offset) = offset_base(index, surface)?;
        let (directrix, motion) = match index
            .procedural_surface_for_surface(base.id.as_str(), StandardIndex)?
            .definition()
        {
            ProceduralSurfaceDefinition::LinearSweep(sweep) => (
                sweep.directrix(),
                SweepMotion::Line(sweep.direction().get()),
            ),
            ProceduralSurfaceDefinition::AxisRevolution(sweep) => (
                sweep.directrix(),
                SweepMotion::Turn {
                    origin: sweep.axis_origin().get(),
                    axis: *sweep.axis_direction().as_raw(),
                },
            ),
            _ => return None,
        };
        Some(Self {
            directrix,
            motion,
            offset,
        })
    }

    /// Which surface parameter runs along the directrix.
    #[must_use]
    pub const fn directrix_axis(&self) -> usize {
        match self.motion {
            SweepMotion::Line(_) => 0,
            SweepMotion::Turn { .. } => 1,
        }
    }

    /// The surface parameters of a place on the directrix after a motion.
    #[must_use]
    pub const fn parameters(&self, along: f64, moved: f64) -> [f64; 2] {
        match self.motion {
            SweepMotion::Line(_) => [along, moved],
            SweepMotion::Turn { .. } => [moved, along],
        }
    }

    /// The parameters nearest to `target` of a search along the directrix.
    /// `surface` is the surface of `self`.
    ///
    /// # Errors
    ///
    /// Returns the refusal of the decode session, or `WorkExhausted`.
    pub fn seed(
        &self,
        admission: EvaluationAdmission<'_, '_>,
        index: &ModelIndex<'_>,
        surface: &SurfaceId,
        target: Point3,
    ) -> Result<Option<[f64; 2]>, EvaluationFailure<Point3>> {
        let mut nearest: Option<(f64, [f64; 2])> = None;
        for along in self.seed_places(admission, index, target)? {
            let place = model_curve_point_by_id(admission, index, self.directrix, along);
            let Some(place) = present(place)? else {
                continue;
            };
            let (mut gap, moved) = self.motion.reach(place, target);
            let parameters = self.parameters(along, moved.unwrap_or(0.0));
            if self.offset != 0.0 {
                let [u, v] = parameters;
                let place = present(model_surface_point_by_id(admission, index, surface, u, v))?;
                gap = place.map_or(f64::INFINITY, |place| place.distance(target));
            }
            if gap.is_finite() && nearest.is_none_or(|(least, _)| gap < least) {
                nearest = Some((gap, parameters));
            }
        }
        Ok(nearest.map(|(_, parameters)| parameters))
    }

    fn seed_places(
        &self,
        admission: EvaluationAdmission<'_, '_>,
        index: &ModelIndex<'_>,
        target: Point3,
    ) -> Result<Vec<f64>, EvaluationFailure<Point3>> {
        let solved = parameter_geometry(index, self.directrix);
        if matches!(solved, Some(SolvedCurveGeometry::Line(_))) {
            let at = |along| {
                present(model_curve_point_by_id(
                    admission,
                    index,
                    self.directrix,
                    along,
                ))
            };
            return Ok(match self.motion {
                SweepMotion::Line(_) => vec![0.0],
                SweepMotion::Turn { origin, axis } => {
                    at(0.0)?.zip(at(1.0)?).map_or_else(Vec::new, |line| {
                        turned_line_places(line, origin, axis, target)
                    })
                }
            });
        }
        let Some(interval) = model_curve_interval(index, self.directrix)
            .map(|(interval, _)| interval)
            .or_else(|| {
                let curve = index.curves(self.directrix.as_str(), StandardIndex)?;
                crate::scalar::IncreasingParameterInterval::new(whole_range(index, curve)?)
            })
        else {
            return Ok(Vec::new());
        };
        let [low, high] = interval.endpoints();
        let (mut breaks, intervals) = match solved {
            Some(SolvedCurveGeometry::Nurbs(nurbs)) => {
                let inside = |knot: &f64| low < *knot && *knot < high;
                let mut breaks = vec![low];
                breaks.extend(nurbs.knots().iter().copied().filter(inside));
                breaks.dedup();
                (breaks, SEED_INTERVALS)
            }
            Some(SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_)) => {
                (vec![low], SEED_INTERVALS)
            }
            _ => (vec![low], MAX_SEED_INTERVALS),
        };
        let mut steps = intervals.div_ceil(breaks.len()).max(2);
        if steps * breaks.len() > MAX_SEED_INTERVALS {
            breaks.truncate(1);
            steps = MAX_SEED_INTERVALS;
        }
        breaks.push(high);
        let mut places = Vec::with_capacity(steps * (breaks.len() - 1) + 1);
        for span in breaks.windows(2) {
            places.extend((0..steps).filter_map(|step| {
                let share = f64_from_index(step)? / f64_from_index(steps)?;
                interpolate(span[0], span[1], share).map(FiniteReal::get)
            }));
        }
        places.push(high);
        Ok(places)
    }
}

/// The places on the line through `at_zero` and `at_one` that can come nearest
/// to `target` in a turn about the axis: those at its height and at its
/// distance from the axis, and the one nearest to the axis.
fn turned_line_places(
    (at_zero, at_one): (Point3, Point3),
    origin: Point3,
    axis: Vector3,
    target: Point3,
) -> Vec<f64> {
    let [(height, radial), (one_height, one_radial), (target_height, target_radial)] =
        [at_zero, at_one, target].map(|point| height_and_radial(point, origin, axis));
    let drift = one_radial - radial;
    let squared = drift.dot(drift);
    let middle = -radial.dot(drift) / squared;
    let closest = radial.dot(radial) - middle * middle * squared;
    let reach = ((target_radial.dot(target_radial) - closest) / squared).sqrt();
    let mut places = vec![
        (target_height - height) / (one_height - height),
        middle,
        middle - reach,
        middle + reach,
    ];
    places.retain(|along| along.is_finite());
    places
}

fn height_and_radial(point: Point3, origin: Point3, axis: Vector3) -> (f64, Vector3) {
    let arm = point.vector_from(origin);
    let height = arm.dot(axis);
    (height, arm - axis.scale(height))
}

fn present(
    point: Result<FinitePoint3, EvaluationFailure<Point3>>,
) -> Result<Option<Point3>, EvaluationFailure<Point3>> {
    match point {
        Ok(point) => Ok(Some(point.get())),
        Err(EvaluationFailure::NoValue | EvaluationFailure::NonFinite(_)) => Ok(None),
        Err(failure) => Err(failure),
    }
}

#[cfg(test)]
mod tests;
