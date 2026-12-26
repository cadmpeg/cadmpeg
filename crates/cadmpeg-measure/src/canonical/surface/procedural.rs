// SPDX-License-Identifier: Apache-2.0
//! Procedural carriers evaluated by the IR model-surface evaluator: point and
//! first partials at `(u, v)` in the construction's own coordinates, mapped
//! by the body placement.

use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::solve::fast_gauss_newton_step;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::units::FiniteVector3;

use super::{Chart, Partials};
use crate::canonical::placement::Placement;
use crate::context::Eval;
use crate::failure::{Measure, MeasureFailure};
use crate::reason::UnavailableReason;
use crate::tolerance::INVERSION_PARAMETER_RESOLUTION;

// resource-cap: MAX_PROCEDURAL_INVERSION_STEPS = 4
const MAX_PROCEDURAL_INVERSION_STEPS: usize = 24;

// resource-cap: MAX_PROCEDURAL_INVERSION_STARTS = 4
const MAX_PROCEDURAL_INVERSION_STARTS: usize = 4;

#[derive(Debug, Clone, Copy)]
pub(crate) struct ProceduralChart<'ir> {
    pub(crate) surface: &'ir SurfaceId,
    pub(crate) placement: Placement,
    pub(crate) periods: [Option<f64>; 2],
    pub(crate) seeds: [[f64; 2]; 2],
    pub(crate) seed_counts: [u32; 2],
    pub(crate) clamps: [Option<[f64; 2]>; 2],
    pub(crate) linear_v: bool,
}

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
        Ok(self.placement.partials(local.point, local.du, local.dv))
    }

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

    fn resolution(&self) -> [f64; 2] {
        std::array::from_fn(|axis| {
            let width = self.periods[axis].unwrap_or(self.seeds[axis][1] - self.seeds[axis][0]);
            INVERSION_PARAMETER_RESOLUTION * if width > 0.0 { width } else { 1.0 }
        })
    }

    fn refine_with_chart(
        &self,
        chart: &Chart<'_>,
        eval: &Eval<'_, '_>,
        point: Point3,
        start: [f64; 2],
        tolerance: f64,
    ) -> Measure<Option<[f64; 2]>> {
        let found = refine(
            chart,
            eval,
            point,
            start,
            |uv| self.normalized(uv),
            self.resolution(),
            None,
        )?;
        Ok(found.and_then(|(uv, reached)| (reached.distance(point) <= tolerance).then_some(uv)))
    }

    pub(crate) fn invert(
        &self,
        eval: &Eval<'_, '_>,
        point: Point3,
        seed: Option<[f64; 2]>,
        tolerance: f64,
    ) -> Measure<Option<[f64; 2]>> {
        let chart = Chart::Procedural(*self);
        if let Some(seed) = seed {
            if let Some(uv) = self.refine_with_chart(&chart, eval, point, seed, tolerance)? {
                return Ok(Some(uv));
            }
        }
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
                match chart.point_with_hint(eval, uv[0], uv[1], &mut span_hint) {
                    Ok(reached) => starts.push((reached.distance(point), uv)),
                    Err(failure) if skipped(&failure) => {}
                    Err(failure) => return Err(failure),
                }
            }
        }
        starts.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, start) in starts.into_iter().take(MAX_PROCEDURAL_INVERSION_STARTS) {
            if let Some(uv) = self.refine_with_chart(&chart, eval, point, start, tolerance)? {
                return Ok(Some(uv));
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
#[derive(Default)]
pub(super) struct RefineCache {
    pub(super) span_hint: Option<(usize, usize)>,
    pub(super) patch: Option<crate::canonical::column::LocalSurfacePatch>,
}

pub(super) fn refine(
    chart: &Chart<'_>,
    eval: &Eval<'_, '_>,
    point: Point3,
    start: [f64; 2],
    normalize: impl Fn([f64; 2]) -> [f64; 2],
    resolution: [f64; 2],
    slack: Option<f64>,
) -> Measure<Option<([f64; 2], Point3)>> {
    let mut cache = RefineCache::default();
    refine_with_cache(
        chart,
        eval,
        point,
        start,
        normalize,
        (resolution, slack),
        &mut cache,
    )
}

pub(super) fn refine_with_cache(
    chart: &Chart<'_>,
    eval: &Eval<'_, '_>,
    point: Point3,
    start: [f64; 2],
    normalize: impl Fn([f64; 2]) -> [f64; 2],
    (resolution, slack): ([f64; 2], Option<f64>),
    cache: &mut RefineCache,
) -> Measure<Option<([f64; 2], Point3)>> {
    let span_hint = &mut cache.span_hint;
    let patch = &mut cache.patch;
    let mut uv = normalize(start);
    let mut partials = match chart {
        Chart::Nurbs(nurbs) => {
            match nurbs.partials_with_patch(eval, uv[0], uv[1], span_hint, patch) {
                Ok(partials) => partials,
                Err(failure) if skipped(&failure) => return Ok(None),
                Err(failure) => return Err(failure),
            }
        }
        _ => match chart.partials_with_hint(eval, uv[0], uv[1], span_hint) {
            Ok(partials) => partials,
            Err(failure) if skipped(&failure) => return Ok(None),
            Err(failure) => return Err(failure),
        },
    };
    let mut distance = partials.point.distance(point);
    let mut previous = f64::INFINITY;
    for _ in 0..MAX_PROCEDURAL_INVERSION_STEPS {
        let (Some(du), Some(dv)) = (
            FiniteVector3::new(partials.du),
            FiniteVector3::new(partials.dv),
        ) else {
            break;
        };
        let Some((step_u, step_v)) =
            fast_gauss_newton_step(du, dv, point.vector_from(partials.point))
        else {
            break;
        };
        let su = step_u.get();
        let sv = step_v.get();
        let next = normalize([uv[0] + su, uv[1] + sv]);
        if next[0].to_bits() == uv[0].to_bits() && next[1].to_bits() == uv[1].to_bits() {
            break;
        }
        let small_move = su.abs() <= resolution[0] && sv.abs() <= resolution[1];
        let (d_u, d_v) = (partials.du, partials.dv);
        let step_length = |cached: &mut Option<f64>| {
            *cached.get_or_insert_with(|| {
                cadmpeg_ir::math::Vector3::new(
                    d_u.x * su + d_v.x * sv,
                    d_u.y * su + d_v.y * sv,
                    d_u.z * su + d_v.z * sv,
                )
                .norm()
            })
        };
        let mut cached_length: Option<f64> = None;
        let mut next_distance = 0.0;
        let mut check_reject = |reached: Point3| {
            if reached.is_finite() && point.is_finite() {
                let max_d = (reached.x - point.x)
                    .abs()
                    .max((reached.y - point.y).abs())
                    .max((reached.z - point.z).abs());
                let definitely_rejected = match slack {
                    None => max_d > distance,
                    Some(slack) => max_d - distance > slack,
                };
                if definitely_rejected {
                    return true;
                }
            }
            let d = reached.distance(point);
            next_distance = d;
            let rise = d - distance;
            match slack {
                None => rise > 0.0,
                Some(slack) => {
                    rise > slack || (rise >= 0.0 && step_length(&mut cached_length) >= previous)
                }
            }
        };
        if small_move && matches!(chart, Chart::Nurbs(_)) {
            let reached_point = match chart.point_with_hint(eval, next[0], next[1], span_hint) {
                Ok(p) => p,
                Err(failure) if skipped(&failure) => break,
                Err(failure) => return Err(failure),
            };
            if check_reject(reached_point) {
                break;
            }
            uv = next;
            partials.point = reached_point;
            break;
        }
        let reached = match chart {
            Chart::Nurbs(nurbs) => {
                match nurbs.partials_with_patch(eval, next[0], next[1], span_hint, patch) {
                    Ok(reached) => {
                        if check_reject(reached.point) {
                            break;
                        }
                        reached
                    }
                    Err(failure) if skipped(&failure) => break,
                    Err(failure) => return Err(failure),
                }
            }
            _ => match chart.partials_unless_with_hint(
                eval,
                next[0],
                next[1],
                span_hint,
                &mut check_reject,
            ) {
                Ok(Some(reached)) => reached,
                Ok(None) => break,
                Err(failure) if skipped(&failure) => break,
                Err(failure) => return Err(failure),
            },
        };
        uv = next;
        partials = reached;
        distance = next_distance;
        if small_move {
            break;
        }
        if slack.is_some() {
            previous = step_length(&mut cached_length);
        }
    }
    Ok(Some((uv, partials.point)))
}

#[cfg(test)]
mod tests {
    use super::refine;
    use crate::budget::PassAllowance;
    use crate::canonical::surface::{Chart, PlaneChart};
    use crate::context::Eval;
    use crate::owners::Owners;
    use crate::test_support::builders::{service_context, Builder};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::{BodyKind, Sense};

    #[test]
    fn refine_stops_immediately_when_normalized_step_clamps_to_boundary() {
        let mut builder = Builder::new();
        let floor = builder.plane([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        builder.face(&floor, Sense::Forward, &[], false);
        let ir = builder.finish(BodyKind::Sheet);
        let ctx = service_context();
        let owners = Owners::new(&ir);
        let pass = PassAllowance::new(1 << 16);
        let slice = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &slice,
        };
        let chart = Chart::Plane(PlaneChart {
            origin: Point3::new(0.0, 0.0, 0.0),
            eu: Vector3::new(1.0, 0.0, 0.0),
            ev: Vector3::new(0.0, 1.0, 0.0),
            h: 1.0,
        });
        let target = Point3::new(-5.0, 0.5, 1.0);
        let clamp = |[u, v]: [f64; 2]| [u.clamp(0.0, 1.0), v.clamp(0.0, 1.0)];
        let (uv_no_slack, pt_no_slack) =
            refine(&chart, &eval, target, [0.0, 0.5], clamp, [1.0e-12; 2], None)
                .unwrap()
                .unwrap();
        let (uv_slack, pt_slack) = refine(
            &chart,
            &eval,
            target,
            [0.0, 0.5],
            clamp,
            [1.0e-12; 2],
            Some(1.0e-9),
        )
        .unwrap()
        .unwrap();
        assert_eq!(uv_no_slack[0].to_bits(), 0.0_f64.to_bits());
        assert_eq!(uv_no_slack[1].to_bits(), 0.5_f64.to_bits());
        assert_eq!(pt_no_slack.x.to_bits(), 0.0_f64.to_bits());
        assert_eq!(uv_slack[0].to_bits(), 0.0_f64.to_bits());
        assert_eq!(uv_slack[1].to_bits(), 0.5_f64.to_bits());
        assert_eq!(pt_slack.y.to_bits(), 0.5_f64.to_bits());
    }
}
