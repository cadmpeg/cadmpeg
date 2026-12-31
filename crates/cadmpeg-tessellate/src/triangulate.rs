// SPDX-License-Identifier: Apache-2.0
//! Triangulation of a polygon with holes by ear clipping.
//!
//! Each hole is joined to the outer ring by a bridge to a visible vertex, so
//! the region becomes one ring that repeats the bridge ends. Ears are then
//! clipped until three vertices remain.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::math::Point3;

use crate::plane::{cross, cross2, signed_area, sub, Uv};
use crate::refusal::Refusal;

mod monotone;

/// Share of the area of a polygon that its triangles may cover twice, for the
/// rounding of collinear vertices.
const OVERLAP_SHARE: f64 = 1e-9;

pub(crate) struct Rings<'a> {
    pub(crate) points: &'a [Uv],
    pub(crate) outer: Vec<usize>,
    pub(crate) holes: Vec<Vec<usize>>,
}

fn ring_area(points: &[Uv], ring: &[usize]) -> f64 {
    signed_area(&ring.iter().map(|at| points[*at]).collect::<Vec<_>>())
}

fn segments_cross(a: Uv, b: Uv, c: Uv, d: Uv) -> bool {
    if (0..2).any(|i| a[i].max(b[i]) < c[i].min(d[i]) || c[i].max(d[i]) < a[i].min(b[i])) {
        return false;
    }
    let d1 = cross2(a, b, c);
    let d2 = cross2(a, b, d);
    let d3 = cross2(c, d, a);
    let d4 = cross2(c, d, b);
    ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0))
        && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
}

fn on_segment(a: Uv, b: Uv, p: Uv) -> bool {
    if p == a || p == b || cross2(a, b, p) != 0.0 {
        return false;
    }
    let along = (p[0] - a[0]) * (b[0] - a[0]) + (p[1] - a[1]) * (b[1] - a[1]);
    let length = (b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2);
    along > 0.0 && along < length
}

fn next_idx(at: usize, len: usize) -> usize {
    if let Some(next) = at.checked_add(1) {
        if next < len {
            next
        } else {
            0
        }
    } else {
        0
    }
}

fn prev_idx(at: usize, len: usize) -> usize {
    match (at.checked_sub(1), len.checked_sub(1)) {
        (Some(prev), _) | (None, Some(prev)) => prev,
        (None, None) => 0,
    }
}

fn visible(points: &[Uv], from: usize, to: usize, rings: &[&[usize]]) -> bool {
    let (a, b) = (points[from], points[to]);
    for ring in rings {
        for at in 0..ring.len() {
            let (c, d) = (ring[at], ring[next_idx(at, ring.len())]);
            if on_segment(a, b, points[c]) {
                return false;
            }
            if [c, d].contains(&from) || [c, d].contains(&to) {
                continue;
            }
            if segments_cross(a, b, points[c], points[d]) {
                return false;
            }
        }
    }
    true
}

/// Whether `point` lies in the wedge at `at` that turns counterclockwise
/// from the ray toward `next` to the ray toward `previous`: the interior of
/// a counterclockwise ring at that vertex.
fn in_wedge(at: Uv, next: Uv, previous: Uv, point: Uv) -> bool {
    let convex = cross2(at, next, previous) >= 0.0;
    let after_next = cross2(at, next, point) > 0.0;
    let before_previous = cross2(at, point, previous) > 0.0;
    if convex {
        after_next && before_previous
    } else {
        after_next || before_previous
    }
}

/// The one ring that joins each hole to `outer` by a bridge to a visible
/// vertex, as indices into `points`. The ring repeats both ends of each
/// bridge, so a triangulation of it covers the outline without the holes.
///
/// `outer` runs counterclockwise and each hole clockwise. A hole with no
/// vertex is passed over.
///
/// # Errors
///
/// Refuses a hole that no vertex of the ring can see.
///
/// # Panics
///
/// Panics on an index past `points`.
pub fn bridge_holes(
    points: &[[f64; 2]],
    mut outer: Vec<usize>,
    holes: Vec<Vec<usize>>,
) -> Result<Vec<usize>, Refusal> {
    let rightmost = |ring: &[usize]| -> usize {
        ring.iter()
            .enumerate()
            .max_by(|a, b| {
                points[*a.1][0]
                    .total_cmp(&points[*b.1][0])
                    .then(a.1.cmp(b.1))
            })
            .map_or(0, |(position, _)| position)
    };
    let mut holes: Vec<_> = holes
        .into_iter()
        .filter(|ring| !ring.is_empty())
        .map(|ring| {
            let at = rightmost(&ring);
            (ring, at)
        })
        .collect();
    holes.sort_by(|&(ref a, i), &(ref b, j)| {
        points[b[j]][0]
            .total_cmp(&points[a[i]][0])
            .then(a[0].cmp(&b[0]))
    });
    for at in 0..holes.len() {
        let (ref hole, from_position) = holes[at];
        let from = hole[from_position];
        let mut candidates: Vec<usize> = (0..outer.len()).collect();
        candidates.sort_by(|a, b| {
            let gap = |position: &usize| {
                let p = points[outer[*position]];
                let q = points[from];
                (p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)
            };
            gap(a).total_cmp(&gap(b)).then(a.cmp(b))
        });
        let cap = holes[at..]
            .len()
            .checked_add(1)
            .ok_or_else(|| Refusal::new("too many rings"))?;
        let mut rings = Vec::with_capacity(cap);
        rings.push(outer.as_slice());
        rings.extend(holes[at..].iter().map(|(ring, _)| ring.as_slice()));
        let target = candidates
            .into_iter()
            .find(|position| visible(points, from, outer[*position], &rings))
            .ok_or_else(|| Refusal::new("an inner loop has no bridge to the outer loop"))?;
        let target = (0..outer.len())
            .filter(|position| outer[*position] == outer[target])
            .find(|position| {
                let count = outer.len();
                let at = points[outer[*position]];
                let next = points[outer[next_idx(*position, count)]];
                let previous = points[outer[prev_idx(*position, count)]];
                in_wedge(at, next, previous, points[from])
            })
            .unwrap_or(target);
        let mut joined = outer[..=target].to_vec();
        joined.extend(hole[from_position..].iter().copied());
        joined.extend(hole[..=from_position].iter().copied());
        joined.extend(outer[target..].iter().copied());
        outer = joined;
    }
    Ok(outer)
}

fn inside(points: &[Uv], a: usize, b: usize, c: usize, p: usize) -> bool {
    let (pa, pb, pc, pp) = (points[a], points[b], points[c], points[p]);
    if (0..2).any(|i| pp[i] < pa[i].min(pb[i]).min(pc[i]) || pp[i] > pa[i].max(pb[i]).max(pc[i]))
        || pp == pa
        || pp == pb
        || pp == pc
    {
        return false;
    }
    cross2(pa, pb, pp) >= 0.0 && cross2(pb, pc, pp) >= 0.0 && cross2(pc, pa, pp) >= 0.0
}

fn simple(points: &[Uv], ring: &[usize]) -> bool {
    let mut segments: Vec<_> = (0..ring.len())
        .map(|i| {
            let (a, b) = (points[ring[i]], points[ring[next_idx(i, ring.len())]]);
            (a[0].min(b[0]), a[0].max(b[0]), a, b)
        })
        .collect();
    segments.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    for (i, &(_, high, a, b)) in segments.iter().enumerate() {
        let Some(rest) = i.checked_add(1).and_then(|start| segments.get(start..)) else {
            continue;
        };
        for &(low, _, c, d) in rest {
            if low > high {
                break;
            }
            if a == c || segments_cross(a, b, c, d) || on_segment(a, b, c) || on_segment(c, d, a) {
                return false;
            }
        }
    }
    true
}

/// The counterclockwise triangles of a region.
pub(crate) fn triangulate(rings: Rings<'_>) -> Result<Vec<[usize; 3]>, Refusal> {
    let points = rings.points;
    let mut outer = rings.outer;
    if ring_area(points, &outer) < 0.0 {
        outer.reverse();
    }
    let holes: Vec<Vec<usize>> = rings
        .holes
        .into_iter()
        .filter(|hole| hole.len() >= 3)
        .map(|mut hole| {
            if ring_area(points, &hole) > 0.0 {
                hole.reverse();
            }
            hole
        })
        .collect();
    let mut ring = bridge_holes(points, outer, holes)?;
    ring.dedup_by(|a, b| points[*a] == points[*b]);
    while ring.len() > 3
        && ring
            .last()
            .is_some_and(|&last| points[ring[0]] == points[last])
    {
        ring.pop();
    }
    let mut triangles = clip(points, &ring);
    triangles.retain(|[a, b, c]| cross2(points[*a], points[*b], points[*c]) > 0.0);
    Ok(triangles)
}

/// Appends to `out` the `n - 2` triangles of the polygon `ring` of `n`
/// vertices as ring positions, each in the direction of the ring. Every side of
/// the ring is a side of one triangle, so a vertex that repeats the one before
/// it gives a triangle with no area. The result is whether the triangles cover
/// the inside of the ring and no more.
///
/// The ring is seen along the axis nearest its normal. A ring that is a fan
/// about its first vertex there gives that fan, and another ring gives the ears
/// that are clipped from it. A ring that encloses no area gives the fan.
///
/// The work of ear clipping grows with the square of the vertex count, so a
/// simple ring of more than `limit` vertices that is no fan is triangulated by
/// y-monotone decomposition. A ring that crosses itself gives the fan and
/// returns `false`.
pub fn polygon(ring: &[Point3], limit: usize, out: &mut Vec<[usize; 3]>) -> bool {
    let (Some(first), Some(last)) = (ring.first(), ring.len().checked_sub(1)) else {
        return true;
    };
    let fan = (1..last).filter_map(|at| Some([0, at, at.checked_add(1)?]));
    let mut normal = [0.0; 3];
    for [_, b, c] in fan.clone() {
        let turn = cross(sub(ring[b], *first), sub(ring[c], *first));
        for (sum, part) in normal.iter_mut().zip([turn.x, turn.y, turn.z]) {
            *sum += part;
        }
    }
    let axis = (0..3).fold(0, |best, axis| {
        if normal[axis].abs() > normal[best].abs() {
            axis
        } else {
            best
        }
    });
    let flat = |point: &Point3| -> Uv {
        let at = [point.x, point.y, point.z];
        let uv = match axis {
            0 => [at[1], at[2]],
            1 => [at[2], at[0]],
            _ => [at[0], at[1]],
        };
        if normal[axis] < 0.0 {
            [uv[1], uv[0]]
        } else {
            uv
        }
    };
    let origin = flat(first);
    let is_fan = |[_, b, c]: [usize; 3]| cross2(origin, flat(&ring[b]), flat(&ring[c])) >= 0.0;
    let covered = normal[axis] == 0.0 || fan.clone().all(is_fan);
    if covered {
        out.extend(fan);
        return true;
    }
    let points: Vec<Uv> = ring.iter().map(flat).collect();
    let count = points.len();
    let kept: Vec<usize> = (0..count)
        .filter(|at| points[*at] != points[prev_idx(*at, count)])
        .collect();
    let mut triangles = if ring.len() > limit {
        if !simple(&points, &kept) {
            out.extend(fan);
            return false;
        }
        let Some(triangles) = monotone::triangulate_simple(&points, &kept) else {
            out.extend(fan);
            return false;
        };
        triangles
    } else {
        clip(&points, &kept)
    };
    let reversed: f64 = triangles
        .iter()
        .map(|[a, b, c]| cross2(points[*a], points[*b], points[*c]).min(0.0))
        .sum();
    for (at, start) in kept.iter().enumerate() {
        let end = kept[next_idx(at, kept.len())];
        let mut previous = *start;
        let mut copy = next_idx(*start, count);
        while copy != end {
            triangles.push([previous, copy, end]);
            (previous, copy) = (copy, next_idx(copy, count));
        }
    }
    out.extend(triangles);
    -reversed <= OVERLAP_SHARE * normal[axis].abs()
}

fn clip(points: &[Uv], ring: &[usize]) -> Vec<[usize; 3]> {
    let size = ring.len();
    let Some(tri_cap) = size.checked_sub(2) else {
        return Vec::new();
    };
    let simple = simple(points, ring);
    let mut prev: Vec<_> = (0..size).map(|i| prev_idx(i, size)).collect();
    let mut next: Vec<_> = (0..size).map(|i| next_idx(i, size)).collect();
    let mut reflex = Vec::new();
    let mut slot = vec![None; ring.len()];
    let turn =
        |i: usize, j: usize, k: usize| cross2(points[ring[i]], points[ring[j]], points[ring[k]]);
    let mut update = |i: usize, before: usize, after: usize, list: &mut Vec<usize>| {
        let include = !simple || turn(before, i, after) <= 0.0;
        if let Some(at) = slot[i] {
            if !include || before == i {
                list.swap_remove(at);
                if at < list.len() {
                    slot[list[at]] = Some(at);
                }
                slot[i] = None;
            }
        } else if include && before != i {
            slot[i] = Some(list.len());
            list.push(i);
        }
    };
    for i in 0..size {
        update(i, prev[i], next[i], &mut reflex);
    }
    let mut triangles = Vec::with_capacity(tri_cap);
    let mut head = 0;
    let mut blocked = vec![None; ring.len()];
    for count in (4..=size).rev() {
        let mut best = (head, 0.0);
        let mut i = head;
        for _ in 0..count {
            let (before, after) = (prev[i], next[i]);
            let area = turn(before, i, after);
            if area > 0.0 {
                if area > best.1 {
                    best = (i, area);
                }
                let [a, b, c] = [ring[before], ring[i], ring[after]];
                if blocked[i].is_none_or(|(j, end)| next[j] != end) {
                    blocked[i] = reflex
                        .iter()
                        .copied()
                        .find(|&j| inside(points, a, b, c, ring[j]))
                        .map(|j| (j, next[j]));
                    if !simple && blocked[i].is_none() {
                        blocked[i] = reflex
                            .iter()
                            .copied()
                            .find(|&j| {
                                segments_cross(
                                    points[a],
                                    points[c],
                                    points[ring[j]],
                                    points[ring[next[j]]],
                                )
                            })
                            .map(|j| (j, next[j]));
                    }
                }
                if blocked[i].is_none() {
                    best = (i, area);
                    break;
                }
            }
            i = next[i];
        }
        let (i, _) = best;
        let (before, after) = (prev[i], next[i]);
        triangles.push([ring[before], ring[i], ring[after]]);
        if i == head {
            head = after;
        }
        next[before] = after;
        prev[after] = before;
        next[i] = i;
        update(i, i, i, &mut reflex);
        for j in [before, after] {
            blocked[j] = None;
            update(j, prev[j], next[j], &mut reflex);
        }
    }
    triangles.push([ring[head], ring[next[head]], ring[prev[head]]]);
    triangles
}

#[cfg(test)]
mod tests;
