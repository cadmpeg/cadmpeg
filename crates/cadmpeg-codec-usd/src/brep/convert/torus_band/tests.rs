// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use super::super::tests::{about_z, line_pcurve, pieces_face, Piece};
use super::super::{elliptic_arc, exact_points, Turns};
use super::tube_band;
use crate::brep::{AnalyticSurface, Brep, Form, NurbsCurveRecord, SurfaceKind};

const MAJOR: f64 = 10.0;
const MINOR: f64 = 2.0;
const TOLERANCE: f64 = 1e-7;
const SLACK: f64 = 1e-5;

fn torus(major: f64, minor: f64) -> AnalyticSurface {
    about_z(SurfaceKind::Torus, vec![major, minor])
}

fn on_torus(u: f64, v: f64) -> [f64; 3] {
    let radius = MAJOR + MINOR * v.cos();
    [radius * u.cos(), radius * u.sin(), MINOR * v.sin()]
}

fn arc(v: f64, start: f64, end: f64, toward_plus_u: bool, guide_start: f64) -> Piece {
    let radius = MAJOR + MINOR * v.cos();
    let (curve, _) = elliptic_arc(
        [0.0, 0.0, MINOR * v.sin()],
        [radius, 0.0, 0.0],
        [0.0, radius, 0.0],
        start,
        end,
    )
    .expect("arc");
    let guide_end = guide_start + end - start;
    let pcurve = if toward_plus_u {
        line_pcurve([guide_start, v], [guide_end, v])
    } else {
        line_pcurve([guide_end, v], [guide_start, v])
    };
    Piece {
        curve,
        range: [start, end],
        pcurve,
        orientation: toward_plus_u,
    }
}

fn circle(v: f64, toward_plus_u: bool) -> Vec<Piece> {
    vec![arc(v, 0.0, TAU, toward_plus_u, 0.0)]
}

fn wave(middle: f64, amplitude: f64, toward_plus_u: bool) -> Vec<Piece> {
    let count = 64;
    let samples: Vec<[f64; 2]> = (0..=count)
        .map(|index| {
            let u = TAU * f64::from(index) / f64::from(count);
            [u, middle + amplitude * (3.0 * u).sin()]
        })
        .collect();
    let knots: Vec<f64> = std::iter::once(0.0)
        .chain((0..=count).map(|index| f64::from(index) / f64::from(count)))
        .chain(std::iter::once(1.0))
        .collect();
    let pcurve_points = if toward_plus_u {
        samples.clone()
    } else {
        samples.iter().rev().copied().collect()
    };
    vec![Piece {
        curve: NurbsCurveRecord {
            order: 2,
            points: samples.iter().map(|uv| on_torus(uv[0], uv[1])).collect(),
            weights: vec![1.0; samples.len()],
            knots: knots.clone(),
            form: Form::Open,
        },
        range: [0.0, 1.0],
        pcurve: NurbsCurveRecord {
            order: 2,
            points: pcurve_points,
            weights: vec![1.0; samples.len()],
            knots,
            form: Form::Open,
        },
        orientation: toward_plus_u,
    }]
}

fn band(brep: &Brep, surface: &AnalyticSurface) -> Result<(Option<[f64; 2]>, Turns), String> {
    let traced = exact_points(brep, 0, surface, brep, TOLERANCE).expect("traced loops");
    tube_band(brep, 0, surface, traced.turns, Some(&traced.loops))
}

fn assert_band(band: Option<[f64; 2]>, low: f64, high: f64) {
    let [got_low, got_high] = band.expect("a band");
    assert!((got_low - low).abs() <= SLACK, "{band:?}");
    assert!((got_high - high).abs() <= SLACK, "{band:?}");
}

fn assert_turns(turns: &[(usize, [f64; 2])], expected: &[(usize, [f64; 2])]) {
    let mut turns = turns.to_vec();
    turns.sort_by_key(|(index, _)| *index);
    let mut expected = expected.to_vec();
    expected.sort_by_key(|(index, _)| *index);
    assert_eq!(turns.len(), expected.len(), "{turns:?}");
    for ((index, shift), (want_index, want)) in turns.iter().zip(&expected) {
        assert_eq!(index, want_index, "{turns:?}");
        for (got, want) in shift.iter().zip(want) {
            assert!((got - want).abs() <= SLACK, "{turns:?}");
        }
    }
}

#[test]
fn the_loop_above_a_reversed_band_moves_a_turn_up() {
    let brep = pieces_face(false, vec![circle(-FRAC_PI_2, true), circle(PI, false)]);
    let (band, turns) = band(&brep, &torus(MAJOR, MINOR)).unwrap();
    assert_band(band, PI, 1.5 * PI);
    assert_turns(&turns, &[(0, [0.0, TAU])]);
}

#[test]
fn the_loop_above_a_forward_band_moves_a_turn_up() {
    let brep = pieces_face(true, vec![circle(PI, true), circle(-FRAC_PI_2, false)]);
    let (band, turns) = band(&brep, &torus(MAJOR, MINOR)).unwrap();
    assert_band(band, PI, 1.5 * PI);
    assert_turns(&turns, &[(1, [0.0, TAU])]);
}

#[test]
fn the_loop_more_than_a_turn_above_moves_a_turn_down() {
    let brep = pieces_face(true, vec![circle(0.0, true), circle(7.0, false)]);
    let (band, turns) = band(&brep, &torus(MAJOR, MINOR)).unwrap();
    assert_band(band, 0.0, 7.0 - TAU);
    assert_turns(&turns, &[(1, [0.0, -TAU])]);
}

#[test]
fn the_turn_of_the_upper_loop_adds_to_its_joining_turns() {
    let upper = vec![
        arc(-FRAC_PI_2, 0.0, PI, true, 0.0),
        arc(-FRAC_PI_2, PI, TAU, true, -PI),
    ];
    let brep = pieces_face(false, vec![upper, circle(PI, false)]);
    let surface = torus(MAJOR, MINOR);
    let joining = exact_points(&brep, 0, &surface, &brep, TOLERANCE)
        .unwrap()
        .turns;
    assert_turns(&joining, &[(1, [TAU, 0.0])]);
    let (band, turns) = band(&brep, &surface).unwrap();
    assert_band(band, PI, 1.5 * PI);
    assert_turns(&turns, &[(1, [TAU, TAU]), (0, [0.0, TAU])]);
}

#[test]
fn a_band_between_its_pcurve_values_keeps_their_range() {
    let brep = pieces_face(true, vec![circle(-FRAC_PI_2, true), circle(PI, false)]);
    let (band, turns) = band(&brep, &torus(MAJOR, MINOR)).unwrap();
    assert_eq!(band, None);
    assert!(turns.is_empty());
}

#[test]
fn loops_whose_v_ranges_overlap_keep_the_band_between_them() {
    let brep = pieces_face(true, vec![wave(0.0, 0.3, true), wave(0.4, 0.3, false)]);
    let (band, turns) = band(&brep, &torus(MAJOR, MINOR)).unwrap();
    assert_eq!(band, None);
    assert!(turns.is_empty());
}

#[test]
fn loops_with_the_face_on_one_side_do_not_decide_the_band() {
    let brep = pieces_face(false, vec![circle(-FRAC_PI_2, true), circle(PI, true)]);
    let refused = band(&brep, &torus(MAJOR, MINOR)).unwrap_err();
    assert!(refused.contains("same side"), "{refused}");
}

#[test]
fn two_loops_on_one_circle_bound_the_whole_tube() {
    let brep = pieces_face(false, vec![circle(PI, true), circle(PI, false)]);
    let (band, turns) = band(&brep, &torus(MAJOR, MINOR)).unwrap();
    let [low, high] = band.expect("a band");
    assert_eq!([low, high], [PI, 3.0 * PI]);
    assert_turns(&turns, &[(0, [0.0, TAU])]);
}

/// A rounding error between the heights of two loops on one circle does not
/// make a band with no width.
#[test]
fn two_loops_a_rounding_error_apart_bound_the_whole_tube() {
    for apart in [-1.0e-12, 1.0e-12] {
        let brep = pieces_face(true, vec![circle(1.0, true), circle(1.0 + apart, false)]);
        let (band, _) = band(&brep, &torus(MAJOR, MINOR)).unwrap();
        assert_band(band, 1.0, 1.0 + TAU);
    }
}

#[test]
fn the_band_of_loops_that_cross_spans_both_loops() {
    let brep = pieces_face(true, vec![wave(0.0, 0.3, true), circle(-6.1, false)]);
    let (band, _) = band(&brep, &torus(MAJOR, MINOR)).unwrap();
    let [low, high] = band.expect("a band");
    assert!(low <= -0.29 && high >= 0.29 && high - low < 1.0, "{band:?}");
    assert!(high >= -6.1 + TAU, "{band:?}");
}

#[test]
fn a_torus_with_no_outward_normal_does_not_decide_the_band() {
    let brep = pieces_face(false, vec![circle(-FRAC_PI_2, true), circle(PI, false)]);
    let refused = band(&brep, &torus(MINOR, MAJOR)).unwrap_err();
    assert!(refused.contains("outward normal"), "{refused}");
}

#[test]
fn other_faces_keep_the_range_of_their_pcurves() {
    let mut cylinder = torus(MAJOR, MINOR);
    cylinder.kind = SurfaceKind::Cylinder;
    let two = pieces_face(false, vec![circle(-FRAC_PI_2, true), circle(PI, false)]);
    let three = pieces_face(
        false,
        vec![
            circle(-FRAC_PI_2, true),
            circle(PI, false),
            circle(0.0, true),
        ],
    );
    let half = pieces_face(
        false,
        vec![circle(-FRAC_PI_2, true), vec![arc(PI, 0.0, PI, false, 0.0)]],
    );
    for (brep, surface) in [
        (&two, &cylinder),
        (&three, &torus(MAJOR, MINOR)),
        (&half, &torus(MAJOR, MINOR)),
    ] {
        let (band, turns) = band(brep, surface).unwrap();
        assert_eq!(band, None);
        assert!(turns.is_empty());
    }
}
