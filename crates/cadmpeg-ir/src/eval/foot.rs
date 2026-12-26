// SPDX-License-Identifier: Apache-2.0
//! Nearest-point search from a seed: the foot of a target point on a curve, on
//! a surface, or on a pcurve lifted through a surface.
//!
//! Each search takes Gauss-Newton steps and halves each step until it comes
//! strictly closer to the target, so a step that lands at an equal distance
//! does not end the search. Near the foot the distance changes by less than
//! its rounding and cannot tell which place is nearer; there the search
//! follows its steps while they contract, so the parameters are those of the
//! foot to rounding. The caller keeps what belongs to its carrier: the seeds,
//! the evaluators with their resource limits, the bounds of the parameters,
//! and the tolerance that admits the foot. A search is local. It does not
//! prove that its foot is the nearest one.

use super::{decode, finite_or_refusal, pcurve_point_and_tangent, SurfacePartials};
use crate::geometry::pcurve::PcurveGeometry;
use crate::geometry::CurveGeometry;
use crate::math::solve::{fast_gauss_newton_step, projection_step};
use crate::math::{Point3, Vector3};
use crate::scalar::{ExtendedReal, FiniteReal};
use crate::topology::ParameterInterval;
use crate::units::{FinitePoint2, FinitePoint3, FiniteVector3};
use cadmpeg_core::decode::{DecodeContext, ResourceLimit};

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

    /// The axis over `domain`, one period of it when `periodic`.
    #[must_use]
    pub const fn over(domain: ParameterInterval, periodic: bool) -> Self {
        if periodic {
            Self::Around(domain)
        } else {
            Self::Within(domain)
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

    fn admit(self, value: ExtendedReal) -> Option<FiniteReal> {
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
#[derive(Clone, Copy, Debug)]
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
    foot(
        search,
        target,
        [seed],
        |[parameter], [tangent], residual| {
            let step = projection_step(tangent.get(), residual)?;
            Some([search.axes[0].cut(parameter, step).unwrap_or(step)])
        },
        |[parameter]| jet(parameter),
    )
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
/// # Errors
///
/// Returns the first refusal of `jet`.
pub fn surface_foot<E>(
    search: &FootSearch<2>,
    target: Point3,
    seed: [FiniteReal; 2],
    jet: impl FnMut([FiniteReal; 2]) -> Result<Option<FootJet<2>>, E>,
) -> Result<Option<Foot<2>>, E> {
    foot(
        search,
        target,
        seed,
        |parameters, partials, residual| surface_step(search.axes, parameters, partials, residual),
        jet,
    )
}

#[inline]
fn surface_step(
    axes: [FootAxis; 2],
    parameters: [FiniteReal; 2],
    [du, dv]: [FiniteVector3; 2],
    residual: Vector3,
) -> Option<[FiniteReal; 2]> {
    let (u, v) = fast_gauss_newton_step(du, dv, residual)?;
    let left = |residual: Vector3, partial: FiniteVector3, step: FiniteReal| {
        Vector3::new(
            residual.x - partial.x * step.get(),
            residual.y - partial.y * step.get(),
            residual.z - partial.z * step.get(),
        )
    };
    let along = |axis: usize, partial: FiniteVector3, residual| {
        let step = projection_step(partial.get(), residual)?;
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

impl<const N: usize> Foot<N> {
    fn new(target: Point3, parameters: [FiniteReal; N], jet: FootJet<N>) -> Self {
        Self {
            parameters,
            point: jet.point,
            partials: jet.partials,
            distance: jet.point.get().distance(target),
            settled: false,
        }
    }
}

#[inline]
fn foot<const N: usize, E>(
    search: &FootSearch<N>,
    target: Point3,
    seed: [FiniteReal; N],
    step_of: impl Fn([FiniteReal; N], [FiniteVector3; N], Vector3) -> Option<[FiniteReal; N]>,
    mut jet: impl FnMut([FiniteReal; N]) -> Result<Option<FootJet<N>>, E>,
) -> Result<Option<Foot<N>>, E> {
    if !target.is_finite() {
        return Ok(None);
    }
    let mut parameters = seed;
    for (parameter, axis) in parameters.iter_mut().zip(&search.axes) {
        let Some(admitted) = axis.admit(ExtendedReal::from_finite(*parameter)) else {
            return Ok(None);
        };
        *parameter = admitted;
    }
    let Some(seeded) = jet(parameters)? else {
        return Ok(None);
    };
    let mut here = Foot::new(target, parameters, seeded);
    let mut best_distance = here.distance;
    let mut contracted = f64::INFINITY;
    for _ in 0..search.steps {
        if here.distance <= search.reach {
            break;
        }
        let residual = here.point.get().vector_from(target);
        let Some((partials, step)) = here
            .partials
            .and_then(|partials| Some((partials, step_of(here.parameters, partials, residual)?)))
        else {
            return Ok(Some(here));
        };
        let way = length_of(&partials, &step);
        let least = partials.iter().fold(0.0_f64, |least, partial| {
            least.max(largest_component(partial.x, partial.y, partial.z))
        });
        let rounding = rounding_at(here.point.get(), least.min(1.0));
        let distance_rounding = rounding_at(here.point.get(), here.distance.max(least.min(1.0)));
        let next = if way <= rounding {
            None
        } else if here.distance > 0.0 && (way / here.distance) * way <= 2.0 * distance_rounding {
            let cap = contracted.min(way);
            let accepted = damped_contract(
                &search.axes,
                target,
                &here,
                step,
                search.trials,
                best_distance + distance_rounding,
                cap,
                &step_of,
                &mut jet,
            )?;
            if accepted.is_some() {
                contracted = cap;
            }
            accepted
        } else {
            nearer(&search.axes, target, &here, step, search.trials, &mut jet)?
        };
        let Some(next) = next else {
            here.settled = true;
            return Ok(Some(here));
        };
        if next.distance < best_distance {
            best_distance = next.distance;
        }
        here = next;
    }
    here.settled = here.distance <= search.reach;
    Ok(Some(here))
}

#[inline]
fn length_of<const N: usize>(partials: &[FiniteVector3; N], step: &[FiniteReal; N]) -> f64 {
    let mut way = Vector3::new(0.0, 0.0, 0.0);
    for (partial, step) in partials.iter().zip(step) {
        way.x += partial.x * step.get();
        way.y += partial.y * step.get();
        way.z += partial.z * step.get();
    }
    way.norm()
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
fn trial<const N: usize, E>(
    axes: &[FootAxis; N],
    target: Point3,
    here: &Foot<N>,
    scale: FiniteReal,
    step: [FiniteReal; N],
    mut jet: impl FnMut([FiniteReal; N]) -> Result<Option<FootJet<N>>, E>,
) -> Result<Option<Foot<N>>, E> {
    let Some(parameters) = stepped(axes, here.parameters, scale, step) else {
        return Ok(None);
    };
    if parameters == here.parameters {
        return Ok(None);
    }
    Ok(jet(parameters)?.map(|jet| Foot::new(target, parameters, jet)))
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn damped_contract<const N: usize, E>(
    axes: &[FootAxis; N],
    target: Point3,
    here: &Foot<N>,
    step: [FiniteReal; N],
    trials: usize,
    distance_limit: f64,
    way_limit: f64,
    step_of: &impl Fn([FiniteReal; N], [FiniteVector3; N], Vector3) -> Option<[FiniteReal; N]>,
    mut jet: impl FnMut([FiniteReal; N]) -> Result<Option<FootJet<N>>, E>,
) -> Result<Option<Foot<N>>, E> {
    let mut scale = FiniteReal::ONE;
    for _ in 0..trials {
        if let Some(place) = trial(axes, target, here, scale, step, &mut jet)? {
            if place.distance < here.distance {
                return Ok(Some(place));
            }
            if place.distance <= distance_limit {
                let next_residual = place.point.get().vector_from(target);
                let next_way = place.partials.and_then(|partials| {
                    let next_step = step_of(place.parameters, partials, next_residual)?;
                    Some(length_of(&partials, &next_step))
                });
                if next_way.is_some_and(|next_way| next_way < way_limit) {
                    return Ok(Some(place));
                }
            }
        }
        scale = scale.halved();
    }
    Ok(None)
}

#[inline]
fn nearer<const N: usize, E>(
    axes: &[FootAxis; N],
    target: Point3,
    here: &Foot<N>,
    step: [FiniteReal; N],
    trials: usize,
    mut jet: impl FnMut([FiniteReal; N]) -> Result<Option<FootJet<N>>, E>,
) -> Result<Option<Foot<N>>, E> {
    let mut scale = FiniteReal::ONE;
    for _ in 0..trials {
        let place = trial(axes, target, here, scale, step, &mut jet)?;
        if let Some(place) = place.filter(|place| place.distance < here.distance) {
            return Ok(Some(place));
        }
        scale = scale.halved();
    }
    Ok(None)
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
