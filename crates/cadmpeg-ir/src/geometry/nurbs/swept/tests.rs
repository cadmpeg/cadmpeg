// SPDX-License-Identifier: Apache-2.0
use crate::eval::admission::EvaluationAdmission::Standard;
use crate::eval::decode::{nurbs_curve_point_at, nurbs_surface_point};
use crate::geometry::nurbs::arc::RationalArc;
use crate::geometry::nurbs::{NurbsCurve, NurbsSurface};
use crate::math::{Point3, Vector3};
use crate::scalar::UnitVector3;
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4, PI, TAU};

const AGREEMENT: f64 = 1.0e-12;

fn profile(first: Point3, weights: Option<Vec<f64>>, periodic: bool) -> NurbsCurve {
    NurbsCurve::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            first,
            Point3::new(3.0, 2.0, 1.0),
            Point3::new(4.0, 2.0, 5.0),
        ],
        weights,
        periodic,
    )
    .expect("the profile is a curve")
}

#[test]
fn a_revolved_point_is_the_profile_point_turned_by_the_stated_angle() {
    let origin = Point3::new(1.0, 2.0, 0.0);
    for weights in [None, Some(vec![1.0, 0.5, 2.0])] {
        let profile = profile(Point3::new(2.0, 2.0, 0.0), weights, false);
        let turn = RationalArc::circular([0.0, TAU], [0.0, TAU]).expect("a turn");
        let surface = NurbsSurface::revolved(&profile, origin, UnitVector3::Z_AXIS, turn, true)
            .expect("the profile turns");
        assert!(surface.v_periodic() && !surface.u_periodic());
        for u in [0.0, 0.3, 1.0] {
            let start = nurbs_curve_point_at(Standard, &profile, u)
                .expect("a profile point")
                .get();
            let (x, y) = (start.x - origin.x, start.y - origin.y);
            for angle in [0.0, PI / 8.0, 2.0, 6.0] {
                let point = nurbs_surface_point(Standard, &surface, u, turn.parameter(angle))
                    .expect("a surface point")
                    .get();
                let (sin, cos) = angle.sin_cos();
                let expected = Point3::new(
                    origin.x + x * cos - y * sin,
                    origin.y + x * sin + y * cos,
                    start.z,
                );
                assert!(point.distance(expected) <= AGREEMENT, "{u} {angle}");
            }
        }
    }
}

#[test]
fn a_profile_pole_on_the_axis_stays_one_point() {
    let profile = profile(Point3::new(1.0e-13, -1.0e-13, 0.75), None, false);
    let turn = RationalArc::circular([0.2, 3.0], [0.0, 1.0]).expect("an arc");
    let surface = NurbsSurface::revolved(
        &profile,
        Point3::new(0.0, 0.0, 0.0),
        UnitVector3::Z_AXIS,
        turn,
        false,
    )
    .expect("the profile turns");
    for v in 0..surface.v_count() {
        let pole = surface.pole(0, v).expect("the row has a pole").get();
        assert_eq!(pole, Point3::new(0.0, 0.0, 0.75));
    }
}

#[test]
fn revolved_axis_snapping_scales_with_profile_magnitude() {
    let origin = Point3::new(0.0, 0.0, 0.0);
    let turn = RationalArc::circular([0.0, PI], [0.0, 1.0]).expect("a half turn");

    // Micro-scale profile at radius 5e-13 must not collapse to the axis.
    let micro = segment([
        Point3::new(5.0e-13, 0.0, 0.0),
        Point3::new(5.0e-13, 0.0, 1.0e-12),
    ]);
    let micro_surface = NurbsSurface::revolved(&micro, origin, UnitVector3::Z_AXIS, turn, false)
        .expect("micro revolution");
    let micro_pole = micro_surface.pole(0, 0).expect("pole").get();
    assert!((micro_pole.x - 5.0e-13).abs() < 1.0e-20, "{micro_pole:?}");

    // Large-scale pole at z = 1e8 with 1e-9 drift snaps onto the axis.
    let large = segment([
        Point3::new(1.0e-9, 0.0, 1.0e8),
        Point3::new(1.0, 0.0, 1.0e8 + 1.0),
    ]);
    let large_surface = NurbsSurface::revolved(&large, origin, UnitVector3::Z_AXIS, turn, false)
        .expect("large revolution");
    for v in 0..large_surface.v_count() {
        let pole = large_surface.pole(0, v).expect("pole").get();
        assert_eq!(pole.x, 0.0);
        assert_eq!(pole.y, 0.0);
    }
}

#[test]
fn an_extruded_point_is_the_profile_point_moved_along_the_direction() {
    let direction = Vector3::new(0.5, 0.0, 2.0);
    for weights in [None, Some(vec![1.0, 0.5, 2.0])] {
        let profile = profile(Point3::new(2.0, 2.0, 0.0), weights.clone(), true);
        let surface =
            NurbsSurface::extruded(&profile, direction, [-1.0, 7.0]).expect("the profile moves");
        assert!(surface.u_periodic() && !surface.v_periodic());
        assert_eq!(surface.pole_weights().is_some(), weights.is_some());
        let start = nurbs_curve_point_at(Standard, &profile, 0.4)
            .expect("a profile point")
            .get();
        let point = nurbs_surface_point(Standard, &surface, 0.4, 5.0)
            .expect("a surface point")
            .get();
        assert!(point.distance(start + Vector3::new(2.5, 0.0, 10.0)) <= AGREEMENT);
        for range in [
            [1.0, 1.0],
            [2.0, 1.0],
            [0.0, f64::INFINITY],
            [f64::NAN, 1.0],
        ] {
            assert!(NurbsSurface::extruded(&profile, direction, range).is_err());
        }
    }
}

fn segment(ends: [Point3; 2]) -> NurbsCurve {
    NurbsCurve::from_lanes(1, vec![0.0, 0.0, 1.0, 1.0], ends.to_vec(), None, false)
        .expect("a segment")
}

#[test]
fn a_revolved_segment_makes_a_quarter_cylinder_over_the_stated_knots() {
    const TOL: f64 = 1.0e-9;
    let line = segment([Point3::new(5.0, 0.0, 0.0), Point3::new(5.0, 0.0, 10.0)]);
    let revolved = |domain| {
        let turn = RationalArc::circular([0.0, FRAC_PI_2], domain).expect("a quarter turn");
        let origin = Point3::new(0.0, 0.0, 0.0);
        NurbsSurface::revolved(&line, origin, UnitVector3::Z_AXIS, turn, false)
            .expect("a quarter cylinder")
    };
    let quarter = revolved([0.0, FRAC_PI_2]);
    assert_eq!(quarter.v_degree(), 2);
    assert_eq!(quarter.v_count(), 3);
    let mid = nurbs_surface_point(Standard, &quarter, 0.5, FRAC_PI_4)
        .expect("midpoint")
        .get();
    let expected_xy = 5.0 * FRAC_1_SQRT_2;
    assert!((mid.x - expected_xy).abs() < TOL);
    assert!((mid.y - expected_xy).abs() < TOL);
    assert!((mid.z - 5.0).abs() < TOL);

    let shifted = revolved([1.0, 1.0 + PI]);
    assert_eq!(shifted.v_knots().first().copied(), Some(1.0));
    assert_eq!(shifted.v_knots().last().copied(), Some(1.0 + PI));
    let at_start = nurbs_surface_point(Standard, &shifted, 0.5, 1.0)
        .expect("start point")
        .get();
    assert!((at_start.x - 5.0).abs() < TOL && at_start.y.abs() < TOL);
}

#[test]
fn a_sum_point_is_the_sum_of_the_curve_points_less_the_base() {
    let base = Vector3::new(9.0, 8.0, 7.0);
    let second = NurbsCurve::from_lanes(
        1,
        vec![4.0, 4.0, 8.0, 8.0],
        vec![Point3::new(0.0, 3.0, 0.0), Point3::new(1.0, 4.0, 2.0)],
        Some(vec![5.0, 7.0]),
        false,
    )
    .expect("a line");
    for weights in [None, Some(vec![2.0, 3.0, 1.0])] {
        let first = profile(Point3::new(1.0, 0.0, 0.0), weights, true);
        for (first, second) in [(&first, &second), (&second, &first), (&first, &first)] {
            let surface = NurbsSurface::sum(first, second, base).expect("a sum");
            assert_eq!(surface.u_knots(), first.knots());
            assert_eq!(surface.v_knots(), second.knots());
            assert_eq!(surface.u_periodic(), first.periodic());
            let rational = first.weights().is_some() || second.weights().is_some();
            assert_eq!(surface.weights().is_some(), rational);
            let at = |curve: &NurbsCurve, share: f64| {
                let [start, end] = [curve.knots()[0], *curve.knots().last().expect("a knot")];
                let parameter = start + share * (end - start);
                let point = nurbs_curve_point_at(Standard, curve, parameter).expect("a point");
                (parameter, point.get())
            };
            for (u, v) in [(0.0, 0.0), (0.3, 0.8), (1.0, 0.5)] {
                let ((u, p), (v, q)) = (at(first, u), at(second, v));
                let point = nurbs_surface_point(Standard, &surface, u, v)
                    .expect("a surface point")
                    .get();
                let sum = Point3::new(p.x + q.x - base.x, p.y + q.y - base.y, p.z + q.z - base.z);
                assert!(point.distance(sum) < 1.0e-11);
            }
        }
    }
}

#[test]
fn a_sweep_window_takes_every_profile_point_past_every_stated_point() {
    let points = [Point3::new(9.0, 9.0, -1.0), Point3::new(0.0, 0.0, 7.0)];
    let start = Point3::new(2.0, 2.0, 0.0);
    let window = |weights, points: &[Point3]| {
        profile(start, weights, false).sweep_window(UnitVector3::Z_AXIS, points)
    };
    // The poles lie between the heights 0 and 5.
    assert_eq!(window(None, &points), Some([-6.0, 7.0]));
    assert_eq!(
        window(Some(vec![1.0, 0.5, 2.0]), &points),
        Some([-6.0, 7.0])
    );
    assert_eq!(window(Some(vec![1.0, -0.5, 2.0]), &points), None);
    assert_eq!(window(None, &[]), None);
}
