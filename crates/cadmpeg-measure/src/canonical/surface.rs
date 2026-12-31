// SPDX-License-Identifier: Apache-2.0
//! Model-space charts of surface carriers.
//!
//! Each analytic chart reproduces the evaluator's parameterization of its
//! carrier with the frame mapped by the composed placement's rotation
//! `Q = L/s`. Frames are explicit triples; handedness is not assumed, so a
//! reflecting placement keeps the chart and reverses the carrier normal
//! `S_u × S_v`. NURBS and procedural charts evaluate their carriers in local
//! coordinates and map points and partials by the composed placement.

use cadmpeg_ir::eval::foot::{surface_foot, FastNormFootJet, FootAxis, FootJet, FootSearch};
use cadmpeg_ir::geometry::nurbs::nurbs_domain_knots;
use cadmpeg_ir::geometry::nurbs::sides::{side_extent, side_gap};
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};

use super::column::{span_basis_table, SpanBasis};
use crate::cached_values::Placement;
use crate::context::Eval;
use crate::failure::{Measure, MeasureFailure};
use crate::geom::{combine, offset, Aabb};
use crate::reason::UnavailableReason;
use crate::tolerance::NURBS_SEAM_RATIO;
use canal::CanalChart;
use procedural::ProceduralChart;

pub(crate) mod canal;
pub(crate) mod procedural;

// resource-cap: MAX_INVERSION_REFINEMENT_STEPS = 4
const MAX_INVERSION_REFINEMENT_STEPS: usize = 16;
const INVERSION_TRIALS: usize = 8;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Partials {
    pub(crate) point: Point3,
    pub(crate) du: Vector3,
    pub(crate) dv: Vector3,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct SecondPartials {
    pub(crate) first: Partials,
    pub(crate) second: [Vector3; 3],
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PlaneChart {
    pub(crate) origin: Point3,
    pub(crate) eu: Vector3,
    pub(crate) ev: Vector3,
    pub(crate) h: f64,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct CylinderChart {
    pub(crate) origin: Point3,
    pub(crate) e1: Vector3,
    pub(crate) e2: Vector3,
    pub(crate) axis: Vector3,
    pub(crate) radius: f64,
    pub(crate) h: f64,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ConeChart {
    pub(crate) origin: Point3,
    pub(crate) e1: Vector3,
    pub(crate) e2: Vector3,
    pub(crate) axis: Vector3,
    pub(crate) rho0: f64,
    pub(crate) tau: f64,
    pub(crate) ratio: f64,
    pub(crate) h: f64,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct SphereChart {
    pub(crate) center: Point3,
    pub(crate) e1: Vector3,
    pub(crate) e2: Vector3,
    pub(crate) axis: Vector3,
    pub(crate) radius: f64,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct TorusChart {
    pub(crate) center: Point3,
    pub(crate) e1: Vector3,
    pub(crate) e2: Vector3,
    pub(crate) axis: Vector3,
    pub(crate) major: f64,
    pub(crate) minor: f64,
    pub(crate) sheet: Option<bool>,
    pub(crate) reversed: bool,
    pub(crate) horn: bool,
}

impl TorusChart {
    pub(crate) fn is_horn_within(&self, tolerance: f64) -> bool {
        self.sheet_domain().is_none() && (self.major - self.minor.abs()).abs() <= tolerance
    }

    pub(crate) fn standard(&self, u: f64, v: f64) -> (f64, f64) {
        if self.reversed {
            (u + std::f64::consts::PI, std::f64::consts::PI - v)
        } else {
            (u, v)
        }
    }

    fn source(&self, [u, v]: [f64; 2]) -> [f64; 2] {
        use std::f64::consts::{PI, TAU};
        if !self.reversed {
            return [u, v];
        }
        let u = u - PI;
        let u = if u <= -PI { u + TAU } else { u };
        let v = PI - v;
        let v = if self.standard_sheet_domain().is_none() && v > PI {
            v - TAU
        } else {
            v
        };
        [u, v]
    }

    pub(crate) fn sheet_domain(&self) -> Option<[f64; 2]> {
        self.standard_sheet_domain().map(|[low, high]| {
            if self.reversed {
                [std::f64::consts::PI - high, std::f64::consts::PI - low]
            } else {
                [low, high]
            }
        })
    }

    fn standard_sheet_domain(&self) -> Option<[f64; 2]> {
        if self.minor.abs() <= self.major {
            return None;
        }
        let angle = (-self.major / self.minor).acos();
        self.sheet.map(|outer| {
            if outer == (self.minor > 0.0) {
                [-angle, angle]
            } else {
                [angle, std::f64::consts::TAU - angle]
            }
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Axis {
    pub(crate) origin: Point3,
    pub(crate) direction: Vector3,
    pub(crate) h: f64,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct NurbsChart<'ir> {
    pub(crate) surface: &'ir NurbsSurface,
    pub(crate) placement: Placement,
    pub(crate) evaluation: Option<&'ir SurfaceId>,
    pub(crate) offset_reach: f64,
    pub(crate) column_offset: Option<f64>,
    collapsed_v: [Option<Point3>; 2],
    pub(crate) domain: [[f64; 2]; 2],
    pub(crate) periods: [Option<f64>; 2],
    seam_gap: [Option<f64>; 2],
    pub(crate) control_hull: Option<Aabb>,
}

#[derive(Debug, Default)]
pub(crate) struct FaceSpanBases {
    u: std::sync::OnceLock<Option<Vec<Option<SpanBasis>>>>,
    v: std::sync::OnceLock<Option<Vec<Option<SpanBasis>>>>,
}

impl FaceSpanBases {
    pub(crate) fn get(&self, chart: &Chart<'_>, along_u: bool) -> Option<&[Option<SpanBasis>]> {
        let cell = if along_u { &self.u } else { &self.v };
        cell.get_or_init(|| chart.span_bases(along_u)).as_deref()
    }
}

#[derive(Debug, Clone)]
pub(crate) enum Chart<'ir> {
    Plane(PlaneChart),
    Cylinder(CylinderChart),
    Cone(ConeChart),
    Sphere(SphereChart),
    Torus(TorusChart),
    Nurbs(NurbsChart<'ir>),
    Procedural(ProceduralChart<'ir>),
    Canal(std::sync::Arc<CanalChart<'ir>>),
}

fn no_value(message: &str) -> MeasureFailure {
    MeasureFailure::unavailable(
        UnavailableReason::EvaluationNoValue,
        None,
        message.to_owned(),
    )
}

pub(super) fn eval_placed_partials<R>(
    eval: &Eval<'_, '_>,
    placement: &Placement,
    run: impl for<'slice> FnOnce(
        cadmpeg_ir::eval::admission::EvaluationAdmission<'slice, 'slice>,
    ) -> Result<
        cadmpeg_ir::eval::SurfacePartials<FinitePoint3, FiniteVector3>,
        cadmpeg_ir::eval::EvaluationFailure<R>,
    >,
) -> Measure<Partials> {
    let local = eval.work.evaluate(eval.ctx, run)?;
    Ok(placement.partials(local.point, local.du, local.dv))
}

impl<'ir> NurbsChart<'ir> {
    pub(crate) fn new(surface: &'ir NurbsSurface, placement: Placement) -> Option<Self> {
        let domain = |degree, knots: &[f64], count| {
            nurbs_domain_knots(degree, knots, count).filter(|[low, high]| high > low)
        };
        let u = domain(surface.u_degree(), surface.u_knots(), surface.u_count())?;
        let v = domain(surface.v_degree(), surface.v_knots(), surface.v_count())?;
        let mut chart = Self {
            surface,
            placement,
            evaluation: None,
            offset_reach: 0.0,
            column_offset: None,
            collapsed_v: [None; 2],
            domain: [u, v],
            periods: surface.parameter_periods(),
            seam_gap: [None; 2],
            control_hull: None,
        };
        chart.collapsed_v = chart.collapsed_v_sides(0.0);
        let base_hull = chart.compute_control_hull();
        let size = base_hull
            .as_ref()
            .map_or(0.0, |hull| hull.min_point().distance(hull.max_point()));
        chart.control_hull = base_hull.ok();
        for axis in 0..2 {
            if chart.clamped(axis) {
                let last = chart.counts()[axis] - 1;
                let gap = side_gap(chart.side(axis, 0), chart.side(axis, last));
                chart.seam_gap[axis] = gap;
                if chart.periods[axis].is_none()
                    && gap.is_some_and(|gap| gap <= NURBS_SEAM_RATIO * size)
                {
                    let [low, high] = chart.domain[axis];
                    chart.periods[axis] = Some(high - low);
                }
            }
        }
        Some(chart)
    }

    pub(crate) fn detect_seams(&mut self, eval: &Eval<'_, '_>) -> Measure<()> {
        let size = self
            .control_hull
            .as_ref()
            .map_or(0.0, |hull| hull.min_point().distance(hull.max_point()));
        for axis in 0..2 {
            if self.seam_gap[axis].is_some() || self.clamped(axis) {
                continue;
            }
            let fixed = if axis == 0 {
                cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis::U
            } else {
                cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis::V
            };
            let end = |at: f64| {
                eval.charge(1)?;
                let curve = eval.work.evaluate(eval.ctx, |admission| {
                    cadmpeg_ir::eval::nurbs_surface_isocurve(admission, self.surface, fixed, at)
                        .map_err(cadmpeg_ir::eval::EvaluationFailure::<Point3>::ResourceLimit)?
                        .ok_or(cadmpeg_ir::eval::EvaluationFailure::NoValue)
                });
                if eval.work.exhausted() {
                    Err(eval.work.exhaustion())
                } else {
                    curve
                }
            };
            let [low, high] = self.domain[axis];
            let ends = end(low).and_then(|first| Ok((first, end(high)?)));
            let (first, last) = match ends {
                Ok(ends) => ends,
                Err(MeasureFailure::Unavailable {
                    reason: UnavailableReason::EvaluationNoValue,
                    ..
                }) => continue,
                Err(failure) => return Err(failure),
            };
            let placement = self.placement;
            let gap = side_gap(
                first
                    .weighted_poles()
                    .map(|(point, weight)| (placement.point(point), weight)),
                last.weighted_poles()
                    .map(|(point, weight)| (placement.point(point), weight)),
            );
            self.seam_gap[axis] = gap;
            if self.periods[axis].is_none() && gap.is_some_and(|gap| gap <= NURBS_SEAM_RATIO * size)
            {
                self.periods[axis] = Some(high - low);
            }
        }
        Ok(())
    }

    pub(crate) fn closed_domain(&self, tolerance: f64) -> bool {
        (0..2).all(|axis| {
            self.periods[axis].is_some()
                || self.seam_gap[axis].is_some_and(|gap| gap <= tolerance)
                || self.clamped(axis)
                    && self.collapsed(axis, 0, tolerance)
                    && self.collapsed(axis, self.counts()[axis] - 1, tolerance)
        })
    }

    fn counts(&self) -> [usize; 2] {
        [self.surface.u_count(), self.surface.v_count()]
    }

    fn clamped(&self, axis: usize) -> bool {
        let degrees = [self.surface.u_degree(), self.surface.v_degree()];
        let knots = [
            self.surface.u_knots().as_slice(),
            self.surface.v_knots().as_slice(),
        ];
        let Ok(degree) = usize::try_from(degrees[axis]) else {
            return false;
        };
        let [low, high] = self.domain[axis];
        knots[axis]
            .get(..=degree)
            .is_some_and(|head| head.iter().all(|knot| *knot == low))
            && knots[axis]
                .get(self.counts()[axis]..)
                .is_some_and(|tail| tail.iter().all(|knot| *knot == high))
    }

    fn side(&self, axis: usize, side: usize) -> impl Iterator<Item = (Point3, f64)> + '_ {
        (0..self.counts()[1 - axis]).filter_map(move |index| {
            let [u, v] = if axis == 0 {
                [side, index]
            } else {
                [index, side]
            };
            let weight = self
                .surface
                .weight(u, v)
                .map_or(1.0, cadmpeg_ir::scalar::NonZeroReal::get);
            Some((self.placement.point(self.surface.pole(u, v)?.get()), weight))
        })
    }

    fn collapsed(&self, axis: usize, side: usize, tolerance: f64) -> bool {
        side_extent(self.side(axis, side).map(|(point, _)| point))
            .is_some_and(|extent| extent <= tolerance)
    }

    fn collapsed_v_sides(&self, tolerance: f64) -> [Option<Point3>; 2] {
        let last = self.counts()[1] - 1;
        let [first, second] = [0, last].map(|side| {
            self.side(1, side)
                .next()
                .filter(|_| self.collapsed(1, side, tolerance))
                .map(|(point, _)| point)
        });
        [first, second.filter(|_| second != first)]
    }

    fn in_domain(&self, uv: [f64; 2]) -> [f64; 2] {
        std::array::from_fn(|axis| {
            let [low, high] = self.domain[axis];
            match self.periods[axis] {
                Some(period) if uv[axis] < low || uv[axis] > high => {
                    low + (uv[axis] - low).rem_euclid(period)
                }
                _ => uv[axis],
            }
        })
    }

    #[inline]
    fn eval_in_domain<T>(
        &self,
        eval: &Eval<'_, '_>,
        u: f64,
        v: f64,
        fast: impl FnOnce([f64; 2]) -> Measure<Option<T>>,
        project: impl FnOnce(Partials) -> T,
    ) -> Measure<T> {
        let uv = self.in_domain([u, v]);
        if self.evaluation.is_none() {
            if let Some(value) = fast(uv)? {
                return Ok(value);
            }
        }
        Ok(project(self.evaluated_partials(eval, uv[0], uv[1])?))
    }

    fn partials_with_hint(
        &self,
        eval: &Eval<'_, '_>,
        u: f64,
        v: f64,
        span_hint: &mut Option<(usize, usize)>,
    ) -> Measure<Partials> {
        self.eval_in_domain(
            eval,
            u,
            v,
            |uv| {
                super::column::nurbs_surface_fast_in_domain_with_hint::<
                    super::column::PartialsContraction,
                >(
                    eval,
                    self.surface,
                    uv,
                    self.domain,
                    &self.placement,
                    span_hint,
                )
            },
            |p| p,
        )
    }

    #[inline]
    pub(super) fn partials_with_patch(
        &self,
        eval: &Eval<'_, '_>,
        u: f64,
        v: f64,
        span_hint: &mut Option<(usize, usize)>,
        patch: &mut Option<Box<super::column::LocalSurfacePatch<'ir>>>,
    ) -> Measure<Partials> {
        self.eval_in_domain(
            eval,
            u,
            v,
            |uv| {
                super::column::nurbs_surface_partials_fast_in_domain_patched(
                    eval,
                    self.surface,
                    uv,
                    self.domain,
                    &self.placement,
                    span_hint,
                    patch,
                )
            },
            |p| p,
        )
    }

    pub(super) fn evaluated_partials(
        &self,
        eval: &Eval<'_, '_>,
        u: f64,
        v: f64,
    ) -> Measure<Partials> {
        eval_placed_partials(eval, &self.placement, |admission| match self.evaluation {
            Some(surface) => {
                cadmpeg_ir::eval::model_surface_partials_by_id(admission, eval.index, surface, u, v)
            }
            None => cadmpeg_ir::eval::nurbs_surface_partials(admission, self.surface, u, v, None),
        })
    }

    fn point_with_hint(
        &self,
        eval: &Eval<'_, '_>,
        u: f64,
        v: f64,
        span_hint: &mut Option<(usize, usize)>,
    ) -> Measure<Point3> {
        self.eval_in_domain(
            eval,
            u,
            v,
            |uv| {
                super::column::nurbs_surface_fast_in_domain_with_hint::<
                    super::column::PointContraction,
                >(
                    eval,
                    self.surface,
                    uv,
                    self.domain,
                    &self.placement,
                    span_hint,
                )
            },
            |p| p.point,
        )
    }

    fn second_partials(
        &self,
        eval: &Eval<'_, '_>,
        u: f64,
        v: f64,
    ) -> Measure<Option<SecondPartials>> {
        let mut span_hint = None;
        let mut patch = None;
        let mut ir_patch = None;
        self.second_partials_with_patch(eval, u, v, &mut span_hint, &mut patch, &mut ir_patch)
    }

    fn second_partials_with_patch(
        &self,
        eval: &Eval<'_, '_>,
        u: f64,
        v: f64,
        span_hint: &mut Option<(usize, usize)>,
        patch: &mut Option<Box<super::column::LocalSurfacePatch<'ir>>>,
        ir_patch: &mut Option<Box<cadmpeg_ir::eval::NurbsSurfaceSpanPatch<'ir>>>,
    ) -> Measure<Option<SecondPartials>> {
        if self.evaluation.is_some() {
            return Ok(None);
        }
        let [u, v] = self.in_domain([u, v]);
        if let Some(fast) = super::column::nurbs_surface_second_partials_fast(
            eval,
            self.surface,
            u,
            v,
            &self.placement,
        )? {
            return Ok(Some(fast));
        }
        if let Some(fast) = super::column::nurbs_surface_second_partials_from_patch(
            eval,
            self.surface,
            u,
            v,
            &self.placement,
            span_hint,
            patch,
        )? {
            return Ok(Some(fast));
        }
        let patch = match ir_patch {
            Some(existing) if existing.matches_surface(self.surface) => existing.as_mut(),
            slot => slot
                .insert(Box::new(cadmpeg_ir::eval::NurbsSurfaceSpanPatch::new(
                    self.surface,
                )))
                .as_mut(),
        };
        let mut no_hint = None;
        let local = eval.work.evaluate(eval.ctx, |admission| {
            patch.second_partials(admission, u, v, &mut no_hint)
        })?;
        let placement = &self.placement;
        Ok(Some(SecondPartials {
            first: placement.partials(local.point, local.du, local.dv),
            second: [local.duu, local.duv, local.dvv].map(|vector| placement.vector(vector.get())),
        }))
    }

    fn foot(
        &self,
        eval: &Eval<'_, '_>,
        point: Point3,
        seed: [f64; 2],
        span_hint: &mut Option<(usize, usize)>,
    ) -> Measure<Option<([f64; 2], Partials, f64)>> {
        let [Some(u), Some(v)] = seed.map(FiniteReal::new) else {
            return Ok(None);
        };
        let search = FootSearch {
            axes: [0, 1].map(|axis| match self.periods[axis] {
                Some(_) => FootAxis::Free,
                None => FootAxis::between(self.domain[axis]),
            }),
            steps: MAX_INVERSION_REFINEMENT_STEPS,
            trials: INVERSION_TRIALS,
            reach: 0.0,
        };
        let direct_poly_linear = matches!(
            self.surface.pole_grid(),
            cadmpeg_ir::geometry::nurbs::NurbsPoleGrid::Polynomial { .. }
        ) && ((self.surface.u_degree() == 1
            && self.surface.v_degree() == 1)
            || (self.surface.v_degree() == 1
                && self.surface.v_count() == 2
                && self.surface.u_count()
                    == usize::try_from(self.surface.u_degree()).unwrap_or(0) + 1));
        let mut patch: Option<Box<super::column::LocalSurfacePatch<'ir>>> = None;
        let foot = surface_foot(&search, point, [u, v], |[u, v], _| {
            let partials = if direct_poly_linear {
                self.partials_with_hint(eval, u.get(), v.get(), span_hint)?
            } else {
                self.partials_with_patch(eval, u.get(), v.get(), span_hint, &mut patch)?
            };
            Ok::<_, MeasureFailure>(FinitePoint3::new(partials.point).map(|point| {
                FastNormFootJet(FootJet {
                    partials: FiniteVector3::new(partials.du)
                        .zip(FiniteVector3::new(partials.dv))
                        .map(|(du, dv)| [du, dv]),
                    ..FootJet::new(point)
                })
            }))
        })?;
        Ok(foot.and_then(|foot| {
            let [du, dv] = foot.partials?.map(FiniteVector3::get);
            let point = foot.point.get();
            let uv = foot.parameters.map(FiniteReal::get);
            Some((uv, Partials { point, du, dv }, foot.distance))
        }))
    }

    /// The parameters of a model point within `tolerance`, seeded at
    /// `seed`, refined by Gauss–Newton steps until a step moves it less
    /// than the parameter resolution, together with its partials.
    fn invert_with_partials(
        &self,
        eval: &Eval<'_, '_>,
        point: Point3,
        seed: Option<[f64; 2]>,
        tolerance: f64,
        span_hint: &mut Option<(usize, usize)>,
    ) -> Measure<Option<([f64; 2], Partials)>> {
        if let (Some(seed), None) = (seed, &self.evaluation) {
            let foot = self.foot(eval, point, self.in_domain(seed), span_hint)?;
            if let Some((uv, partials, distance)) = foot {
                if distance <= tolerance {
                    return Ok(Some((uv, partials)));
                }
            }
        }
        let Some(local) = self.placement.inverse_point(point) else {
            return Ok(None);
        };
        let found = cadmpeg_ir::eval::nurbs_surface_parameter_within_tolerance(
            eval.ctx,
            self.surface,
            local,
            seed.map(|[u, v]| Point2::new(u, v)),
            (tolerance + self.offset_reach) / self.placement.scale,
            Some(eval.work.slice()),
        )?;
        let Some(found) = found else {
            if eval.work.exhausted() {
                return Err(eval.work.exhaustion());
            }
            return Ok(None);
        };
        let found = found.get();
        let foot = self.foot(eval, point, [found.u, found.v], span_hint)?;
        Ok(foot.map(|(uv, partials, _)| (uv, partials)))
    }

    fn invert(
        &self,
        eval: &Eval<'_, '_>,
        point: Point3,
        seed: Option<[f64; 2]>,
        tolerance: f64,
    ) -> Measure<Option<[f64; 2]>> {
        let mut span_hint = None;
        Ok(self
            .invert_with_partials(eval, point, seed, tolerance, &mut span_hint)?
            .map(|(uv, _)| uv))
    }
}

impl<'ir> NurbsChart<'ir> {
    pub(crate) fn control_hull(&self) -> Result<Aabb, UnavailableReason> {
        if let Some(mut hull) = self.control_hull {
            if self.offset_reach != 0.0 {
                for axis in 0..3 {
                    hull.min[axis] -= self.offset_reach;
                    hull.max[axis] += self.offset_reach;
                    if !hull.min[axis].is_finite() || !hull.max[axis].is_finite() {
                        return Err(UnavailableReason::BboxInteriorUnbounded);
                    }
                }
            }
            return Ok(hull);
        }
        self.compute_control_hull()
    }

    fn compute_control_hull(&self) -> Result<Aabb, UnavailableReason> {
        if let Some(weights) = self.surface.pole_weights() {
            if weights.iter().any(|weight| weight.get() <= 0.0) {
                return Err(UnavailableReason::BboxNonpositiveWeights);
            }
        }
        let mut hull: Option<Aabb> = None;
        for pole in self.surface.poles() {
            let point = self.placement.point(pole.get());
            match hull.as_mut() {
                Some(hull) => hull.include(point),
                None => hull = Some(Aabb::of_point(point)),
            }
        }
        let mut hull = hull.ok_or(UnavailableReason::BboxInteriorUnbounded)?;
        for axis in 0..3 {
            hull.min[axis] -= self.offset_reach;
            hull.max[axis] += self.offset_reach;
            if !hull.min[axis].is_finite() || !hull.max[axis].is_finite() {
                return Err(UnavailableReason::BboxInteriorUnbounded);
            }
        }
        Ok(hull)
    }

    pub(crate) fn v_breaks(&self) -> &'ir [f64] {
        self.surface.v_knots().as_slice()
    }

    pub(crate) fn width(&self, axis: usize) -> f64 {
        self.domain[axis][1] - self.domain[axis][0]
    }

    pub(crate) fn u_breaks(&self) -> &'ir [f64] {
        self.surface.u_knots().as_slice()
    }

    pub(crate) fn creases(&self, axis: usize) -> Vec<f64> {
        let (knots, degree) = if axis == 0 {
            (self.surface.u_knots().as_slice(), self.surface.u_degree())
        } else {
            (self.surface.v_knots().as_slice(), self.surface.v_degree())
        };
        usize::try_from(degree).map_or_else(
            |_| Vec::new(),
            |degree| crease_knots(knots, degree, self.domain[axis]),
        )
    }
}

fn crease_knots(knots: &[f64], degree: usize, [low, high]: [f64; 2]) -> Vec<f64> {
    knots
        .chunk_by(|a, b| a == b)
        .filter(|run| run.len() >= degree.max(1) && low < run[0] && run[0] < high)
        .map(|run| run[0])
        .collect()
}

fn distinct_knots(knots: &[f64]) -> usize {
    knots.windows(2).filter(|pair| pair[0] != pair[1]).count() + usize::from(!knots.is_empty())
}

impl<'ir> Chart<'ir> {
    pub(crate) fn isoline_breaks(&self, axis: usize) -> (&[f64], f64) {
        match self {
            Self::Nurbs(nurbs) => {
                let breaks = if axis == 0 {
                    nurbs.v_breaks()
                } else {
                    nurbs.u_breaks()
                };
                (breaks, nurbs.width(axis))
            }
            _ => (&[], 1.0),
        }
    }

    pub(crate) fn inner_along_u(&self) -> bool {
        match self {
            Self::Nurbs(nurbs) => match nurbs.periods {
                [None, Some(_)] => true,
                [None, None] => distinct_knots(nurbs.u_breaks()) < distinct_knots(nurbs.v_breaks()),
                _ => false,
            },
            _ => false,
        }
    }

    pub(crate) fn span_bases(&self, along_u: bool) -> Option<Vec<Option<SpanBasis>>> {
        let Self::Nurbs(nurbs) = self else {
            return None;
        };
        if nurbs.evaluation.is_some() || nurbs.column_offset.is_some() {
            return None;
        }
        let surface = nurbs.surface;
        let (degree, knots, count) = if along_u {
            (surface.u_degree(), surface.u_knots(), surface.u_count())
        } else {
            (surface.v_degree(), surface.v_knots(), surface.v_count())
        };
        span_basis_table(knots.as_slice(), usize::try_from(degree).ok()?, count)
    }

    pub(crate) fn periods(&self) -> [Option<f64>; 2] {
        let tau = Some(std::f64::consts::TAU);
        match self {
            Self::Plane(_) => [None, None],
            Self::Cylinder(_) | Self::Cone(_) | Self::Sphere(_) => [tau, None],
            Self::Torus(torus) => [
                tau,
                if torus.sheet_domain().is_some() {
                    None
                } else {
                    tau
                },
            ],
            Self::Nurbs(nurbs) => nurbs.periods,
            Self::Procedural(procedural) => procedural.periods,
            Self::Canal(canal) => [canal.period(), None],
        }
    }

    fn map_canal(
        self,
        f: impl FnOnce(CanalChart<'ir>) -> Measure<CanalChart<'ir>>,
    ) -> Measure<Self> {
        match self {
            Self::Canal(canal) => {
                f(canal.as_ref().clone()).map(|canal| Self::Canal(std::sync::Arc::new(canal)))
            }
            chart => Ok(chart),
        }
    }

    pub(crate) fn settled(self, eval: &Eval<'_, '_>) -> Measure<Self> {
        match self {
            Self::Nurbs(mut nurbs) => {
                nurbs.detect_seams(eval)?;
                Ok(Self::Nurbs(nurbs))
            }
            chart => chart.map_canal(|canal| canal.settled(eval)),
        }
    }

    pub(crate) fn settled_at(self, eval: &Eval<'_, '_>, t: f64) -> Measure<Self> {
        self.map_canal(|canal| canal.settled_at(eval, t))
    }

    pub(crate) fn domain(&self) -> Option<[[f64; 2]; 2]> {
        match self {
            Self::Nurbs(nurbs) => Some(nurbs.domain),
            _ => None,
        }
    }

    #[inline]
    pub(crate) fn partials_unless_with_hint(
        &self,
        eval: &Eval<'_, '_>,
        u: f64,
        v: f64,
        span_hint: &mut Option<(usize, usize)>,
        rejected: impl FnOnce(Point3) -> bool,
    ) -> Measure<Option<Partials>> {
        if let Self::Canal(canal) = self {
            return canal.partials_unless(eval, u, v, rejected);
        }
        let partials = self.partials_with_hint(eval, u, v, span_hint)?;
        Ok((!rejected(partials.point)).then_some(partials))
    }

    pub(crate) fn second_partials_with_patch(
        &self,
        eval: &Eval<'_, '_>,
        u: f64,
        v: f64,
        span_hint: &mut Option<(usize, usize)>,
        patch: &mut Option<Box<super::column::LocalSurfacePatch<'ir>>>,
        ir_patch: &mut Option<Box<cadmpeg_ir::eval::NurbsSurfaceSpanPatch<'ir>>>,
    ) -> Measure<Option<SecondPartials>> {
        match self {
            Self::Nurbs(nurbs) => {
                nurbs.second_partials_with_patch(eval, u, v, span_hint, patch, ir_patch)
            }
            Self::Procedural(_) => Ok(None),
            analytic => Ok(analytic.closed_second_partials(u, v)),
        }
    }

    pub(crate) fn second_partials(
        &self,
        eval: &Eval<'_, '_>,
        u: f64,
        v: f64,
    ) -> Measure<Option<SecondPartials>> {
        match self {
            Self::Nurbs(nurbs) => nurbs.second_partials(eval, u, v),
            Self::Procedural(_) | Self::Canal(_) => Ok(None),
            analytic => Ok(analytic.closed_second_partials(u, v)),
        }
    }

    fn closed_second_partials(&self, u: f64, v: f64) -> Option<SecondPartials> {
        let zero = Vector3::new(0.0, 0.0, 0.0);
        let (u_trig, second) = match self {
            Self::Plane(_) => ((0.0, 0.0), [zero; 3]),
            Self::Cylinder(cylinder) => {
                let trig = u.sin_cos();
                let r = cylinder.radius;
                (
                    trig,
                    [
                        combine(&[(-r * trig.1, cylinder.e1), (-r * trig.0, cylinder.e2)]),
                        zero,
                        zero,
                    ],
                )
            }
            Self::Cone(cone) => {
                let trig = u.sin_cos();
                let rho = cone.rho0 + cone.tau * v;
                let k = cone.ratio;
                (
                    trig,
                    [
                        combine(&[(-rho * trig.1, cone.e1), (-rho * k * trig.0, cone.e2)]),
                        combine(&[
                            (-cone.tau * trig.0, cone.e1),
                            (cone.tau * k * trig.1, cone.e2),
                        ]),
                        zero,
                    ],
                )
            }
            Self::Sphere(sphere) => {
                let trig = u.sin_cos();
                let (v_sine, v_cosine) = v.sin_cos();
                let r = sphere.radius;
                (
                    trig,
                    [
                        combine(&[
                            (-r * v_cosine * trig.1, sphere.e1),
                            (-r * v_cosine * trig.0, sphere.e2),
                        ]),
                        combine(&[
                            (r * v_sine * trig.0, sphere.e1),
                            (-r * v_sine * trig.1, sphere.e2),
                        ]),
                        combine(&[
                            (-r * v_cosine * trig.1, sphere.e1),
                            (-r * v_cosine * trig.0, sphere.e2),
                            (-r * v_sine, sphere.axis),
                        ]),
                    ],
                )
            }
            Self::Torus(torus) => {
                let (u_std, v_std) = torus.standard(u, v);
                let direction = if torus.reversed { -1.0 } else { 1.0 };
                let trig = u_std.sin_cos();
                let (v_sine, v_cosine) = v_std.sin_cos();
                let ring = torus.major + torus.minor * v_cosine;
                let r = torus.minor;
                (
                    trig,
                    [
                        combine(&[(-ring * trig.1, torus.e1), (-ring * trig.0, torus.e2)]),
                        combine(&[
                            (direction * r * v_sine * trig.0, torus.e1),
                            (-direction * r * v_sine * trig.1, torus.e2),
                        ]),
                        combine(&[
                            (-r * v_cosine * trig.1, torus.e1),
                            (-r * v_cosine * trig.0, torus.e2),
                            (-r * v_sine, torus.axis),
                        ]),
                    ],
                )
            }
            Self::Nurbs(_) | Self::Procedural(_) | Self::Canal(_) => return None,
        };
        let first = self.closed_partials_with_u_trig(u, v, u_trig)?;
        Some(SecondPartials { first, second })
    }

    pub(crate) fn partials(&self, eval: &Eval<'_, '_>, u: f64, v: f64) -> Measure<Partials> {
        self.partials_with_hint(eval, u, v, &mut None)
    }

    pub(crate) fn partials_with_hint(
        &self,
        eval: &Eval<'_, '_>,
        u: f64,
        v: f64,
        span_hint: &mut Option<(usize, usize)>,
    ) -> Measure<Partials> {
        match self {
            Self::Nurbs(nurbs) => nurbs.partials_with_hint(eval, u, v, span_hint),
            Self::Procedural(procedural) => procedural.partials(eval, u, v),
            Self::Canal(canal) => canal.partials(eval, u, v),
            analytic => analytic
                .closed_partials(u, v)
                .ok_or_else(|| no_value("the chart has no closed form")),
        }
    }

    pub(crate) fn point(&self, eval: &Eval<'_, '_>, u: f64, v: f64) -> Measure<Point3> {
        self.point_with_hint(eval, u, v, &mut None)
    }

    pub(crate) fn point_with_hint(
        &self,
        eval: &Eval<'_, '_>,
        u: f64,
        v: f64,
        span_hint: &mut Option<(usize, usize)>,
    ) -> Measure<Point3> {
        match self {
            Self::Nurbs(nurbs) => nurbs.point_with_hint(eval, u, v, span_hint),
            _ => Ok(self.partials_with_hint(eval, u, v, span_hint)?.point),
        }
    }

    pub(crate) fn invert(
        &self,
        eval: &Eval<'_, '_>,
        point: Point3,
        seed: Option<[f64; 2]>,
        tolerance: f64,
    ) -> Measure<Option<[f64; 2]>> {
        match self {
            Self::Nurbs(nurbs) => nurbs.invert(eval, point, seed, tolerance),
            Self::Procedural(procedural) => procedural.invert(eval, point, seed, tolerance),
            Self::Canal(canal) => canal.invert(eval, self, point, seed, tolerance),
            analytic => Ok(analytic.closed_invert(point)),
        }
    }

    pub(crate) fn invert_with_partials(
        &self,
        eval: &Eval<'_, '_>,
        point: Point3,
        seed: Option<[f64; 2]>,
        tolerance: f64,
    ) -> Measure<Option<([f64; 2], Option<Partials>)>> {
        let mut span_hint = None;
        self.invert_with_partials_hinted(eval, point, seed, tolerance, &mut span_hint)
    }

    pub(crate) fn invert_with_partials_hinted(
        &self,
        eval: &Eval<'_, '_>,
        point: Point3,
        seed: Option<[f64; 2]>,
        tolerance: f64,
        span_hint: &mut Option<(usize, usize)>,
    ) -> Measure<Option<([f64; 2], Option<Partials>)>> {
        match self {
            Self::Nurbs(nurbs) => Ok(nurbs
                .invert_with_partials(eval, point, seed, tolerance, span_hint)?
                .map(|(uv, partials)| (uv, Some(partials)))),
            Self::Procedural(procedural) => Ok(procedural
                .invert(eval, point, seed, tolerance)?
                .map(|uv| (uv, None))),
            Self::Canal(canal) => Ok(canal
                .invert(eval, self, point, seed, tolerance)?
                .map(|uv| (uv, None))),
            analytic => Ok(analytic.closed_invert(point).map(|uv| (uv, None))),
        }
    }

    pub(crate) fn closed_partials_with_u_trig(
        &self,
        u: f64,
        v: f64,
        (u_sine, u_cosine): (f64, f64),
    ) -> Option<Partials> {
        Some(match self {
            Self::Plane(plane) => {
                let d = comb2(plane.h * u, plane.eu, plane.h * v, plane.ev);
                Partials {
                    point: Point3::new(
                        plane.origin.x + d.x,
                        plane.origin.y + d.y,
                        plane.origin.z + d.z,
                    ),
                    du: plane.eu.scale(plane.h),
                    dv: plane.ev.scale(plane.h),
                }
            }
            Self::Cylinder(cylinder) => {
                let r = cylinder.radius;
                let rc = r * u_cosine;
                let rs = r * u_sine;
                let d = comb3(
                    rc,
                    cylinder.e1,
                    rs,
                    cylinder.e2,
                    cylinder.h * v,
                    cylinder.axis,
                );
                Partials {
                    point: Point3::new(
                        cylinder.origin.x + d.x,
                        cylinder.origin.y + d.y,
                        cylinder.origin.z + d.z,
                    ),
                    du: comb2(-rs, cylinder.e1, rc, cylinder.e2),
                    dv: cylinder.axis.scale(cylinder.h),
                }
            }
            Self::Cone(cone) => {
                let rho = cone.rho0 + cone.tau * v;
                let k = cone.ratio;
                let rho_c = rho * u_cosine;
                let rho_s = rho * u_sine;
                let rho_kc = rho * k * u_cosine;
                let rho_ks = rho * k * u_sine;
                let d = comb3(rho_c, cone.e1, rho_ks, cone.e2, cone.h * v, cone.axis);
                Partials {
                    point: Point3::new(
                        cone.origin.x + d.x,
                        cone.origin.y + d.y,
                        cone.origin.z + d.z,
                    ),
                    du: comb2(-rho_s, cone.e1, rho_kc, cone.e2),
                    dv: comb3(
                        cone.tau * u_cosine,
                        cone.e1,
                        cone.tau * k * u_sine,
                        cone.e2,
                        cone.h,
                        cone.axis,
                    ),
                }
            }
            Self::Sphere(sphere) => {
                let (v_sine, v_cosine) = v.sin_cos();
                let r = sphere.radius;
                let rvc = r * v_cosine;
                let rvs = r * v_sine;
                let d = comb3(
                    rvc * u_cosine,
                    sphere.e1,
                    rvc * u_sine,
                    sphere.e2,
                    rvs,
                    sphere.axis,
                );
                Partials {
                    point: Point3::new(
                        sphere.center.x + d.x,
                        sphere.center.y + d.y,
                        sphere.center.z + d.z,
                    ),
                    du: comb2(-rvc * u_sine, sphere.e1, rvc * u_cosine, sphere.e2),
                    dv: comb3(
                        -rvs * u_cosine,
                        sphere.e1,
                        -rvs * u_sine,
                        sphere.e2,
                        rvc,
                        sphere.axis,
                    ),
                }
            }
            Self::Torus(torus) => {
                let (_, v) = torus.standard(u, v);
                let direction = if torus.reversed { -1.0 } else { 1.0 };
                let (v_sine, v_cosine) = v.sin_cos();
                let ring = torus.major + torus.minor * v_cosine;
                let d_minor = direction * torus.minor;
                let d = comb3(
                    ring * u_cosine,
                    torus.e1,
                    ring * u_sine,
                    torus.e2,
                    torus.minor * v_sine,
                    torus.axis,
                );
                Partials {
                    point: Point3::new(
                        torus.center.x + d.x,
                        torus.center.y + d.y,
                        torus.center.z + d.z,
                    ),
                    du: comb2(-ring * u_sine, torus.e1, ring * u_cosine, torus.e2),
                    dv: comb3(
                        -d_minor * v_sine * u_cosine,
                        torus.e1,
                        -d_minor * v_sine * u_sine,
                        torus.e2,
                        d_minor * v_cosine,
                        torus.axis,
                    ),
                }
            }
            Self::Nurbs(_) | Self::Procedural(_) | Self::Canal(_) => return None,
        })
    }

    pub(crate) fn closed_partials(&self, u: f64, v: f64) -> Option<Partials> {
        let u_trig = match self {
            Self::Plane(_) => (0.0, 0.0),
            Self::Cylinder(_) | Self::Cone(_) | Self::Sphere(_) => u.sin_cos(),
            Self::Torus(torus) => torus.standard(u, v).0.sin_cos(),
            Self::Nurbs(_) | Self::Procedural(_) | Self::Canal(_) => return None,
        };
        self.closed_partials_with_u_trig(u, v, u_trig)
    }

    pub(crate) fn closed_inversion_velocity(
        &self,
        point: Point3,
        velocity: Vector3,
    ) -> Option<[f64; 2]> {
        let turn = |x: f64, y: f64, dx: f64, dy: f64| (x * dy - y * dx) / (x * x + y * y);
        let rate = match self {
            Self::Plane(plane) => [
                velocity.dot(plane.eu) / plane.h,
                velocity.dot(plane.ev) / plane.h,
            ],
            Self::Cylinder(cylinder) => {
                let d = point.vector_from(cylinder.origin);
                [
                    turn(
                        d.dot(cylinder.e1),
                        d.dot(cylinder.e2),
                        velocity.dot(cylinder.e1),
                        velocity.dot(cylinder.e2),
                    ),
                    velocity.dot(cylinder.axis) / cylinder.h,
                ]
            }
            Self::Cone(cone) => {
                let d = point.vector_from(cone.origin);
                [
                    turn(
                        d.dot(cone.e1),
                        d.dot(cone.e2) / cone.ratio,
                        velocity.dot(cone.e1),
                        velocity.dot(cone.e2) / cone.ratio,
                    ),
                    velocity.dot(cone.axis) / cone.h,
                ]
            }
            Self::Sphere(sphere) => {
                let side = sphere.radius.signum();
                let d = point.vector_from(sphere.center).scale(side);
                let velocity = velocity.scale(side);
                let (x, y) = (d.dot(sphere.e1), d.dot(sphere.e2));
                let (dx, dy) = (velocity.dot(sphere.e1), velocity.dot(sphere.e2));
                let ring = fast_hypot(x, y);
                [
                    turn(x, y, dx, dy),
                    turn(
                        ring,
                        d.dot(sphere.axis),
                        (x * dx + y * dy) / ring,
                        velocity.dot(sphere.axis),
                    ),
                ]
            }
            Self::Torus(torus) => {
                let d = point.vector_from(torus.center);
                let (x, y) = (d.dot(torus.e1), d.dot(torus.e2));
                let (dx, dy) = (velocity.dot(torus.e1), velocity.dot(torus.e2));
                let side = if torus.sheet == Some(false) {
                    -1.0
                } else {
                    1.0
                };
                let ring = side * fast_hypot(x, y);
                let profile = turn(
                    ring - torus.major,
                    d.dot(torus.axis),
                    (x * dx + y * dy) / ring,
                    velocity.dot(torus.axis),
                );
                [
                    turn(x, y, dx, dy),
                    if torus.reversed { -profile } else { profile },
                ]
            }
            Self::Nurbs(_) | Self::Procedural(_) | Self::Canal(_) => return None,
        };
        rate.iter().all(|value| value.is_finite()).then_some(rate)
    }

    /// The raw parameters and surface point of a model point on a plane,
    /// cylinder, sphere, or torus, avoiding unused partial derivatives and
    /// duplicate trig calls.
    pub(crate) fn closed_invert_point(&self, point: Point3) -> Option<([f64; 2], Point3)> {
        Some(match self {
            Self::Plane(plane) => {
                let d = point.vector_from(plane.origin);
                let u = d.dot(plane.eu) / plane.h;
                let v = d.dot(plane.ev) / plane.h;
                let foot = offset(
                    plane.origin,
                    combine(&[(plane.h * u, plane.eu), (plane.h * v, plane.ev)]),
                );
                ([u, v], foot)
            }
            Self::Cylinder(cylinder) => {
                let d = point.vector_from(cylinder.origin);
                let u = d.dot(cylinder.e2).atan2(d.dot(cylinder.e1));
                let v = d.dot(cylinder.axis) / cylinder.h;
                let (u_sine, u_cosine) = u.sin_cos();
                let r = cylinder.radius;
                let foot = offset(
                    cylinder.origin,
                    combine(&[
                        (r * u_cosine, cylinder.e1),
                        (r * u_sine, cylinder.e2),
                        (cylinder.h * v, cylinder.axis),
                    ]),
                );
                ([u, v], foot)
            }
            Self::Sphere(sphere) => {
                let delta = point.vector_from(sphere.center);
                let radius = sphere.radius;
                let px = delta.dot(sphere.e1) / radius;
                let py = delta.dot(sphere.e2) / radius;
                let pz = delta.dot(sphere.axis) / radius;
                let u = py.atan2(px);
                let v = pz.atan2(fast_hypot(px, py));
                let (u_sine, u_cosine) = u.sin_cos();
                let (v_sine, v_cosine) = v.sin_cos();
                let foot = offset(
                    sphere.center,
                    combine(&[
                        (radius * v_cosine * u_cosine, sphere.e1),
                        (radius * v_cosine * u_sine, sphere.e2),
                        (radius * v_sine, sphere.axis),
                    ]),
                );
                ([u, v], foot)
            }
            Self::Torus(torus) => {
                let d = point.vector_from(torus.center);
                let x = d.dot(torus.e1);
                let y = d.dot(torus.e2);
                let u_raw = y.atan2(x)
                    + if torus.sheet == Some(false) {
                        std::f64::consts::PI
                    } else {
                        0.0
                    };
                let (raw_sine, raw_cosine) = u_raw.sin_cos();
                let radial = x * raw_cosine + y * raw_sine - torus.major;
                let axial = d.dot(torus.axis);
                let profile = (axial / torus.minor).atan2(radial / torus.minor);
                let v_raw = if torus.sheet == Some(false) {
                    profile.rem_euclid(std::f64::consts::TAU)
                } else {
                    profile
                };
                let uv = torus.source([u_raw, v_raw]);
                let (u_std, v_std) = torus.standard(uv[0], uv[1]);
                let (u_sine, u_cosine) = if torus.reversed {
                    u_std.sin_cos()
                } else {
                    (raw_sine, raw_cosine)
                };
                let (v_sine, v_cosine) = v_std.sin_cos();
                let ring = torus.major + torus.minor * v_cosine;
                let foot = offset(
                    torus.center,
                    combine(&[
                        (ring * u_cosine, torus.e1),
                        (ring * u_sine, torus.e2),
                        (torus.minor * v_sine, torus.axis),
                    ]),
                );
                (uv, foot)
            }
            Self::Cone(_) | Self::Nurbs(_) | Self::Procedural(_) | Self::Canal(_) => return None,
        })
    }

    /// The raw parameters of a model point on an analytic chart. Periodic
    /// parameters are in `(−π, π]`; the caller lifts them.
    fn closed_invert(&self, point: Point3) -> Option<[f64; 2]> {
        Some(match self {
            Self::Plane(plane) => {
                let d = point.vector_from(plane.origin);
                [d.dot(plane.eu) / plane.h, d.dot(plane.ev) / plane.h]
            }
            Self::Cylinder(cylinder) => {
                let d = point.vector_from(cylinder.origin);
                [
                    d.dot(cylinder.e2).atan2(d.dot(cylinder.e1)),
                    d.dot(cylinder.axis) / cylinder.h,
                ]
            }
            Self::Cone(cone) => {
                let offset = point.vector_from(cone.origin);
                let axial = offset.dot(cone.axis) / cone.h;
                let rho = cone.rho0 + cone.tau * axial;
                let along = offset.dot(cone.e1);
                let across = offset.dot(cone.e2) / cone.ratio;
                let angle = if rho >= 0.0 {
                    across.atan2(along)
                } else {
                    (-across).atan2(-along)
                };
                [angle, axial]
            }
            Self::Sphere(sphere) => {
                let d = point.vector_from(sphere.center);
                let x = d.dot(sphere.e1) / sphere.radius;
                let y = d.dot(sphere.e2) / sphere.radius;
                let z = d.dot(sphere.axis) / sphere.radius;
                [y.atan2(x), z.atan2(fast_hypot(x, y))]
            }
            Self::Torus(torus) => {
                let offset = point.vector_from(torus.center);
                let x = offset.dot(torus.e1);
                let y = offset.dot(torus.e2);
                let u = y.atan2(x)
                    + if torus.sheet == Some(false) {
                        std::f64::consts::PI
                    } else {
                        0.0
                    };
                let (sine, cosine) = u.sin_cos();
                let radial = x * cosine + y * sine - torus.major;
                let axial = offset.dot(torus.axis);
                let profile = (axial / torus.minor).atan2(radial / torus.minor);
                torus.source([
                    u,
                    if torus.sheet == Some(false) {
                        profile.rem_euclid(std::f64::consts::TAU)
                    } else {
                        profile
                    },
                ])
            }
            Self::Nurbs(_) | Self::Procedural(_) | Self::Canal(_) => return None,
        })
    }

    /// An antiderivative `G(v)` of `−|N|`, so that `F(u, v) = G(v) − G(v₀)`
    /// satisfies `∂F/∂v = −|N|`. The cone's is zero at the apex. `None` for an
    /// elliptic cone.
    pub(crate) fn area_antiderivative(&self, v: f64) -> Option<f64> {
        Some(match self {
            Self::Plane(plane) => -plane.h * plane.h * v,
            Self::Cylinder(cylinder) => -cylinder.radius * cylinder.h * v,
            Self::Cone(cone) => {
                if !cone_is_circular(cone) {
                    return None;
                }
                if cone.tau == 0.0 {
                    -cone.rho0.abs() * cone.h * v
                } else {
                    let rho = cone.rho0 + cone.tau * v;
                    -fast_hypot(cone.tau, cone.h) * rho.signum() * rho * rho / (2.0 * cone.tau)
                }
            }
            Self::Sphere(sphere) => -sphere.radius * sphere.radius * v.sin(),
            Self::Torus(torus) => {
                let sign = if torus.sheet == Some(false) {
                    -1.0
                } else {
                    1.0
                };
                let standard =
                    |v: f64| -sign * torus.minor.abs() * (torus.major * v + torus.minor * v.sin());
                if torus.reversed {
                    -standard(std::f64::consts::PI - v)
                } else {
                    standard(v)
                }
            }
            Self::Nurbs(_) | Self::Procedural(_) | Self::Canal(_) => return None,
        })
    }
}

#[inline]
pub(crate) fn fast_hypot(x: f64, y: f64) -> f64 {
    let m = x.abs().max(y.abs());
    if (1.0e-120..=1.0e120).contains(&m) {
        (x * x + y * y).sqrt()
    } else {
        x.hypot(y)
    }
}

#[inline]
fn comb2(a: f64, va: Vector3, b: f64, vb: Vector3) -> Vector3 {
    Vector3::new(
        (a * va.x) + b * vb.x,
        (a * va.y) + b * vb.y,
        (a * va.z) + b * vb.z,
    )
}

#[inline]
fn comb3(a: f64, va: Vector3, b: f64, vb: Vector3, c: f64, vc: Vector3) -> Vector3 {
    Vector3::new(
        ((a * va.x) + b * vb.x) + c * vc.x,
        ((a * va.y) + b * vb.y) + c * vc.y,
        ((a * va.z) + b * vb.z) + c * vc.z,
    )
}

impl Chart<'_> {
    pub(crate) fn apex(&self) -> Option<(f64, Point3)> {
        match self {
            Self::Cone(cone) if cone.tau != 0.0 => {
                let v = -cone.rho0 / cone.tau;
                Some((v, offset(cone.origin, cone.axis.scale(cone.h * v))))
            }
            _ => None,
        }
    }

    pub(crate) fn poles(&self) -> Option<[(f64, Point3); 2]> {
        match self {
            Self::Torus(torus) => torus.sheet_domain().map(|range| {
                range.map(|v| {
                    (
                        v,
                        offset(torus.center, torus.axis.scale(torus.minor * v.sin())),
                    )
                })
            }),
            Self::Sphere(sphere) => {
                let half = std::f64::consts::FRAC_PI_2;
                Some([-1.0, 1.0].map(|side| {
                    (
                        side * half,
                        offset(sphere.center, sphere.axis.scale(side * sphere.radius)),
                    )
                }))
            }
            _ => None,
        }
    }

    pub(crate) fn collapsing_within(self, tolerance: f64) -> Self {
        match self {
            Self::Torus(torus) => Self::Torus(TorusChart {
                horn: torus.is_horn_within(tolerance),
                ..torus
            }),
            Self::Nurbs(nurbs) => Self::Nurbs(NurbsChart {
                collapsed_v: nurbs.collapsed_v_sides(tolerance),
                ..nurbs
            }),
            other => other,
        }
    }

    fn horn_center(&self) -> Option<Point3> {
        match self {
            Self::Torus(torus) if torus.horn => Some(torus.center),
            _ => None,
        }
    }

    pub(crate) fn singular_points(&self) -> impl Iterator<Item = Point3> {
        let collapsed = match self {
            Self::Nurbs(nurbs) => nurbs.collapsed_v,
            _ => [None; 2],
        };
        self.apex()
            .map(|(_, apex)| apex)
            .into_iter()
            .chain(self.poles().into_iter().flatten().map(|(_, pole)| pole))
            .chain(self.horn_center())
            .chain(collapsed.into_iter().flatten())
    }

    #[inline]
    pub(crate) fn singular_at(&self, point: Point3, tolerance: f64) -> bool {
        match self {
            Self::Plane(_) | Self::Cylinder(_) | Self::Procedural(_) | Self::Canal(_) => false,
            Self::Nurbs(nurbs) => nurbs
                .collapsed_v
                .into_iter()
                .flatten()
                .any(|singular| singular.distance(point) <= tolerance),
            Self::Cone(_) => self
                .apex()
                .is_some_and(|(_, apex)| apex.distance(point) <= tolerance),
            Self::Sphere(_) => self
                .poles()
                .into_iter()
                .flatten()
                .any(|(_, pole)| pole.distance(point) <= tolerance),
            Self::Torus(torus) => {
                if torus.horn {
                    let offset = point.vector_from(torus.center);
                    let ring = fast_hypot(offset.dot(torus.e1), offset.dot(torus.e2));
                    let reach = 2.0 * (torus.minor.abs() * tolerance).sqrt() + tolerance;
                    ring <= tolerance && offset.dot(torus.axis).abs() <= reach
                } else {
                    self.poles()
                        .into_iter()
                        .flatten()
                        .any(|(_, pole)| pole.distance(point) <= tolerance)
                        || self
                            .horn_center()
                            .is_some_and(|center| center.distance(point) <= tolerance)
                }
            }
        }
    }

    pub(crate) fn closed_span(&self) -> Option<f64> {
        match self {
            Self::Sphere(_) => Some(std::f64::consts::PI),
            Self::Torus(torus) => Some(
                torus
                    .sheet_domain()
                    .map_or(std::f64::consts::TAU, |[low, high]| high - low),
            ),
            _ => None,
        }
    }

    pub(crate) fn closed_area(&self) -> Option<f64> {
        match self {
            Self::Sphere(sphere) => {
                Some(4.0 * std::f64::consts::PI * sphere.radius * sphere.radius)
            }
            Self::Torus(torus) => match torus.sheet_domain() {
                Some([low, high]) => Some(
                    std::f64::consts::TAU
                        * (self.area_antiderivative(low)? - self.area_antiderivative(high)?),
                ),
                None => Some(
                    std::f64::consts::TAU * std::f64::consts::TAU * torus.major * torus.minor.abs(),
                ),
            },
            _ => None,
        }
    }

    pub(crate) fn critical_points(&self) -> Vec<([f64; 2], Point3)> {
        let axes = [
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ];
        let mut points = Vec::new();
        match self {
            Self::Sphere(sphere) => {
                for axis in axes {
                    for side in [-1.0, 1.0] {
                        let point = offset(sphere.center, axis.scale(side * sphere.radius.abs()));
                        if let Some(uv) = self.closed_invert(point) {
                            points.push((uv, point));
                        }
                    }
                }
            }
            Self::Torus(torus) => {
                for axis in axes {
                    let (d1, d2, d3) =
                        (axis.dot(torus.e1), axis.dot(torus.e2), axis.dot(torus.axis));
                    let u_star = d2.atan2(d1);
                    for u in [u_star, u_star + std::f64::consts::PI] {
                        let (sine, cosine) = u.sin_cos();
                        let v_star = d3.atan2(cosine * d1 + sine * d2);
                        for v in [v_star, v_star + std::f64::consts::PI] {
                            let sheet_domain = torus.standard_sheet_domain();
                            let v = match sheet_domain {
                                Some([low, _]) if low < 0.0 => {
                                    (v + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU)
                                        - std::f64::consts::PI
                                }
                                Some(_) => v.rem_euclid(std::f64::consts::TAU),
                                None => v,
                            };
                            if sheet_domain.is_some_and(|[low, high]| v < low || v > high) {
                                continue;
                            }
                            let [u, v] = torus.source([u, v]);
                            if let Some(partials) = self.closed_partials(u, v) {
                                points.push(([u, v], partials.point));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        if let (Self::Torus(_), Some(poles)) = (self, self.poles()) {
            points.extend(poles.map(|(v, point)| ([0.0, v], point)));
        }
        points
    }

    pub(crate) fn critical_box(&self) -> Option<Aabb> {
        let mut aabb: Option<Aabb> = None;
        for (_, point) in self.critical_points() {
            aabb = Some(aabb.map_or(Aabb::of_point(point), |aabb| {
                aabb.union(Aabb::of_point(point))
            }));
        }
        aabb
    }

    pub(crate) fn self_intersecting(&self) -> bool {
        matches!(self, Self::Torus(torus) if !torus.horn && torus.minor.abs() >= torus.major && torus.sheet_domain().is_none())
    }

    pub(crate) fn axis(&self) -> Option<Axis> {
        match self {
            Self::Cylinder(cylinder) => Some(Axis {
                origin: cylinder.origin,
                direction: cylinder.axis,
                h: cylinder.h,
            }),
            Self::Cone(cone) => Some(Axis {
                origin: cone.origin,
                direction: cone.axis,
                h: cone.h,
            }),
            Self::Plane(_)
            | Self::Sphere(_)
            | Self::Torus(_)
            | Self::Nurbs(_)
            | Self::Procedural(_)
            | Self::Canal(_) => None,
        }
    }

    pub(crate) fn section_radius(&self, v: f64) -> Option<f64> {
        match self {
            Self::Cylinder(cylinder) => Some(cylinder.radius.abs()),
            Self::Cone(cone) if cone_is_circular(cone) => Some((cone.rho0 + cone.tau * v).abs()),
            _ => None,
        }
    }

    pub(crate) fn elliptic(&self) -> bool {
        matches!(self, Self::Cone(cone) if !cone_is_circular(cone))
    }
}

fn cone_is_circular(cone: &ConeChart) -> bool {
    cone.ratio == 1.0
}

#[cfg(test)]
mod tests {
    use super::{Chart, ConeChart, CylinderChart, PlaneChart, SphereChart, TorusChart};
    use cadmpeg_ir::math::{Point3, Vector3};

    fn x() -> Vector3 {
        Vector3::new(1.0, 0.0, 0.0)
    }
    fn y() -> Vector3 {
        Vector3::new(0.0, 1.0, 0.0)
    }
    fn z() -> Vector3 {
        Vector3::new(0.0, 0.0, 1.0)
    }

    fn charts() -> [Chart<'static>; 6] {
        let origin = Point3::new(1.0, -2.0, 3.0);
        [
            Chart::Plane(PlaneChart {
                origin,
                eu: x(),
                ev: y(),
                h: 2.0,
            }),
            Chart::Cylinder(CylinderChart {
                origin,
                e1: x(),
                e2: y(),
                axis: z(),
                radius: 5.0,
                h: 1.0,
            }),
            Chart::Cone(ConeChart {
                origin,
                e1: x(),
                e2: y(),
                axis: z(),
                rho0: 3.0,
                tau: 0.5,
                ratio: 1.0,
                h: 1.0,
            }),
            Chart::Sphere(SphereChart {
                center: origin,
                e1: x(),
                e2: y(),
                axis: z(),
                radius: -4.0,
            }),
            Chart::Torus(TorusChart {
                center: origin,
                e1: x(),
                e2: y(),
                axis: z(),
                major: 10.0,
                minor: -2.0,
                sheet: None,
                reversed: false,
                horn: false,
            }),
            Chart::Torus(TorusChart {
                center: origin,
                e1: x(),
                e2: y(),
                axis: z(),
                major: 10.0,
                minor: -2.0,
                sheet: None,
                reversed: true,
                horn: false,
            }),
        ]
    }

    #[test]
    fn spindle_sheets_have_distinct_inverses_areas_and_extrema() {
        use std::f64::consts::PI;
        let height = 21.0_f64.sqrt();
        let angle = (-2.0_f64 / 5.0).acos();
        for outer in [true, false] {
            let chart = Chart::Torus(TorusChart {
                center: Point3::new(0.0, 0.0, 0.0),
                e1: x(),
                e2: y(),
                axis: z(),
                major: 2.0,
                minor: 5.0,
                sheet: Some(outer),
                reversed: false,
                horn: false,
            });
            let v = if outer { 0.4 } else { PI + 0.4 };
            let point = chart.closed_partials(0.7, v).unwrap().point;
            let uv = chart.closed_invert(point).unwrap();
            assert!((uv[0] - 0.7).abs() < 1.0e-12);
            assert!((uv[1] - v).abs() < 1.0e-12);
            let expected_area = 20.0
                * PI
                * if outer {
                    2.0 * angle + height
                } else {
                    height - 2.0 * (PI - angle)
                };
            assert!((chart.closed_area().unwrap() - expected_area).abs() < 1.0e-10);
            let bbox = chart.critical_box().unwrap();
            let radius = if outer { 7.0 } else { 3.0 };
            let axial = if outer { 5.0 } else { height };
            for axis in [0, 1] {
                assert!((bbox.min[axis] + radius).abs() < 1.0e-12);
                assert!((bbox.max[axis] - radius).abs() < 1.0e-12);
            }
            assert!((bbox.min[2] + axial).abs() < 1.0e-12);
            assert!((bbox.max[2] - axial).abs() < 1.0e-12);
        }
    }

    #[test]
    fn fast_hypot_and_closed_partials_match_reference() {
        for (x, y) in [
            (0.0, 0.0),
            (3.0, 4.0),
            (1.0e-150, 1.0e-150),
            (1.0e150, 1.0e150),
            (-7.5, 2.25),
        ] {
            let got = super::fast_hypot(x, y);
            let want = x.hypot(y);
            let tol = 2.0 * f64::EPSILON * want.max(1.0e-300);
            assert!((got - want).abs() <= tol, "{x}, {y}: {got} vs {want}");
        }
        for chart in charts() {
            let p = chart.closed_partials(0.7, -0.4).unwrap();
            assert!(p.point.is_finite() && p.du.is_finite() && p.dv.is_finite());
        }
    }

    #[test]
    fn a_reversed_spindle_sheet_charts_the_standard_sheet_at_reflected_parameters() {
        use std::f64::consts::{PI, TAU};
        for outer in [true, false] {
            let chart = |reversed| {
                Chart::Torus(TorusChart {
                    center: Point3::new(0.0, 0.0, 0.0),
                    e1: x(),
                    e2: y(),
                    axis: z(),
                    major: 2.0,
                    minor: 5.0,
                    sheet: Some(outer),
                    reversed,
                    horn: false,
                })
            };
            let (standard, reversed) = (chart(false), chart(true));
            let v_standard = if outer { 0.4 } else { PI + 0.4 };
            let (u, v) = (0.7 - PI, PI - v_standard);
            let point = reversed.closed_partials(u, v).unwrap().point;
            let expected = standard.closed_partials(0.7, v_standard).unwrap().point;
            assert!(point.distance(expected) < 1.0e-12);
            let [iu, iv] = reversed.closed_invert(point).unwrap();
            assert!(((iu - u + PI).rem_euclid(TAU) - PI).abs() < 1.0e-12);
            assert!((iv - v).abs() < 1.0e-12);
            let [low, high] = reversed.poles().unwrap().map(|(v, _)| v);
            assert!(low <= iv && iv <= high);
            assert!(
                (reversed.closed_area().unwrap() - standard.closed_area().unwrap()).abs() < 1.0e-10
            );
            let (a, b) = (
                reversed.critical_box().unwrap(),
                standard.critical_box().unwrap(),
            );
            for axis in 0..3 {
                assert!((a.min[axis] - b.min[axis]).abs() < 1.0e-12);
                assert!((a.max[axis] - b.max[axis]).abs() < 1.0e-12);
            }
        }
    }

    #[test]
    fn inversion_recovers_the_chart_point() {
        for chart in charts() {
            for (u, v) in [(0.3, 0.2), (-2.0, 0.9), (2.9, -0.4)] {
                let point = chart.closed_partials(u, v).unwrap().point;
                let [iu, iv] = chart.closed_invert(point).unwrap();
                let again = chart.closed_partials(iu, iv).unwrap().point;
                assert!(again.distance(point) < 1.0e-12, "{chart:?} {u} {v}");
            }
        }
    }

    #[test]
    fn the_inversion_velocity_is_the_rate_of_the_inversion_off_the_surface() {
        const STEP: f64 = 1.0e-5;
        let spindle = Chart::Torus(TorusChart {
            center: Point3::new(0.0, 0.0, 0.0),
            e1: x(),
            e2: y(),
            axis: z(),
            major: 2.0,
            minor: 5.0,
            sheet: Some(false),
            reversed: false,
            horn: false,
        });
        let elliptic = Chart::Cone(ConeChart {
            origin: Point3::new(0.0, 0.0, 0.0),
            e1: x(),
            e2: y(),
            axis: z(),
            rho0: 3.0,
            tau: 0.5,
            ratio: 0.6,
            h: 2.0,
        });
        let velocity = Vector3::new(0.3, -0.7, 0.4);
        for (chart, v) in charts()
            .into_iter()
            .map(|chart| (chart, 0.2))
            .chain([(spindle, 3.4), (elliptic, 0.2)])
        {
            let partials = chart.closed_partials(0.3, v).unwrap();
            let normal = partials.du.cross(partials.dv);
            let point = super::offset(partials.point, normal.scale(0.05 / normal.norm()));
            let at = |t: f64| {
                chart
                    .closed_invert(super::offset(point, velocity.scale(t)))
                    .unwrap()
            };
            let (before, after) = (at(-STEP), at(STEP));
            let rate = chart.closed_inversion_velocity(point, velocity).unwrap();
            for axis in [0, 1] {
                let quotient = (after[axis] - before[axis]) / (2.0 * STEP);
                assert!(
                    (rate[axis] - quotient).abs() < 1.0e-8,
                    "{chart:?} {axis}: {} {quotient}",
                    rate[axis]
                );
            }
        }
    }

    #[test]
    fn a_point_beyond_a_domain_edge_settles_on_it() {
        use crate::budget::{PassAllowance, WorkProfile};
        use crate::cached_values::Placement;
        use crate::context::Eval;
        use crate::test_support::builders::{service_context, Builder};
        use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
        use cadmpeg_ir::topology::{BodyKind, Sense};

        let mut builder = Builder::new();
        let patch = builder.nurbs(
            (1, vec![0.0, 0.0, 1.0, 1.0]),
            (1, vec![0.0, 0.0, 1.0, 1.0]),
            &[
                vec![([0.0, 0.0, 0.0], 1.0), ([0.0, 2.0, 0.0], 1.0)],
                vec![([2.0, 0.0, 0.0], 1.0), ([2.0, 2.0, 0.0], 1.0)],
            ],
        );
        builder.face(&patch, Sense::Forward, &[], false);
        let ir = builder.finish(BodyKind::Sheet);
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) =
            &ir.geometry.surfaces[0].geometry
        else {
            panic!("a NURBS surface");
        };
        let chart = Chart::Nurbs(super::NurbsChart::new(surface, Placement::identity()).unwrap());
        let ctx = service_context();
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let pass = PassAllowance::new(WorkProfile::Desktop.pass_allowance(1).unwrap());
        let invert = |point: Point3| {
            let slice = pass.face_slice();
            let eval = Eval {
                ctx: &ctx,
                index: &index,
                work: &slice,
            };
            let before = pass.used();
            let uv = chart
                .invert(&eval, point, Some([0.4, 0.9]), 1.0e-5)
                .unwrap()
                .unwrap();
            (uv, pass.used() - before)
        };
        let (inside, inside_work) = invert(Point3::new(1.0, 1.9, 0.0));
        assert!((inside[0] - 0.5).abs() < 1.0e-12 && (inside[1] - 0.95).abs() < 1.0e-12);
        let (beyond, beyond_work) = invert(Point3::new(1.0, 2.0 + 2.0e-6, 0.0));
        assert!((beyond[0] - 0.5).abs() < 1.0e-12, "{beyond:?}");
        assert_eq!(beyond[1], 1.0);
        assert!(beyond_work <= inside_work, "{beyond_work} {inside_work}");
    }

    #[test]
    fn an_inversion_its_slice_stops_is_work_exhausted_and_a_miss_stays_a_miss() {
        use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
        use cadmpeg_ir::math::Point3;
        use cadmpeg_ir::topology::{BodyKind, Sense};

        use crate::budget::PassAllowance;
        use crate::cached_values::Placement;
        use crate::context::Eval;
        use crate::failure::MeasureFailure;
        use crate::reason::UnavailableReason;
        use crate::test_support::builders::{service_context, Builder};

        let mut builder = Builder::new();
        let patch = builder.nurbs(
            (1, vec![0.0, 0.0, 1.0, 1.0]),
            (1, vec![0.0, 0.0, 1.0, 1.0]),
            &[
                vec![([0.0, 0.0, 0.0], 1.0), ([0.0, 2.0, 0.0], 1.0)],
                vec![([2.0, 0.0, 0.0], 1.0), ([2.0, 2.0, 0.0], 1.0)],
            ],
        );
        builder.face(&patch, Sense::Forward, &[], false);
        let ir = builder.finish(BodyKind::Sheet);
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) =
            &ir.geometry.surfaces[0].geometry
        else {
            panic!("a NURBS surface");
        };
        let chart = Chart::Nurbs(super::NurbsChart::new(surface, Placement::identity()).unwrap());
        let ctx = service_context();
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let invert = |allowance: usize, point: Point3| {
            let pass = PassAllowance::new(allowance);
            let slice = pass.face_slice();
            let eval = Eval {
                ctx: &ctx,
                index: &index,
                work: &slice,
            };
            chart.invert(&eval, point, None, 1.0e-5)
        };

        let stopped = invert(1, Point3::new(1.0, 1.0, 0.0));
        assert!(matches!(
            stopped,
            Err(MeasureFailure::Unavailable {
                reason: UnavailableReason::EvaluationWorkExhausted,
                ..
            })
        ));

        let missed = invert(1 << 26, Point3::new(1.0, 1.0, 5.0));
        assert_eq!(missed, Ok(None));
    }

    #[test]
    fn the_area_antiderivative_differentiates_to_the_area_density() {
        for chart in charts() {
            for v in [-0.7, 0.1, 0.8] {
                let step = 1.0e-5;
                let slope = (chart.area_antiderivative(v + step).unwrap()
                    - chart.area_antiderivative(v - step).unwrap())
                    / (2.0 * step);
                let partials = chart.closed_partials(0.4, v).unwrap();
                let density = partials.du.cross(partials.dv).norm();
                assert!(
                    (slope + density).abs() < 1.0e-6 * density.max(1.0),
                    "{chart:?}"
                );
            }
        }
    }

    #[test]
    fn closed_partials_with_u_trig_is_bit_identical_to_closed_partials() {
        let mut all = charts().to_vec();
        all.push(Chart::Torus(super::TorusChart {
            center: Point3::new(1.0, -2.0, 3.0),
            e1: Vector3::new(1.0, 0.0, 0.0),
            e2: Vector3::new(0.0, 1.0, 0.0),
            axis: Vector3::new(0.0, 0.0, 1.0),
            major: 5.0,
            minor: 1.5,
            sheet: None,
            reversed: true,
            horn: false,
        }));
        for chart in &all {
            for u in [-1.2, 0.0, 0.4, 2.1] {
                let trig = match chart {
                    Chart::Torus(torus) if torus.reversed => (u + std::f64::consts::PI).sin_cos(),
                    Chart::Plane(_) => (0.0, 0.0),
                    _ => u.sin_cos(),
                };
                for v in [-0.7, 0.1, 0.8] {
                    let want = chart.closed_partials(u, v).unwrap();
                    let got = chart.closed_partials_with_u_trig(u, v, trig).unwrap();
                    assert_eq!(got.point.x.to_bits(), want.point.x.to_bits());
                    assert_eq!(got.point.y.to_bits(), want.point.y.to_bits());
                    assert_eq!(got.point.z.to_bits(), want.point.z.to_bits());
                    assert_eq!(got.du.x.to_bits(), want.du.x.to_bits());
                    assert_eq!(got.du.y.to_bits(), want.du.y.to_bits());
                    assert_eq!(got.du.z.to_bits(), want.du.z.to_bits());
                    assert_eq!(got.dv.x.to_bits(), want.dv.x.to_bits());
                    assert_eq!(got.dv.y.to_bits(), want.dv.y.to_bits());
                    assert_eq!(got.dv.z.to_bits(), want.dv.z.to_bits());
                }
            }
        }
    }
    #[test]
    fn a_spindle_torus_with_negative_minor_radius_and_selected_sheet_is_not_self_intersecting() {
        let major = 2.0_f64;
        let minor = -5.0_f64;
        let angle = (-major / minor).acos();
        let make = |sheet| TorusChart {
            center: Point3::new(0.0, 0.0, 0.0),
            e1: x(),
            e2: y(),
            axis: z(),
            major,
            minor,
            sheet,
            reversed: false,
            horn: false,
        };
        let outer = make(Some(true));
        assert_eq!(
            outer.sheet_domain(),
            Some([angle, std::f64::consts::TAU - angle])
        );
        assert!(!Chart::Torus(outer).self_intersecting());
        let inner = make(Some(false));
        assert_eq!(inner.sheet_domain(), Some([-angle, angle]));
        assert!(!Chart::Torus(inner).self_intersecting());
    }
}

#[cfg(test)]
mod closure_tests;
