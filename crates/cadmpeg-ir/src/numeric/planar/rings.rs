// SPDX-License-Identifier: Apache-2.0
//! Whether closed loops cross, only touch, or stay apart.
//!
//! Two loops cross where one has a part strictly inside and a part strictly
//! outside the other. A loop crosses itself where two of its sides pass
//! through each other. Each other contact is a touch: a tangent, a shared
//! corner, a pinched corner and a shared piece of a side.
//!
//! A loop is its segments in order, each from its first to its last end. A
//! polygon is the loop of the straight sides between its corners.
//!
//! A tolerance is the distance by which the sides can differ from the curves
//! that they stand for. [`ChordLoop`] states it for chords.

use super::segment::{directed_angle_parameter, loop_winding, on_circle, PlanarSegment};
use super::{boxes_overlap, point_in_box};
use crate::math::portable::Portable;
use crate::math::Point2;
use std::f64::consts::TAU;

/// The sine of the angle between two sides below which they run alongside.
const EPS_PARALLEL: f64 = 1.0e-9;

/// The sides of the closed polygon of `corners`, the first not repeated.
/// A side without length is left out.
#[must_use]
pub fn polygon_sides(corners: &[Point2]) -> Vec<PlanarSegment> {
    corners
        .iter()
        .zip(corners.iter().cycle().skip(1))
        .filter(|(start, end)| start != end)
        .map(|(&start, &end)| PlanarSegment::Line { start, end })
        .collect()
}

/// Where a point lies against a loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Inside,
    On,
    Outside,
}

fn side_of(point: Point2, sides: &[PlanarSegment], tolerance: f64) -> Side {
    let near = sides.iter().any(|side| {
        point_in_box(point, side.bounds(), tolerance) && side.distance(point) <= tolerance
    });
    if near {
        Side::On
    } else if loop_winding(point, sides.iter().copied()) == 0 {
        Side::Outside
    } else {
        Side::Inside
    }
}

/// The place of `point` along `side`: 0 at the first end and 1 at the last.
/// `None` for a point beyond the ends.
fn place_of(side: &PlanarSegment, point: Point2) -> Option<f64> {
    match *side {
        PlanarSegment::Line { start, end } => {
            let along = [end.u - start.u, end.v - start.v];
            let square = along[0] * along[0] + along[1] * along[1];
            let place = ((point.u - start.u) * along[0] + (point.v - start.v) * along[1]) / square;
            (0.0..=1.0).contains(&place).then_some(place)
        }
        PlanarSegment::Arc {
            center,
            start_angle,
            end_angle,
            ..
        } => directed_angle_parameter(
            (point.v - center.v).portable_atan2(point.u - center.u),
            start_angle,
            end_angle,
        ),
    }
}

fn point_at(side: &PlanarSegment, place: f64) -> Point2 {
    match *side {
        PlanarSegment::Line { start, end } => Point2::new(
            start.u + place * (end.u - start.u),
            start.v + place * (end.v - start.v),
        ),
        PlanarSegment::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => on_circle(
            center,
            radius.get(),
            start_angle + place * (end_angle - start_angle),
        ),
    }
}

/// Whether `test` answers for one of the middles of the pieces into which the
/// contacts with `other` cut the sides of `sides`.
fn any_piece(
    sides: &[PlanarSegment],
    other: &[PlanarSegment],
    tolerance: f64,
    mut test: impl FnMut(Point2) -> bool,
) -> bool {
    sides.iter().any(|side| {
        let bounds = side.bounds();
        let mut places = vec![0.0, 1.0];
        for met in other {
            if !boxes_overlap(bounds, met.bounds(), tolerance) {
                continue;
            }
            let (start, end) = met.ends();
            let shared = side.intersections(met).into_iter().flatten().flatten();
            let ends = [start, end]
                .into_iter()
                .filter(|&end| side.distance(end) <= tolerance);
            places.extend(shared.chain(ends).filter_map(|point| place_of(side, point)));
        }
        places.sort_by(f64::total_cmp);
        places
            .windows(2)
            .any(|pair| pair[0] < pair[1] && test(point_at(side, pair[0].midpoint(pair[1]))))
    })
}

fn has_piece(
    sides: &[PlanarSegment],
    other: &[PlanarSegment],
    tolerance: f64,
    wanted: Side,
) -> bool {
    any_piece(sides, other, tolerance, |point| {
        side_of(point, other, tolerance) == wanted
    })
}

/// Whether the two loops cross: one has a part strictly inside the other and
/// a part strictly outside it.
#[must_use]
pub fn loops_cross(first: &[PlanarSegment], second: &[PlanarSegment], tolerance: f64) -> bool {
    let crosses = |sides, other| {
        has_piece(sides, other, tolerance, Side::Inside)
            && has_piece(sides, other, tolerance, Side::Outside)
    };
    crosses(first, second) || crosses(second, first)
}

/// Whether `inner` lies in `outer`: it has a part strictly inside and no part
/// strictly outside.
#[must_use]
pub fn loop_lies_inside(inner: &[PlanarSegment], outer: &[PlanarSegment], tolerance: f64) -> bool {
    has_piece(inner, outer, tolerance, Side::Inside)
        && !has_piece(inner, outer, tolerance, Side::Outside)
}

/// The direction in which `side` leaves its point at `place` toward its end
/// (`forward`) or its start, as a unit vector. `None` for a side without a
/// direction.
fn direction(side: &PlanarSegment, place: f64, forward: bool) -> Option<[f64; 2]> {
    let way = if forward { 1.0 } else { -1.0 };
    let along = match *side {
        PlanarSegment::Line { start, end } => [end.u - start.u, end.v - start.v],
        PlanarSegment::Arc {
            start_angle,
            end_angle,
            ..
        } => {
            let turn = (end_angle - start_angle).signum();
            let angle = start_angle + place * (end_angle - start_angle);
            [-turn * angle.portable_sin(), turn * angle.portable_cos()]
        }
    };
    let length = along[0].portable_hypot(along[1]);
    (length > 0.0).then(|| [way * along[0] / length, way * along[1] / length])
}

/// The signed distance of `point` from the line or the circle of `side`,
/// positive on the left of its direction.
fn offset_from(side: &PlanarSegment, point: Point2) -> f64 {
    match *side {
        PlanarSegment::Line { start, end } => {
            let along = [end.u - start.u, end.v - start.v];
            (along[0] * (point.v - start.v) - along[1] * (point.u - start.u))
                / along[0].portable_hypot(along[1])
        }
        PlanarSegment::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => {
            let inside = radius.get() - (point.u - center.u).portable_hypot(point.v - center.v);
            (end_angle - start_angle).signum() * inside
        }
    }
}

fn gap(a: Point2, b: Point2) -> f64 {
    (a.u - b.u).portable_hypot(a.v - b.v)
}

/// Whether two sides pass through each other away from their ends. Two lines
/// do where the ends of each lie farther than `tolerance` from the line of the
/// other, on opposite sides of it.
fn sides_pass_through(first: &PlanarSegment, second: &PlanarSegment, tolerance: f64) -> bool {
    let (a, b) = first.ends();
    let (c, d) = second.ends();
    if let (PlanarSegment::Line { .. }, PlanarSegment::Line { .. }) = (first, second) {
        let parts = |side, from, to| {
            let (from, to) = (offset_from(side, from), offset_from(side, to));
            from > tolerance && to < -tolerance || from < -tolerance && to > tolerance
        };
        return parts(first, c, d) && parts(second, a, b);
    }
    first
        .intersections(second)
        .into_iter()
        .flatten()
        .flatten()
        .any(|point| {
            [a, b, c, d].iter().all(|&end| gap(point, end) > tolerance)
                && place_of(first, point)
                    .and_then(|place| direction(first, place, true))
                    .zip(place_of(second, point).and_then(|place| direction(second, place, true)))
                    .is_some_and(|(x, y)| (x[0] * y[1] - x[1] * y[0]).abs() > EPS_PARALLEL)
        })
}

/// Whether the loop passes at the corner before side `at` from one side of the
/// side `met` to the other.
fn passes_through_side(
    sides: &[PlanarSegment],
    at: usize,
    met: &PlanarSegment,
    tolerance: f64,
) -> bool {
    let incoming = &sides[(at + sides.len() - 1) % sides.len()];
    let corner = sides[at].ends().0;
    let (start, end) = met.ends();
    if met.distance(corner) > tolerance
        || gap(corner, start) <= tolerance
        || gap(corner, end) <= tolerance
    {
        return false;
    }
    let before = offset_from(met, incoming.middle());
    let after = offset_from(met, sides[at].middle());
    before > tolerance && after < -tolerance || before < -tolerance && after > tolerance
}

/// Whether the two passes of a loop through one point, at the corners before
/// the sides `first` and `second`, cross: the ways of one pass lie between and
/// outside the ways of the other. A shared way is a touch, and so is a pass of
/// which a side stays within `tolerance` of the other pass.
fn passes_cross(sides: &[PlanarSegment], first: usize, second: usize, tolerance: f64) -> bool {
    let pass = |at: usize| [&sides[(at + sides.len() - 1) % sides.len()], &sides[at]];
    let apart = pass(second).iter().all(|side| {
        pass(first)
            .iter()
            .all(|other| other.distance(side.middle()) > tolerance)
    });
    if !apart {
        return false;
    }
    let ways = |at: usize| {
        let incoming = &sides[(at + sides.len() - 1) % sides.len()];
        direction(incoming, 1.0, false).zip(direction(&sides[at], 0.0, true))
    };
    let Some(((in_way, out_way), (other_in, other_out))) = ways(first).zip(ways(second)) else {
        return false;
    };
    let angle = |way: [f64; 2]| {
        let turn = way[1].portable_atan2(way[0]) - in_way[1].portable_atan2(in_way[0]);
        turn.rem_euclid(TAU)
    };
    let end = angle(out_way);
    let between = |way: [f64; 2]| {
        let at = angle(way);
        if at <= EPS_PARALLEL || at >= TAU - EPS_PARALLEL || (at - end).abs() <= EPS_PARALLEL {
            None
        } else {
            Some(at < end)
        }
    };
    matches!(
        (between(other_in), between(other_out)),
        (Some(one), Some(other)) if one != other
    )
}

/// Whether the loop crosses itself. Two sides that pass through each other
/// cross, also at a corner of the loop.
#[must_use]
pub fn loop_crosses_itself(sides: &[PlanarSegment], tolerance: f64) -> bool {
    let count = sides.len();
    let bounds: Vec<[Point2; 2]> = sides.iter().map(PlanarSegment::bounds).collect();
    (0..count).any(|i| {
        (0..count).any(|j| {
            if i == j || !boxes_overlap(bounds[i], bounds[j], tolerance) {
                return false;
            }
            let at_corner =
                (i + count - 1) % count != j && passes_through_side(sides, i, &sides[j], tolerance);
            let twice = i < j
                && (i + 1) % count != j
                && (j + 1) % count != i
                && gap(sides[i].ends().0, sides[j].ends().0) <= tolerance
                && passes_cross(sides, i, j, tolerance);
            at_corner || twice || i < j && sides_pass_through(&sides[i], &sides[j], tolerance)
        })
    })
}

/// A closed loop as chords, with the farthest that a curve of the loop leaves
/// its chord and the widest gap between one curve and the next. A loop with a
/// curve of which that distance is not known has no such form and proves no
/// crossing.
#[derive(Debug, Clone, PartialEq)]
pub struct ChordLoop {
    sides: Vec<PlanarSegment>,
    error: f64,
    gap: f64,
}

impl ChordLoop {
    /// The loop of `runs` in order. A run is one curve: the ends of its chords
    /// from its first end to its last, and the farthest that the curve leaves
    /// them.
    #[must_use]
    pub fn new(runs: &[(Vec<Point2>, f64)]) -> Self {
        let mut corners = Vec::new();
        let (mut error, mut gap) = (0.0_f64, 0.0_f64);
        for ((points, off), (next, _)) in runs.iter().zip(runs.iter().cycle().skip(1)) {
            let Some((last, rest)) = points.split_last() else {
                continue;
            };
            corners.extend_from_slice(rest);
            error = error.max(*off);
            match next.first() {
                Some(first) if first != last => {
                    corners.push(*last);
                    gap = gap.max((last.u - first.u).portable_hypot(last.v - first.v));
                }
                _ => {}
            }
        }
        Self {
            sides: polygon_sides(&corners),
            error,
            gap,
        }
    }

    /// Whether the curves cross one another within the loop. `contact` is the
    /// least gap that the caller takes for none.
    #[must_use]
    pub fn crosses_itself(&self, contact: f64) -> bool {
        loop_crosses_itself(&self.sides, 2.0 * self.error + self.gap.max(contact))
    }

    /// Whether the curves of the two loops cross, with `contact` as for
    /// [`Self::crosses_itself`].
    #[must_use]
    pub fn crosses(&self, other: &Self, contact: f64) -> bool {
        let gap = self.gap.max(other.gap).max(contact);
        loops_cross(&self.sides, &other.sides, self.error + other.error + gap)
    }
}

/// Whether the two loops stay apart: they do not meet and neither lies in the
/// other.
#[must_use]
pub fn loops_apart(first: &[PlanarSegment], second: &[PlanarSegment], tolerance: f64) -> bool {
    !loops_meet(first, second, tolerance)
        && !loop_lies_inside(first, second, tolerance)
        && !loop_lies_inside(second, first, tolerance)
}

/// Whether two sides meet or an end of one is within `tolerance` of the other.
fn sides_contact(first: &PlanarSegment, second: &PlanarSegment, tolerance: f64) -> bool {
    let reaches = |side: &PlanarSegment, other: &PlanarSegment| {
        let (start, end) = other.ends();
        side.distance(start).min(side.distance(end)) <= tolerance
    };
    boxes_overlap(first.bounds(), second.bounds(), tolerance)
        && (first.meets(second, tolerance) || reaches(first, second) || reaches(second, first))
}

/// Whether two neighbors of a loop meet only where one ends and the other
/// begins: no other end of one lies on the other.
fn neighbors_part(first: &PlanarSegment, second: &PlanarSegment, tolerance: f64) -> bool {
    let free_end_stays_off = |side: &PlanarSegment, other: &PlanarSegment| {
        let (start, end) = other.ends();
        let (first, last) = side.ends();
        [start, end].into_iter().all(|point| {
            gap(point, first) <= tolerance
                || gap(point, last) <= tolerance
                || side.distance(point) > tolerance
        })
    };
    first.meets_only_at_ends(second, tolerance)
        && free_end_stays_off(first, second)
        && free_end_stays_off(second, first)
}

/// Checks that the `count` edges of a closed ring are nondegenerate, no
/// non-adjacent pair meets, and every adjacent pair meets cleanly.
///
/// # Errors
///
/// Returns `degenerate_err` if `degenerate` is true for any edge,
/// `intersect_err` if a non-adjacent pair is not separated or an adjacent pair
/// fails `adjacent_ok`, or the first error from `separated` or `adjacent_ok`.
pub fn admit_simple_ring<E>(
    count: usize,
    mut degenerate: impl FnMut(usize) -> bool,
    mut separated: impl FnMut(usize, usize) -> Result<bool, E>,
    mut adjacent_ok: impl FnMut(usize, usize) -> Result<bool, E>,
    degenerate_err: impl FnOnce() -> E,
    intersect_err: impl FnOnce() -> E,
) -> Result<(), E> {
    for i in 0..count {
        if degenerate(i) {
            return Err(degenerate_err());
        }
        for j in 0..i {
            let adjacent = i == j + 1 || (j == 0 && i + 1 == count);
            if separated(i, j)? {
                continue;
            }
            if !adjacent || !adjacent_ok(i, j)? {
                return Err(intersect_err());
            }
        }
    }
    Ok(())
}

/// Whether no two sides of the loop meet except where one side ends and the
/// next begins. A touch within `tolerance` is a meeting here.
#[must_use]
pub fn loop_is_simple(sides: &[PlanarSegment], tolerance: f64) -> bool {
    admit_simple_ring(
        sides.len(),
        |_| false,
        |i, j| Ok::<_, ()>(!sides_contact(&sides[i], &sides[j], tolerance)),
        |i, j| Ok(neighbors_part(&sides[i], &sides[j], tolerance)),
        || (),
        || (),
    )
    .is_ok()
}

/// Whether a side of one loop meets a side of the other. A touch within
/// `tolerance` is a meeting here.
#[must_use]
pub fn loops_meet(first: &[PlanarSegment], second: &[PlanarSegment], tolerance: f64) -> bool {
    first
        .iter()
        .any(|a| second.iter().any(|b| sides_contact(a, b, tolerance)))
}

#[cfg(test)]
mod tests;
