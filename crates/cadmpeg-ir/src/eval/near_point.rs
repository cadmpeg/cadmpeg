// SPDX-License-Identifier: Apache-2.0
//! Local NURBS surface inversion that reuses the local evaluations it
//! repeats.

use super::admission::{self, EvaluationRefusal};
use super::decode;
use super::pole_hull_bounds::{self, CoarseHullState, COARSE_AXIS, COARSE_NODES};
use super::surface_local::{
    nurbs_surface_first_order_with_hint, nurbs_surface_point_only_with_hint,
};
use super::{finite_or_refusal, nurbs_surface_evaluation_cost, EvaluationFailure, SurfacePartials};
use crate::geometry::nurbs::NurbsSurface;
use crate::index::FastBuildHasher;
use crate::math::solve::least_squares_step;
use crate::math::{Point2, Point3, Vector3};
use crate::scalar::{ExtendedReal, FiniteReal};
use crate::units::{FinitePoint2, FinitePoint3, FiniteVector3};
use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::{DecodeContext, ResourceLimit, WorkBudget};
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::hash::BuildHasherDefault;

/// `known` is a paid evaluation that may be the one at the start.
pub(super) fn refine_nurbs_surface_parameters(
    ctx: &DecodeContext<'_>,
    surface: &NurbsSurface,
    point: Point3,
    start: FinitePoint2,
    known: Option<PaidLocal>,
    [u_domain, v_domain]: [super::ParameterInterval; 2],
    budget: &WorkBudget,
) -> Result<Option<(FinitePoint2, FinitePoint3)>, ResourceLimit> {
    let distance = |position: Point3| position.distance(point);
    let [start_u, start_v] = start.coordinates();
    let mut parameters = FinitePoint2::from_coordinates(
        u_domain.project_axis(surface.u_periodic(), ExtendedReal::from_finite(start_u)),
        v_domain.project_axis(surface.v_periodic(), ExtendedReal::from_finite(start_v)),
    );
    let mut last_position: Option<FinitePoint3> = None;
    let mut span_hint = known.and_then(|local| local.spans);
    for _ in 0..32 {
        let mut current_local = None;
        let Some(partials) = finite_or_refusal(
            admission::EvaluationAdmission::Decode(ctx).within_work_slice(budget, |admission| {
                let (partials, local) =
                    nurbs_surface_partials_paid(admission, surface, parameters, &mut span_hint);
                current_local = local;
                partials
            }),
        )?
        else {
            return Ok(None);
        };
        let position = partials.point;
        last_position = Some(position);
        let residual = Vector3::new(
            position.x - point.x,
            position.y - point.y,
            position.z - point.z,
        );
        let Some((step_u, step_v)) = fast_gauss_newton_step(partials.du, partials.dv, residual)
        else {
            break;
        };
        let current_distance = distance(position.get());
        let [u, v] = parameters.coordinates();
        let mut scale = FiniteReal::ONE;
        let mut accepted = None;
        for _ in 0..16 {
            let candidate = FinitePoint2::from_coordinates(
                u_domain.project_axis(
                    surface.u_periodic(),
                    ExtendedReal::stepped(u, scale, step_u),
                ),
                v_domain.project_axis(
                    surface.v_periodic(),
                    ExtendedReal::stepped(v, scale, step_v),
                ),
            );
            let mut candidate_local = None;
            let Some(candidate_position) = finite_or_refusal(
                admission::EvaluationAdmission::Decode(ctx).within_work_slice(
                    budget,
                    |admission| {
                        let (position, local) = nurbs_surface_point_paid_only(
                            admission,
                            surface,
                            candidate,
                            current_local.map(|l| l.paid),
                            span_hint,
                        )?;
                        candidate_local = local;
                        Ok(position)
                    },
                ),
            )?
            else {
                return Ok(None);
            };
            if distance(candidate_position.get()) <= current_distance {
                accepted = Some((candidate, candidate_position));
                if let Some(spans) = candidate_local.and_then(|local| local.spans) {
                    span_hint = Some(spans);
                }
                break;
            }
            scale = scale.halved();
        }
        let Some((candidate, candidate_position)) = accepted else {
            break;
        };
        let (moved_u, moved_v) = (candidate.u - parameters.u, candidate.v - parameters.v);
        parameters = candidate;
        last_position = Some(candidate_position);
        if moved_u.abs()
            <= super::EPS_EVAL_REFINE_NURBS_SURFACE_PARAMETERS_E12 * (1.0 + parameters.u.abs())
            && moved_v.abs()
                <= super::EPS_EVAL_REFINE_NURBS_SURFACE_PARAMETERS_E12 * (1.0 + parameters.v.abs())
        {
            break;
        }
    }
    Ok(last_position.map(|position| (parameters, position)))
}

/// [`super::nurbs_surface_parameter_near_point`], with the paid point
/// evaluation at the candidate when it has one. `start` is a paid point that
/// may be the one at the seed.
pub(super) fn nurbs_surface_parameter_near_point_keeping(
    admission: admission::EvaluationAdmission<'_, '_>,
    surface: &NurbsSurface,
    point: Point3,
    seed: Option<Point2>,
    start: Option<PaidLocal>,
) -> Result<Option<(FinitePoint2, Option<PaidLocal>)>, ResourceLimit> {
    const COARSE_GRID_F64: f64 = 8.0;
    // resource-cap: MAX_ITERATIONS = 4
    const MAX_ITERATIONS: usize = 24;
    // resource-cap: MAX_LINE_SEARCH_STEPS = 4
    const MAX_LINE_SEARCH_STEPS: usize = 12;
    (|| -> Result<Option<(FinitePoint2, Option<PaidLocal>)>, EvaluationRefusal> {
        if !point.is_finite() {
            return Ok(None);
        }
        let Some(u_degree) = usize::try_from(surface.u_degree()).ok() else {
            return Ok(None);
        };
        let Some(v_degree) = usize::try_from(surface.v_degree()).ok() else {
            return Ok(None);
        };
        let u_count = surface.u_count();
        let v_count = surface.v_count();
        let Some(u_domain) = surface.u_knots().span(u_degree, u_count) else {
            return Ok(None);
        };
        let Some(v_domain) = surface.v_knots().span(v_degree, v_count) else {
            return Ok(None);
        };
        let [u_start, u_end] = u_domain.endpoints();
        let [v_start, v_end] = v_domain.endpoints();
        if u_start >= u_end || v_start >= v_end {
            return Ok(None);
        }
        let mut accepted_local = None;
        let mut parameters = match seed.and_then(FinitePoint2::new) {
            Some(seed) => {
                accepted_local = start;
                let [seed_u, seed_v] = seed.coordinates();
                FinitePoint2::from_coordinates(
                    u_domain.project_axis(surface.u_periodic(), ExtendedReal::from_finite(seed_u)),
                    v_domain.project_axis(surface.v_periodic(), ExtendedReal::from_finite(seed_v)),
                )
            }
            None => {
                let mut u_vals = [FiniteReal::ZERO; COARSE_AXIS];
                for (u_index, slot) in u_vals.iter_mut().enumerate() {
                    let Some(u_index) = f64_from_index(u_index) else {
                        return Ok(None);
                    };
                    let Some(u) =
                        crate::math::interpolate(u_start, u_end, u_index / COARSE_GRID_F64)
                    else {
                        return Ok(None);
                    };
                    *slot = u;
                }
                let mut v_vals = [FiniteReal::ZERO; COARSE_AXIS];
                for (v_index, slot) in v_vals.iter_mut().enumerate() {
                    let Some(v_index) = f64_from_index(v_index) else {
                        return Ok(None);
                    };
                    let Some(v) =
                        crate::math::interpolate(v_start, v_end, v_index / COARSE_GRID_F64)
                    else {
                        return Ok(None);
                    };
                    *slot = v;
                }
                let mut grid = CoarseGrid::take(surface);
                // A node whose lower bound exceeds the best distance found
                // cannot be the first minimum, so it is not evaluated.
                let mut bounds = [0.0_f64; COARSE_NODES];
                let box_count = pole_hull_bounds::coarse_node_lower_bounds_cached(
                    admission,
                    surface,
                    &mut grid.hull,
                    &u_vals,
                    &v_vals,
                    point,
                    &mut bounds,
                )?;
                let mut order: [usize; COARSE_NODES] = std::array::from_fn(|i| i);
                if matches!(box_count, Some(count) if count > 1) {
                    order.sort_by(|left, right| {
                        bounds[*left]
                            .total_cmp(&bounds[*right])
                            .then(left.cmp(right))
                    });
                }
                let mut best: Option<(usize, FinitePoint2, f64)> = None;
                for index in order {
                    if best.is_some_and(|(_, _, best_distance)| bounds[index] > best_distance) {
                        break;
                    }
                    let u = u_vals[index / COARSE_AXIS];
                    let v = v_vals[index % COARSE_AXIS];
                    let at = FinitePoint2::from_coordinates(u, v);
                    let known = grid.points[index];
                    let Some((candidate, local)) = finite_or_refusal(
                        nurbs_surface_point_paid_only(admission, surface, at, known, None),
                    )?
                    else {
                        return Ok(None);
                    };
                    if let Some(local) = local {
                        grid.points[index] = Some(local.paid);
                    }
                    if let Some((_, _, best_distance)) = best {
                        if definitely_farther(candidate.get(), point, best_distance) {
                            continue;
                        }
                    }
                    let distance = candidate.distance(point);
                    if best.is_none_or(|(best_index, _, best_distance)| {
                        match distance.partial_cmp(&best_distance) {
                            Some(Ordering::Less) => true,
                            Some(Ordering::Equal) => index < best_index,
                            _ => false,
                        }
                    }) {
                        best = Some((index, at, distance));
                        accepted_local = local;
                    }
                }
                grid.keep(surface);
                let Some((_, best, _)) = best else {
                    return Ok(None);
                };
                best
            }
        };
        let distance = |left: Point3| left.distance(point);
        // Without a work charge to keep, a candidate at the current
        // parameters, which no step accepts, is not evaluated again.
        let sliced = matches!(admission, admission::EvaluationAdmission::WorkSlice(_));
        let mut span_hint = accepted_local.and_then(|local| local.spans);
        let mut last_local: Option<PaidLocal> = accepted_local;
        for _ in 0..MAX_ITERATIONS {
            let (partials, current_local) =
                nurbs_surface_partials_paid(admission, surface, parameters, &mut span_hint);
            let Some(partials) = finite_or_refusal(partials)? else {
                return Ok(None);
            };
            let current_distance = distance(partials.point.get());
            if current_distance == 0.0 {
                return Ok(Some((parameters, current_local.or(accepted_local))));
            }
            let residual = Vector3::new(
                partials.point.x - point.x,
                partials.point.y - point.y,
                partials.point.z - point.z,
            );
            let Some((step_u, step_v)) = fast_gauss_newton_step(partials.du, partials.dv, residual)
            else {
                last_local = current_local;
                break;
            };
            let du = partials.du.get();
            let dv = partials.dv.get();
            let move_x = du.x * step_u.get() + dv.x * step_v.get();
            let move_y = du.y * step_u.get() + dv.y * step_v.get();
            let move_z = du.z * step_u.get() + dv.z * step_v.get();
            let move_sq = move_x * move_x + move_y * move_y + move_z * move_z;
            let point_scale = 1.0_f64
                .max(partials.point.x.abs())
                .max(partials.point.y.abs())
                .max(partials.point.z.abs());
            let tiny_tol = 1.0e-13 * point_scale;
            let tiny_step =
                point_scale <= 1.0e100 && move_sq.is_finite() && move_sq <= tiny_tol * tiny_tol;
            let [u, v] = parameters.coordinates();
            let mut scale = FiniteReal::ONE;
            let mut accepted = false;
            accepted_local = None;
            for step_index in 0..MAX_LINE_SEARCH_STEPS {
                let candidate = FinitePoint2::from_coordinates(
                    u_domain.project_axis(
                        surface.u_periodic(),
                        ExtendedReal::stepped(u, scale, step_u),
                    ),
                    v_domain.project_axis(
                        surface.v_periodic(),
                        ExtendedReal::stepped(v, scale, step_v),
                    ),
                );
                if !sliced
                    && candidate.u.to_bits() == parameters.u.to_bits()
                    && candidate.v.to_bits() == parameters.v.to_bits()
                {
                    if step_index == 0 {
                        break;
                    }
                    scale = scale.halved();
                    continue;
                }
                let Some((candidate_point, local)) = finite_or_refusal(
                    nurbs_surface_point_paid_only(admission, surface, candidate, None, span_hint),
                )?
                else {
                    return Ok(None);
                };
                if !definitely_farther(candidate_point.get(), point, current_distance)
                    && distance(candidate_point.get()) < current_distance
                {
                    parameters = candidate;
                    accepted_local = local;
                    if let Some(spans) = local.and_then(|local| local.spans) {
                        span_hint = Some(spans);
                    }
                    accepted = true;
                    break;
                }
                if tiny_step {
                    break;
                }
                scale = scale.halved();
            }
            last_local = current_local;
            if !accepted {
                break;
            }
        }
        Ok(Some((parameters, accepted_local.or(last_local))))
    })()
    .or_else(EvaluationRefusal::absent)
}

/// Solve the normal-range 2×2 Gauss-Newton system directly in IEEE-754
/// binary64, avoiding `ExactSignedSum` stalls when `du · r ≈ 0` at
/// convergence. Falls back to [`least_squares_step`] for extreme scales or
/// ill-conditioned Jacobians.
#[inline]
fn fast_gauss_newton_step(
    du: FiniteVector3,
    dv: FiniteVector3,
    residual: Vector3,
) -> Option<(FiniteReal, FiniteReal)> {
    let (du_v, dv_v) = (du.get(), dv.get());
    let du_s = du_v.x.abs().max(du_v.y.abs()).max(du_v.z.abs());
    let dv_s = dv_v.x.abs().max(dv_v.y.abs()).max(dv_v.z.abs());
    let res_s = residual.x.abs().max(residual.y.abs()).max(residual.z.abs());
    if (1.0e-100..=1.0e100).contains(&du_s)
        && (1.0e-100..=1.0e100).contains(&dv_s)
        && res_s <= 1.0e100
    {
        if res_s == 0.0 {
            return Some((FiniteReal::ZERO, FiniteReal::ZERO));
        }
        let juu = du_v.dot(du_v);
        let juv = du_v.dot(dv_v);
        let jvv = dv_v.dot(dv_v);
        let j_det = juu * jvv - juv * juv;
        if j_det > 1.0e-14 * (juu * jvv) {
            let gu = du_v.dot(residual);
            let gv = dv_v.dot(residual);
            let step_u = (jvv * gu - juv * gv) / j_det;
            let step_v = (juu * gv - juv * gu) / j_det;
            if let (Some(step_u), Some(step_v)) = (FiniteReal::new(step_u), FiniteReal::new(step_v))
            {
                return Some((step_u, step_v));
            }
        }
    }
    least_squares_step(du, dv, residual)
}

/// Returns `true` only when `a.distance(b) > threshold` strictly in IEEE-754
/// arithmetic, avoiding `portable_hypot` on clearly rejected candidates.
#[inline]
fn definitely_farther(a: Point3, b: Point3, threshold: f64) -> bool {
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

/// The most poles of one surface whose coarse grid a thread keeps. A larger
/// surface takes longer to compare than its grid takes to evaluate.
const KEPT_SURFACE_POLES: usize = 1 << 12;
/// The most poles of all the surfaces whose coarse grids a thread keeps.
const KEPT_POLES: usize = 1 << 16;

thread_local! {
    static COARSE_GRIDS: RefCell<CoarseGrids> = const {
        RefCell::new(CoarseGrids {
            grids: HashMap::with_hasher(BuildHasherDefault::new()),
            poles: 0,
        })
    };
}

fn clear_coarse_grids() {
    COARSE_GRIDS.with(|grids| {
        let mut grids = grids.borrow_mut();
        grids.grids.clear();
        grids.grids.shrink_to_fit();
        grids.poles = 0;
    });
}

/// The coarse grids one thread keeps, by the address of the surface each was
/// last searched on.
struct CoarseGrids {
    grids: HashMap<usize, Box<CoarseGrid>, FastBuildHasher>,
    /// The poles of the surfaces in `grids`.
    poles: usize,
}

/// A surface's points and hull cache at the coarse start nodes, so that
/// searches from no seed on one surface evaluate each node once.
struct CoarseGrid {
    /// A copy of the surface with its pole count, or `None` for a surface
    /// too large to keep.
    surface: Option<(NurbsSurface, usize)>,
    /// By node index; `None` for a node not evaluated yet.
    points: [Option<PaidPoint>; COARSE_NODES],
    /// Cached deduplicated support pole AABBs and span work.
    hull: CoarseHullState,
}

impl CoarseGrid {
    /// This thread's grid of `surface`, or an empty one.
    fn take(surface: &NurbsSurface) -> Box<Self> {
        let kept = COARSE_GRIDS.with(|grids| {
            let mut grids = grids.borrow_mut();
            let grid = grids.grids.remove(&std::ptr::from_ref(surface).addr())?;
            grids.poles -= grid.poles();
            Some(grid)
        });
        kept.filter(|grid| {
            grid.surface
                .as_ref()
                .is_some_and(|(kept, _)| kept == surface)
        })
        .unwrap_or_else(|| {
            Box::new(Self {
                surface: surface
                    .u_count()
                    .checked_mul(surface.v_count())
                    .filter(|poles| *poles <= KEPT_SURFACE_POLES)
                    .map(|poles| (surface.clone(), poles)),
                points: [None; COARSE_NODES],
                hull: CoarseHullState::Unbuilt,
            })
        })
    }

    /// Keep this grid of `surface` for the next search on it.
    fn keep(self: Box<Self>, surface: &NurbsSurface) {
        static REGISTER_CLEANUP: std::sync::Once = std::sync::Once::new();
        if self.surface.is_none() {
            return;
        }
        REGISTER_CLEANUP.call_once(|| {
            cadmpeg_core::parallelism::register_worker_idle_cleanup(clear_coarse_grids);
        });
        let poles = self.poles();
        COARSE_GRIDS.with(|grids| {
            let mut grids = grids.borrow_mut();
            if grids.poles + poles > KEPT_POLES {
                grids.grids.clear();
                grids.poles = 0;
            }
            grids.poles += poles;
            if let Some(replaced) = grids.grids.insert(std::ptr::from_ref(surface).addr(), self) {
                grids.poles -= replaced.poles();
            }
        });
    }

    /// The poles of the kept copy of the surface.
    fn poles(&self) -> usize {
        self.surface.as_ref().map_or(0, |(_, poles)| *poles)
    }
}

/// A NURBS surface point at the parameters it was asked for, with the steps
/// its evaluation charged a counting work slice.
#[derive(Clone, Copy)]
pub(super) struct PaidPoint {
    at: [u64; 2],
    point: FinitePoint3,
    /// `None` under an admission that counts no steps.
    work: Option<usize>,
}

impl PaidPoint {
    /// Charge, in one step, what the evaluation at `at` would charge, when
    /// this is that evaluation and the slice can pay each of its charges.
    fn pay_again(&self, scratch: &decode::Scratch<'_, '_>, at: FinitePoint2) -> bool {
        if super::charges_each_step() {
            return false;
        }
        if self.at != [at.u.to_bits(), at.v.to_bits()]
            || self.work.is_some() != scratch.admission.counted_work().is_some()
        {
            return false;
        }
        let work = self.work.unwrap_or(0);
        if !scratch.can_pay(work) {
            return false;
        }
        if work > 0 {
            scratch.work(work);
        }
        true
    }
}

/// A paid point evaluation with its optional NURBS span hint, replacing the
/// 392-byte `KeptLocal` across `near_point` and `eval`.
#[derive(Clone, Copy)]
pub(super) struct PaidLocal {
    pub(super) paid: PaidPoint,
    pub(super) spans: Option<[usize; 2]>,
}

/// Point-only NURBS surface evaluation reusing `known` when it matches `at`
/// without constructing `FastPointCache` or `NurbsSurfaceLocal`.
pub(super) fn nurbs_surface_point_paid_only(
    admission: admission::EvaluationAdmission<'_, '_>,
    surface: &NurbsSurface,
    at: FinitePoint2,
    known: Option<PaidPoint>,
    span_hints: Option<[usize; 2]>,
) -> Result<(FinitePoint3, Option<PaidLocal>), EvaluationFailure<Point3>> {
    if let Some(paid) = known {
        if !super::charges_each_step()
            && admission.independent_work_slice().is_none()
            && paid.at == [at.u.to_bits(), at.v.to_bits()]
            && paid.work.is_some() == admission.counted_work().is_some()
            && admission.refusal().is_none()
        {
            let work = paid.work.unwrap_or(0);
            if work <= admission.work_allowance()
                && (paid.work.is_none() || admission.work(work).is_ok())
            {
                return Ok((paid.point, None));
            }
        }
    }
    let scratch = decode::Scratch::new(admission);
    let result = scratch
        .admission
        .independent_cost(nurbs_surface_evaluation_cost(surface))
        .and_then(
            |()| match known.filter(|known| known.pay_again(&scratch, at)) {
                Some(known) => Ok((known.point, None)),
                None => {
                    let before = scratch.admission.counted_work();
                    let ([x, y, z], spans) = nurbs_surface_point_only_with_hint(
                        &scratch, surface, at.u, at.v, span_hints,
                    )?;
                    let work = before
                        .zip(scratch.admission.counted_work())
                        .map(|(before, after)| after - before);
                    let point = FinitePoint3::from_coordinates(x, y, z);
                    Ok((
                        point,
                        Some(PaidLocal {
                            paid: PaidPoint {
                                at: [at.u.to_bits(), at.v.to_bits()],
                                point,
                                work,
                            },
                            spans,
                        }),
                    ))
                }
            },
        );
    scratch.settle(result)
}

type FinitePartials =
    Result<SurfacePartials<FinitePoint3, FiniteVector3>, EvaluationFailure<Point3>>;

/// Single-pass `ORDER = 1` NURBS surface partials evaluation updating
/// `span_hint` without building `FastPointCache` or `NurbsSurfaceLocal`.
pub(super) fn nurbs_surface_partials_paid(
    admission: admission::EvaluationAdmission<'_, '_>,
    surface: &NurbsSurface,
    at: FinitePoint2,
    span_hint: &mut Option<[usize; 2]>,
) -> (FinitePartials, Option<PaidLocal>) {
    let scratch = decode::Scratch::new(admission);
    let mut local = None;
    let result = (|| {
        let partials =
            nurbs_surface_first_order_with_hint(&scratch, surface, at.u, at.v, span_hint)?
                .partials()?;
        // Only record a reusable `PaidPoint` when uncounted; under a counting
        // slice the follow-up point lookup re-evaluates and pays exact work.
        let paid = PaidPoint {
            at: [at.u.to_bits(), at.v.to_bits()],
            point: partials.point,
            work: None,
        };
        local = Some(PaidLocal {
            paid,
            spans: *span_hint,
        });
        Ok(partials)
    })();
    (scratch.settle(result), local)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn definitely_farther_never_false_positives() {
        let origin = Point3::new(0.0, 0.0, 0.0);
        let scales = [
            0.0,
            f64::MIN_POSITIVE * 0.25,
            1.0e-120,
            1.0e-10,
            1.0,
            1.0e120,
            1.0e200,
        ];
        for scale in scales {
            for (dx, dy, dz) in [
                (scale, 0.0, 0.0),
                (scale, scale, 0.0),
                (scale, scale, scale),
                (0.5 * scale, 0.8 * scale, 0.9 * scale),
                (
                    scale * 0.577_350_269_189_625_8,
                    scale * 0.577_350_269_189_625_8,
                    scale * 0.577_350_269_189_625_8,
                ),
            ] {
                let candidate = Point3::new(dx, dy, dz);
                let dist = candidate.distance(origin);
                if dist.is_finite() {
                    for threshold in [
                        dist.next_down().next_down(),
                        dist.next_down(),
                        dist,
                        dist.next_up(),
                        dist.next_up().next_up(),
                    ] {
                        if threshold >= 0.0 && definitely_farther(candidate, origin, threshold) {
                            assert!(
                                dist > threshold,
                                "false positive at scale={scale} dist={dist:e} threshold={threshold:e}"
                            );
                        }
                    }
                }
                for special in [f64::INFINITY, f64::NAN] {
                    assert!(!definitely_farther(candidate, origin, special));
                }
            }
        }
        let overflow = Point3::new(1.0e308, 1.0e308, 1.0e308);
        assert!(definitely_farther(overflow, origin, 1.0e300));
        assert!(!definitely_farther(overflow, origin, f64::INFINITY));
        assert!(!definitely_farther(overflow, origin, f64::NAN));
    }
}
