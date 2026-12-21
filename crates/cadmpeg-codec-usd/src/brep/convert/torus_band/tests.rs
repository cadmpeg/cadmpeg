// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use super::super::{elliptic_arc, exact_points, Turns};
use super::tube_band;
use crate::brep::{
    AnalyticSurface, Brep, Catalog, EdgeRecord, FaceRecord, Form, Frame, LoopRecord,
    NurbsCurveRecord, OrientedEdgeRecord, SurfaceKind,
};

/// Distance from the torus center to the tube center.
const MAJOR: f64 = 10.0;
/// Tube radius.
const MINOR: f64 = 2.0;
/// Tolerance of the traced pcurves.
const TOLERANCE: f64 = 1e-7;
/// Agreement of a band end with the angle it covers, over the slack of a
/// parameter box.
const SLACK: f64 = 1e-5;

/// The torus about `z` through the origin with major radius `major` and
/// tube radius `minor`.
fn torus(major: f64, minor: f64) -> AnalyticSurface {
    AnalyticSurface {
        kind: SurfaceKind::Torus,
        frame: Frame {
            position: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            ref_direction: [1.0, 0.0, 0.0],
        },
        params: vec![major, minor],
        profile: None,
    }
}

/// The point of the standard torus at `(u, v)`.
fn on_torus(u: f64, v: f64) -> [f64; 3] {
    let radius = MAJOR + MINOR * v.cos();
    [radius * u.cos(), radius * u.sin(), MINOR * v.sin()]
}

/// One edge of a loop: its curve, its range, the record pcurve in the
/// direction of the oriented edge, and the orientation.
struct Piece {
    curve: NurbsCurveRecord<3>,
    range: [f64; 2],
    pcurve: NurbsCurveRecord<2>,
    orientation: bool,
}

fn line_pcurve(from: [f64; 2], to: [f64; 2]) -> NurbsCurveRecord<2> {
    NurbsCurveRecord {
        order: 2,
        points: vec![from, to],
        weights: vec![1.0, 1.0],
        knots: vec![0.0, 0.0, 1.0, 1.0],
        form: Form::Open,
    }
}

/// The arc of the circle at tube angle `v` over `u ∈ [start, end]`, run
/// toward +u or toward −u, with the line pcurve from `guide_start` in `u`.
fn arc(v: f64, start: f64, end: f64, toward_plus_u: bool, guide_start: f64) -> Piece {
    let radius = MAJOR + MINOR * v.cos();
    let (curve, _) = elliptic_arc(
        [0.0, 0.0, MINOR * v.sin()],
        [radius, 0.0, 0.0],
        [0.0, radius, 0.0],
        start,
        end,
    );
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

/// The whole circle at tube angle `v`, run toward +u or toward −u.
fn circle(v: f64, toward_plus_u: bool) -> Vec<Piece> {
    vec![arc(v, 0.0, TAU, toward_plus_u, 0.0)]
}

/// The polyline loop through the torus points `(u, middle + amplitude ·
/// sin 3u)` at 64 equal steps of `u`, run toward +u or toward −u, with the
/// polyline pcurve through the same `(u, v)`.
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

/// One face whose loops are `loops`, as a B-rep that is also its own
/// converted form.
fn face(same_sense: bool, loops: Vec<Vec<Piece>>) -> Brep {
    let mut brep = Brep {
        faces: vec![FaceRecord {
            loops: (0..loops.len()).collect(),
            surface: (Catalog::Analytic, 0),
            same_sense,
            id: 0,
        }],
        ..Brep::default()
    };
    for pieces in loops {
        let mut uses = Vec::new();
        for piece in pieces {
            let index = brep.edges.len();
            brep.edges.push(EdgeRecord {
                vertices: [0, 0],
                curve: Some((Catalog::Nurbs, index)),
                range: piece.range,
                same_sense: true,
                tolerance: None,
            });
            brep.nurbs_curves.push(piece.curve);
            brep.nurbs_pcurves.push(piece.pcurve);
            brep.oriented_edges.push(OrientedEdgeRecord {
                edge: index,
                orientation: piece.orientation,
                pcurve: Some((Catalog::Nurbs, index)),
            });
            uses.push(index);
        }
        brep.loops.push(LoopRecord {
            oriented_edges: uses,
            vertex: None,
            poles: Vec::new(),
        });
    }
    brep
}

fn band(brep: &Brep, surface: &AnalyticSurface) -> Result<(Option<[f64; 2]>, Turns), String> {
    tube_band(brep, 0, surface, brep, TOLERANCE, Vec::new(), None)
}

fn assert_band(band: Option<[f64; 2]>, low: f64, high: f64) {
    let [got_low, got_high] = band.expect("a band");
    assert!((got_low - low).abs() <= SLACK, "{band:?}");
    assert!((got_high - high).abs() <= SLACK, "{band:?}");
}

/// `turns` holds the shifts of `expected`, each oriented edge once, in any
/// order.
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

/// A reversed face lies right of its loops: below the circle at `−π/2` that
/// runs toward +u and above the circle at `π` that runs toward −u. The
/// circle at `−π/2` is the upper loop, a turn up at `3π/2`, and its oriented
/// edge takes that turn.
#[test]
fn the_loop_above_a_reversed_band_moves_a_turn_up() {
    let brep = face(false, vec![circle(-FRAC_PI_2, true), circle(PI, false)]);
    let (band, turns) = band(&brep, &torus(MAJOR, MINOR)).unwrap();
    assert_band(band, PI, 1.5 * PI);
    assert_turns(&turns, &[(0, [0.0, TAU])]);
}

/// A forward face lies left of its loops, so the same band takes loops that
/// run the other way.
#[test]
fn the_loop_above_a_forward_band_moves_a_turn_up() {
    let brep = face(true, vec![circle(PI, true), circle(-FRAC_PI_2, false)]);
    let (band, turns) = band(&brep, &torus(MAJOR, MINOR)).unwrap();
    assert_band(band, PI, 1.5 * PI);
    assert_turns(&turns, &[(1, [0.0, TAU])]);
}

/// An upper loop more than a turn above the lower one moves a turn down.
#[test]
fn the_loop_more_than_a_turn_above_moves_a_turn_down() {
    let brep = face(true, vec![circle(0.0, true), circle(7.0, false)]);
    let (band, turns) = band(&brep, &torus(MAJOR, MINOR)).unwrap();
    assert_band(band, 0.0, 7.0 - TAU);
    assert_turns(&turns, &[(1, [0.0, -TAU])]);
}

/// The turn of the upper loop adds to the turns that join its exact
/// pcurves: the second half of a circle whose record pcurve starts a turn
/// back in `u` joins the first half a turn forward.
#[test]
fn the_turn_of_the_upper_loop_adds_to_its_joining_turns() {
    let upper = vec![
        arc(-FRAC_PI_2, 0.0, PI, true, 0.0),
        arc(-FRAC_PI_2, PI, TAU, true, -PI),
    ];
    let brep = face(false, vec![upper, circle(PI, false)]);
    let surface = torus(MAJOR, MINOR);
    let joining = exact_points(&brep, 0, &surface, &brep, TOLERANCE)
        .unwrap()
        .turns;
    assert_turns(&joining, &[(1, [TAU, 0.0])]);
    let (band, turns) = tube_band(&brep, 0, &surface, &brep, TOLERANCE, joining, None).unwrap();
    assert_band(band, PI, 1.5 * PI);
    assert_turns(&turns, &[(1, [TAU, TAU]), (0, [0.0, TAU])]);
}

/// A band between the lowest and highest `v` of its pcurves keeps their
/// range.
#[test]
fn a_band_between_its_pcurve_values_keeps_their_range() {
    let brep = face(true, vec![circle(-FRAC_PI_2, true), circle(PI, false)]);
    let (band, turns) = band(&brep, &torus(MAJOR, MINOR)).unwrap();
    assert_eq!(band, None);
    assert!(turns.is_empty());
}

/// Two loops that do not cross bound the band between them even where the
/// `v` range of one overlaps the `v` range of the other.
#[test]
fn loops_whose_v_ranges_overlap_keep_the_band_between_them() {
    let brep = face(true, vec![wave(0.0, 0.3, true), wave(0.4, 0.3, false)]);
    let (band, turns) = band(&brep, &torus(MAJOR, MINOR)).unwrap();
    assert_eq!(band, None);
    assert!(turns.is_empty());
}

/// Two loops with the face on the same side do not decide the band.
#[test]
fn loops_with_the_face_on_one_side_do_not_decide_the_band() {
    let brep = face(false, vec![circle(-FRAC_PI_2, true), circle(PI, true)]);
    let refused = band(&brep, &torus(MAJOR, MINOR)).unwrap_err();
    assert!(refused.contains("same side"), "{refused}");
}

/// Two loops on one circle with the face on both sides of it bound the
/// whole tube: the loop below the face moves a turn up.
#[test]
fn two_loops_on_one_circle_bound_the_whole_tube() {
    let brep = face(false, vec![circle(PI, true), circle(PI, false)]);
    let (band, turns) = band(&brep, &torus(MAJOR, MINOR)).unwrap();
    let [low, high] = band.expect("a band");
    assert_eq!([low, high], [PI, 3.0 * PI]);
    assert_turns(&turns, &[(0, [0.0, TAU])]);
}

/// Where the loops cross, the band still spans both loops, so their trim
/// curves lie on the written surface.
#[test]
fn the_band_of_loops_that_cross_spans_both_loops() {
    let brep = face(true, vec![wave(0.0, 0.3, true), circle(-6.1, false)]);
    let (band, _) = band(&brep, &torus(MAJOR, MINOR)).unwrap();
    let [low, high] = band.expect("a band");
    assert!(low <= -0.29 && high >= 0.29 && high - low < 1.0, "{band:?}");
    assert!(high >= -6.1 + TAU, "{band:?}");
}

/// A torus whose tube radius is not below its major radius has no outward
/// normal to take the side of the loops from.
#[test]
fn a_torus_with_no_outward_normal_does_not_decide_the_band() {
    let brep = face(false, vec![circle(-FRAC_PI_2, true), circle(PI, false)]);
    let refused = band(&brep, &torus(MINOR, MAJOR)).unwrap_err();
    assert!(refused.contains("outward normal"), "{refused}");
}

/// Faces other than one with two loops about the axis keep the range of
/// their pcurves: on a surface that is not a torus, with three loops, and
/// with a loop that travels half a turn of `u`.
#[test]
fn other_faces_keep_the_range_of_their_pcurves() {
    let mut cylinder = torus(MAJOR, MINOR);
    cylinder.kind = SurfaceKind::Cylinder;
    let two = face(false, vec![circle(-FRAC_PI_2, true), circle(PI, false)]);
    let three = face(
        false,
        vec![
            circle(-FRAC_PI_2, true),
            circle(PI, false),
            circle(0.0, true),
        ],
    );
    let half = face(
        false,
        vec![circle(-FRAC_PI_2, true), vec![arc(PI, 0.0, PI, false, 0.0)]],
    );
    for (brep, surface) in [
        (&two, &cylinder),
        (&three, &torus(MAJOR, MINOR)),
        (&half, &torus(MAJOR, MINOR)),
    ] {
        let (band, turns) = tube_band(brep, 0, surface, brep, TOLERANCE, Vec::new(), None).unwrap();
        assert_eq!(band, None);
        assert!(turns.is_empty());
    }
}
