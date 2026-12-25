// SPDX-License-Identifier: Apache-2.0
//! INTERSECTION curve records of the transmit writer.
//!
//! A surface-intersection construction whose solved cache is its degree-1
//! chart becomes one type-38 INTERSECTION record over its support surfaces,
//! one type-40 CHART record of the chart points, and two type-41 LIMIT records
//! that state the chart endpoints as hard limits. A partition chart states no
//! parameters: the reader takes them from the chords and the tangents of the
//! supports (`parasolid.md` §6.3), and from the chords alone where it finds no
//! tangent at an inner point. A point that the reader took from a vertex is no
//! point of the chart: the edge states it. The cache knots must follow the rule that the
//! reader applies to the written supports. The written base scale is the one
//! whose rule reproduces each cache knot exactly, where one exists. The chart
//! chordal error states the cache fit tolerance of the construction.
//!
//! A support side whose pcurve is a complete degree-1 lane with one parameter
//! pair for each chart point and distinct pairs for distinct consecutive
//! chart points states that lane in a type-204 `INTERSECTION_DATA` record, in
//! the parameter order and units of a parameter-space curve on the same
//! support, when the reader transfers it. The reader transfers the lane of a
//! construction whose effective cache fit tolerance does not exceed the chart
//! chordal error. The lane of a construction with a raised effective
//! tolerance transfers when every lane pair evaluates on the written support
//! within the chordal error plus the stated cache fit tolerances of the
//! written blend spines below that support; the writer states it when each
//! coedge on a face of a support along the edge of the construction holds a
//! pcurve. A stream that states such a
//! record declares the `intersection_data` field of INTERSECTION at its first
//! use.

use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::{
    intersection_curves::IntcurveSupportSide, procedural_curves::ProceduralCurveDefinition,
    procedural_surfaces::ProceduralSurfaceDefinition, Curve, CurveGeometry, ProceduralCurve,
    ProceduralSurface, SolvedCurveGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralCurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::units::{FinitePoint3, SumSquaresUnitVector3};

use super::super::construction::{surface_has_record, SurfaceRecord};
use super::super::EmitterProfile;
use super::declaration::{declare, pointer, value, variable, Descriptor};
use super::{kind, metres, metres_vec, node, node_with_count, Sink, NULL_REAL};
use crate::xt::carrier::geometry_work::{GeometryWorkBudget, MAX_POINT_CHART_GEOMETRY_WORK};
use crate::xt::carrier::intersection::native_parameters::{
    chart_key, chart_tangents, scale_change, PointChart,
};
use crate::xt::carrier::support_uv::{pcurve_holds_null_parameter, serialized_lane_transfers};
use crate::xt::driver::MISSING_TOLERANCE;
use crate::xt::emitted::carrier::without_vertices;
use crate::xt::emitted::replay_solves::CompactInputKey;
use cadmpeg_core::decode::{DecodeContext, ResourceLimit, WorkBudget};
use cadmpeg_ir::index::ModelIndex;

const CHART_PARAMETER_RELATIVE_TOLERANCE: f64 = 1.0e-12;

/// Share of a scale by which two chords of one scale may differ.
const SCALE_SLACK: f64 = 1.0e-6;

const HARD_LIMIT: u8 = b'L';

#[derive(Clone)]
pub(in crate::xt::encode) struct Chart {
    pub(in crate::xt::encode) supports: [Option<SurfaceId>; 2],
    points: Vec<Point3>,
    base_parameter: f64,
    base_scale: f64,
    chordal_error: f64,
    pub(in crate::xt::encode) lanes: [Option<Vec<Point2>>; 2],
    /// Whether the effective cache fit tolerance of the construction does not
    /// exceed the chordal error.
    certified: bool,
}

impl Chart {
    /// The closed chart read from its point `node` one turn before, and its
    /// parameters then. `None` for an open chart. The reader moves the start to
    /// where the chart holds each edge, so the edges keep their intervals.
    fn read_from(mut self, parameters: &[f64], node: usize) -> Option<(Self, Vec<f64>)> {
        if self.points.first() != self.points.last() {
            return None;
        }
        let period = parameters.last()? - parameters.first()?;
        let mut turned = parameters.get(node..)?.to_vec();
        for parameter in &mut turned {
            *parameter -= period;
        }
        turned.extend(parameters.get(1..=node)?);
        self.base_parameter = *turned.first()?;
        let mut points = self.points.get(node..)?.to_vec();
        points.extend(self.points.get(1..=node)?);
        self.points = points;
        for lane in self.lanes.iter_mut().flatten() {
            let (first, last) = (*lane.first()?, *lane.last()?);
            let mut rows = lane.get(node..)?.to_vec();
            for row in &mut rows {
                *row = Point2::new(row.u - (last.u - first.u), row.v - (last.v - first.v));
            }
            rows.extend(lane.get(1..=node)?);
            *lane = rows;
        }
        Some((self, turned))
    }

    pub(in crate::xt::encode) fn transferred_lanes(
        &self,
        index: &ModelIndex<'_>,
        budget: &GeometryWorkBudget<'_>,
        attached: impl Fn(&SurfaceId) -> bool,
    ) -> Result<[Option<&[Point2]>; 2], ResourceLimit> {
        let mut lanes = [None, None];
        if !self.certified && !self.supports.iter().flatten().all(&attached) {
            return Ok(lanes);
        }
        for (side, transferred) in lanes.iter_mut().enumerate() {
            let (Some(lane), Some(surface)) = (&self.lanes[side], &self.supports[side]) else {
                continue;
            };
            if self.certified
                || serialized_lane_transfers(
                    index,
                    surface,
                    &self.points,
                    lane,
                    self.chordal_error,
                    budget,
                )?
            {
                *transferred = Some(lane.as_slice());
            }
        }
        Ok(lanes)
    }
}

pub(in crate::xt::encode) struct ChartIndex<'a> {
    face_surfaces: BTreeSet<&'a SurfaceId>,
    surfaces: BTreeMap<&'a SurfaceId, &'a Surface>,
    curves: BTreeMap<&'a CurveId, &'a Curve>,
    procedural_curves: BTreeMap<&'a ProceduralCurveId, &'a ProceduralCurve>,
    procedural_surfaces: BTreeMap<&'a ProceduralSurfaceId, &'a ProceduralSurface>,
    /// The model whose supports the reader evaluates.
    evaluated: &'a CadIr,
    model: OnceCell<ModelIndex<'a>>,
    /// The work left for the chart tangents of the whole model.
    chart_work: WorkBudget,
    /// The charts of each construction that took of that work, with their
    /// steps.
    steps: RefCell<BTreeMap<ProceduralCurveId, Vec<(PointChart, Steps)>>>,
    found: Option<&'a FoundSteps>,
    /// The parameters at which the edges on each construction end.
    edge_ends: BTreeMap<&'a ProceduralCurveId, Vec<f64>>,
}

/// The parameter step of each chord of a chart. `None` when the work of the
/// model ran out before the steps were known, or when they cannot state the
/// parameters of the chart.
type Steps = Option<Vec<f64>>;

/// The steps of the charts that one write searched, and the work of each
/// search, by all that the search reads. The write asks for a chart again when
/// it emits what it admitted.
#[derive(Default)]
pub(in crate::xt::encode) struct FoundSteps(RefCell<HashMap<CompactInputKey, (Vec<f64>, usize)>>);

impl<'a> ChartIndex<'a> {
    pub(in crate::xt::encode) fn new(ir: &'a CadIr) -> Self {
        Self::evaluated_on(ir, ir)
    }

    pub(in crate::xt::encode) fn sharing(mut self, found: &'a FoundSteps) -> Self {
        self.found = Some(found);
        self
    }

    /// The index of `ir`, whose supports are written as `evaluated` holds
    /// them.
    pub(in crate::xt::encode) fn evaluated_on(ir: &'a CadIr, evaluated: &'a CadIr) -> Self {
        let model = &ir.geometry;
        let curves: BTreeMap<_, _> = model
            .curves
            .iter()
            .map(|curve| (&curve.id, curve))
            .collect();
        let mut edge_ends = BTreeMap::<_, Vec<f64>>::new();
        for edge in &model.edges {
            let construction = edge
                .curve()
                .and_then(|curve| curves.get(curve)?.geometry.procedural_construction());
            if let (Some(construction), Some(range)) = (construction, edge.param_range()) {
                edge_ends
                    .entry(construction)
                    .or_default()
                    .extend(range.get());
            }
        }
        Self {
            face_surfaces: model.faces.iter().map(|face| &face.surface).collect(),
            surfaces: model
                .surfaces
                .iter()
                .map(|surface| (&surface.id, surface))
                .collect(),
            curves,
            procedural_curves: model
                .procedural_curves
                .iter()
                .map(|procedural| (&procedural.id, procedural))
                .collect(),
            procedural_surfaces: model
                .procedural_surfaces
                .iter()
                .map(|procedural| (&procedural.id, procedural))
                .collect(),
            evaluated,
            model: OnceCell::new(),
            chart_work: WorkBudget::new(MAX_POINT_CHART_GEOMETRY_WORK),
            steps: RefCell::default(),
            found: None,
            edge_ends,
        }
    }

    /// The evaluation index of the written model.
    pub(in crate::xt::encode) fn model(&self) -> &ModelIndex<'a> {
        self.model
            .get_or_init(|| ModelIndex::new_model_only(self.evaluated))
    }
}

/// A chart that passes through the vertices of its edges is stated without
/// them: the reader takes them from the edges again.
///
/// The charts share the work of the model in the order in which `index` is
/// asked, and a chart takes it once: a model that keeps only the charts found
/// here finds them all again in the same order.
pub(in crate::xt::encode) fn chart(
    index: &ChartIndex<'_>,
    geometry: &CurveGeometry,
    context: &DecodeContext<'_>,
) -> Result<Option<Chart>, ResourceLimit> {
    let CurveGeometry::Procedural {
        construction,
        cache: Some(SolvedCurveGeometry::Nurbs(cache)),
    } = geometry
    else {
        return Ok(None);
    };
    if let Some(chart) = stepped_chart(index, construction, cache, context)? {
        return Ok(Some(chart));
    }
    let (Some(ends), Some(tolerance)) = (
        index.edge_ends.get(construction),
        (index.procedural_curves.get(construction))
            .and_then(|procedural| procedural.cache_fit_tolerance()),
    ) else {
        return Ok(None);
    };
    for stored in without_vertices(cache, ends, tolerance.get()) {
        if let Some(chart) = stepped_chart(index, construction, &stored, context)? {
            return Ok(Some(chart));
        }
    }
    Ok(None)
}

/// [`chart`] of the solved `cache` of `construction`, as it stands.
fn stepped_chart(
    index: &ChartIndex<'_>,
    construction: &ProceduralCurveId,
    cache: &NurbsCurve,
    context: &DecodeContext<'_>,
) -> Result<Option<Chart>, ResourceLimit> {
    let Some((chart, parameters)) = unscaled_chart(index, construction, cache) else {
        return Ok(None);
    };
    // A closed chart with a moved start holds two scales.
    let scales = 1 + usize::from(chart.points.first() == chart.points.last());
    let Some(steps) = unit_steps(index, construction, (&chart, &parameters, scales), context)?
    else {
        return Ok(None);
    };
    if let Some(base_scale) = base_scale(&steps, &parameters) {
        return Ok(Some(Chart {
            base_scale,
            ..chart
        }));
    }
    let Some((chart, parameters)) =
        stored_start(&steps, &parameters).and_then(|node| chart.read_from(&parameters, node))
    else {
        return Ok(None);
    };
    let Some(steps) = unit_steps(index, construction, (&chart, &parameters, 1), context)? else {
        return Ok(None);
    };
    Ok(base_scale(&steps, &parameters).map(|base_scale| Chart {
        base_scale,
        ..chart
    }))
}

/// The base scale with which `steps` state `parameters`.
fn base_scale(steps: &[f64], parameters: &[f64]) -> Option<f64> {
    let span = parameters.last()? - parameters.first()?;
    let length: f64 = steps.iter().sum();
    exact_base_scale(steps, parameters).or_else(|| {
        [1.0, span / length]
            .into_iter()
            .find(|scale| follows_steps(steps, parameters, *scale))
    })
}

/// The point at which a closed chart was stored to start, when the reader moved
/// its start to another point: the scale starts there again, so the steps before
/// it and after it follow two scales.
fn stored_start(steps: &[f64], parameters: &[f64]) -> Option<usize> {
    let scales = parameters
        .windows(2)
        .zip(steps)
        .map(|(pair, step)| (pair[1] - pair[0]) / step)
        .collect::<Vec<_>>();
    scales
        .windows(2)
        .enumerate()
        .max_by(|(_, left), (_, right)| {
            let change = |pair: &[f64]| (pair[1] / pair[0] - 1.0).abs();
            change(left).total_cmp(&change(right))
        })
        .map(|(index, _)| index + 1)
}

/// The parameter step of each chord of `chart` under a unit base scale, as
/// the reader takes it: by the native rule where the supports give a tangent
/// at each inner point, else the chord in metres. `None` when neither can state
/// `parameters` with at most `most` base scales, one after the other.
fn unit_steps(
    index: &ChartIndex<'_>,
    construction: &ProceduralCurveId,
    (chart, parameters, most): (&Chart, &[f64], usize),
    context: &DecodeContext<'_>,
) -> Result<Steps, ResourceLimit> {
    let chords = || {
        chart
            .points
            .windows(2)
            .map(|pair| Point3::distance(pair[0], pair[1]) / 1000.0)
            .collect::<Vec<_>>()
    };
    if let ([Some(first), Some(second)], 3..) = (&chart.supports, chart.points.len()) {
        let points = chart
            .points
            .iter()
            .map(|point| FinitePoint3::new(*point))
            .collect::<Option<Vec<_>>>();
        if let Some(points) = points {
            let points = PointChart::new(points, chart.base_parameter, 1.0);
            let known = index.steps.borrow().get(construction).and_then(|charts| {
                let (_, steps) = charts.iter().find(|(known, _)| *known == points)?;
                Some(steps.clone())
            });
            if let Some(steps) = known {
                return Ok(steps);
            }
            if index.chart_work.exhausted() {
                return Ok(None);
            }
            let budget = GeometryWorkBudget::from_context(context, index.chart_work.remaining());
            let shared = index.found.and_then(|found| {
                let key = chart_key(index.model(), [first, second], &points)?;
                Some((&found.0, key))
            });
            let known = shared.and_then(|(found, key)| found.borrow().get(&key).cloned());
            let steps = if let Some((steps, work)) = known {
                budget.charge_by(work);
                Some(steps)
            } else {
                let mut scales = ScaleRuns::new(&chart.points, parameters);
                let may_hold = scales.chords_hold();
                let mut stopped = false;
                let tangents = chart_tangents(
                    index.model(),
                    [first, second],
                    &points,
                    &budget,
                    |tangent| {
                        stopped = !may_hold && scales.after(tangent) > most;
                        !stopped
                    },
                )?;
                let steps = (!stopped).then(|| {
                    tangents
                        .and_then(|tangents| points.unit_steps(&tangents))
                        .unwrap_or_else(chords)
                });
                if let (Some((found, key)), Some(steps), false) =
                    (shared, &steps, budget.exhausted())
                {
                    let work = budget.consumed();
                    found.borrow_mut().insert(key, (steps.clone(), work));
                }
                steps
            };
            let paid = index.chart_work.consume_child(&budget).is_ok() && !budget.exhausted();
            if !paid {
                index.chart_work.exhaust();
            }
            let steps = steps.filter(|_| paid);
            index
                .steps
                .borrow_mut()
                .entry(construction.clone())
                .or_default()
                .push((points, steps.clone()));
            return Ok(steps);
        }
    }
    Ok(Some(chords()))
}

/// The scales that the chords of a chart take from its first point on, as the
/// search finds its tangents.
#[derive(Clone)]
struct ScaleRuns<'a> {
    points: &'a [Point3],
    parameters: &'a [f64],
    /// The scale of the native rule at the last chord seen, and its index.
    /// `None` once a tangent does not run along the chords beside it.
    scale: Option<f64>,
    chord: usize,
    /// The scales that state each chord since the last change.
    range: [f64; 2],
    runs: usize,
}

impl<'a> ScaleRuns<'a> {
    fn new(points: &'a [Point3], parameters: &'a [f64]) -> Self {
        let mut first = Self {
            points,
            parameters,
            scale: Some(1.0),
            chord: 0,
            range: [f64::NEG_INFINITY, f64::INFINITY],
            runs: 1,
        };
        first.add(0, 1.0);
        first
    }

    /// Whether one scale can state the chart by its chords alone.
    fn chords_hold(&self) -> bool {
        let mut chords = self.clone();
        for (chord, _) in self.points.windows(2).enumerate().skip(1) {
            chords.add(chord, 1.0);
        }
        chords.runs == 1
    }

    /// The scales up to the chord after the next inner point, whose tangent is
    /// `tangent`.
    fn after(&mut self, tangent: Vector3) -> usize {
        let unit = |at: usize| {
            let pair = self.points.get(at..at + 2)?;
            pair[1].vector_from(pair[0]).unit()
        };
        self.scale = (self.scale.zip(unit(self.chord)).zip(unit(self.chord + 1))).and_then(
            |((scale, before), after)| Some(scale * scale_change([before, after], tangent)?),
        );
        self.chord += 1;
        if let Some(scale) = self.scale {
            self.add(self.chord, scale);
        }
        self.runs
    }

    fn add(&mut self, chord: usize, scale: f64) {
        let (Some(points), Some(parameters), [first, .., last]) = (
            self.points.get(chord..chord + 2),
            self.parameters.get(chord..chord + 2),
            self.parameters,
        ) else {
            return;
        };
        let step = points[0].distance(points[1]) / 1000.0 * scale;
        if step <= 0.0 {
            return;
        }
        let at = (parameters[1] - parameters[0]) / step;
        let tolerance = CHART_PARAMETER_RELATIVE_TOLERANCE * (last - first).abs().max(1.0);
        let slack = 4.0 * tolerance / step + SCALE_SLACK * at.abs();
        let own = [at - slack, at + slack];
        let shared = [self.range[0].max(own[0]), self.range[1].min(own[1])];
        if shared[0] <= shared[1] {
            self.range = shared;
        } else {
            self.range = own;
            self.runs += 1;
        }
    }
}

/// The chart that [`chart`] states with a unit base scale, and the cache knot
/// of each of its points.
fn unscaled_chart(
    index: &ChartIndex<'_>,
    construction: &ProceduralCurveId,
    cache: &NurbsCurve,
) -> Option<(Chart, Vec<f64>)> {
    let procedural = *index.procedural_curves.get(construction)?;
    let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition() else {
        return None;
    };
    let chordal_error = procedural.stated_cache_fit_tolerance()?.get();
    let [first, second] = context.sides();
    let primary = first
        .surface
        .as_ref()
        .filter(|surface| written_support(index, surface, &mut SupportWalk::default()))?;
    if let Some(secondary) = &second.surface {
        if secondary == primary || !written_support(index, secondary, &mut SupportWalk::default()) {
            return None;
        }
    }
    if cache.degree() != 1 || cache.periodic() {
        return None;
    }
    let NurbsPoles3::Polynomial { points } = cache.pole_rows() else {
        return None;
    };
    let points: Vec<Point3> = points.iter().map(|point| point.get()).collect();
    let knots = cache.knots().as_slice();
    if points.len() < 2 || knots.len() != points.len() + 2 {
        return None;
    }
    let parameters = &knots[1..=points.len()];
    if knots.first() != parameters.first() || knots.last() != parameters.last() {
        return None;
    }
    let base_parameter = *parameters.first()?;
    let span = *parameters.last()? - base_parameter;
    let chord_length: f64 = points
        .windows(2)
        .map(|pair| Point3::distance(pair[0], pair[1]) / 1000.0)
        .sum();
    if !(span > 0.0 && chord_length > 0.0) {
        return None;
    }
    let certified = procedural
        .cache_fit_tolerance()
        .is_none_or(|effective| effective.get() <= chordal_error);
    let lanes = [first, second]
        .map(|side| complete_lane(side, knots).filter(|lane| separates_points(lane, &points)));
    Some((
        Chart {
            supports: [Some(primary.clone()), second.surface.clone()],
            points,
            base_parameter,
            base_scale: 1.0,
            chordal_error,
            lanes,
            certified,
        },
        parameters.to_vec(),
    ))
}

/// Whether `geometry` holds a degree-1 chart of an intersection on written
/// supports, whatever its parameters.
pub(in crate::xt::encode) fn holds_chart(index: &ChartIndex<'_>, geometry: &CurveGeometry) -> bool {
    let CurveGeometry::Procedural {
        construction,
        cache: Some(SolvedCurveGeometry::Nurbs(cache)),
    } = geometry
    else {
        return false;
    };
    unscaled_chart(index, construction, cache).is_some()
}

fn separates_points(lane: &[Point2], points: &[Point3]) -> bool {
    lane.windows(2)
        .zip(points.windows(2))
        .all(|(pairs, chord)| pairs[0] != pairs[1] || chord[0] == chord[1])
}

fn complete_lane(side: &IntcurveSupportSide, knots: &[f64]) -> Option<Vec<Point2>> {
    side.surface.as_ref()?;
    let pcurve = side.pcurve.as_ref()?;
    if pcurve.parameter_range.is_some() || pcurve_holds_null_parameter(&pcurve.geometry) {
        return None;
    }
    let PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry else {
        return None;
    };
    if nurbs.degree() != 1 || nurbs.periodic() || nurbs.weights().is_some() {
        return None;
    }
    let lane_knots = nurbs.knots().as_slice();
    let span = knots
        .last()
        .zip(knots.first())
        .map_or(0.0, |(last, first)| last - first);
    let tolerance = CHART_PARAMETER_RELATIVE_TOLERANCE * span.abs().max(1.0);
    if lane_knots.len() != knots.len()
        || lane_knots
            .iter()
            .zip(knots)
            .any(|(lane, chart)| (lane - chart).abs() > tolerance)
    {
        return None;
    }
    Some(
        nurbs
            .control_points()
            .into_iter()
            .map(cadmpeg_ir::units::FinitePoint2::get)
            .collect(),
    )
}

pub(in crate::xt::encode) fn written_surface<'a>(
    index: &ChartIndex<'a>,
    id: &'a SurfaceId,
) -> bool {
    written_support(index, id, &mut SupportWalk::default())
}

/// Whether the transmit writer states the blend `definition` and every surface
/// and curve that it names.
pub(in crate::xt::encode) fn written_blend<'a>(
    index: &ChartIndex<'a>,
    definition: &'a ProceduralSurfaceDefinition,
) -> bool {
    written_construction(index, definition, &mut SupportWalk::default())
}

#[derive(Default)]
struct SupportWalk<'a> {
    chain: BTreeSet<&'a SurfaceId>,
    settled: BTreeMap<&'a SurfaceId, bool>,
}

fn written_support<'a>(
    index: &ChartIndex<'a>,
    id: &'a SurfaceId,
    walk: &mut SupportWalk<'a>,
) -> bool {
    if index.face_surfaces.contains(id) {
        return true;
    }
    let Some(surface) = index.surfaces.get(id) else {
        return false;
    };
    match &surface.geometry {
        SurfaceGeometry::Solved(solved) => surface_has_record(solved),
        SurfaceGeometry::Procedural { cache: Some(_), .. } => true,
        SurfaceGeometry::Procedural {
            construction,
            cache: None,
        } => {
            if let Some(&settled) = walk.settled.get(id) {
                return settled;
            }
            if !walk.chain.insert(id) {
                return false;
            }
            let written = index
                .procedural_surfaces
                .get(construction)
                .is_some_and(|procedural| {
                    written_construction(index, procedural.definition(), walk)
                });
            walk.chain.remove(id);
            walk.settled.insert(id, written);
            written
        }
    }
}

fn written_construction<'a>(
    index: &ChartIndex<'a>,
    definition: &'a ProceduralSurfaceDefinition,
    walk: &mut SupportWalk<'a>,
) -> bool {
    match SurfaceRecord::of(definition) {
        Ok(SurfaceRecord::Offset(offset)) => written_support(index, offset.support(), walk),
        Ok(SurfaceRecord::Spun(revolution)) => solved_curve(index, revolution.directrix()),
        Ok(SurfaceRecord::Swept(sweep)) => {
            solved_curve(index, sweep.directrix())
                && SumSquaresUnitVector3::new(sweep.direction().get()).is_some()
        }
        Ok(SurfaceRecord::Blend {
            supports: [first, second],
            spine,
            ..
        }) => {
            written_curve(index, spine)
                && written_support(index, &first.surface, walk)
                && written_support(index, &second.surface, walk)
        }
        Err(_) => false,
    }
}

fn written_curve(index: &ChartIndex<'_>, id: &CurveId) -> bool {
    index.curves.get(id).is_some_and(|curve| {
        matches!(
            curve.geometry,
            CurveGeometry::Solved(
                SolvedCurveGeometry::Line(_)
                    | SolvedCurveGeometry::Circle(_)
                    | SolvedCurveGeometry::Ellipse(_)
                    | SolvedCurveGeometry::Nurbs(_)
            ) | CurveGeometry::Procedural {
                cache: Some(
                    SolvedCurveGeometry::Line(_)
                        | SolvedCurveGeometry::Circle(_)
                        | SolvedCurveGeometry::Ellipse(_)
                        | SolvedCurveGeometry::Nurbs(_)
                ),
                ..
            }
        )
    })
}

fn solved_curve(index: &ChartIndex<'_>, id: &CurveId) -> bool {
    index.curves.get(id).is_some_and(|curve| {
        matches!(
            curve.geometry,
            CurveGeometry::Solved(
                SolvedCurveGeometry::Line(_)
                    | SolvedCurveGeometry::Circle(_)
                    | SolvedCurveGeometry::Ellipse(_)
                    | SolvedCurveGeometry::Nurbs(_)
            )
        )
    })
}

// resource-cap: MAX_BASE_SCALE_BISECTION_STEPS = N
const MAX_BASE_SCALE_BISECTION_STEPS: u32 = u64::BITS;

fn stepped_parameters(
    steps: &[f64],
    first: f64,
    base_scale: f64,
) -> impl Iterator<Item = f64> + '_ {
    steps.iter().scan(first, move |parameter, step| {
        *parameter += step * base_scale;
        Some(*parameter)
    })
}

fn exact_base_scale(steps: &[f64], parameters: &[f64]) -> Option<f64> {
    let (&first, rest) = parameters.split_first()?;
    let reaches = |scale: f64| {
        stepped_parameters(steps, first, scale)
            .zip(rest)
            .all(|(parameter, expected)| parameter >= *expected)
    };
    let reproduces = |scale: f64| {
        stepped_parameters(steps, first, scale)
            .zip(rest)
            .all(|(parameter, expected)| parameter == *expected)
    };
    if reproduces(1.0) {
        return Some(1.0);
    }
    let mut low = f64::from_bits(1).to_bits();
    let mut high = f64::MAX.to_bits();
    if !reaches(f64::from_bits(high)) {
        return None;
    }
    for _ in 0..MAX_BASE_SCALE_BISECTION_STEPS {
        if low >= high {
            break;
        }
        let middle = low + (high - low) / 2;
        if reaches(f64::from_bits(middle)) {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    let scale = f64::from_bits(high);
    reproduces(scale).then_some(scale)
}

fn follows_steps(steps: &[f64], parameters: &[f64], base_scale: f64) -> bool {
    let Some((&first, rest)) = parameters.split_first() else {
        return false;
    };
    let span = parameters.last().map_or(0.0, |last| (last - first).abs());
    let tolerance = CHART_PARAMETER_RELATIVE_TOLERANCE * span.max(1.0);
    stepped_parameters(steps, first, base_scale)
        .zip(rest)
        .all(|(parameter, expected)| (parameter - expected).abs() <= tolerance)
}

#[derive(Clone)]
pub(super) struct IntersectionPlan {
    pub(super) chart: Chart,
    pub(super) chart_xmt: u32,
    pub(super) limits: [u32; 2],
    pub(super) data: Option<SupportData>,
}

#[derive(Clone)]
pub(super) struct SupportData {
    pub(super) xmt: u32,
    marker: u8,
    values: Vec<f64>,
}

const FIRST_SUPPORT_MARKER: u8 = 2;
const BOTH_SUPPORTS_MARKER: u8 = 4;

/// The `INTERSECTION_DATA` values of the serialized `lanes` of supports 0 and
/// 1, or `None` when neither lane is stated. A side without a lane in a
/// two-support tuple states the missing-parameter sentinel.
pub(super) fn support_values(lanes: [Option<Vec<[f64; 2]>>; 2]) -> Option<(u8, Vec<f64>)> {
    match lanes {
        [None, None] => None,
        [Some(first), None] => Some((FIRST_SUPPORT_MARKER, first.into_iter().flatten().collect())),
        [first, Some(second)] => {
            let mut values = Vec::new();
            for (ordinal, pair) in second.into_iter().enumerate() {
                let first = first
                    .as_ref()
                    .and_then(|lane| lane.get(ordinal).copied())
                    .unwrap_or([MISSING_TOLERANCE; 2]);
                values.extend(first);
                values.extend(pair);
            }
            Some((BOTH_SUPPORTS_MARKER, values))
        }
    }
}

impl SupportData {
    pub(super) fn new(xmt: u32, (marker, values): (u8, Vec<f64>)) -> Self {
        Self {
            xmt,
            marker,
            values,
        }
    }
}

pub(super) const MAXIMUM_NODE_TYPE: u16 = kind::INTERSECTION_DATA;

const BASE_INTERSECTION_FIELDS: usize = 11;

const INTERSECTION_DATA_FIELDS: [Descriptor; 2] =
    [value("uv_type", "u"), variable("values", 0, "f")];

pub(super) fn declaration(kind: u16) -> Option<Vec<u8>> {
    match kind {
        kind::INTERSECTION => {
            let mut out = vec![u8::try_from(BASE_INTERSECTION_FIELDS + 1).ok()?];
            out.extend(std::iter::repeat_n(b'C', BASE_INTERSECTION_FIELDS));
            out.push(b'A');
            out.extend(pointer("intersection_data", kind::INTERSECTION_DATA).encoded()?);
            out.push(b'Z');
            Some(out)
        }
        kind::INTERSECTION_DATA => declare(
            "INTERSECTION_DATA",
            "Intersection data",
            &INTERSECTION_DATA_FIELDS,
        ),
        _ => None,
    }
}

pub(super) fn write(
    out: &mut Sink,
    profile: &EmitterProfile<'_>,
    xmt: u32,
    owner: u32,
    plan: &IntersectionPlan,
    supports: [u32; 2],
) -> Result<(), CodecError> {
    let chart = &plan.chart;
    let embedded = out.declared.is_some();
    if plan.data.is_some() && !embedded {
        return Err(CodecError::malformed(
            "XT support-UV data requires an embedded-schema stream",
        ));
    }
    node(out, kind::INTERSECTION, xmt, |f| {
        f.u32(xmt);
        f.ptr(1)?;
        f.ptr(owner)?;
        f.ptr(1)?;
        f.ptr(1)?;
        f.ptr(1)?;
        f.byte(b'+');
        f.ptr(supports[0])?;
        f.ptr(supports[1])?;
        f.ptr(plan.chart_xmt)?;
        f.ptr(plan.limits[0])?;
        f.ptr(plan.limits[1])?;
        if embedded {
            f.ptr(plan.data.as_ref().map_or(1, |data| data.xmt))?;
        }
        Ok(())
    })?;
    let count = u32::try_from(chart.points.len())
        .map_err(|_| CodecError::malformed("XT chart point count does not fit u32"))?;
    node_with_count(out, kind::CHART, Some(count), plan.chart_xmt, |f| {
        f.real(chart.base_parameter);
        f.real(chart.base_scale);
        f.u32(count);
        f.real(metres(chart.chordal_error, profile));
        f.real(NULL_REAL);
        f.real(NULL_REAL);
        f.real(NULL_REAL);
        for point in &chart.points {
            f.vector(metres_vec(*point, profile));
        }
        Ok(())
    })?;
    let endpoints = [chart.points.first(), chart.points.last()];
    for (limit, endpoint) in plan.limits.into_iter().zip(endpoints) {
        let endpoint =
            endpoint.ok_or_else(|| CodecError::malformed("XT chart states no endpoint"))?;
        node_with_count(out, kind::LIMIT, Some(1), limit, |f| {
            f.byte(HARD_LIMIT);
            f.vector(metres_vec(*endpoint, profile));
            Ok(())
        })?;
    }
    if let Some(data) = &plan.data {
        let count = u32::try_from(data.values.len())
            .map_err(|_| CodecError::malformed("XT support-UV value count does not fit u32"))?;
        node_with_count(out, kind::INTERSECTION_DATA, Some(count), data.xmt, |f| {
            f.byte(data.marker);
            for value in &data.values {
                f.real(*value);
            }
            Ok(())
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
