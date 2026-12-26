// SPDX-License-Identifier: Apache-2.0
//! The pole cap of a sphere face that one circle about the axis bounds.

use std::f64::consts::{FRAC_PI_2, TAU};

use cadmpeg_ir::geometry::analytic::SphereSurface;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::Sense;
use cadmpeg_ir::CadIr;

use super::circle_sheets::{circle_sheet, CircleLoop};
use crate::test_support::assert_written_on;

const RADIUS: f64 = 5.0;
const LATITUDE: f64 = -0.7;

#[derive(Clone, Copy)]
struct Parallel {
    key: &'static str,
    v: f64,
    sense: Sense,
}

fn sheet(sense: Sense, parallels: &[Parallel]) -> CadIr {
    let surface = SphereSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        RADIUS,
    )
    .unwrap();
    let circles: Vec<CircleLoop> = parallels
        .iter()
        .map(|parallel| CircleLoop {
            key: parallel.key,
            center: Point3::new(0.0, 0.0, RADIUS * parallel.v.sin()),
            axis: Vector3::new(0.0, 0.0, 1.0),
            reference: Vector3::new(1.0, 0.0, 0.0),
            radius: RADIUS * parallel.v.cos(),
            pcurve_origin: [0.0, parallel.v],
            pcurve_direction: [1.0, 0.0],
            sense: parallel.sense,
        })
        .collect();
    circle_sheet(
        "sphere-cap",
        "Cap",
        SolvedSurfaceGeometry::Sphere(surface),
        sense,
        &circles,
    )
}

fn zone_area(v0: f64, v1: f64) -> f64 {
    TAU * RADIUS * RADIUS * (v1.sin() - v0.sin())
}

fn assert_zone_written(ir: &CadIr, v0: f64, v1: f64) {
    assert_written_on(ir, zone_area(v0, v1), 1, [v0, v1]);
}

fn parallel(key: &'static str, v: f64, sense: Sense) -> Parallel {
    Parallel { key, v, sense }
}

/// A forward face whose circle runs toward +u lies left of it in `(u, v)`:
/// on the cap from the circle to the upper pole (spec usd.md §17.2).
#[test]
fn a_forward_cap_left_of_its_circle_is_written_up_to_the_upper_pole() {
    let ir = sheet(Sense::Forward, &[parallel("rim", LATITUDE, Sense::Forward)]);
    assert_zone_written(&ir, LATITUDE, FRAC_PI_2);
}

#[test]
fn a_forward_cap_left_of_a_reversed_circle_is_written_down_to_the_lower_pole() {
    let ir = sheet(
        Sense::Forward,
        &[parallel("rim", LATITUDE, Sense::Reversed)],
    );
    assert_zone_written(&ir, -FRAC_PI_2, LATITUDE);
}

#[test]
fn a_reversed_cap_right_of_its_circle_is_written_down_to_the_lower_pole() {
    let ir = sheet(
        Sense::Reversed,
        &[parallel("rim", LATITUDE, Sense::Forward)],
    );
    assert_zone_written(&ir, -FRAC_PI_2, LATITUDE);
}

#[test]
fn a_reversed_cap_right_of_a_reversed_circle_is_written_up_to_the_upper_pole() {
    let ir = sheet(
        Sense::Reversed,
        &[parallel("rim", LATITUDE, Sense::Reversed)],
    );
    assert_zone_written(&ir, LATITUDE, FRAC_PI_2);
}

#[test]
fn a_zone_between_two_circles_is_written_between_them() {
    let ir = sheet(
        Sense::Forward,
        &[
            parallel("lower", LATITUDE, Sense::Forward),
            parallel("upper", 0.4, Sense::Reversed),
        ],
    );
    assert_zone_written(&ir, LATITUDE, 0.4);
}
