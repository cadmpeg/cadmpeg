// SPDX-License-Identifier: Apache-2.0
//! The tube band of a torus face that two whole-turn circles bound.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cadmpeg_ir::geometry::analytic::TorusSurface;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::Sense;
use cadmpeg_ir::CadIr;

use super::circle_sheets::{circle_sheet, CircleLoop};
use crate::test_support::{assert_written_on, losses};

/// Distance from the torus center to the tube center.
const MAJOR: f64 = 10.0;
/// Tube radius.
const MINOR: f64 = 2.0;

/// Where a whole circle of the torus lies.
#[derive(Clone, Copy)]
enum Place {
    /// The circle about the axis at tube angle `v`; its parameter is `u`.
    Parallel(f64),
    /// The tube circle at angle `u` about the axis; its parameter is `−v`.
    Meridian(f64),
}

/// One loop of a face: one coedge on a whole circle of the torus.
#[derive(Clone, Copy)]
struct Circle {
    key: &'static str,
    place: Place,
    sense: Sense,
}

/// The loop of `circle`: its whole circle with the line pcurve of its
/// parameter.
fn circle_loop(circle: &Circle) -> CircleLoop {
    let Circle { key, place, sense } = *circle;
    match place {
        Place::Parallel(v) => CircleLoop {
            key,
            center: Point3::new(0.0, 0.0, MINOR * v.sin()),
            axis: Vector3::new(0.0, 0.0, 1.0),
            reference: Vector3::new(1.0, 0.0, 0.0),
            radius: MAJOR + MINOR * v.cos(),
            pcurve_origin: [0.0, v],
            pcurve_direction: [1.0, 0.0],
            sense,
        },
        Place::Meridian(u) => CircleLoop {
            key,
            center: Point3::new(MAJOR * u.cos(), MAJOR * u.sin(), 0.0),
            axis: Vector3::new(-u.sin(), u.cos(), 0.0),
            reference: Vector3::new(u.cos(), u.sin(), 0.0),
            radius: MINOR,
            pcurve_origin: [u, 0.0],
            pcurve_direction: [0.0, -1.0],
            sense,
        },
    }
}

/// A sheet with one face on the torus about `z` through the origin, with
/// major radius [`MAJOR`] and tube radius [`MINOR`]. Each loop is one
/// coedge on a whole circle, with the line pcurve of the circle's parameter
/// over the edge range `t ∈ [0, 2π]`, run in the coedge direction.
fn band(sense: Sense, circles: &[Circle]) -> CadIr {
    let surface = TorusSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        MAJOR,
        MINOR,
    )
    .unwrap();
    let circles: Vec<CircleLoop> = circles.iter().map(circle_loop).collect();
    circle_sheet(
        "torus-band",
        "Band",
        SolvedSurfaceGeometry::Torus(surface),
        sense,
        &circles,
    )
}

/// The area of the tube band from `v0` to `v1 > v0` over a whole turn of
/// `u`: `∫∫ r (R + r cos v) du dv`.
fn band_area(v0: f64, v1: f64) -> f64 {
    TAU * MINOR * (MAJOR * (v1 - v0) + MINOR * (v1.sin() - v0.sin()))
}

/// The face is written on the tube band from `v0` to `v1`.
fn assert_band_written(ir: &CadIr, v0: f64, v1: f64) {
    assert_written_on(ir, band_area(v0, v1), 1, [v0, v1]);
}

const BOTTOM: f64 = -FRAC_PI_2;
const INNER: f64 = PI;

fn parallel(key: &'static str, v: f64, sense: Sense) -> Circle {
    Circle {
        key,
        place: Place::Parallel(v),
        sense,
    }
}

/// A reversed face whose circle at `v = −π/2` runs toward +u and whose
/// circle at `v = π` runs toward −u lies right of both in `(u, v)`: on the
/// band from `π` to `3π/2`, not on the band between the two pcurve values
/// (spec usd.md §17.2).
#[test]
fn a_reversed_band_below_its_inner_circle_is_written_on_that_band() {
    let ir = band(
        Sense::Reversed,
        &[
            parallel("bottom", BOTTOM, Sense::Forward),
            parallel("inner", INNER, Sense::Reversed),
        ],
    );
    assert_band_written(&ir, INNER, BOTTOM + TAU);
}

/// The band does not depend on the order of the two loops.
#[test]
fn the_band_does_not_depend_on_the_order_of_its_loops() {
    let ir = band(
        Sense::Reversed,
        &[
            parallel("inner", INNER, Sense::Reversed),
            parallel("bottom", BOTTOM, Sense::Forward),
        ],
    );
    assert_band_written(&ir, INNER, BOTTOM + TAU);
}

/// A forward face lies left of its loops: with the circle at `v = −π/2`
/// running toward −u and the one at `v = π` toward +u, on the band from `π`
/// to `3π/2`.
#[test]
fn a_forward_band_left_of_loops_that_run_the_other_way_is_written_below_its_inner_circle() {
    let ir = band(
        Sense::Forward,
        &[
            parallel("bottom", BOTTOM, Sense::Reversed),
            parallel("inner", INNER, Sense::Forward),
        ],
    );
    assert_band_written(&ir, INNER, BOTTOM + TAU);
}

/// Where the loops bound the band between their pcurve values, the face is
/// written on that band, as from the range of its pcurves.
#[test]
fn a_band_between_its_pcurve_values_is_written_on_that_band() {
    let ir = band(
        Sense::Forward,
        &[
            parallel("bottom", BOTTOM, Sense::Forward),
            parallel("inner", INNER, Sense::Reversed),
        ],
    );
    assert_band_written(&ir, BOTTOM, INNER);
}

/// Two loops that both have the face on the side toward −v do not decide
/// its band, so the body is not written as a B-rep.
#[test]
fn a_band_whose_loops_have_it_on_the_same_side_is_not_written() {
    let ir = band(
        Sense::Reversed,
        &[
            parallel("bottom", BOTTOM, Sense::Forward),
            parallel("inner", INNER, Sense::Forward),
        ],
    );
    let losses = losses(&ir);
    assert!(
        losses
            .iter()
            .any(|(code, message)| code.ends_with("export.brep-not-written")
                && message.contains("tube band")),
        "{losses:?}"
    );
}

/// Two tube circles bound a sector of the torus about its axis, which keeps
/// the range of its pcurves.
#[test]
fn a_sector_between_two_tube_circles_keeps_the_range_of_its_pcurves() {
    let ir = band(
        Sense::Forward,
        &[
            Circle {
                key: "start",
                place: Place::Meridian(0.0),
                sense: Sense::Forward,
            },
            Circle {
                key: "end",
                place: Place::Meridian(FRAC_PI_2),
                sense: Sense::Reversed,
            },
        ],
    );
    assert_written_on(&ir, PI * PI * MAJOR * MINOR, 0, [0.0, FRAC_PI_2]);
}
