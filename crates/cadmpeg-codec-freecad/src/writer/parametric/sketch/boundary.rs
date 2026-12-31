// SPDX-License-Identifier: Apache-2.0
//! The closed loops of a sketch profile.

use std::cmp::Ordering;

use cadmpeg_core::CodecError;
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::{orientation, segments_intersect};

use super::{refuse, Curve};

/// Greatest angle of a chord that stands for a part of an arc.
const CHORD_ANGLE: f64 = 0.1;
/// The count of chords of a full turn.
const MOST_CHORDS: u32 = 64;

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

/// The point at an angle of a circle.
pub(super) fn on_circle(center: Point2, radius: f64, angle: f64) -> Point2 {
    let (sin, cos) = angle.sin_cos();
    Point2::new(center.u + radius * cos, center.v + radius * sin)
}

/// The points of an arc, with its ends.
fn arc_points(center: Point2, radius: f64, start: f64, end: f64) -> Vec<Point2> {
    let count = (2..MOST_CHORDS)
        .find(|&count| f64::from(count) * CHORD_ANGLE >= end - start)
        .unwrap_or(MOST_CHORDS);
    (0..=count)
        .map(|k| {
            let angle = start + (end - start) * f64::from(k) / f64::from(count);
            on_circle(center, radius, angle)
        })
        .collect()
}

/// The closed loops of a profile. A loop inside another one is a hole in it.
///
/// # Errors
///
/// Refuses a profile with an open, branching or crossing loop, and one with a
/// loop inside a hole.
pub(super) fn loops(geometry: &[Curve], tolerance: f64) -> Result<Loops, CodecError> {
    // Each curve as a chain of points, and whether it is closed.
    let mut chains: Vec<Vec<Point2>> = Vec::new();
    let mut closed: Vec<bool> = Vec::new();
    for curve in geometry {
        let (chain, whole) = match curve {
            Curve::Circle {
                center,
                radius,
                construction: false,
            } => (
                arc_points(center.get(), *radius, 0.0, std::f64::consts::TAU),
                true,
            ),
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
        chains.push(chain);
        closed.push(whole);
    }
    let tips: Vec<Point2> = chains
        .iter()
        .flat_map(|chain| [chain[0], chain[chain.len() - 1]])
        .collect();
    let points = tips;
    let point_of = PointGrid::<_, 2>::of(tolerance, points.iter().copied()).joints();
    let mut ends: Vec<Option<[usize; 2]>> = Vec::new();
    for (index, chain) in chains.iter_mut().enumerate() {
        let pair = [point_of[2 * index], point_of[2 * index + 1]];
        let last = chain.len() - 1;
        chain[0] = points[pair[0]];
        chain[last] = points[pair[1]];
        if closed[index] {
            ends.push(None);
        } else if pair[0] == pair[1] {
            return Err(refuse("zero-length profile curve"));
        } else {
            ends.push(Some(pair));
        }
    }
    if chains.is_empty() {
        return Err(refuse("profile has no curve"));
    }
    let polygons = polygons(&chains, &ends, &points)?;
    check_crossings(&chains, tolerance)?;
    Ok(Loops {
        total: polygons.len(),
        outer: outer(&polygons)?,
    })
}

/// The polygon of each closed loop.
fn polygons(
    chains: &[Vec<Point2>],
    ends: &[Option<[usize; 2]>],
    points: &[Point2],
) -> Result<Vec<Vec<Point2>>, CodecError> {
    let mut at_point: Vec<Vec<usize>> = points.iter().map(|_| Vec::new()).collect();
    for (curve, pair) in ends.iter().enumerate() {
        for &point in pair.iter().flatten() {
            at_point[point].push(curve);
        }
    }
    if at_point
        .iter()
        .any(|curves| curves.len() != 2 && !curves.is_empty())
    {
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

fn check_crossings(chains: &[Vec<Point2>], tolerance: f64) -> Result<(), CodecError> {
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
            if two.a.u > one.b.u + tolerance {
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
            } else if segments_intersect(a, b, c, d, tolerance) {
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

    const LINEAR_TOLERANCE: f64 = 1.0e-6;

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
        loops(&rectangle, LINEAR_TOLERANCE).unwrap();
        let bowtie = loops(
            &polygon(&[(0., 0.), (3., 2.), (3., 0.), (0., 2.)]),
            LINEAR_TOLERANCE,
        )
        .expect_err("self-intersecting bowtie must be refused");
        assert!(
            matches!(&bowtie, CodecError::NotImplemented(reason) if reason.contains("self-intersecting profile")),
            "{bowtie}"
        );
        // Vertex (1, 0) also touches the non-adjacent bottom edge, which is checked before the
        // shared-endpoint collinear overlap check.
        let overlap = loops(
            &polygon(&[(0., 0.), (3., 0.), (1., 0.), (0., 2.)]),
            LINEAR_TOLERANCE,
        )
        .expect_err("overlapping collinear edges must be refused");
        assert!(
            matches!(&overlap, CodecError::NotImplemented(reason) if reason.contains("self-intersecting profile")),
            "{overlap}"
        );
        assert_eq!(loops(&rectangle, LINEAR_TOLERANCE).unwrap().outer, 1);
        rectangle.extend(polygon(&[(1., 0.5), (2., 0.5), (2., 1.)]));
        assert_eq!(
            loops(&rectangle, LINEAR_TOLERANCE).unwrap().outer,
            1,
            "a hole is no area"
        );
        let mut nested = rectangle.clone();
        nested.extend(polygon(&[(1.5, 0.6), (1.9, 0.6), (1.9, 0.8)]));
        assert!(
            loops(&nested, LINEAR_TOLERANCE).is_err(),
            "a loop inside a hole"
        );
        rectangle.extend(polygon(&[(5., 0.), (6., 0.), (6., 1.)]));
        assert_eq!(loops(&rectangle, LINEAR_TOLERANCE).unwrap().outer, 2);
        rectangle.pop();
        assert!(loops(&rectangle, LINEAR_TOLERANCE).is_err(), "an open loop");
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
        assert_eq!(loops(&slot(1.0), LINEAR_TOLERANCE).unwrap().outer, 1);
        assert!(
            loops(&slot(1.001), LINEAR_TOLERANCE).is_err(),
            "the arcs miss the lines"
        );
        let mut crossed = slot(1.0);
        crossed.push(Curve::Circle {
            center: point(5.0, 0.0),
            radius: 0.5,
            construction: false,
        });
        assert!(
            loops(&crossed, LINEAR_TOLERANCE).is_err(),
            "a circle crosses an arc"
        );
    }

    #[test]
    fn closed_loop_within_linear_tolerance_is_accepted() {
        let rectangle = vec![
            Curve::Line {
                start: point(0.0, 0.0),
                end: point(3.0, 0.0),
                construction: false,
            },
            Curve::Line {
                start: point(3.0, 1.0e-12),
                end: point(3.0, 2.0),
                construction: false,
            },
            Curve::Line {
                start: point(3.0, 2.0),
                end: point(0.0, 2.0),
                construction: false,
            },
            Curve::Line {
                start: point(0.0, 2.0),
                end: point(0.0, 0.0),
                construction: false,
            },
        ];
        loops(&rectangle, LINEAR_TOLERANCE).expect("endpoints differing by 1e-12 must close");
    }
}
