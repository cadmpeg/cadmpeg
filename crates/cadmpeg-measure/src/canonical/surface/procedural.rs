// SPDX-License-Identifier: Apache-2.0
//! Procedural carriers evaluated by the IR model-surface evaluator: point and
//! first partials at `(u, v)` in the construction's own coordinates, mapped
//! by the body placement.

use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::units::FiniteVector3;

use super::{Chart, Partials};
use crate::canonical::placement::Placement;
use crate::context::Eval;
use crate::failure::{Measure, MeasureFailure};
use crate::geom::combine;
use crate::reason::UnavailableReason;
use crate::tolerance::INVERSION_PARAMETER_RESOLUTION;

/// Gauss–Newton steps refining one point inverted onto a procedural chart.
// resource-cap: MAX_PROCEDURAL_INVERSION_STEPS = 4
const MAX_PROCEDURAL_INVERSION_STEPS: usize = 24;

/// Grid starts, ordered by distance, that an inversion refines before it
/// gives up.
// resource-cap: MAX_PROCEDURAL_INVERSION_STARTS = 4
const MAX_PROCEDURAL_INVERSION_STARTS: usize = 4;

/// A procedural carrier: the IR evaluates `surface` and the chart maps the
/// result by `placement`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ProceduralChart<'ir> {
    pub(crate) surface: &'ir SurfaceId,
    pub(crate) placement: Placement,
    pub(crate) periods: [Option<f64>; 2],
    /// The parameter box the inversion grid spans, per axis.
    pub(crate) seeds: [[f64; 2]; 2],
    /// Grid intervals per axis; zero places one start at the lower end.
    pub(crate) seed_counts: [u32; 2],
    /// The parameter interval an inversion keeps a non-periodic parameter
    /// in, per axis.
    pub(crate) clamps: [Option<[f64; 2]>; 2],
    /// Whether the point is affine in `v`, so each `v`-line of a bounded
    /// face meets the boundary at its extremes.
    pub(crate) linear_v: bool,
}

/// Whether a failure only states that the chart has no value at the
/// parameters, so an inversion start there is skipped.
pub(super) fn skipped(failure: &MeasureFailure) -> bool {
    matches!(
        failure,
        MeasureFailure::Unavailable {
            reason: UnavailableReason::EvaluationNoValue | UnavailableReason::EvaluationNonFinite,
            ..
        }
    )
}

impl ProceduralChart<'_> {
    /// The point and first partials at `(u, v)`.
    pub(crate) fn partials(&self, eval: &Eval<'_, '_>, u: f64, v: f64) -> Measure<Partials> {
        eval.charge(1)?;
        let local = eval.work.evaluate(eval.ctx, |admission| {
            cadmpeg_ir::eval::model_surface_partials_by_id(
                admission,
                eval.index,
                self.surface,
                u,
                v,
            )
        })?;
        Ok(Partials {
            point: self.placement.point(local.point.get()),
            du: self.placement.vector(local.du.get()),
            dv: self.placement.vector(local.dv.get()),
        })
    }

    /// `uv` with each periodic parameter taken into its seed interval and
    /// each clamped parameter kept in its interval.
    fn normalized(&self, uv: [f64; 2]) -> [f64; 2] {
        std::array::from_fn(|axis| {
            if let Some(period) = self.periods[axis] {
                let low = self.seeds[axis][0];
                low + (uv[axis] - low).rem_euclid(period)
            } else if let Some([low, high]) = self.clamps[axis] {
                uv[axis].clamp(low, high)
            } else {
                uv[axis]
            }
        })
    }

    /// The parameter resolution per axis: a fraction of the period or of the
    /// seed interval, of one unit when the interval is empty.
    fn resolution(&self) -> [f64; 2] {
        std::array::from_fn(|axis| {
            let width = self.periods[axis].unwrap_or(self.seeds[axis][1] - self.seeds[axis][0]);
            INVERSION_PARAMETER_RESOLUTION * if width > 0.0 { width } else { 1.0 }
        })
    }

    /// The parameters of `point` refined from `start`, within `tolerance`,
    /// together with the surface partials at the converged point.
    fn refine_with_partials(
        &self,
        eval: &Eval<'_, '_>,
        point: Point3,
        start: [f64; 2],
        tolerance: f64,
    ) -> Measure<Option<([f64; 2], Partials)>> {
        let found = refine_with_partials(
            &Chart::Procedural(*self),
            eval,
            point,
            start,
            |uv| self.normalized(uv),
            self.resolution(),
            None,
        )?;
        Ok(found.and_then(|(uv, reached, partials)| {
            (reached.distance(point) <= tolerance)
                .then_some(partials.map(|partials| (uv, partials)))
                .flatten()
        }))
    }

    /// The parameters of a model point within `tolerance`: refined from
    /// `seed`, else from the nearest starts of the seed grid.
    pub(crate) fn invert(
        &self,
        eval: &Eval<'_, '_>,
        point: Point3,
        seed: Option<[f64; 2]>,
        tolerance: f64,
    ) -> Measure<Option<[f64; 2]>> {
        Ok(self
            .invert_with_partials(eval, point, seed, tolerance)?
            .map(|(uv, _)| uv))
    }

    /// [`Self::invert`], also returning the surface partials at the converged point.
    pub(crate) fn invert_with_partials(
        &self,
        eval: &Eval<'_, '_>,
        point: Point3,
        seed: Option<[f64; 2]>,
        tolerance: f64,
    ) -> Measure<Option<([f64; 2], Partials)>> {
        if let Some(seed) = seed {
            if let Some(found) = self.refine_with_partials(eval, point, seed, tolerance)? {
                return Ok(Some(found));
            }
        }
        let chart = Chart::Procedural(*self);
        let mut starts = Vec::new();
        let mut span_hint: Option<(usize, usize)> = None;
        for i in 0..=self.seed_counts[0] {
            for j in 0..=self.seed_counts[1] {
                let uv = [(0, i), (1, j)].map(|(axis, index)| {
                    let [low, high] = self.seeds[axis];
                    let count = self.seed_counts[axis];
                    if count == 0 || index == 0 {
                        low
                    } else if index == count {
                        high
                    } else {
                        (low + (high - low) * f64::from(index) / f64::from(count)).clamp(low, high)
                    }
                });
                match chart.point_charging_partials_with_hint(eval, uv[0], uv[1], &mut span_hint) {
                    Ok(reached) => starts.push((reached.distance(point), uv)),
                    Err(failure) if skipped(&failure) => {}
                    Err(failure) => return Err(failure),
                }
            }
        }
        starts.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, start) in starts.into_iter().take(MAX_PROCEDURAL_INVERSION_STARTS) {
            if let Some(found) = self.refine_with_partials(eval, point, start, tolerance)? {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }
}

/// Gauss–Newton steps on `chart` from `start` toward the foot point of
/// `point`, each step's parameters passed through `normalize`, until a step
/// moves less than `resolution` on both axes or stops reducing the
/// distance. With `slack`, a step that does not reduce the distance stops
/// the refinement only where it raises the distance by more than `slack` or
/// moves the surface point no less than the step before it. The parameters
/// reached and their surface point; `None` when the chart has no value at
/// `start`.
pub(super) fn refine(
    chart: &Chart<'_>,
    eval: &Eval<'_, '_>,
    point: Point3,
    start: [f64; 2],
    normalize: impl Fn([f64; 2]) -> [f64; 2],
    resolution: [f64; 2],
    slack: Option<f64>,
) -> Measure<Option<([f64; 2], Point3)>> {
    Ok(
        refine_with_partials(chart, eval, point, start, normalize, resolution, slack)?
            .map(|(uv, reached, _)| (uv, reached)),
    )
}

pub(super) type RefinedSurfacePoint = ([f64; 2], Point3, Option<Partials>);

/// [`refine`], also returning the partials at the converged parameters when
/// they were evaluated there.
pub(super) fn refine_with_partials(
    chart: &Chart<'_>,
    eval: &Eval<'_, '_>,
    point: Point3,
    start: [f64; 2],
    normalize: impl Fn([f64; 2]) -> [f64; 2],
    resolution: [f64; 2],
    slack: Option<f64>,
) -> Measure<Option<RefinedSurfacePoint>> {
    let mut uv = normalize(start);
    let mut span_hint: Option<(usize, usize)> = None;
    let mut partials = match chart.partials_with_hint(eval, uv[0], uv[1], &mut span_hint) {
        Ok(partials) => partials,
        Err(failure) if skipped(&failure) => return Ok(None),
        Err(failure) => return Err(failure),
    };
    let mut distance = partials.point.distance(point);
    let mut previous = f64::INFINITY;
    let mut partials_valid = true;
    for _ in 0..MAX_PROCEDURAL_INVERSION_STEPS {
        let (Some(du), Some(dv)) = (
            FiniteVector3::new(partials.du),
            FiniteVector3::new(partials.dv),
        ) else {
            break;
        };
        let Some((step_u, step_v)) =
            cadmpeg_ir::math::solve::least_squares_step(du, dv, point.vector_from(partials.point))
        else {
            break;
        };
        let length = combine(&[(step_u.get(), partials.du), (step_v.get(), partials.dv)]).norm();
        let next = normalize([uv[0] + step_u.get(), uv[1] + step_v.get()]);
        let moved = [step_u.get().abs(), step_v.get().abs()];
        let small_move = moved[0] <= resolution[0] && moved[1] <= resolution[1];
        let mut next_distance = 0.0;
        let check_reject = |reached: Point3, next_dist: &mut f64| {
            let d = reached.distance(point);
            *next_dist = d;
            let rise = d - distance;
            match slack {
                None => rise > 0.0,
                Some(slack) => rise > slack || (rise >= 0.0 && length >= previous),
            }
        };
        if small_move && matches!(chart, Chart::Nurbs(_)) {
            let reached_point = match chart.point_charging_partials_with_hint(
                eval,
                next[0],
                next[1],
                &mut span_hint,
            ) {
                Ok(p) => p,
                Err(failure) if skipped(&failure) => break,
                Err(failure) => return Err(failure),
            };
            if check_reject(reached_point, &mut next_distance) {
                break;
            }
            uv = next;
            partials.point = reached_point;
            partials_valid = false;
            break;
        }
        let reached = match chart.partials_unless_with_hint(
            eval,
            next[0],
            next[1],
            &mut span_hint,
            |reached| check_reject(reached, &mut next_distance),
        ) {
            Ok(Some(reached)) => reached,
            Ok(None) => break,
            Err(failure) if skipped(&failure) => break,
            Err(failure) => return Err(failure),
        };
        uv = next;
        partials = reached;
        distance = next_distance;
        previous = length;
        if small_move {
            break;
        }
    }
    Ok(Some((
        uv,
        partials.point,
        partials_valid.then_some(partials),
    )))
}
