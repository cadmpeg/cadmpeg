// SPDX-License-Identifier: Apache-2.0
//! The closed loops of a sketch profile.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::math::planar::{orientation, segments_intersect};
use cadmpeg_ir::math::Point2;

use super::{refuse, Curve};

/// Ends this near to each other are one point. `FreeCAD` joins edges to a wire
/// within the same distance.
const SAME_POINT_MM: f64 = 1.0e-7;
/// Greatest angle of a chord that stands for a part of an arc.
const CHORD_ANGLE: f64 = 0.1;

/// The points of the profile, each with one position.
#[derive(Default)]
struct Points {
    cells: BTreeMap<[i64; 2], Vec<usize>>,
    list: Vec<Point2>,
}

impl Points {
    fn index(&mut self, point: Point2) -> usize {
        // A cell is wider than the distance, so that a near point is in this
        // cell or in one beside it.
        #[allow(clippy::cast_possible_truncation)]
        let cell = [point.u, point.v].map(|x| (x / (4.0 * SAME_POINT_MM)).floor() as i64);
        for u in -1..=1 {
            for v in -1..=1 {
                let beside = [cell[0].saturating_add(u), cell[1].saturating_add(v)];
                let found = self.cells.get(&beside).and_then(|cell| {
                    cell.iter().copied().find(|&at| {
                        let known = self.list[at];
                        (known.u - point.u).hypot(known.v - point.v) <= SAME_POINT_MM
                    })
                });
                if let Some(at) = found {
                    return at;
                }
            }
        }
        let at = self.list.len();
        self.list.push(point);
        self.cells.entry(cell).or_default().push(at);
        at
    }
}

/// The count of the loops of a profile.
#[derive(Clone, Copy, Debug)]
pub(in super::super) struct Loops {
    pub(in super::super) total: usize,
    /// The loops that are inside no other one. Each bounds a separate area.
    pub(in super::super) outer: usize,
}

/// A chord of the profile.
struct Chord {
    a: Point2,
    b: Point2,
    chain: usize,
}

/// The points of an arc, with its ends.
fn arc_points(center: Point2, radius: f64, start: f64, end: f64) -> Vec<Point2> {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let count = ((end - start) / CHORD_ANGLE).ceil().clamp(2.0, 64.0) as u32;
    (0..=count)
        .map(|k| {
            let (sin, cos) = (start + (end - start) * f64::from(k) / f64::from(count)).sin_cos();
            Point2::new(center.u + radius * cos, center.v + radius * sin)
        })
        .collect()
}

/// The closed loops of a profile. A loop inside another one is a hole in it.
///
/// # Errors
///
/// Refuses a profile with an open, branching or crossing loop, and one with a
/// loop inside a hole.
pub(super) fn loops(geometry: &[Curve]) -> Result<Loops, CodecError> {
    let mut points = Points::default();
    // Each curve as a chain of points.
    let mut chains: Vec<Vec<Point2>> = Vec::new();
    let mut ends: Vec<Option<[usize; 2]>> = Vec::new();
    for curve in geometry {
        let (chain, closed) = match curve {
            Curve::Circle {
                center,
                radius,
                construction: false,
            } => {
                let mut chain = arc_points(center.get(), *radius, 0.0, std::f64::consts::TAU);
                if let Some(first) = chain.first().copied() {
                    chain.pop();
                    chain.push(first);
                }
                (chain, true)
            }
            Curve::Arc {
                center,
                radius,
                start,
                end,
                construction: false,
            } => (arc_points(center.get(), *radius, *start, *end), false),
            Curve::Line {
                start,
                end,
                construction: false,
            } => (vec![start.get(), end.get()], false),
            _ => continue,
        };
        let mut chain = chain;
        let last = chain.len() - 1;
        let pair = if closed {
            None
        } else {
            let pair = [points.index(chain[0]), points.index(chain[last])];
            if pair[0] == pair[1] {
                return Err(refuse("zero-length profile curve"));
            }
            chain[0] = points.list[pair[0]];
            chain[last] = points.list[pair[1]];
            Some(pair)
        };
        chains.push(chain);
        ends.push(pair);
    }
    if chains.is_empty() {
        return Err(refuse("profile has no curve"));
    }
    let polygons = polygons(&chains, &ends, points.list.len())?;
    check_crossings(&chains)?;
    Ok(Loops {
        total: polygons.len(),
        outer: outer(&polygons)?,
    })
}

/// The polygon of each closed loop.
fn polygons(
    chains: &[Vec<Point2>],
    ends: &[Option<[usize; 2]>],
    point_count: usize,
) -> Result<Vec<Vec<Point2>>, CodecError> {
    let mut at_point = vec![Vec::new(); point_count];
    for (curve, pair) in ends.iter().enumerate() {
        for &point in pair.iter().flatten() {
            at_point[point].push(curve);
        }
    }
    if at_point.iter().any(|curves| curves.len() != 2) {
        return Err(refuse("open or branching profile"));
    }
    let mut taken = vec![false; chains.len()];
    let mut loops = Vec::new();
    for first in 0..chains.len() {
        if taken[first] {
            continue;
        }
        taken[first] = true;
        let mut polygon = chains[first].clone();
        polygon.pop();
        if let Some([start, mut at]) = ends[first] {
            let mut curve = first;
            while at != start {
                let [one, two] = at_point[at][..] else {
                    return Err(refuse("open or branching profile"));
                };
                curve = if one == curve { two } else { one };
                let Some([from, to]) = ends[curve].filter(|_| !taken[curve]) else {
                    return Err(refuse("open or branching profile"));
                };
                taken[curve] = true;
                let chain = &chains[curve];
                if from == at {
                    polygon.extend(&chain[..chain.len() - 1]);
                    at = to;
                } else {
                    polygon.extend(chain[1..].iter().rev());
                    at = from;
                }
            }
        }
        if polygon.len() < 3 {
            return Err(refuse("a profile loop has no area"));
        }
        loops.push(polygon);
    }
    Ok(loops)
}

fn check_crossings(chains: &[Vec<Point2>]) -> Result<(), CodecError> {
    let mut chords: Vec<Chord> = Vec::new();
    for (chain, points) in chains.iter().enumerate() {
        for pair in points.windows(2) {
            let (a, b) = if pair[0].u <= pair[1].u {
                (pair[0], pair[1])
            } else {
                (pair[1], pair[0])
            };
            chords.push(Chord { a, b, chain });
        }
    }
    chords.sort_by(|one, two| one.a.u.total_cmp(&two.a.u));
    for (at, one) in chords.iter().enumerate() {
        for two in &chords[at + 1..] {
            if two.a.u > one.b.u {
                break;
            }
            let (a, b, c, d) = (one.a, one.b, two.a, two.b);
            let common = if a == c {
                Some((a, b, d))
            } else if a == d {
                Some((a, b, c))
            } else if b == c {
                Some((b, a, d))
            } else if b == d {
                Some((b, a, c))
            } else {
                None
            };
            if let Some((shared, p, q)) = common {
                if one.chain != two.chain
                    && orientation(shared, p, q) == Some(Ordering::Equal)
                    && (shared.u < p.u.min(q.u)
                        || shared.u > p.u.max(q.u)
                        || shared.v < p.v.min(q.v)
                        || shared.v > p.v.max(q.v))
                {
                    return Err(refuse("overlapping profile edges"));
                }
            } else if segments_intersect(a, b, c, d, 0.0) {
                return Err(refuse("self-intersecting profile"));
            }
        }
    }
    Ok(())
}

/// The count of loops that are inside no other loop.
fn outer(loops: &[Vec<Point2>]) -> Result<usize, CodecError> {
    let mut outer = 0;
    for (at, polygon) in loops.iter().enumerate() {
        let depth = loops
            .iter()
            .enumerate()
            .filter(|&(other, around)| other != at && holds(around, polygon[0]))
            .count();
        match depth {
            0 => outer += 1,
            1 => (),
            _ => return Err(refuse("a profile loop is inside a hole")),
        }
    }
    Ok(outer)
}

fn holds(polygon: &[Point2], point: Point2) -> bool {
    let mut inside = false;
    let mut before = polygon[polygon.len() - 1];
    for &at in polygon {
        if (at.v > point.v) != (before.v > point.v)
            && point.u < before.u + (point.v - before.v) * (at.u - before.u) / (at.v - before.v)
        {
            inside = !inside;
        }
        before = at;
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_test_support::design::point;

    #[test]
    fn one_connected_cycle_must_also_be_simple() {
        let polygon = |points: &[(f64, f64)]| {
            points
                .iter()
                .enumerate()
                .map(|(index, &(u, v))| {
                    let (x, y) = points[(index + 1) % points.len()];
                    Curve::Line {
                        start: point(u, v),
                        end: point(x, y),
                        construction: false,
                    }
                })
                .collect::<Vec<_>>()
        };
        let mut rectangle = polygon(&[(0., 0.), (3., 0.), (3., 2.), (0., 2.)]);
        rectangle.swap(0, 2);
        loops(&rectangle).unwrap();
        let bowtie = loops(&polygon(&[(0., 0.), (3., 2.), (3., 0.), (0., 2.)]))
            .expect_err("self-intersecting bowtie must be refused");
        assert!(
            matches!(&bowtie, CodecError::NotImplemented(reason) if reason.contains("self-intersecting profile")),
            "{bowtie}"
        );
        // Vertex (1, 0) also touches the non-adjacent bottom edge, which is checked before the
        // shared-endpoint collinear overlap check.
        let overlap = loops(&polygon(&[(0., 0.), (3., 0.), (1., 0.), (0., 2.)]))
            .expect_err("overlapping collinear edges must be refused");
        assert!(
            matches!(&overlap, CodecError::NotImplemented(reason) if reason.contains("self-intersecting profile")),
            "{overlap}"
        );
        assert_eq!(loops(&rectangle).unwrap().outer, 1);
        rectangle.extend(polygon(&[(1., 0.5), (2., 0.5), (2., 1.)]));
        assert_eq!(loops(&rectangle).unwrap().outer, 1, "a hole is no area");
        let mut nested = rectangle.clone();
        nested.extend(polygon(&[(1.5, 0.6), (1.9, 0.6), (1.9, 0.8)]));
        assert!(loops(&nested).is_err(), "a loop inside a hole");
        rectangle.extend(polygon(&[(5., 0.), (6., 0.), (6., 1.)]));
        assert_eq!(loops(&rectangle).unwrap().outer, 2);
        rectangle.pop();
        assert!(loops(&rectangle).is_err(), "an open loop");
    }

    #[test]
    fn arcs_close_a_loop_with_lines() {
        let line = |a: (f64, f64), b: (f64, f64)| Curve::Line {
            start: point(a.0, a.1),
            end: point(b.0, b.1),
            construction: false,
        };
        let arc = |u: f64, radius: f64, start: f64| Curve::Arc {
            center: point(u, 0.0),
            radius,
            start,
            end: start + std::f64::consts::PI,
            construction: false,
        };
        let slot = |radius: f64| {
            vec![
                line((0.0, -1.0), (4.0, -1.0)),
                arc(4.0, radius, -std::f64::consts::FRAC_PI_2),
                line((4.0, 1.0), (0.0, 1.0)),
                arc(0.0, radius, std::f64::consts::FRAC_PI_2),
            ]
        };
        assert_eq!(loops(&slot(1.0)).unwrap().outer, 1);
        assert!(loops(&slot(1.001)).is_err(), "the arcs miss the lines");
        let mut crossed = slot(1.0);
        crossed.push(Curve::Circle {
            center: point(5.0, 0.0),
            radius: 0.5,
            construction: false,
        });
        assert!(loops(&crossed).is_err(), "a circle crosses an arc");
    }
}
