// SPDX-License-Identifier: Apache-2.0
//! Procedural carriers evaluated by the IR model-surface evaluator: point and
//! first partials at `(u, v)` in the construction's own coordinates, mapped
//! by the body placement.

use std::sync::{Arc, OnceLock};

use cadmpeg_ir::eval::foot::{
    definitely_farther, nearest_starts, surface_foot, FastNormFootJet, FootAxis, FootJet,
    FootSearch, NoisyFootJet,
};
use cadmpeg_ir::eval::swept::SweptSurface;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};

use super::{Chart, Partials};
use crate::cached_values::Placement;
use crate::canonical::column::{nurbs_curve_point_and_tangent_cached, CurveSpanCache};
use crate::context::Eval;
use crate::failure::{Measure, MeasureFailure};
use crate::reason::UnavailableReason;

// resource-cap: MAX_PROCEDURAL_INVERSION_STEPS = 4
const MAX_PROCEDURAL_INVERSION_STEPS: usize = 24;

const PROCEDURAL_INVERSION_TRIALS: usize = 8;

// resource-cap: MAX_PROCEDURAL_INVERSION_STARTS = 4
const MAX_PROCEDURAL_INVERSION_STARTS: usize = 4;

#[derive(Debug, Clone, Copy)]
pub(crate) struct DirectrixMap {
    pub(crate) carrier_start: f64,
    pub(crate) directrix_start: f64,
    pub(crate) derivative: f64,
    pub(crate) reversed: bool,
}

impl DirectrixMap {
    pub(crate) fn subset(offset: f64, reversed: bool) -> Self {
        Self {
            carrier_start: 0.0,
            directrix_start: if reversed { -offset } else { offset },
            derivative: 1.0,
            reversed,
        }
    }

    pub(crate) fn compose_subset(self, offset: f64, reversed: bool) -> Option<Self> {
        let directrix_start = if self.reversed == reversed {
            self.directrix_start + offset
        } else {
            self.directrix_start - offset
        };
        directrix_start.is_finite().then_some(Self {
            directrix_start,
            reversed: self.reversed != reversed,
            ..self
        })
    }

    fn apply(self, u: f64) -> Option<f64> {
        let raw = (u - self.carrier_start).mul_add(self.derivative, self.directrix_start);
        let t = if self.reversed { -raw } else { raw };
        t.is_finite().then_some(t)
    }

    fn slope(self) -> f64 {
        if self.reversed {
            -self.derivative
        } else {
            self.derivative
        }
    }
}

#[derive(Debug)]
pub(crate) struct Sweep<'ir> {
    pub(crate) directrix: &'ir NurbsCurve,
    spans: OnceLock<CurveSpanCache>,
    pub(crate) rate: Vector3,
    pub(crate) map: Option<DirectrixMap>,
}

impl<'ir> Sweep<'ir> {
    pub(crate) fn new(
        directrix: &'ir NurbsCurve,
        direction: Vector3,
        placement: Placement,
        map: Option<DirectrixMap>,
    ) -> Option<Self> {
        let rate = FiniteVector3::new(placement.vector(direction))?.get();
        Some(Self {
            directrix,
            spans: OnceLock::new(),
            rate,
            map,
        })
    }

    fn spans(&self) -> &CurveSpanCache {
        self.spans
            .get_or_init(|| CurveSpanCache::for_nurbs(self.directrix))
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ProceduralChart<'ir> {
    pub(crate) surface: &'ir SurfaceId,
    pub(crate) placement: Placement,
    pub(crate) periods: [Option<f64>; 2],
    pub(crate) seeds: [[f64; 2]; 2],
    pub(crate) seed_counts: [u32; 2],
    pub(crate) clamps: [Option<[f64; 2]>; 2],
    pub(crate) linear_v: bool,
    pub(crate) sweep: Option<Arc<Sweep<'ir>>>,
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
    pub(crate) fn swept(&self, eval: &Eval<'_, '_>, u: f64, v: f64) -> Measure<Option<Partials>> {
        let Some(sweep) = &self.sweep else {
            return Ok(None);
        };
        if !u.is_finite() || !v.is_finite() {
            return Ok(None);
        }
        if let Some([low, high]) = self.clamps[0] {
            if u < low || u > high {
                return Ok(None);
            }
        }
        let t = match sweep.map {
            Some(map) => {
                let Some(t) = map.apply(u) else {
                    return Ok(None);
                };
                t
            }
            None => u,
        };
        let mut local = None;
        let Some((p, mut du)) = nurbs_curve_point_and_tangent_cached(
            eval,
            sweep.directrix,
            t,
            &self.placement,
            sweep.spans(),
            &mut local,
        )?
        else {
            return Ok(None);
        };
        if let Some(map) = sweep.map {
            let slope = map.slope();
            du = Vector3::new(du.x * slope, du.y * slope, du.z * slope);
            if !(du.x.is_finite() && du.y.is_finite() && du.z.is_finite()) {
                return Ok(None);
            }
        }
        let rate = sweep.rate;
        let point = if v == 0.0 {
            p
        } else {
            Point3::new(p.x + v * rate.x, p.y + v * rate.y, p.z + v * rate.z)
        };
        if !(point.x.is_finite() && point.y.is_finite() && point.z.is_finite()) {
            return Ok(None);
        }
        Ok(Some(Partials {
            point,
            du,
            dv: rate,
        }))
    }

    pub(crate) fn partials(&self, eval: &Eval<'_, '_>, u: f64, v: f64) -> Measure<Partials> {
        if let Some(found) = self.swept(eval, u, v)? {
            eval.charge(1)?;
            return Ok(found);
        }
        self.by_id(eval, u, v)
    }

    fn by_id(&self, eval: &Eval<'_, '_>, u: f64, v: f64) -> Measure<Partials> {
        eval.charge(1)?;
        super::eval_placed_partials(eval, &self.placement, |admission| {
            cadmpeg_ir::eval::model_surface_partials_by_id(
                admission,
                eval.index,
                self.surface,
                u,
                v,
            )
        })
    }

    fn axes(&self) -> [FootAxis; 2] {
        std::array::from_fn(|axis| {
            if let Some(period) = self.periods[axis] {
                let low = self.seeds[axis][0];
                FootAxis::around([low, low + period])
            } else {
                self.clamps[axis].map_or(FootAxis::Free, FootAxis::between)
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
        let mut cache = RefineCache::default();
        let found = refine(chart, eval, point, start, self.axes(), 0.0, &mut cache)?;
        Ok(found.and_then(|(uv, reached)| (reached.distance(point) <= tolerance).then_some(uv)))
    }

    pub(crate) fn invert(
        &self,
        eval: &Eval<'_, '_>,
        point: Point3,
        seed: Option<[f64; 2]>,
        tolerance: f64,
    ) -> Measure<Option<[f64; 2]>> {
        let chart = Chart::Procedural(self.clone());
        if let Some(seed) = seed {
            if let Some(uv) = self.refine_with_chart(&chart, eval, point, seed, tolerance)? {
                return Ok(Some(uv));
            }
        }
        let swept = SweptSurface::of(eval.index, self.surface);
        if let Some((swept, local)) = swept.zip(self.placement.inverse_point(point)) {
            let start = eval.work.evaluate(eval.ctx, |admission| {
                swept.seed(admission, eval.index, self.surface, local)
            })?;
            if let Some(start) = start {
                if let Some(uv) = self.refine_with_chart(&chart, eval, point, start, tolerance)? {
                    return Ok(Some(uv));
                }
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
        for start in nearest_starts(starts, MAX_PROCEDURAL_INVERSION_STARTS) {
            if let Some(uv) = self.refine_with_chart(&chart, eval, point, start, tolerance)? {
                return Ok(Some(uv));
            }
        }
        Ok(None)
    }
}

#[derive(Default)]
pub(super) struct RefineCache<'a> {
    pub(super) span_hint: Option<(usize, usize)>,
    pub(super) patch: Option<Box<crate::canonical::column::LocalSurfacePatch<'a>>>,
    pub(super) ir_patch: Option<Box<cadmpeg_ir::eval::NurbsSurfaceSpanPatch<'a>>>,
}

/// The foot of `point` on `chart` from `start`, whose points are exact to
/// `noise`: its parameters and its surface point. `None` when the chart has no
/// value at `start`.
pub(super) fn refine<'a>(
    chart: &Chart<'a>,
    eval: &Eval<'_, '_>,
    point: Point3,
    start: [f64; 2],
    axes: [FootAxis; 2],
    noise: f64,
    cache: &mut RefineCache<'a>,
) -> Measure<Option<([f64; 2], Point3)>> {
    if let Chart::Nurbs(nurbs) = chart {
        return refine_nurbs(nurbs, eval, point, start, axes, noise, cache);
    }
    let RefineCache { span_hint, .. } = cache;
    let [Some(u), Some(v)] = start.map(FiniteReal::new) else {
        return Ok(None);
    };
    let search = FootSearch {
        axes,
        steps: MAX_PROCEDURAL_INVERSION_STEPS,
        trials: PROCEDURAL_INVERSION_TRIALS,
        reach: 0.0,
    };
    let mut eval_first = |[u, v]: [FiniteReal; 2], limit: f64| -> Measure<Option<FootJet<2>>> {
        let (u, v) = (u.get(), v.get());
        let found = chart.partials_unless_with_hint(eval, u, v, span_hint, |reached| {
            definitely_farther(reached, point, limit)
        });
        let partials = match found {
            Ok(Some(partials)) => partials,
            Ok(None) => return Ok(None),
            Err(failure) if skipped(&failure) => return Ok(None),
            Err(failure) => return Err(failure),
        };
        Ok(FinitePoint3::new(partials.point).map(|point| FootJet {
            partials: FiniteVector3::new(partials.du)
                .zip(FiniteVector3::new(partials.dv))
                .map(|(du, dv)| [du, dv]),
            ..FootJet::new(point)
        }))
    };
    let foot = if noise == 0.0 {
        surface_foot(&search, point, [u, v], eval_first)?
    } else {
        surface_foot(&search, point, [u, v], |uv, limit| {
            Ok::<_, MeasureFailure>(eval_first(uv, limit)?.map(|first| NoisyFootJet {
                point: first.point,
                partials: first.partials,
                noise,
            }))
        })?
    };
    Ok(foot.map(|foot| (foot.parameters.map(FiniteReal::get), foot.point.get())))
}

fn refine_nurbs<'a>(
    nurbs: &super::NurbsChart<'a>,
    eval: &Eval<'_, '_>,
    point: Point3,
    start: [f64; 2],
    axes: [FootAxis; 2],
    noise: f64,
    cache: &mut RefineCache<'a>,
) -> Measure<Option<([f64; 2], Point3)>> {
    let RefineCache {
        span_hint, patch, ..
    } = cache;
    let [Some(u), Some(v)] = start.map(FiniteReal::new) else {
        return Ok(None);
    };
    let search = FootSearch {
        axes,
        steps: MAX_PROCEDURAL_INVERSION_STEPS,
        trials: PROCEDURAL_INVERSION_TRIALS,
        reach: 0.0,
    };
    let mut failure_slot: Option<MeasureFailure> = None;
    let direct_eval = nurbs.evaluation.is_none();
    let has_period = nurbs.periods[0].is_some() || nurbs.periods[1].is_some();
    let foot = if noise == 0.0 {
        let found = surface_foot(&search, point, [u, v], |[u, v], _| {
            let res = if direct_eval {
                let uv = if has_period {
                    std::array::from_fn(|axis| {
                        let [low, high] = nurbs.domain[axis];
                        let val = if axis == 0 { u.get() } else { v.get() };
                        match nurbs.periods[axis] {
                            Some(period) if val < low || val > high => {
                                low + (val - low).rem_euclid(period)
                            }
                            _ => val,
                        }
                    })
                } else {
                    [u.get(), v.get()]
                };
                match crate::canonical::column::nurbs_surface_partials_fast_in_domain_patched(
                    eval,
                    nurbs.surface,
                    uv,
                    nurbs.domain,
                    &nurbs.placement,
                    span_hint,
                    patch,
                ) {
                    Ok(Some(partials)) => Ok(partials),
                    Ok(None) => nurbs.evaluated_partials(eval, uv[0], uv[1]),
                    Err(failure) => Err(failure),
                }
            } else {
                nurbs.partials_with_patch(eval, u.get(), v.get(), span_hint, patch)
            };
            let partials = match res {
                Ok(partials) => partials,
                Err(failure) if skipped(&failure) => return Ok(None),
                Err(failure) => {
                    failure_slot = Some(failure);
                    return Err(());
                }
            };
            Ok(FinitePoint3::new(partials.point).map(|point| {
                FastNormFootJet(FootJet {
                    partials: FiniteVector3::new(partials.du)
                        .zip(FiniteVector3::new(partials.dv))
                        .map(|(du, dv)| [du, dv]),
                    ..FootJet::new(point)
                })
            }))
        });
        match found {
            Ok(foot) => foot,
            Err(()) => {
                if let Some(failure) = failure_slot {
                    return Err(failure);
                }
                None
            }
        }
    } else {
        let found = surface_foot(&search, point, [u, v], |[u, v], _| {
            let partials = match nurbs.partials_with_patch(eval, u.get(), v.get(), span_hint, patch)
            {
                Ok(partials) => partials,
                Err(failure) if skipped(&failure) => return Ok(None),
                Err(failure) => {
                    failure_slot = Some(failure);
                    return Err(());
                }
            };
            Ok::<_, ()>(FinitePoint3::new(partials.point).map(|point| {
                NoisyFootJet {
                    point,
                    partials: FiniteVector3::new(partials.du)
                        .zip(FiniteVector3::new(partials.dv))
                        .map(|(du, dv)| [du, dv]),
                    noise,
                }
            }))
        });
        match found {
            Ok(foot) => foot,
            Err(()) => {
                if let Some(failure) = failure_slot {
                    return Err(failure);
                }
                None
            }
        }
    };
    Ok(foot.map(|foot| (foot.parameters.map(FiniteReal::get), foot.point.get())))
}

#[cfg(test)]
mod tests {
    use super::{refine, RefineCache};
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
        for noise in [0.0, 1.0e-9] {
            let mut cache = RefineCache::default();
            let (uv, reached) = refine(&chart, &eval, target, [0.0, 0.5], axes, noise, &mut cache)
                .unwrap()
                .unwrap();
            assert_eq!(uv, [0.0, 0.5]);
            assert_eq!((reached.x, reached.y), (0.0, 0.5));
        }
    }
}
