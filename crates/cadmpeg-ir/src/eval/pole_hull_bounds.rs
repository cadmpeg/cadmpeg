// SPDX-License-Identifier: Apache-2.0
//! Lower bounds of the distance from a point to a NURBS surface, from the
//! bounding boxes of the poles that state each start node.

use super::admission::{EvaluationAdmission, EvaluationRefusal};
use super::basis;
use crate::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, WeightedPole3};
use crate::math::Point3;
use crate::scalar::FiniteReal;
use crate::units::FinitePoint3;

/// Grid subdivisions per axis for the unseeded coarse start grid.
pub(super) const COARSE_GRID: usize = 8;
/// Nodes per axis on the coarse start grid.
pub(super) const COARSE_AXIS: usize = COARSE_GRID + 1;
/// Total nodes on the coarse start grid (`9 * 9 = 81`).
pub(super) const COARSE_NODES: usize = COARSE_AXIS * COARSE_AXIS;

/// Relative rounding allowance of an evaluated surface point against the
/// hull of the poles that state it.
const EPS_HULL_ROUNDING: f64 = 1.0e-9;

/// State of a surface's coarse-grid hull cache.
pub(super) enum CoarseHullState {
    Unbuilt,
    NoBounds,
    Cached(CoarseHullCache),
}

/// Cached per-surface coarse-grid span work and deduplicated support pole AABBs.
pub(super) struct CoarseHullCache {
    /// Exact sum of `bspline_span` steps across all `COARSE_NODES` `(u, v)` nodes.
    span_work: usize,
    /// Unique `(u_span, v_span)` support pole AABBs (`None` if out of bounds or
    /// any pole has weight `<= 0`). Length is in `1..=COARSE_NODES`.
    boxes: Vec<Option<([f64; 3], [f64; 3])>>,
    /// Maps each coarse node index `0..COARSE_NODES` into `boxes`.
    node_box: [u8; COARSE_NODES],
}

impl CoarseHullCache {
    fn build(
        surface: &NurbsSurface,
        u_degree: usize,
        v_degree: usize,
        u_vals: &[FiniteReal; COARSE_AXIS],
        v_vals: &[FiniteReal; COARSE_AXIS],
    ) -> Option<Self> {
        let mut u_spans = [0_usize; COARSE_AXIS];
        let mut u_steps_sum = 0_usize;
        for (i, u) in u_vals.iter().enumerate() {
            let mut steps = 0_usize;
            let span = basis::bspline_span_counting(
                surface.u_knots(),
                u_degree,
                surface.u_count(),
                u.get(),
                &mut steps,
            )?;
            if span < u_degree {
                return None;
            }
            u_spans[i] = span;
            u_steps_sum = u_steps_sum.checked_add(steps)?;
        }
        let mut v_spans = [0_usize; COARSE_AXIS];
        let mut v_steps_sum = 0_usize;
        for (j, v) in v_vals.iter().enumerate() {
            let mut steps = 0_usize;
            let span = basis::bspline_span_counting(
                surface.v_knots(),
                v_degree,
                surface.v_count(),
                v.get(),
                &mut steps,
            )?;
            if span < v_degree {
                return None;
            }
            v_spans[j] = span;
            v_steps_sum = v_steps_sum.checked_add(steps)?;
        }
        let span_work = u_steps_sum
            .checked_mul(COARSE_AXIS)?
            .checked_add(v_steps_sum.checked_mul(COARSE_AXIS)?)?;

        let (unique_u, nu, u_map) = deduplicate_spans(&u_spans)?;
        let (unique_v, nv, v_map) = deduplicate_spans(&v_spans)?;
        let mut boxes = Vec::with_capacity(nu * nv);
        match surface.pole_grid() {
            NurbsPoleGrid::Polynomial { rows } => {
                for &u_span in &unique_u[..nu] {
                    let u_first = u_span - u_degree;
                    for &v_span in &unique_v[..nv] {
                        let v_first = v_span - v_degree;
                        boxes.push(support_aabb_polynomial(
                            rows,
                            [u_first, u_span],
                            [v_first, v_span],
                        ));
                    }
                }
            }
            NurbsPoleGrid::Rational { rows } => {
                for &u_span in &unique_u[..nu] {
                    let u_first = u_span - u_degree;
                    for &v_span in &unique_v[..nv] {
                        let v_first = v_span - v_degree;
                        boxes.push(support_aabb_rational(
                            rows,
                            [u_first, u_span],
                            [v_first, v_span],
                        ));
                    }
                }
            }
        }
        let nv_u8 = u8::try_from(nv).ok()?;
        let mut node_box = [0_u8; COARSE_NODES];
        for ui in 0..COARSE_AXIS {
            for vi in 0..COARSE_AXIS {
                node_box[ui * COARSE_AXIS + vi] = u_map[ui] * nv_u8 + v_map[vi];
            }
        }
        Some(Self {
            span_work,
            boxes,
            node_box,
        })
    }

    fn eval_bounds(&self, point: Point3, bounds: &mut [f64; COARSE_NODES]) {
        let mut box_dists = [0.0_f64; COARSE_NODES];
        for (dist, aabb) in box_dists.iter_mut().zip(&self.boxes) {
            *dist = match aabb {
                Some((low, high)) => box_distance(*low, *high, point),
                None => 0.0,
            };
        }
        for (bound, &box_idx) in bounds.iter_mut().zip(&self.node_box) {
            *bound = box_dists[usize::from(box_idx)];
        }
    }
}

fn deduplicate_spans(
    spans: &[usize; COARSE_AXIS],
) -> Option<([usize; COARSE_AXIS], usize, [u8; COARSE_AXIS])> {
    let mut unique = [0_usize; COARSE_AXIS];
    let mut count = 0_usize;
    let mut map = [0_u8; COARSE_AXIS];
    for (i, &span) in spans.iter().enumerate() {
        if let Some(pos) = unique[..count].iter().position(|&u| u == span) {
            map[i] = u8::try_from(pos).ok()?;
        } else {
            unique[count] = span;
            map[i] = u8::try_from(count).ok()?;
            count += 1;
        }
    }
    Some((unique, count, map))
}

/// For each coarse start node, writes lower bounds of the distance from `point`
/// to the surface point at that node into `bounds`, using `cache` across
/// queries on the same surface. Returns `Ok(Some(unique_box_count))` when
/// bounds were computed, or `Ok(None)` when no bound is stated.
pub(super) fn coarse_node_lower_bounds_cached<'ctx, 'arena: 'ctx>(
    admission: EvaluationAdmission<'ctx, 'arena>,
    surface: &NurbsSurface,
    cache: &mut CoarseHullState,
    u_vals: &[FiniteReal; COARSE_AXIS],
    v_vals: &[FiniteReal; COARSE_AXIS],
    point: Point3,
    bounds: &mut [f64; COARSE_NODES],
) -> Result<Option<usize>, EvaluationRefusal> {
    if matches!(cache, CoarseHullState::Unbuilt) {
        if surface.u_periodic() || surface.v_periodic() {
            *cache = CoarseHullState::NoBounds;
            return Ok(None);
        }
        let (Ok(u_degree), Ok(v_degree)) = (
            usize::try_from(surface.u_degree()),
            usize::try_from(surface.v_degree()),
        ) else {
            *cache = CoarseHullState::NoBounds;
            return Ok(None);
        };
        if let Some(built) = CoarseHullCache::build(surface, u_degree, v_degree, u_vals, v_vals) {
            *cache = CoarseHullState::Cached(built);
        } else {
            return coarse_node_lower_bounds_exact(
                admission, surface, u_vals, v_vals, point, bounds,
            );
        }
    }

    match cache {
        CoarseHullState::Unbuilt | CoarseHullState::NoBounds => Ok(None),
        CoarseHullState::Cached(hull) => {
            if !super::charges_each_step() && hull.span_work <= admission.work_allowance() {
                admission.work(hull.span_work)?;
                hull.eval_bounds(point, bounds);
                Ok(Some(hull.boxes.len()))
            } else {
                coarse_node_lower_bounds_exact(admission, surface, u_vals, v_vals, point, bounds)
            }
        }
    }
}

/// Exact per-node `bspline_span` and support-box fallback used when
/// `charges_each_step()` is active or the remaining work allowance is tight.
fn coarse_node_lower_bounds_exact<'ctx, 'arena: 'ctx>(
    admission: EvaluationAdmission<'ctx, 'arena>,
    surface: &NurbsSurface,
    u_vals: &[FiniteReal; COARSE_AXIS],
    v_vals: &[FiniteReal; COARSE_AXIS],
    point: Point3,
    bounds: &mut [f64; COARSE_NODES],
) -> Result<Option<usize>, EvaluationRefusal> {
    if surface.u_periodic() || surface.v_periodic() {
        return Ok(None);
    }
    let (Ok(u_degree), Ok(v_degree)) = (
        usize::try_from(surface.u_degree()),
        usize::try_from(surface.v_degree()),
    ) else {
        return Ok(None);
    };
    let mut index = 0_usize;
    for u in u_vals {
        for v in v_vals {
            let Some(u_span) = basis::bspline_span(
                admission,
                surface.u_knots(),
                u_degree,
                surface.u_count(),
                u.get(),
            )?
            else {
                return Ok(None);
            };
            let Some(v_span) = basis::bspline_span(
                admission,
                surface.v_knots(),
                v_degree,
                surface.v_count(),
                v.get(),
            )?
            else {
                return Ok(None);
            };
            let (Some(u_first), Some(v_first)) =
                (u_span.checked_sub(u_degree), v_span.checked_sub(v_degree))
            else {
                return Ok(None);
            };
            bounds[index] =
                support_box_distance(surface, [u_first, u_span], [v_first, v_span], point);
            index += 1;
        }
    }
    Ok(Some(COARSE_NODES))
}

fn support_aabb_polynomial(
    rows: &[Vec<FinitePoint3>],
    u_range: [usize; 2],
    v_range: [usize; 2],
) -> Option<([f64; 3], [f64; 3])> {
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for row in rows.get(u_range[0]..=u_range[1])? {
        for pole in row.get(v_range[0]..=v_range[1])? {
            for (axis, value) in [pole.x, pole.y, pole.z].into_iter().enumerate() {
                low[axis] = low[axis].min(value);
                high[axis] = high[axis].max(value);
            }
        }
    }
    Some((low, high))
}

fn support_aabb_rational(
    rows: &[Vec<WeightedPole3<FinitePoint3>>],
    u_range: [usize; 2],
    v_range: [usize; 2],
) -> Option<([f64; 3], [f64; 3])> {
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for row in rows.get(u_range[0]..=u_range[1])? {
        for pole in row.get(v_range[0]..=v_range[1])? {
            if pole.weight.get() <= 0.0 {
                return None;
            }
            let pt = pole.point;
            for (axis, value) in [pt.x, pt.y, pt.z].into_iter().enumerate() {
                low[axis] = low[axis].min(value);
                high[axis] = high[axis].max(value);
            }
        }
    }
    Some((low, high))
}

/// The distance from `point` to the bounding box of the poles with grid
/// indices in the inclusive ranges, less the rounding allowance, or zero when
/// no bound holds.
fn support_box_distance(
    surface: &NurbsSurface,
    u_range: [usize; 2],
    v_range: [usize; 2],
    point: Point3,
) -> f64 {
    let aabb = match surface.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => support_aabb_polynomial(rows, u_range, v_range),
        NurbsPoleGrid::Rational { rows } => support_aabb_rational(rows, u_range, v_range),
    };
    match aabb {
        Some((low, high)) => box_distance(low, high, point),
        None => 0.0,
    }
}

#[inline]
fn box_distance(low: [f64; 3], high: [f64; 3], point: Point3) -> f64 {
    let coordinates = [point.x, point.y, point.z];
    let mut scale = 1.0_f64;
    let mut squared = 0.0_f64;
    for ((low, high), coordinate) in low.into_iter().zip(high).zip(coordinates) {
        scale = scale.max(low.abs()).max(high.abs()).max(coordinate.abs());
        let excess = (low - coordinate).max(coordinate - high);
        if excess > 0.0 {
            squared += excess * excess;
        }
    }
    let bound = squared.sqrt() - EPS_HULL_ROUNDING * scale;
    if bound.is_finite() && bound > 0.0 {
        bound
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::nurbs::{NurbsSurfaceAxis, NurbsSurfaceLanes};
    use cadmpeg_core::decode::WorkBudget;

    fn multi_span_surface(rational: bool) -> NurbsSurface {
        let u_knots = vec![0.0, 0.0, 0.0, 0.0, 0.4, 0.7, 1.0, 1.0, 1.0, 1.0];
        let v_knots = vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0];
        let mut points = Vec::new();
        for i in 0..6 {
            let mut row = Vec::new();
            for j in 0..4 {
                row.push(Point3::new(
                    f64::from(i) * 2.1,
                    f64::from(j) * 1.7,
                    f64::from(i + j).sin(),
                ));
            }
            points.push(row);
        }
        let weights = rational.then(|| {
            (0..6)
                .map(|i| (0..4).map(|j| 0.5 + 0.25 * f64::from(i + j)).collect())
                .collect()
        });
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(3, u_knots, false),
            NurbsSurfaceAxis::new(2, v_knots, false),
            NurbsSurfaceLanes::new(points, weights),
            false,
        )
        .unwrap()
    }

    #[test]
    fn coarse_hull_cache_matches_uncached_bounds_and_work_charges() {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let grid_vals = |start: f64, end: f64| -> [FiniteReal; COARSE_AXIS] {
            std::array::from_fn(|idx| {
                let idx_f = f64::from(u32::try_from(idx).unwrap());
                crate::math::interpolate(start, end, idx_f / 8.0).unwrap()
            })
        };
        for rational in [false, true] {
            let surface = multi_span_surface(rational);
            let u_vals = grid_vals(0.0, 1.0);
            let v_vals = grid_vals(0.0, 1.0);
            let point = Point3::new(3.5, 2.2, 4.0);
            let mut cache = CoarseHullState::Unbuilt;

            let unlimited = 1_usize << 20;
            let exact_budget = WorkBudget::new(unlimited);
            let mut exact_bounds = [0.0_f64; COARSE_NODES];
            let exact_res =
                EvaluationAdmission::Decode(&ctx).within_work_slice(&exact_budget, |admission| {
                    coarse_node_lower_bounds_exact(
                        admission,
                        &surface,
                        &u_vals,
                        &v_vals,
                        point,
                        &mut exact_bounds,
                    )
                    .map_err(super::super::EvaluationFailure::<()>::from)
                });
            let span_work = unlimited - exact_budget.remaining();
            assert!(span_work > 0);
            assert!(exact_res.is_ok());

            for charge_each in [false, true] {
                crate::eval::tests::CHARGE_EACH_STEP.set(charge_each);
                for budget_limit in (0..=span_work + 5).chain([unlimited]) {
                    let cached_budget = WorkBudget::new(budget_limit);
                    let mut cached_bounds = [0.0_f64; COARSE_NODES];
                    let cached_res = EvaluationAdmission::Decode(&ctx).within_work_slice(
                        &cached_budget,
                        |admission| {
                            coarse_node_lower_bounds_cached(
                                admission,
                                &surface,
                                &mut cache,
                                &u_vals,
                                &v_vals,
                                point,
                                &mut cached_bounds,
                            )
                            .map_err(super::super::EvaluationFailure::<()>::from)
                        },
                    );

                    let uncached_budget = WorkBudget::new(budget_limit);
                    let mut uncached_bounds = [0.0_f64; COARSE_NODES];
                    let uncached_res = EvaluationAdmission::Decode(&ctx).within_work_slice(
                        &uncached_budget,
                        |admission| {
                            coarse_node_lower_bounds_exact(
                                admission,
                                &surface,
                                &u_vals,
                                &v_vals,
                                point,
                                &mut uncached_bounds,
                            )
                            .map_err(super::super::EvaluationFailure::<()>::from)
                        },
                    );
                    assert_eq!(
                        cached_res.is_ok(),
                        uncached_res.is_ok(),
                        "rational={rational} charge_each={charge_each} budget={budget_limit}"
                    );
                    if let Err(err) = uncached_res {
                        assert_eq!(cached_res.unwrap_err(), err);
                    }
                    assert_eq!(
                        cached_budget.remaining(),
                        uncached_budget.remaining(),
                        "rational={rational} charge_each={charge_each} budget={budget_limit}"
                    );
                    assert_eq!(cached_budget.exhausted(), uncached_budget.exhausted());
                    if cached_res.is_ok() {
                        assert_eq!(
                            cached_bounds.map(f64::to_bits),
                            uncached_bounds.map(f64::to_bits)
                        );
                    }
                }
            }
            crate::eval::tests::CHARGE_EACH_STEP.set(false);
        }
    }
}
