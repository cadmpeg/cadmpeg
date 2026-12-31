// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::math::{Point3, Vector3};

use super::{bridge_holes, clip, inside, polygon, segments_cross, triangulate, Rings};
use crate::plane::{cross, cross2, dot, signed_area, sub, Uv};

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
        triangles.push([a, b, c]);
        ring.remove(at);
    }
    if ring.len() == 3 {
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

fn random_numbers() -> impl FnMut() -> f64 {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    move || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        f64::from_bits(0x3ff0_0000_0000_0000 | (state >> 12)) - 1.0
    }
}

#[test]
fn remembered_blockers_clip_the_ears_a_full_rescan_clips() {
    let mut random = random_numbers();
    let mut clipped = 0;
    for case in 0..400_u32 {
        let mut points = Vec::new();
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
            vec![(0..count)
                .map(|_| {
                    points.push([(8.0 * random()).round(), (8.0 * random()).round()]);
                    points.len() - 1
                })
                .collect()]
        } else {
            let mut ring = bridge_holes(&points, outer, holes).unwrap();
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

fn cut(ring: &[Point3]) -> Vec<[usize; 3]> {
    let mut triangles = Vec::new();
    assert!(polygon(ring, ring.len(), &mut triangles));
    triangles
}

fn turns(ring: &[Point3], triangles: &[[usize; 3]]) -> Vec<Vector3> {
    triangles
        .iter()
        .map(|[a, b, c]| cross(sub(ring[*b], ring[*a]), sub(ring[*c], ring[*a])))
        .collect()
}

#[test]
fn a_polygon_that_fans_from_its_first_vertex_keeps_the_fan() {
    let notch = [[2.0, 1.0], [4.0, 4.0], [0.0, 4.0], [0.0, 0.0], [4.0, 0.0]];
    let ring = notch.map(|[x, y]| Point3::new(x, 7.0, y));
    assert_eq!(cut(&ring), [[0, 1, 2], [0, 2, 3], [0, 3, 4]]);
    let split = [[0.0, 0.0], [1.0, 0.0], [2.0, 0.0], [2.0, 2.0]];
    let ring = split.map(|[x, y]| Point3::new(x, y, 0.0));
    assert_eq!(cut(&ring), [[0, 1, 2], [0, 2, 3]]);
}

#[test]
fn a_concave_polygon_is_cut_inside_its_sides_in_each_plane_and_direction() {
    let notch = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [2.0, 1.0], [0.0, 4.0]];
    let places: [fn([f64; 2]) -> Point3; 4] = [
        |[x, y]| Point3::new(x, y, 3.0),
        |[x, y]| Point3::new(3.0, x, y),
        |[x, y]| Point3::new(y, 3.0, x),
        |[x, y]| Point3::new(x, y, 0.5 * x - 0.25 * y),
    ];
    for place in places {
        for reversed in [false, true] {
            let mut ring = notch.map(place);
            if reversed {
                ring.reverse();
            }
            let triangles = cut(&ring);
            assert_eq!(triangles.len(), 3);
            let turns = turns(&ring, &triangles);
            let whole = turns.iter().fold(Vector3::new(0.0, 0.0, 0.0), |sum, turn| {
                Vector3::new(sum.x + turn.x, sum.y + turn.y, sum.z + turn.z)
            });
            assert!(turns.iter().all(|turn| dot(*turn, whole) > 0.0));
            let largest = [whole.x, whole.y, whole.z]
                .into_iter()
                .fold(0.0, |best: f64, part| best.max(part.abs()));
            assert!((largest - 20.0).abs() < 1e-12, "{whole:?}");
        }
    }
}

#[track_caller]
fn assert_covers(ring: &[Uv]) {
    let raised: Vec<Point3> = ring
        .iter()
        .map(|[x, y]| Point3::new(*x, *y, 0.5 * x - 0.25 * y))
        .collect();
    let triangles = cut(&raised);
    assert_eq!(triangles.len(), ring.len() - 2);
    let covered: f64 = triangles
        .iter()
        .map(|[a, b, c]| cross2(ring[*a], ring[*b], ring[*c]).abs())
        .sum();
    let enclosed = signed_area(ring).abs();
    assert!(
        (covered - enclosed).abs() <= 1e-9 * enclosed,
        "{covered} for {enclosed}: {ring:?} {triangles:?}"
    );
    for side in 0..ring.len() {
        let ends = [side, (side + 1) % ring.len()];
        let uses = triangles
            .iter()
            .flat_map(|[a, b, c]| [[*a, *b], [*b, *c], [*c, *a]])
            .filter(|edge| *edge == ends)
            .count();
        assert_eq!(uses, 1, "{ends:?} of {triangles:?}");
    }
}

#[test]
fn a_concave_polygon_that_repeats_points_in_a_row_is_cut_inside_its_sides() {
    let mut ring: [Uv; 6] = [
        [4.0, 0.0],
        [4.0, 0.0],
        [1.0, 1.0],
        [0.0, 4.0],
        [0.0, 4.0],
        [0.0, 0.0],
    ];
    for _ in 0..ring.len() {
        ring.rotate_left(1);
        assert_covers(&ring);
    }
}

#[test]
fn the_triangles_of_a_polygon_add_up_to_its_area() {
    let mut random = random_numbers();
    for case in 0..600_u32 {
        let mut points = Vec::new();
        let step = 1.0 / 1024.0;
        star(
            &mut random,
            &mut points,
            [0.0, 0.0],
            [1.0, 6.0],
            4 + case % 30,
            step,
        );
        let most = 1 + case % 4;
        let mut ring = Vec::new();
        for point in points {
            ring.push(point);
            for _ in 1..most {
                if random() < 0.4 {
                    ring.push(point);
                }
            }
        }
        if case % 2 == 1 {
            ring.reverse();
        }
        let start = usize::try_from(case).unwrap() % ring.len();
        ring.rotate_left(start);
        assert_covers(&ring);
    }
}

#[test]
fn a_polygon_that_crosses_itself_says_that_its_triangles_overlap() {
    let ring =
        [[0.0, 0.0], [4.0, 0.0], [1.0, 3.0], [4.0, 4.0]].map(|[x, y]| Point3::new(x, y, 0.0));
    let mut triangles = Vec::new();
    assert!(!polygon(&ring, ring.len(), &mut triangles));
    assert_eq!(triangles.len(), 2);
}

#[test]
fn a_concave_polygon_past_the_limit_covers_its_area() {
    let ring = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [2.0, 1.0], [0.0, 4.0]]
        .map(|[x, y]| Point3::new(x, y, 0.0));
    let mut triangles = Vec::new();
    assert!(polygon(&ring, 4, &mut triangles));
    assert_eq!(triangles.len(), 3);
    let points: Vec<Uv> = ring.iter().map(|p| [p.x, p.y]).collect();
    let expected = signed_area(&points) / 2.0;
    assert!((area(&points, &triangles) - expected).abs() < 1e-12);
    for [a, b, c] in &triangles {
        assert!(cross2(points[*a], points[*b], points[*c]) > 0.0);
    }
}

#[test]
fn a_gear_outline_past_the_limit_covers_its_exact_area() {
    // 8193 corners: 4096 teeth alternating outer/inner radii + closing notch vertex.
    let count = 8193_usize;
    let ring: Vec<Point3> = (0..count)
        .map(|i| {
            let angle = std::f64::consts::TAU * f64::from(u32::try_from(i).unwrap())
                / f64::from(u32::try_from(count).unwrap());
            let r = if i % 2 == 0 { 10.0 } else { 7.0 };
            Point3::new(r * angle.cos(), r * angle.sin(), 0.0)
        })
        .collect();
    let mut triangles = Vec::new();
    assert!(polygon(&ring, 8192, &mut triangles));
    assert_eq!(triangles.len(), count - 2);
    let points: Vec<Uv> = ring.iter().map(|p| [p.x, p.y]).collect();
    let expected = signed_area(&points) / 2.0;
    let got = area(&points, &triangles);
    assert!(
        (got - expected).abs() < 1e-8 * expected,
        "got {got} vs expected {expected}"
    );
    for [a, b, c] in &triangles {
        assert!(cross2(points[*a], points[*b], points[*c]) >= 0.0);
    }
}
