// SPDX-License-Identifier: Apache-2.0
//! Conic branches selected by stored display samples.

use crate::test_support::test_geometry::circle_curve;
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use cadmpeg_ir::geometry::analytic::EllipseCurve;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point3, Vector3};

use super::sampled_conic_branch;

const RADIUS: f64 = 5.0;

fn on_circle(angle: f64) -> Point3 {
    Point3::new(RADIUS * angle.cos(), RADIUS * angle.sin(), 0.0)
}

fn circle() -> CurveGeometry {
    circle_curve(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        RADIUS,
    )
}

fn axis_z(conic: &CurveGeometry) -> f64 {
    match conic {
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) => {
            circle.frame().axis().as_raw().z
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)) => {
            ellipse.frame().axis().as_raw().z
        }
        _ => panic!("conic carrier"),
    }
}

#[test]
fn samples_select_the_arc_that_they_follow() {
    let ends = [on_circle(0.0), on_circle(FRAC_PI_2)];
    let (short, range) =
        sampled_conic_branch(&circle(), ends, &[on_circle(FRAC_PI_4)]).expect("quarter arc");
    assert!((axis_z(&short) - 1.0).abs() < 1e-12);
    assert!((range[1] - range[0] - FRAC_PI_2).abs() < 1e-12);

    let long_way = [-1.0, -2.0, -3.0, -4.0].map(on_circle);
    let (long, range) =
        sampled_conic_branch(&circle(), ends, &long_way).expect("three-quarter arc");
    assert!((axis_z(&long) + 1.0).abs() < 1e-12);
    assert!((range[1] - range[0] - 3.0 * FRAC_PI_2).abs() < 1e-12);
}

#[test]
fn a_row_without_interior_samples_selects_only_a_short_arc() {
    let ends = [on_circle(0.0), on_circle(FRAC_PI_4)];
    let (_, range) = sampled_conic_branch(&circle(), ends, &[]).expect("short arc");
    assert!((range[1] - range[0] - FRAC_PI_4).abs() < 1e-12);
    for end in [2.0, PI, 4.0] {
        assert!(sampled_conic_branch(&circle(), [on_circle(0.0), on_circle(end)], &[]).is_none());
    }
}

#[test]
fn samples_that_do_not_follow_one_arc_select_none() {
    let ends = [on_circle(0.0), on_circle(PI)];
    let off_circle = Point3::new(0.0, RADIUS + 0.01, 0.0);
    let off_plane = Point3::new(0.0, RADIUS, 0.01);
    for samples in [
        vec![on_circle(FRAC_PI_2), on_circle(-FRAC_PI_2)],
        vec![on_circle(2.5), on_circle(1.0), on_circle(2.0)],
        vec![off_circle],
        vec![off_plane],
    ] {
        assert!(sampled_conic_branch(&circle(), ends, &samples).is_none());
    }
    assert!(sampled_conic_branch(&circle(), [ends[0], ends[0]], &[on_circle(1.0)]).is_none());
}

#[test]
fn samples_select_an_ellipse_arc() {
    let ellipse = EllipseCurve::try_new(
        Point3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        3.0,
        2.0,
    )
    .expect("ellipse");
    let point = |angle: f64| Point3::new(1.0 + 3.0 * angle.cos(), 2.0 * angle.sin(), 0.0);
    let (_, range) = sampled_conic_branch(
        &CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)),
        [point(0.5), point(1.5)],
        &[-0.5, -1.5, -2.5, -3.5].map(point),
    )
    .expect("long ellipse arc");
    assert!((range[1] - range[0] - (2.0 * PI - 1.0)).abs() < 1e-12);
}

#[test]
fn a_quarter_turn_step_with_rounded_ends_selects_its_arc() {
    let slack = super::ANALYTIC_CURVE_ENDPOINT_TOLERANCE / RADIUS;
    let quarter = FRAC_PI_2 + 0.5 * slack;
    let (_, range) = sampled_conic_branch(&circle(), [on_circle(0.0), on_circle(quarter)], &[])
        .expect("one quarter-turn segment");
    assert!((range[1] - range[0] - quarter).abs() < 1e-12);

    let ends = [on_circle(0.0), on_circle(2.0 * quarter)];
    let (_, range) =
        sampled_conic_branch(&circle(), ends, &[on_circle(quarter)]).expect("two segments");
    assert!((range[1] - range[0] - 2.0 * quarter).abs() < 1e-12);

    let past = [on_circle(0.0), on_circle(FRAC_PI_2 + 2.0 * slack)];
    assert!(sampled_conic_branch(&circle(), past, &[]).is_none());
}

#[test]
fn ends_admit_the_edge_tolerance_limit_while_interior_samples_keep_the_endpoint_tolerance() {
    let off = 0.0035;
    let beyond = super::EDGE_TOLERANCE_LIMIT_MM + 1.0e-3;
    let mid = on_circle(FRAC_PI_4);
    let end_at = |radial: f64, axial: f64| Point3::new(0.0, RADIUS + radial, axial);

    for end in [end_at(off, 0.0), end_at(0.0, off)] {
        let (_, range) =
            sampled_conic_branch(&circle(), [on_circle(0.0), end], &[mid]).expect("short arc");
        assert!((range[1] - range[0] - FRAC_PI_2).abs() < 1.0e-12);
    }

    for end in [end_at(beyond, 0.0), end_at(0.0, beyond)] {
        assert!(sampled_conic_branch(&circle(), [on_circle(0.0), end], &[mid]).is_none());
    }

    let radial_sample = Point3::new(
        (RADIUS + off) * FRAC_PI_4.cos(),
        (RADIUS + off) * FRAC_PI_4.sin(),
        0.0,
    );
    let axial_sample = Point3::new(mid.x, mid.y, off);
    for sample in [radial_sample, axial_sample] {
        assert!(
            sampled_conic_branch(&circle(), [on_circle(0.0), on_circle(FRAC_PI_2)], &[sample])
                .is_none()
        );
    }
}
