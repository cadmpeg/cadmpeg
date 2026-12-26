// SPDX-License-Identifier: Apache-2.0
//! Procedural carriers evaluated by the IR model-surface evaluator: point and
//! first partials at `(u, v)` in the construction's own coordinates, mapped
//! by the body placement.

use cadmpeg_ir::eval::foot::{surface_foot_with, FootAxis, FootMode, FootSearch, SurfaceFootJet};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::ParameterInterval;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};

use super::{Chart, Partials};
use crate::canonical::placement::Placement;
use crate::context::Eval;
use crate::failure::{Measure, MeasureFailure};
use crate::reason::UnavailableReason;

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

    fn axes(&self) -> [FootAxis; 2] {
        std::array::from_fn(|axis| {
            if let Some(period) = self.periods[axis] {
                let low = self.seeds[axis][0];
                ParameterInterval::new([low, low + period]).map_or(FootAxis::Free, FootAxis::Around)
            } else if let Some(bounds) = self.clamps[axis] {
                FootAxis::between(bounds)
            } else {
                FootAxis::Free
            }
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
        let found = refine(chart, eval, point, start, self.axes(), None)?;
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
/// `point` via the shared IR surface foot search.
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
    axes: [FootAxis; 2],
    slack: Option<f64>,
) -> Measure<Option<([f64; 2], Point3)>> {
    let mut cache = RefineCache::default();
    refine_with_cache(chart, eval, point, start, axes, slack, &mut cache)
}

pub(super) fn refine_with_cache(
    chart: &Chart<'_>,
    eval: &Eval<'_, '_>,
    point: Point3,
    start: [f64; 2],
    axes: [FootAxis; 2],
    slack: Option<f64>,
    cache: &mut RefineCache,
) -> Measure<Option<([f64; 2], Point3)>> {
    let (Some(seed_u), Some(seed_v)) = (FiniteReal::new(start[0]), FiniteReal::new(start[1]))
    else {
        return Ok(None);
    };
    let search = FootSearch {
        axes,
        steps: MAX_PROCEDURAL_INVERSION_STEPS,
        trials: 8,
        reach: 0.0,
    };
    let span_hint = &mut cache.span_hint;
    let patch = &mut cache.patch;
    let foot = surface_foot_with(
        &search,
        point,
        [seed_u, seed_v],
        FootMode::GaussNewton,
        slack.unwrap_or(0.0),
        |[u, v], _, accept_point| {
            let partials = match (chart, accept_point) {
                (Chart::Nurbs(nurbs), accept) => {
                    match nurbs.partials_with_patch(eval, u.get(), v.get(), span_hint, patch) {
                        Ok(partials) => {
                            let Some(fp) = FinitePoint3::new(partials.point) else {
                                return Ok(None);
                            };
                            if accept.is_some_and(|pred| !pred(fp)) {
                                return Ok(None);
                            }
                            partials
                        }
                        Err(failure) if skipped(&failure) => return Ok(None),
                        Err(failure) => return Err(failure),
                    }
                }
                (_, Some(accept)) => match chart.partials_unless_with_hint(
                    eval,
                    u.get(),
                    v.get(),
                    span_hint,
                    &mut |reached| FinitePoint3::new(reached).is_none_or(|fp| !accept(fp)),
                ) {
                    Ok(Some(partials)) => partials,
                    Ok(None) => return Ok(None),
                    Err(failure) if skipped(&failure) => return Ok(None),
                    Err(failure) => return Err(failure),
                },
                (_, None) => match chart.partials_with_hint(eval, u.get(), v.get(), span_hint) {
                    Ok(partials) => partials,
                    Err(failure) if skipped(&failure) => return Ok(None),
                    Err(failure) => return Err(failure),
                },
            };
            let Some(fp) = FinitePoint3::new(partials.point) else {
                return Ok(None);
            };
            let derivs = FiniteVector3::new(partials.du)
                .zip(FiniteVector3::new(partials.dv))
                .map(|(du, dv)| [du, dv]);
            Ok(Some(SurfaceFootJet {
                point: fp,
                partials: derivs,
                second: None,
            }))
        },
    )?;
    Ok(foot.map(|foot| (foot.parameters.map(FiniteReal::get), foot.point.get())))
}

#[cfg(test)]
mod tests {
    use super::refine;
    use crate::budget::PassAllowance;
    use crate::canonical::surface::{Chart, PlaneChart};
    use crate::context::Eval;
    use crate::owners::Owners;
    use crate::test_support::builders::{service_context, Builder};
    use cadmpeg_ir::eval::foot::FootAxis;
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
        let axes = [FootAxis::between([0.0, 1.0]); 2];
        let (uv_no_slack, pt_no_slack) = refine(&chart, &eval, target, [0.0, 0.5], axes, None)
            .unwrap()
            .unwrap();
        let (uv_slack, pt_slack) = refine(&chart, &eval, target, [0.0, 0.5], axes, Some(1.0e-9))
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
