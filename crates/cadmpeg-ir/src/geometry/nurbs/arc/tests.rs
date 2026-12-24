// SPDX-License-Identifier: Apache-2.0
use super::{parabola_poles, ArcPole, RationalArc};
use crate::eval::admission::EvaluationAdmission::Standard;
use crate::eval::decode::{nurbs_curve_point_at, pcurve_uv};
use crate::geometry::pcurve::PcurveGeometry;
use crate::math::{Point2, Point3, Vector3};
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI, TAU};

const AGREEMENT: f64 = 1.0e-12;

fn poles(arc: RationalArc) -> Vec<[f64; 3]> {
    arc.poles()
        .map(|ArcPole { x, y, weight }| [x, y, weight.get()])
        .collect()
}

fn unit_curve_point(arc: RationalArc, parameter: f64) -> Point3 {
    let curve = arc
        .curve(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
        )
        .expect("the arc has a curve");
    nurbs_curve_point_at(Standard, &curve, parameter)
        .expect("the curve has a point")
        .get()
}

#[test]
fn a_turn_from_zero_has_the_exact_square_of_poles() {
    let w = FRAC_1_SQRT_2;
    let arc = RationalArc::circular([0.0, TAU], [0.0, 1.0]).expect("a turn");
    assert_eq!(arc.spans(), 4);
    assert_eq!(
        poles(arc),
        [
            [1.0, 0.0, 1.0],
            [1.0, 1.0, w],
            [0.0, 1.0, 1.0],
            [-1.0, 1.0, w],
            [-1.0, 0.0, 1.0],
            [-1.0, -1.0, w],
            [0.0, -1.0, 1.0],
            [1.0, -1.0, w],
            [1.0, 0.0, 1.0],
        ]
    );
    assert_eq!(
        arc.knots(),
        [0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0]
    );
    let back = RationalArc::circular([0.0, -TAU], [0.0, 1.0]).expect("a turn back");
    assert_eq!(poles(back)[1], [1.0, -1.0, w]);
}

#[test]
fn a_turn_closes_on_its_first_pole() {
    for start in [0.3, -2.0, 17.0] {
        for sense in [1.0, -1.0] {
            let arc = RationalArc::circular([start, start + sense * TAU], [2.0, 6.0])
                .expect("the range has an arc");
            let poles = poles(arc);
            assert_eq!(poles.first(), poles.last());
        }
    }
}

#[test]
fn the_mapped_parameter_reaches_the_stated_point() {
    let ranges = [
        [0.3, 5.9],
        [-1.0, 0.5],
        [0.0, TAU],
        [1.0, 1.0 + 3.0 * PI],
        [2.5, -1.25],
        [0.4, 0.4 + 1.0e-9],
    ];
    for range in ranges {
        for domain in [[0.0, 1.0], [-3.0, 40.0]] {
            let arc = RationalArc::circular(range, domain).expect("the range has an arc");
            for step in 0_u8..=32 {
                let angle = range[0] + (range[1] - range[0]) * f64::from(step) / 32.0;
                let point = unit_curve_point(arc, arc.parameter(angle));
                let expected = Point3::new(angle.cos(), angle.sin(), 0.0);
                assert!(point.distance(expected) <= AGREEMENT, "{range:?} {angle}");
            }
        }
    }
    let range = [-1.5, 2.0];
    let arc = RationalArc::hyperbolic(range, range).expect("the range has an arc");
    assert_eq!(arc.spans(), 4);
    for step in 0_u8..=32 {
        let parameter = range[0] + (range[1] - range[0]) * f64::from(step) / 32.0;
        let point = unit_curve_point(arc, arc.parameter(parameter));
        let expected = Point3::new(parameter.cosh(), parameter.sinh(), 0.0);
        assert!(point.distance(expected) <= AGREEMENT, "{parameter}");
    }
}

#[test]
fn the_spline_parameter_is_the_angle_only_at_the_joints() {
    let arc = RationalArc::circular([0.0, TAU], [0.0, TAU]).expect("a turn");
    for joint in 0_u8..=4 {
        let angle = f64::from(joint) * FRAC_PI_2;
        assert_eq!(arc.parameter(angle), angle);
    }
    // At a quarter of a span the angle and the spline parameter differ by
    // 0.90 degrees.
    let point = unit_curve_point(arc, PI / 8.0);
    let reached = point.y.atan2(point.x);
    assert!((PI / 8.0 - reached - 0.0157).abs() < 1.0e-4);
    let expected = (1.0 - (PI / 16.0).tan() / (PI / 8.0).tan()) * FRAC_PI_2 / 2.0;
    assert!((arc.parameter(PI / 8.0) - expected).abs() < AGREEMENT);
}

#[test]
fn a_parameter_outside_the_range_continues_the_end_spans() {
    let arc = RationalArc::circular([1.0, 2.0], [10.0, 20.0]).expect("an arc");
    let below = arc.parameter(0.9);
    let above = arc.parameter(2.1);
    assert!(below < 10.0 && above > 20.0);
    assert!((below - 10.0 + (above - 20.0)).abs() < AGREEMENT * 10.0);
}

#[test]
fn rounding_of_whole_spans_adds_no_span() {
    for quarters in 1_u8..=4 {
        let sweep = f64::from(quarters) * FRAC_PI_2;
        for sweep in [sweep.next_down(), sweep, sweep.next_up()] {
            let arc = RationalArc::circular([0.0, sweep], [0.0, 1.0]).expect("an arc");
            assert_eq!(arc.spans(), u32::from(quarters));
        }
        let wider = RationalArc::circular([0.0, sweep + 1.0e-6], [0.0, 1.0]).expect("an arc");
        assert_eq!(wider.spans(), u32::from(quarters) + 1);
        let partial = RationalArc::circular([0.0, sweep - FRAC_PI_2 / 2.0], [0.0, 1.0]);
        assert_eq!(partial.expect("an arc").spans(), u32::from(quarters));
    }
    let smallest = RationalArc::circular([0.0, f64::MIN_POSITIVE], [0.0, 1.0]).expect("an arc");
    assert_eq!(smallest.spans(), 1);
}

#[test]
fn an_arc_without_a_finite_width_or_an_increasing_domain_is_refused() {
    for range in [
        [1.0, 1.0],
        [0.0, f64::INFINITY],
        [f64::NAN, 1.0],
        [-f64::MAX, f64::MAX],
        [0.0, 1.0e12],
    ] {
        assert_eq!(RationalArc::circular(range, [0.0, 1.0]), None, "{range:?}");
        assert_eq!(
            RationalArc::hyperbolic(range, [0.0, 1.0]),
            None,
            "{range:?}"
        );
    }
    assert_eq!(RationalArc::hyperbolic([0.0, 800.0], [0.0, 1.0]), None);
    let arc = RationalArc::circular([0.0, 1.0], [0.0, 1.0]).expect("an arc");
    for domain in [[1.0, 1.0], [2.0, 1.0], [0.0, f64::NAN]] {
        assert_eq!(arc.over(domain), None, "{domain:?}");
    }
}

#[test]
fn knots_stay_finite_over_the_widest_domain() {
    let arc = RationalArc::circular([0.0, PI], [-f64::MAX, f64::MAX]).expect("an arc");
    let knots = arc.knots();
    assert!(knots.iter().all(|knot| knot.is_finite()));
    assert_eq!(knots[3], 0.0);
    assert_eq!(arc.parameter(FRAC_PI_2), 0.0);
}

#[test]
fn the_planar_curve_follows_its_axis_vectors() {
    let arc = RationalArc::circular([0.25, 4.0], [0.25, 4.0]).expect("an arc");
    let pcurve = arc
        .pcurve(
            Point2::new(3.0, -1.0),
            Point2::new(2.0, 0.5),
            Point2::new(-0.25, 1.5),
        )
        .expect("the arc has a parameter-space curve");
    let geometry = PcurveGeometry::Nurbs { nurbs: pcurve };
    for angle in [0.25_f64, 1.0, 2.75, 4.0] {
        let point = pcurve_uv(Standard, &geometry, arc.parameter(angle)).expect("a point");
        let (sin, cos) = angle.sin_cos();
        assert!((point.u - (3.0 + 2.0 * cos - 0.25 * sin)).abs() <= AGREEMENT);
        assert!((point.v - (-1.0 + 0.5 * cos + 1.5 * sin)).abs() <= AGREEMENT);
    }
}

#[test]
fn a_parabola_segment_keeps_the_parabola_parameter() {
    let vertex = [0.5, -1.0];
    let axes = [[0.6, 0.8], [-0.8, 0.6]];
    let focal = 0.75;
    let extent = [-1.25, 2.5];
    // vertex + t² / (4 focal) x + t y
    let [start, middle, end] = parabola_poles(
        vertex,
        axes[0].map(|x| x / (4.0 * focal)),
        axes[1].map(|y| y / 2.0),
        extent,
    );
    for step in 0..=8_u8 {
        let share = f64::from(step) / 8.0;
        let t = extent[0] + (extent[1] - extent[0]) * share;
        let axial = t * t / (4.0 * focal);
        for lane in 0..2 {
            let expected = vertex[lane] + axial * axes[0][lane] + t * axes[1][lane];
            let before = start[lane] + share * (middle[lane] - start[lane]);
            let after = middle[lane] + share * (end[lane] - middle[lane]);
            let point = before + share * (after - before);
            assert!(
                (point - expected).abs() <= AGREEMENT,
                "t {t}: {point} != {expected}"
            );
        }
    }
}
