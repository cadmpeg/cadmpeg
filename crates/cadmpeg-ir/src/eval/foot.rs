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
use crate::math::{power_of_two_product, Point3, Vector3};
use crate::numeric::solve::{
    fast_gauss_newton_step, fast_gauss_newton_step_plain, projection_step,
};
use crate::scalar::ParameterInterval;
use crate::scalar::{ExtendedReal, FiniteReal};
use crate::scalar::{FinitePoint2, FinitePoint3, FiniteVector3};
use cadmpeg_core::decode::{DecodeContext, ResourceLimit};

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

/// The share of a domain within which a parameter is at an end of it.
const END_SHARE: f64 = 1e-9;

/// The other end of the domain `[low, high]` for a parameter at one end of it,
/// none for a parameter between them. On a surface that closes on itself both
/// ends are one seam, and a search that stops at one goes on from the other.
#[must_use]
pub fn other_end([low, high]: [f64; 2], value: f64) -> Option<f64> {
    let span = (high - low).abs();
    let slack = if span.is_finite() {
        END_SHARE * span.max(1.0)
    } else {
        (2.0 * END_SHARE) * (0.5 * high - 0.5 * low).abs()
    };
    if (value - high).abs() <= slack {
        Some(low)
    } else if (value - low).abs() <= slack {
        Some(high)
    } else {
        None
    }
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

    #[inline]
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

/// A first-order surface jet with an explicit evaluation noise bound beyond
/// floating-point rounding.
#[derive(Clone, Copy, Debug)]
pub struct NoisyFootJet {
    /// The point.
    pub point: FinitePoint3,
    /// The first partial derivatives. Without them the search ends here.
    pub partials: Option<[FiniteVector3; 2]>,
    /// How far the point can lie from the exact one, beyond its rounding.
    pub noise: f64,
}

impl From<NoisyFootJet> for SecondOrderJet {
    fn from(jet: NoisyFootJet) -> Self {
        Self {
            point: jet.point,
            partials: jet.partials,
            second: None,
            noise: jet.noise,
        }
    }
}

/// A surface jet accepted by [`surface_foot`].
pub trait SurfaceJet: Into<SecondOrderJet> {
    /// Whether this jet may supply second partial derivatives.
    const HAS_SECOND: bool;
    /// Whether this jet may supply nonzero evaluation noise.
    const HAS_NOISE: bool;
    /// Whether distance and step norms may use IEEE-754 `sqrt(x^2 + y^2 + z^2)`
    /// inside `[1e-120, 1e120]` instead of `libm::hypot`.
    const FAST_NORM: bool = false;

    /// The surface point.
    fn point(&self) -> FinitePoint3;
    /// The first partial derivatives, if any.
    fn partials(&self) -> Option<[FiniteVector3; 2]>;
    /// The second partial derivatives `[duu, duv, dvv]`, if any.
    fn second(&self) -> Option<[FiniteVector3; 3]>;
    /// How far the point can lie from the exact one, beyond its rounding.
    fn noise(&self) -> f64;
}

impl SurfaceJet for FootJet<2> {
    const HAS_SECOND: bool = false;
    const HAS_NOISE: bool = false;

    #[inline]
    fn point(&self) -> FinitePoint3 {
        self.point
    }

    #[inline]
    fn partials(&self) -> Option<[FiniteVector3; 2]> {
        self.partials
    }

    #[inline]
    fn second(&self) -> Option<[FiniteVector3; 3]> {
        None
    }

    #[inline]
    fn noise(&self) -> f64 {
        0.0
    }
}

/// First-order [`FootJet<2>`] wrapper opting into IEEE-754
/// `sqrt(x^2 + y^2 + z^2)` norms inside `[1e-120, 1e120]` for callers whose
/// tolerances allow `<= 1 ULP` norm rounding without affecting decode callers.
#[derive(Clone, Copy, Debug)]
pub struct FastNormFootJet(pub FootJet<2>);

impl From<FastNormFootJet> for SecondOrderJet {
    #[inline]
    fn from(jet: FastNormFootJet) -> Self {
        jet.0.into()
    }
}

impl SurfaceJet for FastNormFootJet {
    const HAS_SECOND: bool = false;
    const HAS_NOISE: bool = false;
    const FAST_NORM: bool = true;

    #[inline]
    fn point(&self) -> FinitePoint3 {
        self.0.point
    }

    #[inline]
    fn partials(&self) -> Option<[FiniteVector3; 2]> {
        self.0.partials
    }

    #[inline]
    fn second(&self) -> Option<[FiniteVector3; 3]> {
        None
    }

    #[inline]
    fn noise(&self) -> f64 {
        0.0
    }
}

impl SurfaceJet for NoisyFootJet {
    const HAS_SECOND: bool = false;
    const HAS_NOISE: bool = true;

    #[inline]
    fn point(&self) -> FinitePoint3 {
        self.point
    }

    #[inline]
    fn partials(&self) -> Option<[FiniteVector3; 2]> {
        self.partials
    }

    #[inline]
    fn second(&self) -> Option<[FiniteVector3; 3]> {
        None
    }

    #[inline]
    fn noise(&self) -> f64 {
        self.noise
    }
}

impl SurfaceJet for SecondOrderJet {
    const HAS_SECOND: bool = true;
    const HAS_NOISE: bool = true;

    #[inline]
    fn point(&self) -> FinitePoint3 {
        self.point
    }

    #[inline]
    fn partials(&self) -> Option<[FiniteVector3; 2]> {
        self.partials
    }

    #[inline]
    fn second(&self) -> Option<[FiniteVector3; 3]> {
        self.second
    }

    #[inline]
    fn noise(&self) -> f64 {
        self.noise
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
    jet: impl FnMut(FiniteReal) -> Result<Option<FootJet<1>>, E>,
) -> Result<Option<Foot<1>>, E> {
    curve_foot_with::<E, false>(search, target, seed, jet)
}

/// [`curve_foot`] using [`crate::numeric::solve::projection_step_plain`] for
/// each Newton step.
///
/// # Errors
///
/// Returns the first refusal of `jet`.
pub fn curve_foot_plain<E>(
    search: &FootSearch<1>,
    target: Point3,
    seed: FiniteReal,
    jet: impl FnMut(FiniteReal) -> Result<Option<FootJet<1>>, E>,
) -> Result<Option<Foot<1>>, E> {
    curve_foot_with::<E, true>(search, target, seed, jet)
}

fn curve_foot_with<E, const PLAIN_STEP: bool>(
    search: &FootSearch<1>,
    target: Point3,
    seed: FiniteReal,
    mut jet: impl FnMut(FiniteReal) -> Result<Option<FootJet<1>>, E>,
) -> Result<Option<Foot<1>>, E> {
    if !target.is_finite() {
        return Ok(None);
    }
    let Some(seed) = stepped(&search.axes, [seed], FiniteReal::ONE, [FiniteReal::ZERO]) else {
        return Ok(None);
    };
    let Some(seed_jet) = jet(seed[0])? else {
        return Ok(None);
    };
    let shift = foot_shift(seed_jet.point.get(), target);
    let target_s = scale_point(target, -shift);
    let reach_s = scale_f64(search.reach, -shift);
    let seed_residual = scale_point(seed_jet.point.get(), -shift).vector_from(target_s);
    let seed_distance = seed_residual.norm();
    let mut here = CurveCandidate {
        parameters: seed,
        jet: seed_jet,
        residual: seed_residual,
        distance: seed_distance,
    };
    let mut precomputed: Option<([FiniteReal; 1], Vector3, f64)> = None;
    let mut nearest = here.distance;
    let mut contracted = f64::INFINITY;
    let step_for = |tangent: Vector3, residual: Vector3| {
        if PLAIN_STEP {
            crate::numeric::solve::projection_step_plain(tangent, residual)
        } else {
            projection_step(tangent, residual)
        }
    };
    for _ in 0..search.steps {
        let distance = here.distance;
        if distance <= reach_s {
            break;
        }
        let (step, way_vec, way) = if let Some(cached) = precomputed.take() {
            cached
        } else {
            let Some([tangent]) = here.jet.partials else {
                return Ok(Some(unscaled_foot(here.into_foot(false), target, shift)));
            };
            let tangent = scale_finite_vec(tangent, -shift);
            let Some(step) = step_for(tangent.get(), here.residual) else {
                return Ok(Some(unscaled_foot(here.into_foot(false), target, shift)));
            };
            let step = [search.axes[0].cut(here.parameters[0], step).unwrap_or(step)];
            let way_vec = moved(&[tangent], &step);
            let way = way_vec.norm();
            (step, way_vec, way)
        };
        let point_s = scale_finite_point(here.jet.point, -shift);
        let partials_s = here.jet.partials.map(|[t]| [scale_finite_vec(t, -shift)]);
        let [rounding, distance_rounding] = roundings_of(point_s, partials_s, distance);
        if way <= rounding || search.trials == 0 {
            return Ok(Some(unscaled_foot(here.into_foot(true), target, shift)));
        }
        let unsure = distance_rounding;
        let flat = (way / distance) * way <= 2.0 * unsure;
        let (limit, contraction) = if flat {
            (nearest + unsure, contracted.min(way))
        } else {
            (distance, 0.0)
        };
        let slope = if flat {
            0.0
        } else {
            way_vec.dot(here.residual)
        };
        let mut scale = FiniteReal::ONE;
        let mut nearer: Option<CurveCandidate> = None;
        let mut accepted: Option<(CurveCandidate, Option<PrecomputedStep<1>>)> = None;
        for trial in 0..search.trials {
            if trial > 0 {
                scale = scale.halved();
            }
            let Some(parameters) = stepped(&search.axes, here.parameters, scale, step)
                .filter(|parameters| *parameters != here.parameters)
            else {
                continue;
            };
            let trial_limit = nearer.as_ref().map_or(limit, |nearer| nearer.distance);
            let Some(cand_jet) = jet(parameters[0])? else {
                continue;
            };
            let cand_residual = scale_point(cand_jet.point.get(), -shift).vector_from(target_s);
            if definitely_farther_residual(cand_residual, trial_limit) {
                continue;
            }
            let cand_distance = cand_residual.norm();
            let best_distance = nearer.as_ref().map_or(distance, |nearer| nearer.distance);
            let closer = best_distance > cand_distance;
            if closer {
                let fair = if flat {
                    true
                } else {
                    let gained =
                        (distance - cand_distance) * (0.5 * distance + 0.5 * cand_distance);
                    gained >= FAIR_SHARE * scale.get() * slope
                };
                let cand = CurveCandidate {
                    parameters,
                    jet: cand_jet,
                    residual: cand_residual,
                    distance: cand_distance,
                };
                if fair {
                    accepted = Some((cand, None));
                    break;
                }
                nearer = Some(cand);
            } else if flat && cand_distance <= trial_limit {
                if let Some([tangent]) = cand_jet.partials {
                    let tangent = scale_finite_vec(tangent, -shift);
                    if let Some(raw_step) = step_for(tangent.get(), cand_residual) {
                        let cand_step = [search.axes[0]
                            .cut(parameters[0], raw_step)
                            .unwrap_or(raw_step)];
                        let cand_way_vec = moved(&[tangent], &cand_step);
                        if !definitely_ge_norm(cand_way_vec, contraction) {
                            let cand_way = cand_way_vec.norm();
                            if cand_way < contraction {
                                accepted = Some((
                                    CurveCandidate {
                                        parameters,
                                        jet: cand_jet,
                                        residual: cand_residual,
                                        distance: cand_distance,
                                    },
                                    Some((cand_step, cand_way_vec, cand_way)),
                                ));
                                break;
                            }
                        }
                    }
                }
            }
        }
        let next = accepted.or_else(|| nearer.map(|cand| (cand, None)));
        let Some((next_here, next_precomputed)) = next else {
            return Ok(Some(unscaled_foot(here.into_foot(true), target, shift)));
        };
        if flat {
            contracted = contraction;
        }
        nearest = nearest.min(next_here.distance);
        here = next_here;
        precomputed = next_precomputed;
    }
    let settled = here.distance <= reach_s;
    Ok(Some(unscaled_foot(here.into_foot(settled), target, shift)))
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
            partials: tangent.map(|tangent| [tangent]),
            ..FootJet::new(point)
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
pub fn surface_foot<J: SurfaceJet, E>(
    search: &FootSearch<2>,
    target: Point3,
    seed: [FiniteReal; 2],
    mut jet: impl FnMut([FiniteReal; 2], f64) -> Result<Option<J>, E>,
) -> Result<Option<Foot<2>>, E> {
    if !target.is_finite() {
        return Ok(None);
    }
    let Some(seed) = stepped(&search.axes, seed, FiniteReal::ONE, [FiniteReal::ZERO; 2]) else {
        return Ok(None);
    };
    let Some(seed_jet) = jet(seed, f64::INFINITY)? else {
        return Ok(None);
    };
    let shift = foot_shift(seed_jet.point().get(), target);
    if shift == 0 {
        surface_foot_unshifted(search, target, seed, seed_jet, &mut jet)
    } else {
        surface_foot_shifted(search, target, seed, seed_jet, shift, &mut jet)
    }
}

#[inline]
fn surface_foot_unshifted<J: SurfaceJet, E>(
    search: &FootSearch<2>,
    target: Point3,
    seed: [FiniteReal; 2],
    seed_jet: J,
    jet: &mut impl FnMut([FiniteReal; 2], f64) -> Result<Option<J>, E>,
) -> Result<Option<Foot<2>>, E> {
    macro_rules! norm_of {
        ($v:expr) => {{
            let norm_v = $v;
            if J::FAST_NORM && norm_v.is_finite() {
                let max_c = largest_component_finite(norm_v.x, norm_v.y, norm_v.z);
                if (1.0e-120..=1.0e120).contains(&max_c) {
                    ((norm_v.x * norm_v.x + norm_v.y * norm_v.y) + norm_v.z * norm_v.z).sqrt()
                } else {
                    norm_v.norm()
                }
            } else {
                norm_v.norm()
            }
        }};
    }
    let reach = search.reach;
    let both_free = matches!(search.axes, [FootAxis::Free, FootAxis::Free]);
    let seed_residual = seed_jet.point().get().vector_from(target);
    let seed_distance = norm_of!(seed_residual);
    let mut here = SurfaceCandidate {
        parameters: seed,
        jet: seed_jet,
        residual: seed_residual,
        distance: seed_distance,
    };
    let mut precomputed: Option<([FiniteReal; 2], Vector3, f64)> = None;
    let mut nearest = here.distance;
    let mut contracted = f64::INFINITY;
    for _ in 0..search.steps {
        let distance = here.distance;
        if distance <= reach {
            break;
        }
        let (step, way_vec, way) = if let Some(cached) = precomputed.take() {
            cached
        } else {
            let Some(partials) = here.jet.partials() else {
                return Ok(Some(here.into_foot(false)));
            };
            let point = here.jet.point();
            let step = if J::HAS_SECOND {
                surface_step_for::<J>(
                    search.axes,
                    here.parameters,
                    partials,
                    here.jet.second(),
                    here.residual,
                    point,
                )
            } else {
                let [du, dv] = partials;
                let gn_step = if J::FAST_NORM {
                    fast_gauss_newton_step_plain(du, dv, here.residual)
                } else {
                    fast_gauss_newton_step(du, dv, here.residual)
                };
                let direct = gn_step.and_then(|(u, v)| {
                    if both_free {
                        return Some([u, v]);
                    }
                    let cut_u = search.axes[0].cut(here.parameters[0], u);
                    let cut_v = search.axes[1].cut(here.parameters[1], v);
                    if cut_u.is_none() && cut_v.is_none() {
                        Some([u, v])
                    } else {
                        surface_step_clamped(
                            search.axes,
                            here.parameters,
                            partials,
                            None,
                            here.residual,
                            cut_u,
                            cut_v,
                        )
                    }
                });
                direct.or_else(|| {
                    longer_partial_step(
                        search.axes,
                        here.parameters,
                        partials,
                        here.residual,
                        point,
                    )
                })
            };
            let Some(step) = step else {
                return Ok(Some(here.into_foot(false)));
            };
            let way_vec = moved(&partials, &step);
            let way = norm_of!(way_vec);
            (step, way_vec, way)
        };
        let [rounding, distance_rounding] =
            roundings_of(here.jet.point(), here.jet.partials(), distance);
        if way <= rounding || search.trials == 0 {
            return Ok(Some(here.into_foot(true)));
        }
        let unsure = if J::HAS_NOISE {
            distance_rounding.max(here.jet.noise())
        } else {
            distance_rounding
        };
        let flat = if J::FAST_NORM
            && (1.0e-120..=1.0e120).contains(&distance)
            && way <= 1.0e120
            && unsure <= 1.0e120
        {
            way * way <= (2.0 * unsure) * distance
        } else {
            (way / distance) * way <= 2.0 * unsure
        };
        let (limit, contraction) = if flat {
            (nearest + unsure, contracted.min(way))
        } else {
            (distance, 0.0)
        };
        let slope = if flat {
            0.0
        } else if J::FAST_NORM && way_vec.is_finite() {
            let wm = largest_component_finite(way_vec.x, way_vec.y, way_vec.z);
            let rm = largest_component_finite(here.residual.x, here.residual.y, here.residual.z);
            if wm <= 1.0e120
                && rm <= 1.0e120
                && (wm == 0.0 || wm >= 1.0e-120)
                && (rm == 0.0 || rm >= 1.0e-120)
            {
                (way_vec.x * here.residual.x + way_vec.y * here.residual.y)
                    + way_vec.z * here.residual.z
            } else {
                way_vec.dot(here.residual)
            }
        } else {
            way_vec.dot(here.residual)
        };
        let mut scale = FiniteReal::ONE;
        let mut nearer: Option<SurfaceCandidate<J>> = None;
        let mut accepted: Option<(SurfaceCandidate<J>, Option<PrecomputedStep<2>>)> = None;
        for trial in 0..search.trials {
            if trial > 0 {
                scale = scale.halved();
            }
            let next_params = if both_free {
                FiniteReal::new(here.parameters[0].get() - scale.get() * step[0].get())
                    .zip(FiniteReal::new(
                        here.parameters[1].get() - scale.get() * step[1].get(),
                    ))
                    .map(|(u, v)| [u, v])
            } else {
                stepped(&search.axes, here.parameters, scale, step)
            };
            let Some(parameters) = next_params.filter(|parameters| *parameters != here.parameters)
            else {
                continue;
            };
            let trial_limit = nearer.as_ref().map_or(limit, |nearer| nearer.distance);
            let Some(cand_jet) = jet(parameters, trial_limit)? else {
                continue;
            };
            let cand_residual = cand_jet.point().get().vector_from(target);
            if definitely_farther_residual(cand_residual, trial_limit) {
                continue;
            }
            let cand_distance = norm_of!(cand_residual);
            let best_distance = nearer.as_ref().map_or(distance, |nearer| nearer.distance);
            let closer = best_distance > cand_distance;
            if closer {
                let fair = if flat {
                    true
                } else {
                    let gained =
                        (distance - cand_distance) * (0.5 * distance + 0.5 * cand_distance);
                    gained >= FAIR_SHARE * scale.get() * slope
                };
                let cand = SurfaceCandidate {
                    parameters,
                    jet: cand_jet,
                    residual: cand_residual,
                    distance: cand_distance,
                };
                if fair {
                    accepted = Some((cand, None));
                    break;
                }
                nearer = Some(cand);
            } else if flat && cand_distance <= trial_limit {
                if let Some(cand_partials) = cand_jet.partials() {
                    let cand_second = if J::HAS_SECOND {
                        cand_jet.second()
                    } else {
                        None
                    };
                    if let Some(cand_step) = surface_step_for::<J>(
                        search.axes,
                        parameters,
                        cand_partials,
                        cand_second,
                        cand_residual,
                        cand_jet.point(),
                    ) {
                        let cand_way_vec = moved(&cand_partials, &cand_step);
                        if !definitely_ge_norm(cand_way_vec, contraction) {
                            let cand_way = norm_of!(cand_way_vec);
                            if cand_way < contraction {
                                accepted = Some((
                                    SurfaceCandidate {
                                        parameters,
                                        jet: cand_jet,
                                        residual: cand_residual,
                                        distance: cand_distance,
                                    },
                                    Some((cand_step, cand_way_vec, cand_way)),
                                ));
                                break;
                            }
                        }
                    }
                }
            }
        }
        let next = accepted.or_else(|| nearer.map(|cand| (cand, None)));
        let Some((next_here, next_precomputed)) = next else {
            return Ok(Some(here.into_foot(true)));
        };
        if flat {
            contracted = contraction;
        }
        nearest = nearest.min(next_here.distance);
        here = next_here;
        precomputed = next_precomputed;
    }
    let settled = here.distance <= reach;
    Ok(Some(here.into_foot(settled)))
}

#[cold]
#[inline(never)]
fn surface_foot_shifted<J: SurfaceJet, E>(
    search: &FootSearch<2>,
    target: Point3,
    seed: [FiniteReal; 2],
    seed_jet: J,
    shift: i32,
    jet: &mut impl FnMut([FiniteReal; 2], f64) -> Result<Option<J>, E>,
) -> Result<Option<Foot<2>>, E> {
    macro_rules! norm_of {
        ($v:expr) => {{
            let norm_v = $v;
            if J::FAST_NORM && norm_v.is_finite() {
                let max_c = largest_component_finite(norm_v.x, norm_v.y, norm_v.z);
                if (1.0e-120..=1.0e120).contains(&max_c) {
                    ((norm_v.x * norm_v.x + norm_v.y * norm_v.y) + norm_v.z * norm_v.z).sqrt()
                } else {
                    norm_v.norm()
                }
            } else {
                norm_v.norm()
            }
        }};
    }
    let target_s = scale_point(target, -shift);
    let reach_s = scale_f64(search.reach, -shift);
    let seed_residual = scale_point(seed_jet.point().get(), -shift).vector_from(target_s);
    let seed_distance = norm_of!(seed_residual);
    let mut here = SurfaceCandidate {
        parameters: seed,
        jet: seed_jet,
        residual: seed_residual,
        distance: seed_distance,
    };
    let mut precomputed: Option<([FiniteReal; 2], Vector3, f64)> = None;
    let mut nearest = here.distance;
    let mut contracted = f64::INFINITY;
    for _ in 0..search.steps {
        let distance = here.distance;
        if distance <= reach_s {
            break;
        }
        let (step, way_vec, way) = if let Some(cached) = precomputed.take() {
            cached
        } else {
            let Some(partials) = here.jet.partials() else {
                return Ok(Some(unscaled_foot(here.into_foot(false), target, shift)));
            };
            let partials = scaled_partials(partials, -shift);
            let point_s = scale_finite_point(here.jet.point(), -shift);
            let step = if J::HAS_SECOND {
                let second = if shift == 0 {
                    here.jet.second()
                } else {
                    here.jet.second().map(|s| scale_partials_nonzero(s, -shift))
                };
                surface_step_for::<J>(
                    search.axes,
                    here.parameters,
                    partials,
                    second,
                    here.residual,
                    point_s,
                )
            } else {
                let [du, dv] = partials;
                let gn_step = if J::FAST_NORM {
                    fast_gauss_newton_step_plain(du, dv, here.residual)
                } else {
                    fast_gauss_newton_step(du, dv, here.residual)
                };
                let direct = gn_step.and_then(|(u, v)| {
                    let cut_u = search.axes[0].cut(here.parameters[0], u);
                    let cut_v = search.axes[1].cut(here.parameters[1], v);
                    if cut_u.is_none() && cut_v.is_none() {
                        Some([u, v])
                    } else {
                        surface_step_clamped(
                            search.axes,
                            here.parameters,
                            partials,
                            None,
                            here.residual,
                            cut_u,
                            cut_v,
                        )
                    }
                });
                direct.or_else(|| {
                    longer_partial_step(
                        search.axes,
                        here.parameters,
                        partials,
                        here.residual,
                        point_s,
                    )
                })
            };
            let Some(step) = step else {
                return Ok(Some(unscaled_foot(here.into_foot(false), target, shift)));
            };
            let way_vec = moved(&partials, &step);
            let way = norm_of!(way_vec);
            (step, way_vec, way)
        };
        let [rounding, distance_rounding] = if shift == 0 {
            roundings_of(here.jet.point(), here.jet.partials(), distance)
        } else {
            let point_s = scale_finite_point(here.jet.point(), -shift);
            let partials_s = here
                .jet
                .partials()
                .map(|p| scale_partials_nonzero(p, -shift));
            roundings_of(point_s, partials_s, distance)
        };
        if way <= rounding || search.trials == 0 {
            return Ok(Some(unscaled_foot(here.into_foot(true), target, shift)));
        }
        let unsure = if J::HAS_NOISE {
            distance_rounding.max(scale_f64(here.jet.noise(), -shift))
        } else {
            distance_rounding
        };
        let flat = if J::FAST_NORM
            && (1.0e-120..=1.0e120).contains(&distance)
            && way <= 1.0e120
            && unsure <= 1.0e120
        {
            way * way <= (2.0 * unsure) * distance
        } else {
            (way / distance) * way <= 2.0 * unsure
        };
        let (limit, contraction) = if flat {
            (nearest + unsure, contracted.min(way))
        } else {
            (distance, 0.0)
        };
        let slope = if flat {
            0.0
        } else if J::FAST_NORM && way_vec.is_finite() {
            let wm = largest_component_finite(way_vec.x, way_vec.y, way_vec.z);
            let rm = largest_component_finite(here.residual.x, here.residual.y, here.residual.z);
            if wm <= 1.0e120
                && rm <= 1.0e120
                && (wm == 0.0 || wm >= 1.0e-120)
                && (rm == 0.0 || rm >= 1.0e-120)
            {
                (way_vec.x * here.residual.x + way_vec.y * here.residual.y)
                    + way_vec.z * here.residual.z
            } else {
                way_vec.dot(here.residual)
            }
        } else {
            way_vec.dot(here.residual)
        };
        let mut scale = FiniteReal::ONE;
        let mut nearer: Option<SurfaceCandidate<J>> = None;
        let mut accepted: Option<(SurfaceCandidate<J>, Option<PrecomputedStep<2>>)> = None;
        for trial in 0..search.trials {
            if trial > 0 {
                scale = scale.halved();
            }
            let Some(parameters) = stepped(&search.axes, here.parameters, scale, step)
                .filter(|parameters| *parameters != here.parameters)
            else {
                continue;
            };
            let trial_limit = nearer.as_ref().map_or(limit, |nearer| nearer.distance);
            let Some(cand_jet) = jet(parameters, scale_f64(trial_limit, shift))? else {
                continue;
            };
            let cand_residual = scale_point(cand_jet.point().get(), -shift).vector_from(target_s);
            if definitely_farther_residual(cand_residual, trial_limit) {
                continue;
            }
            let cand_distance = norm_of!(cand_residual);
            let best_distance = nearer.as_ref().map_or(distance, |nearer| nearer.distance);
            let closer = best_distance > cand_distance;
            if closer {
                let fair = if flat {
                    true
                } else {
                    let gained =
                        (distance - cand_distance) * (0.5 * distance + 0.5 * cand_distance);
                    gained >= FAIR_SHARE * scale.get() * slope
                };
                let cand = SurfaceCandidate {
                    parameters,
                    jet: cand_jet,
                    residual: cand_residual,
                    distance: cand_distance,
                };
                if fair {
                    accepted = Some((cand, None));
                    break;
                }
                nearer = Some(cand);
            } else if flat && cand_distance <= trial_limit {
                if let Some(cand_partials) = cand_jet.partials() {
                    let cand_partials = scaled_partials(cand_partials, -shift);
                    let cand_second = if shift == 0 || !J::HAS_SECOND {
                        cand_jet.second()
                    } else {
                        cand_jet.second().map(|s| scale_partials_nonzero(s, -shift))
                    };
                    let cand_point_s = scale_finite_point(cand_jet.point(), -shift);
                    if let Some(cand_step) = surface_step_for::<J>(
                        search.axes,
                        parameters,
                        cand_partials,
                        cand_second,
                        cand_residual,
                        cand_point_s,
                    ) {
                        let cand_way_vec = moved(&cand_partials, &cand_step);
                        if !definitely_ge_norm(cand_way_vec, contraction) {
                            let cand_way = norm_of!(cand_way_vec);
                            if cand_way < contraction {
                                accepted = Some((
                                    SurfaceCandidate {
                                        parameters,
                                        jet: cand_jet,
                                        residual: cand_residual,
                                        distance: cand_distance,
                                    },
                                    Some((cand_step, cand_way_vec, cand_way)),
                                ));
                                break;
                            }
                        }
                    }
                }
            }
        }
        let next = accepted.or_else(|| nearer.map(|cand| (cand, None)));
        let Some((next_here, next_precomputed)) = next else {
            return Ok(Some(unscaled_foot(here.into_foot(true), target, shift)));
        };
        if flat {
            contracted = contraction;
        }
        nearest = nearest.min(next_here.distance);
        here = next_here;
        precomputed = next_precomputed;
    }
    let settled = here.distance <= reach_s;
    Ok(Some(unscaled_foot(here.into_foot(settled), target, shift)))
}

#[inline]
fn surface_step_for<J: SurfaceJet>(
    axes: [FootAxis; 2],
    parameters: [FiniteReal; 2],
    partials: [FiniteVector3; 2],
    second: Option<[FiniteVector3; 3]>,
    residual: Vector3,
    point: FinitePoint3,
) -> Option<[FiniteReal; 2]> {
    let second = if J::HAS_SECOND { second } else { None };
    surface_step::<J>(axes, parameters, partials, second, residual)
        .or_else(|| longer_partial_step(axes, parameters, partials, residual, point))
}

#[inline]
fn surface_step<J: SurfaceJet>(
    axes: [FootAxis; 2],
    parameters: [FiniteReal; 2],
    [du, dv]: [FiniteVector3; 2],
    second: Option<[FiniteVector3; 3]>,
    residual: Vector3,
) -> Option<[FiniteReal; 2]> {
    let (u, v) = if J::HAS_SECOND {
        second
            .and_then(|second| newton_step([du, dv], second, residual))
            .or_else(|| fast_gauss_newton_step(du, dv, residual))?
    } else {
        fast_gauss_newton_step(du, dv, residual)?
    };
    let cut_u = axes[0].cut(parameters[0], u);
    let cut_v = axes[1].cut(parameters[1], v);
    if cut_u.is_none() && cut_v.is_none() {
        return Some([u, v]);
    }
    surface_step_clamped(axes, parameters, [du, dv], second, residual, cut_u, cut_v)
}

#[cold]
#[inline(never)]
fn surface_step_clamped(
    axes: [FootAxis; 2],
    parameters: [FiniteReal; 2],
    [du, dv]: [FiniteVector3; 2],
    second: Option<[FiniteVector3; 3]>,
    residual: Vector3,
    cut_u: Option<FiniteReal>,
    cut_v: Option<FiniteReal>,
) -> Option<[FiniteReal; 2]> {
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
    match [cut_u, cut_v] {
        [None, None] => None,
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
#[cold]
#[inline(never)]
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
#[inline]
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
            return Ok(point_at(uv)?.map(FootJet::new));
        };
        Ok(Some(FootJet {
            partials: tangent
                .and_then(|tangent| partials.along(tangent))
                .map(|lifted| [lifted]),
            ..FootJet::new(partials.point)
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

type PrecomputedStep<const N: usize> = ([FiniteReal; N], Vector3, f64);

struct CurveCandidate {
    parameters: [FiniteReal; 1],
    jet: FootJet<1>,
    residual: Vector3,
    distance: f64,
}

impl CurveCandidate {
    #[inline]
    fn into_foot(self, settled: bool) -> Foot<1> {
        Foot {
            parameters: self.parameters,
            point: self.jet.point,
            partials: self.jet.partials,
            distance: self.distance,
            settled,
        }
    }
}

struct SurfaceCandidate<J: SurfaceJet> {
    parameters: [FiniteReal; 2],
    jet: J,
    residual: Vector3,
    distance: f64,
}

impl<J: SurfaceJet> SurfaceCandidate<J> {
    #[inline]
    fn into_foot(self, settled: bool) -> Foot<2> {
        Foot {
            parameters: self.parameters,
            point: self.jet.point(),
            partials: self.jet.partials(),
            distance: self.distance,
            settled,
        }
    }
}

/// The rounding of a finite point, and that of its distance from a finite target.
#[inline]
fn roundings_of<const N: usize>(
    point: FinitePoint3,
    partials: Option<[FiniteVector3; N]>,
    distance: f64,
) -> [f64; 2] {
    let mut least = 0.0_f64;
    if let Some(partials) = partials {
        for partial in partials {
            least = max_finite(
                least,
                largest_component_finite(partial.x, partial.y, partial.z),
            );
        }
    }
    let clamped = min_finite(least, 1.0);
    let point = point.get();
    let point_max = largest_component_finite(point.x, point.y, point.z);
    [
        64.0 * f64::EPSILON * max_finite(clamped, point_max),
        64.0 * f64::EPSILON * max_finite(max_finite(clamped, distance), point_max),
    ]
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

/// Internal variant of [`definitely_farther`] reusing a non-NaN residual
/// `point.vector_from(target)` with branchless finite max.
#[inline]
fn definitely_farther_residual(residual: Vector3, threshold: f64) -> bool {
    let dx = residual.x.abs();
    let dy = residual.y.abs();
    let dz = residual.z.abs();
    let max_d = max_finite(max_finite(dx, dy), dz);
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

/// Returns `true` only when `!(vector.norm() < threshold)` strictly in IEEE-754
/// arithmetic, avoiding `portable_hypot` on clearly non-contracting steps.
#[inline]
pub(crate) fn definitely_ge_norm(vector: Vector3, threshold: f64) -> bool {
    if !vector.is_finite() || !threshold.is_finite() {
        return false;
    }
    let ax = vector.x.abs();
    let ay = vector.y.abs();
    let az = vector.z.abs();
    let max_c = max_finite(max_finite(ax, ay), az);
    if max_c >= threshold {
        return true;
    }
    if (1.0e-120..=1.0e120).contains(&threshold) {
        let sq = ax * ax + ay * ay + az * az;
        let bound = threshold * threshold * (1.0 + 32.0 * f64::EPSILON);
        if sq >= bound {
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
fn max_finite(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

#[inline]
fn min_finite(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

#[inline]
fn largest_component(x: f64, y: f64, z: f64) -> f64 {
    x.abs().max(y.abs()).max(z.abs())
}

#[inline]
fn largest_component_finite(x: f64, y: f64, z: f64) -> f64 {
    max_finite(max_finite(x.abs(), y.abs()), z.abs())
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

#[inline]
fn foot_shift(seed: Point3, target: Point3) -> i32 {
    let delta = seed.vector_from(target);
    if !delta.is_finite() {
        2
    } else if largest_component_finite(delta.x, delta.y, delta.z) <= 1.0e307
        || seed.distance(target).is_finite()
    {
        0
    } else {
        2
    }
}

#[inline]
fn scaled_partials<const N: usize>(partials: [FiniteVector3; N], exp: i32) -> [FiniteVector3; N] {
    if exp == 0 {
        partials
    } else {
        scale_partials_nonzero(partials, exp)
    }
}

#[cold]
#[inline(never)]
fn scale_partials_nonzero<const N: usize>(
    partials: [FiniteVector3; N],
    exp: i32,
) -> [FiniteVector3; N] {
    partials.map(|v| scale_finite_vec(v, exp))
}

#[inline]
fn scale_f64(value: f64, exp: i32) -> f64 {
    if exp == 0 {
        value
    } else {
        power_of_two_product(value, exp)
    }
}

#[inline]
fn scale_point(point: Point3, exp: i32) -> Point3 {
    if exp == 0 {
        point
    } else {
        Point3::new(
            power_of_two_product(point.x, exp),
            power_of_two_product(point.y, exp),
            power_of_two_product(point.z, exp),
        )
    }
}

#[inline]
fn scale_finite_point(point: FinitePoint3, exp: i32) -> FinitePoint3 {
    if exp == 0 {
        point
    } else {
        FinitePoint3::new(scale_point(point.get(), exp)).unwrap_or(point)
    }
}

#[inline]
fn scale_finite_vec(vector: FiniteVector3, exp: i32) -> FiniteVector3 {
    if exp == 0 {
        vector
    } else {
        FiniteVector3::new(Vector3::new(
            power_of_two_product(vector.x, exp),
            power_of_two_product(vector.y, exp),
            power_of_two_product(vector.z, exp),
        ))
        .unwrap_or(FiniteVector3::ZERO)
    }
}

fn unscaled_foot<const N: usize>(mut foot: Foot<N>, target: Point3, shift: i32) -> Foot<N> {
    if shift != 0 {
        foot.distance = foot.point.get().distance(target);
    }
    foot
}

#[cfg(test)]
mod tests;
