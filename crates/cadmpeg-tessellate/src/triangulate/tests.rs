// SPDX-License-Identifier: Apache-2.0

use super::{bridge, clip, inside, segments_cross, triangulate, Rings};
use crate::plane::{cross2, signed_area, Uv};

fn area(points: &[Uv], triangles: &[[usize; 3]]) -> f64 {
    triangles
        .iter()
        .map(|[a, b, c]| cross2(points[*a], points[*b], points[*c]) / 2.0)
        .sum()
}

#[test]
fn a_square_with_a_hole_covers_its_area() {
    let points: Vec<Uv> = vec![
        [0.0, 0.0],
        [4.0, 0.0],
        [4.0, 4.0],
        [0.0, 4.0],
        [1.0, 1.0],
        [1.0, 3.0],
        [3.0, 3.0],
        [3.0, 1.0],
    ];
    let triangles = triangulate(Rings {
        points: &points,
        outer: vec![0, 1, 2, 3],
        holes: vec![vec![4, 5, 6, 7]],
    })
    .unwrap();
    assert!((area(&points, &triangles) - 12.0).abs() < 1e-12);
    for [a, b, c] in &triangles {
        assert!(cross2(points[*a], points[*b], points[*c]) > 0.0);
    }
}

#[test]
fn a_clockwise_outer_ring_is_reversed() {
    let points: Vec<Uv> = vec![[0.0, 0.0], [0.0, 2.0], [3.0, 2.0], [3.0, 0.0]];
    assert!(signed_area(&points) < 0.0);
    let triangles = triangulate(Rings {
        points: &points,
        outer: vec![0, 1, 2, 3],
        holes: Vec::new(),
    })
    .unwrap();
    assert_eq!(triangles.len(), 2);
    assert!((area(&points, &triangles) - 6.0).abs() < 1e-12);
}

#[test]
fn a_concave_ring_keeps_its_notch() {
    let points: Vec<Uv> = vec![[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [2.0, 1.0], [0.0, 4.0]];
    let triangles = triangulate(Rings {
        points: &points,
        outer: vec![0, 1, 2, 3, 4],
        holes: Vec::new(),
    })
    .unwrap();
    assert!((area(&points, &triangles) - signed_area(&points) / 2.0).abs() < 1e-12);
}

/// The parameter-plane rings of a planar face of the STEP Tools st203-bapl
/// sample: an outer ring and 25 holes in aligned rows, where bridges pass
/// through other holes' corners and several meet at one vertex. The first
/// line is the outer ring; each ring lists `u v` pairs separated by `;`.
const PLATE_WITH_HOLES: &str = include_str!("plate_with_holes.txt");

#[test]
fn holes_bridged_to_one_vertex_leave_their_area_uncovered() {
    let mut points: Vec<Uv> = Vec::new();
    let mut rings: Vec<Vec<usize>> = Vec::new();
    for line in PLATE_WITH_HOLES.lines() {
        let mut ring = Vec::new();
        for pair in line.split(';') {
            let mut values = pair
                .split_whitespace()
                .map(|value| value.parse::<f64>().unwrap());
            points.push([values.next().unwrap(), values.next().unwrap()]);
            ring.push(points.len() - 1);
        }
        rings.push(ring);
    }
    let ring_area =
        |ring: &[usize]| signed_area(&ring.iter().map(|at| points[*at]).collect::<Vec<_>>()) / 2.0;
    let expected = ring_area(&rings[0]).abs()
        - rings[1..]
            .iter()
            .map(|ring| ring_area(ring).abs())
            .sum::<f64>();
    let outer = rings.remove(0);
    let triangles = triangulate(Rings {
        points: &points,
        outer,
        holes: rings,
    })
    .unwrap();
    assert!(
        (area(&points, &triangles) - expected).abs() < 1e-6 * expected,
        "area {} against {expected}",
        area(&points, &triangles)
    );
}

/// Ear clipping that checks every corner from the start of the ring each
/// time it clips.
fn clip_rescanning(points: &[Uv], mut ring: Vec<usize>) -> Vec<[usize; 3]> {
    let mut triangles = Vec::new();
    while ring.len() > 3 {
        let count = ring.len();
        let mut best: Option<(usize, f64)> = None;
        let mut clipped = None;
        for at in 0..count {
            let (a, b, c) = (
                ring[(at + count - 1) % count],
                ring[at],
                ring[(at + 1) % count],
            );
            let turn = cross2(points[a], points[b], points[c]);
            if turn <= 0.0 {
                continue;
            }
            if best.is_none_or(|(_, largest)| turn > largest) {
                best = Some((at, turn));
            }
            if ring
                .iter()
                .all(|p| *p == a || *p == b || *p == c || !inside(points, a, b, c, *p))
                && (0..count).all(|k| {
                    let (start, end) = (ring[k], ring[(k + 1) % count]);
                    [start, end].contains(&a)
                        || [start, end].contains(&c)
                        || !segments_cross(points[a], points[c], points[start], points[end])
                })
            {
                clipped = Some(at);
                break;
            }
        }
        let at = clipped.or(best.map(|(at, _)| at)).unwrap_or(0);
        let (a, b, c) = (
            ring[(at + count - 1) % count],
            ring[at],
            ring[(at + 1) % count],
        );
        if cross2(points[a], points[b], points[c]) > 0.0 {
            triangles.push([a, b, c]);
        }
        ring.remove(at);
    }
    if ring.len() == 3 && cross2(points[ring[0]], points[ring[1]], points[ring[2]]) > 0.0 {
        triangles.push([ring[0], ring[1], ring[2]]);
    }
    triangles
}

/// A star ring of `count` vertices about `centre` with radii in
/// `[low, high)`, on a grid of `step`, counterclockwise.
fn star(
    random: &mut impl FnMut() -> f64,
    points: &mut Vec<Uv>,
    centre: Uv,
    [low, high]: [f64; 2],
    count: u32,
    step: f64,
) -> Vec<usize> {
    (0..count)
        .map(|at| {
            let angle = std::f64::consts::TAU * (f64::from(at) + 0.8 * random()) / f64::from(count);
            let radius = low + (high - low) * random();
            let snap = |value: f64| (value / step).round() * step;
            points.push([
                snap(centre[0] + radius * angle.cos()),
                snap(centre[1] + radius * angle.sin()),
            ]);
            points.len() - 1
        })
        .collect()
}

#[test]
fn remembered_blockers_clip_the_ears_a_full_rescan_clips() {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut random = move || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        f64::from_bits(0x3ff0_0000_0000_0000 | (state >> 12)) - 1.0
    };
    let mut clipped = 0;
    for case in 0..400_u32 {
        let mut points = Vec::new();
        // Coarse grids repeat and align vertices; fine ones keep the ring
        // simple.
        let step = [1e-9, 0.05, 0.25][usize::try_from(case % 3).unwrap()];
        let count = 4 + case % 60;
        let outer = star(
            &mut random,
            &mut points,
            [0.0, 0.0],
            [2.0, 6.0],
            count,
            step,
        );
        let holes: Vec<Vec<usize>> = (0..case % 4)
            .map(|hole| {
                let angle = std::f64::consts::TAU * f64::from(hole) / 4.0;
                let centre = [1.2 * angle.cos(), 1.2 * angle.sin()];
                let mut ring = star(&mut random, &mut points, centre, [0.2, 0.5], 5, step);
                ring.reverse();
                ring
            })
            .collect();
        let rings = if case % 5 == 4 {
            // A ring through arbitrary vertices crosses itself.
            vec![(0..count)
                .map(|_| {
                    points.push([(8.0 * random()).round(), (8.0 * random()).round()]);
                    points.len() - 1
                })
                .collect()]
        } else {
            let mut ring = bridge(&points, outer, holes).unwrap();
            ring.dedup_by(|a, b| points[*a] == points[*b]);
            vec![ring]
        };
        for ring in rings {
            let expected = clip_rescanning(&points, ring.clone());
            clipped += expected.len();
            assert_eq!(clip(&points, &ring), expected, "case {case}");
        }
    }
    assert!(clipped > 5_000, "{clipped}");
}
