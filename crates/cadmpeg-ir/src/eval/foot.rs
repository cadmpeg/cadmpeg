// SPDX-License-Identifier: Apache-2.0
//! Nearest-point search from a seed: the foot of a target point on a curve, on
//! a surface, or on a pcurve lifted through a surface.
//!
//! Each search takes Gauss-Newton steps and halves each step until it comes
//! closer to the target by a fair share of what the step promises. A step far
//! past the nearest place on its way comes only a little closer, and a search
//! that took it would run to and fro. Where no step is fair, the nearest place
//! of the trials counts, and only a place without a nearer one ends the search. Near the foot the distance changes by less than
//! its rounding and cannot tell which place is nearer; there the search
//! follows its steps while they contract, so the parameters are those of the
//! foot to rounding. On a surface that gives its second partial derivatives
//! the steps are Newton steps, which also converge fast far from the surface.
//! The caller keeps what belongs to its carrier: the seeds, the evaluators
//! with their resource limits, the bounds of the parameters, and the tolerance
//! that admits the foot. A search is local. It does not prove that its foot is
//! the nearest one.

use super::{decode, finite_or_refusal, pcurve_point_and_tangent, SurfacePartials};
use crate::geometry::nurbs::{KnotVector, NurbsSurface};
use crate::geometry::pcurve::PcurveGeometry;
use crate::geometry::CurveGeometry;
use crate::math::solve::{fast_gauss_newton_step, projection_step};
use crate::math::{Point3, Vector3};
use crate::scalar::{ExtendedReal, FiniteReal};
use crate::topology::ParameterInterval;
use crate::units::{FinitePoint2, FinitePoint3, FiniteVector3};
use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use std::iter::successors;

/// The least share of the gain that the slope at a place promises for a step
/// from there. A step that ends at its nearest place brings half of it, a step
/// that goes twice as far brings nothing.
const FAIR_SHARE: f64 = 0.125;

/// How far a search may go along one parameter.
#[derive(Clone, Copy, Debug)]
pub enum FootAxis {
    /// Every finite value.
    Free,
    /// The values of the interval. A step past an end stops at the end.
    Within(ParameterInterval),
    /// The values of one period. A step past an end enters at the other end.
    Around(ParameterInterval),
}

impl FootAxis {
    /// The axis from the first to the second of `ends`, a free one where they
    /// are not finite and in order.
    #[must_use]
    pub fn between(ends: [f64; 2]) -> Self {
        ParameterInterval::new(ends).map_or(Self::Free, Self::Within)
    }

    /// The axis around the period between `ends`, a free one where they are not
    /// finite and in order.
    #[must_use]
    pub fn around(ends: [f64; 2]) -> Self {
        ParameterInterval::new(ends).map_or(Self::Free, Self::Around)
    }

    /// The axis over `domain`, one period of it when `periodic`.
    #[must_use]
    pub const fn over(domain: ParameterInterval, periodic: bool) -> Self {
        if periodic {
            Self::Around(domain)
        } else {
            Self::Within(domain)
        }
    }

    /// The axes of `surface` over the domain of its knots.
    #[must_use]
    pub fn over_nurbs(surface: &NurbsSurface) -> Option<[Self; 2]> {
        let over = |knots: &KnotVector, degree: u32, poles: usize, periodic: bool| {
            let domain = knots.span(usize::try_from(degree).ok()?, poles)?;
            Some(Self::over(domain, periodic))
        };
        Some([
            over(
                surface.u_knots(),
                surface.u_degree(),
                surface.u_count(),
                surface.u_periodic(),
            )?,
            over(
                surface.v_knots(),
                surface.v_degree(),
                surface.v_count(),
                surface.v_periodic(),
            )?,
        ])
    }

    /// The ends of the axis, none for a free one.
    #[must_use]
    pub fn domain(self) -> Option<[f64; 2]> {
        match self {
            Self::Free => None,
            Self::Within(domain) | Self::Around(domain) => Some(domain.endpoints()),
        }
    }

    #[inline]
    fn cut(self, parameter: FiniteReal, step: FiniteReal) -> Option<FiniteReal> {
        let Self::Within(domain) = self else {
            return None;
        };
        let full = ExtendedReal::stepped(parameter, FiniteReal::ONE, step);
        let reached = domain.project(full);
        if full.finite() == Some(reached) {
            return None;
        }
        FiniteReal::new(parameter.get() - reached.get())
    }

    pub(super) fn admit(self, value: ExtendedReal) -> Option<FiniteReal> {
        match self {
            Self::Free => value.finite(),
            Self::Within(domain) => Some(domain.project(value)),
            Self::Around(domain) => Some(domain.project_axis(true, value)),
        }
    }
}

/// The bounds of a search over `N` parameters.
#[derive(Clone, Copy, Debug)]
pub struct FootSearch<const N: usize> {
    /// The bounds of each parameter.
    pub axes: [FootAxis; N],
    /// Most steps.
    pub steps: usize,
    /// Most trials of one step: the full step and its halvings.
    pub trials: usize,
    /// The distance at which the search is done.
    pub reach: f64,
}

/// A carrier at one parameter place.
#[derive(Clone, Copy, Debug, cadmpeg_derive::New)]
pub struct FootJet<const N: usize> {
    /// The point.
    pub point: FinitePoint3,
    /// The first partial derivatives. Without them the search ends here.
    pub partials: Option<[FiniteVector3; N]>,
}

impl From<SurfacePartials<FinitePoint3, FiniteVector3>> for FootJet<2> {
    fn from(partials: SurfacePartials<FinitePoint3, FiniteVector3>) -> Self {
        Self {
            point: partials.point,
            partials: Some([partials.du, partials.dv]),
        }
    }
}

/// A surface at one parameter place.
#[derive(Clone, Copy, Debug)]
pub struct SecondOrderJet {
    /// The point.
    pub point: FinitePoint3,
    /// The first partial derivatives. Without them the search ends here.
    pub partials: Option<[FiniteVector3; 2]>,
    /// The second partial derivatives `[duu, duv, dvv]`. With them a step goes
    /// to the least distance of the second-order surface where it has one.
    pub second: Option<[FiniteVector3; 3]>,
    /// How far the point can lie from the exact one, beyond its rounding.
    pub noise: f64,
}

impl From<FootJet<2>> for SecondOrderJet {
    fn from(jet: FootJet<2>) -> Self {
        Self {
            point: jet.point,
            partials: jet.partials,
            second: None,
            noise: 0.0,
        }
    }
}

/// Where a search ended.
#[derive(Clone, Copy, Debug)]
pub struct Foot<const N: usize> {
    /// The parameters.
    pub parameters: [FiniteReal; N],
    /// The point of the carrier there.
    pub point: FinitePoint3,
    /// The first partial derivatives there.
    pub partials: Option<[FiniteVector3; N]>,
    /// The distance from the target to the point.
    pub distance: f64,
    /// Whether the search ended by itself: within its reach, or where no step
    /// comes closer. Otherwise the steps ran out or the carrier gave no step,
    /// and a nearer place can lie next to this one.
    pub settled: bool,
}

/// The foot of `target` on a curve that `jet` evaluates, from `seed`. No
/// value at the seed has no foot.
///
/// # Errors
///
/// Returns the first refusal of `jet`.
pub fn curve_foot<E>(
    search: &FootSearch<1>,
    target: Point3,
    seed: FiniteReal,
    mut jet: impl FnMut(FiniteReal) -> Result<Option<FootJet<1>>, E>,
) -> Result<Option<Foot<1>>, E> {
    foot(search, target, [seed], |[parameter], limit| {
        Ok(jet(parameter)?.and_then(|jet| {
            Place::within(
                limit,
                target,
                [parameter],
                jet,
                0.0,
                |[tangent], residual| {
                    let step = projection_step(tangent.get(), residual)?;
                    Some([search.axes[0].cut(parameter, step).unwrap_or(step)])
                },
            )
        }))
    })
}

/// The foot of `target` on the stored curve `curve`, from `seed`.
///
/// # Errors
///
/// Returns the refusal of the decode session.
pub fn stored_curve_foot(
    ctx: &DecodeContext<'_>,
    curve: &CurveGeometry,
    search: &FootSearch<1>,
    target: Point3,
    seed: FiniteReal,
) -> Result<Option<Foot<1>>, ResourceLimit> {
    curve_foot(search, target, seed, |parameter| {
        let parameter = parameter.get();
        let Some(point) = finite_or_refusal(decode::curve_point(ctx, curve, parameter))? else {
            return Ok(None);
        };
        let tangent = finite_or_refusal(decode::curve_tangent(ctx, curve, parameter))?;
        Ok(Some(FootJet {
            point,
            partials: tangent.map(|tangent| [tangent]),
        }))
    })
}

/// The foot of `target` on a surface that `jet` evaluates, from `seed`. No
/// value at the seed has no foot.
///
/// The second argument of `jet` is a distance. The search does not go to a
/// place farther than that from the target, so `jet` can leave out its value
/// or its partials.
///
/// # Errors
///
/// Returns the first refusal of `jet`.
pub fn surface_foot<J: Into<SecondOrderJet>, E>(
    search: &FootSearch<2>,
    target: Point3,
    seed: [FiniteReal; 2],
    mut jet: impl FnMut([FiniteReal; 2], f64) -> Result<Option<J>, E>,
) -> Result<Option<Foot<2>>, E> {
    foot(search, target, seed, |parameters, limit| {
        Ok(jet(parameters, limit)?.and_then(|jet| {
            let SecondOrderJet {
                point,
                partials,
                second,
                noise,
            } = jet.into();
            let first = FootJet { point, partials };
            Place::within(
                limit,
                target,
                parameters,
                first,
                noise,
                |partials, residual| {
                    surface_step(search.axes, parameters, partials, second, residual).or_else(
                        || longer_partial_step(search.axes, parameters, partials, residual, point),
                    )
                },
            )
        }))
    })
}

#[inline]
fn surface_step(
    axes: [FootAxis; 2],
    parameters: [FiniteReal; 2],
    [du, dv]: [FiniteVector3; 2],
    second: Option<[FiniteVector3; 3]>,
    residual: Vector3,
) -> Option<[FiniteReal; 2]> {
    let (u, v) = second
        .and_then(|second| newton_step([du, dv], second, residual))
        .or_else(|| fast_gauss_newton_step(du, dv, residual))?;
    let left = |residual: Vector3, partial: FiniteVector3, step: FiniteReal| {
        Vector3::new(
            residual.x - partial.x * step.get(),
            residual.y - partial.y * step.get(),
            residual.z - partial.z * step.get(),
        )
    };
    let along = |axis: usize, partial: FiniteVector3, residual| {
        let step = second
            .and_then(|[duu, _, dvv]| {
                newton_step_along(partial.get(), [duu, dvv][axis].get(), residual)
            })
            .or_else(|| projection_step(partial.get(), residual))?;
        Some(axes[axis].cut(parameters[axis], step).unwrap_or(step))
    };
    let on_u_end = |u| Some([u, along(1, dv, left(residual, du, u))?]);
    let on_v_end = |v| Some([along(0, du, left(residual, dv, v))?, v]);
    match [axes[0].cut(parameters[0], u), axes[1].cut(parameters[1], v)] {
        [None, None] => Some([u, v]),
        [Some(u), None] => on_u_end(u),
        [None, Some(v)] => on_v_end(v),
        [Some(u), Some(v)] => {
            let miss = |[u, v]: [FiniteReal; 2]| left(left(residual, du, u), dv, v).norm();
            let [first, second] = [on_u_end(u)?, on_v_end(v)?];
            Some(if miss(second) < miss(first) {
                second
            } else {
                first
            })
        }
    }
}

/// The step along the longer partial, for a place where the partials are not
/// independent, such as a pole. `None` where that step is within the rounding of
/// `point`: a nearer place can lie in the direction without a partial.
fn longer_partial_step(
    axes: [FootAxis; 2],
    parameters: [FiniteReal; 2],
    [du, dv]: [FiniteVector3; 2],
    residual: Vector3,
    point: FinitePoint3,
) -> Option<[FiniteReal; 2]> {
    let (du, dv) = (du.get(), dv.get());
    let (axis, partial) = if du.norm() > dv.norm() {
        (0, du)
    } else {
        (1, dv)
    };
    let step = projection_step(partial, residual)?;
    let mut steps = [FiniteReal::ZERO; 2];
    steps[axis] = axes[axis].cut(parameters[axis], step).unwrap_or(step);
    let length = partial.norm();
    (steps[axis].get().abs() * length > rounding_at(point.get(), length.min(1.0))).then_some(steps)
}

/// The step to the least of the squared distance to second order, `None` where
/// that has no least.
fn newton_step(
    [du, dv]: [FiniteVector3; 2],
    [duu, duv, dvv]: [FiniteVector3; 3],
    residual: Vector3,
) -> Option<(FiniteReal, FiniteReal)> {
    let (du, dv) = (du.get(), dv.get());
    let uu = du.dot(du) + residual.dot(duu.get());
    let uv = du.dot(dv) + residual.dot(duv.get());
    let vv = dv.dot(dv) + residual.dot(dvv.get());
    let determinant = uu * vv - uv * uv;
    if !(uu > 0.0 && vv > 0.0 && determinant > f64::EPSILON * (uu * vv)) {
        return None;
    }
    let (along_u, along_v) = (residual.dot(du), residual.dot(dv));
    FiniteReal::new((vv * along_u - uv * along_v) / determinant)
        .zip(FiniteReal::new((uu * along_v - uv * along_u) / determinant))
}

fn newton_step_along(
    partial: Vector3,
    curvature: Vector3,
    residual: Vector3,
) -> Option<FiniteReal> {
    let squared = partial.dot(partial);
    let second = squared + residual.dot(curvature);
    (second > f64::EPSILON * squared)
        .then(|| FiniteReal::new(residual.dot(partial) / second))
        .flatten()
}

/// The foot of `target` on `pcurve` lifted through a surface, from `seed`,
/// within the parameter domain of the pcurve. The search is done within
/// `reach` of the target.
///
/// `point_at` and `partials_at` evaluate the surface. The partials are read
/// only where the seed is not within reach.
///
/// # Errors
///
/// Returns the refusal of the decode session.
pub fn pcurve_foot(
    ctx: &DecodeContext<'_>,
    pcurve: &PcurveGeometry,
    target: Point3,
    seed: FiniteReal,
    reach: f64,
    point_at: impl Fn(FinitePoint2) -> Result<Option<FinitePoint3>, ResourceLimit>,
    partials_at: impl Fn(
        FinitePoint2,
    )
        -> Result<Option<SurfacePartials<FinitePoint3, FiniteVector3>>, ResourceLimit>,
) -> Result<Option<Foot<1>>, ResourceLimit> {
    let axis = pcurve
        .parameter_domain(ctx)?
        .map_or(FootAxis::Free, |domain| FootAxis::Within(domain.into()));
    let search = FootSearch {
        axes: [axis],
        steps: 32,
        trials: 13,
        reach,
    };
    bounded_pcurve_foot(ctx, pcurve, &search, target, seed, point_at, partials_at)
}

/// [`pcurve_foot`] within the bounds of `search`.
///
/// # Errors
///
/// Returns the refusal of the decode session.
pub fn bounded_pcurve_foot(
    ctx: &DecodeContext<'_>,
    pcurve: &PcurveGeometry,
    search: &FootSearch<1>,
    target: Point3,
    seed: FiniteReal,
    point_at: impl Fn(FinitePoint2) -> Result<Option<FinitePoint3>, ResourceLimit>,
    partials_at: impl Fn(
        FinitePoint2,
    )
        -> Result<Option<SurfacePartials<FinitePoint3, FiniteVector3>>, ResourceLimit>,
) -> Result<Option<Foot<1>>, ResourceLimit> {
    let Some(seed) = search.axes[0].admit(ExtendedReal::from_finite(seed)) else {
        return Ok(None);
    };
    let Some(uv) = finite_or_refusal(decode::pcurve_uv(ctx, pcurve, seed.get()))? else {
        return Ok(None);
    };
    let Some(point) = point_at(uv)? else {
        return Ok(None);
    };
    let distance = point.get().distance(target);
    if distance <= search.reach {
        return Ok(Some(Foot {
            parameters: [seed],
            point,
            partials: None,
            distance,
            settled: true,
        }));
    }
    curve_foot(search, target, seed, |parameter| {
        let lifted = pcurve_point_and_tangent(ctx, pcurve, parameter.get());
        let Some(uv) = finite_or_refusal(lifted.point)? else {
            return Ok(None);
        };
        let tangent = finite_or_refusal(lifted.tangent)?;
        let Some(partials) = partials_at(uv)? else {
            return Ok(point_at(uv)?.map(|point| FootJet {
                point,
                partials: None,
            }));
        };
        Ok(Some(FootJet {
            point: partials.point,
            partials: tangent
                .and_then(|tangent| partials.along(tangent))
                .map(|lifted| [lifted]),
        }))
    })
}

/// The `most` starts with the least distances, the nearest first. Of equal
/// distances the first given comes first.
pub fn nearest_starts<S>(starts: impl IntoIterator<Item = (f64, S)>, most: usize) -> Vec<S> {
    let mut nearest = Vec::with_capacity(most + 1);
    for (distance, start) in starts {
        let place = nearest.partition_point(|(known, _)| *known <= distance);
        if place < most && !distance.is_nan() {
            nearest.insert(place, (distance, start));
            nearest.truncate(most);
        }
    }
    nearest.into_iter().map(|(_, start)| start).collect()
}

struct Place<const N: usize> {
    foot: Foot<N>,
    step: Option<[FiniteReal; N]>,
    /// The length of the step on the carrier.
    way: f64,
    /// How fast half the squared distance falls where the step starts.
    slope: f64,
    noise: f64,
}

impl<const N: usize> Place<N> {
    /// `None` for a point farther from the target than `limit`.
    #[inline]
    fn within(
        limit: f64,
        target: Point3,
        parameters: [FiniteReal; N],
        jet: FootJet<N>,
        noise: f64,
        step_of: impl FnOnce([FiniteVector3; N], Vector3) -> Option<[FiniteReal; N]>,
    ) -> Option<Self> {
        if definitely_farther(jet.point.get(), target, limit) {
            return None;
        }
        let residual = jet.point.get().vector_from(target);
        let step = jet
            .partials
            .and_then(|partials| Some((partials, step_of(partials, residual)?)));
        let way = step.map(|(partials, step)| moved(&partials, &step));
        Some(Self {
            foot: Foot {
                parameters,
                point: jet.point,
                partials: jet.partials,
                distance: jet.point.get().distance(target),
                settled: false,
            },
            step: step.map(|(_, step)| step),
            way: way.map_or(f64::INFINITY, |way| way.norm()),
            slope: way.map_or(0.0, |way| way.dot(residual)),
            noise,
        })
    }

    /// The rounding of the point, and that of its distance from the target.
    #[inline]
    fn roundings(&self) -> [f64; 2] {
        let least = self.foot.partials.iter().flatten();
        let least = least.fold(0.0_f64, |least, partial| {
            least.max(largest_component(partial.x, partial.y, partial.z))
        });
        [least.min(1.0), least.min(1.0).max(self.foot.distance)]
            .map(|least| rounding_at(self.foot.point.get(), least))
    }
}

#[inline]
fn foot<const N: usize, E>(
    search: &FootSearch<N>,
    target: Point3,
    seed: [FiniteReal; N],
    mut place_at: impl FnMut([FiniteReal; N], f64) -> Result<Option<Place<N>>, E>,
) -> Result<Option<Foot<N>>, E> {
    if !target.is_finite() {
        return Ok(None);
    }
    let Some(seed) = stepped(&search.axes, seed, FiniteReal::ONE, [FiniteReal::ZERO; N]) else {
        return Ok(None);
    };
    let Some(mut here) = place_at(seed, f64::INFINITY)? else {
        return Ok(None);
    };
    let mut nearest = here.foot.distance;
    let mut contracted = f64::INFINITY;
    for _ in 0..search.steps {
        let distance = here.foot.distance;
        if distance <= search.reach {
            break;
        }
        let Some(step) = here.step else {
            return Ok(Some(here.foot));
        };
        let [rounding, distance_rounding] = here.roundings();
        let unsure = distance_rounding.max(here.noise);
        let flat = (here.way / distance) * here.way <= 2.0 * unsure;
        let (limit, contraction) = if flat {
            (nearest + unsure, contracted.min(here.way))
        } else {
            (distance, 0.0)
        };
        let mut scales = successors(Some(FiniteReal::ONE), |scale| Some(scale.halved())).take(
            if here.way <= rounding {
                0
            } else {
                search.trials
            },
        );
        let mut nearer: Option<Place<N>> = None;
        let next = loop {
            let Some(scale) = scales.next() else {
                break nearer;
            };
            let Some(parameters) = stepped(&search.axes, here.foot.parameters, scale, step)
                .filter(|parameters| *parameters != here.foot.parameters)
            else {
                continue;
            };
            let limit = nearer.as_ref().map_or(limit, |nearer| nearer.foot.distance);
            let Some(next) = place_at(parameters, limit)? else {
                continue;
            };
            let gained = 0.5 * (distance - next.foot.distance) * (distance + next.foot.distance);
            let fair = flat || gained >= FAIR_SHARE * scale.get() * here.slope;
            let closer = nearer
                .as_ref()
                .map_or(distance, |nearer| nearer.foot.distance)
                > next.foot.distance;
            if (closer && fair) || (next.foot.distance <= limit && next.way < contraction) {
                break Some(next);
            }
            if closer {
                nearer = Some(next);
            }
        };
        let Some(next) = next else {
            here.foot.settled = true;
            return Ok(Some(here.foot));
        };
        if flat {
            contracted = contraction;
        }
        nearest = nearest.min(next.foot.distance);
        here = next;
    }
    here.foot.settled = here.foot.distance <= search.reach;
    Ok(Some(here.foot))
}

/// Returns `true` only when `a.distance(b) > threshold` strictly in IEEE-754
/// arithmetic, avoiding `portable_hypot` on clearly rejected candidates.
#[inline]
#[must_use]
pub fn definitely_farther(a: Point3, b: Point3, threshold: f64) -> bool {
    let dx = (a.x - b.x).abs();
    let dy = (a.y - b.y).abs();
    let dz = (a.z - b.z).abs();
    let max_d = dx.max(dy).max(dz);
    if max_d > threshold {
        return true;
    }
    if (1.0e-120..=1.0e120).contains(&threshold) {
        let sq = dx * dx + dy * dy + dz * dz;
        let bound = threshold * threshold * (1.0 + 32.0 * f64::EPSILON);
        if sq > bound {
            return true;
        }
    }
    false
}

#[inline]
fn moved<const N: usize>(partials: &[FiniteVector3; N], step: &[FiniteReal; N]) -> Vector3 {
    let mut way = Vector3::new(0.0, 0.0, 0.0);
    for (partial, step) in partials.iter().zip(step) {
        way.x += partial.x * step.get();
        way.y += partial.y * step.get();
        way.z += partial.z * step.get();
    }
    way
}

/// The rounding of a computed point and of its distance from a near one.
/// `least` is the size of the terms that a point near the origin is summed from.
#[inline]
#[must_use]
pub fn rounding_at(point: Point3, least: f64) -> f64 {
    64.0 * f64::EPSILON * least.max(largest_component(point.x, point.y, point.z))
}

#[inline]
fn largest_component(x: f64, y: f64, z: f64) -> f64 {
    x.abs().max(y.abs()).max(z.abs())
}

#[inline]
fn stepped<const N: usize>(
    axes: &[FootAxis; N],
    parameters: [FiniteReal; N],
    scale: FiniteReal,
    step: [FiniteReal; N],
) -> Option<[FiniteReal; N]> {
    let mut candidate = parameters;
    for (index, value) in candidate.iter_mut().enumerate() {
        *value = axes[index].admit(ExtendedReal::stepped(*value, scale, step[index]))?;
    }
    Some(candidate)
}

#[cfg(test)]
mod tests;
