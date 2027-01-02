// SPDX-License-Identifier: Apache-2.0
//! Where planar curves held as Bezier pieces meet each other, and which way and
//! how far such a curve runs. A nonperiodic NURBS curve of positive weight, a
//! line, and a part of an ellipse have such pieces.
//!
//! A crossing is found by halving: the hull of a piece and the most that the
//! piece is off its chord certify that no crossing is lost.

use std::borrow::Cow;
use std::f64::consts::FRAC_PI_2;

use super::bezier::{homogeneous_spans, level, split, value};
use crate::geometry::pcurve::PcurveNurbs;
use crate::math::portable::Portable;
use crate::math::Point2;
use crate::numeric::planar::segment::{on_circle, point_chord_distance, PlanarSegment};
use crate::numeric::planar::{boxes_overlap, joined_bounds, merged_bounds, point_in_box};
use cadmpeg_core::convert::f64_from_index;

/// The most Bezier pieces to search for the crossings of one pair of curves. A
/// pair that needs more runs close along a stretch of its length.
// resource-cap: MAX_PAIR_EVALS = 4
pub const MAX_PAIR_EVALS: usize = 262_144;

// resource-cap: MAX_SPAN_EVALS = 4
const MAX_SPAN_EVALS: usize = 16_384;

// resource-cap: MAX_SPLIT_EVALS = 4
const MAX_SPLIT_EVALS: usize = 8_192;

// resource-cap: MAX_CLUSTER_COUNT = 4
const MAX_CLUSTER_COUNT: usize = 64;

const FLAT_FACTOR: f64 = 0.0625;

const STRETCH_LENGTH_FACTOR: f64 = 16.0;

const STRETCH_BAND_FACTOR: f64 = 4.0;

const GRAZING_BAND_FACTOR: f64 = 1.5;

const MERGE_FACTOR: f64 = 4.0;

const MIN_PIECE_MM: f64 = 1.0e-12;

const ROUNDING_SLACK: f64 = 64.0 * f64::EPSILON;

/// The part of a turn by which rounding can lengthen the angle of a part of an
/// ellipse.
const EPS_TURN: f64 = 1.0e-9;

const MIN_TANGENT_SPEED_FACTOR: f64 = 1.0e-12;

// resource-cap: MAX_CHORD_DEPTH = 4
const MAX_CHORD_DEPTH: u32 = 32;

// resource-cap: MAX_TURN_DEPTH = 4
const MAX_TURN_DEPTH: u32 = 48;

const GAUSS: [(f64, f64); 4] = [
    (0.183_434_642_495_649_8, 0.362_683_783_378_362),
    (0.525_532_409_916_329, 0.313_706_645_877_887_3),
    (0.796_666_477_413_626_7, 0.222_381_034_453_374_5),
    (0.960_289_856_497_536_3, 0.101_228_536_290_376_3),
];

#[derive(Debug, Clone)]
struct Piece {
    range: [f64; 2],
    controls: Vec<[f64; 3]>,
    chord: (Point2, Point2),
    bounds: [Point2; 2],
    off_chord: f64,
    uneven: f64,
}

/// How a curve bends as it leaves one of its points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Bend {
    /// The signed curvature, positive to the left.
    Curvature(f64),
    /// The side to which a curve without speed at the point turns: 1 to the
    /// left, -1 to the right, 0 for a straight curve.
    Side(f64),
}

impl Bend {
    /// The side to which the curve bends: 1 to the left, -1 to the right, 0 for
    /// a straight curve.
    #[must_use]
    pub fn side(self) -> f64 {
        match self {
            Self::Curvature(0.0) => 0.0,
            Self::Curvature(curvature) => curvature.signum(),
            Self::Side(side) => side,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Contact {
    at: f64,
    point: Point2,
    gap: Option<f64>,
}

/// A planar curve as Bezier pieces of positive weights, in the order of its
/// parameter.
#[derive(Debug, Clone)]
pub struct PlanarSpans {
    domain: [f64; 2],
    bounds: [Point2; 2],
    pieces: Vec<Piece>,
}

impl PlanarSpans {
    /// The nonempty knot spans of `curve`. `None` for a periodic curve, a
    /// weight that is not positive, and a pole that is not finite.
    pub fn build(curve: &PcurveNurbs) -> Option<Self> {
        if curve.periodic() {
            return None;
        }
        Self::of_period(curve)
    }

    /// As [`Self::build`], with one period of a periodic curve.
    pub fn of_period(curve: &PcurveNurbs) -> Option<Self> {
        let degree = usize::try_from(curve.degree()).ok()?;
        if degree == 0 {
            return None;
        }
        let poles = curve.pole_rows();
        let count = poles.count();
        if count <= degree {
            return None;
        }
        let knots = curve.knots().as_slice();
        if knots.len() != count.checked_add(degree)?.checked_add(1)? {
            return None;
        }
        let mut max_weight = 0.0_f64;
        for index in 0..count {
            let weight = poles.weight_at(index).unwrap_or(1.0);
            if !weight.is_finite() || weight <= 0.0 {
                return None;
            }
            max_weight = max_weight.max(weight);
        }
        let mut homogeneous = Vec::with_capacity(count);
        for index in 0..count {
            let pole = poles.point_at(index)?.get();
            let weight = poles.weight_at(index).unwrap_or(1.0) / max_weight;
            homogeneous.push(weighted(pole, weight));
        }
        Self::of_pieces(
            homogeneous_spans::<3>(degree, knots, &homogeneous)?
                .into_iter()
                .map(|span| Piece::new(span.domain, span.controls)),
        )
    }

    /// A line, with the parameter 0 at its start and 1 at its end.
    pub fn of_line(start: Point2, end: Point2) -> Option<Self> {
        let controls = [start, end].map(|end| weighted(end, 1.0)).to_vec();
        Self::of_pieces([Piece::new([0.0, 1.0], controls)])
    }

    /// The part of an ellipse about `center` from one angle to another, a turn
    /// at most, where `point_at` gives the point at an angle. Its parameter is
    /// not the angle.
    pub fn of_ellipse(
        center: Point2,
        [from, to]: [f64; 2],
        point_at: impl Fn(f64) -> Point2,
    ) -> Option<Self> {
        let quarters = ((to - from).abs() / FRAC_PI_2 - EPS_TURN)
            .ceil()
            .clamp(1.0, 4.0);
        let step = (to - from) / quarters;
        let weight = (0.5 * step).portable_cos();
        Self::of_pieces(
            [0.0, 1.0, 2.0, 3.0]
                .into_iter()
                .filter(|at| *at < quarters)
                .map(|at| {
                    let [first, middle, last] =
                        [at, at + 0.5, at + 1.0].map(|at| point_at(from + at * step));
                    let pole = [
                        middle.u - center.u + center.u * weight,
                        middle.v - center.v + center.v * weight,
                        weight,
                    ];
                    Piece::new(
                        [at, at + 1.0],
                        vec![weighted(first, 1.0), pole, weighted(last, 1.0)],
                    )
                }),
        )
    }

    /// A line or an arc.
    pub fn of_segment(segment: &PlanarSegment) -> Option<Self> {
        match *segment {
            PlanarSegment::Line { start, end } => Self::of_line(start, end),
            PlanarSegment::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => Self::of_ellipse(center, [start_angle, end_angle], |angle| {
                on_circle(center, radius.get(), angle)
            }),
        }
    }

    fn of_pieces(pieces: impl IntoIterator<Item = Option<Piece>>) -> Option<Self> {
        let pieces = pieces.into_iter().collect::<Option<Vec<_>>>()?;
        let (first, last) = (pieces.first()?, pieces.last()?);
        Some(Self {
            domain: [first.range[0], last.range[1]],
            bounds: merged_bounds(pieces.iter().map(|piece| piece.bounds))?,
            pieces,
        })
    }

    fn part(&self, [from, to]: [f64; 2]) -> impl Iterator<Item = Cow<'_, Piece>> {
        let range = [from.min(to), from.max(to)];
        // The pieces ascend in the parameter, so a short range reads few.
        let first = self
            .pieces
            .partition_point(|piece| piece.range[1] < range[0]);
        self.pieces[first..]
            .iter()
            .take_while(move |piece| piece.range[0] <= range[1])
            .filter_map(move |piece| piece.within(range))
    }

    /// The low and the high corner of a box that holds the curve.
    pub fn bounds(&self) -> [Point2; 2] {
        self.bounds
    }

    /// The parameter interval of the whole curve.
    pub fn domain(&self) -> [f64; 2] {
        self.domain
    }

    /// Chords of the curve in ascending order of its parameter, in `range` where
    /// one is given, each with a bound of at most `error` on its distance from
    /// the curve. `None` where more than `limit` chords are needed.
    pub fn chords(
        &self,
        range: Option<[f64; 2]>,
        error: f64,
        limit: usize,
    ) -> Option<Vec<((Point2, Point2), f64)>> {
        let mut chords = Vec::new();
        let mut open = Vec::new();
        for piece in self.part(range.unwrap_or(self.domain)) {
            open.push((piece, 0));
            while let Some((piece, depth)) = open.pop() {
                if piece.off_chord <= error {
                    if chords.len() == limit {
                        return None;
                    }
                    chords.push((piece.chord, piece.off_chord));
                    continue;
                }
                if depth == MAX_CHORD_DEPTH {
                    return None;
                }
                let [left, right] = piece.halves()?;
                open.extend([right, left].map(|half| (Cow::Owned(half), depth + 1)));
            }
        }
        Some(chords)
    }

    /// The [`Self::chords`] as one run of points, from the first end of the
    /// first chord to the last end of the last, or the other way where
    /// `reversed`, with the farthest that the curve leaves them.
    pub fn chord_run(
        &self,
        range: Option<[f64; 2]>,
        error: f64,
        limit: usize,
        reversed: bool,
    ) -> Option<(Vec<Point2>, f64)> {
        let chords = self.chords(range, error, limit)?;
        let off = chords.iter().fold(0.0_f64, |off, &(_, next)| off.max(next));
        let mut points: Vec<Point2> = chords.iter().map(|&((from, _), _)| from).collect();
        points.extend(chords.last().map(|&((_, to), _)| to));
        if reversed {
            points.reverse();
        }
        Some((points, off))
    }

    /// Whether the curve over `range` lies within `error` of its chord there.
    /// The bound holds at every parameter, not only at samples. `false` for a
    /// range that the curve does not hold, or that spans a knot and is not flat
    /// on each side of it.
    pub fn flat_within(&self, range: [f64; 2], error: f64) -> bool {
        let mut pieces = self.part(range).peekable();
        pieces.peek().is_some() && pieces.all(|piece| piece.off_chord <= error)
    }

    /// The point of the curve at a parameter, taken into the domain.
    pub fn point_at(&self, parameter: f64) -> Point2 {
        let at = self
            .pieces
            .partition_point(|piece| piece.range[1] < parameter);
        let piece = &self.pieces[at.min(self.pieces.len() - 1)];
        let [first, last] = piece.range;
        piece.at(((parameter - first) / (last - first)).clamp(0.0, 1.0))
    }

    /// Twice the signed area under the curve from the parameter `from` to `to`, as
    /// the integral of `u dv - v du` with `u` and `v` measured from `about`. The
    /// sum over eight Gauss points of each Bezier piece is exact for an unweighted
    /// curve of degree up to eight.
    pub fn doubled_area(&self, from: f64, to: f64, about: Point2) -> f64 {
        let area = self
            .part([from, to])
            .map(|piece| {
                let mut controls = piece.into_owned().controls;
                for [u, v, weight] in &mut controls {
                    *u -= about.u * *weight;
                    *v -= about.v * *weight;
                }
                bezier_doubled_area(&controls)
            })
            .sum::<f64>();
        if from <= to {
            area
        } else {
            -area
        }
    }

    /// The signed angle through which the direction from `at` to the curve turns
    /// from the parameter `from` to `to`. The point lies off the curve.
    pub fn turned(&self, from: f64, to: f64, at: Point2) -> f64 {
        let mut open = self
            .part([from, to])
            .map(|piece| (piece, 0))
            .collect::<Vec<_>>();
        let mut turned = 0.0;
        while let Some((piece, depth)) = open.pop() {
            if depth == MAX_TURN_DEPTH || !point_in_box(at, piece.bounds, 0.0) {
                let (first, last) = piece.chord;
                let (first, last) = (
                    [first.u - at.u, first.v - at.v],
                    [last.u - at.u, last.v - at.v],
                );
                let cross = first[0] * last[1] - first[1] * last[0];
                let along = first[0] * last[0] + first[1] * last[1];
                turned += cross.portable_atan2(along);
                continue;
            }
            let Some(halves) = piece.halves() else {
                return f64::NAN;
            };
            open.extend(halves.map(|half| (Cow::Owned(half), depth + 1)));
        }
        if from <= to {
            turned
        } else {
            -turned
        }
    }

    /// The direction, as an angle, and the bend with which the curve leaves the
    /// low end of the parameter interval in ascending order, or its high end in
    /// descending order where `ascending` is false. An end a rounding error before
    /// a knot leaves no length of its span; the next span in the interval then
    /// gives both. `None` when no span of the interval has a length.
    pub fn departure(
        &self,
        [range_lo, range_hi]: [f64; 2],
        ascending: bool,
    ) -> Option<(f64, Bend)> {
        let [lo, hi] = [range_lo.min(range_hi), range_lo.max(range_hi)];
        if lo >= hi {
            return None;
        }
        let t = if ascending { lo } else { hi };
        if t < self.domain[0] || t > self.domain[1] {
            return None;
        }
        let oriented = if ascending {
            self.pieces
                .iter()
                .filter(|piece| t < piece.range[1] && piece.range[0] < hi)
                .map(|piece| piece.rest(t, true))
                .find(|rest| !is_still(rest))
        } else {
            self.pieces
                .iter()
                .rev()
                .filter(|piece| piece.range[0] < t && lo < piece.range[1])
                .map(|piece| piece.rest(t, false))
                .find(|rest| !is_still(rest))
        }?;
        let degree = oriented.len().checked_sub(1)?;
        if degree == 0 {
            return None;
        }
        let b0 = oriented[0];
        let b1 = oriented[1];
        let p0 = projected(b0)?;
        let w0 = b0[2];
        let d_f = f64_from_index(degree)?;
        let nw1 = [
            d_f * (b1[0] - b0[0]),
            d_f * (b1[1] - b0[1]),
            d_f * (b1[2] - b0[2]),
        ];
        let v = Point2::new((nw1[0] - p0.u * nw1[2]) / w0, (nw1[1] - p0.v * nw1[2]) / w0);
        let speed = v.u.portable_hypot(v.v);
        let least = least_speed(&oriented);
        if !speed.is_finite() || speed <= least {
            let points = oriented
                .iter()
                .map(|control| projected(*control))
                .collect::<Option<Vec<_>>>()?;
            let mut legs = points
                .windows(2)
                .map(|pair| Point2::new(pair[1].u - pair[0].u, pair[1].v - pair[0].v))
                .filter(|leg| d_f * leg.u.portable_hypot(leg.v) > least);
            let leg = legs.next()?;
            let side = legs
                .map(|next| leg.u * next.v - leg.v * next.u)
                .find(|cross| *cross != 0.0)
                .map_or(0.0, f64::signum);
            return Some((leg.v.portable_atan2(leg.u), Bend::Side(side)));
        }
        let angle = v.v.portable_atan2(v.u);
        let curvature = if degree >= 2 {
            let b2 = oriented[2];
            let c2 = d_f * f64_from_index(degree - 1)?;
            let nw2 = [
                c2 * (b2[0] - 2.0 * b1[0] + b0[0]),
                c2 * (b2[1] - 2.0 * b1[1] + b0[1]),
                c2 * (b2[2] - 2.0 * b1[2] + b0[2]),
            ];
            let a_vec = Point2::new(
                (nw2[0] - 2.0 * v.u * nw1[2] - p0.u * nw2[2]) / w0,
                (nw2[1] - 2.0 * v.v * nw1[2] - p0.v * nw2[2]) / w0,
            );
            let kappa = (v.u * a_vec.v - v.v * a_vec.u) / (speed * speed * speed);
            if !kappa.is_finite() {
                return None;
            }
            kappa
        } else {
            0.0
        };
        Some((angle, Bend::Curvature(curvature)))
    }

    /// The points where two curves meet, each in its parameter interval where
    /// one is given. A stretch where the curves run along each other has its
    /// ends. `None` where the pair is too close along its length to separate, or
    /// more pieces than `work` holds are searched. The search takes each from
    /// it.
    pub fn crossings(
        &self,
        range: Option<[f64; 2]>,
        other: &Self,
        other_range: Option<[f64; 2]>,
        tolerance: f64,
        work: &mut usize,
    ) -> Option<Vec<Point2>> {
        if !boxes_overlap(self.bounds, other.bounds, tolerance) {
            return Some(Vec::new());
        }
        let other_range = other_range.unwrap_or(other.domain);
        let others = other.part(other_range).collect::<Vec<_>>();
        let mut stretches = Vec::new();
        let mut contacts = Vec::new();
        for piece in self.part(range.unwrap_or(self.domain)) {
            for other in &others {
                if !boxes_overlap(piece.bounds, other.bounds, tolerance) {
                    continue;
                }
                if let Some(stretch) = piece.stretch_along(other, tolerance) {
                    stretches.push(stretch);
                } else {
                    let mut halved = Halved::of(&piece, other);
                    let mut open = vec![[0, 1]];
                    if halved
                        .search(tolerance, work, &mut contacts, None, &mut open)
                        .is_none()
                    {
                        let before = stretches.len();
                        if *work == 0
                            || open.is_empty()
                            || halved
                                .search(
                                    tolerance,
                                    work,
                                    &mut contacts,
                                    Some(&mut stretches),
                                    &mut open,
                                )
                                .is_none()
                            || stretches.len() == before
                        {
                            return None;
                        }
                    }
                }
            }
        }
        contacts.extend(join_stretches(stretches, tolerance).into_iter().flatten());
        let stay_near = |before: &Contact, after: &Contact| {
            (before.gap.is_some() || after.gap.is_some())
                && [0.25, 0.5, 0.75].into_iter().all(|fraction| {
                    let at = before.at + fraction * (after.at - before.at);
                    let band = GRAZING_BAND_FACTOR * tolerance;
                    other.passes(other_range, self.point_at(at), band)
                })
        };
        let found = distinct(contacts, tolerance, stay_near)?;
        Some(found.into_iter().map(|contact| contact.point).collect())
    }

    /// The parameters at which `nodes` that lie within `tolerance` of the curve
    /// divide the interval `range`, in ascending order and with the ends of the
    /// interval. `None` for an interval without length.
    pub fn split_parameters(
        &self,
        range: [f64; 2],
        nodes: &[Point2],
        tolerance: f64,
    ) -> Option<Vec<f64>> {
        let [r_lo, r_hi] = [range[0].min(range[1]), range[0].max(range[1])];
        if r_lo >= r_hi {
            return None;
        }
        let mut parameters = vec![r_lo, r_hi];
        let pieces = self.part([r_lo, r_hi]).collect::<Vec<_>>();
        for &node in nodes {
            let mut contacts = Vec::new();
            let mut evals = 0;
            for piece in &pieces {
                piece.find(node, tolerance, &mut evals, &mut contacts)?;
            }
            parameters.extend(
                distinct(contacts, tolerance, |_, _| false)?
                    .into_iter()
                    .filter(|contact| contact.gap.is_some_and(|gap| gap <= tolerance))
                    .map(|contact| contact.at)
                    .filter(|at| *at > r_lo && *at < r_hi),
            );
        }

        parameters.sort_by(f64::total_cmp);
        let near = |left: Point2, right: Point2| distance(left, right) <= tolerance;
        let mut kept: Vec<(f64, Point2)> = Vec::with_capacity(parameters.len());
        for parameter in parameters {
            let point = self.point_at(parameter);
            if let Some(&(last, before)) = kept.last() {
                if near(before, point) && near(before, self.point_at(0.5 * (last + parameter))) {
                    if parameter == r_hi && kept.len() > 1 {
                        kept.pop();
                        kept.push((parameter, point));
                    }
                    continue;
                }
            }
            kept.push((parameter, point));
        }
        (kept.len() >= 2).then(|| kept.into_iter().map(|(parameter, _)| parameter).collect())
    }

    /// Whether the curve passes within `tolerance` of `point` in the parameter
    /// interval.
    pub fn passes(&self, range: [f64; 2], point: Point2, tolerance: f64) -> bool {
        point_in_box(point, self.bounds, tolerance)
            && self
                .part(range)
                .any(|piece| piece.place(point, tolerance).is_some())
    }

    /// Whether the pieces of two curves in their parameter intervals run along
    /// each other within `tolerance`.
    pub fn runs_along(
        &self,
        range: [f64; 2],
        other: &Self,
        other_range: [f64; 2],
        tolerance: f64,
    ) -> bool {
        let along = |spans: &Self, range: [f64; 2], other: &Self, other_range: [f64; 2]| {
            let mut pieces = spans.part(range).peekable();
            pieces.peek().is_some()
                && pieces.all(|piece| {
                    [0.1, 0.3, 0.5, 0.7, 0.9]
                        .into_iter()
                        .all(|fraction| other.passes(other_range, piece.at(fraction), tolerance))
                })
        };
        boxes_overlap(self.bounds, other.bounds, tolerance)
            && along(self, range, other, other_range)
            && along(other, other_range, self, range)
    }
}

impl Piece {
    fn new(range: [f64; 2], controls: Vec<[f64; 3]>) -> Option<Self> {
        let degree = controls.len().checked_sub(1)?;
        let chord = (projected(controls[0])?, projected(controls[degree])?);
        let mut bounds = joined_bounds([chord.0; 2], [chord.1; 2]);
        let mut off_chord = 0.0_f64;
        let mut weights = [
            controls[0][2].min(controls[degree][2]),
            controls[0][2].max(controls[degree][2]),
        ];
        for (at, control) in controls.iter().enumerate().take(degree).skip(1) {
            let pole = projected(*control)?;
            bounds = joined_bounds(bounds, [pole; 2]);
            let fraction = f64_from_index(at)? / f64_from_index(degree)?;
            off_chord = off_chord.max(distance(pole, on_chord(chord, fraction)));
            weights = [weights[0].min(control[2]), weights[1].max(control[2])];
        }
        let scale = bounds
            .into_iter()
            .flat_map(|corner| [corner.u, corner.v])
            .fold(1.0_f64, |scale, value| scale.max(value.abs()));
        Some(Self {
            range,
            controls,
            chord,
            bounds,
            off_chord: off_chord + ROUNDING_SLACK * scale,
            uneven: distance(chord.0, chord.1) * (weights[1] / weights[0] - 1.0),
        })
    }

    fn within(&self, [low, high]: [f64; 2]) -> Option<Cow<'_, Self>> {
        let [first, last] = self.range;
        if low <= first && last <= high {
            return Some(Cow::Borrowed(self));
        }
        let [from, to] = [first.max(low), last.min(high)];
        if from >= to {
            return None;
        }
        let mut controls = Cow::Borrowed(&self.controls);
        if from > first {
            let [_, right] = split(&controls, (from - first) / (last - first));
            controls = Cow::Owned(right);
        }
        if to < last {
            let [left, _] = split(&controls, (to - from) / (last - from));
            controls = Cow::Owned(left);
        }
        Self::new([from, to], controls.into_owned()).map(Cow::Owned)
    }

    /// The controls of the part from `parameter` on, or of the part before it in
    /// descending order where `ascending` is false.
    fn rest(&self, parameter: f64, ascending: bool) -> Vec<[f64; 3]> {
        let [first, last] = self.range;
        let fraction = ((parameter - first) / (last - first)).clamp(0.0, 1.0);
        let [mut before, after] = split(&self.controls, fraction);
        if ascending {
            after
        } else {
            before.reverse();
            before
        }
    }

    fn halves(&self) -> Option<[Self; 2]> {
        let [first, last] = self.range;
        let middle = f64::midpoint(first, last);
        let [left, right] = split(&self.controls, 0.5);
        Some([
            Self::new([first, middle], left)?,
            Self::new([middle, last], right)?,
        ])
    }

    fn at(&self, fraction: f64) -> Point2 {
        let [u, v, weight] = value(&self.controls, fraction.clamp(0.0, 1.0));
        Point2::new(u / weight, v / weight)
    }

    fn parameter(&self, fraction: f64) -> f64 {
        let [first, last] = self.range;
        first + fraction * (last - first)
    }

    fn settled(&self, tolerance: f64) -> bool {
        let [first, last] = self.range;
        let middle = f64::midpoint(first, last);
        self.off_chord.max(self.uneven) <= FLAT_FACTOR * tolerance
            || distance(self.bounds[0], self.bounds[1]) <= tolerance.max(MIN_PIECE_MM)
            || middle <= first
            || middle >= last
    }

    fn find(
        &self,
        point: Point2,
        tolerance: f64,
        evals: &mut usize,
        found: &mut Vec<Contact>,
    ) -> Option<()> {
        let near = |piece: &Self| {
            point_in_box(point, piece.bounds, tolerance)
                && point_chord_distance(point, piece.chord) <= piece.off_chord + tolerance
        };
        let mut open = Vec::new();
        open.extend(near(self).then_some(Cow::Borrowed(self)));
        while let Some(piece) = open.pop() {
            *evals += 1;
            if *evals > MAX_SPLIT_EVALS {
                return None;
            }
            if piece.settled(tolerance) {
                let fraction = nearest_fraction(point, piece.chord);
                let on = piece.at(fraction);
                found.push(Contact {
                    at: piece.parameter(fraction),
                    point: on,
                    gap: Some(distance(on, point)),
                });
                continue;
            }
            let [left, right] = piece.halves()?;
            open.extend([right, left].into_iter().filter(near).map(Cow::Owned));
        }
        Some(())
    }

    fn place(&self, point: Point2, tolerance: f64) -> Option<f64> {
        let mut found = Vec::new();
        self.find(point, tolerance, &mut 0, &mut found)?;
        found
            .into_iter()
            .filter_map(|contact| Some((contact.at, contact.gap.filter(|gap| *gap <= tolerance)?)))
            .min_by(|left, right| left.1.total_cmp(&right.1))
            .map(|(at, _)| at)
    }

    fn stretch_along(&self, other: &Self, tolerance: f64) -> Option<[Contact; 2]> {
        let band = STRETCH_BAND_FACTOR * tolerance;
        let ends = |piece: &Self| [piece.chord.0, piece.chord.1];
        let own = self
            .range
            .into_iter()
            .zip(ends(self))
            .filter(|(_, end)| other.place(*end, band).is_some());
        let met = ends(other)
            .into_iter()
            .filter_map(|end| Some((self.place(end, band)?, end)));
        let mut shared = own.chain(met).collect::<Vec<_>>();
        shared.sort_by(|left, right| left.0.total_cmp(&right.0));
        let [first, .., last] = shared[..] else {
            return None;
        };
        let [from, to] = [first.0, last.0].map(|at| {
            let [low, high] = self.range;
            (at - low) / (high - low)
        });
        let between = [0.25, 0.5, 0.75].map(|part| self.at(from + part * (to - from)));
        let long = between
            .iter()
            .chain([&last.1])
            .any(|point| distance(first.1, *point) > STRETCH_LENGTH_FACTOR * tolerance);
        (long
            && between
                .iter()
                .all(|point| other.place(*point, band).is_some()))
        .then(|| {
            [first, last].map(|(at, point)| Contact {
                at,
                point,
                gap: None,
            })
        })
    }
}

struct Halved<'a> {
    pieces: Vec<Cow<'a, Piece>>,
    halves: Vec<Option<usize>>,
}

impl<'a> Halved<'a> {
    fn of(left: &'a Piece, right: &'a Piece) -> Self {
        Self {
            pieces: vec![Cow::Borrowed(left), Cow::Borrowed(right)],
            halves: vec![None; 2],
        }
    }

    fn halve(&mut self, at: usize) -> Option<[usize; 2]> {
        let first = if let Some(first) = self.halves[at] {
            first
        } else {
            let first = self.pieces.len();
            let halves = self.pieces[at].halves()?;
            self.pieces.extend(halves.map(Cow::Owned));
            self.halves.extend([None; 2]);
            self.halves[at] = Some(first);
            first
        };
        Some([first, first + 1])
    }

    fn search(
        &mut self,
        tolerance: f64,
        work: &mut usize,
        found: &mut Vec<Contact>,
        mut stretches: Option<&mut Vec<[Contact; 2]>>,
        open: &mut Vec<[usize; 2]>,
    ) -> Option<()> {
        let mut evals = 0;
        while let Some([left, right]) = open.pop() {
            evals += 1;
            *work = work.checked_sub(1)?;
            if evals > MAX_SPAN_EVALS {
                open.push([left, right]);
                return None;
            }
            let (piece, other) = (&self.pieces[left], &self.pieces[right]);
            if !boxes_overlap(piece.bounds, other.bounds, tolerance) {
                continue;
            }
            let ([along, across], gap) = nearest_fractions(piece.chord, other.chord);
            if gap > piece.off_chord + other.off_chord + tolerance {
                continue;
            }
            if let Some(stretches) = stretches.as_deref_mut() {
                if piece.off_chord + other.off_chord <= tolerance && gap <= tolerance {
                    if let Some(stretch) = piece.stretch_along(other, tolerance) {
                        stretches.push(stretch);
                        continue;
                    }
                }
            }
            let settled = [piece, other].map(|piece| piece.settled(tolerance));
            if settled == [true; 2] {
                let (on, met) = (piece.at(along), other.at(across));
                found.push(Contact {
                    at: piece.parameter(along),
                    point: Point2::new(f64::midpoint(on.u, met.u), f64::midpoint(on.v, met.v)),
                    gap: Some(distance(on, met)),
                });
            } else if !settled[0] && (settled[1] || piece.off_chord >= other.off_chord) {
                let [first, last] = self.halve(left)?;
                open.extend([[last, right], [first, right]]);
            } else {
                let [first, last] = self.halve(right)?;
                open.extend([[left, last], [left, first]]);
            }
        }
        Some(())
    }
}

fn join_stretches(mut stretches: Vec<[Contact; 2]>, tolerance: f64) -> Vec<[Contact; 2]> {
    stretches.sort_by(|left, right| left[0].at.total_cmp(&right[0].at));
    let mut found = Vec::<[Contact; 2]>::new();
    for [first, last] in stretches {
        match found.last_mut() {
            Some([_, end])
                if first.at <= end.at
                    || distance(first.point, end.point) <= MERGE_FACTOR * tolerance =>
            {
                if last.at > end.at {
                    *end = last;
                }
            }
            _ => found.push([first, last]),
        }
    }
    found
}

fn distinct(
    mut contacts: Vec<Contact>,
    tolerance: f64,
    same: impl Fn(&Contact, &Contact) -> bool,
) -> Option<Vec<Contact>> {
    contacts.sort_by(|left, right| left.at.total_cmp(&right.at));
    let mut found = Vec::<Contact>::new();
    for contact in contacts {
        if let Some(last) = found.last_mut() {
            if distance(last.point, contact.point) <= MERGE_FACTOR * tolerance
                || same(last, &contact)
            {
                if contact.gap < last.gap {
                    *last = contact;
                }
                continue;
            }
        }
        found.push(contact);
        if found.len() > MAX_CLUSTER_COUNT {
            return None;
        }
    }
    Some(found)
}

/// The speed below which the direction of a Bezier polygon is that of the
/// rounding of its controls.
fn least_speed(controls: &[[f64; 3]]) -> f64 {
    let scale = controls
        .iter()
        .filter_map(|control| projected(*control))
        .flat_map(|point| [point.u.abs(), point.v.abs()])
        .fold(1.0_f64, f64::max);
    MIN_TANGENT_SPEED_FACTOR * scale
}

/// Whether no leg of a Bezier polygon has a direction.
fn is_still(controls: &[[f64; 3]]) -> bool {
    let least = least_speed(controls);
    let Some(legs) = controls.len().checked_sub(1).and_then(f64_from_index) else {
        return false;
    };
    controls.windows(2).all(|pair| {
        projected(pair[0])
            .zip(projected(pair[1]))
            .is_some_and(|(from, to)| legs * distance(from, to) <= least)
    })
}

fn weighted(point: Point2, weight: f64) -> [f64; 3] {
    [weight * point.u, weight * point.v, weight]
}

fn bezier_doubled_area(controls: &[[f64; 3]]) -> f64 {
    let Some(degree) = controls.len().checked_sub(1).and_then(f64_from_index) else {
        return 0.0;
    };
    let mut rows = Vec::with_capacity(controls.len());
    let mut at = |alpha: f64| {
        rows.clear();
        rows.extend_from_slice(controls);
        for count in (3..=controls.len()).rev() {
            level(&mut rows[..count], alpha);
        }
        let [first, second, ..] = rows[..] else {
            return 0.0;
        };
        let [u, v, weight] =
            std::array::from_fn(|axis| (1.0 - alpha) * first[axis] + alpha * second[axis]);
        let [du, dv] = [0, 1].map(|axis| degree * (second[axis] - first[axis]));
        (u * dv - v * du) / (weight * weight)
    };
    GAUSS
        .into_iter()
        .map(|(offset, weight)| 0.5 * weight * (at(0.5 - 0.5 * offset) + at(0.5 + 0.5 * offset)))
        .sum()
}

fn projected([u, v, weight]: [f64; 3]) -> Option<Point2> {
    let point = Point2::new(u / weight, v / weight);
    (weight > 0.0 && point.is_finite()).then_some(point)
}

fn distance(a: Point2, b: Point2) -> f64 {
    (a.u - b.u).portable_hypot(a.v - b.v)
}

fn on_chord((start, end): (Point2, Point2), fraction: f64) -> Point2 {
    Point2::new(
        start.u + (end.u - start.u) * fraction,
        start.v + (end.v - start.v) * fraction,
    )
}

fn nearest_fraction(point: Point2, (start, end): (Point2, Point2)) -> f64 {
    let (du, dv) = (end.u - start.u, end.v - start.v);
    let length_squared = du * du + dv * dv;
    if length_squared > 0.0 {
        (((point.u - start.u) * du + (point.v - start.v) * dv) / length_squared).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn nearest_fractions(left: (Point2, Point2), right: (Point2, Point2)) -> ([f64; 2], f64) {
    let to = |from: Point2, to: Point2| (to.u - from.u, to.v - from.v);
    let cross = |a: (f64, f64), b: (f64, f64)| a.0 * b.1 - a.1 * b.0;
    let (along, across) = (to(left.0, left.1), to(right.0, right.1));
    let between = to(left.0, right.0);
    let turn = cross(along, across);
    let met = [across, along].map(|chord| cross(between, chord) / turn);
    let crossed = met.iter().all(|at| (0.0..=1.0).contains(at));
    [
        [0.0, nearest_fraction(left.0, right)],
        [1.0, nearest_fraction(left.1, right)],
        [nearest_fraction(right.0, left), 0.0],
        [nearest_fraction(right.1, left), 1.0],
    ]
    .into_iter()
    .chain(crossed.then_some(met))
    .map(|at| {
        let gap = distance(on_chord(left, at[0]), on_chord(right, at[1]));
        (at, gap)
    })
    .fold(([0.0; 2], f64::INFINITY), |found, next| {
        if next.1 < found.1 {
            next
        } else {
            found
        }
    })
}

#[cfg(test)]
mod tests;
