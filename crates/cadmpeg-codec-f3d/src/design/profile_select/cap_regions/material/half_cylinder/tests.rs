// SPDX-License-Identifier: Apache-2.0

use super::super::{Aabb2, Meets, EVERYWHERE};
use super::{Cylinder, Edge, HalfCylinder};
use cadmpeg_ir::math::{Point2, Vector3};
use cadmpeg_ir::numeric::planar::segment::PlanarSegment;

const TOLERANCE: f64 = 1.0e-6;

fn at(x: f64, y: f64, z: f64) -> Vector3 {
    Vector3::new(x, y, z)
}

/// The cylinder of radius 1 about the line along x at height 2.
fn level() -> Cylinder {
    Cylinder::new(at(0.0, 0.0, 2.0), at(1.0, 0.0, 0.0), 1.0).unwrap()
}

/// The circle of this cylinder at `x`.
fn circle(x: f64) -> Edge {
    Edge {
        ends: [at(x, 0.0, 3.0); 2],
        interior: Some(at(x, 0.0, 1.0)),
        axis: Some([at(x, 0.0, 2.0), at(1.0, 0.0, 0.0)]),
        bounds: None,
        chords: None,
    }
}

/// The heights at which the lower and the upper half meet the line through a
/// point: `None` beside the face.
fn heights(halves: &[HalfCylinder; 2], point: (f64, f64)) -> [Option<f64>; 2] {
    halves.each_ref().map(
        |half| match half.meets(Point2::new(point.0, point.1), TOLERANCE) {
            Meets::At(height) => Some(height),
            Meets::Beside => None,
            Meets::Unread(span) => panic!("{point:?} is not read: {span:?}"),
        },
    )
}

fn is_unread(half: &HalfCylinder, point: (f64, f64)) -> bool {
    matches!(
        half.meets(Point2::new(point.0, point.1), TOLERANCE),
        Meets::Unread(_)
    )
}

fn read(cylinder: &Cylinder, edges: &[Edge]) -> [HalfCylinder; 2] {
    HalfCylinder::both(cylinder, edges, EVERYWHERE, TOLERANCE).unwrap()
}

fn assert_heights(actual: [Option<f64>; 2], expected: [Option<f64>; 2]) {
    for (actual, expected) in actual.into_iter().zip(expected) {
        match (actual, expected) {
            (Some(actual), Some(expected)) => {
                assert!((actual - expected).abs() < 1.0e-9, "{actual} {expected}");
            }
            (actual, expected) => assert_eq!(actual, expected),
        }
    }
}

#[test]
fn a_whole_cylinder_has_two_heights_between_its_ends() {
    let halves = read(&level(), &[circle(0.0), circle(4.0)]);
    assert_heights(heights(&halves, (1.0, 0.6)), [Some(1.2), Some(2.8)]);
    for beside in [(-1.0, 0.6), (5.0, 0.6), (1.0, 1.5), (1.0, -1.5)] {
        assert_heights(heights(&halves, beside), [None, None]);
    }
    for half in &halves {
        assert!(is_unread(half, (1.0, 1.0)), "where the halves meet");
        assert!(is_unread(half, (4.0, 0.6)), "on the end");
    }
}

#[test]
fn a_part_of_a_cylinder_has_the_height_of_its_own_half() {
    let arc = |x, from: (f64, f64), to: (f64, f64)| Edge {
        ends: [at(x, from.0, from.1), at(x, to.0, to.1)],
        interior: Some(at(x, 0.0, 3.0)),
        ..circle(x)
    };
    let along = |y, from, to| Edge {
        ends: [at(from, y, 2.8), at(to, y, 2.8)],
        interior: Some(at(2.0, y, 2.8)),
        axis: Some([at(0.0, y, 2.8), at(1.0, 0.0, 0.0)]),
        bounds: None,
        chords: None,
    };
    let [left, right] = [(-0.6, 2.8), (0.6, 2.8)];
    let halves = read(
        &level(),
        &[
            arc(0.0, left, right),
            along(0.6, 0.0, 4.0),
            arc(4.0, right, left),
            along(-0.6, 4.0, 0.0),
        ],
    );
    assert_heights(heights(&halves, (1.0, 0.0)), [None, Some(3.0)]);
    assert_heights(heights(&halves, (1.0, 0.8)), [None, None]);
    assert_heights(heights(&halves, (5.0, 0.0)), [None, None]);
    assert!(is_unread(&halves[1], (1.0, 0.6)));
    assert!(is_unread(&halves[1], (0.0, 0.0)));
}

/// The end runs from x 3 at the bottom to x 5 at the top.
#[test]
fn a_slanted_section_ends_the_two_halves_apart() {
    let slanted = Edge {
        ends: [at(5.0, 0.0, 3.0); 2],
        interior: Some(at(3.0, 0.0, 1.0)),
        axis: Some([at(4.0, 0.0, 2.0), at(1.0, 0.0, -1.0)]),
        bounds: None,
        chords: None,
    };
    let halves = read(&level(), &[circle(0.0), slanted]);
    assert_heights(heights(&halves, (2.5, 0.0)), [Some(1.0), Some(3.0)]);
    assert_heights(heights(&halves, (4.5, 0.0)), [None, Some(3.0)]);
    assert_heights(heights(&halves, (5.5, 0.0)), [None, None]);
}

#[test]
fn an_unread_edge_hides_the_face_within_its_box() {
    let hidden = |bounds| Edge {
        axis: None,
        bounds,
        ..circle(4.0)
    };
    let bounds = Some([at(3.0, -1.0, 1.0), at(4.0, 1.0, 3.0)]);
    let halves = read(&level(), &[circle(0.0), hidden(bounds)]);
    assert_heights(heights(&halves, (1.0, 0.0)), [Some(1.0), Some(3.0)]);
    assert_heights(heights(&halves, (5.0, 0.0)), [None, None]);
    assert!(halves.iter().all(|half| is_unread(half, (3.5, 0.0))));
    let edges = [circle(0.0), hidden(None)];
    assert!(HalfCylinder::both(&level(), &edges, EVERYWHERE, TOLERANCE).is_none());
}

/// Both ends and the middle of two turns of a helix lie on one line along the
/// axis.
#[test]
fn a_helix_is_no_line_along_the_axis() {
    let helix = |bounds| Edge {
        ends: [at(0.0, 0.0, 3.0), at(4.0, 0.0, 3.0)],
        interior: Some(at(2.0, 0.0, 3.0)),
        axis: None,
        bounds,
        chords: None,
    };
    let edges = |bounds| [circle(-1.0), circle(5.0), helix(bounds)];
    let halves = read(
        &level(),
        &edges(Some([at(0.0, -1.0, 1.0), at(4.0, 1.0, 3.0)])),
    );
    assert!(halves.iter().all(|half| is_unread(half, (1.0, 0.6))));
    assert!(HalfCylinder::both(&level(), &edges(None), EVERYWHERE, TOLERANCE).is_none());
}

/// The axis runs along the diagonal and passes beside the middle of the area.
#[test]
fn the_probes_of_an_area_lie_under_the_axis_and_inside_the_sides() {
    let cylinder = Cylinder::new(at(0.0, 0.0, 2.0), at(1.0, 1.0, 0.0), 0.1).unwrap();
    let end = Edge {
        bounds: Some([at(0.0, 0.0, 1.9), at(2.0, 2.0, 2.1)]),
        ..circle(0.0)
    };
    let [half, _] = read(&cylinder, &[end]);
    let area = Aabb2 {
        min_u: 0.0,
        min_v: 0.0,
        max_u: 2.0,
        max_v: 1.0,
    };
    let points = half.probes(area, TOLERANCE);
    assert_eq!(points.len(), 4);
    let sides = points
        .iter()
        .map(|point| (point.v - point.u) * std::f64::consts::FRAC_1_SQRT_2)
        .collect::<Vec<_>>();
    for (side, expected) in sides[1..]
        .iter()
        .zip([0.0, TOLERANCE - 0.1, 0.1 - TOLERANCE])
    {
        assert!((side - expected).abs() < 1.0e-12, "{side} {expected}");
    }
    assert!(points.iter().all(|point| area.contains(*point)));
    let [low, high] = half.span(points[1], TOLERANCE).unwrap();
    assert!((low - 1.9).abs() < 1.0e-9 && (high - 2.1).abs() < 1.0e-9);
    assert!(half.span(points[0], TOLERANCE).is_none());
}

/// The axis rises by 4 over 3, so the line along the normal is in the cylinder
/// over a height of 2 / 0.6.
#[test]
fn a_cylinder_with_a_slanted_axis_has_the_heights_of_its_two_sides() {
    let axis = at(0.6, 0.0, 0.8);
    let end = |x, z| Edge {
        ends: [at(x, 1.0, z); 2],
        interior: Some(at(x, -1.0, z)),
        axis: Some([at(x, 0.0, z), axis]),
        bounds: None,
        chords: None,
    };
    let cylinder = Cylinder::new(at(0.0, 0.0, 0.0), axis, 1.0).unwrap();
    let halves = read(&cylinder, &[end(0.0, 0.0), end(6.0, 8.0)]);
    let [low, high] = [4.0 - 1.0 / 0.6, 4.0 + 1.0 / 0.6];
    assert_heights(heights(&halves, (3.0, 0.0)), [Some(low), Some(high)]);
    assert_heights(heights(&halves, (9.0, 0.0)), [None, None]);
}

/// A hole along the normal goes through the upper half only. Its projection is a
/// square about the point (2, 0).
#[test]
fn an_edge_on_a_side_wall_bounds_the_half_on_which_it_lies() {
    let corners = [(2.3, -0.3), (2.3, 0.3), (1.7, 0.3), (1.7, -0.3)];
    let chords = (0..4).map(|side| {
        let [start, end] =
            [side, (side + 1) % 4].map(|corner| Point2::new(corners[corner].0, corners[corner].1));
        PlanarSegment::Line { start, end }
    });
    let chords = chords.collect::<Vec<_>>();
    let edge = |low: f64, chords: Option<Vec<PlanarSegment>>| Edge {
        ends: [at(2.3, -0.3, 2.95); 2],
        interior: Some(at(1.7, 0.3, 2.95)),
        axis: None,
        bounds: Some([at(1.7, -0.3, low), at(2.3, 0.3, 3.0)]),
        chords,
    };
    let halves = read(
        &level(),
        &[circle(0.0), circle(5.0), edge(2.9, Some(chords.clone()))],
    );
    for (point, upper) in [
        ((1.0, 0.0), Some(3.0)),
        ((2.0, 0.0), None),
        ((4.0, 0.0), Some(3.0)),
    ] {
        assert_heights(heights(&halves, point), [Some(1.0), upper]);
    }
    assert!(is_unread(&halves[1], (1.7, 0.0)));
    // A box on both halves does not show on which one the edge lies.
    for unknown in [edge(1.9, Some(chords)), edge(2.9, None)] {
        let halves = read(&level(), &[circle(0.0), circle(5.0), unknown]);
        assert!(is_unread(&halves[1], (2.0, 0.0)));
    }
}

/// The line through the point along the axis runs through an end of the edge.
#[test]
fn a_line_through_an_end_of_an_edge_on_a_side_wall_is_read_from_the_other_side() {
    let chord = |from: (f64, f64), to: (f64, f64)| PlanarSegment::Line {
        start: Point2::new(from.0, from.1),
        end: Point2::new(to.0, to.1),
    };
    let edge = Edge {
        ends: [at(5.0, 0.0, 3.0), at(4.0, 0.5, 2.8)],
        interior: Some(at(4.5, 0.25, 2.9)),
        axis: None,
        bounds: Some([at(4.0, 0.0, 2.7), at(5.0, 0.5, 3.0)]),
        chords: Some(vec![chord((5.0, 0.0), (4.0, 0.5))]),
    };
    let [_, upper] = read(&level(), &[circle(0.0), edge]);
    let met = upper.meets(Point2::new(2.0, 0.0), TOLERANCE);
    assert!(matches!(met, Meets::At(height) if (height - 3.0).abs() < 1.0e-9));
}
