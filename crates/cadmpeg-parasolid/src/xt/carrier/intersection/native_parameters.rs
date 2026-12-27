// SPDX-License-Identifier: Apache-2.0
//! The native parameters of a chart that stores points alone (`xyz3`).
//!
//! Consecutive parameters differ by the chord times a scale. The scale starts
//! as `base_scale`, and at each inner point it changes by the ratio of the
//! cosines that the tangent of the curve makes there with the chord before and
//! the chord after the point (`parasolid.md` §6.3). The chart stores no
//! tangent, so it comes from the two supports: it is square to both normals.
//!
//! Where a rolling-ball blend touches a support of its own, the two normals
//! are one, and the tangent comes from the ball. The ball centre is at the
//! radius from both supports of the blend, so it moves square to both contact
//! normals, and the contact follows it over the curved support.

use std::cell::RefCell;
use std::collections::btree_map::{BTreeMap, Entry};
use std::collections::VecDeque;
use std::sync::Arc;

use cadmpeg_core::decode::{u64_from_index, ResourceLimit};
use cadmpeg_ir::eval::foot::FootJet;
use cadmpeg_ir::eval::normal_pair::NormalPair;
use cadmpeg_ir::eval::{analytic_surface_parameters_solved, finite_or_refusal};
use cadmpeg_ir::geometry::blends::{BlendCrossSection, BlendRadiusLaw};
use cadmpeg_ir::geometry::nurbs::NurbsPoles3;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};

use super::chart_samples::distance_past;
use crate::xt::carrier::geometry_work::{
    GeometryWorkBudget, CHART_POINT_GEOMETRY_WORK, CHART_START_GEOMETRY_WORK,
};
use crate::xt::carrier::offset::{
    coarse_model_surface_parameters, model_surface_foot_by, model_surface_jet,
    surface_parameter_domain_with_index,
};
use crate::xt::carrier::pcurves::surface_parameters_for_fit_with_index_and_budget;
use crate::xt::emitted::carrier::LINEAR_RESOLUTION_MM;
use crate::xt::emitted::replay_solves::{CompactInputKey, KeySink, ReplaySolves};

/// The smallest sine between two support normals that gives a tangent.
const MIN_SUPPORT_SINE: f64 = 1.0e-4;
/// The smallest cosine between a tangent and a chord beside its point.
const MIN_CHORD_COSINE: f64 = 0.5;
/// Steps allowed for one ball centre.
// resource-cap: MAX_CENTER_STEPS = 4
const MAX_CENTER_STEPS: usize = 64;
/// Distance between successive centres at which a centre has converged.
const CENTER_STEP_MM: f64 = 1.0e-10;
/// Length of the steps between which the rounding of the feet can hold a centre,
/// per millimetre of its distance from the target and at least for one.
const CENTER_ROUNDING: f64 = 1.0e-7;
/// Share of the ball radius over which a normal or a tangent is differenced.
const DIFFERENCE_SHARE: f64 = 1.0e-4;
/// Blends that one support may nest.
// resource-cap: MAX_NESTED_BLENDS = 4
const MAX_NESTED_BLENDS: usize = 4;
/// Offsets that one support may nest.
// resource-cap: MAX_NESTED_OFFSETS = 4
const MAX_NESTED_OFFSETS: usize = 8;
/// Searches allowed for one foot, each from the foot before.
// resource-cap: MAX_FOOT_SEARCHES = 4
const MAX_FOOT_SEARCHES: usize = 8;
/// Geometry work allowed for a complete search of a surface.
const START_SEARCH_WORK: usize = 1 << 15;
/// Share of its distance by which the start of a foot search may miss.
const REACH_SLACK: f64 = 0.25;
/// Evaluations of one surface that a search holds for the next.
const KEPT_JETS: usize = 4;
/// Samples of a spine without poles that start a centre search.
const SPINE_SAMPLES: u32 = 64;

/// The place of a support nearest a target, with its unit normal there.
#[derive(Clone)]
struct Foot {
    point: Point3,
    normal: Vector3,
    place: Place,
}

#[derive(Clone)]
enum Place {
    /// Surface parameters and first partials.
    Surface(Point2, [Vector3; 2]),
    /// The ball whose surface holds the foot.
    Ball(Box<Ball>),
}

/// One position of the rolling ball: its centre, its contacts with both
/// supports, and the unit direction in which the centre moves.
#[derive(Clone)]
struct Ball {
    center: Point3,
    contacts: [Foot; 2],
    direction: Vector3,
}

/// What a constant-radius rolling-ball blend states.
#[derive(Clone)]
struct Rolling {
    supports: [SurfaceId; 2],
    radius: f64,
    spine: Option<CurveId>,
}

type Found<T> = Result<Option<T>, ResourceLimit>;

/// `value`, or an early `None`.
macro_rules! some {
    ($value:expr) => {
        match $value {
            Some(value) => value,
            None => return Ok(None),
        }
    };
}

/// The native parameter of each point of `chart` on `supports`. `None` when the
/// supports give no tangent at one of its inner points.
///
/// # Errors
///
/// Propagates the resource refusal of a support evaluation.
pub(crate) fn native_chart_parameters(
    index: &ModelIndex<'_>,
    supports: [&SurfaceId; 2],
    chart: &PointChart,
    budget: &GeometryWorkBudget<'_>,
) -> Found<Vec<f64>> {
    Ok(search(index, supports, chart, budget, |_| true)?
        .0
        .and_then(|tangents| chart.parameters(&tangents)))
}

/// [`native_chart_parameters`], reused from another decode of the site that
/// `solves` holds. A reused result takes no work. A search that reads the rail
/// order of a blend is not shared, because each decode notes that order.
///
/// # Errors
///
/// Propagates the resource refusal of a support evaluation.
pub(crate) fn shared_chart_parameters(
    solves: Option<&ReplaySolves>,
    index: &ModelIndex<'_>,
    supports: [&SurfaceId; 2],
    chart: &PointChart,
    budget: &GeometryWorkBudget<'_>,
) -> Found<Arc<[f64]>> {
    let Some(solves) = solves else {
        return Ok(native_chart_parameters(index, supports, chart, budget)?.map(Arc::from));
    };
    let mut unshared = None;
    let solved = solves.point_chart(budget.ctx, chart_key(index, supports, chart), || {
        let (tangents, orders) = search(index, supports, chart, budget, |_| true).map_err(Some)?;
        let parameters = tangents.and_then(|tangents| chart.parameters(&tangents));
        let parameters = parameters.map(Arc::from);
        // The search noted the rail order of a blend for this decode, which
        // the key does not hold.
        if orders {
            unshared = Some(parameters);
            return Err(None);
        }
        // The work left to this decode decided the result.
        if budget.exhausted() {
            return Err(None);
        }
        Ok(parameters)
    });
    match solved {
        Ok(parameters) => Ok(parameters),
        Err(None) => Ok(unshared.flatten()),
        Err(Some(limit)) => Err(limit),
    }
}

/// Speculative point-chart solve produced inside a worker fork before
/// sequential commit into the caller's budget and shared cache.
struct ForkPointChartSolve {
    parameters: Option<Arc<[f64]>>,
    work_used: usize,
    required_remaining: usize,
    cache_key: Option<CompactInputKey>,
    from_cache: bool,
}

fn chart_work_limit(chart: &PointChart) -> Option<usize> {
    CHART_POINT_GEOMETRY_WORK
        .checked_mul(chart.inner_points().count())
        .and_then(|work| work.checked_add(CHART_START_GEOMETRY_WORK))
}

fn fork_chart_parameters(
    solves: Option<&ReplaySolves>,
    index: &ModelIndex<'_>,
    supports: [&SurfaceId; 2],
    chart: &PointChart,
    budget: &GeometryWorkBudget<'_>,
) -> Option<ForkPointChartSolve> {
    let cache_key = solves.and_then(|_| chart_key(index, supports, chart));
    if let (Some(solves), Some(key)) = (solves, cache_key.as_ref()) {
        if let Some(hit) = solves.lookup_point_chart(budget.ctx, key) {
            return Some(ForkPointChartSolve {
                parameters: hit,
                work_used: 0,
                required_remaining: 0,
                cache_key: None,
                from_cache: true,
            });
        }
    }
    let Some(work_limit) = chart_work_limit(chart) else {
        return Some(ForkPointChartSolve {
            parameters: None,
            work_used: 0,
            required_remaining: 0,
            cache_key,
            from_cache: false,
        });
    };
    if budget.remaining() < work_limit {
        return None;
    }
    let local_budget = GeometryWorkBudget::from_context(budget.ctx, work_limit);
    let (tangents, orders) = search(index, supports, chart, &local_budget, |_| true).ok()?;
    if orders || local_budget.exhausted() {
        return None;
    }
    let work_used = local_budget.consumed();
    if !budget.charge_by(work_used) {
        return None;
    }
    let parameters = tangents
        .and_then(|tangents| chart.parameters(&tangents))
        .map(Arc::from);
    Some(ForkPointChartSolve {
        parameters,
        work_used,
        required_remaining: work_limit,
        cache_key,
        from_cache: false,
    })
}

/// Result of solving one chart in [`solve_shared_chart_batch`].
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SolvedChartBatchItem {
    pub(crate) parameters: Option<Arc<[f64]>>,
    pub(crate) exhausted: bool,
}

/// Solves [`shared_chart_parameters`] across a batch of charts, fanning out
/// independent charts across `workers` when the budget has headroom and
/// committing results, traces, work charges, and shared cache entries in
/// caller order so single-threaded and parallel execution match bit-for-bit.
///
/// # Errors
///
/// Propagates the resource refusal of a support evaluation.
pub(crate) fn solve_shared_chart_batch<'a, T: Sync>(
    solves: Option<&ReplaySolves>,
    index: &ModelIndex<'_>,
    surfaces: &[cadmpeg_ir::geometry::Surface],
    items: &'a [T],
    supports_and_chart: impl Fn(&'a T) -> Option<([&'a SurfaceId; 2], &'a PointChart)> + Sync,
    budget: &GeometryWorkBudget<'_>,
    workers: usize,
) -> Result<Vec<SolvedChartBatchItem>, ResourceLimit> {
    let mut results = Vec::new();
    let shared_projections = crate::xt::carrier::geometry_work::projections::Projections::current();
    let start_serial = if workers > 1 && items.len() >= 8 && !budget.exhausted() {
        let ctx = budget.ctx;
        let remaining = budget.remaining();
        let batch_workers = workers.min(items.len() / 2).max(1);
        let work_pool = Arc::new(cadmpeg_core::decode::AtomicWorkPool::new(
            remaining,
            batch_workers,
        ));
        let forks = ctx.fork_each(batch_workers, items, |fork_ctx, item| {
            let Some((supports, chart)) = supports_and_chart(item) else {
                return Some(ForkPointChartSolve {
                    parameters: None,
                    work_used: 0,
                    required_remaining: 0,
                    cache_key: None,
                    from_cache: false,
                });
            };
            crate::xt::carrier::geometry_work::projections::Projections::scoped(
                shared_projections.as_ref(),
                || {
                    let _worker_digest_scope =
                        crate::xt::emitted::replay_solves::SurfaceDigestScope::for_surfaces(
                            surfaces,
                        );
                    let fork_budget = GeometryWorkBudget::from_context_drawing_from(
                        fork_ctx, &work_pool, remaining,
                    );
                    fork_chart_parameters(solves, index, supports, chart, &fork_budget)
                },
            )
        });
        let mut committed = 0usize;
        let mut inserted_keys: std::collections::HashSet<
            CompactInputKey,
            cadmpeg_ir::identity_hash::FastBuildHasher,
        > = std::collections::HashSet::default();
        for fork in forks {
            let work_used = fork.value.work_used;
            let required_remaining = fork.value.required_remaining;
            let duplicate_in_batch = !fork.value.from_cache
                && fork
                    .value
                    .cache_key
                    .as_ref()
                    .is_some_and(|key| inserted_keys.contains(key));
            if duplicate_in_batch
                || budget.exhausted()
                || required_remaining > budget.remaining()
                || work_used > budget.remaining()
            {
                break;
            }
            let Some((solved, trace)) = ctx.commit_fork_with_trace(fork) else {
                break;
            };
            let charged = budget.charge_by(work_used);
            debug_assert!(charged);
            if !solved.from_cache {
                if let (Some(solves), Some(key)) = (solves, solved.cache_key) {
                    solves.store_point_chart(ctx, key, solved.parameters.clone(), trace);
                    inserted_keys.insert(key);
                }
            }
            results.push(SolvedChartBatchItem {
                parameters: solved.parameters,
                exhausted: false,
            });
            committed += 1;
        }
        committed
    } else {
        0
    };
    for item in &items[start_serial..] {
        let parameters = match supports_and_chart(item) {
            Some((supports, chart)) => {
                shared_chart_parameters(solves, index, supports, chart, budget)?
            }
            None => None,
        };
        results.push(SolvedChartBatchItem {
            parameters,
            exhausted: budget.exhausted(),
        });
    }
    Ok(results)
}

/// All that [`native_chart_parameters`] reads. `None` when a support has a
/// construction other than an offset, a rolling ball, an axis revolution or a
/// linear sweep.
pub(crate) fn chart_key(
    index: &ModelIndex<'_>,
    supports: [&SurfaceId; 2],
    chart: &PointChart,
) -> Option<CompactInputKey> {
    let mut key = CompactInputKey::default();
    let flags = chart.extended.map(u64::from);
    key.add([flags[0], flags[1], u64_from_index(chart.seam)].into_iter())?;
    let [before, after] = chart.past;
    key.numbers(&[chart.base_parameter, chart.base_scale, before, after])?;
    let points = chart.points.iter().map(|point| point.get());
    key.points(&points.collect::<Vec<_>>())?;
    let mut stated = Vec::new();
    for support in supports {
        surface_key(&mut key, index, support, &mut stated)?;
    }
    Some(key)
}

/// Add what `surface` states to `key`. A surface that `stated` holds adds its
/// place there, so the key tells one support used twice from two equal ones.
fn surface_key<'a>(
    key: &mut CompactInputKey,
    index: &'a ModelIndex<'_>,
    surface: &'a SurfaceId,
    stated: &mut Vec<&'a SurfaceId>,
) -> Option<()> {
    if let Some(place) = stated.iter().position(|other| *other == surface) {
        return key.add([0, u64_from_index(place)].into_iter());
    }
    stated.push(surface);
    let construction = match &index.surfaces(surface.as_str(), StandardIndex)?.geometry {
        SurfaceGeometry::Solved(solved) => {
            key.add([1].into_iter())?;
            return key.surface(solved);
        }
        SurfaceGeometry::Procedural {
            construction,
            cache,
        } => {
            key.add([2, u64::from(cache.is_some())].into_iter())?;
            if let Some(cache) = cache {
                key.surface(cache)?;
            }
            construction
        }
    };
    match index
        .procedural_surfaces(construction.as_str(), StandardIndex)?
        .definition()
    {
        ProceduralSurfaceDefinition::Offset(offset) => {
            let extension = offset.linear_support_extension();
            key.add([0, extension.map_or(2, u64::from)].into_iter())?;
            key.numbers(&[offset.distance().get()])?;
            surface_key(key, index, offset.support(), stated)
        }
        ProceduralSurfaceDefinition::Blend(blend) => {
            let (
                BlendRadiusLaw::Constant { signed_radius },
                BlendCrossSection::Circular,
                [Some(first), Some(second)],
                Some(spine),
            ) = (
                blend.radius(),
                blend.cross_section(),
                blend.supports(),
                blend.spine(),
            )
            else {
                return None;
            };
            key.add([1].into_iter())?;
            key.numbers(&[signed_radius.get()])?;
            let spine = index.curves(spine.as_str(), StandardIndex)?;
            key.solved_curve(spine.geometry.solved()?)?;
            for support in [first, second] {
                key.add([u64::from(support.reversed)].into_iter())?;
                surface_key(key, index, &support.surface, stated)?;
            }
            Some(())
        }
        ProceduralSurfaceDefinition::AxisRevolution(revolution) => {
            key.add([2].into_iter())?;
            key.numbers(&<[f64; 3]>::from(revolution.axis_origin().get()))?;
            key.numbers(&<[f64; 3]>::from(*revolution.axis_direction().as_raw()))?;
            directrix_key(key, index, revolution.directrix())
        }
        ProceduralSurfaceDefinition::LinearSweep(sweep) => {
            key.add([3].into_iter())?;
            key.numbers(&<[f64; 3]>::from(sweep.direction().get()))?;
            directrix_key(key, index, sweep.directrix())
        }
        _ => None,
    }
}

/// Add the solved geometry of `directrix` to `key`. `None` for a constructed
/// curve, which evaluates by more than its geometry.
fn directrix_key(
    key: &mut CompactInputKey,
    index: &ModelIndex<'_>,
    directrix: &CurveId,
) -> Option<()> {
    let constructions = index.procedural_curves_for_curve(directrix.as_str(), StandardIndex);
    if constructions.is_some_and(|constructions| !constructions.is_empty()) {
        return None;
    }
    key.curve(&index.curves(directrix.as_str(), StandardIndex)?.geometry)
}

/// The direction of the curve, up to its sense, at each inner point of
/// `chart` on `supports`. `None` when one of them has none.
///
/// The search starts from no other chart and has work of its own, so the
/// tangents and their work depend on the supports alone. Where the chart needs
/// more than `budget` still holds, `budget` is exhausted. The search ends at the
/// first tangent that `go_on` refuses.
///
/// # Errors
///
/// Propagates the resource refusal of a support evaluation.
pub(crate) fn chart_tangents(
    index: &ModelIndex<'_>,
    supports: [&SurfaceId; 2],
    chart: &PointChart,
    budget: &GeometryWorkBudget<'_>,
    go_on: impl FnMut(Vector3) -> bool,
) -> Found<Vec<Vector3>> {
    Ok(search(index, supports, chart, budget, go_on)?.0)
}

/// [`chart_tangents`], and whether the search read the rail order of a blend.
fn search(
    index: &ModelIndex<'_>,
    supports: [&SurfaceId; 2],
    chart: &PointChart,
    budget: &GeometryWorkBudget<'_>,
    mut go_on: impl FnMut(Vector3) -> bool,
) -> Result<(Option<Vec<Vector3>>, bool), ResourceLimit> {
    let Some(work) = chart_work_limit(chart) else {
        return Ok((None, false));
    };
    if budget.exhausted() {
        return Ok((None, false));
    }
    let short = budget.remaining() < work;
    let slice = budget.isolated_slice(work);
    let mut support_tangents = SupportTangents::new(index, &slice);
    let mut tangents = Some(Vec::new());
    for point in chart.inner_points() {
        let tangent = support_tangents.tangent(supports, point)?;
        if let (Some(tangents), Some(tangent)) = (&mut tangents, tangent) {
            tangents.push(tangent);
        } else {
            tangents = None;
        }
        if !tangent.is_some_and(&mut go_on) {
            break;
        }
    }
    let orders = budget.absorb_section_orders_assumed(&slice);
    if budget.consume_child(&slice).is_err() || (short && slice.exhausted()) {
        budget.exhaust();
        return Ok((None, orders));
    }
    Ok((tangents, orders))
}

/// The two supports of one chart, with the feet that the last point left.
struct SupportTangents<'a, 'm> {
    index: &'a ModelIndex<'m>,
    budget: &'a GeometryWorkBudget<'a>,
    seeds: BTreeMap<SurfaceId, Point2>,
    centers: BTreeMap<SurfaceId, Point3>,
    /// The points of each blend spine that is not a line.
    spines: BTreeMap<CurveId, SpinePoints>,
    /// Whether a centre search starts at a point of the spine, not on a chord.
    from_spine_points: bool,
    /// The last evaluations of each surface, the newest first.
    jets: RefCell<BTreeMap<SurfaceId, VecDeque<KeptJet>>>,
}

/// One evaluation of a surface: its parameters and its result.
struct KeptJet {
    at: [u64; 2],
    jet: Option<FootJet<2>>,
}

impl<'a, 'm> SupportTangents<'a, 'm> {
    fn new(index: &'a ModelIndex<'m>, budget: &'a GeometryWorkBudget<'a>) -> Self {
        Self {
            index,
            budget,
            seeds: BTreeMap::new(),
            centers: BTreeMap::new(),
            spines: BTreeMap::new(),
            from_spine_points: false,
            jets: RefCell::new(BTreeMap::new()),
        }
    }

    /// The direction, up to its sense, of the intersection of `supports` at its
    /// point `point`. `None` when the point does not lie on both supports
    /// within the linear resolution, or when they touch there other than as a
    /// ball on its own support.
    ///
    /// # Errors
    ///
    /// Propagates the resource refusal of a support evaluation.
    fn tangent(&mut self, supports: [&SurfaceId; 2], point: Point3) -> Found<Vector3> {
        for (blend, touched) in [(supports[0], supports[1]), (supports[1], supports[0])] {
            let Some(rolling) = self.rolling(blend) else {
                continue;
            };
            if let Some(side) = rolling.supports.iter().position(|side| side == touched) {
                return self.contact_tangent(&rolling, side, point);
            }
        }
        let first = some!(self.on(supports[0], point)?);
        let second = some!(self.on(supports[1], point)?);
        let tangent = first.normal.cross(second.normal);
        if tangent.norm() >= MIN_SUPPORT_SINE {
            return Ok(tangent.unit());
        }
        for (blend, foot) in [(supports[0], first), (supports[1], second)] {
            let (Some(rolling), Place::Ball(ball)) = (self.rolling(blend), foot.place) else {
                continue;
            };
            for (side, contact) in ball.contacts.iter().enumerate() {
                if contact.point.distance(point) <= LINEAR_RESOLUTION_MM {
                    return self.contact_direction(&rolling.supports[side], contact, &ball);
                }
            }
        }
        Ok(None)
    }

    /// The foot of `point` on `surface`, which holds the point.
    fn on(&mut self, surface: &SurfaceId, point: Point3) -> Found<Foot> {
        let holds = |foot: &Foot| foot.point.distance(point) <= LINEAR_RESOLUTION_MM;
        if let Some(foot) = self.foot(surface, point, 0.0, 0)?.filter(holds) {
            return Ok(Some(foot));
        }
        self.forget(surface);
        let foot = self.foot(surface, point, 0.0, 0)?.filter(holds);
        if foot.is_some() || self.rolling(surface).is_none() {
            return Ok(foot);
        }
        // A long chord of the spine can run so far beside it that a ball from
        // there comes to rest on the other side of a support.
        self.seeds.clear();
        self.centers.clear();
        self.from_spine_points = true;
        let foot = self.foot(surface, point, 0.0, 0);
        self.from_spine_points = false;
        Ok(foot?.filter(holds))
    }

    /// The direction of the contact of a rolling ball with its support `side`
    /// at `point`.
    fn contact_tangent(&mut self, rolling: &Rolling, side: usize, point: Point3) -> Found<Vector3> {
        let contact = some!(self.on(&rolling.supports[side], point)?);
        let other = &rolling.supports[1 - side];
        // The ball lies on the side of the support where the spine runs.
        let mut nearest = None::<(f64, Point3)>;
        for sense in [1.0, -1.0] {
            let center = contact
                .point
                .translated(contact.normal, sense * rolling.radius);
            let spine = some!(self.spine_start(rolling, center)?);
            let miss = spine.distance(center);
            if nearest.is_none_or(|(least, _)| miss < least) {
                nearest = Some((miss, center));
            }
        }
        let (_, center) = some!(nearest);
        let on_other = |foot: &Foot| {
            (foot.point.distance(center) - rolling.radius).abs() <= LINEAR_RESOLUTION_MM
        };
        let mut foot = self
            .foot(other, center, rolling.radius, 1)?
            .filter(on_other);
        if foot.is_none() && self.forget(other).is_some() {
            foot = self
                .foot(other, center, rolling.radius, 1)?
                .filter(on_other);
        }
        let foot = some!(foot);
        let direction = some!(contact.normal.cross(foot.normal).unit());
        let contacts = if side == 0 {
            [contact.clone(), foot]
        } else {
            [foot, contact.clone()]
        };
        let ball = Ball {
            center,
            contacts,
            direction,
        };
        self.contact_direction(&rolling.supports[side], &contact, &ball)
    }

    /// Drop the start that the foot before left on `surface`.
    fn forget(&mut self, surface: &SurfaceId) -> Option<()> {
        let seed = self.seeds.remove(surface).map(|_| ());
        self.centers.remove(surface).map(|_| ()).or(seed)
    }

    /// The direction in which the contact `contact` of `ball` with `support`
    /// moves when the centre moves.
    ///
    /// The centre is the contact moved along its normal by the radius. Where
    /// the support bends, the normal turns along the contact, so the contact
    /// does not move parallel to the centre.
    fn contact_direction(
        &mut self,
        support: &SurfaceId,
        contact: &Foot,
        ball: &Ball,
    ) -> Found<Vector3> {
        let reach = ball.center.vector_from(contact.point).dot(contact.normal);
        match &contact.place {
            Place::Surface(at, [du, dv]) => {
                let step = reach.abs() * DIFFERENCE_SHARE;
                let along_u = some!(self.normal_derivative(support, *at, 0, step / du.norm())?);
                let along_v = some!(self.normal_derivative(support, *at, 1, step / dv.norm())?);
                let center_du = *du + along_u.scale(reach);
                let center_dv = *dv + along_v.scale(reach);
                let (aa, ab, bb) = (
                    center_du.dot(center_du),
                    center_du.dot(center_dv),
                    center_dv.dot(center_dv),
                );
                let (a, b) = (ball.direction.dot(center_du), ball.direction.dot(center_dv));
                let determinant = aa * bb - ab * ab;
                if !determinant.is_finite() || determinant.abs() <= f64::EPSILON * aa * bb {
                    return Ok(None);
                }
                let (u, v) = (
                    (a * bb - b * ab) / determinant,
                    (b * aa - a * ab) / determinant,
                );
                Ok((du.scale(u) + dv.scale(v)).unit())
            }
            Place::Ball(inner) => {
                let radius = contact.point.distance(inner.center);
                let step = radius * DIFFERENCE_SHARE;
                let before = some!(self.ball(
                    support,
                    inner.center.translated(inner.direction, -step),
                    inner.center,
                    1,
                )?);
                let after = some!(self.ball(
                    support,
                    inner.center.translated(inner.direction, step),
                    inner.center,
                    1,
                )?);
                let sense = |direction: Vector3| {
                    if direction.dot(inner.direction) < 0.0 {
                        direction.scale(-1.0)
                    } else {
                        direction
                    }
                };
                let turn = (sense(after.direction) - sense(before.direction))
                    .scale(after.center.distance(before.center).recip());
                let bend = contact.normal.dot(turn);
                let distance = radius + reach;
                let across = contact.normal.cross(inner.direction);
                let center_share = 1.0 - distance * bend;
                if !(center_share.abs() > f64::EPSILON && distance.abs() > f64::EPSILON) {
                    return Ok(None);
                }
                let along = ball.direction.dot(inner.direction) / center_share;
                let turned = ball.direction.dot(across) * radius / distance;
                Ok(
                    (inner.direction.scale(along * (1.0 - radius * bend)) + across.scale(turned))
                        .unit(),
                )
            }
        }
    }

    /// The derivative of the unit normal of `surface` at `at` along parameter
    /// `axis`, by a difference over `step`.
    fn normal_derivative(
        &self,
        surface: &SurfaceId,
        at: Point2,
        axis: usize,
        step: f64,
    ) -> Found<Vector3> {
        let domain = self.domain(surface)?;
        let moved = |steps: f64| {
            let mut at = at;
            if axis == 0 {
                at.u += steps * step;
            } else {
                at.v += steps * step;
            }
            at
        };
        let inside = |at: Point2| {
            domain.is_none_or(|domain| {
                let value = [at.u, at.v][axis];
                (domain[axis][0]..=domain[axis][1]).contains(&value)
            })
        };
        // Beside an end of the surface the difference stays on it.
        let stencil: &[(f64, f64)] = if inside(moved(1.0)) && inside(moved(-1.0)) {
            &[(1.0, 0.5), (-1.0, -0.5)]
        } else if inside(moved(2.0)) {
            &[(0.0, -1.5), (1.0, 2.0), (2.0, -0.5)]
        } else {
            &[(0.0, 1.5), (-1.0, -2.0), (-2.0, 0.5)]
        };
        let mut sum = Vector3::new(0.0, 0.0, 0.0);
        for &(steps, weight) in stencil {
            let (_, _, normal) = some!(self.frame(surface, moved(steps))?);
            sum = sum + normal.scale(weight / step);
        }
        Ok(Some(sum))
    }

    /// The point, the first partials and the unit normal of `surface` at `at`.
    fn frame(&self, surface: &SurfaceId, at: Point2) -> Found<(Point3, [Vector3; 2], Vector3)> {
        let domain = self.domain(surface)?;
        let jet = some!(self.jet(surface, at, domain)?);
        let [du, dv] = some!(jet.partials).map(FiniteVector3::get);
        Ok(du
            .cross(dv)
            .unit()
            .map(|normal| (jet.point.get(), [du, dv], normal)))
    }

    /// The point and first partials of `surface` at `at`.
    ///
    /// A foot search starts where the last one ended, and the place where it
    /// ends is read again for the normal. Such a repeated evaluation is not
    /// made again and takes no work.
    fn jet(
        &self,
        surface: &SurfaceId,
        at: Point2,
        domain: Option<[[f64; 2]; 2]>,
    ) -> Found<FootJet<2>> {
        let place = [at.u.to_bits(), at.v.to_bits()];
        let known = self
            .jets
            .borrow()
            .get(surface)
            .and_then(|kept| kept.iter().find(|kept| kept.at == place))
            .map(|kept| kept.jet);
        if let Some(jet) = known {
            return Ok(jet);
        }
        let jet = match self.past_directrix(surface, at) {
            Some((end, past)) => {
                let jet = model_surface_jet(self.index, surface, end, domain, self.budget)?;
                jet.and_then(|jet| extended_jet(&jet, past))
            }
            None => model_surface_jet(self.index, surface, at, domain, self.budget)?,
        };
        if self.budget.exhausted() {
            return Ok(jet);
        }
        let mut jets = self.jets.borrow_mut();
        if !jets.contains_key(surface) {
            jets.insert(surface.clone(), VecDeque::with_capacity(KEPT_JETS));
        }
        if let Some(kept) = jets.get_mut(surface) {
            kept.truncate(KEPT_JETS - 1);
            kept.push_front(KeptJet { at: place, jet });
        }
        Ok(jet)
    }

    /// The end of the directrix that `at` lies past on the linear sweep
    /// `surface`, and how far. The sweep goes on there along the tangent of
    /// the directrix (`parasolid.md` §6.3).
    fn past_directrix(&self, surface: &SurfaceId, at: Point2) -> Option<(Point2, f64)> {
        let ends = self.directrix_ends(surface)?;
        let end = at.u.clamp(ends[0], ends[1]);
        (end != at.u).then(|| (Point2::new(end, at.v), at.u - end))
    }

    /// The parameters at which the B-spline directrix of the linear sweep
    /// `surface` ends. A periodic one has no end.
    fn directrix_ends(&self, surface: &SurfaceId) -> Option<[f64; 2]> {
        let ProceduralSurfaceDefinition::LinearSweep(sweep) = self.definition(surface)? else {
            return None;
        };
        let directrix = self
            .index
            .curves(sweep.directrix().as_str(), StandardIndex)?;
        match directrix.geometry.solved()? {
            SolvedCurveGeometry::Nurbs(nurbs) if !nurbs.periodic() => {
                cadmpeg_ir::eval::nurbs_curve_parameter_domain(nurbs)
                    .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
            }
            _ => None,
        }
    }

    /// The place of `target` on the ruling at the nearer end of the directrix
    /// of the linear sweep `surface`.
    fn start_at_end(&self, surface: &SurfaceId, target: Point3) -> Found<Point2> {
        let mut nearest = None::<(f64, Point2)>;
        for end in some!(self.directrix_ends(surface)) {
            let jet = some!(self.jet(surface, Point2::new(end, 0.0), None)?);
            let [_, ruling] = some!(jet.partials).map(FiniteVector3::get);
            let way = target.vector_from(jet.point.get());
            let along = way.dot(ruling) / ruling.dot(ruling);
            let miss = (way - ruling.scale(along)).norm();
            if nearest.is_none_or(|(least, _)| miss < least) {
                nearest = Some((miss, Point2::new(end, along)));
            }
        }
        Ok(nearest.map(|(_, start)| start))
    }

    /// The foot of `target` on `surface`, which is about `distance` away.
    fn foot(
        &mut self,
        surface: &SurfaceId,
        target: Point3,
        distance: f64,
        depth: usize,
    ) -> Found<Foot> {
        if let Some(rolling) = self.rolling(surface) {
            if depth >= MAX_NESTED_BLENDS {
                return Ok(None);
            }
            let start = match self.centers.get(surface) {
                Some(center) => *center,
                None => some!(self.spine_start(&rolling, target)?),
            };
            let ball = some!(self.ball(surface, target, start, depth)?);
            let normal = some!(target.vector_from(ball.center).unit());
            self.centers.insert(surface.clone(), ball.center);
            return Ok(Some(Foot {
                point: ball.center.translated(normal, rolling.radius),
                normal,
                place: Place::Ball(Box::new(ball)),
            }));
        }
        let at = match self.seeds.get(surface) {
            Some(seed) => *seed,
            None => some!(self.start(surface, target, distance)?),
        };
        let foot = some!(self.foot_from(surface, target, at)?);
        if let Place::Surface(at, _) = foot.place {
            self.seeds.insert(surface.clone(), at);
        }
        Ok(Some(foot))
    }

    /// The foot of `target` on `surface` that a search from `at` finds.
    fn foot_from(&self, surface: &SurfaceId, target: Point3, mut at: Point2) -> Found<Foot> {
        // A search stops short of the exact foot by its own tolerance, which
        // turns the ball by more than rounding does.
        if let Some(exact) = self.exact_foot_parameters(surface, target) {
            let (point, partials, normal) = some!(self.frame(surface, exact)?);
            return Ok(Some(Foot {
                point,
                normal,
                place: Place::Surface(exact, partials),
            }));
        }
        let domain = self.domain(surface)?;
        let mut last = None::<Foot>;
        for _ in 0..MAX_FOOT_SEARCHES {
            let (parameters, _) = some!(model_surface_foot_by(
                target,
                at,
                domain,
                0.0,
                self.budget,
                |at| self.jet(surface, at, domain),
            )?);
            at = parameters;
            let (point, partials, normal) = some!(self.frame(surface, at)?);
            let settled = last
                .as_ref()
                .is_some_and(|last| last.point.distance(point) <= CENTER_STEP_MM);
            last = Some(Foot {
                point,
                normal,
                place: Place::Surface(at, partials),
            });
            if settled {
                break;
            }
        }
        Ok(last)
    }

    /// The parameters of the foot of `target` on a carrier whose inverse gives
    /// the foot of each point, on the carrier or not.
    fn exact_foot_parameters(&self, surface: &SurfaceId, target: Point3) -> Option<Point2> {
        match &self
            .index
            .surfaces(surface.as_str(), StandardIndex)?
            .geometry
        {
            SurfaceGeometry::Solved(
                solved @ (SolvedSurfaceGeometry::Plane(_)
                | SolvedSurfaceGeometry::Cylinder(_)
                | SolvedSurfaceGeometry::Sphere(_)),
            ) => analytic_surface_parameters_solved(solved, target).map(Point2::from),
            _ => None,
        }
    }

    /// The parameters that bound `surface`. An offset that extends its support
    /// linearly has no bounds.
    fn domain(&self, surface: &SurfaceId) -> Found<[[f64; 2]; 2]> {
        if let Some(ProceduralSurfaceDefinition::Offset(offset)) = self.definition(surface) {
            if offset.linear_support_extension() == Some(true) {
                return Ok(None);
            }
        }
        surface_parameter_domain_with_index(self.index, surface, self.budget.ctx)
    }

    /// Where a search for the foot of `target` on `surface`, about `distance`
    /// away, starts. An offset has the feet of its support.
    fn start(&self, surface: &SurfaceId, target: Point3, distance: f64) -> Found<Point2> {
        let mut base = surface;
        let mut reach = distance;
        for _ in 0..MAX_NESTED_OFFSETS {
            let Some(ProceduralSurfaceDefinition::Offset(offset)) = self.definition(base) else {
                break;
            };
            reach += offset.distance().get().abs();
            base = offset.support();
        }
        let carrier = some!(self.index.surfaces(base.as_str(), StandardIndex));
        let start = match &carrier.geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_)) => {
                let domain = some!(surface_parameter_domain_with_index(
                    self.index,
                    base,
                    self.budget.ctx
                )?);
                coarse_model_surface_parameters(self.index, base, target, domain, self.budget)?
            }
            SurfaceGeometry::Solved(solved) => {
                return Ok(analytic_surface_parameters_solved(solved, target).map(Point2::from));
            }
            SurfaceGeometry::Procedural { .. } => surface_parameters_for_fit_with_index_and_budget(
                self.index,
                base,
                target,
                None,
                reach * (1.0 + REACH_SLACK) + LINEAR_RESOLUTION_MM,
                self.budget,
            )?,
        };
        // The distance is known only roughly while a ball centre is searched.
        if distance > 0.0 && start.is_some() {
            return Ok(start);
        }
        if let Some(start) = start {
            if let Some(foot) = self.foot_from(surface, target, start)? {
                if foot.point.distance(target) <= LINEAR_RESOLUTION_MM {
                    return Ok(Some(start));
                }
            }
        }
        let slice = self.budget.charging_slice(START_SEARCH_WORK);
        let start = surface_parameters_for_fit_with_index_and_budget(
            self.index,
            surface,
            target,
            None,
            distance * (1.0 + REACH_SLACK) + LINEAR_RESOLUTION_MM,
            &slice,
        )?;
        match start {
            Some(start) => Ok(Some(start)),
            None => self.start_at_end(surface, target),
        }
    }

    fn definition(&self, surface: &SurfaceId) -> Option<&'a ProceduralSurfaceDefinition> {
        let carrier = self.index.surfaces(surface.as_str(), StandardIndex)?;
        let SurfaceGeometry::Procedural { construction, .. } = &carrier.geometry else {
            return None;
        };
        self.index
            .procedural_surfaces(construction.as_str(), StandardIndex)
            .map(cadmpeg_ir::geometry::ProceduralSurface::definition)
    }

    /// The position of the ball of `blend` whose section plane holds `target`,
    /// searched from `start`.
    fn ball(
        &mut self,
        blend: &SurfaceId,
        target: Point3,
        start: Point3,
        depth: usize,
    ) -> Found<Ball> {
        let rolling = some!(self.rolling(blend));
        let mut center = start;
        let mut last = f64::INFINITY;
        // The miss along the direction and the step that answered it.
        let mut answered = None::<(f64, f64)>;
        for _ in 0..MAX_CENTER_STEPS {
            if !self.budget.charge() {
                return Ok(None);
            }
            let contacts = [
                some!(self.foot(&rolling.supports[0], center, rolling.radius, depth + 1)?),
                some!(self.foot(&rolling.supports[1], center, rolling.radius, depth + 1)?),
            ];
            let (pair, distances) = some!(NormalPair::from_contacts(
                center,
                [contacts[0].point, contacts[1].point]
            ));
            let direction = some!(pair.tangent());
            // The direction turns with the centre, so the miss does not fall by
            // the step. The rate of the step before corrects this one.
            let miss = target.vector_from(center).dot(direction);
            let along = answered
                .map(|(before, step)| miss * step / (before - miss))
                .filter(|along| (0.25..=8.0).contains(&(along / miss)))
                .unwrap_or(miss);
            answered = Some((miss, along));
            let step = some!(pair.step(
                direction,
                [
                    rolling.radius - distances[0],
                    rolling.radius - distances[1],
                    along,
                ],
                MIN_SUPPORT_SINE,
            ))
            .iter()
            .fold(Vector3::new(0.0, 0.0, 0.0), |sum, (scale, along)| {
                sum + along.scale(*scale)
            });
            let length = step.norm();
            // Rounding of the feet turns the direction, so it can keep the last
            // steps from vanishing.
            let rounding = CENTER_ROUNDING * target.distance(center).max(1.0);
            let settled = length <= CENTER_STEP_MM || (length <= rounding && length >= last / 2.0);
            last = length;
            if settled {
                return Ok(Some(Ball {
                    center,
                    contacts,
                    direction,
                }));
            }
            center = center.translated(step, 1.0);
            if !center.is_finite() {
                return Ok(None);
            }
        }
        Ok(None)
    }

    /// The point nearest `target` on the chords between the points of the
    /// spine.
    fn spine_start(&mut self, rolling: &Rolling, target: Point3) -> Found<Point3> {
        let spine = some!(&rolling.spine);
        let carrier = some!(self.index.curves(spine.as_str(), StandardIndex));
        let solved = some!(carrier.geometry.solved());
        if let SolvedCurveGeometry::Line(line) = solved {
            let direction = some!(line.direction().as_raw().unit());
            let origin = line.origin().get();
            return Ok(Some(
                origin.translated(direction, target.vector_from(origin).dot(direction)),
            ));
        }
        let spine = match self.spines.entry(spine.clone()) {
            Entry::Occupied(known) => known.into_mut(),
            Entry::Vacant(place) => {
                let points = some!(spine_points(solved, self.budget)?);
                if !self.budget.charge_by(points.len()) {
                    return Ok(None);
                }
                place.insert(SpinePoints::new(points))
            }
        };
        if self.from_spine_points {
            return Ok(spine.nearest_point(target, self.budget));
        }
        spine.nearest(target, self.budget)
    }

    fn rolling(&self, surface: &SurfaceId) -> Option<Rolling> {
        let ProceduralSurfaceDefinition::Blend(blend) = self.definition(surface)? else {
            return None;
        };
        let BlendRadiusLaw::Constant { signed_radius } = blend.radius() else {
            return None;
        };
        let radius = signed_radius.abs().magnitude().get();
        let [Some(first), Some(second)] = blend.supports() else {
            return None;
        };
        (radius > 0.0 && matches!(blend.cross_section(), BlendCrossSection::Circular)).then(|| {
            Rolling {
                supports: [first.surface.clone(), second.surface.clone()],
                radius,
                spine: blend.spine().clone(),
            }
        })
    }
}

/// `jet` moved by `past` along its first partial.
fn extended_jet(jet: &FootJet<2>, past: f64) -> Option<FootJet<2>> {
    let along = jet.partials?[0].get();
    Some(FootJet {
        point: FinitePoint3::new(jet.point.get().translated(along, past))?,
        partials: jet.partials,
    })
}

/// The points of one spine in blocks of consecutive chords, each with a ball
/// around it, so that a search reads only the blocks near its target.
struct SpinePoints {
    points: Vec<Point3>,
    blocks: Vec<SpineBlock>,
}

/// The chords from the point `start` to the point `end`, and their ball.
struct SpineBlock {
    start: usize,
    end: usize,
    center: Point3,
    radius: f64,
}

/// Chords in one [`SpineBlock`].
const SPINE_BLOCK_CHORDS: usize = 64;

impl SpinePoints {
    fn new(points: Vec<Point3>) -> Self {
        let blocks = (0..points.len())
            .step_by(SPINE_BLOCK_CHORDS)
            .filter_map(|start| {
                let rest = points.get(start..)?;
                let held = rest.get(..=SPINE_BLOCK_CHORDS).unwrap_or(rest);
                let end = start + held.len().checked_sub(1).filter(|chords| *chords > 0)?;
                let center = *held.get(held.len() / 2)?;
                let reach = held.iter().map(|point| point.distance(center));
                Some(SpineBlock {
                    start,
                    end,
                    center,
                    radius: reach.fold(0.0, f64::max),
                })
            })
            .collect();
        Self { points, blocks }
    }

    fn nearest_point(&self, target: Point3, budget: &GeometryWorkBudget<'_>) -> Option<Point3> {
        let mut points = self.points.iter().copied();
        let first = points
            .next()
            .filter(|_| budget.charge_by(self.points.len()))?;
        Some(points.fold(first, |nearest, point| {
            if point.distance(target) < nearest.distance(target) {
                point
            } else {
                nearest
            }
        }))
    }

    /// The point nearest `target` on the chords. Each block and each chord
    /// that the search reads takes work.
    fn nearest(&self, target: Point3, budget: &GeometryWorkBudget<'_>) -> Found<Point3> {
        if !budget.charge_by(self.blocks.len()) {
            return Ok(None);
        }
        let bound = |block: &SpineBlock| block.center.distance(target) - block.radius;
        let first = some!(self
            .blocks
            .iter()
            .min_by(|left, right| bound(left).total_cmp(&bound(right))));
        let mut nearest = None::<(f64, Point3)>;
        for block in std::iter::once(first).chain(&self.blocks) {
            if nearest.is_some_and(|(least, _)| bound(block) >= least) {
                continue;
            }
            if !budget.charge_by(block.end - block.start) {
                return Ok(None);
            }
            let held = some!(self.points.get(block.start..=block.end));
            for pair in held.windows(2) {
                let chord = pair[1].vector_from(pair[0]);
                let square = chord.dot(chord);
                let share = if square > 0.0 {
                    (target.vector_from(pair[0]).dot(chord) / square).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let point = pair[0].translated(chord, share);
                let miss = point.distance(target);
                if nearest.is_none_or(|(least, _)| miss < least) {
                    nearest = Some((miss, point));
                }
            }
        }
        Ok(nearest.map(|(_, point)| point))
    }
}

/// The poles of a polyline, or samples of another curve.
fn spine_points(
    solved: &SolvedCurveGeometry,
    budget: &GeometryWorkBudget<'_>,
) -> Found<Vec<Point3>> {
    let mut points = Vec::new();
    let domain = match solved {
        SolvedCurveGeometry::Nurbs(nurbs) => {
            if let (1, NurbsPoles3::Polynomial { points: poles }) =
                (nurbs.degree(), nurbs.pole_rows())
            {
                points.extend(poles.iter().map(|pole| pole.get()));
            }
            cadmpeg_ir::eval::nurbs_curve_parameter_domain(nurbs)
                .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
        }
        _ => Some([0.0, std::f64::consts::TAU]),
    };
    if points.is_empty() {
        let [low, high] = some!(domain);
        for sample in 0..=SPINE_SAMPLES {
            let at = low + (high - low) * f64::from(sample) / f64::from(SPINE_SAMPLES);
            if let Some(point) = finite_or_refusal(cadmpeg_ir::eval::decode::curve_point_solved(
                budget.ctx, solved, at,
            ))? {
                points.push(point.get());
            }
        }
    }
    Ok(Some(points))
}

/// The stored points of an `xyz3` chart, and how the decoded chart extends
/// and turns them.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PointChart {
    points: Vec<FinitePoint3>,
    base_parameter: f64,
    base_scale: f64,
    /// Whether the first point, and the last, extend the stored chart to a
    /// terminator singularity.
    extended: [bool; 2],
    /// How far, in metres, the first point of the decoded chart, and the last,
    /// lie past the stored one.
    past: [f64; 2],
    /// The point that the decoded chart starts from.
    seam: usize,
}

impl PointChart {
    pub(crate) fn new(points: Vec<FinitePoint3>, base_parameter: f64, base_scale: f64) -> Self {
        Self {
            points,
            base_parameter,
            base_scale,
            extended: [false, false],
            past: [0.0; 2],
            seam: 0,
        }
    }

    /// The chart with a point before its first (`end == 0`) or after its last.
    pub(crate) fn extended_to(mut self, end: usize, point: Point3) -> Option<Self> {
        let point = FinitePoint3::new(point)?;
        if end == 0 {
            self.points.insert(0, point);
        } else {
            self.points.push(point);
        }
        *self.extended.get_mut(end)? = true;
        Some(self)
    }

    /// The chart whose decoded first point (`end == 0`) or last is `limit`.
    pub(crate) fn ended_at(mut self, end: usize, limit: Point3) -> Self {
        let (stored, beside) = if end == 0 {
            (self.points.first(), self.points.get(1))
        } else {
            (self.points.last(), self.points.iter().rev().nth(1))
        };
        if let (Some(stored), Some(beside), Some(past)) = (stored, beside, self.past.get_mut(end)) {
            *past = distance_past(beside.get(), stored.get(), limit);
        }
        self
    }

    pub(crate) const fn is_turned(&self) -> bool {
        self.seam != 0
    }

    /// The closed chart read from its point `seam`.
    pub(crate) fn read_from(mut self, seam: usize) -> Self {
        self.seam = seam;
        self
    }

    /// The points between the first and the last, where the scale changes.
    pub(crate) fn inner_points(&self) -> impl Iterator<Item = Point3> + '_ {
        let last = self.points.len().checked_sub(1);
        last.and_then(|last| self.points.get(1..last))
            .unwrap_or_default()
            .iter()
            .map(|point| point.get())
    }

    /// The parameter step of each chord under a unit base scale, where
    /// `tangents` holds the direction of the curve at each inner point: the
    /// chord in metres times the changes of the scale before it. The sense and
    /// the length of a tangent do not matter. `None` when a chord has no length
    /// or a tangent does not run along both chords beside it.
    pub(crate) fn unit_steps(&self, tangents: &[Vector3]) -> Option<Vec<f64>> {
        let chords = self
            .points
            .windows(2)
            .map(|pair| {
                let chord = pair[1].get().vector_from(pair[0].get());
                Some((
                    Point3::distance(pair[0].get(), pair[1].get()) / 1000.0,
                    chord.unit()?,
                ))
            })
            .collect::<Option<Vec<_>>>()?;
        if tangents.len() + 1 != chords.len() {
            return None;
        }
        // The change of the scale at each inner point.
        let changes = chords
            .windows(2)
            .zip(tangents)
            .map(|(pair, tangent)| scale_change([pair[0].1, pair[1].1], *tangent))
            .collect::<Option<Vec<_>>>()?;
        // The base scale belongs to the first stored chord.
        let origin = usize::from(self.extended[0]);
        let mut steps = Vec::new();
        if origin == 1 {
            steps.push(chords.first()?.0 / changes.first()?);
        }
        let mut scale = 1.0;
        for (index, (length, _)) in chords.iter().enumerate().skip(origin) {
            if index > origin {
                scale *= changes.get(index - 1)?;
            }
            steps.push(length * scale);
        }
        Some(steps)
    }

    /// The native parameter of each point of the decoded chart, by the
    /// tangents that [`Self::unit_steps`] takes.
    fn parameters(&self, tangents: &[Vector3]) -> Option<Vec<f64>> {
        let steps = self.unit_steps(tangents)?;
        let (before, after) = steps.split_at_checked(usize::from(self.extended[0]))?;
        let mut parameters = before
            .iter()
            .map(|step| self.base_parameter - step * self.base_scale)
            .collect::<Vec<_>>();
        parameters.push(self.base_parameter);
        let mut parameter = self.base_parameter;
        for step in after {
            parameter += step * self.base_scale;
            parameters.push(parameter);
        }
        // The scale goes on past the first point and the last.
        *parameters.first_mut()? -= self.past[0] * self.base_scale;
        if let [.., beside, last] = self.points.as_slice() {
            let chord = beside.get().distance(last.get()) / 1000.0;
            *parameters.last_mut()? += self.past[1] * self.base_scale * steps.last()? / chord;
        }
        let period = parameters.last()? - parameters.first()?;
        let turned = parameters
            .get(1..=self.seam)?
            .iter()
            .map(|parameter| parameter + period)
            .collect::<Vec<_>>();
        parameters.drain(..self.seam);
        parameters.extend(turned);
        parameters
            .iter()
            .all(|parameter| parameter.is_finite())
            .then_some(parameters)
    }
}

/// The change of the scale between the unit `chords` at a point where the curve
/// runs along `tangent`. `None` when the tangent does not run along both.
pub(crate) fn scale_change(chords: [Vector3; 2], tangent: Vector3) -> Option<f64> {
    let tangent = tangent.unit()?;
    let [before, after] = chords.map(|chord| chord.dot(tangent));
    (before * after > 0.0 && before.abs().min(after.abs()) >= MIN_CHORD_COSINE)
        .then(|| before / after)
}

#[cfg(test)]
mod tests;
