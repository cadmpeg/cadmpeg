// SPDX-License-Identifier: Apache-2.0
//! Match trim occurrences to a common native vertex inside their active ranges.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::convert::Infallible;

use cadmpeg_ir::math::Point3;
use cadmpeg_ir::numeric::minimum::{narrowed, Minimum};

use super::{delta, Trim, ROOT_STEPS, TRIM_STEPS};

const ANCHORED_UV_JOIN: f64 = 1.0e-4;

fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    let [u, v] = delta(a, b);
    u.hypot(v)
}

fn project(trim: &Trim, uv: [f64; 2]) -> Option<f64> {
    closest(trim, ANCHORED_UV_JOIN, |t| Some(distance(trim.uv(t)?, uv)))
}

fn closest(trim: &Trim, tolerance: f64, at: impl Fn(f64) -> Option<f64>) -> Option<f64> {
    let at = |t| at(t).unwrap_or(f64::INFINITY);
    let samples = (0..=TRIM_STEPS)
        .map(|i| {
            let t = trim.sample(i, true);
            (t, at(t))
        })
        .collect::<Vec<_>>();
    let mut solution = None;
    for (i, &(t, gap)) in samples.iter().enumerate() {
        if !gap.is_finite() {
            continue;
        }
        let previous = i.checked_sub(1).and_then(|j| samples.get(j));
        let next = i.checked_add(1).and_then(|j| samples.get(j));
        if previous.is_some_and(|&(_, d)| d <= gap) || next.is_some_and(|&(_, d)| d < gap) {
            continue;
        }
        let bracket = [previous, next].map(|beside| beside.map_or(t, |&(t, _)| t));
        let sample = Minimum {
            parameter: t,
            value: gap,
        };
        let value = |t| Ok::<_, Infallible>(at(t));
        let Ok(best) = narrowed(bracket, sample, ROOT_STEPS, f64::NEG_INFINITY, value);
        if best.value <= tolerance && solution.replace(best.parameter).is_some() {
            return None;
        }
    }
    solution
}

pub(super) fn anchored(sides: [&Trim; 2], stations: [Option<f64>; 2]) -> Option<[f64; 2]> {
    match stations {
        [Some(a), Some(b)] => {
            (distance(sides[0].uv(a)?, sides[1].uv(b)?) <= ANCHORED_UV_JOIN).then_some([a, b])
        }
        [Some(a), None] => Some([a, project(sides[1], sides[0].uv(a)?)?]),
        [None, Some(b)] => Some([project(sides[0], sides[1].uv(b)?)?, b]),
        [None, None] => None,
    }
}

const CROSSING_STEPS: usize = 12;
const DERIVATIVE_FRACTION: f64 = 1.0e-5;

/// Whether two parameters of `side` are one solution.
fn same_parameter(side: &Trim, a: f64, b: f64) -> bool {
    const PARAMETER_MERGE: f64 = 1.0e-5;
    (a - b).abs() <= PARAMETER_MERGE * (side.range[1] - side.range[0])
}

pub(super) fn crossing(sides: [&Trim; 2], stations: [Option<f64>; 2]) -> Option<[f64; 2]> {
    let [a, b] = sides;
    let sample = |trim: &Trim| {
        (0..=TRIM_STEPS)
            .map(|i| {
                let t = trim.sample(i, true);
                Some((t, trim.uv(t)?))
            })
            .collect::<Option<Vec<_>>>()
    };
    let a_samples = sample(a)?;
    let b_samples = sample(b)?;
    let mut solution: Option<[f64; 2]> = None;
    let mut collect = |candidate: [f64; 2]| {
        for ((side, known), t) in sides.into_iter().zip(stations).zip(candidate) {
            if let Some(known) = known {
                if distance(side.uv(known)?, side.uv(t)?) > ANCHORED_UV_JOIN {
                    return Some(());
                }
            }
        }
        if let Some(prior) = solution {
            if !candidate
                .into_iter()
                .zip(prior)
                .zip(sides)
                .all(|((x, y), side)| same_parameter(side, x, y))
            {
                return None;
            }
        } else {
            solution = Some(candidate);
        }
        Some(())
    };
    for (i, side) in sides.into_iter().enumerate() {
        for t in side.range {
            let other = sides[1_usize.checked_sub(i)?];
            if let Some(q) = project(other, side.uv(t)?) {
                let mut candidate = [q, q];
                candidate[i] = t;
                collect(candidate)?;
            }
        }
    }
    for a_segment in a_samples.windows(2) {
        let da = delta(a_segment[0].1, a_segment[1].1);
        for b_segment in b_samples.windows(2) {
            let db = delta(b_segment[0].1, b_segment[1].1);
            let Some([s, t]) = line_intersection(delta(a_segment[0].1, b_segment[0].1), da, db)
            else {
                continue;
            };
            if !(0.0..=1.0).contains(&s) || !(0.0..=1.0).contains(&t) {
                continue;
            }
            let initial = [
                (a_segment[1].0 - a_segment[0].0).mul_add(s, a_segment[0].0),
                (b_segment[1].0 - b_segment[0].0).mul_add(t, b_segment[0].0),
            ];
            if let Some(candidate) = refine(sides, initial) {
                collect(candidate)?;
            }
        }
    }
    solution
}

fn line_intersection(offset: [f64; 2], a: [f64; 2], b: [f64; 2]) -> Option<[f64; 2]> {
    let cross = super::det(a, b);
    (cross.abs() > super::PARALLEL_SINE * a[0].hypot(a[1]) * b[0].hypot(b[1]))
        .then(|| [super::det(offset, b) / cross, super::det(offset, a) / cross])
}

fn refine(sides: [&Trim; 2], mut pair: [f64; 2]) -> Option<[f64; 2]> {
    let tangent = |side: &Trim, t: f64| {
        let [lo, hi] = side.range;
        let step = (hi - lo) * DERIVATIVE_FRACTION;
        let a = (t - step).max(lo);
        let b = (t + step).min(hi);
        let direction = delta(side.uv(a)?, side.uv(b)?);
        Some(direction.map(|d| d / (b - a)))
    };
    for _ in 0..CROSSING_STEPS {
        let offset = delta(sides[0].uv(pair[0])?, sides[1].uv(pair[1])?);
        if offset[0].hypot(offset[1]) <= super::UV_JOIN {
            return Some(pair);
        }
        let corrections = line_intersection(
            offset,
            tangent(sides[0], pair[0])?,
            tangent(sides[1], pair[1])?,
        )?;
        for ((t, shift), side) in pair.iter_mut().zip(corrections).zip(sides) {
            *t = (*t + shift).clamp(side.range[0], side.range[1]);
        }
    }
    None
}

const KNOWN_VERTEX_JOIN_MM: f64 = 0.0004;

pub(super) fn extended_join(
    sides: [&Trim; 2],
    ends: [[[f64; 2]; 2]; 2],
    stations: [Option<f64>; 2],
    world: impl Fn([f64; 2]) -> Option<Point3>,
) -> Option<[f64; 2]> {
    let mut solution: Option<[f64; 2]> = None;
    for (i, side) in sides.into_iter().enumerate() {
        if !side.pcurve.is_line() {
            continue;
        }
        let [a, b] = ends[i];
        let direction = delta(a, b);
        let length_squared = direction[0].mul_add(direction[0], direction[1] * direction[1]);
        if length_squared <= 0.0 {
            continue;
        }
        let other_index = 1_usize.checked_sub(i)?;
        let other = sides[other_index];
        for t in stations[other_index].into_iter().chain(other.range) {
            let offset = delta(a, other.uv(t)?);
            let q = side.range[0]
                + (side.range[1] - side.range[0])
                    * direction[0].mul_add(offset[0], direction[1] * offset[1])
                    / length_squared;
            if q >= side.range[0] && q <= side.range[1] {
                continue;
            }
            let mut pair = [t, t];
            pair[i] = q;
            if connected_in_world(sides, pair, &world, KNOWN_VERTEX_JOIN_MM).is_none() {
                continue;
            }
            if let Some(prior) = solution {
                if !(0..2).all(|i| same_parameter(sides[i], pair[i], prior[i])) {
                    return None;
                }
            } else {
                solution = Some(pair);
            }
        }
    }
    if solution.is_some() {
        return solution;
    }
    if sides[0].pcurve.is_line() && sides[1].pcurve.is_line() {
        let da = delta(ends[0][0], ends[0][1]);
        let db = delta(ends[1][0], ends[1][1]);
        if let Some([s, t]) = line_intersection(delta(ends[0][0], ends[1][0]), da, db) {
            let pair = [
                super::interval_parameter(sides[0].range, s),
                super::interval_parameter(sides[1].range, t),
            ];
            let p_int = world(sides[0].uv(pair[0])?)?;
            let within_shift =
                sides
                    .into_iter()
                    .zip(pair)
                    .zip(stations)
                    .all(|((side, param), station)| {
                        let clamped = param.clamp(side.range[0], side.range[1]);
                        let end_ok = side
                            .uv(clamped)
                            .and_then(&world)
                            .is_some_and(|p| p.distance(p_int) <= super::GAP_MM);
                        let station_ok = station.is_none_or(|st| {
                            side.uv(st)
                                .and_then(&world)
                                .is_some_and(|p| p.distance(p_int) <= super::GAP_MM)
                        });
                        end_ok && station_ok
                    });
            if within_shift {
                return connected_in_world(sides, pair, &world, KNOWN_VERTEX_JOIN_MM);
            }
        }
    }
    None
}

fn world_projection(
    trim: &Trim,
    vertex: Point3,
    world: &impl Fn([f64; 2]) -> Option<Point3>,
    tolerance: f64,
) -> Option<f64> {
    closest(trim, tolerance, |t| {
        Some(world(trim.uv(t)?)?.distance(vertex))
    })
}

fn connected_in_world(
    sides: [&Trim; 2],
    pair: [f64; 2],
    world: &impl Fn([f64; 2]) -> Option<Point3>,
    tolerance: f64,
) -> Option<[f64; 2]> {
    let a = sides[0].uv(pair[0])?;
    let b = sides[1].uv(pair[1])?;
    let origin = world(a)?;
    for fraction in [0.25, 0.5, 0.75, 1.0] {
        let uv =
            std::array::from_fn(|axis| super::interval_parameter([a[axis], b[axis]], fraction));
        if world(uv)?.distance(origin) > tolerance {
            return None;
        }
    }
    Some(pair)
}

pub(super) fn planar_station_join(
    sides: [&Trim; 2],
    endpoint_indices: [usize; 2],
    vertex: Point3,
    world: impl Fn([f64; 2]) -> Option<Point3>,
) -> Option<[f64; 2]> {
    let line = match sides.map(|side| side.pcurve.is_line()) {
        [true, false] => 0,
        [false, true] => 1,
        _ => return None,
    };
    let spline = 1_usize.checked_sub(line)?;
    let trim = sides[spline];
    let station = trim.primary_stations[endpoint_indices[spline]]?;
    if !(trim.range[0]..=trim.range[1]).contains(&station) {
        return None;
    }
    let anchor = world(trim.uv(station)?)?;
    if anchor.distance(vertex) > KNOWN_VERTEX_JOIN_MM {
        return None;
    }
    let projected = world_projection(sides[line], anchor, &world, super::GAP_MM)?;
    if world(sides[line].uv(projected)?)?.distance(vertex) > super::GAP_MM {
        return None;
    }
    let mut pair = [station; 2];
    pair[line] = projected;
    connected_in_world(sides, pair, &world, super::GAP_MM)
}

pub(super) fn mapped_endpoint_join(
    sides: [&Trim; 2],
    endpoints: [usize; 2],
    world: impl Fn([f64; 2]) -> Option<Point3>,
) -> Option<[f64; 2]> {
    let [a, b] = sides;
    let line = match sides.map(|side| side.pcurve.is_line()) {
        [true, false] => 0,
        [false, true] => 1,
        _ => return None,
    };
    let pair = [a.stations[endpoints[0]]?, b.stations[endpoints[1]]?];
    if sides[line].primary_stations[endpoints[line]] != Some(pair[line])
        || !sides.iter().zip(pair).all(|(side, station)| {
            side.mapped_range == Some(side.range)
                && (side.range[0]..=side.range[1]).contains(&station)
        })
    {
        return None;
    }
    connected_in_world(sides, pair, &world, super::GAP_MM)
}

pub(super) fn tensor_station_join(
    sides: [&Trim; 2],
    stations: [Option<f64>; 2],
    world: impl Fn([f64; 2]) -> Option<Point3>,
) -> Option<[f64; 2]> {
    let pair = [stations[0]?, stations[1]?];
    if !sides.iter().zip(pair).all(|(side, station)| {
        side.mapped_range.is_some_and(|range| {
            (range[0]..=range[1]).contains(&station)
                && (side.range[0]..=side.range[1]).contains(&station)
        })
    }) {
        return None;
    }
    connected_in_world(sides, pair, &world, super::GAP_MM)
}

const PAIRED_ENDPOINT_JOIN_MM: f64 = 0.002;

pub(super) fn primary_spline_join(
    sides: [&Trim; 2],
    endpoints: [usize; 2],
    world: impl Fn([f64; 2]) -> Option<Point3>,
) -> Option<[f64; 2]> {
    if !sides.iter().all(|side| !side.pcurve.is_line()) {
        return None;
    }
    let primary = match sides.map(|side| side.primary_stations) {
        [first, second] if first[endpoints[0]].is_some() && second[endpoints[1]].is_none() => 0,
        [first, second] if first[endpoints[0]].is_none() && second[endpoints[1]].is_some() => 1,
        _ => return None,
    };
    let other = 1_usize.checked_sub(primary)?;
    let indirect = sides[other].stations[endpoints[other]];
    if let Some(station) = indirect {
        let side = sides[other];
        if !side.range.contains(&station)
            || !side
                .mapped_range
                .is_some_and(|range| range.contains(&station))
        {
            return None;
        }
    }
    let anchor = sides[primary].primary_stations[endpoints[primary]]?;
    if !(sides[primary].range[0]..=sides[primary].range[1]).contains(&anchor) {
        return None;
    }
    let point = world(sides[primary].uv(anchor)?)?;
    let endpoints = sides[other]
        .range
        .into_iter()
        .filter(|&t| {
            indirect.is_none_or(|station| t == station)
                && sides[other]
                    .uv(t)
                    .and_then(&world)
                    .is_some_and(|other| point.distance(other) <= PAIRED_ENDPOINT_JOIN_MM)
        })
        .collect::<Vec<_>>();
    let projected = match endpoints.as_slice() {
        [endpoint] => *endpoint,
        [] if indirect.is_none() => {
            world_projection(sides[other], point, &world, PAIRED_ENDPOINT_JOIN_MM)?
        }
        _ => return None,
    };
    let mut pair = [anchor; 2];
    pair[other] = projected;
    let gap = point.distance(world(sides[other].uv(projected)?)?);
    (gap <= PAIRED_ENDPOINT_JOIN_MM).then_some(pair)
}

pub(super) fn known_vertex(
    sides: [&Trim; 2],
    vertex: Point3,
    world: impl Fn([f64; 2]) -> Option<Point3>,
    recover: bool,
) -> Option<[f64; 2]> {
    const WITNESSED_JOIN_MM: f64 = 0.00065;
    let project = |trim: &Trim| {
        let project = |trim: &Trim| world_projection(trim, vertex, &world, WITNESSED_JOIN_MM);
        project(trim).or_else(|| {
            if !recover {
                return None;
            }
            for range in [trim.mapped_range, trim.spline_range].into_iter().flatten() {
                if range != trim.range {
                    let mut extended = trim.clone();
                    extended.range = range;
                    if let Some(parameter) = project(&extended) {
                        return Some(parameter);
                    }
                }
            }
            None
        })
    };
    let pair = [project(sides[0])?, project(sides[1])?];
    let continuity = if recover {
        super::GAP_MM
    } else {
        WITNESSED_JOIN_MM
    };
    connected_in_world(sides, pair, &world, continuity)
}

pub(super) fn world_join(
    sides: [&Trim; 2],
    stations: [Option<f64>; 2],
    world: impl Fn([f64; 2]) -> Option<Point3>,
    bounded_ranges: bool,
) -> Option<[f64; 2]> {
    world_join_with_tolerance(
        sides,
        stations,
        &world,
        KNOWN_VERTEX_JOIN_MM,
        bounded_ranges,
    )
}

fn world_join_with_tolerance(
    sides: [&Trim; 2],
    stations: [Option<f64>; 2],
    world: &impl Fn([f64; 2]) -> Option<Point3>,
    tolerance: f64,
    bounded_ranges: bool,
) -> Option<[f64; 2]> {
    let [a, b] = sides;
    let pair = match stations {
        [Some(s), Some(t)] => [s, t],
        [Some(s), None] => [s, world_projection(b, world(a.uv(s)?)?, world, tolerance)?],
        [None, Some(t)] => [world_projection(a, world(b.uv(t)?)?, world, tolerance)?, t],
        [None, None] => {
            let mut candidate: Option<[f64; 2]> = None;
            for (i, side) in sides.iter().enumerate() {
                for t in side.range {
                    let other = sides[1_usize.checked_sub(i)?];
                    let Some(point) = side.uv(t).and_then(world) else {
                        continue;
                    };
                    let Some(q) = world_projection(other, point, world, tolerance) else {
                        continue;
                    };
                    let mut pair = [q, q];
                    pair[i] = t;
                    if connected_in_world(sides, pair, world, tolerance).is_none() {
                        continue;
                    }
                    if let Some(prior) = candidate {
                        if !sides.iter().enumerate().all(|(i, side)| {
                            same_parameter(side, pair[i], prior[i])
                                || (bounded_ranges
                                    && sides
                                        .iter()
                                        .all(|side| side.mapped_range == Some(side.range))
                                    && side
                                        .uv(pair[i])
                                        .and_then(world)
                                        .zip(side.uv(prior[i]).and_then(world))
                                        .is_some_and(|(a, b)| a.distance(b) <= tolerance))
                        }) {
                            return None;
                        }
                    } else {
                        candidate = Some(pair);
                    }
                }
            }
            candidate?
        }
    };
    connected_in_world(sides, pair, world, tolerance)
}

pub(super) fn extended_splines(
    sides: [&Trim; 2],
    stations: [Option<f64>; 2],
    world: impl Fn([f64; 2]) -> Option<Point3>,
) -> Option<[f64; 2]> {
    const FITTED_JOIN_MM: f64 = 0.00095;
    let mut solution = None;
    for (i, side) in sides.into_iter().enumerate() {
        let other = 1_usize.checked_sub(i)?;
        if side.mapped_range == Some(side.range) && sides[other].spline_range.is_some() {
            continue;
        }
        let Some(range) = side.spline_range.filter(|range| *range != side.range) else {
            continue;
        };
        let mut extended = side.clone();
        extended.range = range;
        let mut pair = sides;
        pair[i] = &extended;
        let candidate = crossing(pair, stations)
            .or_else(|| crossing(pair, [None; 2]))
            .or_else(|| {
                world_join_with_tolerance(pair, stations, &world, KNOWN_VERTEX_JOIN_MM, false)
            })
            .or_else(|| {
                world_join_with_tolerance(pair, [None; 2], &world, KNOWN_VERTEX_JOIN_MM, false)
            });
        if let Some(candidate) = candidate {
            if let Some(prior) = solution {
                let agree = sides.into_iter().zip(candidate).zip(prior).all(
                    |((side, candidate), prior)| {
                        side.uv(candidate)
                            .zip(side.uv(prior))
                            .is_some_and(|(a, b)| distance(a, b) <= ANCHORED_UV_JOIN)
                    },
                );
                if !agree {
                    return None;
                }
            } else {
                solution = Some(candidate);
            }
        }
    }
    solution
        .or_else(|| world_join_with_tolerance(sides, stations, &world, FITTED_JOIN_MM, false))
        .or_else(|| world_join_with_tolerance(sides, [None; 2], &world, FITTED_JOIN_MM, false))
}

/// Recover a planar split at a stored station. If both lines stop
/// short, require a unique pair of ends with a common point within `GAP_MM`.
pub(super) fn planar_split(
    sides: [&Trim; 2],
    stations: [Option<f64>; 2],
    world: impl Fn([f64; 2]) -> Option<Point3>,
) -> Option<[f64; 2]> {
    for (i, other) in [(1, 0), (0, 1)] {
        let Some(t) = stations[i] else {
            continue;
        };
        let Some(pt) = sides[i].uv(t).and_then(&world) else {
            continue;
        };
        if let Some(q) = world_projection(sides[other], pt, &world, super::GAP_MM) {
            let mut pair = [t; 2];
            pair[other] = q;
            return Some(pair);
        }
    }
    if !sides.iter().all(|s| s.pcurve.is_line()) {
        return None;
    }
    let mut pair = None;
    for a in sides[0].range {
        for b in sides[1].range {
            if world(sides[0].uv(a)?)?.distance(world(sides[1].uv(b)?)?) <= 2. * super::GAP_MM
                && pair.replace([a, b]).is_some()
            {
                return None;
            }
        }
    }
    pair
}

pub(super) fn paired_station_join(
    sides: [&Trim; 2],
    stations: [Option<f64>; 2],
    world: impl Fn([f64; 2]) -> Option<Point3>,
) -> Option<[f64; 2]> {
    if stations == [None; 2]
        || sides
            .iter()
            .zip(stations)
            .any(|(side, t)| t.is_some_and(|u| !(side.range[0]..=side.range[1]).contains(&u)))
    {
        return None;
    }
    world_join_with_tolerance(sides, stations, &world, 2.0 * super::GAP_MM, false)
}
