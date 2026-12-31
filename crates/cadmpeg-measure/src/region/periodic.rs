// SPDX-License-Identifier: Apache-2.0
//! Nesting on a domain periodic in `u` and unbounded in `v`: cylinders and
//! cones.
//!
//! A loop with zero net shift is contractible; a loop that wraps once around
//! the axis is not. With `m` non-contractible loops the region is:
//!
//! - `m = 2`: the band between them; contractible loops are holes in it;
//! - `m = 1` on a cone: the part between the loop and the apex, which is a
//!   member of the region;
//! - `m = 0`: the planar rule in the strip, with winding numbers taken over
//!   lifts of each loop by whole periods.
//!
//! Every other configuration is unbounded or self-contradictory.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::borrow::Cow;
use std::cell::OnceCell;

use cadmpeg_ir::topology::{Face, FaceLoops};

use super::lifts::Lifts;
use super::{
    classification, degenerate, invalid, loop_sample, ring_loops, winding_number, LoopRegion,
    Region,
};
use crate::boundary::{LoopKind, ResolvedFace};
use crate::canonical::surface::Chart;
use crate::failure::{Measure, MeasureFailure, Outcome};
use crate::reason::UnavailableReason;
use crate::report::{Classification, LoopRole, RegionRule};

struct Ring<'a> {
    index: usize,
    points: Cow<'a, [[f64; 2]]>,
    integral: f64,
    turns: i32,
    sample: OnceCell<Option<[f64; 2]>>,
}

impl Ring<'_> {
    fn sample(&self) -> Option<[f64; 2]> {
        *self
            .sample
            .get_or_init(|| loop_sample(&self.points, self.turns == 0))
    }
}

pub(super) fn crossings_below(
    points: &[[f64; 2]],
    closed: bool,
    point: [f64; 2],
    period: f64,
) -> Outcome<usize> {
    let segments = if closed {
        points.len()
    } else {
        match points.len().checked_sub(1) {
            Some(segments) => segments,
            None => return Ok(0),
        }
    };
    let mut crossings = 0_usize;
    for index in 0..segments {
        let from = points[index];
        let next = index
            .checked_add(1_usize)
            .and_then(|n| n.checked_rem(points.len()))
            .ok_or_else(|| crate::failure::Missing {
                reason: UnavailableReason::EvaluationWorkExhausted,
                entity: None,
                message: "periodic point index overflow".to_owned(),
            })?;
        let to = points[next];
        if from[0] == to[0] {
            continue;
        }
        let (low, high) = if from[0] < to[0] {
            (from[0], to[0])
        } else {
            (to[0], from[0])
        };
        for lifted in Lifts::periodic(point[0], [low, high], period)? {
            let fraction = (lifted - from[0]) / (to[0] - from[0]);
            let height = from[1] + fraction * (to[1] - from[1]);
            if height < point[1] {
                crossings =
                    crossings
                        .checked_add(1_usize)
                        .ok_or_else(|| crate::failure::Missing {
                            reason: UnavailableReason::EvaluationWorkExhausted,
                            entity: None,
                            message: "periodic crossing count overflow".to_owned(),
                        })?;
            }
        }
    }
    Ok(crossings)
}

fn encloses(points: &[[f64; 2]], point: [f64; 2], period: f64) -> Outcome<bool> {
    if !(period.is_finite()
        && period > 0.0
        && point[0].is_finite()
        && point[1].is_finite()
        && points.iter().all(|p| p[0].is_finite() && p[1].is_finite()))
    {
        return Err(crate::failure::Missing {
            reason: UnavailableReason::EvaluationNonFinite,
            entity: None,
            message: "a loop's parameter values left the finite range".to_owned(),
        });
    }
    let [[low, _], [high, _]] = cadmpeg_ir::numeric::planar::bounds(points);
    if !matches!(low.partial_cmp(&high), Some(std::cmp::Ordering::Less)) {
        return Ok(false);
    }
    if low <= point[0] && point[0] <= high && winding_number(points, point) != 0 {
        return Ok(true);
    }
    Ok(Lifts::periodic(point[0], [low, high], period)?
        .any(|x| winding_number(points, [x, point[1]]) != 0))
}

fn above(ring: &Ring<'_>, point: [f64; 2], period: f64) -> Outcome<bool> {
    Ok(crossings_below(&ring.points, false, point, period)? % 2 == 1)
}

fn factor(turns: i32, direction: i32) -> f64 {
    if turns.signum() == direction {
        1.0
    } else {
        -1.0
    }
}

pub(super) fn classify(
    face: &Face,
    chart: &Chart,
    resolved: &ResolvedFace<'_>,
    shapes: &[Option<super::LoopShape>],
    v_tolerance: f64,
) -> Measure<Region> {
    let (period, periodic_axis) = match chart.periods() {
        [Some(period), None] => (period, 0),
        [None, Some(period)] => (period, 1),
        _ => return Err(invalid("the carrier is not periodic in one direction")),
    };
    let mut contractible: Vec<Ring<'_>> = Vec::new();
    let mut wrapping: Vec<Ring<'_>> = Vec::new();
    for (index, resolved_loop) in ring_loops(resolved)? {
        let Some(Some(shape)) = shapes.get(index) else {
            return Err(invalid("a loop has no parameter-plane polyline"));
        };
        let [turns, other_turns] = if periodic_axis == 0 {
            resolved_loop.net_shift
        } else {
            [resolved_loop.net_shift[1], resolved_loop.net_shift[0]]
        };
        if other_turns != 0 || turns.abs() > 1 {
            return Err(invalid("a loop wraps the axis more than once"));
        }
        let points = if periodic_axis == 0 {
            Cow::Borrowed(shape.points.as_slice())
        } else {
            Cow::Owned(shape.points.iter().map(|&[u, v]| [v, -u]).collect())
        };
        let ring = Ring {
            index,
            points,
            integral: shape.integral.value,
            turns,
            sample: OnceCell::new(),
        };
        if turns == 0 {
            if degenerate(shape) {
                return Err(MeasureFailure::unavailable(
                    UnavailableReason::BoundaryLoopDegenerate,
                    Some(resolved.loops[index].face_loop.id.as_str()),
                    "a ring loop encloses no area relative to its own size",
                ));
            }
            contractible.push(ring);
        } else {
            wrapping.push(ring);
        }
    }
    if contractible.is_empty() && wrapping.is_empty() {
        return Err(MeasureFailure::unavailable(
            UnavailableReason::BoundaryUnboundedFace,
            Some(face.id.as_str()),
            "a face on an unbounded cylinder or cone has no boundary loop",
        ));
    }
    let mut loops = vec![
        LoopRegion {
            role: LoopRole::Vertex,
            factor: 0.0,
        };
        resolved.loops.len()
    ];
    let mut low = f64::INFINITY;
    let mut high = f64::NEG_INFINITY;
    for ring in contractible.iter().chain(&wrapping) {
        for point in ring.points.iter() {
            low = low.min(point[1]);
            high = high.max(point[1]);
        }
    }
    let apex = chart.apex();
    if wrapping.len() != 1
        && apex.is_some_and(|(_, apex)| {
            resolved.loops.iter().any(|resolution| {
                resolution.outcome.as_ref().is_ok_and(|resolved_loop| {
                    matches!(resolved_loop.kind, LoopKind::Vertex(point) if point == apex)
                })
            })
        })
    {
        return Err(invalid("a loop at the apex and no one loop reaching it"));
    }
    let contains = |a: &Ring<'_>, b: &Ring<'_>| -> Measure<bool> {
        let Some(point) = b.sample() else {
            return Ok(false);
        };
        encloses(&a.points, point, period).map_err(Into::into)
    };
    let (base, outer, apex_member) = match wrapping.as_slice() {
        [] => {
            let outer = contractible[super::nesting(&contractible, contains)?].index;
            (low, Some(outer), None)
        }
        [ring] => {
            let Some((apex_v, _)) = apex else {
                return Err(invalid(
                    "one loop wraps the axis and no apex closes the region",
                ));
            };
            let ring_low = ring
                .points
                .iter()
                .map(|p| p[1])
                .fold(f64::INFINITY, f64::min);
            let ring_high = ring
                .points
                .iter()
                .map(|p| p[1])
                .fold(f64::NEG_INFINITY, f64::max);
            let direction = if ring_low >= apex_v - v_tolerance {
                -1
            } else if ring_high <= apex_v + v_tolerance {
                1
            } else {
                return Err(invalid("the loop around the axis crosses the apex"));
            };
            loops[ring.index] = LoopRegion {
                role: LoopRole::Outer,
                factor: factor(ring.turns, direction),
            };
            for hole in &contractible {
                let Some(point) = hole.sample() else {
                    return Err(invalid("a loop has no sample point"));
                };
                let inside = if direction < 0 {
                    point[1] > apex_v && !above(ring, point, period)?
                } else {
                    point[1] < apex_v && above(ring, point, period)?
                };
                if !inside {
                    return Err(invalid("a hole lies outside the region"));
                }
            }
            (apex_v, Some(ring.index), Some(true))
        }
        [first, second] => {
            let (Some(first_point), Some(second_point)) = (first.sample(), second.sample()) else {
                return Err(invalid("a loop has no sample point"));
            };
            let (lower, upper) = match (
                above(first, second_point, period)?,
                above(second, first_point, period)?,
            ) {
                (true, false) => (first, second),
                (false, true) => (second, first),
                _ => return Err(invalid("the two loops around the axis cross")),
            };
            loops[lower.index] = LoopRegion {
                role: LoopRole::BandLower,
                factor: factor(lower.turns, 1),
            };
            loops[upper.index] = LoopRegion {
                role: LoopRole::BandUpper,
                factor: factor(upper.turns, -1),
            };
            for hole in &contractible {
                let Some(point) = hole.sample() else {
                    return Err(invalid("a loop has no sample point"));
                };
                if !above(lower, point, period)? || above(upper, point, period)? {
                    return Err(invalid("a hole lies outside the band"));
                }
            }
            (low, None, None)
        }
        _ => return Err(invalid("more than two loops wrap the axis")),
    };
    if !wrapping.is_empty() {
        for (position, hole) in contractible.iter().enumerate() {
            let Some(next) = position.checked_add(1_usize) else {
                continue;
            };
            for other in contractible.iter().skip(next) {
                if contains(hole, other)? || contains(other, hole)? {
                    return Err(invalid("one hole contains another"));
                }
            }
        }
    }
    for ring in &contractible {
        if Some(ring.index) == outer && wrapping.is_empty() {
            loops[ring.index] = LoopRegion {
                role: LoopRole::Outer,
                factor: if ring.integral > 0.0 { 1.0 } else { -1.0 },
            };
        } else {
            loops[ring.index] = LoopRegion {
                role: LoopRole::Inner,
                factor: if ring.integral > 0.0 { -1.0 } else { 1.0 },
            };
        }
    }
    let base = if periodic_axis == 0 { base } else { -high };
    let apex = match (apex, apex_member) {
        (Some((_, point)), Some(true)) => Some(point),
        (Some((apex_v, point)), _)
            if apex_v >= low - v_tolerance && apex_v <= high + v_tolerance =>
        {
            Some(point)
        }
        _ => None,
    };
    let classification = match (&face.loops, wrapping.as_slice(), outer) {
        (FaceLoops::Unspecified { .. }, _, _) => Classification::Unspecified,
        (FaceLoops::Classified { outer: stored, .. }, [_, _], _) => {
            if wrapping
                .iter()
                .any(|ring| resolved.loops[ring.index].face_loop.id == *stored)
            {
                Classification::Consistent
            } else {
                Classification::Conflict
            }
        }
        (_, _, Some(outer)) => classification(face, resolved, outer),
        (_, _, None) => Classification::Unspecified,
    };
    Ok(Region {
        rule: RegionRule::Nesting,
        loops,
        base,
        classification,
        apex,
        exterior: 0.0,
        closed: None,
    })
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::crossings_below;
    use crate::reason::UnavailableReason;

    const PROMPT: Duration = Duration::from_secs(1);

    fn refusal(result: crate::failure::Outcome<usize>) -> UnavailableReason {
        match result {
            Ok(count) => panic!("expected a refusal, got {count} crossings"),
            Err(missing) => missing.reason,
        }
    }

    #[test]
    fn a_wrapping_polyline_is_crossed_once_from_above() {
        let tau = std::f64::consts::TAU;
        let circle = [[0.0, 1.0], [tau / 2.0, 1.0], [tau, 1.0]];
        assert_eq!(crossings_below(&circle, false, [1.0, 2.0], tau), Ok(1));
        assert_eq!(crossings_below(&circle, false, [1.0, 0.0], tau), Ok(0));
        assert_eq!(
            crossings_below(&circle, false, [1.0 + 3.0 * tau, 2.0], tau),
            Ok(1)
        );
        assert_eq!(crossings_below(&circle, false, [-1.0, 2.0], tau), Ok(1));
    }

    #[test]
    fn a_closed_polyline_is_crossed_twice_from_above() {
        let tau = std::f64::consts::TAU;
        let square = [[1.0, 1.0], [2.0, 1.0], [2.0, 2.0], [1.0, 2.0]];
        assert_eq!(crossings_below(&square, true, [1.5, 3.0], tau), Ok(2));
        assert_eq!(crossings_below(&square, true, [1.5, 1.5], tau), Ok(1));
        assert_eq!(crossings_below(&square, true, [1.5 + tau, 1.5], tau), Ok(1));
    }

    #[test]
    fn a_segment_of_a_trillion_periods_is_refused_promptly() {
        let tau = std::f64::consts::TAU;
        let segment = [[0.0, 0.0], [1.0e12, 1.0]];
        let started = Instant::now();
        assert_eq!(
            refusal(crossings_below(&segment, false, [1.0, 2.0], tau)),
            UnavailableReason::EvaluationWorkExhausted
        );
        assert!(started.elapsed() < PROMPT);
    }

    #[test]
    fn a_segment_where_one_period_is_lost_is_refused_promptly() {
        let tau = std::f64::consts::TAU;
        let start = 2.0_f64.powi(57);
        assert_eq!(start + tau, start);
        let segment = [[start, 0.0], [start + 1024.0, 1.0]];
        let started = Instant::now();
        assert_eq!(
            refusal(crossings_below(&segment, false, [start + 32.0, 2.0], tau)),
            UnavailableReason::BoundaryPeriodUnresolved
        );
        assert!(started.elapsed() < PROMPT);
    }

    #[test]
    fn encloses_handles_points_more_than_two_periods_away() {
        let tau = std::f64::consts::TAU;
        let square = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        assert_eq!(
            super::encloses(&square, [3.0 * tau + 0.5, 0.5], tau),
            Ok(true)
        );
        assert_eq!(
            super::encloses(&square, [-3.0 * tau + 0.5, 0.5], tau),
            Ok(true)
        );
        assert_eq!(
            super::encloses(&square, [3.0 * tau + 2.0, 0.5], tau),
            Ok(false)
        );

        let big = 2.0_f64.powi(57);
        assert_eq!(big + tau, big);
        let big_square = [
            [big, 0.0],
            [big + 1024.0, 0.0],
            [big + 1024.0, 4.0],
            [big, 4.0],
        ];
        assert_eq!(
            super::encloses(&big_square, [big + 512.0, 2.0], tau),
            Ok(true)
        );
        assert_eq!(
            super::encloses(&big_square, [big + 2048.0, 2.0], tau)
                .unwrap_err()
                .reason,
            UnavailableReason::BoundaryPeriodUnresolved
        );
    }
}
