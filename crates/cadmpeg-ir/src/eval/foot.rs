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

    /// The step to the end of the interval, where `parameter` stands at that
    /// end to rounding and `step` leads out of it.
    #[inline]
    fn rest(self, parameter: FiniteReal, step: FiniteReal) -> Option<FiniteReal> {
        let Self::Within(domain) = self else {
            return None;
        };
        let [lower, upper] = domain.finite_endpoints();
        let end = if step > FiniteReal::ZERO {
            lower
        } else if step < FiniteReal::ZERO {
            upper
        } else {
            return None;
        };
        let rest = parameter.get() - end.get();
        let rounding = 4.0 * f64::EPSILON * lower.get().abs().max(upper.get().abs());
        FiniteReal::new(rest).filter(|_| rest.abs() <= rounding)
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
        |_, [tangent], residual| projection_step(tangent.get(), residual).map(|step| [step]),
        |[parameter]| jet(parameter),
    )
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
        |parameters, [du, dv], residual| {
            let (u, v) = fast_gauss_newton_step(du, dv, residual)?;
            let [u_axis, v_axis] = search.axes;
            let rest = [u_axis.rest(parameters[0], u), v_axis.rest(parameters[1], v)];
            // The step on an edge is the one along that edge. At a corner at
            // most one of the two edges leads inside.
            let u_edge = || projection_step(du.get(), residual);
            let v_edge = || projection_step(dv.get(), residual);
            match rest {
                [None, None] => Some([u, v]),
                [Some(u), None] => Some([u, v_edge()?]),
                [None, Some(v)] => Some([u_edge()?, v]),
                [Some(_), Some(_)] => Some([u_edge()?, v_edge()?]),
            }
        },
        jet,
    )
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
    let Some(seed) = axis.admit(ExtendedReal::from_finite(seed)) else {
        return Ok(None);
    };
    let Some(uv) = finite_or_refusal(decode::pcurve_uv(ctx, pcurve, seed.get()))? else {
        return Ok(None);
    };
    let Some(point) = point_at(uv)? else {
        return Ok(None);
    };
    let distance = point.get().distance(target);
    if distance <= reach {
        return Ok(Some(Foot {
            parameters: [seed],
            point,
            partials: None,
            distance,
            settled: true,
        }));
    }
    let search = FootSearch {
        axes: [axis],
        steps: 32,
        trials: 13,
        reach,
    };
    curve_foot(&search, target, seed, |parameter| {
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
        let rounding = rounding_at(here.point.get());
        let next = if way <= rounding {
            None
        } else if way <= 2.0 * rounding * (here.distance / way) {
            if way < contracted {
                contracted = way;
                trial(&search.axes, target, &here, FiniteReal::ONE, step, &mut jet)?
                    .filter(|next| next.distance <= here.distance + rounding)
            } else {
                None
            }
        } else {
            nearer(&search.axes, target, &here, step, search.trials, &mut jet)?
        };
        let Some(next) = next else {
            here.settled = true;
            return Ok(Some(here));
        };
        here = next;
    }
    here.settled = here.distance <= search.reach;
    Ok(Some(here))
}

/// The length of the way that `step` moves the point, to first order.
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
#[inline]
#[must_use]
pub fn rounding_at(point: Point3) -> f64 {
    let scale = 1.0_f64
        .max(point.x.abs())
        .max(point.y.abs())
        .max(point.z.abs());
    64.0 * f64::EPSILON * scale
}

/// The place that `scale` of `step` reaches from `here`, absent where that
/// is `here` itself or a place without a value.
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

/// The place strictly nearer `target` than `here` that the first of `trials`
/// scales of `step` reaches.
#[inline]
fn nearer<const N: usize, E>(
    axes: &[FootAxis; N],
    target: Point3,
    here: &Foot<N>,
    step: [FiniteReal; N],
    trials: usize,
    mut jet: impl FnMut([FiniteReal; N]) -> Result<Option<FootJet<N>>, E>,
) -> Result<Option<Foot<N>>, E> {
    let step = shortened(axes, here.parameters, step);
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

/// `parameters` less `scale` of `step`, within `axes`.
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

/// `step`, cut as a whole at the first end of a bounded axis that it passes.
/// The halvings then divide the way to that end, and the direction stays that
/// of `step`: on a skew surface another direction can lead away from the
/// target. An axis that stands at its end does not cut the others.
#[inline]
fn shortened<const N: usize>(
    axes: &[FootAxis; N],
    parameters: [FiniteReal; N],
    mut step: [FiniteReal; N],
) -> [FiniteReal; N] {
    let mut part = 1.0;
    let mut first = None;
    for (index, axis) in axes.iter().enumerate() {
        if let Some(rest) = axis.rest(parameters[index], step[index]) {
            step[index] = rest;
            continue;
        }
        let FootAxis::Within(domain) = axis else {
            continue;
        };
        let full = ExtendedReal::stepped(parameters[index], FiniteReal::ONE, step[index]);
        let reached = domain.project(full);
        if full.finite() == Some(reached) {
            continue;
        }
        let way = parameters[index].get() - reached.get();
        let share = way / step[index].get();
        if share < part {
            part = share;
            first = Some((index, way));
        }
    }
    if let Some((end, way)) = first {
        for (index, step) in step.iter_mut().enumerate() {
            let cut = if index == end { way } else { step.get() * part };
            *step = FiniteReal::new(cut).unwrap_or(*step);
        }
    }
    step
}

#[cfg(test)]
mod tests;
