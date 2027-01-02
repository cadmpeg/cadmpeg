// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::FiniteReal;

fn element_curve(class: &str, values: &[f64]) -> Option<PlanarCurve> {
    let scalars = values.iter().map(|value| FiniteReal::new(*value));
    super::element_curve(class, scalars.collect::<Option<_>>()?)
}

#[test]
fn a_decreasing_line_has_the_evaluated_endpoints() {
    let curve = element_curve("2DLine", &[0.0, 0.0, 1.0, 0.0, 4.0, 1.0, -1.0]).expect("line");
    assert_eq!(
        curve,
        PlanarCurve::Line {
            start: cadmpeg_ir::scalar::FinitePoint2::new(Point2::new(4.0, 0.0)).unwrap(),
            end: cadmpeg_ir::scalar::FinitePoint2::new(Point2::new(1.0, 0.0)).unwrap(),
        }
    );
}

#[test]
fn a_circle_adds_the_rotation_to_the_arc_angles() {
    let curve = element_curve(
        "2DCircle",
        &[
            8.0,
            16.0,
            std::f64::consts::PI,
            2.0,
            std::f64::consts::FRAC_PI_2,
            std::f64::consts::PI,
            1.0,
        ],
    )
    .expect("arc");
    let PlanarCurve::Arc {
        center,
        radius,
        start,
        end,
    } = curve
    else {
        panic!("arc");
    };
    assert_eq!(center.get(), Point2::new(8.0, 16.0));
    assert_eq!(radius.get(), 2.0);
    assert!((start.get() - 1.5 * std::f64::consts::PI).abs() <= 1.0e-12);
    assert!((end.get() - 2.0 * std::f64::consts::PI).abs() <= 1.0e-12);
}

#[test]
fn a_full_turn_is_a_circle() {
    let curve = element_curve(
        "2DCircle",
        &[0.0, 0.0, 0.0, 5.0, 0.0, std::f64::consts::TAU, 1.0],
    )
    .expect("circle");
    assert!(matches!(curve, PlanarCurve::Circle { .. }));
}

#[test]
fn a_span_within_the_angular_allowance_past_a_turn_is_a_circle() {
    let bounds = [0.0, std::f64::consts::TAU + 5.0e-7];
    let curve = element_curve("2DCircle", &[0.0, 0.0, 0.0, 5.0, bounds[0], bounds[1], 1.0])
        .expect("circle");
    assert!(matches!(curve, PlanarCurve::Circle { .. }));
}

#[test]
fn a_circle_with_equal_bounds_is_a_circle() {
    let curve = element_curve("2DCircle", &[1.0, 2.0, 3.0, 5.0, 0.0, 0.0, -1.0]).expect("circle");
    let PlanarCurve::Circle { center, radius } = curve else {
        panic!("circle");
    };
    assert_eq!(center.get(), Point2::new(1.0, 2.0));
    assert_eq!(radius.get(), 5.0);
}

#[test]
fn an_ellipse_puts_the_larger_radius_first() {
    let quarter = std::f64::consts::FRAC_PI_2;
    let curve =
        element_curve("2DEllipse", &[1.0, 2.0, 0.0, 3.0, 5.0, quarter, 3.0, 1.0]).expect("ellipse");
    let PlanarCurve::Ellipse {
        center,
        major,
        radii,
        range: Some([start, end]),
    } = curve
    else {
        panic!("elliptical arc");
    };
    assert_eq!(center.get(), Point2::new(1.0, 2.0));
    let [major_u, major_v] = major.get();
    assert!(major_u.abs() <= 1.0e-12 && (major_v - 1.0).abs() <= 1.0e-12);
    assert_eq!(
        radii.map(cadmpeg_ir::scalar::PositiveLength::get),
        [5.0, 3.0]
    );
    assert!(start.get().abs() <= 1.0e-12);
    assert!((end.get() - (3.0 - quarter)).abs() <= 1.0e-12);
}

fn polyline_points(values: &[f64]) -> Option<Vec<[f64; 2]>> {
    let PlanarCurve::Nurbs(curve) = element_curve("2DPolyline", values)? else {
        panic!("a degree-one curve");
    };
    assert_eq!(curve.degree(), 1);
    Some(
        curve
            .control_points()
            .into_iter()
            .map(|point| [point.get().u, point.get().v])
            .collect(),
    )
}

#[test]
fn a_closed_polyline_returns_to_its_first_vertex() {
    assert_eq!(
        polyline_points(&[3.0, 1.0, 0.0, 0.0, 4.0, 0.0, 4.0, 2.0, 0.0, 3.0, 1.0]),
        Some(vec![[0.0, 0.0], [4.0, 0.0], [4.0, 2.0], [0.0, 0.0]])
    );
}

#[test]
fn an_open_reversed_polyline_starts_at_its_last_vertex() {
    assert_eq!(
        polyline_points(&[3.0, 0.0, 0.0, 0.0, 4.0, 0.0, 4.0, 2.0, 0.0, 2.0, -1.0]),
        Some(vec![[4.0, 2.0], [4.0, 0.0], [0.0, 0.0]])
    );
}

#[test]
fn a_polyline_with_a_wrong_vertex_count_stays_unread() {
    assert_eq!(
        polyline_points(&[4.0, 1.0, 0.0, 0.0, 4.0, 0.0, 4.0, 2.0, 0.0, 3.0, 1.0]),
        None
    );
}

/// Bit 1 of the first `MngFlgs` octet is construction and bit 0 is a
/// rotation axis. A point states neither (`catia.md` §7.3).
#[test]
fn the_first_mark_octet_states_construction_and_axis() {
    let line = element_curve("2DLine", &[0.0, 0.0, 1.0, 0.0, 4.0, 1.0, -1.0]).expect("line");
    let point = element_curve("2DPoint", &[1.5, -2.0]).expect("point");
    let circle = element_curve(
        "2DCircle",
        &[0.0, 0.0, 0.0, 5.0, 0.0, std::f64::consts::TAU, 1.0],
    )
    .expect("circle");
    for (octets, curve, marks) in [
        (&[][..], &line, (Some(false), Some(false))),
        (&[0x01], &line, (Some(true), Some(true))),
        (&[0x02], &line, (Some(true), Some(false))),
        (&[0x02], &circle, (Some(true), None)),
        (&[], &circle, (Some(false), None)),
        (&[0x02], &point, (None, None)),
    ] {
        assert_eq!(
            super::marks(octets, curve),
            marks,
            "{octets:02x?} {curve:?}"
        );
    }
}

#[test]
fn unsettled_curve_marks_ignore_settled_bits_construction_and_points() {
    let line = element_curve("2DLine", &[0.0, 0.0, 1.0, 0.0, 0.0, 4.0, 1.0]).expect("line");
    let point = element_curve("2DPoint", &[1.5, -2.0]).expect("point");
    let circle = element_curve(
        "2DCircle",
        &[0.0, 0.0, 0.0, 5.0, 0.0, std::f64::consts::TAU, 1.0],
    )
    .expect("circle");
    for (octets, curve, expected) in [
        (&[][..], &line, false),
        (&[0x00], &line, false),
        (&[0x08], &line, false),
        (&[0x40], &line, false),
        (&[0x48], &line, false),
        (&[0x01], &line, false),
        (&[0x02], &line, false),
        (&[0x1a], &line, false),
        (&[0x5a], &line, false),
        (&[0x18], &line, true),
        (&[0x10], &line, true),
        (&[0x04], &line, true),
        (&[0x20], &circle, true),
        (&[0x80], &circle, true),
        (&[0x18], &point, false),
    ] {
        assert_eq!(
            super::has_unread_mark(octets, curve),
            expected,
            "{octets:02x?} {curve:?}"
        );
    }
}
