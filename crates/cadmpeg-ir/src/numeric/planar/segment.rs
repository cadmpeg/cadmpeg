// SPDX-License-Identifier: Apache-2.0
//! Bounded lines and circular arcs in a plane, and distances to them.

use super::{
    circle_intersections, joined_bounds, line_circle_contacts, line_line_parameters,
    line_projection_parameter, orientation, point_segment_distance, ray_crosses, same_circle,
    LineCircleContacts,
};
use crate::math::portable::Portable;
use crate::math::Point2;
use crate::scalar::interpolate;
use crate::scalar::FinitePoint2;
use crate::scalar::PositiveLength;
use std::cmp::Ordering;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

const EPS_FULL_TURN: f64 = 1.0e-9;
const EPS_SWEEP: f64 = 1.0e-12;

/// The error of a crossing in units of the radius, and the depth of a chord
/// that counts as a tangent in units of the distance from the origin.
const EPS_CROSSING: f64 = 128.0 * f64::EPSILON;

/// The error of a crossing in units of the distance of its circle from the
/// origin. A coordinate of a crossing is the coordinate of the center plus two
/// offsets, and each of the two sums rounds by half a unit in the last place.
const EPS_COORDINATE_SUM: f64 = f64::EPSILON;

/// A bounded line, or a circular arc from one angle to another. An arc whose
/// end angle is below its start angle runs clockwise.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlanarSegment {
    /// A line between two points.
    Line {
        /// The first end.
        start: Point2,
        /// The last end.
        end: Point2,
    },
    /// An arc of a circle.
    Arc {
        /// The center of the circle.
        center: Point2,
        /// The radius of the circle.
        radius: PositiveLength,
        /// The angle of the first end, in radians.
        start_angle: f64,
        /// The angle of the last end, in radians.
        end_angle: f64,
    },
}

impl PlanarSegment {
    /// The first and the last end.
    pub fn ends(&self) -> (Point2, Point2) {
        match self {
            Self::Line { start, end } => (*start, *end),
            Self::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => (
                on_circle(*center, radius.get(), *start_angle),
                on_circle(*center, radius.get(), *end_angle),
            ),
        }
    }

    /// The point halfway along the segment.
    pub fn middle(&self) -> Point2 {
        match self {
            Self::Line { start, end } => {
                Point2::new(start.u.midpoint(end.u), start.v.midpoint(end.v))
            }
            Self::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => on_circle(*center, radius.get(), start_angle.midpoint(*end_angle)),
        }
    }

    /// The length of the line, or the radius times the sweep of the arc.
    pub fn length(&self) -> f64 {
        match *self {
            Self::Line { start, end } => gap(start, end),
            Self::Arc {
                radius,
                start_angle,
                end_angle,
                ..
            } => radius.get() * (end_angle - start_angle).abs(),
        }
    }

    /// The segment from its last end to its first.
    #[must_use]
    pub const fn reversed(self) -> Self {
        match self {
            Self::Line { start, end } => Self::Line {
                start: end,
                end: start,
            },
            Self::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => Self::Arc {
                center,
                radius,
                start_angle: end_angle,
                end_angle: start_angle,
            },
        }
    }

    /// Whether two lines or two arcs run through the same points, in either
    /// direction. `close` compares a point of this segment with a point of
    /// `other`; a caller that moves or mirrors this segment maps the first
    /// point there. A full turn is compared from its seam.
    pub fn same_points(&self, other: &Self, close: impl Fn(Point2, Point2) -> bool) -> bool {
        if std::mem::discriminant(self) != std::mem::discriminant(other)
            || !close(self.middle(), other.middle())
        {
            return false;
        }
        let ((start, end), (other_start, other_end)) = (self.ends(), other.ends());
        close(start, other_start) && close(end, other_end)
            || close(start, other_end) && close(end, other_start)
    }

    /// Whether the segments of `others` that lie on the line or the circle of
    /// this segment cover it together, without a gap above `tolerance`. A
    /// segment not longer than `tolerance` has no extent to cover.
    pub fn covered_by<'a>(
        &self,
        others: impl IntoIterator<Item = &'a Self>,
        tolerance: f64,
    ) -> bool {
        match *self {
            Self::Line { start, end } => {
                let length = gap(start, end);
                if length <= tolerance {
                    return false;
                }
                let (du, dv) = ((end.u - start.u) / length, (end.v - start.v) / length);
                let along = |point: Point2| (point.u - start.u) * du + (point.v - start.v) * dv;
                let across =
                    |point: Point2| ((point.u - start.u) * dv - (point.v - start.v) * du).abs();
                let mut spans: Vec<_> = others
                    .into_iter()
                    .filter_map(|other| match *other {
                        Self::Line { start: a, end: b }
                            if across(a) <= tolerance && across(b) <= tolerance =>
                        {
                            let (a, b) = (along(a), along(b));
                            Some([a.min(b), a.max(b)])
                        }
                        _ => None,
                    })
                    .collect();
                spans_cover(&mut spans, [0.0, length], tolerance)
            }
            Self::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => {
                let low = start_angle.min(end_angle);
                let length = (end_angle - start_angle).abs();
                if length * radius.get() <= tolerance {
                    return false;
                }
                let mut spans = Vec::new();
                for other in others {
                    let Self::Arc {
                        center: other_center,
                        radius: other_radius,
                        start_angle: from,
                        end_angle: to,
                    } = *other
                    else {
                        continue;
                    };
                    if same_circle(
                        (center, radius.get()),
                        (other_center, other_radius.get()),
                        tolerance,
                    ) {
                        let offset = (from.min(to) - low).rem_euclid(TAU);
                        let extent = (to - from).abs();
                        spans.push([offset, offset + extent]);
                        spans.push([offset - TAU, offset - TAU + extent]);
                    }
                }
                spans_cover(&mut spans, [0.0, length], tolerance / radius.get())
            }
        }
    }

    /// The low and the high corner of a box that holds the segment.
    pub fn bounds(&self) -> [Point2; 2] {
        let (first, last) = self.ends();
        let mut bounds = joined_bounds([first; 2], [last; 2]);
        if let Self::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } = self
        {
            let radius = radius.get();
            if is_full_turn(end_angle - start_angle) {
                return [
                    Point2::new(center.u - radius, center.v - radius),
                    Point2::new(center.u + radius, center.v + radius),
                ];
            }
            for angle in [0.0, FRAC_PI_2, PI, -FRAC_PI_2] {
                if passes_angle(angle, *start_angle, *end_angle) {
                    let point = on_circle(*center, radius, angle);
                    bounds = joined_bounds(bounds, [point; 2]);
                }
            }
        }
        bounds
    }

    /// The distance from `point` to the segment.
    pub fn distance(&self, point: Point2) -> f64 {
        match self {
            Self::Line { start, end } => point_chord_distance(point, (*start, *end)),
            Self::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => {
                let angle = (point.v - center.v).portable_atan2(point.u - center.u);
                if passes_angle(angle, *start_angle, *end_angle) {
                    (gap(point, *center) - radius.get()).abs()
                } else {
                    let (first, last) = self.ends();
                    gap(point, first).min(gap(point, last))
                }
            }
        }
    }

    /// The distance from the line between the two points of `chord` to the
    /// segment.
    ///
    /// A chord that does not meet the arc is nearest to it at an end of either
    /// curve, or at the arc point nearest the chord's supporting line: an
    /// interior pair is a local minimum only where the joining segment is
    /// normal to both curves, which puts the arc point on the line's
    /// perpendicular through the center, on the side toward the line.
    pub fn chord_distance(&self, chord: (Point2, Point2)) -> f64 {
        let Self::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } = *self
        else {
            return chord_distance(chord, self.ends());
        };
        let farthest = gap(center, chord.0).max(gap(center, chord.1));
        if point_chord_distance(center, chord) <= radius.get()
            && radius.get() <= farthest
            && self
                .chord_crossings(chord)
                .is_some_and(|points| points.iter().any(Option::is_some))
        {
            return 0.0;
        }
        let (first, last) = self.ends();
        let mut distance = [
            self.distance(chord.0),
            self.distance(chord.1),
            point_chord_distance(first, chord),
            point_chord_distance(last, chord),
        ]
        .into_iter()
        .fold(f64::INFINITY, f64::min);
        let foot = line_projection_parameter(chord.0, chord.1, center).and_then(|parameter| {
            Some(Point2::new(
                interpolate(chord.0.u, chord.1.u, parameter.get())?.get(),
                interpolate(chord.0.v, chord.1.v, parameter.get())?.get(),
            ))
        });
        if let Some(foot) = foot {
            let angle = (foot.v - center.v).portable_atan2(foot.u - center.u);
            if passes_angle(angle, start_angle, end_angle) {
                let nearest = on_circle(center, radius.get(), angle);
                distance = distance.min(point_chord_distance(nearest, chord));
            }
        }
        distance
    }

    /// The points where the two segments meet. `None` where they have no
    /// finite set of points: parallel or collinear lines, arcs of one circle,
    /// and values that are not finite.
    pub fn intersections(&self, other: &Self) -> Option<[Option<Point2>; 2]> {
        match (self, other) {
            (Self::Line { start: a, end: b }, Self::Line { start: c, end: d }) => {
                let [parameter, other_parameter] =
                    line_line_parameters(*a, *b, *c, *d)?.map(crate::scalar::FiniteReal::get);
                if !(0.0..=1.0).contains(&parameter) || !(0.0..=1.0).contains(&other_parameter) {
                    return Some([None; 2]);
                }
                Some([
                    Some(Point2::new(
                        interpolate(a.u, b.u, parameter)?.get(),
                        interpolate(a.v, b.v, parameter)?.get(),
                    )),
                    None,
                ])
            }
            (Self::Line { start, end }, arc @ Self::Arc { .. })
            | (arc @ Self::Arc { .. }, Self::Line { start, end }) => {
                arc.chord_crossings((*start, *end))
            }
            (
                Self::Arc {
                    center,
                    radius,
                    start_angle,
                    end_angle,
                },
                Self::Arc {
                    center: other_center,
                    radius: other_radius,
                    start_angle: other_start,
                    end_angle: other_end,
                },
            ) => Some(
                circle_intersections(*center, radius.get(), *other_center, other_radius.get())?
                    .map(|point| {
                        point.map(FinitePoint2::get).filter(|point| {
                            directed_angle_parameter(
                                (point.v - center.v).portable_atan2(point.u - center.u),
                                *start_angle,
                                *end_angle,
                            )
                            .is_some()
                                && directed_angle_parameter(
                                    (point.v - other_center.v)
                                        .portable_atan2(point.u - other_center.u),
                                    *other_start,
                                    *other_end,
                                )
                                .is_some()
                        })
                    }),
            ),
        }
    }

    /// Whether the two segments are arcs of one circle within `tolerance`.
    pub fn on_same_circle(&self, other: &Self, tolerance: f64) -> bool {
        match (self, other) {
            (
                Self::Arc { center, radius, .. },
                Self::Arc {
                    center: other_center,
                    radius: other_radius,
                    ..
                },
            ) => same_circle(
                (*center, radius.get()),
                (*other_center, other_radius.get()),
                tolerance,
            ),
            _ => false,
        }
    }

    /// Whether the two segments meet: lines by their chords, arcs of one circle
    /// where one holds an end of the other, and other pairs where they have a
    /// point in common.
    pub fn meets(&self, other: &Self, tolerance: f64) -> bool {
        match (self, other) {
            (Self::Line { .. }, Self::Line { .. }) => chords_meet(self.ends(), other.ends()),
            _ if self.on_same_circle(other, tolerance) => {
                let holds_an_end = |arc: &Self, of: &Self| {
                    let (start, end) = of.ends();
                    arc.distance(start).min(arc.distance(end)) <= 2.0 * tolerance
                };
                holds_an_end(self, other) || holds_an_end(other, self)
            }
            _ => self
                .intersections(other)
                .is_some_and(|points| points.iter().any(Option::is_some)),
        }
    }

    /// Whether each point that the two segments are known to share is within
    /// `tolerance` of an end of one of them.
    pub fn meets_only_at_ends(&self, other: &Self, tolerance: f64) -> bool {
        let (first, second) = (self.ends(), other.ends());
        let ends = [first.0, first.1, second.0, second.1];
        self.intersections(other).is_none_or(|points| {
            points.into_iter().flatten().all(|point| {
                ends.iter()
                    .any(|end| (point.u - end.u).portable_hypot(point.v - end.v) <= tolerance)
            })
        })
    }

    /// The points where the line between the two points of `chord` meets an
    /// arc. `None` for a segment that is a line.
    pub fn chord_crossings(&self, (start, end): (Point2, Point2)) -> Option<[Option<Point2>; 2]> {
        let Self::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } = self
        else {
            return None;
        };
        let radius = radius.get();
        let on_arc = |point: Point2| {
            let sweep = end_angle - start_angle;
            if sweep == 0.0 {
                return false;
            }
            let angle = (point.v - center.v).portable_atan2(point.u - center.u);
            angle_in_sweep(angle, *start_angle, *end_angle, EPS_CROSSING)
        };
        if start == end {
            let meets = gap(start, *center) == radius && on_arc(start);
            return Some([meets.then_some(start), None]);
        }
        let mut points = [None; 2];
        let mut count = 0;
        let contact = EPS_CROSSING * radius;
        let (crossings, is_touch) = match line_circle_contacts(start, end, *center, radius, contact)
        {
            LineCircleContacts::None => return Some(points),
            LineCircleContacts::Touch(_, point) => ([point, point], true),
            LineCircleContacts::Crossings(pair) => (pair.map(|(_, crossing)| crossing), false),
        };
        let allowance = if is_touch {
            contact
        } else {
            crossing_allowance(*center, radius, crossings.map(FinitePoint2::get))
        };
        let chord = FinitePoint2::new(start).zip(FinitePoint2::new(end));
        for crossing in crossings {
            let point = crossing.get();
            if chord.is_some_and(|(start, end)| {
                point_segment_distance(crossing, start, end) <= allowance
            }) && (gap(point, *center) - radius).abs() <= allowance
                && on_arc(point)
                && !points.contains(&Some(point))
            {
                points[count] = Some(point);
                count += 1;
            }
        }
        Some(points)
    }

    /// Twice the signed area between the segment and `about`, positive where
    /// the segment runs counterclockwise about it. The sum over a loop is
    /// twice its area. In a loop that closes within a tolerance, a point of
    /// the loop keeps the gaps from counting by their distance from the
    /// origin.
    pub fn doubled_area(&self, about: Point2) -> f64 {
        match self {
            Self::Line { start, end } => line_doubled_area(*start, *end, about),
            Self::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => arc_doubled_area(*center, radius.get(), [*start_angle, *end_angle], about),
        }
    }

    fn ray_winding(&self, point: Point2) -> i32 {
        let (start, end) = self.ends();
        let Self::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } = self
        else {
            return chord_ray_winding(point, start, end);
        };
        let sweep = end_angle - start_angle;
        let turn = if sweep > 0.0 { 1 } else { -1 };
        if gap(point, *center) >= radius.get() {
            return chord_ray_winding(point, start, end);
        }
        if is_full_turn(sweep) {
            return chord_ray_winding(point, start, end) + turn;
        }
        if start.v <= point.v && point.v < end.v {
            return turn.max(0);
        }
        if end.v <= point.v && point.v < start.v {
            return turn.min(0);
        }
        let left_of_chord = match orientation(start, end, point) {
            Some(Ordering::Greater) => true,
            Some(Ordering::Less) => false,
            Some(Ordering::Equal) | None => end.u > start.u,
        };
        if left_of_chord == (turn < 0) {
            turn
        } else {
            0
        }
    }
}

/// The number of counterclockwise turns that the closed loop of `segments`
/// makes about `point`; not zero for a point inside a simple loop. Adjacent
/// segments can evaluate their common end differently; a line closes the gap.
/// A point on the loop has no answer: the caller tests its distance first.
pub fn loop_winding(point: Point2, segments: impl IntoIterator<Item = PlanarSegment>) -> i32 {
    let mut winding = 0;
    let mut first = None;
    let mut previous = None;
    for segment in segments {
        let (start, end) = segment.ends();
        first.get_or_insert(start);
        if let Some(previous) = previous.replace(end) {
            winding += chord_ray_winding(point, previous, start);
        }
        winding += segment.ray_winding(point);
    }
    if let (Some(first), Some(last)) = (first, previous) {
        winding += chord_ray_winding(point, last, first);
    }
    winding
}

fn chord_ray_winding(point: Point2, start: Point2, end: Point2) -> i32 {
    if !ray_crosses(point, start, end) {
        0
    } else if end.v > start.v {
        1
    } else {
        -1
    }
}

/// The distance from a line and from a circle within which their computed
/// `crossings` lie on both.
///
/// The rounding of the coordinates counts only where the line enters the circle
/// deeper than a tangent can by the rounding of its inputs. The square of the
/// half chord is at most twice the product of the radius and that depth.
fn crossing_allowance(center: Point2, radius: f64, [first, second]: [Point2; 2]) -> f64 {
    let own = EPS_CROSSING * radius;
    let from_origin = center.u.portable_hypot(center.v);
    let half_chord = 0.5 * gap(first, second) / radius;
    if half_chord * half_chord > 2.0 * EPS_CROSSING * (from_origin / radius) {
        EPS_COORDINATE_SUM.mul_add(from_origin, own)
    } else {
        own
    }
}

fn gap(a: Point2, b: Point2) -> f64 {
    (a.u - b.u).portable_hypot(a.v - b.v)
}

/// [`PlanarSegment::doubled_area`] of the line from `start` to `end`.
pub(crate) fn line_doubled_area(start: Point2, end: Point2, about: Point2) -> f64 {
    (start.u - about.u) * (end.v - about.v) - (end.u - about.u) * (start.v - about.v)
}

/// [`PlanarSegment::doubled_area`] of the arc between two angles of a circle.
pub(crate) fn arc_doubled_area(
    center: Point2,
    radius: f64,
    [from, to]: [f64; 2],
    about: Point2,
) -> f64 {
    let (from_sin, from_cos) = from.portable_sin_cos();
    let (to_sin, to_cos) = to.portable_sin_cos();
    radius * radius * (to - from)
        + radius
            * ((center.u - about.u) * (to_sin - from_sin)
                - (center.v - about.v) * (to_cos - from_cos))
}

/// [`PlanarSegment::doubled_area`] of an arc of an ellipse whose parameter
/// runs over `sweep`, with `chord` from its first point to its last.
pub fn elliptical_arc_doubled_area(
    center: Point2,
    [along, across]: [f64; 2],
    sweep: f64,
    [du, dv]: [f64; 2],
    about: Point2,
) -> f64 {
    along * across * sweep + (center.u - about.u) * dv - (center.v - about.v) * du
}

/// The point of the circle at `angle`.
pub fn on_circle(center: Point2, radius: f64, angle: f64) -> Point2 {
    let (sin, cos) = angle.portable_sin_cos();
    Point2::new(center.u + radius * cos, center.v + radius * sin)
}

/// The place of `angle` on the arc from `start` to `end`, as a fraction of its
/// sweep. `None` off the arc, and for a sweep that is zero or above a turn.
pub fn directed_angle_parameter(angle: f64, start: f64, end: f64) -> Option<f64> {
    let sweep = end - start;
    if sweep == 0.0 || sweep.abs() > TAU {
        return None;
    }
    let displacement = if sweep > 0.0 {
        (angle - start).rem_euclid(TAU)
    } else {
        -(start - angle).rem_euclid(TAU)
    };
    (displacement.abs() <= sweep.abs()).then_some(displacement / sweep)
}

/// Whether `spans`, each from its low to its high end, reach from `from` to
/// `to` without a gap above `slack`. The call sorts them.
pub fn spans_cover(spans: &mut [[f64; 2]], [from, to]: [f64; 2], slack: f64) -> bool {
    spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut reach = from;
    for [low, high] in spans {
        if reach >= to - slack {
            break;
        }
        if *low > reach + slack {
            return false;
        }
        reach = reach.max(*high);
    }
    reach >= to - slack
}

fn is_full_turn(sweep: f64) -> bool {
    sweep.abs() >= TAU - EPS_FULL_TURN
}

fn passes_angle(angle: f64, start: f64, end: f64) -> bool {
    is_full_turn(end - start) || directed_angle_parameter(angle, start, end).is_some()
}

/// Whether `angle` lies in the sweep from `start` to `end`, or within `slack`
/// of either end. An `end` below `start` is a clockwise sweep.
pub fn angle_in_sweep(angle: f64, start: f64, end: f64, slack: f64) -> bool {
    let sweep = (end - start).abs();
    if sweep >= TAU - slack {
        return true;
    }
    let from_start = if end >= start {
        angle - start
    } else {
        start - angle
    };
    (from_start + slack).rem_euclid(TAU) <= sweep + 2.0 * slack
}

/// Whether two parts of circles about one center have a common angle, within
/// `slack`. A part runs from its first angle to its second, or is the whole
/// circle where it has none. An arc without a sweep has no angle.
pub fn sweeps_share_an_angle(
    first: Option<[f64; 2]>,
    second: Option<[f64; 2]>,
    slack: f64,
) -> bool {
    let has_sweep =
        |ends: Option<[f64; 2]>| ends.is_none_or(|[start, end]| (end - start).abs() > EPS_SWEEP);
    let has_end_of = |ends: Option<[f64; 2]>, other: Option<[f64; 2]>| match (ends, other) {
        (Some([start, end]), Some(other)) => other
            .into_iter()
            .any(|angle| angle_in_sweep(angle, start, end, slack)),
        _ => true,
    };
    has_sweep(first)
        && has_sweep(second)
        && (has_end_of(first, second) || has_end_of(second, first))
}

/// The sweep in `[0, 2π]` of the arc that runs counterclockwise from the angle
/// `start` to the angle `end`. Equal angles give zero; angles that differ by a
/// whole turn, up to rounding, give the whole turn.
pub fn counterclockwise_sweep(start: f64, end: f64) -> f64 {
    let sweep = end - start;
    if sweep > 0.0 && sweep <= TAU + EPS_FULL_TURN {
        sweep.min(TAU)
    } else {
        sweep.rem_euclid(TAU)
    }
}

/// The distance from `point` to the line between two points, by binary64
/// products alone at ordinary scales. [`point_segment_distance`] keeps the
/// digits that cancel here, at several times the cost.
///
/// The line carries the parameter interval `[0, 1]`, so restricting the
/// projection parameter to that interval is the line's own definition rather
/// than a correction. A projection outside the interval is not an error: it
/// states that the point projects beyond an end, and the nearest point of the
/// line is then that end.
#[inline]
pub fn point_chord_distance(point: Point2, (start, end): (Point2, Point2)) -> f64 {
    const SAFE_BOUND: f64 = 1.0e100;
    const SAFE_MIN_LEN_SQ: f64 = 1.0e-100;
    let dx = end.u - start.u;
    let dy = end.v - start.v;
    let px = point.u - start.u;
    let py = point.v - start.v;
    if dx.abs() < SAFE_BOUND
        && dy.abs() < SAFE_BOUND
        && px.abs() < SAFE_BOUND
        && py.abs() < SAFE_BOUND
    {
        let len_sq = dx * dx + dy * dy;
        if len_sq > SAFE_MIN_LEN_SQ {
            let t = ((px * dx + py * dy) / len_sq).clamp(0.0, 1.0);
            let rx = px - t * dx;
            let ry = py - t * dy;
            let dist_sq = rx * rx + ry * ry;
            if dist_sq == 0.0 {
                return 0.0;
            }
            if dist_sq > SAFE_MIN_LEN_SQ && dist_sq.is_finite() {
                return dist_sq.sqrt();
            }
        }
    }
    point_chord_distance_slow(point, start, end)
}

#[cold]
#[inline(never)]
fn point_chord_distance_slow(point: Point2, start: Point2, end: Point2) -> f64 {
    let Some(parameter) = line_projection_parameter(start, end, point) else {
        return gap(point, start).min(gap(point, end));
    };
    let parameter = parameter.get().clamp(0.0, 1.0);
    let (Some(u), Some(v)) = (
        interpolate(start.u, end.u, parameter),
        interpolate(start.v, end.v, parameter),
    ) else {
        return f64::INFINITY;
    };
    gap(point, Point2::new(u.get(), v.get()))
}

/// The distance between two lines, each between two points.
pub fn chord_distance(left: (Point2, Point2), right: (Point2, Point2)) -> f64 {
    if chords_meet(left, right) {
        0.0
    } else {
        [
            point_chord_distance(left.0, right),
            point_chord_distance(left.1, right),
            point_chord_distance(right.0, left),
            point_chord_distance(right.1, left),
        ]
        .into_iter()
        .fold(f64::INFINITY, f64::min)
    }
}

/// Whether two lines, each between two points, share a point. The answer is
/// exact, without a tolerance.
pub fn chords_meet(left: (Point2, Point2), right: (Point2, Point2)) -> bool {
    let overlaps = |a: f64, b: f64, c: f64, d: f64| a.min(b) <= c.max(d) && c.min(d) <= a.max(b);
    if !overlaps(left.0.u, left.1.u, right.0.u, right.1.u)
        || !overlaps(left.0.v, left.1.v, right.0.v, right.1.v)
    {
        return false;
    }
    let [Some(a), Some(b), Some(c), Some(d)] = [
        orientation(left.0, left.1, right.0),
        orientation(left.0, left.1, right.1),
        orientation(right.0, right.1, left.0),
        orientation(right.0, right.1, left.1),
    ] else {
        return false;
    };
    let across = |first: Ordering, second: Ordering| {
        first == Ordering::Equal || second == Ordering::Equal || first != second
    };
    across(a, b) && across(c, d)
}

#[cfg(test)]
mod tests;
