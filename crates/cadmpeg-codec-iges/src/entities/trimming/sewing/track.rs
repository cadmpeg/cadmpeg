// SPDX-License-Identifier: Apache-2.0
//! The curve of an edge, from its 3D curve or from the parameter curves of a
//! use: its points, its samples and the feet of points on it.

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::{curve_point, pcurve_uv};
use cadmpeg_ir::eval::foot::{bounded_pcurve_foot, stored_curve_foot, Foot, FootAxis, FootSearch};
use cadmpeg_ir::eval::{
    finite_or_refusal, model_surface_point, surface_partials, ModelSurfaceEvaluator,
    SurfacePartials,
};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, SurfaceGeometry};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};
use std::borrow::Cow;

use super::EPS_PCURVE_SPAN_COMPARE;

/// The equal steps over a whole curve that bound the length of each scan step.
const SCAN_SAMPLES: usize = 32;
/// How far a curve can leave the chord between two scan samples, relative to
/// the length of the chord.
const SCAN_CHORD_BULGE: f64 = 0.25;
/// The least scan steps in one span of a spline. An arc in one span turns by less
/// than half a turn.
const CURVE_SPAN_STEPS: usize = 2;
/// The least scan steps between two turns of a parameter curve. A straight one
/// can run a full turn around its surface.
const PCURVE_SPAN_STEPS: usize = 8;
/// The scan steps that show whether a curve turns between two knots, and how far
/// its middle then leaves the chord, relative to the length of the chord.
const SPAN_PROBE_STEPS: usize = 2;
const SPAN_TURN_BULGE: f64 = 0.05;

/// The most steps of a search for the foot of a point, and the most trials of
/// one step.
const FOOT_STEPS: usize = 32;
const FOOT_TRIALS: usize = 13;

pub(super) fn count_to_f64(count: usize) -> Result<f64, CodecError> {
    u32::try_from(count)
        .map(f64::from)
        .map_err(|_| CodecError::malformed("sample count exceeds u32 precision range"))
}

/// The surface of a face.
pub(super) enum FaceCarrier<'a, 'ir> {
    /// A surface that the draft of the face states.
    Staged(&'a ModelIndex<'ir>, &'a SurfaceGeometry),
    Shared(ModelSurfaceEvaluator<'a, 'ir>),
}

impl FaceCarrier<'_, '_> {
    pub(super) fn point(
        &self,
        ctx: &DecodeContext<'_>,
        [u, v]: [f64; 2],
    ) -> Result<Option<FinitePoint3>, ResourceLimit> {
        let admission = EvaluationAdmission::Decode(ctx);
        finite_or_refusal(match self {
            Self::Staged(index, geometry) => model_surface_point(admission, index, geometry, u, v),
            Self::Shared(surface) => surface.point(admission, u, v),
        })
    }

    fn partials(
        &self,
        ctx: &DecodeContext<'_>,
        [u, v]: [f64; 2],
    ) -> Result<Option<SurfacePartials<FinitePoint3, FiniteVector3>>, ResourceLimit> {
        let admission = EvaluationAdmission::Decode(ctx);
        finite_or_refusal(match self {
            Self::Staged(_, geometry) => surface_partials(admission, geometry, u, v),
            Self::Shared(surface) => surface.partials(admission, u, v),
        })
    }

    /// The point of the surface at `parameter` of `pcurve`.
    pub(super) fn lifted(
        &self,
        ctx: &DecodeContext<'_>,
        pcurve: &PcurveGeometry,
        parameter: f64,
    ) -> Result<Option<Point3>, CodecError> {
        let Some(uv) = finite_or_refusal(pcurve_uv(ctx, pcurve, parameter))? else {
            return Ok(None);
        };
        let point = self.point(ctx, [uv.u, uv.v])?;
        Ok(point.map(FinitePoint3::get))
    }

    /// Samples of `pcurve` on the surface, from the first to the second parameter
    /// of `range`.
    pub(super) fn sample(
        &self,
        ctx: &DecodeContext<'_>,
        pcurve: &PcurveGeometry,
        range: [f64; 2],
    ) -> Result<Option<Polyline>, CodecError> {
        let steps = ScanSteps {
            whole: SCAN_SAMPLES,
            span: PCURVE_SPAN_STEPS,
        };
        scan(range, &steps, pcurve.breaks(), |parameter| {
            self.lifted(ctx, pcurve, parameter)
        })
    }

    pub(super) fn foot(
        &self,
        ctx: &DecodeContext<'_>,
        pcurve: &PcurveGeometry,
        search: Search,
    ) -> Result<Option<Place>, CodecError> {
        let Some(seed) = FiniteReal::new(search.seed) else {
            return Ok(None);
        };
        let foot = bounded_pcurve_foot(
            ctx,
            pcurve,
            &search.bounds(),
            search.target,
            seed,
            |uv| self.point(ctx, [uv.u, uv.v]),
            |uv| self.partials(ctx, [uv.u, uv.v]),
        )?;
        Ok(foot.map(Place::from))
    }
}

/// A search for the foot of a point on a part of a curve.
#[derive(Clone, Copy)]
pub(super) struct Search {
    pub(super) target: Point3,
    /// The parameters at the ends of the part.
    pub(super) window: [f64; 2],
    /// A parameter near the foot.
    pub(super) seed: f64,
    /// The distance from the target at which the search is done.
    pub(super) reach: f64,
}

impl Search {
    fn bounds(&self) -> FootSearch<1> {
        let [from, to] = self.window;
        FootSearch {
            axes: [FootAxis::between([from.min(to), from.max(to)])],
            steps: FOOT_STEPS,
            trials: FOOT_TRIALS,
            reach: self.reach,
        }
    }
}

/// A place on a curve, and its distance from the point whose foot it is.
#[derive(Clone, Copy)]
pub(super) struct Place {
    pub(super) parameter: f64,
    pub(super) point: FinitePoint3,
    pub(super) distance: f64,
}

impl From<Foot<1>> for Place {
    fn from(foot: Foot<1>) -> Self {
        Self {
            parameter: foot.parameters[0].get(),
            point: foot.point,
            distance: foot.distance,
        }
    }
}

/// The curve of an edge, in the direction of the edge.
pub(super) enum EdgeTrack<'a, 'ir> {
    Curve {
        geometry: &'a CurveGeometry,
        range: [f64; 2],
    },
    /// The parameter curves of a use of the edge, on the surface of the face. Each
    /// has an equal part of the parameters `0..1`.
    Lifted {
        carrier: FaceCarrier<'a, 'ir>,
        parts: Vec<LiftedPart<'a>>,
        count: f64,
        /// Whether the parameter curves run against the edge.
        reversed: bool,
    },
}

/// One parameter curve of an edge.
pub(super) struct LiftedPart<'a> {
    /// The parts before this one.
    pub(super) start: f64,
    pub(super) pcurve: &'a PcurveGeometry,
    pub(super) range: [f64; 2],
}

impl LiftedPart<'_> {
    /// The parameter of the curve that lies `passed` parts from the first.
    fn parameter(&self, passed: f64) -> f64 {
        let [start, end] = self.range;
        start + (end - start) * (passed - self.start).clamp(0.0, 1.0)
    }

    /// The parts from the first to `parameter` of the curve.
    fn passed(&self, parameter: f64) -> f64 {
        let [start, end] = self.range;
        if start == end {
            return self.start;
        }
        self.start + (parameter - start) / (end - start)
    }
}

impl EdgeTrack<'_, '_> {
    pub(super) fn range(&self) -> [f64; 2] {
        match self {
            Self::Curve { range, .. } => *range,
            Self::Lifted { .. } => [0.0, 1.0],
        }
    }

    /// The parameter at `fraction` of the range.
    pub(super) fn parameter(&self, fraction: f64) -> f64 {
        let [start, end] = self.range();
        start + (end - start) * fraction
    }

    pub(super) fn is_line(&self) -> bool {
        matches!(self, Self::Curve { geometry, .. }
            if matches!(geometry.solved(), Some(SolvedCurveGeometry::Line(_))))
    }

    pub(super) fn point(
        &self,
        ctx: &DecodeContext<'_>,
        parameter: f64,
    ) -> Result<Option<Point3>, CodecError> {
        match self {
            Self::Curve { geometry, .. } => {
                let point = finite_or_refusal(curve_point(ctx, geometry, parameter))?;
                Ok(point.map(FinitePoint3::get))
            }
            Self::Lifted {
                carrier,
                parts,
                count,
                reversed,
            } => {
                let passed = along(*reversed, parameter) * count;
                let index = parts.partition_point(|part| part.start <= passed);
                let part = &parts[index.max(1) - 1];
                carrier.lifted(ctx, part.pcurve, part.parameter(passed))
            }
        }
    }

    /// The parameters at which the edge may turn: the knots of its curve, or
    /// where two of its parameter curves meet and the knots of each.
    fn turns(&self) -> Cow<'_, [f64]> {
        match self {
            Self::Curve { geometry, .. } => {
                match geometry.solved().map(SolvedCurveGeometry::unplaced) {
                    Some(SolvedCurveGeometry::Nurbs(nurbs)) => Cow::Borrowed(nurbs.knots()),
                    _ => Cow::Borrowed(&[]),
                }
            }
            Self::Lifted {
                parts,
                count,
                reversed,
                ..
            } => {
                let mut turns = Vec::new();
                for part in parts {
                    turns.push(along(*reversed, part.start / count));
                    let knots = part.pcurve.breaks().iter().map(|knot| part.passed(*knot));
                    let within =
                        knots.filter(|passed| (part.start..=part.start + 1.0).contains(passed));
                    turns.extend(within.map(|passed| along(*reversed, passed / count)));
                }
                Cow::Owned(turns)
            }
        }
    }

    /// Samples of the edge, a line at its ends only.
    pub(super) fn sample(&self, ctx: &DecodeContext<'_>) -> Result<Option<Polyline>, CodecError> {
        let (whole, span) = match self {
            Self::Curve { .. } if self.is_line() => (1, 1),
            Self::Curve { .. } => (SCAN_SAMPLES, CURVE_SPAN_STEPS),
            Self::Lifted { .. } => (SCAN_SAMPLES, PCURVE_SPAN_STEPS),
        };
        let steps = ScanSteps { whole, span };
        scan(self.range(), &steps, &self.turns(), |parameter| {
            self.point(ctx, parameter)
        })
    }

    /// The place nearest to `target` on the edge, whose samples are `samples`.
    /// `None` where the edge does not pass the target within `tolerance`, and the
    /// search ends at the distance `reach`.
    pub(super) fn nearest(
        &self,
        ctx: &DecodeContext<'_>,
        samples: &Polyline,
        target: Point3,
        tolerance: f64,
        reach: f64,
    ) -> Result<Option<Place>, CodecError> {
        let gaps = samples
            .steps()
            .filter_map(|step| Some((step.gap(target, tolerance)?, step)));
        let Some((_, step)) = gaps.min_by(|(one, _), (other, _)| one.total_cmp(other)) else {
            return Ok(None);
        };
        let place = self.foot(ctx, step.search(target, reach))?;
        Ok(place.filter(|place| place.distance <= tolerance))
    }

    fn foot(&self, ctx: &DecodeContext<'_>, search: Search) -> Result<Option<Place>, CodecError> {
        match self {
            Self::Curve { geometry, .. } => {
                let Some(seed) = FiniteReal::new(search.seed) else {
                    return Ok(None);
                };
                let bounds = search.bounds();
                let foot = stored_curve_foot(ctx, geometry, &bounds, search.target, seed)?;
                Ok(foot.map(Place::from))
            }
            Self::Lifted {
                carrier,
                parts,
                count,
                reversed,
            } => {
                let passed = |parameter: f64| along(*reversed, parameter) * count;
                let [from, to] = search.window.map(passed);
                let (low, high) = (from.min(to), from.max(to));
                let mut nearest: Option<Place> = None;
                for part in parts {
                    if part.start >= high || part.start + 1.0 <= low {
                        continue;
                    }
                    let search = Search {
                        window: [low, high].map(|passed| part.parameter(passed)),
                        seed: part.parameter(passed(search.seed)),
                        ..search
                    };
                    let foot = carrier.foot(ctx, part.pcurve, search)?;
                    if let Some(foot) =
                        foot.filter(|foot| nearest.is_none_or(|kept| foot.distance < kept.distance))
                    {
                        nearest = Some(Place {
                            parameter: along(*reversed, part.passed(foot.parameter) / count),
                            ..foot
                        });
                    }
                }
                Ok(nearest)
            }
        }
    }
}

/// The parameter `fraction` in `0..1`, counted from the other end where
/// `reversed`.
pub(super) fn along(reversed: bool, fraction: f64) -> f64 {
    if reversed {
        1.0 - fraction
    } else {
        fraction
    }
}

/// How finely a scan samples a curve.
struct ScanSteps {
    /// The equal steps over the whole range that bound the length of each step.
    whole: usize,
    /// The least steps between two neighbouring knots where the curve turns between
    /// them.
    span: usize,
}

/// Samples of the curve that `point_at` evaluates over `range`, in the direction
/// of the range: at its ends, at the `knots` inside it, and at equal steps between
/// them. A chord cuts off a corner of the curve that lies between two samples,
/// and a spline has its corners at its knots. The pieces of a joined curve can
/// have parameter ranges of very different lengths, so each has its own steps.
/// `None` where the curve has no point.
fn scan(
    [start, end]: [f64; 2],
    steps: &ScanSteps,
    knots: &[f64],
    point_at: impl Fn(f64) -> Result<Option<Point3>, CodecError>,
) -> Result<Option<Polyline>, CodecError> {
    let (low, high) = (start.min(end), start.max(end));
    let margin = EPS_PCURVE_SPAN_COMPARE * (high - low);
    let mut stops = vec![low];
    let inside = |knot: &f64| *knot > low + margin && *knot < high - margin;
    stops.extend(knots.iter().copied().filter(inside));
    stops.sort_by(f64::total_cmp);
    stops.dedup_by(|next, kept| *next - *kept <= margin);
    stops.push(high);

    let longest = (high - low) / count_to_f64(steps.whole)?;
    let Some(first) = point_at(low)? else {
        return Ok(None);
    };
    let mut samples = vec![(low, first)];
    for span in stops.windows(2) {
        let length = span[1] - span[0];
        let mut count = steps.span.min(SPAN_PROBE_STEPS);
        while length / count_to_f64(count)? > longest {
            count *= 2;
        }
        let before = samples.len();
        loop {
            for step in 1..=count {
                let parameter = if step == count {
                    span[1]
                } else {
                    span[0] + length * count_to_f64(step)? / count_to_f64(count)?
                };
                let Some(point) = point_at(parameter)? else {
                    return Ok(None);
                };
                samples.push((parameter, point));
            }
            let [from, middle, to] = [0, count / 2, count].map(|step| samples[before - 1 + step].1);
            let bulge = point_segment_distance(middle, from, to);
            if count >= steps.span || bulge < SPAN_TURN_BULGE * from.distance(to) {
                break;
            }
            count = steps.span;
            samples.truncate(before);
        }
    }
    if end < start {
        samples.reverse();
    }
    Ok(Some(Polyline::new(samples)))
}

/// Samples of a curve in the order of their parameters.
pub(super) struct Polyline {
    samples: Vec<(f64, Point3)>,
    /// The distance from each sample to the next.
    chords: Vec<f64>,
}

/// The part of a curve between two neighbouring samples.
#[derive(Clone, Copy)]
pub(super) struct Step {
    pub(super) from: (f64, Point3),
    pub(super) to: (f64, Point3),
    pub(super) chord: f64,
}

impl Step {
    /// The distance of `point` from the chord, where the curve can pass the point
    /// within `tolerance`.
    pub(super) fn gap(&self, point: Point3, tolerance: f64) -> Option<f64> {
        let reach = near_chord(tolerance, self.chord);
        let (from, to) = (self.from.1, self.to.1);
        let beside =
            |at: f64, from: f64, to: f64| at < from.min(to) - reach || at > from.max(to) + reach;
        if beside(point.x, from.x, to.x)
            || beside(point.y, from.y, to.y)
            || beside(point.z, from.z, to.z)
        {
            return None;
        }
        Some(point_segment_distance(point, from, to)).filter(|gap| *gap <= reach)
    }

    /// The search for the foot of `target` on this part of the curve, from the
    /// place of the foot on the chord.
    pub(super) fn search(&self, target: Point3, reach: f64) -> Search {
        let (fraction, _) = nearest_on_segment(target, self.from.1, self.to.1);
        let window = [self.from.0, self.to.0];
        Search {
            target,
            window,
            seed: window[0] + (window[1] - window[0]) * fraction,
            reach,
        }
    }
}

impl Polyline {
    fn new(samples: Vec<(f64, Point3)>) -> Self {
        let chords = samples.windows(2);
        Self {
            chords: chords.map(|ends| ends[0].1.distance(ends[1].1)).collect(),
            samples,
        }
    }

    pub(super) fn steps(&self) -> impl Iterator<Item = Step> + '_ {
        let ends = self.samples.windows(2);
        ends.zip(&self.chords).map(|(ends, &chord)| Step {
            from: ends[0],
            to: ends[1],
            chord,
        })
    }

    pub(super) fn points(&self) -> impl Iterator<Item = Point3> + '_ {
        self.samples.iter().map(|(_, point)| *point)
    }

    pub(super) fn ends(&self) -> [Point3; 2] {
        [self.samples[0].1, self.samples[self.samples.len() - 1].1]
    }

    pub(super) fn length(&self) -> f64 {
        self.chords.iter().sum()
    }

    pub(super) fn longest_chord(&self) -> f64 {
        self.chords.iter().copied().fold(0.0, f64::max)
    }

    /// The part of `length`, the length of the polyline, up to the point `point` at
    /// `parameter`.
    pub(super) fn length_fraction(&self, length: f64, parameter: f64, point: Point3) -> f64 {
        let mut passed = 0.0;
        for step in self.steps() {
            if parameter <= step.to.0 {
                passed += step.from.1.distance(point);
                break;
            }
            passed += step.chord;
        }
        passed / length
    }
}

/// How far from a chord between two scan samples a point can lie that the curve
/// between the samples passes within `tolerance`.
pub(super) fn near_chord(tolerance: f64, chord: f64) -> f64 {
    tolerance * 2.0 + chord * SCAN_CHORD_BULGE
}

/// The place on the segment from `a` to `b` nearest to `p`, as the part of the
/// segment before it and as a point.
pub(super) fn nearest_on_segment(p: Point3, a: Point3, b: Point3) -> (f64, Point3) {
    let ab = b.vector_from(a);
    let denom = ab.dot(ab);
    if denom <= 0.0 {
        return (0.0, a);
    }
    let t = (p.vector_from(a).dot(ab) / denom).clamp(0.0, 1.0);
    (
        t,
        Point3::new(a.x + ab.x * t, a.y + ab.y * t, a.z + ab.z * t),
    )
}

pub(super) fn point_segment_distance(p: Point3, a: Point3, b: Point3) -> f64 {
    p.distance(nearest_on_segment(p, a, b).1)
}
