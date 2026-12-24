// SPDX-License-Identifier: Apache-2.0
//! Faces with an edge that has no curve, on a side of the domain that is one
//! point of the surface.

use std::f64::consts::{FRAC_PI_2, TAU};

use cadmpeg_ir::geometry::analytic::{CircleCurve, SphereSurface};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::{CoedgeId, FaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{FaceLoops, Sense};
use cadmpeg_ir::CadIr;

use super::face_records::{
    bilinear_patch, push_coedge, push_corners, push_face, push_line_pcurve, push_loop,
    push_point_side, push_polygon_side, push_side, push_surface,
};
use super::{area, AREA_TOLERANCE, FACETED_AREA_RATIO};
use crate::{CoedgeTrace, FaceMesh, Options, Tessellator};

const RADIUS: f64 = 6.0;
/// Latitude of the upper side of a [`patch_at_the_pole`].
const TOP: f64 = -0.4;
/// Agreement of two parameters that name one place.
const PARAMETER_TOLERANCE: f64 = 1e-12;

/// The part of a sphere between its south pole and the latitude `TOP`, and
/// between the longitudes `west` and `east`. The sphere has a turned frame
/// away from the origin, where each coordinate is rounded. The loop starts at
/// side `first` of the pole edge, the east meridian, the upper side and the
/// west meridian; the two meridians of a whole turn are one edge. The use of
/// the pole edge states no range. The other sides have a pcurve where
/// `trimmed` holds.
fn patch_at_the_pole([west, east]: [f64; 2], first: usize, trimmed: bool) -> (CadIr, FaceId) {
    let center = Point3::new(44.1, -56.3, -34.7);
    let [x, y, axis] = [[3.0, -6.0, 2.0], [2.0, 3.0, 6.0], [-6.0, -2.0, 3.0]]
        .map(|[x, y, z]| Vector3::new(x / 7.0, y / 7.0, z / 7.0));
    let radial = |u: f64| {
        Vector3::new(
            x.x * u.cos() + y.x * u.sin(),
            x.y * u.cos() + y.y * u.sin(),
            x.z * u.cos() + y.z * u.sin(),
        )
    };
    let place = |u: f64, v: f64| {
        center
            .translated(radial(u), RADIUS * v.cos())
            .translated(axis, RADIUS * v.sin())
    };
    let circle = |center: Point3, axis: Vector3, start: Vector3, radius: f64| {
        SolvedCurveGeometry::Circle(CircleCurve::try_new(center, axis, start, radius).unwrap())
    };
    let meridian = |u: f64| circle(center, radial(u).cross(axis), radial(u), RADIUS);
    let latitudes = [-FRAC_PI_2, TOP];
    let whole = east - west == TAU;

    let mut ir = CadIr::empty();
    let sphere = SphereSurface::try_new(center, axis, x, RADIUS).unwrap();
    push_surface(&mut ir, "sphere", SolvedSurfaceGeometry::Sphere(sphere));
    push_corners(
        &mut ir,
        &[place(west, -FRAC_PI_2), place(west, TOP), place(east, TOP)],
    );
    let pole = push_point_side(&mut ir, "pole", "patch", "0");
    push_line_pcurve(&mut ir, "pole", [0.0, -FRAC_PI_2], [1.0, 0.0], None);
    let down = push_side(
        &mut ir,
        "west",
        "patch",
        meridian(west),
        latitudes,
        [0, 1],
        Sense::Reversed,
    );
    let up = if whole {
        push_coedge(&mut ir, "east", "patch", "west", Sense::Forward)
    } else {
        push_side(
            &mut ir,
            "east",
            "patch",
            meridian(east),
            latitudes,
            [0, 2],
            Sense::Forward,
        )
    };
    let back = push_side(
        &mut ir,
        "top",
        "patch",
        circle(
            center.translated(axis, RADIUS * TOP.sin()),
            axis,
            radial(west),
            RADIUS * TOP.cos(),
        ),
        [0.0, east - west],
        [1, if whole { 1 } else { 2 }],
        Sense::Reversed,
    );
    if trimmed {
        let [low, high] = latitudes;
        push_line_pcurve(&mut ir, "west", [west, 0.0], [0.0, 1.0], Some([high, low]));
        push_line_pcurve(&mut ir, "east", [east, 0.0], [0.0, 1.0], Some([low, high]));
        let range = Some([east - west, 0.0]);
        push_line_pcurve(&mut ir, "top", [west, TOP], [1.0, 0.0], range);
    }
    let mut ring = vec![pole, up, back, down];
    ring.rotate_left(first);
    let loop_id = push_loop(&mut ir, "patch", "patch", ring);
    let loops = FaceLoops::classified(loop_id, Vec::new());
    let face = push_face(&mut ir, "patch", "sphere", Sense::Forward, loops);
    (ir, face)
}

/// The trace of the coedge `test:model:coedge#pole` of `mesh`, between the
/// traces before and after it.
fn pole_trace(mesh: &FaceMesh) -> [&CoedgeTrace; 3] {
    let count = mesh.coedges.len();
    let pole: CoedgeId = cadmpeg_test_support::model::id(CoedgeId::mint, "coedge", "pole");
    let at = mesh
        .coedges
        .iter()
        .position(|trace| trace.coedge == pole)
        .unwrap();
    [at + count - 1, at, at + 1].map(|at| &mesh.coedges[at % count])
}

/// Checks that the pole edge of `mesh` holds parameter `across` and runs over
/// `width` of the other one, from the trace before it to the trace after it.
#[track_caller]
fn assert_spans_the_pole(mesh: &FaceMesh, across: usize, width: f64) {
    let [before, pole, after] = pole_trace(mesh);
    let (first, last) = (pole.uv[0], pole.uv[pole.uv.len() - 1]);
    assert!(pole.uv.iter().all(|uv| uv[across] == first[across]));
    let along = 1 - across;
    assert!((last[along] - first[along] - width).abs() < PARAMETER_TOLERANCE);
    for axis in 0..2 {
        let end = before.uv[before.uv.len() - 1][axis];
        assert!((first[axis] - end).abs() < PARAMETER_TOLERANCE);
        assert!((last[axis] - after.uv[0][axis]).abs() < PARAMETER_TOLERANCE);
    }
}

#[test]
fn a_pole_edge_runs_along_the_pole_between_the_meridians_that_meet_there() {
    for [west, east] in [[0.0, TAU], [0.3, 1.9], [-2.0, 2.5]] {
        for first in 0..4 {
            for trimmed in [false, true] {
                let (ir, face) = patch_at_the_pole([west, east], first, trimmed);
                let mesh = Tessellator::new(&ir, Options::default())
                    .face(&face)
                    .unwrap();
                let [_, pole, _] = pole_trace(&mesh);
                assert!((pole.uv[0][1] + FRAC_PI_2).abs() < PARAMETER_TOLERANCE);
                assert_spans_the_pole(&mesh, 1, east - west);
                let expected = RADIUS * RADIUS * (east - west) * (1.0 + TOP.sin());
                assert!((area(&mesh) - expected).abs() <= FACETED_AREA_RATIO * expected);
            }
        }
    }
}

/// The planar triangle `A(0,0,0) B(1,0,0) C(0,1,0)` as a bilinear patch whose
/// row `u = 0` is `A`, bounded by its three sides and an edge at `A`.
#[test]
fn a_pole_edge_on_a_collapsed_pole_row_runs_along_that_row() {
    let corners = [
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(0.0, 1.0, 0.0),
    ];
    for first in 0..4 {
        let mut ir = CadIr::empty();
        let patch = bilinear_patch([[corners[0], corners[0]], [corners[1], corners[2]]]);
        push_surface(&mut ir, "patch", patch);
        push_corners(&mut ir, &corners);
        let mut ring: Vec<_> = (0..3)
            .map(|side| push_polygon_side(&mut ir, "triangle", &corners, side))
            .collect();
        ring.push(push_point_side(&mut ir, "pole", "triangle", "0"));
        ring.rotate_left(first);
        let loop_id = push_loop(&mut ir, "triangle", "triangle", ring);
        let loops = FaceLoops::classified(loop_id, Vec::new());
        let face = push_face(&mut ir, "triangle", "patch", Sense::Forward, loops);
        let mesh = Tessellator::new(&ir, Options::default())
            .face(&face)
            .unwrap();
        let [_, pole, _] = pole_trace(&mesh);
        assert_eq!(pole.uv[0][0], 0.0);
        assert_spans_the_pole(&mesh, 0, -1.0);
        assert!((area(&mesh) - 0.5).abs() <= AREA_TOLERANCE);
    }
}

/// A whole sphere whose one loop runs along the north pole, down the seam,
/// along the south pole and up the seam, starting at side `first`. The pole
/// edges state their ranges where `stated` holds.
fn sphere_between_its_poles(first: usize, stated: bool) -> (CadIr, FaceId) {
    let center = Point3::new(0.0, 0.0, 0.0);
    let [x, axis] = [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0]].map(|[x, y, z]| Vector3::new(x, y, z));
    let mut ir = CadIr::empty();
    let sphere = SphereSurface::try_new(center, axis, x, RADIUS).unwrap();
    push_surface(&mut ir, "sphere", SolvedSurfaceGeometry::Sphere(sphere));
    push_corners(
        &mut ir,
        &[
            Point3::new(0.0, 0.0, -RADIUS),
            Point3::new(0.0, 0.0, RADIUS),
        ],
    );
    let seam = CircleCurve::try_new(center, Vector3::new(0.0, -1.0, 0.0), x, RADIUS).unwrap();
    let latitudes = [TAU - FRAC_PI_2, TAU + FRAC_PI_2];
    let north = push_point_side(&mut ir, "north", "whole", "1");
    let down = push_side(
        &mut ir,
        "down",
        "whole",
        SolvedCurveGeometry::Circle(seam),
        latitudes,
        [0, 1],
        Sense::Reversed,
    );
    let south = push_point_side(&mut ir, "south", "whole", "0");
    let up = push_coedge(&mut ir, "up", "whole", "down", Sense::Forward);
    let [low, high] = latitudes;
    let along = |range: [f64; 2]| stated.then_some(range);
    push_line_pcurve(
        &mut ir,
        "north",
        [0.0, FRAC_PI_2],
        [1.0, 0.0],
        along([TAU, 0.0]),
    );
    push_line_pcurve(
        &mut ir,
        "south",
        [0.0, -FRAC_PI_2],
        [1.0, 0.0],
        along([0.0, TAU]),
    );
    push_line_pcurve(&mut ir, "down", [0.0, -TAU], [0.0, 1.0], Some([high, low]));
    push_line_pcurve(&mut ir, "up", [TAU, -TAU], [0.0, 1.0], Some([low, high]));
    let mut ring = vec![north, down, south, up];
    ring.rotate_left(first);
    let loop_id = push_loop(&mut ir, "whole", "whole", ring);
    let loops = FaceLoops::classified(loop_id, Vec::new());
    let face = push_face(&mut ir, "whole", "sphere", Sense::Forward, loops);
    (ir, face)
}

#[test]
fn a_whole_sphere_between_two_pole_edges_is_covered_once() {
    for first in 0..4 {
        for stated in [false, true] {
            let (ir, face) = sphere_between_its_poles(first, stated);
            let mesh = Tessellator::new(&ir, Options::default())
                .face(&face)
                .unwrap();
            let expected = 2.0 * TAU * RADIUS * RADIUS;
            let area = area(&mesh);
            assert!(
                (area - expected).abs() <= FACETED_AREA_RATIO * expected,
                "{first} {stated}: {area} {:?}",
                mesh.coedges
                    .iter()
                    .map(|trace| (trace.uv.first().copied(), trace.uv.last().copied()))
                    .collect::<Vec<_>>()
            );
        }
    }
}
