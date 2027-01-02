// SPDX-License-Identifier: Apache-2.0
//! Constant-radius rolling-ball blends: the canal law evaluated from the
//! blend's two supports and its spine.
//!
//! At spine parameter `t` the ball centre `C` is the point at distance `r`
//! from both supports whose section plane, normal to `E0 × E1`, passes
//! through the spine point: the centre curve's point nearest the spine
//! point. `E0` and `E1` are the unit directions from `C` to the two
//! contact points, `T = E0 × E1` oriented along the spine, and `α` the
//! signed angle from `E0` to `E1` about `T`. The chart is
//! `B(t, s) = C + r(cos(sα)·E0 + sin(sα)·T × E0)`, and the carrier normal is
//! the radial direction `(B − C)/r`.

use crate::cached_values::CanalColumn;
use crate::cached_values::FootGrid;
use crate::cached_values::Frame;
use crate::cached_values::Rates;
use std::sync::Arc;

use cadmpeg_ir::eval::canal::{
    canal_parameters, curve_follow, distance_hessian, plane_row, section_rates, section_turn,
    surface_follow, Rows, SectionRates,
};
use cadmpeg_ir::eval::foot::{curve_foot_plain, FootAxis, FootJet, FootSearch};
use cadmpeg_ir::eval::normal_pair::NormalPair;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};

use super::procedural::{refine, skipped, RefineCache};
use super::{Chart, Partials, SecondPartials};
use crate::cached_values::Placement;
use crate::canonical::curve::CurveChart;
use crate::context::Eval;
use crate::failure::{Measure, MeasureFailure};
use crate::geom::{combine, offset};
use crate::reason::UnavailableReason;
use crate::tolerance::{
    CANAL_CENTRE_RELATIVE_RESOLUTION, CANAL_DIFFERENCE_RELATIVE_STEP, CANAL_PLANE_TURN_RELATIVE,
    INVERSION_PARAMETER_RESOLUTION,
};

// resource-cap: MAX_CANAL_CENTRE_STEPS = 4
const MAX_CANAL_CENTRE_STEPS: usize = 32;

const CANAL_CENTRE_STEP_WORK: usize = 8;

// resource-cap: MAX_CANAL_FOOT_STEPS = 4
const MAX_CANAL_FOOT_STEPS: usize = 32;

const CANAL_FOOT_TRIALS: usize = 8;

const CANAL_INVERSION_SPINE_GRID: u32 = 16;

const CANAL_CURVE_FOOT_GRID: u32 = 32;

const CANAL_SURFACE_FOOT_GRID: u32 = 8;

/// Non-canal surface support chart stored by value inside `Box` so hot canal
/// foot/Hessian paths borrow `&Chart<'ir>` directly without copying `Chart`.
#[derive(Debug, Clone)]
pub(crate) struct SupportChart<'ir>(Chart<'ir>);

impl<'ir> SupportChart<'ir> {
    pub(crate) fn of(chart: &Chart<'ir>) -> Option<Self> {
        match chart {
            Chart::Canal(_) => None,
            other => Some(Self(other.clone())),
        }
    }

    #[inline]
    const fn as_chart(&self) -> &Chart<'ir> {
        &self.0
    }
}

#[derive(Debug, Clone)]
pub(crate) enum CanalSupport<'ir> {
    Surface(Box<SupportChart<'ir>>),
    Edge(Box<CurveChart<'ir>>),
}

#[derive(Debug, Clone)]
pub(crate) struct CanalChart<'ir> {
    pub(crate) blend: usize,
    /// The chart of the spine, which each user takes a fresh copy of.
    pub(crate) spine: CurveChart<'ir>,
    pub(crate) supports: [CanalSupport<'ir>; 2],
    pub(crate) radius: f64,
    pub(crate) placement: Placement,
    pub(crate) normal_reversed: bool,
}

#[derive(Debug, Clone, Copy)]
struct Foot {
    point: Point3,
    seed: [f64; 2],
    second: Option<SecondPartials>,
}

#[derive(Clone, Copy)]
struct FrameCache {
    anchor: Point3,
    anchor_rate: Vector3,
    foot_second: [Option<SecondPartials>; 2],
    foot_hessians: Option<([Vector3; 2], [Rows; 2])>,
}

impl Rates {
    fn is_finite(&self) -> bool {
        self.centre.is_finite()
            && self.start.is_finite()
            && self.axis.is_finite()
            && self.beta.is_finite()
    }

    fn of(frames: [&Frame; 3], step: f64, central: bool) -> Self {
        let [here, near, far] = frames;
        let vector = |get: fn(&Frame) -> Vector3| {
            if central {
                (get(near) - get(far)).scale(0.5 / step)
            } else {
                combine(&[(4.0, get(near) - get(here)), (-1.0, get(far) - get(here))])
                    .scale(0.5 / step)
            }
        };
        let beta = if central {
            (near.beta - far.beta) * 0.5 / step
        } else {
            (4.0 * (near.beta - here.beta) - (far.beta - here.beta)) * 0.5 / step
        };
        Self {
            centre: vector(|frame| frame.centre.vector_from(Point3::new(0.0, 0.0, 0.0))),
            start: vector(|frame| frame.start),
            axis: vector(|frame| frame.axis),
            beta,
        }
    }
}

impl CanalColumn {
    pub(crate) const fn centre(&self) -> Frame {
        self.centre
    }

    pub(crate) fn partials(&self, canal: &CanalChart<'_>, s: f64) -> Partials {
        let frame = &self.centre;
        let rates = &self.rates;
        let (sine, cosine) = (s * frame.beta).sin_cos();
        let point = offset(frame.centre, frame.turned(sine, cosine).scale(canal.radius));
        let across = frame.across;
        let ds =
            combine(&[(-sine, frame.start), (cosine, across)]).scale(canal.radius * frame.beta);
        let across_rate = self.across_rate;
        let turn = s * rates.beta;
        let dt = combine(&[
            (1.0, rates.centre),
            (-canal.radius * sine * turn, frame.start),
            (canal.radius * cosine, rates.start),
            (canal.radius * cosine * turn, across),
            (canal.radius * sine, across_rate),
        ]);
        Partials {
            point,
            du: dt,
            dv: ds,
        }
    }

    fn foot_velocity(
        &self,
        canal: &CanalChart<'_>,
        partials: &Partials,
        point: Point3,
        velocity: Vector3,
    ) -> Option<[f64; 2]> {
        let r = canal.radius;
        let normal = partials
            .point
            .vector_from(self.centre.centre)
            .scale(1.0 / r);
        let lift = point.vector_from(partials.point).dot(normal) / r;
        let (bt, bs) = (partials.du, partials.dv);
        let turn = bt - self.rates.centre;
        let j = [
            [bt.dot(bt) + lift * bt.dot(turn), bt.dot(bs) * (1.0 + lift)],
            [bs.dot(bt) + lift * bs.dot(turn), bs.dot(bs) * (1.0 + lift)],
        ];
        let rhs = [velocity.dot(bt), velocity.dot(bs)];
        let det = j[0][0] * j[1][1] - j[0][1] * j[1][0];
        if !det.is_finite() || det == 0.0 {
            return None;
        }
        let rate = [
            (rhs[0] * j[1][1] - j[0][1] * rhs[1]) / det,
            (j[0][0] * rhs[1] - j[1][0] * rhs[0]) / det,
        ];
        rate.iter().all(|value| value.is_finite()).then_some(rate)
    }
}

enum Section {
    Column(CanalColumn),
    Centre(Frame, Box<FrameCache>),
}

impl Section {
    const fn frame(&self) -> &Frame {
        match self {
            Self::Column(column) => &column.centre,
            Self::Centre(frame, _) => frame,
        }
    }
}

impl Frame {
    fn direction(&self, s: f64) -> Vector3 {
        let (sine, cosine) = (s * self.beta).sin_cos();
        self.turned(sine, cosine)
    }

    fn turned(&self, sine: f64, cosine: f64) -> Vector3 {
        combine(&[(cosine, self.start), (sine, self.across)])
    }
}

fn no_value(message: &str) -> MeasureFailure {
    MeasureFailure::unavailable(
        UnavailableReason::EvaluationNoValue,
        None,
        message.to_owned(),
    )
}

fn bits<const N: usize>(values: [f64; N]) -> [u64; N] {
    values.map(f64::to_bits)
}

fn refine_cone<'a>(
    chart: &Chart<'a>,
    eval: &Eval<'_, '_>,
    point: Point3,
    start: [f64; 2],
    axes: [FootAxis; 2],
    cache: &mut RefineCache<'a>,
) -> Measure<Option<([f64; 2], Point3)>> {
    use cadmpeg_ir::eval::foot::{definitely_farther, surface_foot};

    let RefineCache { span_hint, .. } = cache;
    let [Some(u), Some(v)] = start.map(FiniteReal::new) else {
        return Ok(None);
    };
    let search = FootSearch {
        axes,
        steps: 24,
        trials: CANAL_FOOT_TRIALS,
        reach: 0.0,
    };
    let foot = surface_foot(&search, point, [u, v], |[u, v]: [FiniteReal; 2], limit| {
        eval.charge(1)?;
        let found = chart.partials_unless_with_hint(eval, u.get(), v.get(), span_hint, |reached| {
            definitely_farther(reached, point, limit)
        });
        let partials = match found {
            Ok(Some(partials)) => partials,
            Ok(None) => return Ok(None),
            Err(failure) if skipped(&failure) => return Ok(None),
            Err(failure) => return Err(failure),
        };
        Ok::<_, MeasureFailure>(FinitePoint3::new(partials.point).map(|point| {
            FootJet {
                partials: FiniteVector3::new(partials.du)
                    .zip(FiniteVector3::new(partials.dv))
                    .map(|(du, dv)| [du, dv]),
                ..FootJet::new(point)
            }
        }))
    })?;
    Ok(foot.map(|foot| (foot.parameters.map(FiniteReal::get), foot.point.get())))
}

fn unless_skipped<T>(result: Measure<Option<T>>) -> Measure<Option<T>> {
    match result {
        Err(failure) if skipped(&failure) => Ok(None),
        other => other,
    }
}

fn grid_parameter(low: f64, high: f64, index: u32, count: u32) -> f64 {
    if count == 0 || index == 0 {
        low
    } else if index == count {
        high
    } else {
        cadmpeg_ir::scalar::interpolate(low, high, f64::from(index) / f64::from(count))
            .map_or(low, cadmpeg_ir::scalar::FiniteReal::get)
            .clamp(low, high)
    }
}

/// The parameter of the point of `curve` nearest to `point`: Gauss–Newton
/// steps from `seed`, else from the nearest point of a grid over the
/// curve's domain or period.
fn nearest_parameter(
    eval: &Eval<'_, '_>,
    curve: &CurveChart<'_>,
    point: Point3,
    seed: Option<f64>,
) -> Measure<f64> {
    let interval = curve
        .closed_period()
        .map(|period| {
            let low = curve.domain().map_or(0.0, |[low, _]| low);
            [low, low + period]
        })
        .or_else(|| curve.domain());
    let wrap_eval = |t: f64| match (curve.period(), curve.closed_period(), curve.domain()) {
        (None, Some(period), Some([low, _])) => low + (t - low).rem_euclid(period),
        _ => t,
    };
    let seed = match (seed, curve.closed_form_parameter(point), interval) {
        (Some(seed), _, _) | (None, Some(seed), _) => seed,
        (None, None, Some([low, high])) => {
            let mut best = (NearestDist::None, low);
            for index in 0..=CANAL_CURVE_FOOT_GRID {
                let t = grid_parameter(low, high, index, CANAL_CURVE_FOOT_GRID);
                let at = curve.point(eval, wrap_eval(t))?;
                update_nearest(&mut best, at, point, t);
            }
            best.1
        }
        (None, None, None) => 0.0,
    };
    let Some(seed) = FiniteReal::new(seed) else {
        return Ok(seed);
    };
    let search = FootSearch {
        axes: [match (curve.period(), curve.closed_period(), interval) {
            (Some(_), ..) | (.., None) => FootAxis::Free,
            (None, Some(_), Some(ends)) => FootAxis::around(ends),
            (None, None, Some(ends)) => FootAxis::between(ends),
        }],
        steps: MAX_CANAL_FOOT_STEPS,
        trials: CANAL_FOOT_TRIALS,
        reach: 0.0,
    };
    let is_conic = matches!(
        curve.shape,
        crate::canonical::curve::CurveShape::Conic { .. }
    );
    let foot = curve_foot_plain(&search, point, seed, |t| {
        if is_conic {
            eval.charge(1)?;
        }
        let (point, tangent) = curve.point_and_tangent(eval, t.get())?;
        Ok::<_, MeasureFailure>(FinitePoint3::new(point).map(|point| FootJet {
            partials: FiniteVector3::new(tangent).map(|tangent| [tangent]),
            ..FootJet::new(point)
        }))
    })?;
    Ok(foot.map_or(seed, |foot| foot.parameters[0]).get())
}

impl<'ir> CanalChart<'ir> {
    fn spine(&self) -> CurveChart<'ir> {
        self.spine.clone()
    }

    pub(crate) fn period(&self) -> Option<f64> {
        self.spine().closed_period()
    }

    fn spine_parameter(spine: &CurveChart<'_>, t: f64) -> f64 {
        if spine.period().is_some() {
            return t;
        }
        match (spine.closed_period(), spine.domain()) {
            (Some(period), Some([low, _])) => low + (t - low).rem_euclid(period),
            _ => t,
        }
    }

    fn span(spine: &CurveChart<'_>) -> f64 {
        spine
            .closed_period()
            .or_else(|| spine.domain().map(|[low, high]| high - low))
            .filter(|width| *width > 0.0)
            .unwrap_or(1.0)
    }

    fn resolution(spine: &CurveChart<'_>) -> [f64; 2] {
        [
            INVERSION_PARAMETER_RESOLUTION * Self::span(spine),
            INVERSION_PARAMETER_RESOLUTION,
        ]
    }

    pub(crate) fn parameter_resolution(&self) -> [f64; 2] {
        Self::resolution(&self.spine())
    }

    pub(crate) fn parameter_uncertainty(
        &self,
        eval: &Eval<'_, '_>,
        [t, s]: [f64; 2],
        partials: &Partials,
    ) -> Measure<[f64; 2]> {
        let spine_chart = self.spine();
        let anchor = spine_chart.point(eval, Self::spine_parameter(&spine_chart, t))?;
        let speed = partials.dv.norm();
        let r = self.radius;
        let sine = (speed / r).sin().abs();
        let point = partials.point;
        let magnitude = point.x.abs().max(point.y.abs()).max(point.z.abs());
        let resolution = CANAL_CENTRE_RELATIVE_RESOLUTION * (2.0 * r + magnitude);
        let spread = 2.0 * resolution / sine;
        let section = 2.0 * (1.0 + s.abs()) * spread / speed;
        let advance = partials.du.cross(partials.dv).norm() / speed;
        let spine = point.distance(anchor) * 2.0 * spread / (r * sine) / advance;
        let bound = |value: f64, span: f64| if value <= span { value } else { f64::INFINITY };
        Ok([bound(spine, Self::span(&spine_chart)), bound(section, 1.0)])
    }

    fn seeded(&self, index: usize) -> bool {
        match &self.supports[index] {
            CanalSupport::Edge(_) => true,
            CanalSupport::Surface(chart) => {
                matches!(chart.as_chart(), Chart::Nurbs(_) | Chart::Procedural(_))
            }
        }
    }

    #[cfg(test)]
    fn foot(
        &self,
        eval: &Eval<'_, '_>,
        index: usize,
        x: Point3,
        seed: Option<[f64; 2]>,
    ) -> Measure<Foot> {
        let mut cache = RefineCache::default();
        self.foot_with_cache(eval, index, x, seed, &mut cache)
    }

    fn foot_with_cache(
        &self,
        eval: &Eval<'_, '_>,
        index: usize,
        x: Point3,
        seed: Option<[f64; 2]>,
        cache: &mut RefineCache<'ir>,
    ) -> Measure<Foot> {
        let seed = seed.filter(|_| self.seeded(index));
        match &self.supports[index] {
            CanalSupport::Edge(curve) => {
                let curve = curve.as_ref().clone();
                let t = nearest_parameter(eval, &curve, x, seed.map(|[t, _]| t))?;
                Ok(Foot {
                    point: curve.point(eval, t)?,
                    seed: [t, 0.0],
                    second: None,
                })
            }
            CanalSupport::Surface(chart) => {
                let chart = chart.as_chart();
                if let Some((uv, foot)) = chart.closed_invert_point(x) {
                    return Ok(Foot {
                        point: foot,
                        seed: uv,
                        second: None,
                    });
                }
                let start = match chart.closed_invert(x).or(seed) {
                    Some(start) => start,
                    None => self.grid_start(eval, index, chart, x)?,
                };
                let axes = [FootAxis::Free; 2];
                let Some((uv, reached)) = (if matches!(chart, Chart::Cone(_)) {
                    refine_cone(chart, eval, x, start, axes, cache)?
                } else {
                    refine(chart, eval, x, start, axes, 0.0, cache)?
                }) else {
                    return Err(no_value("a blend support has no foot point"));
                };
                Ok(Foot {
                    point: reached,
                    seed: uv,
                    second: None,
                })
            }
        }
    }

    fn grid_start(
        &self,
        eval: &Eval<'_, '_>,
        index: usize,
        chart: &Chart<'_>,
        point: Point3,
    ) -> Measure<[f64; 2]> {
        let canal = (self.blend, self.placement);
        let grid = match eval.work.known_foot_grid(canal, index) {
            Some(grid) => grid,
            None => {
                let grid = foot_grid(eval, chart)?;
                if eval.work.refused_nothing(eval.ctx) {
                    eval.work.keep_foot_grid(canal, index, Arc::clone(&grid));
                }
                grid
            }
        };
        nearest_on_grid(&grid, point)
    }

    /// `foot`, the foot point of support `index` from `centre`, moved by one
    /// Newton step on the foot conditions `(S − C)·S_u = (S − C)·S_v = 0`
    /// where the step lowers their residual. A refinement that stops where
    /// the distance stops falling leaves a curved support's foot where the
    /// distance is flat to rounding, near the square root of the rounding
    /// from the true foot along the support; the contact direction, and so
    /// the canal point, follows that error to first order.
    fn polished(
        &self,
        eval: &Eval<'_, '_>,
        index: usize,
        centre: Point3,
        mut foot: Foot,
        cache: Option<&mut RefineCache<'ir>>,
    ) -> Measure<Foot> {
        let CanalSupport::Surface(chart) = &self.supports[index] else {
            return Ok(foot);
        };
        let chart = chart.as_chart();
        if matches!(
            chart,
            Chart::Plane(_) | Chart::Cylinder(_) | Chart::Sphere(_) | Chart::Torus(_)
        ) {
            return Ok(foot);
        }
        let conditions = |first: &Partials| {
            let reach = first.point.vector_from(centre);
            [reach.dot(first.du), reach.dot(first.dv)]
        };
        let size = |[a, b]: [f64; 2]| a.abs().max(b.abs());
        let Some(second_partials) = (match foot.second {
            Some(second_partials) => Some(second_partials),
            None => match cache {
                Some(cache) => unless_skipped(chart.second_partials_with_patch(
                    eval,
                    foot.seed[0],
                    foot.seed[1],
                    &mut cache.span_hint,
                    &mut cache.patch,
                    &mut cache.ir_patch,
                ))?,
                None => unless_skipped(chart.second_partials(eval, foot.seed[0], foot.seed[1]))?,
            },
        }) else {
            return Ok(foot);
        };
        let SecondPartials {
            first,
            second: [uu, uv, vv],
        } = second_partials;
        let residual = conditions(&first);
        let reach = first.point.vector_from(centre);
        let (su, sv) = (first.du, first.dv);
        let j = [
            su.dot(su) + reach.dot(uu),
            su.dot(sv) + reach.dot(uv),
            sv.dot(sv) + reach.dot(vv),
        ];
        let det = j[0] * j[2] - j[1] * j[1];
        if size(residual) == 0.0 || !det.is_finite() || det <= 0.0 {
            foot.second = Some(second_partials);
            return Ok(foot);
        }
        let seed = [
            foot.seed[0] - (j[2] * residual[0] - j[1] * residual[1]) / det,
            foot.seed[1] - (j[0] * residual[1] - j[1] * residual[0]) / det,
        ];
        let next = match chart.partials(eval, seed[0], seed[1]) {
            Ok(next) => next,
            Err(failure) if skipped(&failure) => {
                foot.second = Some(second_partials);
                return Ok(foot);
            }
            Err(failure) => return Err(failure),
        };
        Ok(if size(conditions(&next)) < size(residual) {
            Foot {
                point: next.point,
                seed,
                second: None,
            }
        } else {
            foot.second = Some(second_partials);
            foot
        })
    }

    fn point_resolution(&self, point: Point3) -> f64 {
        let magnitude = point.x.abs().max(point.y.abs()).max(point.z.abs());
        CANAL_CENTRE_RELATIVE_RESOLUTION * (self.radius + magnitude)
    }

    fn frame(&self, eval: &Eval<'_, '_>, t: f64, seeds: [Option<[f64; 2]>; 2]) -> Measure<Frame> {
        self.frame_with_cache(eval, t, seeds)
            .map(|(frame, _)| frame)
    }

    fn frame_with_cache(
        &self,
        eval: &Eval<'_, '_>,
        t: f64,
        seeds: [Option<[f64; 2]>; 2],
    ) -> Measure<(Frame, FrameCache)> {
        let spine = self.spine();
        let mut support_caches = [RefineCache::default(), RefineCache::default()];
        self.frame_with_spine(eval, &spine, t, seeds, &mut support_caches)
    }

    /// [`Self::frame_with_cache`] reusing an already constructed spine chart
    /// and caller-owned support refine caches.
    fn frame_with_spine(
        &self,
        eval: &Eval<'_, '_>,
        spine: &CurveChart<'ir>,
        t: f64,
        seeds: [Option<[f64; 2]>; 2],
        support_caches: &mut [RefineCache<'ir>; 2],
    ) -> Measure<(Frame, FrameCache)> {
        let (anchor, anchor_rate) =
            spine.point_and_tangent(eval, Self::spine_parameter(spine, t))?;
        let normal = anchor_rate
            .unit()
            .ok_or_else(|| no_value("the blend spine has no tangent"))?;
        let r = self.radius;
        let resolution = self.point_resolution(anchor);
        let mut centre = anchor;
        let mut seeds = seeds;
        let mut converged = None;
        let mut previous = f64::INFINITY;
        let seeded = [self.seeded(0), self.seeded(1)];
        for _ in 0..MAX_CANAL_CENTRE_STEPS {
            eval.charge(CANAL_CENTRE_STEP_WORK)?;
            let feet = [
                self.foot_with_cache(eval, 0, centre, seeds[0], &mut support_caches[0])?,
                self.foot_with_cache(eval, 1, centre, seeds[1], &mut support_caches[1])?,
            ];
            let reseeded = [0, 1].map(|index| {
                seeded[index] && seeds[index].map(bits) != Some(bits(feet[index].seed))
            });
            seeds = feet.map(|foot| Some(foot.seed));
            let arm0 = centre.vector_from(feet[0].point);
            let arm1 = centre.vector_from(feet[1].point);
            let d0 = arm0.norm();
            let d1 = arm1.norm();
            if !d0.is_finite() || d0 <= 0.0 || !d1.is_finite() || d1 <= 0.0 {
                return Err(no_value("the ball centre lies on a blend support"));
            }
            let n0 = Vector3::new(arm0.x / d0, arm0.y / d0, arm0.z / d0);
            let n1 = Vector3::new(arm1.x / d1, arm1.y / d1, arm1.z / d1);
            let contacts = NormalPair::new([n0, n1]);
            let distances = [d0, d1];
            let tangent = contacts.tangent().unwrap_or(normal);
            let reach = centre.vector_from(anchor);
            let r_dot_t = reach.dot(tangent);
            let residual = [distances[0] - r, distances[1] - r, r_dot_t];
            let length = contacts.cross().norm();
            let across = combine(&[(1.0, reach), (-r_dot_t, tangent)]).norm();
            let turns = length > 0.0
                && across > CANAL_PLANE_TURN_RELATIVE * distances[0].min(distances[1]) * length;
            let mut second_cache = [None, None];
            let hessians = if turns {
                self.distance_hessians_caching_with_patches(
                    eval,
                    centre,
                    feet.map(|foot| foot.seed),
                    Some((feet.map(|foot| foot.point), distances)),
                    &mut second_cache,
                    Some(support_caches),
                )?
            } else {
                None
            };
            let row = match hessians {
                Some((_, hessians)) => {
                    plane_row(reach, tangent, 1.0 / length, &contacts, &hessians)
                }
                None => tangent,
            };
            let solved = if residual[0].abs() <= resolution && residual[1].abs() <= resolution {
                let det = tangent.dot(contacts.cross());
                let inv_det = 1.0 / det;
                let [first, second] = contacts.normals();
                let duals = [
                    second.cross(tangent).scale(inv_det),
                    tangent.cross(first).scale(inv_det),
                ];
                let band = resolution * (1.0 + row.dot(duals[0]).abs() + row.dot(duals[1]).abs());
                residual[2].abs() <= band
            } else {
                false
            };
            converged = if solved {
                let mut solved_feet = feet;
                solved_feet[0].second = second_cache[0];
                solved_feet[1].second = second_cache[1];
                Some((solved_feet, centre, hessians))
            } else {
                None
            };
            let step = contacts
                .step(row, residual.map(|value| -value), f64::MIN_POSITIVE)
                .map(|terms| combine(&terms))
                .filter(Vector3::is_finite)
                .ok_or_else(|| no_value("the ball centre is not determined"))?;
            let length = step.norm();
            if solved && length >= previous {
                break;
            }
            previous = length;
            let next = offset(centre, step);
            if solved
                && bits(<[f64; 3]>::from(next)) == bits(centre.into())
                && !reseeded.contains(&true)
            {
                break;
            }
            centre = next;
        }
        let (raw_feet, centre, converged_hessians) =
            converged.ok_or_else(|| no_value("the ball centre does not converge"))?;
        let [cache0, cache1] = support_caches;
        let feet = [
            self.polished(eval, 0, centre, raw_feet[0], Some(cache0))?,
            self.polished(eval, 1, centre, raw_feet[1], Some(cache1))?,
        ];
        let feet_unchanged = [0, 1].iter().all(|&index| {
            bits(feet[index].seed) == bits(raw_feet[index].seed)
                && bits(<[f64; 3]>::from(feet[index].point))
                    == bits(<[f64; 3]>::from(raw_feet[index].point))
        });
        let foot_hessians = if feet_unchanged {
            converged_hessians
        } else {
            None
        };
        let foot_second = [feet[0].second, feet[1].second];
        let seeds = feet.map(|foot| Some(foot.seed));
        let contact = feet.map(|foot| foot.point.vector_from(centre).unit());
        let [Some(e0), Some(e1)] = contact else {
            return Err(no_value("a contact direction vanishes"));
        };
        let cross = e0.cross(e1);
        let mut axis = cross
            .unit()
            .ok_or_else(|| no_value("the contact directions are parallel"))?;
        if axis.dot(normal) < 0.0 {
            axis = axis.scale(-1.0);
        }
        let alpha = cross.dot(axis).atan2(e0.dot(e1));
        Ok((
            Frame {
                centre,
                axis,
                start: e0,
                across: axis.cross(e0),
                beta: alpha,
                seeds,
            },
            FrameCache {
                anchor,
                anchor_rate,
                foot_second,
                foot_hessians,
            },
        ))
    }

    pub(crate) fn settled(self, eval: &Eval<'_, '_>) -> Measure<Self> {
        let spine = self.spine();
        let t = match (spine.period(), spine.domain()) {
            (Some(_), Some([low, _])) => low,
            (None, Some([low, high])) => 0.5 * (low + high),
            _ => 0.0,
        };
        self.settled_at(eval, t)
    }

    pub(crate) fn settled_at(mut self, eval: &Eval<'_, '_>, t: f64) -> Measure<Self> {
        let frame = self.frame(eval, t, [None, None])?;
        self.normal_reversed = frame.beta > 0.0;
        Ok(self)
    }

    fn point(&self, frame: &Frame, s: f64) -> Point3 {
        offset(frame.centre, frame.direction(s).scale(self.radius))
    }

    pub(crate) fn foot_partials(
        &self,
        eval: &Eval<'_, '_>,
        [t, s]: [f64; 2],
        point: Point3,
        velocity: Vector3,
    ) -> Measure<(Partials, Option<[f64; 2]>)> {
        let column = self.column(eval, t)?;
        let partials = column.partials(self, s);
        Ok((
            partials,
            column.foot_velocity(self, &partials, point, velocity),
        ))
    }

    pub(crate) fn partials(&self, eval: &Eval<'_, '_>, t: f64, s: f64) -> Measure<Partials> {
        Ok(self.column(eval, t)?.partials(self, s))
    }

    pub(crate) fn partials_unless(
        &self,
        eval: &Eval<'_, '_>,
        t: f64,
        s: f64,
        rejected: impl FnOnce(Point3) -> bool,
    ) -> Measure<Option<Partials>> {
        let section = self.section(eval, t)?;
        if rejected(self.point(section.frame(), s)) {
            return Ok(None);
        }
        Ok(Some(self.completed(eval, t, section)?.partials(self, s)))
    }

    pub(crate) fn column(&self, eval: &Eval<'_, '_>, t: f64) -> Measure<CanalColumn> {
        let section = self.section(eval, t)?;
        self.completed(eval, t, section)
    }

    fn section(&self, eval: &Eval<'_, '_>, t: f64) -> Measure<Section> {
        if let Some(column) = eval
            .work
            .known_canal_column((self.blend, self.placement), t)
        {
            return Ok(Section::Column(column));
        }
        let (frame, cache) = self.frame_with_cache(eval, t, [None, None])?;
        Ok(Section::Centre(frame, Box::new(cache)))
    }

    fn completed(&self, eval: &Eval<'_, '_>, t: f64, section: Section) -> Measure<CanalColumn> {
        let (frame, cache) = match section {
            Section::Column(column) => return Ok(column),
            Section::Centre(frame, cache) => (frame, cache),
        };
        let column = self.column_of(eval, t, frame, &cache)?;
        if eval.work.refused_nothing(eval.ctx) {
            eval.work
                .keep_canal_column((self.blend, self.placement), t, column);
        }
        Ok(column)
    }

    pub(crate) fn cached_frame(&self, eval: &Eval<'_, '_>, t: f64) -> Measure<Frame> {
        let canal = (self.blend, self.placement);
        if let Some(frame) = eval.work.known_canal_frame(canal, t) {
            return Ok(frame);
        }
        let frame = self.frame(eval, t, [None, None])?;
        if eval.work.refused_nothing(eval.ctx) {
            eval.work.keep_canal_frame(canal, t, frame);
        }
        Ok(frame)
    }

    fn column_of(
        &self,
        eval: &Eval<'_, '_>,
        t: f64,
        centre: Frame,
        cache: &FrameCache,
    ) -> Measure<CanalColumn> {
        let rates = match self.exact_rates(eval, &centre, cache)? {
            Some(rates) => rates,
            None => self.difference_rates(eval, t, &centre)?,
        };
        let across_rate = combine(&[
            (1.0, rates.axis.cross(centre.start)),
            (1.0, centre.axis.cross(rates.start)),
        ]);
        Ok(CanalColumn {
            centre,
            rates,
            across_rate,
        })
    }

    fn difference_rates(&self, eval: &Eval<'_, '_>, t: f64, centre: &Frame) -> Measure<Rates> {
        let spine = self.spine();
        let h = CANAL_DIFFERENCE_RELATIVE_STEP * Self::span(&spine);
        let breaks = spine.breaks();
        let period = spine.period();
        let domain = spine.domain();
        let eval_t = Self::spine_parameter(&spine, t);
        let blocked = |from: f64, to: f64| {
            let (low, high) = (from.min(to), from.max(to));
            breaks.iter().any(|knot| *knot > low && *knot < high)
                || (period.is_none()
                    && domain.is_some_and(|[start, end]| low < start || high > end))
        };
        let mut support_caches = [RefineCache::default(), RefineCache::default()];
        let mut at = |param: f64| {
            self.frame_with_spine(eval, &spine, param, centre.seeds, &mut support_caches)
                .map(|(frame, _)| frame)
        };
        Ok(if blocked(eval_t - h, eval_t + h) {
            let step = if blocked(eval_t, eval_t + 2.0 * h) {
                -h
            } else {
                h
            };
            Rates::of([centre, &at(t + step)?, &at(t + 2.0 * step)?], step, false)
        } else {
            Rates::of([centre, &at(t + h)?, &at(t - h)?], h, true)
        })
    }

    /// The rates of the section `frame`, by implicit differentiation
    /// of the equations that fix the ball centre `C`: `d_i(C) = r` for the
    /// distance `d_i` to each support, and `(C − A(t))·T(C) = 0` for the
    /// spine point `A` and the section axis `T`. The gradient of `d_i` is
    /// the unit normal `g_i = (C − P_i)/d_i` from the foot point `P_i`, and
    /// its Hessian is `(I − dP_i/dC − g_i g_iᵀ)/d_i`, where `dP_i/dC` reads
    /// the support's second partials at the foot. `None` where a support
    /// has no exact second partials there or the equations are singular.
    fn exact_rates(
        &self,
        eval: &Eval<'_, '_>,
        frame: &Frame,
        cache: &FrameCache,
    ) -> Measure<Option<Rates>> {
        let [Some(first), Some(second)] = frame.seeds else {
            return Ok(None);
        };
        let Some((normals, hessians)) = (match cache.foot_hessians {
            Some(cached) => Some(cached),
            None => {
                self.distance_hessians(eval, frame.centre, [first, second], &cache.foot_second)?
            }
        }) else {
            return Ok(None);
        };
        let [g0, g1] = normals;
        let contacts = NormalPair::new(normals);
        let axis = frame.axis;
        let offset = frame.centre.vector_from(cache.anchor);
        let Some(SectionRates {
            centre: centre_rate,
            normals: turns,
            cross: cross_rate,
        }) = section_rates(&contacts, &hessians, offset, axis, cache.anchor_rate)
        else {
            return Ok(None);
        };
        let cross = contacts.cross();
        let length = cross.norm();
        let sign = if cross.dot(axis) < 0.0 { -1.0 } else { 1.0 };
        let axis_rate =
            combine(&[(1.0, cross_rate), (-cross_rate.dot(axis), axis)]).scale(sign / length);
        // `β = atan2(y, x)` with `y = N·T`, `x = g0·g1`; `N·dT/dt = 0`.
        let (x, y) = (g0.dot(g1), sign * length);
        let x_rate = turns[0].dot(g1) + g0.dot(turns[1]);
        let y_rate = cross_rate.dot(axis);
        let rates = Rates {
            centre: centre_rate,
            start: turns[0].scale(-1.0),
            axis: axis_rate,
            beta: (x * y_rate - y * x_rate) / (x * x + y * y),
        };
        Ok(rates.is_finite().then_some(rates))
    }

    fn distance_hessians(
        &self,
        eval: &Eval<'_, '_>,
        centre: Point3,
        seeds: [[f64; 2]; 2],
        cached_second: &[Option<SecondPartials>; 2],
    ) -> Measure<Option<([Vector3; 2], [Rows; 2])>> {
        let mut second_cache = *cached_second;
        self.distance_hessians_caching(eval, centre, seeds, None, &mut second_cache)
    }

    /// [`Self::distance_hessians`], reusing known foot points and distances
    /// when supplied and recording newly evaluated support second partials.
    fn distance_hessians_caching(
        &self,
        eval: &Eval<'_, '_>,
        centre: Point3,
        seeds: [[f64; 2]; 2],
        known: Option<([Point3; 2], [f64; 2])>,
        cached_second: &mut [Option<SecondPartials>; 2],
    ) -> Measure<Option<([Vector3; 2], [Rows; 2])>> {
        self.distance_hessians_caching_with_patches(eval, centre, seeds, known, cached_second, None)
    }

    fn distance_hessians_caching_with_patches(
        &self,
        eval: &Eval<'_, '_>,
        centre: Point3,
        seeds: [[f64; 2]; 2],
        known: Option<([Point3; 2], [f64; 2])>,
        cached_second: &mut [Option<SecondPartials>; 2],
        mut patches: Option<&mut [RefineCache<'ir>; 2]>,
    ) -> Measure<Option<([Vector3; 2], [Rows; 2])>> {
        let zero = Vector3::new(0.0, 0.0, 0.0);
        let mut normals = [zero; 2];
        let mut hessians: [Rows; 2] = [[zero; 3]; 2];
        for index in 0..2 {
            let patch = patches.as_deref_mut().map(|pair| &mut pair[index]);
            let Some((foot, follow)) = self.follow_caching_with_patch(
                eval,
                index,
                centre,
                seeds[index],
                &mut cached_second[index],
                patch,
            )?
            else {
                return Ok(None);
            };
            let away = centre.vector_from(foot);
            let distance = match known {
                Some((points, distances))
                    if bits(<[f64; 3]>::from(foot)) == bits(<[f64; 3]>::from(points[index])) =>
                {
                    distances[index]
                }
                _ => away.norm(),
            };
            if !distance.is_finite() || distance <= 0.0 {
                return Ok(None);
            }
            let inv_distance = 1.0 / distance;
            let normal = away.scale(inv_distance);
            hessians[index] = distance_hessian(follow, normal, inv_distance);
            normals[index] = normal;
        }
        Ok(Some((normals, hessians)))
    }

    #[cfg(test)]
    fn follow(
        &self,
        eval: &Eval<'_, '_>,
        index: usize,
        centre: Point3,
        seed: [f64; 2],
        cached_second: Option<SecondPartials>,
    ) -> Measure<Option<(Point3, [Vector3; 3])>> {
        let mut slot = cached_second;
        self.follow_caching_with_patch(eval, index, centre, seed, &mut slot, None)
    }

    fn follow_caching_with_patch(
        &self,
        eval: &Eval<'_, '_>,
        index: usize,
        centre: Point3,
        seed: [f64; 2],
        cached_second: &mut Option<SecondPartials>,
        cache: Option<&mut RefineCache<'ir>>,
    ) -> Measure<Option<(Point3, [Vector3; 3])>> {
        match &self.supports[index] {
            CanalSupport::Edge(curve) => {
                let curve = curve.as_ref().clone();
                let (point, tangent) = curve.point_and_tangent(eval, seed[0])?;
                let Some(bend) = unless_skipped(curve.second_derivative(eval, seed[0]))? else {
                    return Ok(None);
                };
                let rows = curve_follow(point.vector_from(centre), tangent, bend);
                Ok(rows.map(|rows| (point, rows)))
            }
            CanalSupport::Surface(chart) => {
                let chart = chart.as_chart();
                let second_partials = match *cached_second {
                    Some(second) => second,
                    None => match match cache {
                        Some(cache) => unless_skipped(chart.second_partials_with_patch(
                            eval,
                            seed[0],
                            seed[1],
                            &mut cache.span_hint,
                            &mut cache.patch,
                            &mut cache.ir_patch,
                        ))?,
                        None => unless_skipped(chart.second_partials(eval, seed[0], seed[1]))?,
                    } {
                        Some(second) => {
                            *cached_second = Some(second);
                            second
                        }
                        None => return Ok(None),
                    },
                };
                let SecondPartials { first, second } = second_partials;
                let reach = first.point.vector_from(centre);
                let rows = surface_follow(reach, [first.du, first.dv], second);
                Ok(rows.map(|rows| (first.point, rows)))
            }
        }
    }

    pub(crate) fn invert(
        &self,
        eval: &Eval<'_, '_>,
        chart: &Chart<'ir>,
        point: Point3,
        seed: Option<[f64; 2]>,
        tolerance: f64,
    ) -> Measure<Option<[f64; 2]>> {
        let spine = self.spine();
        let period = spine.closed_period();
        let domain = spine.domain();
        let along = match (period, domain) {
            (Some(period), _) => {
                let low = domain.map_or(0.0, |[low, _]| low);
                FootAxis::around([low, low + period])
            }
            (None, bounds) => bounds.map_or(FootAxis::Free, FootAxis::between),
        };
        let axes = [along, FootAxis::Free];
        let noise = self.point_resolution(point);
        let attempt = |start: [f64; 2]| -> Measure<Option<[f64; 2]>> {
            let Some((mut uv, reached)) = refine(
                chart,
                eval,
                point,
                start,
                axes,
                noise,
                &mut RefineCache::default(),
            )?
            else {
                return Ok(None);
            };
            if reached.distance(point) > tolerance {
                return Ok(None);
            }
            match self.cached_frame(eval, uv[0]) {
                Ok(frame) => {
                    let turned = section_turn(uv[1] * frame.beta, frame.beta, 0.5);
                    if turned.is_finite() && self.point(&frame, turned).distance(point) <= tolerance
                    {
                        uv[1] = turned;
                    }
                }
                Err(failure) if skipped(&failure) => {}
                Err(failure) => return Err(failure),
            }
            Ok(Some(uv))
        };
        let section = || -> Measure<Option<[f64; 2]>> {
            let t = nearest_parameter(eval, &spine, point, None)?;
            let frame = match self.cached_frame(eval, t) {
                Ok(frame) => frame,
                Err(failure) if skipped(&failure) => return Ok(None),
                Err(failure) => return Err(failure),
            };
            let radial = point.vector_from(frame.centre);
            let angle = frame
                .start
                .cross(radial)
                .dot(frame.axis)
                .atan2(frame.start.dot(radial));
            let s = if frame.beta == 0.0 {
                0.0
            } else {
                section_turn(angle, frame.beta, 0.5)
            };
            Ok(Some([t, s]))
        };
        let grid = || -> Measure<Vec<(f64, [f64; 2])>> {
            let mut starts = Vec::new();
            let interval = period.map_or(domain, |period| {
                let low = domain.map_or(0.0, |[low, _]| low);
                Some([low, low + period])
            });
            let Some([low, high]) = interval else {
                return Ok(starts);
            };
            for index in 0..=CANAL_INVERSION_SPINE_GRID {
                let t = grid_parameter(low, high, index, CANAL_INVERSION_SPINE_GRID);
                let frame = match self.cached_frame(eval, t) {
                    Ok(frame) => frame,
                    Err(failure) if skipped(&failure) => continue,
                    Err(failure) => return Err(failure),
                };
                starts.extend(
                    [0.0, 0.5, 1.0].map(|s| (self.point(&frame, s).distance(point), [t, s])),
                );
            }
            Ok(starts)
        };
        canal_parameters(seed, section, grid, attempt)
    }
}

enum NearestDist {
    None,
    Sq(f64),
    Linear(f64),
}

#[inline]
fn update_nearest<T>(best: &mut (NearestDist, T), at: Point3, point: Point3, value: T) {
    let dx = at.x - point.x;
    let dy = at.y - point.y;
    let dz = at.z - point.z;
    let max_d = dx.abs().max(dy.abs()).max(dz.abs());
    let closer = if max_d <= 1.0e120 {
        let d2 = dx * dx + dy * dy + dz * dz;
        match best.0 {
            NearestDist::None => Some(NearestDist::Sq(d2)),
            NearestDist::Sq(b2) => (d2 < b2).then_some(NearestDist::Sq(d2)),
            NearestDist::Linear(b) => (d2.sqrt() < b).then_some(NearestDist::Sq(d2)),
        }
    } else {
        let d = at.distance(point);
        match best.0 {
            NearestDist::None => Some(NearestDist::Linear(d)),
            NearestDist::Sq(b2) => (d < b2.sqrt()).then_some(NearestDist::Linear(d)),
            NearestDist::Linear(b) => (d < b).then_some(NearestDist::Linear(d)),
        }
    };
    if let Some(next) = closer {
        *best = (next, value);
    }
}

fn nearest_on_grid(grid: &FootGrid, point: Point3) -> Measure<[f64; 2]> {
    let mut best = (NearestDist::None, None);
    for &(uv, at) in grid.iter() {
        if let Some(at) = at {
            update_nearest(&mut best, at, point, Some(uv));
        }
    }
    best.1
        .ok_or_else(|| no_value("a blend support has no value on its parameter grid"))
}

fn foot_grid(eval: &Eval<'_, '_>, chart: &Chart<'_>) -> Measure<FootGrid> {
    let (box_, counts) = match chart {
        Chart::Nurbs(nurbs) => (
            nurbs.domain,
            [CANAL_SURFACE_FOOT_GRID, CANAL_SURFACE_FOOT_GRID],
        ),
        Chart::Procedural(procedural) => (procedural.seeds, procedural.seed_counts),
        _ => return Err(no_value("a blend support has no parameter grid")),
    };
    let mut grid = Vec::new();
    let mut span_hint: Option<(usize, usize)> = None;
    for i in 0..=counts[0] {
        for j in 0..=counts[1] {
            let uv = [(0, i), (1, j)].map(|(axis, index)| {
                let [low, high] = box_[axis];
                grid_parameter(low, high, index, counts[axis])
            });
            let point = match chart.point_with_hint(eval, uv[0], uv[1], &mut span_hint) {
                Ok(point) => Some(point),
                Err(failure) if skipped(&failure) => None,
                Err(failure) => return Err(failure),
            };
            grid.push((uv, point));
        }
    }
    Ok(grid.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::budget::PassAllowance;
    use crate::cached_values::Placement;
    use crate::canonical::surface::{
        CylinderChart, NurbsChart, PlaneChart, SphereChart, TorusChart,
    };
    use crate::context::Eval;
    use crate::owners::Owners;
    use crate::test_support::builders::{service_context, Builder};
    use cadmpeg_ir::geometry::{Curve, SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::topology::{BodyKind, Sense};

    #[test]
    fn cached_second_partials_and_point_grid_exact() {
        let mut builder = Builder::new();
        let nurbs_rows: Vec<Vec<([f64; 3], f64)>> = (0..4)
            .map(|i| {
                (0..4)
                    .map(|j| {
                        let x = f64::from(i) * 4.0;
                        let y = f64::from(j) * 4.0;
                        let z = 0.02 * x * x;
                        ([x, y, z], 1.0 + 0.1 * f64::from((i + j) % 3))
                    })
                    .collect()
            })
            .collect();
        let floor = builder.nurbs(
            (3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]),
            (3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]),
            &nurbs_rows,
        );
        let wall = builder.plane([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        builder.face(&floor, Sense::Forward, &[], false);
        builder.face(&wall, Sense::Forward, &[], false);
        let spine_pts = (0..4)
            .map(|i| {
                let y = f64::from(i) * 4.0;
                Point3::new(2.0, y, 2.0 + 0.05 * f64::from(i))
            })
            .collect();
        let spine_curve = cadmpeg_ir::geometry::nurbs::NurbsCurve::new(
            3,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            cadmpeg_ir::geometry::nurbs::NurbsPoles3::from_lanes(spine_pts, None).unwrap(),
            false,
        )
        .unwrap();
        let mut ir = builder.finish(BodyKind::Sheet);
        let spine_id = cadmpeg_ir::ids::CurveId::mint("test:canal:curve#spine").unwrap();
        ir.geometry.curves.push(Curve::new(
            spine_id.clone(),
            cadmpeg_ir::geometry::CurveGeometry::Solved(
                cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(spine_curve),
            ),
        ));
        let floor_id = ir.geometry.surfaces[0].id.clone();
        let wall_id = ir.geometry.surfaces[1].id.clone();
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(floor_nurbs)) =
            &ir.geometry.surfaces[0].geometry
        else {
            panic!("nurbs floor");
        };
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(wall_plane)) =
            &ir.geometry.surfaces[1].geometry
        else {
            panic!("plane wall");
        };
        let floor_chart =
            Chart::Nurbs(NurbsChart::new(floor_nurbs, Placement::identity()).unwrap());
        let wall_chart = Chart::Plane(PlaneChart {
            origin: wall_plane.origin().get(),
            eu: *wall_plane.frame().reference().as_raw(),
            ev: wall_plane
                .frame()
                .axis()
                .as_raw()
                .cross(*wall_plane.frame().reference().as_raw()),
            h: 1.0,
        });
        let spine_record = ir
            .geometry
            .curves
            .iter()
            .find(|c| c.id == spine_id)
            .unwrap();
        let canal = CanalChart {
            blend: 1,
            spine: CurveChart::new(
                &cadmpeg_ir::index::ModelIndex::new_model_only(&ir),
                spine_record,
                Placement::identity(),
            )
            .unwrap(),
            supports: [
                CanalSupport::Surface(Box::new(SupportChart::of(&floor_chart).unwrap())),
                CanalSupport::Surface(Box::new(SupportChart::of(&wall_chart).unwrap())),
            ],
            radius: 2.0,
            placement: Placement::identity(),
            normal_reversed: false,
        };
        let _ = (floor_id, wall_id);

        let ctx = service_context();
        let owners = Owners::new(&ir);
        let pass = PassAllowance::new(1 << 28);
        let slice = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &slice,
        };

        let before_grid = eval.work.slice().consumed();
        let got_grid = foot_grid(&eval, &floor_chart).unwrap();
        let grid_work = eval.work.slice().consumed() - before_grid;
        assert_eq!(got_grid.len(), 81);
        let before_partials_grid = eval.work.slice().consumed();
        for &(uv, point) in got_grid.iter() {
            let expected = floor_chart.partials(&eval, uv[0], uv[1]).unwrap().point;
            let got = point.unwrap();
            assert_eq!(got.x.to_bits(), expected.x.to_bits());
            assert_eq!(got.y.to_bits(), expected.y.to_bits());
            assert_eq!(got.z.to_bits(), expected.z.to_bits());
        }
        let partials_grid_work = eval.work.slice().consumed() - before_partials_grid;
        assert!(0 < grid_work && grid_work < partials_grid_work);

        let target_pt = floor_chart.partials(&eval, 0.37, 0.61).unwrap().point;
        let (inv_uv, inv_partials) = floor_chart
            .invert_with_partials(&eval, target_pt, None, 1.0e-6)
            .unwrap()
            .unwrap();
        let sep_uv = floor_chart
            .invert(&eval, target_pt, None, 1.0e-6)
            .unwrap()
            .unwrap();
        let sep_partials = floor_chart.partials(&eval, sep_uv[0], sep_uv[1]).unwrap();
        assert_eq!(inv_uv[0].to_bits(), sep_uv[0].to_bits());
        assert_eq!(inv_uv[1].to_bits(), sep_uv[1].to_bits());
        assert_eq!(
            inv_partials.unwrap().point.x.to_bits(),
            sep_partials.point.x.to_bits()
        );

        let spine_chart = canal.spine();
        let probe = Point3::new(2.0, 5.5, 2.1);
        let t_near = nearest_parameter(&eval, &spine_chart, probe, None).unwrap();
        assert!(t_near.is_finite());

        let mut saw_cached = false;
        for t in [0.25, 0.5, 0.75] {
            let (frame_cached, cache) = canal.frame_with_cache(&eval, t, [None, None]).unwrap();
            let before_cached_rates = eval.work.slice().consumed();
            let rates_cached = canal
                .exact_rates(&eval, &frame_cached, &cache)
                .unwrap()
                .expect("exact rates");
            let cached_rates_work = eval.work.slice().consumed() - before_cached_rates;
            let before_uncached_rates = eval.work.slice().consumed();
            let unkept = FrameCache {
                foot_second: [None, None],
                foot_hessians: None,
                ..cache
            };
            let rates_uncached = canal
                .exact_rates(&eval, &frame_cached, &unkept)
                .unwrap()
                .expect("exact rates uncached");
            let uncached_rates_work = eval.work.slice().consumed() - before_uncached_rates;
            assert!(uncached_rates_work > 0);
            assert_eq!(
                cached_rates_work,
                if cache.foot_second[0].is_some() {
                    0
                } else {
                    uncached_rates_work
                }
            );
            assert_eq!(
                [
                    rates_cached.centre.x.to_bits(),
                    rates_cached.centre.y.to_bits(),
                    rates_cached.centre.z.to_bits(),
                    rates_cached.start.x.to_bits(),
                    rates_cached.start.y.to_bits(),
                    rates_cached.start.z.to_bits(),
                    rates_cached.axis.x.to_bits(),
                    rates_cached.axis.y.to_bits(),
                    rates_cached.axis.z.to_bits(),
                    rates_cached.beta.to_bits(),
                ],
                [
                    rates_uncached.centre.x.to_bits(),
                    rates_uncached.centre.y.to_bits(),
                    rates_uncached.centre.z.to_bits(),
                    rates_uncached.start.x.to_bits(),
                    rates_uncached.start.y.to_bits(),
                    rates_uncached.start.z.to_bits(),
                    rates_uncached.axis.x.to_bits(),
                    rates_uncached.axis.y.to_bits(),
                    rates_uncached.axis.z.to_bits(),
                    rates_uncached.beta.to_bits(),
                ]
            );
            let raw_foot = canal
                .foot(&eval, 0, frame_cached.centre, frame_cached.seeds[0])
                .unwrap();
            let polished = canal
                .polished(&eval, 0, frame_cached.centre, raw_foot, None)
                .unwrap();
            let polished_twice = canal
                .polished(&eval, 0, frame_cached.centre, polished, None)
                .unwrap();
            for foot in [polished, polished_twice] {
                saw_cached |= foot.second.is_some();
                let before_follow_cached = eval.work.slice().consumed();
                let (fp_cached, rows_cached) = canal
                    .follow(&eval, 0, frame_cached.centre, foot.seed, foot.second)
                    .unwrap()
                    .unwrap();
                let cached_follow_work = eval.work.slice().consumed() - before_follow_cached;
                let before_follow_fresh = eval.work.slice().consumed();
                let (fp_fresh, rows_fresh) = canal
                    .follow(&eval, 0, frame_cached.centre, foot.seed, None)
                    .unwrap()
                    .unwrap();
                let fresh_follow_work = eval.work.slice().consumed() - before_follow_fresh;
                assert!(fresh_follow_work > 0);
                assert_eq!(
                    cached_follow_work,
                    if foot.second.is_some() {
                        0
                    } else {
                        fresh_follow_work
                    }
                );
                assert_eq!(fp_cached.x.to_bits(), fp_fresh.x.to_bits());
                assert_eq!(fp_cached.y.to_bits(), fp_fresh.y.to_bits());
                assert_eq!(fp_cached.z.to_bits(), fp_fresh.z.to_bits());
                for row in 0..3 {
                    assert_eq!(rows_cached[row].x.to_bits(), rows_fresh[row].x.to_bits());
                    assert_eq!(rows_cached[row].y.to_bits(), rows_fresh[row].y.to_bits());
                    assert_eq!(rows_cached[row].z.to_bits(), rows_fresh[row].z.to_bits());
                }
            }
        }
        assert!(saw_cached);

        let sample_t = 0.5;
        let sample_s = 1.0;
        let sample_frame = canal.frame(&eval, sample_t, [None, None]).unwrap();
        let period_s = std::f64::consts::TAU / sample_frame.beta.abs();
        let sample_pt = canal.point(&sample_frame, sample_s);
        let canal_chart = Chart::Canal(Arc::new(canal.clone()));
        let wrapped = canal
            .invert(
                &eval,
                &canal_chart,
                sample_pt,
                Some([sample_t, sample_s - period_s]),
                1.0e-6,
            )
            .unwrap()
            .expect("wrapped canal inversion");
        assert!(
            (wrapped[1] - sample_s).abs() < 1.0e-6,
            "wrapped s = {}, expected {sample_s}",
            wrapped[1]
        );

        for share in [-0.49, -0.26, 0.26, 0.49] {
            let s = 0.5 + share * period_s;
            let around = canal.point(&sample_frame, s);
            let [t, found] = canal
                .invert(&eval, &canal_chart, around, None, 1.0e-6)
                .unwrap()
                .expect("a point on either side of the half turn inverts");
            assert!((t - sample_t).abs() < 1.0e-6, "{t}");
            assert!((found - s).abs() < 1.0e-6, "{found}, expected {s}");
        }
    }

    #[test]
    fn nearest_parameter_clamps_grid_endpoints_when_division_rounds_past_high() {
        let low = -0.005_508_717_111_071_936;
        let high = 0.027_454_979_368_569_013;
        assert!(low + (high - low) * 32.0 / 32.0 > high);
        let mut builder = Builder::new();
        let floor = builder.plane([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let wall = builder.plane([0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        builder.face(&floor, Sense::Forward, &[], false);
        builder.face(&wall, Sense::Forward, &[], false);
        let spine_curve = cadmpeg_ir::geometry::nurbs::NurbsCurve::new(
            1,
            vec![low, low, high, high],
            cadmpeg_ir::geometry::nurbs::NurbsPoles3::from_lanes(
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 0.0, 0.0)],
                None,
            )
            .unwrap(),
            false,
        )
        .unwrap();
        let mut ir = builder.finish(BodyKind::Sheet);
        let spine_id = cadmpeg_ir::ids::CurveId::mint("test:canal:curve#spine_round").unwrap();
        ir.geometry.curves.push(Curve::new(
            spine_id.clone(),
            cadmpeg_ir::geometry::CurveGeometry::Solved(
                cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(spine_curve),
            ),
        ));
        let ctx = service_context();
        let owners = Owners::new(&ir);
        let pass = PassAllowance::new(1 << 24);
        let slice = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &slice,
        };
        let curve = crate::canonical::curve::CurveChart::new(
            &owners.index,
            owners.curve(spine_id.as_str()).unwrap(),
            Placement::identity(),
        )
        .unwrap();
        let t = nearest_parameter(&eval, &curve, Point3::new(5.0, 0.0, 0.0), None)
            .expect("nearest parameter within knot bounds");
        assert!((t - 0.5 * (low + high)).abs() < 1.0e-9, "t={t}");
    }

    #[test]
    fn a_closed_non_periodic_spine_wraps_parameters_into_its_domain() {
        use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, TAU};
        let mut builder = Builder::new();
        let floor = builder.plane([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let wall = builder.cylinder(
            crate::test_support::builders::Frame::z_up([0.0, 0.0, 0.0]),
            12.0,
        );
        builder.face(&floor, Sense::Forward, &[], false);
        builder.face(&wall, Sense::Forward, &[], false);
        let q = FRAC_PI_2;
        let w = FRAC_1_SQRT_2;
        let spine_curve = cadmpeg_ir::geometry::nurbs::NurbsCurve::new(
            2,
            vec![
                0.0,
                0.0,
                0.0,
                q,
                q,
                2.0 * q,
                2.0 * q,
                3.0 * q,
                3.0 * q,
                TAU,
                TAU,
                TAU,
            ],
            cadmpeg_ir::geometry::nurbs::NurbsPoles3::Rational {
                points: vec![
                    (10.0, 0.0, 1.0),
                    (10.0, 10.0, w),
                    (0.0, 10.0, 1.0),
                    (-10.0, 10.0, w),
                    (-10.0, 0.0, 1.0),
                    (-10.0, -10.0, w),
                    (0.0, -10.0, 1.0),
                    (10.0, -10.0, w),
                    (10.0, 0.0, 1.0),
                ]
                .into_iter()
                .map(
                    |(x, y, weight)| cadmpeg_ir::geometry::nurbs::WeightedPole3 {
                        point: cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(x, y, 2.0))
                            .unwrap(),
                        weight: cadmpeg_ir::scalar::NonZeroReal::new(weight).unwrap(),
                    },
                )
                .collect(),
            },
            false,
        )
        .unwrap();
        let mut ir = builder.finish(BodyKind::Sheet);
        let spine_id = cadmpeg_ir::ids::CurveId::mint("test:canal:curve#closed_spine").unwrap();
        ir.geometry.curves.push(Curve::new(
            spine_id.clone(),
            cadmpeg_ir::geometry::CurveGeometry::Solved(
                cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(spine_curve),
            ),
        ));
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(floor_plane)) =
            &ir.geometry.surfaces[0].geometry
        else {
            panic!("plane floor");
        };
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(wall_cyl)) =
            &ir.geometry.surfaces[1].geometry
        else {
            panic!("cylinder wall");
        };
        let floor_chart = Chart::Plane(PlaneChart {
            origin: floor_plane.origin().get(),
            eu: *floor_plane.frame().reference().as_raw(),
            ev: floor_plane
                .frame()
                .axis()
                .as_raw()
                .cross(*floor_plane.frame().reference().as_raw()),
            h: 1.0,
        });
        let wall_chart = Chart::Cylinder(CylinderChart {
            origin: wall_cyl.origin().get(),
            e1: *wall_cyl.frame().reference().as_raw(),
            e2: wall_cyl
                .frame()
                .axis()
                .as_raw()
                .cross(*wall_cyl.frame().reference().as_raw()),
            axis: *wall_cyl.frame().axis().as_raw(),
            radius: wall_cyl.radius().get(),
            h: 1.0,
        });
        let spine_record = ir
            .geometry
            .curves
            .iter()
            .find(|c| c.id == spine_id)
            .unwrap();
        let canal = CanalChart {
            blend: 2,
            spine: CurveChart::new(
                &cadmpeg_ir::index::ModelIndex::new_model_only(&ir),
                spine_record,
                Placement::identity(),
            )
            .unwrap(),
            supports: [
                CanalSupport::Surface(Box::new(SupportChart::of(&floor_chart).unwrap())),
                CanalSupport::Surface(Box::new(SupportChart::of(&wall_chart).unwrap())),
            ],
            radius: 2.0,
            placement: Placement::identity(),
            normal_reversed: false,
        };
        assert!((canal.period().expect("closed spine period") - TAU).abs() < 1.0e-12);
        let ctx = service_context();
        let owners = Owners::new(&ir);
        let pass = PassAllowance::new(1 << 24);
        let slice = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &slice,
        };
        let at_tau_plus = canal
            .column(&eval, TAU + 0.3)
            .unwrap()
            .partials(&canal, 0.5);
        let at_0_plus = canal.column(&eval, 0.3).unwrap().partials(&canal, 0.5);
        assert!(at_tau_plus.point.distance(at_0_plus.point) < 1.0e-9);
    }

    #[test]
    fn a_kept_canal_frame_matches_the_unseeded_frame_and_charges_nothing() {
        let mut builder = Builder::new();
        let floor = builder.plane([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let wall = builder.plane([0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        builder.face(&floor, Sense::Forward, &[], false);
        builder.face(&wall, Sense::Forward, &[], false);
        let spine_curve = cadmpeg_ir::geometry::nurbs::NurbsCurve::new(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            cadmpeg_ir::geometry::nurbs::NurbsPoles3::from_lanes(
                vec![Point3::new(2.0, 0.0, 2.0), Point3::new(2.0, 10.0, 2.0)],
                None,
            )
            .unwrap(),
            false,
        )
        .unwrap();
        let mut ir = builder.finish(BodyKind::Sheet);
        let spine_id = cadmpeg_ir::ids::CurveId::mint("test:canal:curve#frame_cache").unwrap();
        ir.geometry.curves.push(Curve::new(
            spine_id.clone(),
            cadmpeg_ir::geometry::CurveGeometry::Solved(
                cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(spine_curve),
            ),
        ));
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(floor_plane)) =
            &ir.geometry.surfaces[0].geometry
        else {
            panic!("plane floor");
        };
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(wall_plane)) =
            &ir.geometry.surfaces[1].geometry
        else {
            panic!("plane wall");
        };
        let chart_of = |p: &cadmpeg_ir::geometry::analytic::PlaneSurface| {
            Chart::Plane(PlaneChart {
                origin: p.origin().get(),
                eu: *p.frame().reference().as_raw(),
                ev: p
                    .frame()
                    .axis()
                    .as_raw()
                    .cross(*p.frame().reference().as_raw()),
                h: 1.0,
            })
        };
        let floor_chart = chart_of(floor_plane);
        let wall_chart = chart_of(wall_plane);
        let spine_record = ir
            .geometry
            .curves
            .iter()
            .find(|c| c.id == spine_id)
            .unwrap();
        let canal = CanalChart {
            blend: 3,
            spine: CurveChart::new(
                &cadmpeg_ir::index::ModelIndex::new_model_only(&ir),
                spine_record,
                Placement::identity(),
            )
            .unwrap(),
            supports: [
                CanalSupport::Surface(Box::new(SupportChart::of(&floor_chart).unwrap())),
                CanalSupport::Surface(Box::new(SupportChart::of(&wall_chart).unwrap())),
            ],
            radius: 2.0,
            placement: Placement::identity(),
            normal_reversed: false,
        };
        let ctx = service_context();
        let owners = Owners::new(&ir);
        let assert_frames_bit_eq = |a: &Frame, b: &Frame| {
            assert_eq!(a.centre.x.to_bits(), b.centre.x.to_bits());
            assert_eq!(a.centre.y.to_bits(), b.centre.y.to_bits());
            assert_eq!(a.centre.z.to_bits(), b.centre.z.to_bits());
            assert_eq!(a.axis.x.to_bits(), b.axis.x.to_bits());
            assert_eq!(a.axis.y.to_bits(), b.axis.y.to_bits());
            assert_eq!(a.axis.z.to_bits(), b.axis.z.to_bits());
            assert_eq!(a.start.x.to_bits(), b.start.x.to_bits());
            assert_eq!(a.start.y.to_bits(), b.start.y.to_bits());
            assert_eq!(a.start.z.to_bits(), b.start.z.to_bits());
            assert_eq!(a.across.x.to_bits(), b.across.x.to_bits());
            assert_eq!(a.across.y.to_bits(), b.across.y.to_bits());
            assert_eq!(a.across.z.to_bits(), b.across.z.to_bits());
            assert_eq!(a.beta.to_bits(), b.beta.to_bits());
        };

        let fresh_pass = PassAllowance::new(1 << 24);
        let fresh_slice = fresh_pass.face_slice();
        let fresh_eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &fresh_slice,
        };
        let expected = canal.frame(&fresh_eval, 0.35, [None, None]).unwrap();
        let expected_work = fresh_pass.used();

        let cached_pass = PassAllowance::new(1 << 24);
        let cached_slice = cached_pass.face_slice();
        let cached_eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &cached_slice,
        };
        let miss = canal.cached_frame(&cached_eval, 0.35).unwrap();
        let miss_work = cached_pass.used();
        assert_eq!(miss_work, expected_work);
        assert_frames_bit_eq(&miss, &expected);

        let before_hit = cached_pass.used();
        let hit = canal.cached_frame(&cached_eval, 0.35).unwrap();
        assert_eq!(cached_pass.used(), before_hit);
        assert_frames_bit_eq(&hit, &expected);

        let col = canal.column(&cached_eval, 0.65).unwrap();
        let col_frame_expected = canal.frame(&fresh_eval, 0.65, [None, None]).unwrap();
        let before_col_frame = cached_pass.used();
        let col_frame = canal.cached_frame(&cached_eval, 0.65).unwrap();
        assert_eq!(cached_pass.used(), before_col_frame);
        assert_frames_bit_eq(&col_frame, &col.centre);
        assert_frames_bit_eq(&col_frame, &col_frame_expected);

        let target_pass = PassAllowance::new(1 << 24);
        let target_slice = target_pass.face_slice();
        let ahead_pass = PassAllowance::new(1 << 24);
        let make_ahead_record = || {
            let memo = target_slice.memo().read().unwrap();
            let ahead_slice = ahead_pass.ahead_slice(&memo, target_slice.clears());
            let ahead_eval = Eval {
                ctx: &ctx,
                index: &owners.index,
                work: &ahead_slice,
            };
            let f = canal.cached_frame(&ahead_eval, 0.45).unwrap();
            assert_frames_bit_eq(&f, &canal.frame(&fresh_eval, 0.45, [None, None]).unwrap());
            ahead_slice.record().unwrap()
        };
        let record = make_ahead_record();
        let stale = make_ahead_record();
        assert!(target_slice.admits(&ctx, &record));
        target_slice.commit(record);
        assert_eq!(target_pass.used(), expected_work);
        assert!(!target_slice.admits(&ctx, &stale));
        assert!(target_slice
            .known_canal_frame((canal.blend, canal.placement), 0.45)
            .is_some());
    }

    #[test]
    fn analytic_invert_point_and_distance_hessians_caching_match_bit_for_bit() {
        let assert_vec_bit_eq = |a: Vector3, b: Vector3| {
            assert_eq!(a.x.to_bits(), b.x.to_bits());
            assert_eq!(a.y.to_bits(), b.y.to_bits());
            assert_eq!(a.z.to_bits(), b.z.to_bits());
        };
        let assert_pt_bit_eq = |a: Point3, b: Point3| {
            assert_eq!(a.x.to_bits(), b.x.to_bits());
            assert_eq!(a.y.to_bits(), b.y.to_bits());
            assert_eq!(a.z.to_bits(), b.z.to_bits());
        };
        let x = Vector3::new(1.0, 0.0, 0.0);
        let y = Vector3::new(0.0, 1.0, 0.0);
        let z = Vector3::new(0.0, 0.0, 1.0);
        let origin = Point3::new(1.0, -2.0, 3.0);
        let charts = [
            Chart::Plane(PlaneChart {
                origin,
                eu: x,
                ev: y,
                h: 2.0,
            }),
            Chart::Cylinder(CylinderChart {
                origin,
                e1: x,
                e2: y,
                axis: z,
                radius: 5.0,
                h: 1.5,
            }),
            Chart::Sphere(SphereChart {
                center: origin,
                e1: x,
                e2: y,
                axis: z,
                radius: -4.0,
            }),
            Chart::Torus(TorusChart {
                center: origin,
                e1: x,
                e2: y,
                axis: z,
                major: 10.0,
                minor: -2.0,
                sheet: None,
                reversed: false,
                horn: false,
            }),
            Chart::Torus(TorusChart {
                center: origin,
                e1: x,
                e2: y,
                axis: z,
                major: 10.0,
                minor: -2.0,
                sheet: None,
                reversed: true,
                horn: false,
            }),
        ];
        let probe = Point3::new(7.5, 4.25, 5.1);
        for chart in &charts {
            let (uv_fast, pt_fast) = chart.closed_invert_point(probe).unwrap();
            let uv_ref = chart.closed_invert(probe).unwrap();
            let pt_ref = chart.closed_partials(uv_ref[0], uv_ref[1]).unwrap().point;
            assert_eq!(uv_fast[0].to_bits(), uv_ref[0].to_bits());
            assert_eq!(uv_fast[1].to_bits(), uv_ref[1].to_bits());
            assert_pt_bit_eq(pt_fast, pt_ref);

            // Second partials match separate closed_partials + second derivatives bit-for-bit.
            let mut builder = Builder::new();
            builder.plane([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
            let ir = builder.finish(BodyKind::Sheet);
            let ctx = service_context();
            let owners = Owners::new(&ir);
            let pass = PassAllowance::new(1 << 20);
            let slice = pass.face_slice();
            let eval = Eval {
                ctx: &ctx,
                index: &owners.index,
                work: &slice,
            };
            let sp = chart
                .second_partials(&eval, uv_ref[0], uv_ref[1])
                .unwrap()
                .unwrap();
            let p_ref = chart.closed_partials(uv_ref[0], uv_ref[1]).unwrap();
            assert_pt_bit_eq(sp.first.point, p_ref.point);
            assert_vec_bit_eq(sp.first.du, p_ref.du);
            assert_vec_bit_eq(sp.first.dv, p_ref.dv);
        }

        // Verify distance_hessians_caching matches uncached distance_hessians bit-for-bit,
        // including the plane fast path and cached foot_hessians on reversed canals.
        let mut builder = Builder::new();
        let floor = builder.plane([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let wall = builder.cylinder(
            crate::test_support::builders::Frame::z_up([0.0, 0.0, 0.0]),
            12.0,
        );
        builder.face(&floor, Sense::Forward, &[], false);
        builder.face(&wall, Sense::Forward, &[], false);
        let spine_curve = cadmpeg_ir::geometry::nurbs::NurbsCurve::new(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            cadmpeg_ir::geometry::nurbs::NurbsPoles3::from_lanes(
                vec![
                    Point3::new(10.0, 0.0, 2.0),
                    Point3::new(8.0, 6.0, 2.0),
                    Point3::new(0.0, 10.0, 2.0),
                ],
                None,
            )
            .unwrap(),
            false,
        )
        .unwrap();
        let mut ir = builder.finish(BodyKind::Sheet);
        let spine_id = cadmpeg_ir::ids::CurveId::mint("test:canal:curve#hessian_cache").unwrap();
        ir.geometry.curves.push(Curve::new(
            spine_id.clone(),
            cadmpeg_ir::geometry::CurveGeometry::Solved(
                cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(spine_curve),
            ),
        ));
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(floor_plane)) =
            &ir.geometry.surfaces[0].geometry
        else {
            panic!("plane floor");
        };
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(wall_cyl)) =
            &ir.geometry.surfaces[1].geometry
        else {
            panic!("cylinder wall");
        };
        let floor_chart = Chart::Plane(PlaneChart {
            origin: floor_plane.origin().get(),
            eu: *floor_plane.frame().reference().as_raw(),
            ev: floor_plane
                .frame()
                .axis()
                .as_raw()
                .cross(*floor_plane.frame().reference().as_raw()),
            h: 1.0,
        });
        let wall_chart = Chart::Cylinder(CylinderChart {
            origin: wall_cyl.origin().get(),
            e1: *wall_cyl.frame().reference().as_raw(),
            e2: wall_cyl
                .frame()
                .axis()
                .as_raw()
                .cross(*wall_cyl.frame().reference().as_raw()),
            axis: *wall_cyl.frame().axis().as_raw(),
            radius: wall_cyl.radius().get(),
            h: 1.0,
        });
        let spine_record = ir
            .geometry
            .curves
            .iter()
            .find(|c| c.id == spine_id)
            .unwrap();
        let ctx = service_context();
        let owners = Owners::new(&ir);
        let pass = PassAllowance::new(1 << 22);
        let slice = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &slice,
        };
        for normal_reversed in [false, true] {
            let canal = CanalChart {
                blend: 11,
                spine: CurveChart::new(
                    &cadmpeg_ir::index::ModelIndex::new_model_only(&ir),
                    spine_record,
                    Placement::identity(),
                )
                .unwrap(),
                supports: [
                    CanalSupport::Surface(Box::new(SupportChart::of(&floor_chart).unwrap())),
                    CanalSupport::Surface(Box::new(SupportChart::of(&wall_chart).unwrap())),
                ],
                radius: 2.0,
                placement: Placement::identity(),
                normal_reversed,
            };
            let (frame, cache) = canal.frame_with_cache(&eval, 0.45, [None, None]).unwrap();
            let seeds = [frame.seeds[0].unwrap(), frame.seeds[1].unwrap()];
            let feet = [
                canal.foot(&eval, 0, frame.centre, Some(seeds[0])).unwrap(),
                canal.foot(&eval, 1, frame.centre, Some(seeds[1])).unwrap(),
            ];
            let distances = [
                frame.centre.vector_from(feet[0].point).norm(),
                frame.centre.vector_from(feet[1].point).norm(),
            ];
            let mut slot = [None, None];
            let (n_fast, h_fast) = canal
                .distance_hessians_caching(
                    &eval,
                    frame.centre,
                    seeds,
                    Some((feet.map(|f| f.point), distances)),
                    &mut slot,
                )
                .unwrap()
                .unwrap();
            let (n_ref, h_ref) = canal
                .distance_hessians(&eval, frame.centre, seeds, &[None, None])
                .unwrap()
                .unwrap();
            for i in 0..2 {
                assert_vec_bit_eq(n_fast[i], n_ref[i]);
                for row in 0..3 {
                    assert_vec_bit_eq(h_fast[i][row], h_ref[i][row]);
                }
            }
            // Verify exact_rates with cached foot_hessians matches uncached bit-for-bit.
            let uncached = FrameCache {
                foot_second: [None, None],
                foot_hessians: None,
                ..cache
            };
            let r_fast = canal.exact_rates(&eval, &frame, &cache).unwrap().unwrap();
            let r_ref = canal
                .exact_rates(&eval, &frame, &uncached)
                .unwrap()
                .unwrap();
            assert_vec_bit_eq(r_fast.centre, r_ref.centre);
            assert_vec_bit_eq(r_fast.start, r_ref.start);
            assert_vec_bit_eq(r_fast.axis, r_ref.axis);
            assert_eq!(r_fast.beta.to_bits(), r_ref.beta.to_bits());
        }
    }

    #[test]
    fn grid_parameter_handles_span_exceeding_f64_max() {
        let mid = grid_parameter(-1.0e308, 1.0e308, 1, 2);
        assert!(mid.is_finite(), "mid={mid}");
        assert!(mid.abs() < 1.0e292, "expected midpoint near 0, got {mid}");
    }

    #[test]
    fn centre_solve_charges_each_step_and_stops_when_budget_runs_out() {
        use crate::test_support::builders::Builder;
        use cadmpeg_ir::geometry::{Curve, SolvedSurfaceGeometry, SurfaceGeometry};
        use cadmpeg_ir::topology::BodyKind;

        let mut builder = Builder::new();
        let floor = builder.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let wall = builder.cylinder(crate::test_support::builders::Frame::z_up([0.0; 3]), 10.0);
        let v0 = builder.vertex([0.0, 0.0, 0.0]);
        let v1 = builder.vertex([1.0, 0.0, 0.0]);
        let e = builder.line(&v0, &v1);
        builder.face(
            &floor,
            cadmpeg_ir::topology::Sense::Forward,
            &[vec![(e, cadmpeg_ir::topology::Sense::Forward)]],
            true,
        );
        let _ = wall;
        let spine_curve = cadmpeg_ir::geometry::nurbs::NurbsCurve::new(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            cadmpeg_ir::geometry::nurbs::NurbsPoles3::from_lanes(
                vec![Point3::new(8.0, 0.0, 2.0), Point3::new(0.0, 8.0, 2.0)],
                None,
            )
            .unwrap(),
            false,
        )
        .unwrap();
        let mut ir = builder.finish(BodyKind::Sheet);
        let spine_id = cadmpeg_ir::ids::CurveId::mint("test:canal:curve#brake").unwrap();
        ir.geometry.curves.push(Curve::new(
            spine_id.clone(),
            cadmpeg_ir::geometry::CurveGeometry::Solved(
                cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(spine_curve),
            ),
        ));
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(floor_plane)) =
            &ir.geometry.surfaces[0].geometry
        else {
            panic!("plane floor");
        };
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(wall_cyl)) =
            &ir.geometry.surfaces[1].geometry
        else {
            panic!("cylinder wall");
        };
        let floor_chart = Chart::Plane(PlaneChart {
            origin: floor_plane.origin().get(),
            eu: *floor_plane.frame().reference().as_raw(),
            ev: floor_plane
                .frame()
                .axis()
                .as_raw()
                .cross(*floor_plane.frame().reference().as_raw()),
            h: 1.0,
        });
        let wall_chart = Chart::Cylinder(CylinderChart {
            origin: wall_cyl.origin().get(),
            e1: *wall_cyl.frame().reference().as_raw(),
            e2: wall_cyl
                .frame()
                .axis()
                .as_raw()
                .cross(*wall_cyl.frame().reference().as_raw()),
            axis: *wall_cyl.frame().axis().as_raw(),
            radius: wall_cyl.radius().get(),
            h: 1.0,
        });
        let spine_record = ir
            .geometry
            .curves
            .iter()
            .find(|c| c.id == spine_id)
            .unwrap();
        let canal = CanalChart {
            blend: 17,
            spine: CurveChart::new(
                &cadmpeg_ir::index::ModelIndex::new_model_only(&ir),
                spine_record,
                Placement::identity(),
            )
            .unwrap(),
            supports: [
                CanalSupport::Surface(Box::new(SupportChart::of(&floor_chart).unwrap())),
                CanalSupport::Surface(Box::new(SupportChart::of(&wall_chart).unwrap())),
            ],
            radius: 2.0,
            placement: Placement::identity(),
            normal_reversed: false,
        };
        let ctx = service_context();
        let owners = Owners::new(&ir);

        let full_pass = PassAllowance::new(1 << 22);
        let full_slice = full_pass.face_slice();
        let full_eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &full_slice,
        };
        let spine_pass = PassAllowance::new(1 << 22);
        let spine_slice = spine_pass.face_slice();
        let spine_eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &spine_slice,
        };
        let _ = canal
            .spine()
            .point_and_tangent(&spine_eval, 0.5)
            .expect("spine");
        let spine_cost = spine_pass.used();
        let Ok(_) = canal.frame_with_cache(&full_eval, 0.5, [None, None]) else {
            panic!("expected converged frame");
        };
        let step_cost = full_pass.used() - spine_cost;
        assert!(
            step_cost >= CANAL_CENTRE_STEP_WORK && step_cost % CANAL_CENTRE_STEP_WORK == 0,
            "expected a nonzero multiple of {CANAL_CENTRE_STEP_WORK}, got {step_cost}"
        );

        let tight_pass = PassAllowance::new(spine_cost + CANAL_CENTRE_STEP_WORK - 1);
        let tight_slice = tight_pass.face_slice();
        let tight_eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &tight_slice,
        };
        match canal.frame_with_cache(&tight_eval, 0.5, [None, None]) {
            Err(MeasureFailure::Unavailable { reason, .. }) => {
                assert_eq!(reason, UnavailableReason::EvaluationWorkExhausted);
            }
            Err(other) => panic!("expected EvaluationWorkExhausted, got {other:?}"),
            Ok(_) => panic!("expected EvaluationWorkExhausted, got Ok"),
        }
        assert!(tight_slice.exhausted());

        let cone_chart = Chart::Cone(super::ConeChart {
            origin: Point3::new(0.0, 0.0, 0.0),
            e1: Vector3::new(1.0, 0.0, 0.0),
            e2: Vector3::new(0.0, 1.0, 0.0),
            axis: Vector3::new(0.0, 0.0, 1.0),
            rho0: 10.0,
            tau: 0.2,
            ratio: 0.7,
            h: 1.0,
        });
        let mut cone_cache = RefineCache::default();
        let cone_pass = PassAllowance::new(1 << 22);
        let cone_slice = cone_pass.face_slice();
        let cone_eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &cone_slice,
        };
        let refined = refine_cone(
            &cone_chart,
            &cone_eval,
            Point3::new(8.0, 3.0, 2.0),
            [0.3, 2.0],
            [FootAxis::Free; 2],
            &mut cone_cache,
        )
        .expect("cone refine");
        assert!(refined.is_some());
        let cone_cost = cone_pass.used();
        assert!(cone_cost > 0, "cone refine must charge each evaluation");

        let zero_pass = PassAllowance::new(0);
        let zero_slice = zero_pass.face_slice();
        let zero_eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &zero_slice,
        };
        match refine_cone(
            &cone_chart,
            &zero_eval,
            Point3::new(8.0, 3.0, 2.0),
            [0.3, 2.0],
            [FootAxis::Free; 2],
            &mut cone_cache,
        ) {
            Err(MeasureFailure::Unavailable { reason, .. }) => {
                assert_eq!(reason, UnavailableReason::EvaluationWorkExhausted);
            }
            Err(other) => panic!("expected EvaluationWorkExhausted, got {other:?}"),
            Ok(_) => panic!("expected EvaluationWorkExhausted, got Ok"),
        }
        assert!(zero_slice.exhausted());
        ctx.finish_session().expect("session");
    }
}
