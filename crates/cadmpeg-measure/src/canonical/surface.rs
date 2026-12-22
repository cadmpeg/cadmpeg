// SPDX-License-Identifier: Apache-2.0
//! Model-space charts of surface carriers.
//!
//! Each analytic chart reproduces the evaluator's parameterization of its
//! carrier with the frame mapped by the composed placement's rotation
//! `Q = L/s`. Frames are explicit triples; handedness is not assumed, so a
//! reflecting placement keeps the chart and reverses the carrier normal
//! `S_u × S_v`. NURBS and procedural charts evaluate their carriers in local
//! coordinates and map points and partials by the composed placement.

use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::units::FiniteVector3;

use super::placement::Placement;
use crate::context::Eval;
use crate::failure::{Measure, MeasureFailure};
use crate::geom::{combine, offset, Aabb};
use crate::reason::UnavailableReason;
use crate::tolerance::{INVERSION_PARAMETER_RESOLUTION, NURBS_SEAM_RATIO};
use canal::CanalChart;
use procedural::ProceduralChart;

pub(crate) mod canal;
pub(crate) mod procedural;

/// Minimum ratio `det / (g00 * g11)` admitted for the binary64 2×2 Gram solve.
const FAST_LS_GRAM_DET_RATIO: f64 = 1.0e-12;

/// Minimum retained fraction of operand magnitudes to reject severe cancellation.
const FAST_LS_CANCEL_RATIO: f64 = 1.0e-3;

/// Minimum retained fraction of `|du|*|rhs|` / `|dv|*|rhs|` before falling back
/// to exact Shewchuk dot products (relaxed so near-orthogonal foot residuals stay fast).
const FAST_LS_ORTHO_RATIO: f64 = 1.0e-10;

/// Guarded binary64 2×2 Gram least-squares solver for Gauss-Newton steps
/// (zero FMA), falling back to exact Shewchuk `least_squares_step` on
/// ill-conditioned, non-normal, or cancelling frames.
pub(crate) fn fast_least_squares_step(
    du: FiniteVector3,
    dv: FiniteVector3,
    rhs: Vector3,
) -> Option<(
    cadmpeg_ir::scalar::FiniteReal,
    cadmpeg_ir::scalar::FiniteReal,
)> {
    let du_v = du.get();
    let dv_v = dv.get();
    let g00 = du_v.x * du_v.x + du_v.y * du_v.y + du_v.z * du_v.z;
    let g01 = du_v.x * dv_v.x + du_v.y * dv_v.y + du_v.z * dv_v.z;
    let g11 = dv_v.x * dv_v.x + dv_v.y * dv_v.y + dv_v.z * dv_v.z;
    let det = g00 * g11 - g01 * g01;
    let b0 = du_v.x * rhs.x + du_v.y * rhs.y + du_v.z * rhs.z;
    let b1 = dv_v.x * rhs.x + dv_v.y * rhs.y + dv_v.z * rhs.z;
    let gram_ok = g00.is_normal()
        && g11.is_normal()
        && det.is_normal()
        && det > FAST_LS_GRAM_DET_RATIO * g00 * g11;
    if gram_ok {
        let r_sq = rhs.x * rhs.x + rhs.y * rhs.y + rhs.z * rhs.z;
        let du_r = (g00 * r_sq).sqrt();
        let dv_r = (g11 * r_sq).sqrt();
        let b0_ok = r_sq == 0.0 || b0.abs() >= FAST_LS_ORTHO_RATIO * du_r;
        let b1_ok = r_sq == 0.0 || b1.abs() >= FAST_LS_ORTHO_RATIO * dv_r;
        if b0_ok && b1_ok {
            let num_u = g11 * b0 - g01 * b1;
            let num_v = g00 * b1 - g01 * b0;
            let mag_u = g11 * b0.abs() + g01.abs() * b1.abs();
            let mag_v = g00 * b1.abs() + g01.abs() * b0.abs();
            if (mag_u == 0.0 || num_u.abs() >= FAST_LS_CANCEL_RATIO * mag_u)
                && (mag_v == 0.0 || num_v.abs() >= FAST_LS_CANCEL_RATIO * mag_v)
            {
                if let (Some(su), Some(sv)) = (
                    cadmpeg_ir::scalar::FiniteReal::new(num_u / det),
                    cadmpeg_ir::scalar::FiniteReal::new(num_v / det),
                ) {
                    return Some((su, sv));
                }
            }
        }
    }
    cadmpeg_ir::math::solve::least_squares_step(du, dv, rhs)
}

/// Gauss–Newton steps refining one point inverted onto a NURBS carrier.
// resource-cap: MAX_INVERSION_REFINEMENT_STEPS = 4
const MAX_INVERSION_REFINEMENT_STEPS: usize = 16;

/// The point and first partials of a chart.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Partials {
    pub(crate) point: Point3,
    pub(crate) du: Vector3,
    pub(crate) dv: Vector3,
}

/// The point with its first and second partials.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SecondPartials {
    pub(crate) first: Partials,
    /// `[S_uu, S_uv, S_vv]`.
    pub(crate) second: [Vector3; 3],
}

/// `P = o + h(u·e_u + v·e_v)`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PlaneChart {
    pub(crate) origin: Point3,
    pub(crate) eu: Vector3,
    pub(crate) ev: Vector3,
    pub(crate) h: f64,
}

/// `P = o + R(cos u·e1 + sin u·e2) + h·v·a`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CylinderChart {
    pub(crate) origin: Point3,
    pub(crate) e1: Vector3,
    pub(crate) e2: Vector3,
    pub(crate) axis: Vector3,
    pub(crate) radius: f64,
    pub(crate) h: f64,
}

/// `P = o + (ρ0 + τ·v)(cos u·e1 + k·sin u·e2) + h·v·a`.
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

/// `P = c + R(cos v(cos u·e1 + sin u·e2) + sin v·a)` with signed `R`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SphereChart {
    pub(crate) center: Point3,
    pub(crate) e1: Vector3,
    pub(crate) e2: Vector3,
    pub(crate) axis: Vector3,
    pub(crate) radius: f64,
}

/// `P = c + (R + r cos v)(cos u·e1 + sin u·e2) + r sin v·a` with signed `r`
/// at the standard parameters `(u, v)`. A chart with a reversed parameter
/// frame takes source parameters `(u, v)` at the standard parameters
/// `(u + π, π − v)`.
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
}

impl TorusChart {
    /// The standard parameters of source parameters `(u, v)`.
    pub(crate) fn standard(&self, u: f64, v: f64) -> (f64, f64) {
        if self.reversed {
            (u + std::f64::consts::PI, std::f64::consts::PI - v)
        } else {
            (u, v)
        }
    }

    /// The source parameters of standard parameters `[u, v]`, with a
    /// periodic parameter kept in `(−π, π]`.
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

    /// The `v` range of the selected sheet of a spindle torus, in source
    /// parameters.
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
        if self.minor <= self.major {
            return None;
        }
        let angle = (-self.major / self.minor).acos();
        self.sheet.map(|outer| {
            if outer {
                [-angle, angle]
            } else {
                [angle, std::f64::consts::TAU - angle]
            }
        })
    }
}

/// The axis of a cylinder or cone chart: `v` runs along `direction` from
/// `origin` with `h` millimetres per unit.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Axis {
    pub(crate) origin: Point3,
    pub(crate) direction: Vector3,
    pub(crate) h: f64,
}

/// Tolerance slack for 0-ULP distance-increase fast rejection.
const DISTANCE_REJECT_SLACK: f64 = 1.0e-12;

/// A NURBS carrier: the stored surface in its own coordinates, mapped by
/// the composed placement.
#[derive(Debug, Clone, Copy)]
pub(crate) struct NurbsChart<'ir> {
    pub(crate) surface: &'ir NurbsSurface,
    pub(crate) placement: Placement,
    pub(crate) evaluation: Option<&'ir SurfaceId>,
    pub(crate) offset_reach: f64,
    pub(crate) column_offset: Option<f64>,
    /// The distance within which the poles of a `v` side coincide.
    pub(crate) collapse_tolerance: f64,
    /// The `u` and `v` knot domains.
    pub(crate) domain: [[f64; 2]; 2],
    pub(crate) periods: [Option<f64>; 2],
    /// Cached base control hull at `offset_reach == 0.0`.
    pub(crate) control_hull: Option<Aabb>,
}

/// A chart in model space.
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

fn reject_distance_increase(candidate: Point3, target: Point3, current_dist: f64) -> bool {
    let dx = (candidate.x - target.x).abs();
    let dy = (candidate.y - target.y).abs();
    let dz = (candidate.z - target.z).abs();
    if !(dx.is_finite() && dy.is_finite() && dz.is_finite()) {
        return true;
    }
    let bound = current_dist * (1.0 + DISTANCE_REJECT_SLACK);
    if dx.max(dy).max(dz) > bound {
        return true;
    }
    if (1.0e-100..1.0e100).contains(&current_dist) && dx * dx + dy * dy + dz * dz > bound * bound {
        return true;
    }
    false
}

fn no_value(message: &str) -> MeasureFailure {
    MeasureFailure::unavailable(
        UnavailableReason::EvaluationNoValue,
        None,
        message.to_owned(),
    )
}

impl<'ir> NurbsChart<'ir> {
    /// The chart of `surface` under `placement`, or `None` when a knot
    /// domain is empty.
    pub(crate) fn new(surface: &'ir NurbsSurface, placement: Placement) -> Option<Self> {
        let domain = |knots: &[f64], degree: u32, count: usize| -> Option<[f64; 2]> {
            let degree = usize::try_from(degree).ok()?;
            let low = *knots.get(degree)?;
            let high = *knots.get(count)?;
            (high > low).then_some([low, high])
        };
        let u = domain(
            surface.u_knots().as_slice(),
            surface.u_degree(),
            surface.u_count(),
        )?;
        let v = domain(
            surface.v_knots().as_slice(),
            surface.v_degree(),
            surface.v_count(),
        )?;
        let mut chart = Self {
            surface,
            placement,
            evaluation: None,
            offset_reach: 0.0,
            column_offset: None,
            collapse_tolerance: 0.0,
            domain: [u, v],
            periods: [
                surface.u_periodic().then_some(u[1] - u[0]),
                surface.v_periodic().then_some(v[1] - v[0]),
            ],
            control_hull: None,
        };
        // A clamped axis whose two boundary curves are one curve closes at a
        // seam, and its parameter repeats there as a periodic one does.
        let base_hull = chart.compute_control_hull();
        let size = base_hull
            .as_ref()
            .map_or(0.0, |hull| hull.min_point().distance(hull.max_point()));
        chart.control_hull = base_hull.ok();
        for axis in 0..2 {
            if chart.periods[axis].is_none()
                && chart.clamped(axis)
                && chart.seam(axis, NURBS_SEAM_RATIO * size)
            {
                let [low, high] = chart.domain[axis];
                chart.periods[axis] = Some(high - low);
            }
        }
        Some(chart)
    }

    /// The model points to which a whole `v` side of the pole grid
    /// collapses: along such a side the surface is one point and `u` is not
    /// defined.
    pub(crate) fn collapsed_v_sides(&self) -> Vec<Point3> {
        let (columns, rows) = (self.surface.u_count(), self.surface.v_count());
        let mut points = Vec::new();
        let Some(last) = rows.checked_sub(1) else {
            return points;
        };
        for side in [0, last] {
            let Some(first) = self.surface.pole(0, side) else {
                continue;
            };
            let first = self.placement.point(first.get());
            let collapsed = (1..columns).all(|column| {
                self.surface.pole(column, side).is_some_and(|pole| {
                    self.placement.point(pole.get()).distance(first) <= self.collapse_tolerance
                })
            });
            if collapsed && !points.contains(&first) {
                points.push(first);
            }
        }
        points
    }

    pub(crate) fn closed_domain(&self, tolerance: f64) -> bool {
        (0..2).all(|axis| {
            self.periods[axis].is_some()
                || self.clamped(axis)
                    && (self.seam(axis, tolerance)
                        || self.collapsed(axis, 0, tolerance)
                            && self.collapsed(axis, self.counts()[axis] - 1, tolerance))
        })
    }

    fn counts(&self) -> [usize; 2] {
        [self.surface.u_count(), self.surface.v_count()]
    }

    /// Whether the knots of `axis` repeat its domain ends a degree plus one
    /// times, so that the first and last pole columns are the surface's
    /// boundary curves there.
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

    /// The placed pole and weight at `index` of the pole column `side` of
    /// `axis`, when its weight is positive.
    fn side_pole(&self, axis: usize, side: usize, index: usize) -> Option<(Point3, f64)> {
        let [u, v] = if axis == 0 {
            [side, index]
        } else {
            [index, side]
        };
        let point = self.placement.point(self.surface.pole(u, v)?.get());
        let weight = self
            .surface
            .weight(u, v)
            .map_or(1.0, cadmpeg_ir::scalar::NonZeroReal::get);
        (weight > 0.0).then_some((point, weight))
    }

    /// Whether the first and last pole columns of `axis` coincide within
    /// `tolerance`, with equal weights.
    fn seam(&self, axis: usize, tolerance: f64) -> bool {
        let last = self.counts()[axis] - 1;
        (0..self.counts()[1 - axis]).all(|index| {
            match (
                self.side_pole(axis, 0, index),
                self.side_pole(axis, last, index),
            ) {
                (Some((a, w)), Some((b, v))) => w == v && a.distance(b) <= tolerance,
                _ => false,
            }
        })
    }

    /// Whether the pole column `side` of `axis` collapses to one point
    /// within `tolerance`.
    fn collapsed(&self, axis: usize, side: usize, tolerance: f64) -> bool {
        let Some((origin, _)) = self.side_pole(axis, side, 0) else {
            return false;
        };
        (0..self.counts()[1 - axis]).all(|index| {
            self.side_pole(axis, side, index)
                .is_some_and(|(point, _)| origin.distance(point) <= tolerance)
        })
    }

    /// `[u, v]` with each periodic parameter moved by whole periods into the
    /// knot domain, outside which the spline extrapolates.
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

    fn partials_with_patch(
        &self,
        eval: &Eval<'_, '_>,
        u: f64,
        v: f64,
        span_hint: &mut Option<(usize, usize)>,
        patch_cache: &mut Option<super::column::SurfacePatchPower>,
    ) -> Measure<Partials> {
        let [u, v] = self.in_domain([u, v]);
        if self.evaluation.is_none() {
            if let Some(fast) = super::column::nurbs_surface_partials_fast_with_patch(
                eval,
                self.surface,
                [u, v],
                self.domain,
                self.placement,
                span_hint,
                patch_cache,
            )? {
                return Ok(fast);
            }
        }
        let local = eval
            .work
            .evaluate(eval.ctx, |admission| match self.evaluation {
                Some(surface) => cadmpeg_ir::eval::model_surface_partials_by_id(
                    admission, eval.index, surface, u, v,
                ),
                None => cadmpeg_ir::eval::nurbs_surface_partials(admission, self.surface, u, v),
            })?;
        let placement = self.placement;
        Ok(Partials {
            point: placement.point(local.point.get()),
            du: placement.vector(local.du.get()),
            dv: placement.vector(local.dv.get()),
        })
    }

    fn partials_with_hint(
        &self,
        eval: &Eval<'_, '_>,
        u: f64,
        v: f64,
        span_hint: &mut Option<(usize, usize)>,
    ) -> Measure<Partials> {
        self.partials_with_hint_inner(eval, u, v, span_hint, true)
    }

    fn partials_with_hint_inner(
        &self,
        eval: &Eval<'_, '_>,
        u: f64,
        v: f64,
        span_hint: &mut Option<(usize, usize)>,
        charge: bool,
    ) -> Measure<Partials> {
        let [u, v] = self.in_domain([u, v]);
        if self.evaluation.is_none() {
            let fast = if charge {
                super::column::nurbs_surface_partials_fast_in_domain_with_hint(
                    eval,
                    self.surface,
                    u,
                    v,
                    self.domain,
                    self.placement,
                    span_hint,
                )?
            } else {
                super::column::nurbs_surface_partials_fast_in_domain_uncharged_with_hint(
                    eval,
                    self.surface,
                    u,
                    v,
                    self.domain,
                    self.placement,
                    span_hint,
                )?
            };
            if let Some(fast) = fast {
                return Ok(fast);
            }
        }
        let local = eval
            .work
            .evaluate(eval.ctx, |admission| match self.evaluation {
                Some(surface) => cadmpeg_ir::eval::model_surface_partials_by_id(
                    admission, eval.index, surface, u, v,
                ),
                None => cadmpeg_ir::eval::nurbs_surface_partials(admission, self.surface, u, v),
            })?;
        let placement = self.placement;
        Ok(Partials {
            point: placement.point(local.point.get()),
            du: placement.vector(local.du.get()),
            dv: placement.vector(local.dv.get()),
        })
    }

    fn point_with_hint(
        &self,
        eval: &Eval<'_, '_>,
        u: f64,
        v: f64,
        span_hint: &mut Option<(usize, usize)>,
    ) -> Measure<Point3> {
        self.point_with_hint_inner(eval, u, v, span_hint, false)
            .map(|(point, _)| point)
    }

    fn point_charging_partials_with_hint(
        &self,
        eval: &Eval<'_, '_>,
        u: f64,
        v: f64,
        span_hint: &mut Option<(usize, usize)>,
    ) -> Measure<(Point3, Option<Partials>)> {
        self.point_with_hint_inner(eval, u, v, span_hint, true)
    }

    fn point_with_hint_inner(
        &self,
        eval: &Eval<'_, '_>,
        u: f64,
        v: f64,
        span_hint: &mut Option<(usize, usize)>,
        charge_as_partials: bool,
    ) -> Measure<(Point3, Option<Partials>)> {
        let [u, v] = self.in_domain([u, v]);
        if self.evaluation.is_none() {
            let fast = if charge_as_partials {
                super::column::nurbs_surface_point_fast_in_domain_charging_partials_with_hint(
                    eval,
                    self.surface,
                    u,
                    v,
                    self.domain,
                    self.placement,
                    span_hint,
                )?
            } else {
                super::column::nurbs_surface_point_fast_in_domain_with_hint(
                    eval,
                    self.surface,
                    u,
                    v,
                    self.domain,
                    self.placement,
                    span_hint,
                )?
            };
            if let Some(fast) = fast {
                return Ok((fast, None));
            }
        }
        let local = eval
            .work
            .evaluate(eval.ctx, |admission| match self.evaluation {
                Some(surface) => cadmpeg_ir::eval::model_surface_partials_by_id(
                    admission, eval.index, surface, u, v,
                ),
                None => cadmpeg_ir::eval::nurbs_surface_partials(admission, self.surface, u, v),
            })?;
        let placement = self.placement;
        let partials = Partials {
            point: placement.point(local.point.get()),
            du: placement.vector(local.du.get()),
            dv: placement.vector(local.dv.get()),
        };
        Ok((partials.point, Some(partials)))
    }

    /// The point with its first and second partials at `(u, v)`; `None` for
    /// a chart the model-surface evaluator evaluates.
    fn second_partials(
        &self,
        eval: &Eval<'_, '_>,
        u: f64,
        v: f64,
    ) -> Measure<Option<SecondPartials>> {
        self.second_partials_with_hint(eval, u, v, &mut None)
    }

    pub(super) fn second_partials_with_hint(
        &self,
        eval: &Eval<'_, '_>,
        u: f64,
        v: f64,
        span_hint: &mut Option<(usize, usize)>,
    ) -> Measure<Option<SecondPartials>> {
        if self.evaluation.is_some() {
            return Ok(None);
        }
        let [u, v] = self.in_domain([u, v]);
        if let Some(fast) = super::column::nurbs_surface_second_partials_fast_in_domain_with_hint(
            eval,
            self.surface,
            u,
            v,
            self.placement,
            span_hint,
        )? {
            return Ok(Some(fast));
        }
        let local = eval.work.evaluate(eval.ctx, |admission| {
            cadmpeg_ir::eval::nurbs_surface_second_partials(admission, self.surface, u, v)
        })?;
        let placement = self.placement;
        Ok(Some(SecondPartials {
            first: Partials {
                point: placement.point(local.point.get()),
                du: placement.vector(local.du.get()),
                dv: placement.vector(local.dv.get()),
            },
            second: [local.duu, local.duv, local.dvv].map(|vector| placement.vector(vector.get())),
        }))
    }

    /// Fast damped Gauss-Newton inversion from a close `seed` using `self.partials`.
    /// Returns `Some((uv, partials))` only when it converges to both parameter
    /// resolution and model-space `tolerance`.
    fn refine_from_seed(
        &self,
        eval: &Eval<'_, '_>,
        point: Point3,
        seed: [f64; 2],
        tolerance: f64,
    ) -> Measure<Option<([f64; 2], Partials)>> {
        let mut uv = [0, 1].map(|axis| {
            let [low, high] = self.domain[axis];
            if let Some(period) = self.periods[axis] {
                if seed[axis] < low || seed[axis] > high {
                    low + (seed[axis] - low).rem_euclid(period)
                } else {
                    seed[axis]
                }
            } else {
                seed[axis].clamp(low, high)
            }
        });
        let resolution = [0, 1].map(|axis| {
            INVERSION_PARAMETER_RESOLUTION * (self.domain[axis][1] - self.domain[axis][0])
        });
        let mut span_hint: Option<(usize, usize)> = None;
        let mut patch_cache: Option<super::column::SurfacePatchPower> = None;
        let mut partials =
            self.partials_with_patch(eval, uv[0], uv[1], &mut span_hint, &mut patch_cache)?;
        let mut current_dist = partials.point.distance(point);
        if !current_dist.is_finite() {
            return Ok(None);
        }
        for _ in 0..MAX_INVERSION_REFINEMENT_STEPS {
            let (Some(du), Some(dv)) = (
                FiniteVector3::new(partials.du),
                FiniteVector3::new(partials.dv),
            ) else {
                break;
            };
            let Some((step_u, step_v)) =
                fast_least_squares_step(du, dv, point.vector_from(partials.point))
            else {
                break;
            };
            let step = [step_u.get(), step_v.get()];
            let mut scale = 1.0_f64;
            let mut accepted = None;
            for attempt in 0..8 {
                let mut next_uv = [0.0; 2];
                let mut moved = [0.0; 2];
                for axis in 0..2 {
                    let mut next = uv[axis] + scale * step[axis];
                    if self.periods[axis].is_none() {
                        next = next.clamp(self.domain[axis][0], self.domain[axis][1]);
                    }
                    moved[axis] = next - uv[axis];
                    next_uv[axis] = next;
                }
                let small_move = moved[0].abs() <= resolution[0] && moved[1].abs() <= resolution[1];
                if attempt > 0 && eval.work.remaining() >= 4096 {
                    let (next_point, fallback_partials) = self.point_charging_partials_with_hint(
                        eval,
                        next_uv[0],
                        next_uv[1],
                        &mut span_hint,
                    )?;
                    if !small_move && reject_distance_increase(next_point, point, current_dist) {
                        scale *= 0.5;
                        continue;
                    }
                    let next_dist = next_point.distance(point);
                    if next_dist.is_finite() && (next_dist <= current_dist || small_move) {
                        let next_partials = match fallback_partials {
                            Some(partials) => partials,
                            None => self.partials_with_hint_inner(
                                eval,
                                next_uv[0],
                                next_uv[1],
                                &mut span_hint,
                                false,
                            )?,
                        };
                        accepted = Some((next_uv, moved, next_partials, next_dist));
                        break;
                    }
                } else {
                    let next_partials =
                        self.partials_with_hint(eval, next_uv[0], next_uv[1], &mut span_hint)?;
                    let next_dist = next_partials.point.distance(point);
                    if next_dist.is_finite() && (next_dist <= current_dist || small_move) {
                        accepted = Some((next_uv, moved, next_partials, next_dist));
                        break;
                    }
                }
                scale *= 0.5;
            }
            let Some((next_uv, moved, next_partials, next_dist)) = accepted else {
                break;
            };
            uv = next_uv;
            partials = next_partials;
            current_dist = next_dist;
            if moved[0].abs() <= resolution[0] && moved[1].abs() <= resolution[1] {
                break;
            }
        }
        if current_dist.is_finite() && current_dist <= tolerance {
            Ok(Some((uv, partials)))
        } else {
            Ok(None)
        }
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
    ) -> Measure<Option<([f64; 2], Partials)>> {
        Ok(self
            .invert_with_partials_and_units(eval, point, seed, tolerance)?
            .map(|(uv, partials, _)| (uv, partials)))
    }

    fn invert_with_partials_and_units(
        &self,
        eval: &Eval<'_, '_>,
        point: Point3,
        seed: Option<[f64; 2]>,
        tolerance: f64,
    ) -> Measure<Option<([f64; 2], Partials, usize)>> {
        if let Some(seed) = seed {
            if self.evaluation.is_none() {
                let before = eval.work.slice().consumed();
                if let Some((uv, partials)) = self.refine_from_seed(eval, point, seed, tolerance)? {
                    let units = eval.consumed_since(before)?;
                    return Ok(Some((uv, partials, units)));
                }
            }
        }
        let Some(local) = self.placement.inverse_point(point) else {
            return Ok(None);
        };
        let found = cadmpeg_ir::eval::nurbs_surface_parameter_within_tolerance_with_budget(
            eval.ctx,
            self.surface,
            local,
            seed.map(|[u, v]| Point2::new(u, v)),
            (tolerance + self.offset_reach) / self.placement.scale,
            eval.work.slice(),
        )?;
        let Some(found) = found else {
            if eval.work.exhausted() {
                return Err(eval.work.exhaustion());
            }
            return Ok(None);
        };
        let found = found.get();
        let mut uv = [found.u, found.v];
        let resolution = [0, 1].map(|axis| {
            INVERSION_PARAMETER_RESOLUTION * (self.domain[axis][1] - self.domain[axis][0])
        });
        let mut span_hint: Option<(usize, usize)> = None;
        let mut before = eval.work.slice().consumed();
        let mut partials = self.partials_with_hint(eval, uv[0], uv[1], &mut span_hint)?;
        let mut last_units = eval.consumed_since(before)?;
        for _ in 0..MAX_INVERSION_REFINEMENT_STEPS {
            let (Some(du), Some(dv)) = (
                FiniteVector3::new(partials.du),
                FiniteVector3::new(partials.dv),
            ) else {
                break;
            };
            let Some((step_u, step_v)) = cadmpeg_ir::math::solve::least_squares_step(
                du,
                dv,
                point.vector_from(partials.point),
            ) else {
                break;
            };
            let step = [step_u.get(), step_v.get()];
            let mut moved = [0.0; 2];
            for axis in 0..2 {
                let mut next = uv[axis] + step[axis];
                if self.periods[axis].is_none() {
                    next = next.clamp(self.domain[axis][0], self.domain[axis][1]);
                }
                moved[axis] = next - uv[axis];
                uv[axis] = next;
            }
            before = eval.work.slice().consumed();
            partials = self.partials_with_hint(eval, uv[0], uv[1], &mut span_hint)?;
            last_units = eval.consumed_since(before)?;
            if moved[0].abs() <= resolution[0] && moved[1].abs() <= resolution[1] {
                break;
            }
        }
        Ok(Some((uv, partials, last_units)))
    }

    fn invert(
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
}

impl NurbsChart<'_> {
    /// The box of the placed control points, which encloses the surface when
    /// every weight is positive.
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

    /// The knots of the `v` direction.
    pub(crate) fn v_breaks(&self) -> Vec<f64> {
        self.surface.v_knots().as_slice().to_vec()
    }

    /// The width of the knot domain of `axis`. An integral along an
    /// isoline of the other parameter is a density per unit of `axis`, so
    /// its error goal is an area goal over this width.
    pub(crate) fn width(&self, axis: usize) -> f64 {
        self.domain[axis][1] - self.domain[axis][0]
    }

    /// The knots of the `u` direction.
    pub(crate) fn u_breaks(&self) -> Vec<f64> {
        self.surface.u_knots().as_slice().to_vec()
    }

    /// The interior knots of `axis` across which the surface is only C0:
    /// those repeated at least the degree of the axis.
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

/// The distinct knots strictly inside `[low, high]` that `knots` repeats at
/// least `degree` times: a B-spline of that degree is only C0 across them.
fn crease_knots(knots: &[f64], degree: usize, [low, high]: [f64; 2]) -> Vec<f64> {
    knots
        .chunk_by(|a, b| a == b)
        .filter(|run| run.len() >= degree.max(1) && low < run[0] && run[0] < high)
        .map(|run| run[0])
        .collect()
}

/// The number of distinct values in a sorted knot vector.
fn distinct_knots(knots: &[f64]) -> usize {
    knots.windows(2).filter(|pair| pair[0] != pair[1]).count() + usize::from(!knots.is_empty())
}

impl Chart<'_> {
    /// Whether the inner integrals of a region run along `u`: on a NURBS
    /// chart periodic only in `v`, or with no periodic axis whose `u` knots
    /// bound fewer spans than its `v` knots.
    pub(crate) fn inner_along_u(&self) -> bool {
        match self {
            Self::Nurbs(nurbs) => match nurbs.periods {
                [None, Some(_)] => true,
                [None, None] => {
                    distinct_knots(&nurbs.u_breaks()) < distinct_knots(&nurbs.v_breaks())
                }
                _ => false,
            },
            _ => false,
        }
    }

    /// The periods of `u` and `v`.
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

    /// The chart with its normal orientation resolved by evaluation.
    pub(crate) fn settled(self, eval: &Eval<'_, '_>) -> Measure<Self> {
        match self {
            Self::Canal(canal) => canal
                .as_ref()
                .clone()
                .settled(eval)
                .map(|canal| Self::Canal(std::sync::Arc::new(canal))),
            chart => Ok(chart),
        }
    }

    /// The chart with the normal orientation of a canal taken at spine
    /// parameter `t`; another chart is returned unchanged.
    pub(crate) fn settled_at(self, eval: &Eval<'_, '_>, t: f64) -> Measure<Self> {
        match self {
            Self::Canal(canal) => canal
                .as_ref()
                .clone()
                .settled_at(eval, t)
                .map(|canal| Self::Canal(std::sync::Arc::new(canal))),
            chart => Ok(chart),
        }
    }

    /// The parameter domain of a NURBS chart.
    pub(crate) fn domain(&self) -> Option<[[f64; 2]; 2]> {
        match self {
            Self::Nurbs(nurbs) => Some(nurbs.domain),
            _ => None,
        }
    }

    /// The point and first partials at `(u, v)`, unless `rejected` rejects
    /// the point there. A canal then skips the rates of its section.
    #[cfg(test)]
    pub(crate) fn partials_unless(
        &self,
        eval: &Eval<'_, '_>,
        u: f64,
        v: f64,
        rejected: impl FnOnce(Point3) -> bool,
    ) -> Measure<Option<Partials>> {
        self.partials_unless_with_patch(eval, u, v, &mut None, &mut None, rejected)
    }

    /// [`Self::partials_unless`] also reusing a NURBS [`super::column::SurfacePatchPower`].
    pub(crate) fn partials_unless_with_patch(
        &self,
        eval: &Eval<'_, '_>,
        u: f64,
        v: f64,
        span_hint: &mut Option<(usize, usize)>,
        patch_cache: &mut Option<super::column::SurfacePatchPower>,
        rejected: impl FnOnce(Point3) -> bool,
    ) -> Measure<Option<Partials>> {
        if let Self::Canal(canal) = self {
            return canal.partials_unless(eval, u, v, rejected);
        }
        let partials = self.partials_with_patch(eval, u, v, span_hint, patch_cache)?;
        Ok((!rejected(partials.point)).then_some(partials))
    }

    /// The point with its first and second partials at `(u, v)`; `None` for
    /// a chart without exact second partials: a procedural or canal chart,
    /// or a NURBS chart the model-surface evaluator evaluates.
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

    /// The point with its first and second partials of an analytic chart at
    /// `(u, v)`.
    fn closed_second_partials(&self, u: f64, v: f64) -> Option<SecondPartials> {
        let first = self.closed_partials(u, v)?;
        let zero = Vector3::new(0.0, 0.0, 0.0);
        let second = match self {
            Self::Plane(_) => [zero; 3],
            Self::Cylinder(cylinder) => {
                let (sine, cosine) = u.sin_cos();
                let r = cylinder.radius;
                let uu = combine(&[(-r * cosine, cylinder.e1), (-r * sine, cylinder.e2)]);
                [uu, zero, zero]
            }
            Self::Cone(cone) => {
                let (sine, cosine) = u.sin_cos();
                let rho = cone.rho0 + cone.tau * v;
                let k = cone.ratio;
                [
                    combine(&[(-rho * cosine, cone.e1), (-rho * k * sine, cone.e2)]),
                    combine(&[
                        (-cone.tau * sine, cone.e1),
                        (cone.tau * k * cosine, cone.e2),
                    ]),
                    zero,
                ]
            }
            Self::Sphere(sphere) => {
                let (u_sine, u_cosine) = u.sin_cos();
                let (v_sine, v_cosine) = v.sin_cos();
                let r = sphere.radius;
                [
                    combine(&[
                        (-r * v_cosine * u_cosine, sphere.e1),
                        (-r * v_cosine * u_sine, sphere.e2),
                    ]),
                    combine(&[
                        (r * v_sine * u_sine, sphere.e1),
                        (-r * v_sine * u_cosine, sphere.e2),
                    ]),
                    combine(&[
                        (-r * v_cosine * u_cosine, sphere.e1),
                        (-r * v_cosine * u_sine, sphere.e2),
                        (-r * v_sine, sphere.axis),
                    ]),
                ]
            }
            Self::Torus(torus) => {
                let (u, v) = torus.standard(u, v);
                let direction = if torus.reversed { -1.0 } else { 1.0 };
                let (u_sine, u_cosine) = u.sin_cos();
                let (v_sine, v_cosine) = v.sin_cos();
                let ring = torus.major + torus.minor * v_cosine;
                let r = torus.minor;
                [
                    combine(&[(-ring * u_cosine, torus.e1), (-ring * u_sine, torus.e2)]),
                    combine(&[
                        (direction * r * v_sine * u_sine, torus.e1),
                        (-direction * r * v_sine * u_cosine, torus.e2),
                    ]),
                    combine(&[
                        (-r * v_cosine * u_cosine, torus.e1),
                        (-r * v_cosine * u_sine, torus.e2),
                        (-r * v_sine, torus.axis),
                    ]),
                ]
            }
            Self::Nurbs(_) | Self::Procedural(_) | Self::Canal(_) => return None,
        };
        Some(SecondPartials { first, second })
    }

    /// The point and first partials at `(u, v)`.
    pub(crate) fn partials(&self, eval: &Eval<'_, '_>, u: f64, v: f64) -> Measure<Partials> {
        self.partials_with_hint(eval, u, v, &mut None)
    }

    /// [`Self::partials_with_hint`] also reusing a NURBS [`super::column::SurfacePatchPower`].
    pub(crate) fn partials_with_patch(
        &self,
        eval: &Eval<'_, '_>,
        u: f64,
        v: f64,
        span_hint: &mut Option<(usize, usize)>,
        patch_cache: &mut Option<super::column::SurfacePatchPower>,
    ) -> Measure<Partials> {
        match self {
            Self::Nurbs(nurbs) => nurbs.partials_with_patch(eval, u, v, span_hint, patch_cache),
            Self::Procedural(procedural) => procedural.partials(eval, u, v),
            Self::Canal(canal) => canal.partials(eval, u, v),
            analytic => analytic
                .closed_partials(u, v)
                .ok_or_else(|| no_value("the chart has no closed form")),
        }
    }

    /// [`Self::partials`] threading a NURBS `(u_span, v_span)` hint.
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

    /// The model point at `(u, v)`.
    pub(crate) fn point(&self, eval: &Eval<'_, '_>, u: f64, v: f64) -> Measure<Point3> {
        self.point_with_hint(eval, u, v, &mut None)
    }

    /// [`Self::point`] threading a NURBS `(u_span, v_span)` hint.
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

    /// [`Self::point_with_hint`] charging full partials work units for budget parity with
    /// callers that previously invoked [`Self::partials`].
    pub(crate) fn point_charging_partials_with_hint(
        &self,
        eval: &Eval<'_, '_>,
        u: f64,
        v: f64,
        span_hint: &mut Option<(usize, usize)>,
    ) -> Measure<Point3> {
        match self {
            Self::Nurbs(nurbs) => nurbs
                .point_charging_partials_with_hint(eval, u, v, span_hint)
                .map(|(point, _)| point),
            _ => Ok(self.partials_with_hint(eval, u, v, span_hint)?.point),
        }
    }

    /// The parameters of a model point: the closed form on an analytic
    /// chart, with periodic parameters in `(−π, π]` for the caller to lift;
    /// a refined inversion within `tolerance` near `seed` on a NURBS chart.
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

    /// Invert `point` onto the chart and return the partials at the inverted
    /// parameters when already computed (avoiding a second surface evaluation).
    pub(crate) fn invert_with_partials(
        &self,
        eval: &Eval<'_, '_>,
        point: Point3,
        seed: Option<[f64; 2]>,
        tolerance: f64,
    ) -> Measure<Option<([f64; 2], Option<Partials>)>> {
        match self {
            Self::Nurbs(nurbs) => Ok(nurbs
                .invert_with_partials(eval, point, seed, tolerance)?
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

    /// [`Self::invert_with_partials`] charging the extra partials evaluation work
    /// for parity with callers that previously invoked `invert` followed by `partials`.
    pub(crate) fn invert_with_partials_charged(
        &self,
        eval: &Eval<'_, '_>,
        point: Point3,
        seed: Option<[f64; 2]>,
        tolerance: f64,
    ) -> Measure<Option<([f64; 2], Option<Partials>)>> {
        match self {
            Self::Nurbs(nurbs) => {
                let Some((uv, partials, units)) =
                    nurbs.invert_with_partials_and_units(eval, point, seed, tolerance)?
                else {
                    return Ok(None);
                };
                if units > 0 {
                    eval.charge(units)?;
                }
                Ok(Some((uv, Some(partials))))
            }
            _ => self.invert_with_partials(eval, point, seed, tolerance),
        }
    }

    /// The point and first partials of an analytic chart at `(u, v)`.
    pub(crate) fn closed_partials(&self, u: f64, v: f64) -> Option<Partials> {
        Some(match self {
            Self::Plane(plane) => Partials {
                point: offset(
                    plane.origin,
                    combine(&[(plane.h * u, plane.eu), (plane.h * v, plane.ev)]),
                ),
                du: plane.eu.scale(plane.h),
                dv: plane.ev.scale(plane.h),
            },
            Self::Cylinder(cylinder) => {
                let (sine, cosine) = u.sin_cos();
                let r = cylinder.radius;
                Partials {
                    point: offset(
                        cylinder.origin,
                        combine(&[
                            (r * cosine, cylinder.e1),
                            (r * sine, cylinder.e2),
                            (cylinder.h * v, cylinder.axis),
                        ]),
                    ),
                    du: combine(&[(-r * sine, cylinder.e1), (r * cosine, cylinder.e2)]),
                    dv: cylinder.axis.scale(cylinder.h),
                }
            }
            Self::Cone(cone) => {
                let (sine, cosine) = u.sin_cos();
                let rho = cone.rho0 + cone.tau * v;
                let k = cone.ratio;
                Partials {
                    point: offset(
                        cone.origin,
                        combine(&[
                            (rho * cosine, cone.e1),
                            (rho * k * sine, cone.e2),
                            (cone.h * v, cone.axis),
                        ]),
                    ),
                    du: combine(&[(-rho * sine, cone.e1), (rho * k * cosine, cone.e2)]),
                    dv: combine(&[
                        (cone.tau * cosine, cone.e1),
                        (cone.tau * k * sine, cone.e2),
                        (cone.h, cone.axis),
                    ]),
                }
            }
            Self::Sphere(sphere) => {
                let (u_sine, u_cosine) = u.sin_cos();
                let (v_sine, v_cosine) = v.sin_cos();
                let r = sphere.radius;
                Partials {
                    point: offset(
                        sphere.center,
                        combine(&[
                            (r * v_cosine * u_cosine, sphere.e1),
                            (r * v_cosine * u_sine, sphere.e2),
                            (r * v_sine, sphere.axis),
                        ]),
                    ),
                    du: combine(&[
                        (-r * v_cosine * u_sine, sphere.e1),
                        (r * v_cosine * u_cosine, sphere.e2),
                    ]),
                    dv: combine(&[
                        (-r * v_sine * u_cosine, sphere.e1),
                        (-r * v_sine * u_sine, sphere.e2),
                        (r * v_cosine, sphere.axis),
                    ]),
                }
            }
            Self::Torus(torus) => {
                let (u, v) = torus.standard(u, v);
                let direction = if torus.reversed { -1.0 } else { 1.0 };
                let (u_sine, u_cosine) = u.sin_cos();
                let (v_sine, v_cosine) = v.sin_cos();
                let ring = torus.major + torus.minor * v_cosine;
                Partials {
                    point: offset(
                        torus.center,
                        combine(&[
                            (ring * u_cosine, torus.e1),
                            (ring * u_sine, torus.e2),
                            (torus.minor * v_sine, torus.axis),
                        ]),
                    ),
                    du: combine(&[(-ring * u_sine, torus.e1), (ring * u_cosine, torus.e2)]),
                    dv: combine(&[
                        (-direction * torus.minor * v_sine * u_cosine, torus.e1),
                        (-direction * torus.minor * v_sine * u_sine, torus.e2),
                        (direction * torus.minor * v_cosine, torus.axis),
                    ]),
                }
            }
            Self::Nurbs(_) | Self::Procedural(_) | Self::Canal(_) => return None,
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
                [y.atan2(x), z.atan2(x.hypot(y))]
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
                    -cone.tau.hypot(cone.h) * rho.signum() * rho * rho / (2.0 * cone.tau)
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

impl Chart<'_> {
    /// The cone apex: its `v` and its model point. `None` on other charts
    /// and on a cone of zero half-angle.
    pub(crate) fn apex(&self) -> Option<(f64, Point3)> {
        match self {
            Self::Cone(cone) if cone.tau != 0.0 => {
                let v = -cone.rho0 / cone.tau;
                Some((v, offset(cone.origin, cone.axis.scale(cone.h * v))))
            }
            _ => None,
        }
    }

    /// The singular endpoints of a closed chart.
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

    /// The chart with a NURBS `v` side collapsed where its poles coincide
    /// within `tolerance`.
    pub(crate) fn collapsing_within(self, tolerance: f64) -> Self {
        match self {
            Self::Nurbs(nurbs) => Self::Nurbs(NurbsChart {
                collapse_tolerance: tolerance,
                ..nurbs
            }),
            other => other,
        }
    }

    /// The points where `u` is not defined: a cone apex, the poles of a
    /// closed chart, and the points to which a whole `v` side of a NURBS
    /// pole grid collapses within the chart's collapse tolerance.
    pub(crate) fn singular_points(&self) -> impl Iterator<Item = Point3> {
        let collapsed = match self {
            Self::Nurbs(nurbs) => nurbs.collapsed_v_sides(),
            _ => Vec::new(),
        };
        self.apex()
            .map(|(_, apex)| apex)
            .into_iter()
            .chain(self.poles().into_iter().flatten().map(|(_, pole)| pole))
            .chain(collapsed)
    }

    /// Whether `point` lies within `tolerance` of one of the
    /// [`singular_points`](Self::singular_points).
    pub(crate) fn singular_at(&self, point: Point3, tolerance: f64) -> bool {
        self.singular_points()
            .any(|singular| singular.distance(point) <= tolerance)
    }

    /// The profile span of a closed chart.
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

    /// The area of a whole closed chart.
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

    /// The points of a sphere or torus where a model coordinate is
    /// stationary, with their parameters: the extremes of a face's box lie
    /// on its boundary or at the members among them.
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
                            let v = match torus.sheet {
                                Some(false) => v.rem_euclid(std::f64::consts::TAU),
                                Some(true) => {
                                    (v + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU)
                                        - std::f64::consts::PI
                                }
                                None => v,
                            };
                            if torus
                                .standard_sheet_domain()
                                .is_some_and(|[low, high]| v < low || v > high)
                            {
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

    /// The box of the critical points of a sphere or torus, which is the
    /// box of the whole carrier.
    pub(crate) fn critical_box(&self) -> Option<Aabb> {
        let mut aabb: Option<Aabb> = None;
        for (_, point) in self.critical_points() {
            aabb = Some(aabb.map_or(Aabb::of_point(point), |aabb| {
                aabb.union(Aabb::of_point(point))
            }));
        }
        aabb
    }

    /// Whether a torus chart needs a manifold sheet selection.
    pub(crate) fn self_intersecting(&self) -> bool {
        matches!(self, Self::Torus(torus) if torus.minor.abs() >= torus.major && torus.sheet_domain().is_none())
    }

    /// The axis of a cylinder or cone.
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

    /// The cross-section radius at `v` of a cylinder or circular cone.
    pub(crate) fn section_radius(&self, v: f64) -> Option<f64> {
        match self {
            Self::Cylinder(cylinder) => Some(cylinder.radius.abs()),
            Self::Cone(cone) if cone_is_circular(cone) => Some((cone.rho0 + cone.tau * v).abs()),
            _ => None,
        }
    }

    /// Whether the chart is a cone with an elliptic cross-section.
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

    /// A point just beyond a patch's edge inverts onto that edge, settling
    /// there in no more work than an interior point takes.
    #[test]
    fn a_point_beyond_a_domain_edge_settles_on_it() {
        use crate::budget::{PassAllowance, WorkProfile};
        use crate::canonical::placement::Placement;
        use crate::context::Eval;
        use crate::test_support::builders::{service_context, Builder};
        use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
        use cadmpeg_ir::topology::{BodyKind, Sense};

        // The bilinear patch `(x, y) = (2u, 2v)` on `[0, 1]²` at `z = 0`.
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
        use crate::canonical::placement::Placement;
        use crate::context::Eval;
        use crate::failure::MeasureFailure;
        use crate::reason::UnavailableReason;
        use crate::test_support::builders::{service_context, Builder};

        // The bilinear patch `(x, y) = (2u, 2v)` on `[0, 1]²` at `z = 0`.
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
}

#[cfg(test)]
mod closure_tests;

#[cfg(test)]
mod crease_tests {
    use super::crease_knots;

    #[test]
    fn a_knot_repeated_to_the_degree_is_a_crease() {
        let cubic = [0.0, 0.0, 0.0, 0.0, 0.3, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0];
        assert_eq!(crease_knots(&cubic, 3, [0.0, 1.0]), vec![0.5]);
        let quadratic = [0.0, 0.0, 0.0, 0.3, 0.5, 0.5, 1.0, 1.0, 1.0];
        assert_eq!(crease_knots(&quadratic, 2, [0.0, 1.0]), vec![0.5]);
        let linear = [0.0, 0.0, 0.3, 0.5, 1.0, 1.0];
        assert_eq!(crease_knots(&linear, 1, [0.0, 1.0]), vec![0.3, 0.5]);
    }

    #[test]
    fn second_partials_fast_matches_ir_eval_within_1e12_and_exact_work_charge() {
        use crate::budget::PassAllowance;
        use crate::canonical::column::nurbs_surface_second_partials_fast_in_domain_with_hint;
        use crate::canonical::placement::Placement;
        use crate::canonical::surface::{Partials, SecondPartials};
        use crate::context::Eval;
        use crate::test_support::builders::{service_context, Builder};
        use cadmpeg_core::convert::f64_from_index;
        use cadmpeg_ir::eval::nurbs_surface_second_partials;
        use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
        use cadmpeg_ir::math::{Point3, Vector3};
        use cadmpeg_ir::topology::{BodyKind, Sense};

        let rel_vec = |got: Vector3, want: Vector3, scale: f64| {
            let diff = (got.x - want.x)
                .abs()
                .max((got.y - want.y).abs())
                .max((got.z - want.z).abs());
            diff / scale.max(1.0e-300)
        };
        let max_comp = |v: Vector3| v.x.abs().max(v.y.abs()).max(v.z.abs());

        let make_ir = |pu: usize, pv: usize, rational: bool| {
            let nu = pu + 2;
            let nv = pv + 2;
            let make_knots = |p: usize, n: usize| {
                let mut k = vec![0.0; p + 1];
                k.push(0.45);
                k.extend(std::iter::repeat_n(1.0, p + 1));
                assert_eq!(k.len(), n + p + 1);
                k
            };
            let u_knots = make_knots(pu, nu);
            let v_knots = make_knots(pv, nv);
            let rows: Vec<Vec<([f64; 3], f64)>> = (0..nu)
                .map(|i| {
                    (0..nv)
                        .map(|j| {
                            let fi = f64_from_index(i).unwrap();
                            let fj = f64_from_index(j).unwrap();
                            let w = if rational {
                                0.75 + 0.15 * f64_from_index((i + j) % 3).unwrap()
                            } else {
                                1.0
                            };
                            (
                                [
                                    10.0 + 1.3 * fi + 0.1 * fj * fj,
                                    -5.0 + 0.9 * fj + 0.07 * fi * fj,
                                    2.0 + 0.3 * (fi - fj).sin() + 0.05 * fi * fi,
                                ],
                                w,
                            )
                        })
                        .collect()
                })
                .collect();
            let mut builder = Builder::new();
            let patch = builder.nurbs(
                (u32::try_from(pu).unwrap(), u_knots),
                (u32::try_from(pv).unwrap(), v_knots),
                &rows,
            );
            builder.face(&patch, Sense::Forward, &[], false);
            builder.finish(BodyKind::Sheet)
        };

        let ctx = service_context();
        let placement = Placement::identity();
        let params = [
            (0.0, 0.0),
            (0.2, 0.3),
            (0.45, 0.7),
            (0.85, 0.15),
            (1.0, 1.0),
        ];

        for pu in 1..=5 {
            for pv in 1..=5 {
                if pu != pv && pu > 3 && pv > 3 {
                    continue;
                }
                for rational in [false, true] {
                    let ir = make_ir(pu, pv, rational);
                    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) =
                        &ir.geometry.surfaces[0].geometry
                    else {
                        panic!("nurbs");
                    };
                    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
                    let mut span_hint = None;
                    for &(u, v) in &params {
                        let fast_pass = PassAllowance::new(100_000);
                        let fast_slice = fast_pass.face_slice();
                        let fast_eval = Eval {
                            ctx: &ctx,
                            index: &index,
                            work: &fast_slice,
                        };
                        let exact_pass = PassAllowance::new(100_000);
                        let exact_slice = exact_pass.face_slice();
                        let exact_eval = Eval {
                            ctx: &ctx,
                            index: &index,
                            work: &exact_slice,
                        };
                        let fast = nurbs_surface_second_partials_fast_in_domain_with_hint(
                            &fast_eval,
                            surface,
                            u,
                            v,
                            placement,
                            &mut span_hint,
                        )
                        .unwrap()
                        .unwrap_or_else(|| {
                            panic!(
                                "fast path returned None pu={pu} pv={pv} rat={rational} ({u},{v}) rem={}",
                                fast_eval.work.remaining()
                            )
                        });
                        let exact = exact_eval
                            .work
                            .evaluate(exact_eval.ctx, |admission| {
                                nurbs_surface_second_partials(admission, surface, u, v)
                            })
                            .unwrap();
                        assert_eq!(
                            fast_pass.used(),
                            exact_pass.used(),
                            "work mismatch pu={pu} pv={pv} rat={rational} ({u},{v})"
                        );
                        let origin = Point3::new(0.0, 0.0, 0.0);
                        let p_scale = max_comp(exact.point.get().vector_from(origin));
                        assert!(
                            rel_vec(
                                fast.first.point.vector_from(exact.point.get()),
                                Vector3::new(0.0, 0.0, 0.0),
                                p_scale
                            ) <= 1.0e-12
                        );
                        assert!(
                            rel_vec(fast.first.du, exact.du.get(), max_comp(exact.du.get()))
                                <= 1.0e-12
                        );
                        assert!(
                            rel_vec(fast.first.dv, exact.dv.get(), max_comp(exact.dv.get()))
                                <= 1.0e-12
                        );
                        let s_scale = max_comp(exact.duu.get())
                            .max(max_comp(exact.duv.get()))
                            .max(max_comp(exact.dvv.get()));
                        for (g, w) in fast.second.into_iter().zip([
                            exact.duu.get(),
                            exact.duv.get(),
                            exact.dvv.get(),
                        ]) {
                            assert!(
                                rel_vec(g, w, s_scale) <= 1.0e-12,
                                "second partial mismatch pu={pu} pv={pv} rat={rational} ({u},{v}): {g:?} vs {w:?}"
                            );
                        }
                    }
                }
            }
        }
        // Sweep tight allowances to verify exact exhaustion parity.
        for rational in [false, true] {
            let ir = make_ir(3, 3, rational);
            let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) =
                &ir.geometry.surfaces[0].geometry
            else {
                panic!("nurbs");
            };
            let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
            for allowance in 0..=400 {
                let fast_pass = PassAllowance::new(allowance);
                let fast_slice = fast_pass.face_slice();
                let fast_eval = Eval {
                    ctx: &ctx,
                    index: &index,
                    work: &fast_slice,
                };
                let exact_pass = PassAllowance::new(allowance);
                let exact_slice = exact_pass.face_slice();
                let exact_eval = Eval {
                    ctx: &ctx,
                    index: &index,
                    work: &exact_slice,
                };
                let fast_res = nurbs_surface_second_partials_fast_in_domain_with_hint(
                    &fast_eval, surface, 0.31, 0.67, placement, &mut None,
                )
                .and_then(|opt| match opt {
                    Some(sp) => Ok(sp),
                    None => fast_eval
                        .work
                        .evaluate(fast_eval.ctx, |admission| {
                            nurbs_surface_second_partials(admission, surface, 0.31, 0.67)
                        })
                        .map(|local| SecondPartials {
                            first: Partials {
                                point: local.point.get(),
                                du: local.du.get(),
                                dv: local.dv.get(),
                            },
                            second: [local.duu.get(), local.duv.get(), local.dvv.get()],
                        }),
                });
                let exact_res = exact_eval.work.evaluate(exact_eval.ctx, |admission| {
                    nurbs_surface_second_partials(admission, surface, 0.31, 0.67)
                });
                assert_eq!(
                    fast_res.is_ok(),
                    exact_res.is_ok(),
                    "rat={rational} allow={allowance}"
                );
                assert_eq!(
                    fast_pass.used(),
                    exact_pass.used(),
                    "rat={rational} allow={allowance}"
                );
                assert_eq!(
                    fast_slice.slice().exhausted(),
                    exact_slice.slice().exhausted(),
                    "rat={rational} allow={allowance}"
                );
            }
        }
    }
}
