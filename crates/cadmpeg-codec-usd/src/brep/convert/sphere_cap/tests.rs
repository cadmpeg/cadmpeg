// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::{FRAC_PI_2, TAU};

use super::super::{elliptic_arc, exact_points, face_box, LoopTrace};
use super::pole_cap;
use crate::brep::{
    AnalyticSurface, Brep, Catalog, EdgeRecord, FaceRecord, Form, Frame, LoopRecord,
    NurbsCurveRecord, OrientedEdgeRecord, SurfaceKind,
};

/// Latitude of the loop of the caps.
const LATITUDE: f64 = -0.7;
/// Agreement of a cap end with the angle it covers, over the slack of a
/// parameter box.
const SLACK: f64 = 1e-5;
/// Tolerance of the traced pcurves.
const TOLERANCE: f64 = 1e-7;

fn sphere(radius: f64) -> AnalyticSurface {
    AnalyticSurface {
        kind: SurfaceKind::Sphere,
        frame: Frame {
            position: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            ref_direction: [1.0, 0.0, 0.0],
        },
        params: vec![radius],
        profile: None,
    }
}

/// A loop of one use whose traced pcurve runs from `start` to `end` in `u`
/// at latitude `v`.
fn parallel(use_: usize, v: f64, start: f64, end: f64) -> LoopTrace {
    LoopTrace {
        uses: vec![use_],
        ends: [[start, v], [end, v]],
        u_span: [start.min(end), start.max(end)],
        v_span: [v, v],
        pole: false,
    }
}

fn assert_cap(found: Option<[f64; 2]>, expected: [f64; 2]) {
    let found = found.expect("a cap");
    for (got, want) in found.into_iter().zip(expected) {
        assert!((got - want).abs() <= SLACK, "{found:?} {expected:?}");
    }
}

#[test]
fn a_loop_toward_plus_u_has_an_agreeing_face_toward_the_upper_pole() {
    let cap = pole_cap(0, &sphere(1.0), true, &[parallel(0, LATITUDE, 0.0, TAU)]).unwrap();
    assert_cap(cap, [LATITUDE, FRAC_PI_2]);
}

#[test]
fn a_loop_toward_minus_u_has_an_agreeing_face_toward_the_lower_pole() {
    let cap = pole_cap(0, &sphere(1.0), true, &[parallel(0, LATITUDE, TAU, 0.0)]).unwrap();
    assert_cap(cap, [-FRAC_PI_2, LATITUDE]);
}

#[test]
fn a_loop_toward_plus_u_has_an_opposed_face_toward_the_lower_pole() {
    let cap = pole_cap(0, &sphere(1.0), false, &[parallel(0, LATITUDE, 0.0, TAU)]).unwrap();
    assert_cap(cap, [-FRAC_PI_2, LATITUDE]);
}

#[test]
fn a_loop_toward_minus_u_has_an_opposed_face_toward_the_upper_pole() {
    let cap = pole_cap(0, &sphere(1.0), false, &[parallel(0, LATITUDE, TAU, 0.0)]).unwrap();
    assert_cap(cap, [LATITUDE, FRAC_PI_2]);
}

#[test]
fn a_hole_that_goes_no_turn_keeps_the_cap() {
    let mut hole = parallel(1, 0.3, 1.0, 1.0);
    hole.u_span = [0.9, 1.1];
    hole.v_span = [0.2, 0.4];
    let cap = pole_cap(
        0,
        &sphere(1.0),
        true,
        &[parallel(0, LATITUDE, 0.0, TAU), hole],
    )
    .unwrap();
    assert_cap(cap, [LATITUDE, FRAC_PI_2]);
}

#[test]
fn a_hole_below_an_upper_cap_keeps_the_range_of_its_pcurves() {
    let mut hole = parallel(1, -1.2, 1.0, 1.0);
    hole.v_span = [-1.4, -1.0];
    let loops = [parallel(0, LATITUDE, 0.0, TAU), hole];
    assert_eq!(pole_cap(0, &sphere(1.0), true, &loops), Ok(None));
}

#[test]
fn a_hole_above_a_lower_cap_keeps_the_range_of_its_pcurves() {
    let mut hole = parallel(1, 0.2, 1.0, 1.0);
    hole.v_span = [0.0, 0.4];
    let loops = [parallel(0, LATITUDE, TAU, 0.0), hole];
    assert_eq!(pole_cap(0, &sphere(1.0), true, &loops), Ok(None));
}

#[test]
fn a_face_with_no_loop_around_the_axis_keeps_the_range_of_its_pcurves() {
    let mut hole = parallel(0, 0.3, 1.0, 1.0);
    hole.v_span = [0.2, 0.4];
    assert_eq!(pole_cap(0, &sphere(1.0), true, &[hole]), Ok(None));
}

/// A loop within `1e-5` turns of one turn of `u` and of its start `v` goes
/// around the axis; one twice that far does not (spec usd.md §17.2).
#[test]
fn a_loop_goes_around_the_axis_within_the_full_turn_tolerance() {
    let near = TAU * (1.0 + 0.5e-5);
    let far = TAU * (1.0 + 2e-5);
    let cap = pole_cap(0, &sphere(1.0), true, &[parallel(0, LATITUDE, 0.0, near)]).unwrap();
    assert_cap(cap, [LATITUDE, FRAC_PI_2]);
    let loops = [parallel(0, LATITUDE, 0.0, far)];
    assert_eq!(pole_cap(0, &sphere(1.0), true, &loops), Ok(None));
    let mut rising = parallel(0, LATITUDE, 0.0, TAU);
    rising.ends[1][1] = LATITUDE + TAU * 0.5e-5;
    rising.v_span[1] = rising.ends[1][1];
    let cap = pole_cap(0, &sphere(1.0), true, &[rising]).unwrap();
    assert_cap(cap, [LATITUDE, FRAC_PI_2]);
    let mut climbing = parallel(0, LATITUDE, 0.0, TAU);
    climbing.ends[1][1] = LATITUDE + TAU * 2e-5;
    climbing.v_span[1] = climbing.ends[1][1];
    assert_eq!(pole_cap(0, &sphere(1.0), true, &[climbing]), Ok(None));
}

#[test]
fn two_loops_around_the_axis_keep_the_range_of_their_pcurves() {
    let loops = [parallel(0, LATITUDE, 0.0, TAU), parallel(1, 0.4, TAU, 0.0)];
    assert_eq!(pole_cap(0, &sphere(1.0), true, &loops), Ok(None));
}

#[test]
fn a_loop_with_a_pole_keeps_the_range_of_its_pcurves() {
    let mut loop_ = parallel(0, LATITUDE, 0.0, TAU);
    loop_.pole = true;
    assert_eq!(pole_cap(0, &sphere(1.0), true, &[loop_]), Ok(None));
}

#[test]
fn a_loop_that_goes_no_whole_turn_keeps_the_range_of_its_pcurves() {
    let loops = [parallel(0, LATITUDE, 0.0, 0.5 * TAU)];
    assert_eq!(pole_cap(0, &sphere(1.0), true, &loops), Ok(None));
}

#[test]
fn a_loop_that_ends_at_another_latitude_keeps_the_range_of_its_pcurves() {
    let mut loop_ = parallel(0, LATITUDE, 0.0, TAU);
    loop_.ends[1][1] = 0.1;
    loop_.v_span = [LATITUDE, 0.1];
    assert_eq!(pole_cap(0, &sphere(1.0), true, &[loop_]), Ok(None));
}

#[test]
fn a_face_on_another_surface_keeps_the_range_of_its_pcurves() {
    let cylinder = AnalyticSurface {
        kind: SurfaceKind::Cylinder,
        ..sphere(1.0)
    };
    let loops = [parallel(0, LATITUDE, 0.0, TAU)];
    assert_eq!(pole_cap(0, &cylinder, true, &loops), Ok(None));
}

#[test]
fn a_sphere_without_a_positive_radius_does_not_decide_the_cap() {
    let loops = [parallel(0, LATITUDE, 0.0, TAU)];
    let error = pole_cap(3, &sphere(0.0), true, &loops).unwrap_err();
    assert!(error.contains("pole cap of sphere face 3"), "{error}");
}

/// The point of the unit sphere at `(u, v)`.
fn on_sphere(u: f64, v: f64) -> [f64; 3] {
    [v.cos() * u.cos(), v.cos() * u.sin(), v.sin()]
}

/// One loop of one edge: its curve, its range, the record pcurve in the
/// direction of the oriented edge, and the orientation.
struct Piece {
    curve: NurbsCurveRecord<3>,
    range: [f64; 2],
    pcurve: NurbsCurveRecord<2>,
    orientation: bool,
}

/// The polyline through `points` with knots at equal steps.
fn polyline<const N: usize>(points: Vec<[f64; N]>) -> NurbsCurveRecord<N> {
    let count = u32::try_from(points.len() - 1).unwrap();
    let knots = std::iter::once(0.0)
        .chain((0..=count).map(|index| f64::from(index) / f64::from(count)))
        .chain(std::iter::once(1.0))
        .collect();
    NurbsCurveRecord {
        order: 2,
        weights: vec![1.0; points.len()],
        points,
        knots,
        form: Form::Open,
    }
}

/// The whole circle of the unit sphere at latitude `v`, run toward +u or
/// toward −u, with the line pcurve of its parameter.
fn rim(v: f64, toward_plus_u: bool) -> Piece {
    let radius = v.cos();
    let (curve, _) = elliptic_arc(
        [0.0, 0.0, v.sin()],
        [radius, 0.0, 0.0],
        [0.0, radius, 0.0],
        0.0,
        TAU,
    );
    let ends = [[0.0, v], [TAU, v]];
    let pcurve = if toward_plus_u {
        polyline(ends.to_vec())
    } else {
        polyline(ends.iter().rev().copied().collect())
    };
    Piece {
        curve,
        range: [0.0, TAU],
        pcurve,
        orientation: toward_plus_u,
    }
}

/// The polyline loop through the sphere points `(u0 + r cos t, v0 − r sin t)`
/// at 64 equal steps of `t`, clockwise in `(u, v)` as an inner loop of a
/// face whose sense agrees with the sphere runs, with the polyline pcurve
/// through the same `(u, v)`.
fn hole(u0: f64, v0: f64, r: f64) -> Piece {
    let count = 64;
    let samples: Vec<[f64; 2]> = (0..=count)
        .map(|index| {
            let t = TAU * f64::from(index) / f64::from(count);
            [u0 + r * t.cos(), v0 - r * t.sin()]
        })
        .collect();
    Piece {
        curve: polyline(samples.iter().map(|uv| on_sphere(uv[0], uv[1])).collect()),
        range: [0.0, 1.0],
        pcurve: polyline(samples),
        orientation: true,
    }
}

/// One face on the unit sphere whose loops are each one piece, as a B-rep
/// that is also its own converted form.
fn face(same_sense: bool, loops: Vec<Piece>) -> Brep {
    let mut brep = Brep {
        faces: vec![FaceRecord {
            loops: (0..loops.len()).collect(),
            surface: (Catalog::Analytic, 0),
            same_sense,
            id: 0,
        }],
        ..Brep::default()
    };
    for (index, piece) in loops.into_iter().enumerate() {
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
        brep.loops.push(LoopRecord {
            oriented_edges: vec![index],
            vertex: None,
            poles: Vec::new(),
        });
    }
    brep
}

/// The cap of the traced loops of `brep` is `expected` and holds the `v`
/// range of its hole.
fn assert_traced_cap(brep: &Brep, expected: [f64; 2]) {
    let exact = exact_points(brep, 0, &sphere(1.0), brep, TOLERANCE).expect("traced loops");
    let cap = pole_cap(0, &sphere(1.0), brep.faces[0].same_sense, &exact.loops).unwrap();
    assert_cap(cap, expected);
    let [low, high] = cap.unwrap();
    let hole = &exact.loops[1];
    assert!(
        low < hole.v_span[0] && hole.v_span[1] < high,
        "{cap:?} {:?}",
        hole.v_span
    );
}

#[test]
fn a_traced_hole_lies_in_the_upper_cap() {
    let brep = face(true, vec![rim(LATITUDE, true), hole(1.0, 0.5, 0.2)]);
    assert_traced_cap(&brep, [LATITUDE, FRAC_PI_2]);
}

#[test]
fn a_traced_hole_lies_in_the_lower_cap() {
    let brep = face(true, vec![rim(LATITUDE, false), hole(1.0, -1.2, 0.2)]);
    assert_traced_cap(&brep, [-FRAC_PI_2, LATITUDE]);
}

/// The `v` range that [`face_box`] gives the one face of `brep`.
fn latitude_box(brep: &Brep) -> [f64; 2] {
    face_box(brep, 0, &sphere(1.0), brep, TOLERANCE).unwrap().0[1]
}

#[test]
fn the_box_of_a_traced_cap_reaches_its_pole() {
    let brep = face(true, vec![rim(LATITUDE, true), hole(1.0, 0.5, 0.2)]);
    assert_cap(Some(latitude_box(&brep)), [LATITUDE, FRAC_PI_2]);
}

/// A face that lists a loop the B-rep does not hold keeps the range of the
/// pcurves of the loops it has.
#[test]
fn a_face_with_a_missing_loop_keeps_the_range_of_its_pcurves() {
    let mut brep = face(true, vec![rim(LATITUDE, true)]);
    brep.faces[0].loops.push(7);
    assert_cap(Some(latitude_box(&brep)), [LATITUDE, LATITUDE]);
}
