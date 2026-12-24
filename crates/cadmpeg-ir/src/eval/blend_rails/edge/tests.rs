// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use super::BlendEdge;
use crate::eval::blend_rails::tests::{turned, AROUND, ORIGIN, RESOLUTION, X, Z};
use crate::eval::blend_rails::Unproven;
use crate::geometry::analytic::CircleCurve;
use crate::math::Point3;

fn arc(from: f64, to: f64) -> Result<BlendEdge, Unproven> {
    let circle = CircleCurve::try_new(ORIGIN, Z, X, AROUND).unwrap();
    let [start, end] = [from, to].map(|angle| turned(AROUND, angle, 0.0));
    BlendEdge::arc(&circle, start, end, RESOLUTION)
}

#[test]
fn a_line_without_a_length_is_no_edge() {
    let point = Point3::new(1.0, 2.0, 3.0);
    assert!(BlendEdge::line(point, point).is_none());
    assert!(BlendEdge::line(point, Point3::new(f64::NAN, 0.0, 0.0)).is_none());
    assert!(BlendEdge::line(point, Point3::new(1.0, 2.0, 4.0)).is_some());
}

#[test]
fn a_whole_circle_has_no_end() {
    assert_eq!(arc(1.0, 1.0).unwrap_err(), Unproven::ClosedEdge);
}

#[test]
fn an_arc_ends_on_its_circle() {
    let circle = CircleCurve::try_new(ORIGIN, Z, X, AROUND).unwrap();
    let start = turned(AROUND, 0.0, 0.0);
    for end in [turned(AROUND, 1.0, 0.1), turned(AROUND + 0.1, 1.0, 0.0)] {
        let edge = BlendEdge::arc(&circle, start, end, RESOLUTION);
        assert_eq!(edge.unwrap_err(), Unproven::EdgeUnread);
    }
}

#[test]
fn an_arc_runs_on_the_side_of_a_point_that_it_passes() {
    let edge = arc(0.0, FRAC_PI_2).unwrap();
    for (through, length) in [(FRAC_PI_4, FRAC_PI_2), (PI, 1.5 * PI)] {
        let through = turned(AROUND, through, 0.0);
        let section = edge.section(Some(through)).unwrap();
        assert!((section.length() - AROUND * length).abs() < 1.0e-9);
        let start = section.sample(edge.start());
        let end = section.sample(edge.end());
        assert!(start.station.abs() < 1.0e-9);
        assert!((end.station - section.length()).abs() < 1.0e-9);
    }
}

#[test]
fn a_point_before_the_start_of_an_arc_has_a_negative_position() {
    let edge = arc(0.0, FRAC_PI_2).unwrap();
    let section = edge.section(None).unwrap();
    let before = section.sample(turned(AROUND - 1.0, -0.01, 2.0));
    assert!((before.station + 0.01 * AROUND).abs() < 1.0e-9);
    assert!((before.point[0] - (AROUND - 1.0)).abs() < 1.0e-9);
    assert!((before.point[1] - 2.0).abs() < 1.0e-9);
}

/// The points of a circle beside the arc, at each degree from `from` to `to`.
fn rail(from: u16, to: u16) -> Vec<Point3> {
    (from..=to)
        .map(|degree| turned(AROUND - 1.0, f64::from(degree).to_radians(), 0.0))
        .collect()
}

#[test]
fn an_arc_runs_where_the_rails_cover_it() {
    let edge = arc(FRAC_PI_2, PI).unwrap();
    let length = |rails: &[&[Point3]]| edge.section_beside(rails).map(|arc| arc.length());
    let (before, own, other) = (rail(0, 90), rail(90, 180), rail(180, 450));
    for (rails, sweep) in [
        ([&before[..], &own[..]], FRAC_PI_2),
        ([&own[..], &before[..]], FRAC_PI_2),
        ([&before[..], &other[..]], 1.5 * PI),
    ] {
        assert!((length(&rails).unwrap() - AROUND * sweep).abs() < 1.0e-9);
    }
    let both = length(&[&own[..], &other[..]]);
    assert_eq!(both.unwrap_err(), Unproven::BothArcs);
}
