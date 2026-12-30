// SPDX-License-Identifier: Apache-2.0
//! Local NURBS surface inversion.

use super::admission::{self, EvaluationRefusal};
use super::decode;
use super::fast_nurbs::LocalSpanPatch;
use super::foot::{definitely_farther, surface_foot, FootAxis, FootJet, FootSearch};
use super::pole_hull_bounds::{CoarseHullState, COARSE_AXIS, COARSE_NODES};
use super::surface_local::{nurbs_surface_first_order, nurbs_surface_point_only};
use super::{finite_or_refusal, nurbs_surface_evaluation_cost, EvaluationFailure, SurfacePartials};
use crate::geometry::nurbs::NurbsSurface;
use crate::identity_hash::FastBuildHasher;
use crate::math::{power_of_two_product, Point2, Point3};
use crate::scalar::ParameterInterval;
use crate::scalar::{power_of_two_bound, ExtendedReal, FiniteReal};
use crate::scalar::{FinitePoint2, FinitePoint3, FiniteVector3};
use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::{DecodeContext, ResourceLimit, WorkBudget};
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::hash::BuildHasherDefault;

pub(super) fn refine_nurbs_surface_parameters(
    ctx: &DecodeContext<'_>,
    surface: &NurbsSurface,
    point: Point3,
    start: FinitePoint2,
    mut span_hint: SpanHint,
    domains: [ParameterInterval; 2],
    budget: &WorkBudget,
) -> Result<Option<(FinitePoint2, FinitePoint3)>, ResourceLimit> {
    finite_or_refusal(
        admission::EvaluationAdmission::Decode(ctx).within_work_slice(budget, |admission| {
            let [u_domain, v_domain] = domains;
            let search = FootSearch {
                axes: [
                    FootAxis::over(u_domain, surface.u_periodic()),
                    FootAxis::over(v_domain, surface.v_periodic()),
                ],
                steps: 32,
                trials: 16,
                reach: 0.0,
            };
            nurbs_surface_foot(
                admission,
                surface,
                point,
                start,
                &mut span_hint,
                &mut None,
                &search,
            )
            .map(|found| found.map(|(uv, pt, _)| (uv, pt)))
            .map_err(EvaluationFailure::<Point3>::from)
        }),
    )
    .map(Option::flatten)
}

type FootWithPartials = (FinitePoint2, FinitePoint3, Option<[FiniteVector3; 2]>);

fn nurbs_surface_foot(
    admission: admission::EvaluationAdmission<'_, '_>,
    surface: &NurbsSurface,
    point: Point3,
    start: FinitePoint2,
    span_hint: &mut SpanHint,
    patch: &mut Option<LocalSpanPatch>,
    search: &FootSearch<2>,
) -> Result<Option<FootWithPartials>, EvaluationRefusal> {
    if let Some(foot) = surface_foot(search, point, start.coordinates(), |[u, v], _| {
        let at = FinitePoint2::from_coordinates(u, v);
        value_or_refusal(nurbs_surface_partials_with_patch(
            admission, surface, at, span_hint, patch,
        ))
        .map(|partials| partials.map(FootJet::from))
    })? {
        let [u, v] = foot.parameters;
        return Ok(Some((
            FinitePoint2::from_coordinates(u, v),
            foot.point,
            foot.partials,
        )));
    }
    nurbs_surface_foot_scaled(admission, surface, point, start, search)
}

fn nurbs_surface_foot_scaled(
    admission: admission::EvaluationAdmission<'_, '_>,
    surface: &NurbsSurface,
    point: Point3,
    start: FinitePoint2,
    search: &FootSearch<2>,
) -> Result<Option<FootWithPartials>, EvaluationRefusal> {
    let mut max_coord = point.x.abs().max(point.y.abs()).max(point.z.abs());
    for u in 0..surface.u_count() {
        for v in 0..surface.v_count() {
            if let Some(pole) = surface.pole(u, v) {
                let p = pole.get();
                max_coord = max_coord.max(p.x.abs()).max(p.y.abs()).max(p.z.abs());
            }
        }
    }
    let min_span = [surface.u_knots().as_slice(), surface.v_knots().as_slice()]
        .into_iter()
        .flat_map(|knots| knots.windows(2))
        .map(|pair| pair[1] - pair[0])
        .filter(|&width| width.is_finite() && width > 0.0)
        .fold(1.0_f64, f64::min);
    let (Some(pole_exp), Some(span_exp)) =
        (power_of_two_bound(max_coord), power_of_two_bound(min_span))
    else {
        return Ok(None);
    };
    let Some(spread) = pole_exp.checked_sub(span_exp) else {
        return Ok(None);
    };
    if spread <= 960 {
        return Ok(None);
    }
    let shift = (spread - 960).min(1020);
    let neg_shift = -shift;
    let mut scaled_surface = surface.clone();
    let Ok(()) = scaled_surface.try_map_control_points(|_, pole| {
        let p = pole.get();
        FinitePoint3::new(Point3::new(
            power_of_two_product(p.x, neg_shift),
            power_of_two_product(p.y, neg_shift),
            power_of_two_product(p.z, neg_shift),
        ))
        .ok_or(())
    }) else {
        return Ok(None);
    };
    let scaled_point = Point3::new(
        power_of_two_product(point.x, neg_shift),
        power_of_two_product(point.y, neg_shift),
        power_of_two_product(point.z, neg_shift),
    );
    let mut scaled_hint = None;
    let mut scaled_patch = None;
    let Some(foot) = surface_foot(search, scaled_point, start.coordinates(), |[u, v], _| {
        let at = FinitePoint2::from_coordinates(u, v);
        value_or_refusal(nurbs_surface_partials_with_patch(
            admission,
            &scaled_surface,
            at,
            &mut scaled_hint,
            &mut scaled_patch,
        ))
        .map(|partials| partials.map(FootJet::from))
    })?
    else {
        return Ok(None);
    };
    let [u, v] = foot.parameters;
    let uv = FinitePoint2::from_coordinates(u, v);
    let Some(unscaled_point) = finite_or_refusal(nurbs_surface_point_with_hint(
        admission, surface, uv, &mut None,
    ))?
    else {
        return Ok(None);
    };
    Ok(Some((uv, unscaled_point, None)))
}

fn value_or_refusal<T, R>(
    evaluation: Result<T, EvaluationFailure<R>>,
) -> Result<Option<T>, EvaluationRefusal> {
    match evaluation {
        Ok(value) => Ok(Some(value)),
        Err(failure) => failure.refusal().map_or(Ok(None), Err),
    }
}

/// Caller-owned scratch for repeated nearest-point inversions on the same
/// [`NurbsSurface`]. Reuses the span hint, local span pole patch, and an
/// unowned coarse sample grid without cloning the surface into TLS.
pub struct NurbsSurfaceNearPointCache<'a> {
    surface: &'a NurbsSurface,
    span_hint: SpanHint,
    patch: Option<LocalSpanPatch>,
    coarse_grid: Option<Box<UnownedCoarseGrid>>,
}

impl<'a> NurbsSurfaceNearPointCache<'a> {
    /// Create an empty inversion cache borrowing `surface`.
    #[must_use]
    pub const fn new(surface: &'a NurbsSurface) -> Self {
        Self {
            surface,
            span_hint: None,
            patch: None,
            coarse_grid: None,
        }
    }
}

struct UnownedCoarseGrid {
    points: [Option<(FinitePoint3, SpanHint)>; COARSE_NODES],
    hull: CoarseHullState,
}

impl UnownedCoarseGrid {
    const fn new() -> Self {
        Self {
            points: [None; COARSE_NODES],
            hull: CoarseHullState::Unbuilt,
        }
    }
}

fn coarse_grid_best_seed(
    admissions: [admission::EvaluationAdmission<'_, '_>; 2],
    surface: &NurbsSurface,
    point: Point3,
    domains: [[f64; 2]; 2],
    grid: &mut UnownedCoarseGrid,
    span_hint: &mut SpanHint,
) -> Result<Option<FinitePoint2>, EvaluationRefusal> {
    const COARSE_GRID_F64: f64 = 8.0;
    let [admission, grid_admission] = admissions;
    let [[u_start, u_end], [v_start, v_end]] = domains;
    let mut u_vals = [FiniteReal::ZERO; COARSE_AXIS];
    for (u_index, slot) in u_vals.iter_mut().enumerate() {
        let Some(u_index) = f64_from_index(u_index) else {
            return Ok(None);
        };
        let Some(u) = crate::scalar::interpolate(u_start, u_end, u_index / COARSE_GRID_F64) else {
            return Ok(None);
        };
        *slot = u;
    }
    let mut v_vals = [FiniteReal::ZERO; COARSE_AXIS];
    for (v_index, slot) in v_vals.iter_mut().enumerate() {
        let Some(v_index) = f64_from_index(v_index) else {
            return Ok(None);
        };
        let Some(v) = crate::scalar::interpolate(v_start, v_end, v_index / COARSE_GRID_F64) else {
            return Ok(None);
        };
        *slot = v;
    }
    let mut bounds = [0.0_f64; COARSE_NODES];
    let hull = grid
        .hull
        .get_or_build(grid_admission, surface, &u_vals, &v_vals)?;
    if let Some(hull) = hull {
        admission.work(hull.box_count())?;
        hull.eval_bounds(point, &mut bounds);
    }
    let mut order: [usize; COARSE_NODES] = std::array::from_fn(|i| i);
    if hull.is_some_and(|hull| hull.box_count() > 1) {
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
        admission.work(1)?;
        let (candidate, spans) = match grid.points[index] {
            Some(known) => known,
            None => {
                let mut spans = None;
                let Some(candidate) = finite_or_refusal(nurbs_surface_point_with_hint(
                    grid_admission,
                    surface,
                    at,
                    &mut spans,
                ))?
                else {
                    return Ok(None);
                };
                *grid.points[index].insert((candidate, spans))
            }
        };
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
            *span_hint = spans;
        }
    }
    Ok(best.map(|(_, at, _)| at))
}

pub(super) fn nurbs_surface_parameter_and_point_near_point(
    admission: admission::EvaluationAdmission<'_, '_>,
    surface: &NurbsSurface,
    point: Point3,
    seed: Option<Point2>,
    mut span_hint: SpanHint,
) -> Result<Option<(FinitePoint2, FinitePoint3)>, ResourceLimit> {
    let best_seed = |domains, span_hint: &mut SpanHint| -> Result<_, EvaluationRefusal> {
        let mut grid = CoarseGrid::take(surface);
        let grid_admission = if grid.surface.is_some() {
            admission::EvaluationAdmission::Standard
        } else {
            admission
        };
        let best = coarse_grid_best_seed(
            [admission, grid_admission],
            surface,
            point,
            domains,
            &mut grid.data,
            span_hint,
        )?;
        grid.keep(surface);
        Ok(best)
    };
    let found = nurbs_surface_near_point(
        admission,
        surface,
        point,
        seed,
        (&mut span_hint, &mut None),
        best_seed,
    )?;
    Ok(found.map(|(uv, pt, _)| (uv, pt)))
}

pub(super) fn nurbs_surface_parameter_and_partials_near_point_cached(
    admission: admission::EvaluationAdmission<'_, '_>,
    cache: &mut NurbsSurfaceNearPointCache<'_>,
    point: Point3,
    seed: Option<Point2>,
) -> Result<Option<FootWithPartials>, ResourceLimit> {
    let surface = cache.surface;
    let coarse_grid = &mut cache.coarse_grid;
    nurbs_surface_near_point(
        admission,
        surface,
        point,
        seed,
        (&mut cache.span_hint, &mut cache.patch),
        |domains, span_hint| {
            let grid = coarse_grid.get_or_insert_with(|| Box::new(UnownedCoarseGrid::new()));
            coarse_grid_best_seed(
                [admission, admission],
                surface,
                point,
                domains,
                grid,
                span_hint,
            )
        },
    )
}

fn restart_near_point(
    admission: admission::EvaluationAdmission<'_, '_>,
    surface: &NurbsSurface,
    point: Point3,
    search: &FootSearch<2>,
    reach: f64,
    (span_hint, patch): (&mut SpanHint, &mut Option<LocalSpanPatch>),
) -> Result<Option<FootWithPartials>, EvaluationRefusal> {
    let (Some(u_deg), Some(v_deg)) = (
        usize::try_from(surface.u_degree()).ok(),
        usize::try_from(surface.v_degree()).ok(),
    ) else {
        return Ok(None);
    };
    let (u_knots, v_knots) = (surface.u_knots().as_slice(), surface.v_knots().as_slice());
    let dense = |knots, deg, count| {
        crate::geometry::nurbs::nonzero_knot_spans(knots, deg, count)
            .is_some_and(|spans| spans.take(COARSE_AXIS).count() == COARSE_AXIS)
    };
    if !dense(u_knots, u_deg, surface.u_count()) && !dense(v_knots, v_deg, surface.v_count()) {
        return Ok(None);
    }
    let mid = |knots: &[f64], first: usize, deg: usize| {
        crate::scalar::interpolate(*knots.get(first + deg)?, *knots.get(first + deg + 1)?, 0.5)
    };
    let mut best_seed: Option<(FinitePoint2, f64)> = None;
    let visited = super::pole_hull_bounds::visit_spans_near(
        surface,
        point,
        reach,
        |count| admission.work(count),
        |[u_first, v_first], current_reach| {
            let Some((u, v)) = mid(u_knots, u_first, u_deg).zip(mid(v_knots, v_first, v_deg))
            else {
                return Ok(());
            };
            let at = FinitePoint2::from_coordinates(u, v);
            admission.work(1)?;
            let Some(candidate) = finite_or_refusal(nurbs_surface_point_with_hint(
                admission, surface, at, span_hint,
            ))?
            else {
                return Ok(());
            };
            let distance = candidate.distance(point);
            if best_seed.is_none_or(|(_, best)| distance < best) {
                best_seed = Some((at, distance));
                if distance.is_finite() && distance < *current_reach {
                    *current_reach = distance;
                }
            }
            Ok(())
        },
    )?;
    let (Some(()), Some((seed, _))) = (visited, best_seed) else {
        return Ok(None);
    };
    nurbs_surface_foot(admission, surface, point, seed, span_hint, patch, search)
}

/// The foot that a search from `seed` reaches, or from the place that
/// `best_seed` gives over the domains of the surface.
fn nurbs_surface_near_point(
    admission: admission::EvaluationAdmission<'_, '_>,
    surface: &NurbsSurface,
    point: Point3,
    seed: Option<Point2>,
    (span_hint, patch): (&mut SpanHint, &mut Option<LocalSpanPatch>),
    best_seed: impl FnOnce(
        [[f64; 2]; 2],
        &mut SpanHint,
    ) -> Result<Option<FinitePoint2>, EvaluationRefusal>,
) -> Result<Option<FootWithPartials>, ResourceLimit> {
    // resource-cap: MAX_ITERATIONS = 4
    const MAX_ITERATIONS: usize = 24;
    // resource-cap: MAX_LINE_SEARCH_STEPS = 4
    const MAX_LINE_SEARCH_STEPS: usize = 12;
    const RESTART_DISTANCE: f64 = 1.0e-6;
    (|| {
        if !point.is_finite() {
            return Ok(None);
        }
        let Some(axes) = FootAxis::over_nurbs(surface) else {
            return Ok(None);
        };
        let [Some(u_domain), Some(v_domain)] = axes.map(FootAxis::domain) else {
            return Ok(None);
        };
        if u_domain[0] >= u_domain[1] || v_domain[0] >= v_domain[1] {
            return Ok(None);
        }
        let start = match seed.and_then(FinitePoint2::new) {
            Some(seed) => {
                let [u, v] = seed.coordinates().map(ExtendedReal::from_finite);
                axes[0]
                    .admit(u)
                    .zip(axes[1].admit(v))
                    .map(|(u, v)| FinitePoint2::from_coordinates(u, v))
            }
            None => best_seed([u_domain, v_domain], span_hint)?,
        };
        let Some(start) = start else {
            return Ok(None);
        };
        let search = FootSearch {
            axes,
            steps: MAX_ITERATIONS,
            trials: MAX_LINE_SEARCH_STEPS,
            reach: 0.0,
        };
        let mut best =
            nurbs_surface_foot(admission, surface, point, start, span_hint, patch, &search)?;
        let best_dist = best.as_ref().map(|(_, pt, _)| pt.distance(point));
        if seed.is_none() && best_dist.is_none_or(|d| d > RESTART_DISTANCE) {
            match restart_near_point(
                admission,
                surface,
                point,
                &search,
                best_dist.unwrap_or(f64::INFINITY),
                (span_hint, patch),
            ) {
                Ok(Some(candidate))
                    if best_dist.is_none_or(|prev| candidate.1.distance(point) < prev) =>
                {
                    best = Some(candidate);
                }
                Ok(_) | Err(EvaluationRefusal::WorkExhausted) => {}
                Err(limit @ EvaluationRefusal::ResourceLimit(_)) => return Err(limit),
            }
        }
        Ok(best)
    })()
    .or_else(EvaluationRefusal::absent)
}

const KEPT_SURFACE_POLES: usize = 1 << 12;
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

struct CoarseGrids {
    grids: HashMap<usize, Box<CoarseGrid>, FastBuildHasher>,
    poles: usize,
}

struct CoarseGrid {
    surface: Option<(NurbsSurface, usize)>,
    data: UnownedCoarseGrid,
}

impl CoarseGrid {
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
                data: UnownedCoarseGrid::new(),
            })
        })
    }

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

    fn poles(&self) -> usize {
        self.surface.as_ref().map_or(0, |(_, poles)| *poles)
    }
}

type SpanHint = Option<[usize; 2]>;

pub(super) fn nurbs_surface_point_with_hint(
    admission: admission::EvaluationAdmission<'_, '_>,
    surface: &NurbsSurface,
    at: FinitePoint2,
    span_hint: &mut SpanHint,
) -> Result<FinitePoint3, EvaluationFailure<Point3>> {
    let scratch = decode::Scratch::new(admission);
    let result = scratch
        .admission
        .independent_cost(nurbs_surface_evaluation_cost(surface))
        .and_then(|()| {
            let [x, y, z] = nurbs_surface_point_only(&scratch, surface, at.u, at.v, span_hint)?;
            Ok(FinitePoint3::from_coordinates(x, y, z))
        });
    scratch.settle(result)
}

/// The surface point at `at` with its first partials, from one pass, reusing
/// a cached local span patch across iterates.
fn nurbs_surface_partials_with_patch(
    admission: admission::EvaluationAdmission<'_, '_>,
    surface: &NurbsSurface,
    at: FinitePoint2,
    span_hint: &mut SpanHint,
    patch: &mut Option<LocalSpanPatch>,
) -> Result<SurfacePartials<FinitePoint3, FiniteVector3>, EvaluationFailure<Point3>> {
    let scratch = decode::Scratch::new(admission);
    let result = nurbs_surface_first_order(&scratch, surface, at.u, at.v, span_hint, Some(patch))
        .and_then(super::SurfaceFirstOrder::partials);
    scratch.settle(result)
}
