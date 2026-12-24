// SPDX-License-Identifier: Apache-2.0
//! Trimmed sketch-region resolution for sketches whose arrangement requires
//! NURBS intersections or custom tolerance cuts outside `cadmpeg-ir`.

use super::nurbs_intersections::{point_on_nurbs_segment, split_parameters_for_spans, NurbsSpans};
use super::{directed_angle_parameter, point_distance, point_segment_distance};
use crate::design::profiles::SketchProfileBoundaryUse;
use crate::design::sketches::{Sketch, SketchEntity, SketchGeometry};
use crate::history_records::fast_map::FastMap;
use cadmpeg_core::convert::f64_from_index;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::selection::{BoundaryUse, Fragment, SketchRegion};
use cadmpeg_ir::math::planar::line_projection_parameter;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::units::FinitePoint2;
use std::f64::consts::{PI, TAU};
use std::ops::Range;
use std::sync::{Arc, PoisonError, RwLock};

/// Largest distance in millimetres between a point and a curve for matching a
/// curve endpoint or cut parameter.
const EPS_CUT_MM: f64 = 1.0e-5;

/// Distance tolerance multiplier relative to `tolerance` for matching trimmed
/// use endpoints to cut points along a curve.
const EPS_USE_END_FACTOR: f64 = 2.0;

/// Minimum endpoint-matching tolerance in millimetres.
const EPS_USE_END_FLOOR_MM: f64 = 2.0 * EPS_CUT_MM;

/// Distance tolerance multiplier relative to `tolerance` for closing consecutive
/// boundary steps in a trimmed region ring.
const EPS_RING_GAP_FACTOR: f64 = 4.0;

/// Minimum ring-closure gap tolerance in millimetres.
const EPS_RING_GAP_FLOOR_MM: f64 = 4.0 * EPS_CUT_MM;

/// Largest rise from a curve, as a share of the distance between a computed
/// crossing and a curve end, at which the end lies on the curve as closely as
/// the crossing does. The rise at a tangency is the distance over the diameter,
/// which stays below this share for radii from 0.01 mm.
const END_ON_CURVE_SLOPE: f64 = 1.0e-3;

/// Smallest enclosed area in square millimetres for an oriented ring.
const EPS_RING_AREA_MM2: f64 = 1.0e-10;

/// Trapezoidal quadrature segments used to compute the signed area contribution
/// of each trimmed NURBS boundary step.
const NURBS_AREA_SAMPLES: usize = 64;

enum TrimmedCurve {
    Line {
        start: Point2,
        end: Point2,
    },
    Circle {
        center: Point2,
        radius: f64,
    },
    Arc {
        center: Point2,
        radius: f64,
        start: f64,
        end: f64,
    },
    Nurbs {
        spans: NurbsSpans,
    },
}

#[derive(Clone)]
struct CoveredPiece {
    fragment: Option<Fragment>,
    from: f64,
    to: f64,
    /// The parameters of the stated ends, in the direction of the curve.
    stated: [f64; 2],
}

/// A parameter at which a curve is cut.
#[derive(Clone, Copy)]
struct Cut {
    at: f64,
    /// The computed crossing that gives the cut. `None` for a curve end.
    crossing: Option<Point2>,
}

impl Cut {
    fn end(at: f64) -> Self {
        Self { at, crossing: None }
    }
}

struct RingStep<'a> {
    entity: &'a SketchEntityId,
    curve_index: usize,
    fragment: Option<Fragment>,
    from: f64,
    to: f64,
    stated: [f64; 2],
}

pub(super) struct TrimmedSketchData {
    curves: Vec<(SketchEntityId, TrimmedCurve, [Point2; 2])>,
    by_id: FastMap<SketchEntityId, usize>,
    /// The computed crossings, the curve ends, and the seams of circles.
    points: Vec<Point2>,
    /// The curve ends in `points`.
    ends: Range<usize>,
    eps_cut: f64,
    eps_end: f64,
    eps_gap: f64,
    pieces_cache: RwLock<FastMap<usize, Option<Arc<Vec<CoveredPiece>>>>>,
}

type TrimmedSketchKey = (usize, usize, usize, u64);
type TrimmedSketchMap = FastMap<TrimmedSketchKey, Option<Arc<TrimmedSketchData>>>;

/// Thread-safe cache of precomputed trimmed-sketch intersection data, keyed by
/// `(sketch_ptr, entities_ptr, entities_len, tolerance.to_bits())`.
#[derive(Default)]
pub(crate) struct TrimmedSketchCache {
    entries: RwLock<TrimmedSketchMap>,
}

impl TrimmedSketchCache {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(super) fn get_or_build(
        &self,
        sketch: &Sketch,
        entities: &[SketchEntity],
        tolerance: f64,
    ) -> Option<Arc<TrimmedSketchData>> {
        let key = (
            std::ptr::from_ref(sketch).addr(),
            entities.as_ptr().addr(),
            entities.len(),
            tolerance.to_bits(),
        );
        if let Some(hit) = self
            .entries
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .cloned()
        {
            return hit;
        }
        let built = TrimmedSketchData::build(sketch, entities, tolerance).map(Arc::new);
        self.entries
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(key)
            .or_insert_with(|| built.clone())
            .clone()
    }
}

impl TrimmedSketchData {
    fn build(sketch: &Sketch, entities: &[SketchEntity], tolerance: f64) -> Option<Self> {
        let mut curves = Vec::new();
        let mut by_id = FastMap::default();
        for entity in entities {
            if entity.sketch != sketch.id || entity.construction {
                continue;
            }
            let Some(curve) = TrimmedCurve::from_entity(entity) else {
                continue;
            };
            let bounds = curve.bounds();
            let index = curves.len();
            by_id.insert(entity.id().clone(), index);
            curves.push((entity.id().clone(), curve, bounds));
        }

        let eps_cut = tolerance.max(EPS_CUT_MM);
        let eps_end = (EPS_USE_END_FACTOR * tolerance).max(EPS_USE_END_FLOOR_MM);
        let eps_gap = (EPS_RING_GAP_FACTOR * tolerance).max(EPS_RING_GAP_FLOOR_MM);

        let work = super::ProfileGeometryWork::new();
        let nodes = super::arrangement_intersection_nodes(sketch, entities, false, eps_cut, &work)?;
        let (points, ends) = intersection_points(&curves, nodes, eps_cut)?;
        Some(Self {
            curves,
            by_id,
            points,
            ends,
            eps_cut,
            eps_end,
            eps_gap,
            pieces_cache: RwLock::default(),
        })
    }

    fn pieces(&self, curve_index: usize) -> Option<Arc<Vec<CoveredPiece>>> {
        if let Some(hit) = self
            .pieces_cache
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&curve_index)
            .cloned()
        {
            return hit;
        }
        let built = compute_pieces(self, curve_index).map(Arc::new);
        self.pieces_cache
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(curve_index)
            .or_insert_with(|| built.clone())
            .clone()
    }

    /// The candidate cuts of `curve`, whose box is `bounds`, in the order of
    /// `points`. The ends of an open curve are not candidates.
    fn cuts_on<'a>(
        &'a self,
        curve: &'a TrimmedCurve,
        bounds: [Point2; 2],
    ) -> impl Iterator<Item = Cut> + 'a {
        self.points
            .iter()
            .enumerate()
            .filter(move |(_, point)| point_in_box(**point, bounds, self.eps_cut))
            .filter_map(move |(index, point)| {
                Some(Cut {
                    at: curve.cut_parameter(*point, self.eps_cut)?,
                    crossing: (index < self.ends.start).then_some(*point),
                })
            })
    }

    /// The nearest curve end that lies on every curve through `crossing` as
    /// closely as `crossing` does, or `crossing` where there is none. Curves
    /// that run along one another fix their crossing poorly in that direction.
    fn stated_crossing(&self, crossing: Point2) -> Point2 {
        let mut nearest: Option<(f64, Point2)> = None;
        for end in &self.points[self.ends.clone()] {
            let moved = point_distance(*end, crossing);
            if moved > self.eps_end || nearest.is_some_and(|(best, _)| best <= moved) {
                continue;
            }
            let on_all = self.curves.iter().all(|(_, curve, bounds)| {
                !point_in_box(crossing, *bounds, self.eps_cut)
                    || curve.holds_as_closely(crossing, *end, self.eps_cut)
            });
            if on_all {
                nearest = Some((moved, *end));
            }
        }
        nearest.map_or(crossing, |(_, end)| end)
    }

    /// The parameters that `cuts` of `curve` state. A cut keeps its own
    /// parameter where the stated point belongs to the cut before it.
    fn stated_parameters(&self, curve: &TrimmedCurve, cuts: &[Cut]) -> Option<Vec<f64>> {
        cuts.iter()
            .enumerate()
            .map(|(index, cut)| {
                let Some(crossing) = cut.crossing else {
                    return Some(cut.at);
                };
                let end = self.stated_crossing(crossing);
                if end == crossing {
                    return Some(cut.at);
                }
                let Some(parameter) = curve.cut_parameter(end, self.eps_cut) else {
                    return Some(cut.at);
                };
                let before = cuts[(index + cuts.len() - 1) % cuts.len()].at;
                let apart = point_distance(curve.point_at(before)?, curve.point_at(parameter)?);
                if apart <= self.eps_end {
                    return Some(cut.at);
                }
                Some(if curve.is_circle() {
                    cut.at + (parameter - cut.at + PI).rem_euclid(TAU) - PI
                } else {
                    parameter
                })
            })
            .collect()
    }

    fn resolve(
        &self,
        outer: &[SketchProfileBoundaryUse],
        holes: &[Vec<SketchProfileBoundaryUse>],
    ) -> Option<SketchRegion> {
        let outer = orient_ring(self, outer, false)?;
        let holes = holes
            .iter()
            .map(|hole| orient_ring(self, hole, true))
            .collect::<Option<Vec<_>>>()?;
        Some(SketchRegion { outer, holes })
    }
}

/// Resolves a trimmed sketch region `(outer, holes)` directly from the sketch's
/// entities and `NurbsSpans`, returning `None` if any curve is unreadable, cuts
/// do not match the boundary uses, or the rings do not close with nonzero area.
pub(crate) fn trimmed_sketch_region(
    sketch: &Sketch,
    entities: &[SketchEntity],
    outer: &[SketchProfileBoundaryUse],
    holes: &[Vec<SketchProfileBoundaryUse>],
    tolerance: f64,
) -> Option<SketchRegion> {
    let data = TrimmedSketchData::build(sketch, entities, tolerance)?;
    data.resolve(outer, holes)
}

/// Resolves a trimmed sketch region `(outer, holes)` using a shared
/// [`TrimmedSketchCache`] so intersection nodes and cut pieces are computed
/// once per `(sketch, entities, tolerance)`.
pub(crate) fn trimmed_sketch_region_cached(
    cache: &TrimmedSketchCache,
    sketch: &Sketch,
    entities: &[SketchEntity],
    outer: &[SketchProfileBoundaryUse],
    holes: &[Vec<SketchProfileBoundaryUse>],
    tolerance: f64,
) -> Option<SketchRegion> {
    let data = cache.get_or_build(sketch, entities, tolerance)?;
    data.resolve(outer, holes)
}

/// Whether each of `curves`, which are not construction geometry, meets none
/// of the others. A curve on the same line or circle does not count as met.
/// `None` when an intersection is unreadable or the budget of `work` ends.
pub(crate) fn detached_curves(
    sketch: &Sketch,
    curves: &[&SketchEntity],
    tolerance: f64,
    work: &super::ProfileGeometryWork,
) -> Option<Vec<bool>> {
    let charged = curves
        .len()
        .checked_mul(curves.len())
        .is_some_and(|count| work.arrangement.charge_by(count));
    if !charged {
        work.arrangement_skipped.set(true);
        return None;
    }
    let eps_cut = tolerance.max(EPS_CUT_MM);
    let bounds = curves
        .iter()
        .map(|curve| super::arrangement_focus_bounds(curve))
        .collect::<Vec<_>>();
    let mut detached = curves.iter().map(|_| true).collect::<Vec<_>>();
    for (index, curve) in curves.iter().enumerate() {
        for (other, other_curve) in curves.iter().enumerate().skip(index + 1) {
            let apart = bounds[index]
                .zip(bounds[other])
                .is_some_and(|(left, right)| !super::bounds_meet(left, right, eps_cut));
            if apart
                || !(detached[index] || detached[other])
                || super::entities_share_carrier(&[*curve, *other_curve], eps_cut)
            {
                continue;
            }
            let pair = [(*curve).clone(), (*other_curve).clone()];
            if !super::arrangement_intersection_nodes(sketch, &pair, false, eps_cut, work)?
                .is_empty()
            {
                detached[index] = false;
                detached[other] = false;
            }
        }
    }
    Some(detached)
}

impl TrimmedCurve {
    fn from_entity(entity: &SketchEntity) -> Option<Self> {
        match &entity.geometry {
            SketchGeometry::Curve(PlanarCurve::Line { start, end }) => Some(Self::Line {
                start: start.get(),
                end: end.get(),
            }),
            SketchGeometry::Curve(PlanarCurve::Circle { center, radius }) => Some(Self::Circle {
                center: center.get(),
                radius: radius.get(),
            }),
            SketchGeometry::Curve(PlanarCurve::Arc {
                center,
                radius,
                start,
                end,
            }) => Some(Self::Arc {
                center: center.get(),
                radius: radius.get(),
                start: start.get(),
                end: end.get(),
            }),
            SketchGeometry::Curve(PlanarCurve::Nurbs(curve)) => Some(Self::Nurbs {
                spans: NurbsSpans::build(curve)?,
            }),
            _ => None,
        }
    }

    fn bounds(&self) -> [Point2; 2] {
        match self {
            Self::Line { start, end } => [
                Point2::new(start.u.min(end.u), start.v.min(end.v)),
                Point2::new(start.u.max(end.u), start.v.max(end.v)),
            ],
            Self::Circle { center, radius } | Self::Arc { center, radius, .. } => {
                let r = *radius;
                [
                    Point2::new(center.u - r, center.v - r),
                    Point2::new(center.u + r, center.v + r),
                ]
            }
            Self::Nurbs { spans } => spans.bounds(),
        }
    }

    fn domain(&self) -> [f64; 2] {
        match self {
            Self::Line { .. } => [0.0, 1.0],
            Self::Circle { .. } => [0.0, TAU],
            Self::Arc { start, end, .. } => [*start, *end],
            Self::Nurbs { spans } => spans.domain(),
        }
    }

    fn is_circle(&self) -> bool {
        matches!(self, Self::Circle { .. })
    }

    fn point_at(&self, t: f64) -> Option<Point2> {
        match self {
            Self::Line { start, end } => Some(Point2::new(
                start.u + t * (end.u - start.u),
                start.v + t * (end.v - start.v),
            )),
            Self::Circle { center, radius } | Self::Arc { center, radius, .. } => Some(
                Point2::new(center.u + radius * t.cos(), center.v + radius * t.sin()),
            ),
            Self::Nurbs { spans } => spans.eval_point(t),
        }
    }

    /// The parameter of a point within `eps_cut` of a line, an arc or a
    /// circle. `None` at and beyond the ends of a line or an arc, and for a
    /// spline.
    fn cut_parameter(&self, point: Point2, eps_cut: f64) -> Option<f64> {
        let inside = |fraction: f64| fraction > 0.0 && fraction < 1.0;
        match self {
            Self::Line { start, end } => {
                if point_segment_distance(point, (*start, *end)) > eps_cut {
                    return None;
                }
                let along = line_projection_parameter(*start, *end, point)?.get();
                inside(along).then_some(along)
            }
            Self::Circle { center, radius } | Self::Arc { center, radius, .. } => {
                if (point_distance(point, *center) - radius).abs() > eps_cut {
                    return None;
                }
                let angle = (point.v - center.v).atan2(point.u - center.u);
                let Self::Arc { start, end, .. } = self else {
                    return Some(angle.rem_euclid(TAU));
                };
                let along = directed_angle_parameter(angle, *start, *end)?;
                inside(along).then_some(*start + along * (*end - *start))
            }
            Self::Nurbs { .. } => None,
        }
    }

    /// The distance of a point from a line, an arc or a circle. `None` for a
    /// spline.
    fn distance(&self, point: Point2) -> Option<f64> {
        match self {
            Self::Line { start, end } => Some(point_segment_distance(point, (*start, *end))),
            Self::Circle { center, radius } => {
                Some((point_distance(point, *center) - radius).abs())
            }
            Self::Arc {
                center,
                radius,
                start,
                end,
            } => {
                let angle = (point.v - center.v).atan2(point.u - center.u);
                if directed_angle_parameter(angle, *start, *end).is_some() {
                    return Some((point_distance(point, *center) - radius).abs());
                }
                let [first, last] = self.endpoints()?;
                Some(point_distance(point, first).min(point_distance(point, last)))
            }
            Self::Nurbs { .. } => None,
        }
    }

    /// Whether `end` lies on the curve as closely as `crossing` does. True for
    /// a curve that does not run through `crossing`.
    fn holds_as_closely(&self, crossing: Point2, end: Point2, eps_cut: f64) -> bool {
        let slack = END_ON_CURVE_SLOPE * point_distance(crossing, end);
        if let Self::Nurbs { spans } = self {
            return !point_on_nurbs_segment(spans, spans.domain(), crossing, eps_cut)
                || point_on_nurbs_segment(spans, spans.domain(), end, slack);
        }
        self.distance(crossing)
            .zip(self.distance(end))
            .is_some_and(|(before, after)| before > eps_cut || after <= before + slack)
    }

    fn endpoints(&self) -> Option<[Point2; 2]> {
        if self.is_circle() {
            return None;
        }
        let [a, b] = self.domain();
        Some([self.point_at(a)?, self.point_at(b)?])
    }

    fn doubled_area(&self, from: f64, to: f64, about: Point2) -> Option<f64> {
        let offset = |pt: Point2| Point2::new(pt.u - about.u, pt.v - about.v);
        match self {
            Self::Line { .. } => {
                let a = offset(self.point_at(from)?);
                let b = offset(self.point_at(to)?);
                Some(a.u * b.v - b.u * a.v)
            }
            Self::Circle { center, radius } | Self::Arc { center, radius, .. } => {
                let center = offset(*center);
                Some(
                    radius * radius * (to - from)
                        + radius
                            * (center.u * (to.sin() - from.sin())
                                - center.v * (to.cos() - from.cos())),
                )
            }
            Self::Nurbs { spans } => {
                let mut sum = 0.0;
                let mut prev = offset(spans.eval_point(from)?);
                let total = f64_from_index(NURBS_AREA_SAMPLES)?;
                for step in 1..=NURBS_AREA_SAMPLES {
                    let frac = f64_from_index(step)? / total;
                    let cur = offset(spans.eval_point(from + (to - from) * frac)?);
                    sum += prev.u * cur.v - cur.u * prev.v;
                    prev = cur;
                }
                Some(sum)
            }
        }
    }
}

/// Relative coordinate slack added to bounding-box prefilters so floating-point
/// rounding never skips a point within `eps_cut` of a curve.
const BOX_FILTER_SCALE_SLACK: f64 = 1.0e-12;

fn point_in_box(pt: Point2, [lo, hi]: [Point2; 2], eps_cut: f64) -> bool {
    if !lo.u.is_finite()
        || !lo.v.is_finite()
        || !hi.u.is_finite()
        || !hi.v.is_finite()
        || !eps_cut.is_finite()
    {
        return true;
    }
    let scale = lo.u.abs().max(hi.u.abs()).max(lo.v.abs()).max(hi.v.abs());
    let margin = eps_cut + scale * BOX_FILTER_SCALE_SLACK;
    pt.u >= lo.u - margin && pt.u <= hi.u + margin && pt.v >= lo.v - margin && pt.v <= hi.v + margin
}

fn orient_ring(
    data: &TrimmedSketchData,
    ring: &[SketchProfileBoundaryUse],
    hole: bool,
) -> Option<Vec<BoundaryUse>> {
    let curves = &data.curves;
    let eps_end = data.eps_end;
    let eps_gap = data.eps_gap;
    if ring.is_empty() {
        return None;
    }
    let mut steps = Vec::new();
    for usage in ring {
        let curve_index = *data.by_id.get(&usage.entity)?;
        let pieces = data.pieces(curve_index)?;
        let (_, curve, _) = &curves[curve_index];
        let mut covered = cover_curve(curve, &pieces, usage.parameter_range.endpoints(), eps_end)?;
        if usage.reversed {
            covered.reverse();
        }
        for piece in covered {
            let (from, to) = if usage.reversed {
                (piece.to, piece.from)
            } else {
                (piece.from, piece.to)
            };
            steps.push(RingStep {
                entity: &curves[curve_index].0,
                curve_index,
                fragment: piece.fragment,
                from,
                to,
                stated: piece.stated,
            });
        }
    }

    for (step, next) in steps.iter().zip(steps.iter().cycle().skip(1)) {
        let end = curves[step.curve_index].1.point_at(step.to)?;
        let start = curves[next.curve_index].1.point_at(next.from)?;
        if point_distance(end, start) > eps_gap {
            return None;
        }
    }

    let first = steps.first()?;
    let about = curves[first.curve_index].1.point_at(first.from)?;
    let mut doubled = 0.0;
    for step in &steps {
        doubled += curves[step.curve_index]
            .1
            .doubled_area(step.from, step.to, about)?;
    }
    if !doubled.is_finite() || doubled.abs() <= 2.0 * EPS_RING_AREA_MM2 {
        return None;
    }
    if (doubled < 0.0) != hole {
        steps.reverse();
        for step in &mut steps {
            std::mem::swap(&mut step.from, &mut step.to);
        }
    }

    if let [only] = steps.as_slice() {
        if only.fragment.is_none() && curves[only.curve_index].1.is_circle() {
            return Some(vec![BoundaryUse::whole(only.entity.clone())]);
        }
    }

    steps
        .into_iter()
        .map(|step| {
            let curve = &curves[step.curve_index].1;
            let [d_lo, d_hi] = curve.domain();
            let [low, high] = step.stated;
            let ends = curve
                .point_at(low)
                .and_then(|pt| FinitePoint2::try_from(pt).ok())
                .zip(
                    curve
                        .point_at(high)
                        .and_then(|pt| FinitePoint2::try_from(pt).ok()),
                )
                .map(|(start, end)| [start, end]);
            let reversed = (step.to < step.from) != (d_hi < d_lo);
            Some(BoundaryUse {
                entity: step.entity.clone(),
                fragment: step.fragment.map(|fragment| Fragment { ends, ..fragment }),
                reversed: Some(reversed),
            })
        })
        .collect()
}

fn intersection_points(
    curves: &[(SketchEntityId, TrimmedCurve, [Point2; 2])],
    mut points: Vec<Point2>,
    eps_cut: f64,
) -> Option<(Vec<Point2>, Range<usize>)> {
    let first_end = points.len();
    for (_, curve, _) in curves {
        if let Some(ends) = curve.endpoints() {
            points.extend(ends);
        }
    }
    let ends = first_end..points.len();
    for (_, curve, _) in curves {
        if let TrimmedCurve::Circle { center, radius } = curve {
            let angles = super::arrangement_circle_angles(
                &points,
                *center,
                PositiveLength::try_from(*radius).ok()?,
                eps_cut,
            );
            let extra = match angles.as_slice() {
                [] => [Some(0.0), Some(PI)],
                [angle] => [Some(angle + PI), None],
                _ => [None, None],
            };
            for angle in extra.into_iter().flatten() {
                points.push(Point2::new(
                    center.u + radius * angle.cos(),
                    center.v + radius * angle.sin(),
                ));
            }
        }
    }
    Some((points, ends))
}

fn compute_pieces(data: &TrimmedSketchData, curve_index: usize) -> Option<Vec<CoveredPiece>> {
    let (_, curve, curve_bounds) = &data.curves[curve_index];
    let (eps_cut, eps_end) = (data.eps_cut, data.eps_end);
    let (bounds, stated) = match curve {
        TrimmedCurve::Nurbs { spans } => {
            let filtered: Vec<Point2> = data
                .points
                .iter()
                .copied()
                .filter(|&pt| point_in_box(pt, *curve_bounds, eps_cut))
                .collect();
            let bounds = split_parameters_for_spans(spans, curve.domain(), &filtered, eps_cut)?;
            (bounds.clone(), bounds)
        }
        TrimmedCurve::Circle { radius, .. } => {
            let mut cuts: Vec<Cut> = data.cuts_on(curve, *curve_bounds).collect();
            cuts.sort_by(|a, b| a.at.total_cmp(&b.at));
            let mut deduped: Vec<Cut> = Vec::new();
            for cut in cuts {
                if deduped
                    .last()
                    .is_none_or(|prev| (cut.at - prev.at) * radius > eps_end)
                {
                    deduped.push(cut);
                }
            }
            if deduped.len() > 1
                && (deduped[0].at + TAU - deduped[deduped.len() - 1].at) * radius <= eps_end
            {
                deduped.pop();
            }
            if deduped.len() < 2 {
                return Some(vec![CoveredPiece {
                    fragment: None,
                    from: 0.0,
                    to: TAU,
                    stated: [0.0, TAU],
                }]);
            }
            let mut bounds: Vec<f64> = deduped.iter().map(|cut| cut.at).collect();
            let mut stated = data.stated_parameters(curve, &deduped)?;
            for turn in [&mut bounds, &mut stated] {
                let first = turn[0];
                turn.push(first + TAU);
            }
            (bounds, stated)
        }
        TrimmedCurve::Line { .. } | TrimmedCurve::Arc { .. } => {
            if let TrimmedCurve::Line { start, end } = curve {
                if point_distance(*start, *end) <= eps_cut {
                    return None;
                }
            }
            let domain = curve.domain();
            let mut cuts = domain.map(Cut::end).to_vec();
            cuts.extend(data.cuts_on(curve, *curve_bounds));
            let deduped = dedup_open_cuts(curve, cuts, domain, eps_end)?;
            let stated = data.stated_parameters(curve, &deduped)?;
            (deduped.iter().map(|cut| cut.at).collect(), stated)
        }
    };

    let count = u32::try_from(bounds.len().checked_sub(1)?).ok()?;
    if count == 0 {
        return None;
    }
    Some(
        (0..count)
            .zip(bounds.windows(2).zip(stated.windows(2)))
            .map(|(index, (pair, stated))| CoveredPiece {
                fragment: (count > 1).then_some(Fragment::of(index, count)),
                from: pair[0],
                to: pair[1],
                stated: [stated[0], stated[1]],
            })
            .collect(),
    )
}

fn dedup_open_cuts(
    curve: &TrimmedCurve,
    mut cuts: Vec<Cut>,
    [d_lo, d_hi]: [f64; 2],
    eps_end: f64,
) -> Option<Vec<Cut>> {
    let span = d_hi - d_lo;
    if span == 0.0 {
        return None;
    }
    cuts.sort_by(|a, b| ((a.at - d_lo) / span).total_cmp(&((b.at - d_lo) / span)));
    let mut deduped = Vec::with_capacity(cuts.len());
    let mut prev_pt: Option<Point2> = None;
    for cut in cuts {
        let pt = curve.point_at(cut.at)?;
        if let Some(prev) = prev_pt {
            if point_distance(prev, pt) <= eps_end {
                if cut.at == d_hi && deduped.len() > 1 {
                    if let Some(last) = deduped.last_mut() {
                        *last = Cut::end(d_hi);
                    }
                    prev_pt = Some(pt);
                }
                continue;
            }
        }
        deduped.push(cut);
        prev_pt = Some(pt);
    }
    (deduped.len() >= 2).then_some(deduped)
}

fn cover_curve(
    curve: &TrimmedCurve,
    pieces: &[CoveredPiece],
    interval: [f64; 2],
    eps_end: f64,
) -> Option<Vec<CoveredPiece>> {
    if let TrimmedCurve::Circle { radius, .. } = *curve {
        let [low, high] = [interval[0].min(interval[1]), interval[0].max(interval[1])];
        let span = high - low;
        if span * radius >= TAU * radius - eps_end {
            return Some(vec![CoveredPiece {
                fragment: None,
                from: 0.0,
                to: TAU,
                stated: [0.0, TAU],
            }]);
        }
        let count = pieces.len();
        if count < 2 {
            return None;
        }
        let cuts: Vec<f64> = pieces.iter().map(|piece| piece.from).collect();
        let around = |left: f64, right: f64| {
            let gap = (left - right).rem_euclid(TAU);
            gap.min(TAU - gap) * radius
        };
        let nearest = |param: f64| {
            cuts.iter()
                .enumerate()
                .map(|(idx, cut)| (idx, around(*cut, param)))
                .filter(|(_, gap)| *gap <= eps_end)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(idx, _)| idx)
        };
        let first = nearest(low)?;
        let last = nearest(high)?;
        let n_pieces = (last + count - first) % count;
        if n_pieces == 0 {
            return None;
        }
        let unrolled = |idx: usize| cuts[idx % count] + if idx >= count { TAU } else { 0.0 };
        if (unrolled(first + n_pieces) - unrolled(first) - span).abs() * radius > eps_end {
            return None;
        }
        let count_u32 = u32::try_from(count).ok()?;
        return (first..first + n_pieces)
            .map(|piece_idx| {
                Some(CoveredPiece {
                    fragment: Some(Fragment::of(
                        u32::try_from(piece_idx % count).ok()?,
                        count_u32,
                    )),
                    from: unrolled(piece_idx),
                    to: unrolled(piece_idx + 1),
                    stated: pieces[piece_idx % count].stated.map(|angle| {
                        if piece_idx >= count {
                            angle + TAU
                        } else {
                            angle
                        }
                    }),
                })
            })
            .collect();
    }

    let [d_lo, d_hi] = curve.domain();
    let [u_start, u_end] = if d_lo <= d_hi {
        [interval[0].min(interval[1]), interval[0].max(interval[1])]
    } else {
        [interval[0].max(interval[1]), interval[0].min(interval[1])]
    };
    let p_start = curve.point_at(u_start)?;
    let p_end = curve.point_at(u_end)?;

    let boundaries: Vec<Point2> = (0..=pieces.len())
        .map(|idx| {
            let param = pieces.get(idx).map_or(d_hi, |piece| piece.from);
            curve.point_at(param)
        })
        .collect::<Option<Vec<_>>>()?;

    let nearest_boundary = |target: Point2| {
        boundaries
            .iter()
            .enumerate()
            .map(|(idx, pt)| (idx, point_distance(*pt, target)))
            .filter(|(_, dist)| *dist <= eps_end)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(idx, _)| idx)
    };
    let start_idx = nearest_boundary(p_start)?;
    let end_idx = nearest_boundary(p_end)?;
    if end_idx <= start_idx {
        return None;
    }
    if start_idx == 0 && end_idx == pieces.len() {
        return Some(vec![CoveredPiece {
            fragment: None,
            from: d_lo,
            to: d_hi,
            stated: [d_lo, d_hi],
        }]);
    }
    Some(pieces[start_idx..end_idx].to_vec())
}

#[cfg(test)]
mod tests;
