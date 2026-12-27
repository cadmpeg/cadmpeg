// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, FRAC_PI_6, PI};

use super::{CurveImage, Departure};
use crate::eval::admission::EvaluationAdmission::Standard;
use crate::eval::decode::{curve_point_solved, pcurve_uv, surface_point_solved};
use crate::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, EllipseCurve, HyperbolaCurve, LineCurve,
    ParabolaCurve, PlaneSurface, SphereSurface, TorusSurface,
};
use crate::geometry::nurbs::NurbsCurve;
use crate::geometry::pcurve::{LinePcurve, PcurveGeometry};
use crate::geometry::revolved::RevolvedForm;
use crate::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use crate::math::{Point2, Point3, Vector3};

fn direction([x, y, z]: [f64; 3]) -> Vector3 {
    Vector3::new(
        (2.0 * x - 2.0 * y + z) / 3.0,
        (x + 2.0 * y + 2.0 * z) / 3.0,
        (-2.0 * x - y + 2.0 * z) / 3.0,
    )
}

fn point(at: [f64; 3]) -> Point3 {
    Point3::new(5.0, -3.0, 2.0) + direction(at)
}

fn origin() -> Point3 {
    point([0.0, 0.0, 0.0])
}

fn axis() -> Vector3 {
    direction([0.0, 0.0, 1.0])
}

fn reference() -> Vector3 {
    direction([1.0, 0.0, 0.0])
}

fn plane() -> PlaneSurface {
    PlaneSurface::try_new(origin(), axis(), reference()).expect("plane")
}

fn cylinder(radius: f64) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(origin(), axis(), reference(), radius).expect("cylinder"),
    )
}

fn cone(radius: f64, ratio: f64, half_angle: f64) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Cone(
        ConeSurface::try_new(origin(), axis(), reference(), radius, ratio, half_angle)
            .expect("cone"),
    )
}

fn sphere(radius: f64) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Sphere(
        SphereSurface::try_new(origin(), axis(), reference(), radius).expect("sphere"),
    )
}

fn torus(major: f64, minor: f64, reversed: bool) -> SolvedSurfaceGeometry {
    let torus = TorusSurface::try_new(origin(), axis(), reference(), major, minor).expect("torus");
    SolvedSurfaceGeometry::Torus(TorusSurface::with_parameter_frame_reversed(
        torus.center(),
        *torus.frame(),
        torus.major_radius(),
        torus.minor_radius(),
        reversed,
    ))
}

fn circle(
    center: [f64; 3],
    axis: [f64; 3],
    reference: [f64; 3],
    radius: f64,
) -> SolvedCurveGeometry {
    SolvedCurveGeometry::Circle(
        CircleCurve::try_new(point(center), direction(axis), direction(reference), radius)
            .expect("circle"),
    )
}

fn ellipse(
    center: [f64; 3],
    axis: [f64; 3],
    reference: [f64; 3],
    major: f64,
    minor: f64,
) -> SolvedCurveGeometry {
    SolvedCurveGeometry::Ellipse(
        EllipseCurve::try_new(
            point(center),
            direction(axis),
            direction(reference),
            major,
            minor,
        )
        .expect("ellipse"),
    )
}

fn line(origin: [f64; 3], through: [f64; 3]) -> SolvedCurveGeometry {
    let start = point(origin);
    let along = point(through).vector_from(start).unit().expect("direction");
    SolvedCurveGeometry::Line(LineCurve::try_new(start, along).expect("line"))
}

fn distance(
    surface: &SolvedSurfaceGeometry,
    curve: &SolvedCurveGeometry,
    pcurve: &PcurveGeometry,
) -> f64 {
    (-6..=6)
        .map(|step| {
            let t = f64::from(step) * PI / 6.0;
            let uv = pcurve_uv(Standard, pcurve, t).expect("image").get();
            let lifted =
                surface_point_solved(Standard, surface, uv.u, uv.v).expect("surface point");
            let stated = curve_point_solved(Standard, curve, t).expect("curve point");
            lifted.get().distance(stated.get())
        })
        .fold(0.0, f64::max)
}

fn image(surface: &SolvedSurfaceGeometry, curve: &SolvedCurveGeometry, at: f64) -> CurveImage {
    RevolvedForm::of(surface)
        .expect("surface of revolution")
        .image(curve, at)
        .expect("closed form")
}

#[track_caller]
fn assert_line(pcurve: &PcurveGeometry, origin: Point2, direction: Point2) {
    let PcurveGeometry::Line(line) = pcurve else {
        panic!("{pcurve:?} is not a line");
    };
    let gap = |stated: Point2, expected: Point2| {
        (stated.u - expected.u)
            .abs()
            .max((stated.v - expected.v).abs())
    };
    assert!(gap(line.origin().get(), origin) < 1.0e-12, "{line:?}");
    assert!(
        gap(*line.direction().as_raw(), direction) < 1.0e-12,
        "{line:?}"
    );
}

#[test]
fn an_image_on_a_surface_of_revolution_follows_its_curve() {
    let level = [0.0, 0.0, 1.0];
    let below = [0.0, 0.0, -1.0];
    let oblique = [0.6, 0.8, 0.0];
    let radial = [0.8, -0.6, 0.0];
    let half = 3.0_f64.sqrt() / 2.0;
    for (name, surface, curve) in [
        (
            "circle on a cylinder",
            cylinder(2.0),
            circle([0.0, 0.0, 3.0], below, oblique, 2.0),
        ),
        (
            "generator of a cylinder",
            cylinder(2.0),
            line([1.2, -1.6, 1.0], [1.2, -1.6, -4.0]),
        ),
        (
            "ellipse on a cylinder",
            cylinder(2.0),
            ellipse(
                [0.0, 0.0, 1.0],
                [0.0, -half, 0.5],
                [0.0, 0.5, half],
                4.0,
                2.0,
            ),
        ),
        (
            "round ellipse on a cylinder",
            cylinder(2.0),
            ellipse([0.0, 0.0, 1.0], level, oblique, 2.0, 2.0),
        ),
        (
            "circle on a cone",
            cone(1.0, 1.0, FRAC_PI_4),
            circle([0.0, 0.0, 3.0], level, oblique, 4.0),
        ),
        (
            "circle on the far nappe of a cone",
            cone(1.0, 1.0, FRAC_PI_4),
            circle([0.0, 0.0, -3.0], below, oblique, 2.0),
        ),
        (
            "generator of a cone",
            cone(1.0, 1.0, FRAC_PI_4),
            line([2.4, 3.2, 3.0], [0.6, 0.8, 0.0]),
        ),
        (
            "generator on the far nappe of an elliptic cone",
            cone(1.0, 0.5, FRAC_PI_4),
            line([-1.2, -0.8, -3.0], [0.0, 0.0, -1.0]),
        ),
        (
            "generator from the apex of a cone",
            cone(0.0, 1.0, FRAC_PI_6),
            line([0.0, 0.0, 0.0], [0.6, 0.8, 3.0_f64.sqrt()]),
        ),
        (
            "ellipse on an elliptic cone",
            cone(1.0, 0.5, FRAC_PI_4),
            ellipse([0.0, 0.0, 3.0], below, [-1.0, 0.0, 0.0], 4.0, 2.0),
        ),
        (
            "ellipse on an elliptic cone with a greater second semiaxis",
            cone(1.0, 2.0, FRAC_PI_4),
            ellipse([0.0, 0.0, -3.0], level, [0.0, 1.0, 0.0], 4.0, 2.0),
        ),
        (
            "parallel of a sphere",
            sphere(5.0),
            circle([0.0, 0.0, -3.0], below, oblique, 4.0),
        ),
        (
            "parallel of a sphere with a negative radius",
            sphere(-5.0),
            circle([0.0, 0.0, -3.0], level, oblique, 4.0),
        ),
        (
            "meridian of a sphere",
            sphere(5.0),
            circle([0.0; 3], oblique, [0.8 * 0.6, -0.6 * 0.6, 0.8], 5.0),
        ),
        (
            "meridian of a sphere with a negative radius",
            sphere(-5.0),
            circle([0.0; 3], oblique, [-0.8 * 0.6, 0.6 * 0.6, 0.8], 5.0),
        ),
        (
            "outer parallel of a torus",
            torus(5.0, 2.0, false),
            circle([0.0, 0.0, 1.2], level, oblique, 6.6),
        ),
        (
            "inner parallel of a torus with a reversed frame",
            torus(5.0, 2.0, true),
            circle([0.0, 0.0, 1.2], below, oblique, 3.4),
        ),
        (
            "parallel of the inner sheet of a spindle torus",
            torus(1.0, 2.6, false),
            circle([0.0, 0.0, 1.0], level, oblique, 1.4),
        ),
        (
            "parallel of the inner sheet with a reversed frame",
            torus(1.0, 2.6, true),
            circle([0.0, 0.0, -1.0], level, oblique, 1.4),
        ),
        (
            "meridian of a torus",
            torus(5.0, 2.0, false),
            circle([4.0, -3.0, 0.0], oblique, radial, 2.0),
        ),
        (
            "meridian of a torus with a reversed frame",
            torus(5.0, -2.0, true),
            circle([4.0, -3.0, 0.0], oblique, [0.0, 0.0, 1.0], 2.0),
        ),
    ] {
        for at in [0.0, 2.0, -5.0, 9.0] {
            let CurveImage { pcurve, departure } = image(&surface, &curve, at);
            assert!(departure.offset < 1.0e-12, "{name}: {departure:?}");
            assert!(departure.radius < 1.0e-12, "{name}: {departure:?}");
            assert!(departure.tilt < 1.0e-12, "{name}: {departure:?}");
            assert!(
                distance(&surface, &curve, &pcurve) < 1.0e-11,
                "{name} at {at}"
            );
        }
    }
}

#[test]
fn an_almost_round_ellipse_on_a_cylinder_has_the_line_of_the_circle() {
    let (level, oblique) = ([0.0, 0.0, 1.0], [0.6, 0.8, 0.0]);
    let round = circle([0.0, 0.0, 1.0], level, oblique, 2.0);
    let ellipse = ellipse([0.0, 0.0, 1.0], level, oblique, 2.0 + 1.0e-12, 2.0);
    for at in [0.0, 2.0, -5.0, 9.0] {
        let [expected, found] = [&round, &ellipse].map(|curve| image(&cylinder(2.0), curve, at));
        assert_eq!(found.pcurve, expected.pcurve);
        assert!(found.departure.radius < 2.0e-12, "{:?}", found.departure);
    }
}

#[test]
fn a_meridian_takes_the_chart_of_the_sphere_that_holds_the_parameter() {
    let great_circle = circle([0.0; 3], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0], 5.0);
    let line = |radius: f64, at: f64| image(&sphere(radius), &great_circle, at).pcurve;
    let (rising, falling) = (Point2::new(0.0, 1.0), Point2::new(0.0, -1.0));
    assert_line(&line(5.0, 0.0), Point2::new(0.0, 0.0), rising);
    assert_line(&line(5.0, 1.5), Point2::new(0.0, 0.0), rising);
    assert_line(&line(5.0, FRAC_PI_2), Point2::new(PI, PI), falling);
    assert_line(&line(5.0, 3.0), Point2::new(PI, PI), falling);
    assert_line(&line(5.0, 6.0), Point2::new(0.0, -2.0 * PI), rising);
    assert_line(&line(-5.0, 0.0), Point2::new(PI, 0.0), falling);
}

fn chart_line(origin: Point2, direction: Point2) -> LinePcurve {
    LinePcurve::try_new(origin, direction).expect("line")
}

/// The ends of the pieces of `line`, each of which gives the points of `line`
/// at latitudes within the poles.
fn piece_ends(line: &LinePcurve, range: [f64; 2], margin: f64) -> Vec<f64> {
    let sphere = sphere(5.0);
    let mut ends = vec![range[0]];
    for (piece, [start, end]) in line.pieces_between_poles(range, margin) {
        assert_eq!(ends.last(), Some(&start));
        ends.push(end);
        for at in [start, start.midpoint(end), end] {
            let uv = |line: &LinePcurve| {
                pcurve_uv(Standard, &PcurveGeometry::Line(*line), at)
                    .expect("evaluation")
                    .get()
            };
            let point = |uv: Point2| {
                surface_point_solved(Standard, &sphere, uv.u, uv.v)
                    .expect("evaluation")
                    .get()
            };
            assert!(uv(&piece).v.abs() <= FRAC_PI_2 + 1.0e-12 + margin);
            assert!(point(uv(&piece)).distance(point(uv(line))) < 1.0e-11);
        }
    }
    ends
}

fn assert_ends(actual: &[f64], expected: &[f64]) {
    assert_eq!(actual.len(), expected.len(), "{actual:?} != {expected:?}");
    for (actual, expected) in actual.iter().zip(expected) {
        assert!((actual - expected).abs() < 1.0e-12);
    }
}

#[test]
fn a_meridian_has_a_piece_between_each_two_poles() {
    let ends =
        |origin, direction, range| piece_ends(&chart_line(origin, direction), range, 1.0e-10);
    let rising = Point2::new(0.0, 1.0);
    let poles = [0.5, 1.5, 2.5, 3.5, 4.5].map(|half_turns| half_turns * PI);
    let mut expected = vec![0.0];
    expected.extend(poles);
    expected.push(5.0 * PI);
    for longitude in [-0.3, -0.0, 0.0, 2.5, PI] {
        let start = Point2::new(longitude, 0.0);
        assert_ends(&ends(start, rising, [0.0, 5.0 * PI]), &expected);
    }
    let fast = ends(Point2::new(0.3, 0.2), Point2::new(0.0, -2.0), [-1.0, 1.5]);
    let pole = |latitude: f64| (0.2 - latitude) / 2.0;
    assert_ends(&fast, &[-1.0, pole(FRAC_PI_2), pole(-FRAC_PI_2), 1.5]);
    let parallel = ends(Point2::new(0.3, 0.2), Point2::new(1.0, 0.0), [0.0, 6.0]);
    assert_ends(&parallel, &[0.0, 6.0]);
}

#[test]
fn a_meridian_keeps_a_pole_within_the_margin_of_an_end() {
    let margin = 1.0e-9;
    for (phase, turn) in [(0.4, 1.0), (-0.4, -1.0)] {
        let line = chart_line(Point2::new(0.3, phase), Point2::new(0.0, turn));
        let pole = FRAC_PI_2 - 0.4;
        let count = |start: f64, end: f64| piece_ends(&line, [start, end], margin).len() - 1;
        assert_eq!(count(0.0, 2.0), 2);
        assert_eq!(count(pole - 0.5 * margin, 2.0), 1);
        assert_eq!(count(0.0, pole + 0.5 * margin), 1);
        assert_eq!(count(pole - 1.5 * margin, pole + 1.5 * margin), 2);
        for arc in [1.9e-9, 1.0e-9, 1.0e-10] {
            assert_eq!(count(pole - 0.5 * arc, pole + 0.5 * arc), 1);
        }
    }
}

#[test]
fn a_circle_plane_beyond_the_pole_departs_from_the_sphere() {
    let station = |height: f64, radius: f64| {
        let circle = circle([0.0, 0.0, height], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 1.0e-9);
        let CurveImage { pcurve, departure } = image(&sphere(radius), &circle, 0.0);
        let PcurveGeometry::Line(line) = pcurve else {
            panic!("{pcurve:?} is not a line");
        };
        (line.origin().get().v, departure.radius)
    };
    for (height, radius, latitude, gap) in [
        (2.0, 2.0, FRAC_PI_2, 0.0),
        (2.0 + 1.0e-9, 2.0, FRAC_PI_2, 1.0e-9),
        (2.1, 2.0, FRAC_PI_2, 0.1),
        (2.0, -2.0, -FRAC_PI_2, 0.0),
    ] {
        let (v, departure) = station(height, radius);
        assert!((v - latitude).abs() < 1.0e-8, "{v} at {height}");
        assert!((departure - gap).abs() < 1.0e-12, "{departure} at {height}");
    }
}

#[test]
fn the_angle_is_principal_at_the_stated_parameter() {
    let level = |radius: f64, height: f64| {
        circle([0.0, 0.0, height], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0], radius)
    };
    let upright = circle([5.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0], 2.0);
    for (surface, curve) in [
        (cylinder(2.0), level(2.0, 1.0)),
        (sphere(5.0), level(4.0, 3.0)),
        (torus(5.0, 2.0, false), level(7.0, 0.0)),
        (torus(5.0, 2.0, false), upright),
    ] {
        for at in [-20.0, -PI, 0.0, 2.0, 5.0, 40.0] {
            let CurveImage { pcurve, .. } = image(&surface, &curve, at);
            let uv = pcurve_uv(Standard, &pcurve, at).expect("image").get();
            for angle in [uv.u, uv.v] {
                assert!(angle.abs() <= PI + 1.0e-12, "{curve:?} at {at}: {uv:?}");
            }
            assert!(distance(&surface, &curve, &pcurve) < 1.0e-12);
        }
    }
}

#[test]
fn a_departure_bounds_the_distance_from_the_surface() {
    let tilt = 1.0e-3_f64;
    let tilted = circle(
        [3.0e-4, 0.0, 3.0],
        [tilt.sin(), 0.0, tilt.cos()],
        [0.0, 1.0, 0.0],
        2.0 + 2.0e-4,
    );
    for surface in [
        cylinder(2.0),
        cone(5.0, 1.0, -FRAC_PI_4),
        torus(5.0, 18.0_f64.sqrt(), false),
    ] {
        let CurveImage { pcurve, departure } = image(&surface, &tilted, 0.0);
        let measured = distance(&surface, &tilted, &pcurve);
        let stated = departure.of_circle(2.0 + 2.0e-4);
        assert!((departure.tilt - tilt.sin()).abs() < 1.0e-12);
        assert!(measured > 1.0e-3);
        assert!(measured <= stated * (1.0 + 1.0e-6), "{measured} > {stated}");
    }
    let meridian = circle(
        [3.0e-4, 0.0, 0.0],
        [0.0, -tilt.cos(), tilt.sin()],
        [1.0, 0.0, 0.0],
        5.0 - 2.0e-4,
    );
    let CurveImage { pcurve, departure } = image(&sphere(5.0), &meridian, 0.0);
    let measured = distance(&sphere(5.0), &meridian, &pcurve);
    assert!(measured > 5.0e-3);
    assert!(measured <= departure.of_circle(5.0 - 2.0e-4) * (1.0 + 1.0e-6));
}

#[test]
fn a_right_angle_moves_a_point_by_the_chord_of_a_quarter_turn() {
    let departure = Departure {
        offset: 0.0,
        radius: 0.0,
        tilt: 1.0,
    };
    assert!((departure.of_circle(3.0) - 3.0 * 2.0_f64.sqrt()).abs() < 1.0e-12);
}

#[test]
fn a_curve_without_a_closed_form_has_no_image() {
    let parabola = SolvedCurveGeometry::Parabola(
        ParabolaCurve::try_new(origin(), axis(), reference(), 2.0).expect("parabola"),
    );
    let form = |surface: SolvedSurfaceGeometry| RevolvedForm::of(&surface).expect("form");
    let level = line([2.0, 0.0, 0.0], [2.0, 1.0, 0.0]);
    let upright = circle([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 2.0);
    assert!(form(cylinder(2.0)).image(&parabola, 0.0).is_none());
    assert!(form(cylinder(2.0)).image(&level, 0.0).is_none());
    assert!(form(cylinder(2.0)).image(&upright, 0.0).is_none());
    assert!(form(sphere(2.0)).image(&level, 0.0).is_none());
    assert!(RevolvedForm::of(&SolvedSurfaceGeometry::Plane(plane())).is_none());
}

fn spline(poles: &[[f64; 3]], weights: Option<Vec<f64>>, periodic: bool) -> NurbsCurve {
    let poles: Vec<_> = poles.iter().copied().map(point).collect();
    let mut knots = vec![0.0; 3];
    for _ in 3..poles.len() {
        knots.push(knots[knots.len() - 1] + 1.0);
    }
    knots.extend([knots[knots.len() - 1] + 1.0; 3]);
    NurbsCurve::from_lanes(2, knots, poles, weights, periodic).expect("spline")
}

#[test]
fn an_image_on_a_plane_is_the_orthogonal_projection() {
    let (level, below, oblique) = ([0.0, 0.0, 1.0], [0.0, 0.0, -1.0], [0.6, 0.8, 0.0]);
    let at = |height: f64| [1.0, 2.0, height];
    let conic = |height: f64| (point([1.0, 2.0, height]), direction([0.0, 0.0, -1.0]));
    let surface = SolvedSurfaceGeometry::Plane(plane());
    for height in [0.0, 0.25] {
        let (center, down) = conic(height);
        for curve in [
            line(at(height), [4.0, 6.0, height]),
            circle(at(height), level, oblique, 2.0),
            circle(at(height), below, oblique, 2.0),
            ellipse(at(height), below, oblique, 3.0, 2.0),
            SolvedCurveGeometry::Parabola(
                ParabolaCurve::try_new(center, down, reference(), 2.0).expect("parabola"),
            ),
            SolvedCurveGeometry::Hyperbola(
                HyperbolaCurve::try_new(center, down, reference(), 3.0, 2.0).expect("hyperbola"),
            ),
        ] {
            let CurveImage { pcurve, departure } =
                plane().image(&curve).expect("finite").expect("closed form");
            assert!((departure.offset - height).abs() < 1.0e-12);
            assert!(departure.tilt < 1.0e-12);
            let measured = distance(&surface, &curve, &pcurve);
            assert!((measured - height).abs() < 1.0e-9, "{curve:?}: {measured}");
        }
    }
}

#[test]
fn the_image_of_a_line_on_a_plane_has_a_unit_direction() {
    for rise in [0.0, 1.0e-4, 0.5] {
        let curve = line([1.0, 2.0, 0.0], [4.0, 6.0, 5.0 * rise]);
        let CurveImage { pcurve, departure } =
            plane().image(&curve).expect("finite").expect("closed form");
        let PcurveGeometry::Line(line) = pcurve else {
            panic!("{pcurve:?} is not a line");
        };
        let along = line.direction().as_raw();
        assert!((along.u - 0.6).abs() < 1.0e-14 && (along.v - 0.8).abs() < 1.0e-14);
        assert!((departure.tilt - rise / (1.0 + rise * rise).sqrt()).abs() < 1.0e-12);
    }
    let upright = line([1.0, 2.0, 0.0], [1.0, 2.0, 3.0]);
    assert!(plane().image(&upright).expect("finite").is_none());
}

#[test]
fn a_spline_on_a_plane_keeps_its_knots_and_weights() {
    let curve = spline(
        &[[1.0, 0.0, 0.1], [2.0, 3.0, -0.2], [4.0, 5.0, 0.0]],
        Some(vec![1.0, 0.5, 2.0]),
        false,
    );
    let image = plane()
        .image(&SolvedCurveGeometry::Nurbs(curve.clone()))
        .expect("finite")
        .expect("closed form");
    assert!((image.departure.offset - 0.2).abs() < 1.0e-12);
    let PcurveGeometry::Nurbs { nurbs } = &image.pcurve else {
        panic!("{:?} is not a spline", image.pcurve);
    };
    assert_eq!(nurbs.knots(), curve.knots());
    assert_eq!(nurbs.weights(), curve.weights());
    let back = nurbs.lift(|uv| plane().point(uv)).expect("finite");
    for (pole, expected) in back
        .control_points()
        .iter()
        .zip([[1.0, 0.0], [2.0, 3.0], [4.0, 5.0]])
    {
        assert!(pole.get().distance(point([expected[0], expected[1], 0.0])) < 1.0e-12);
    }
    let far = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![origin(), Point3::new(f64::MAX, f64::MAX, -f64::MAX)],
        None,
        false,
    )
    .expect("spline");
    assert!(plane().image(&SolvedCurveGeometry::Nurbs(far)).is_err());
}

#[test]
fn a_spline_on_a_ruled_surface_follows_its_curve() {
    let arc = |scale: f64, height: f64| {
        spline(
            &[
                [scale, 0.0, height],
                [scale, scale, height],
                [0.0, scale, height],
            ],
            Some(vec![1.0, 0.5_f64.sqrt(), 1.0]),
            false,
        )
    };
    for (surface, curve) in [
        (cylinder(2.0), arc(2.0, 1.0)),
        (cone(1.0, 1.0, FRAC_PI_4), arc(4.0, 3.0)),
        (cone(1.0, 1.0, FRAC_PI_4), arc(2.0, -3.0)),
    ] {
        let form = RevolvedForm::of(&surface).expect("form");
        let nurbs = form.spline_image(&curve).expect("finite").expect("ruled");
        assert_eq!(nurbs.weights(), curve.weights());
        let pcurve = PcurveGeometry::PolarNurbs { nurbs };
        let curve = SolvedCurveGeometry::Nurbs(curve);
        for t in [0.0, 0.25, 0.5, 1.0] {
            let uv = pcurve_uv(Standard, &pcurve, t).expect("image").get();
            let lifted = surface_point_solved(Standard, &surface, uv.u, uv.v).expect("point");
            let stated = curve_point_solved(Standard, &curve, t).expect("point");
            assert!(lifted.get().distance(stated.get()) < 1.0e-12);
        }
    }
    let form = RevolvedForm::of(&sphere(2.0)).expect("form");
    assert_eq!(form.spline_image(&arc(2.0, 0.0)), Ok(None));
}

#[test]
fn a_control_polygon_states_where_it_meets_the_half_turn() {
    let form = RevolvedForm::of(&SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("cylinder"),
    ))
    .expect("form");
    let polar = |poles: &[[f64; 2]], periodic: bool| {
        let count = u32::try_from(poles.len()).expect("few poles");
        let knots = (0..count + 2).map(f64::from).collect::<Vec<_>>();
        let poles = poles.iter().map(|&[x, y]| Point3::new(x, y, 0.0)).collect();
        let curve = NurbsCurve::from_lanes(1, knots, poles, None, periodic).expect("spline");
        form.spline_image(&curve).expect("finite").expect("ruled")
    };
    let crossing = [[-1.0, -1.0], [-2.0, 0.5]];
    let around = [[1.0, -1.0], [1.0, 1.0]];
    let open = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
    let touching = [[1.0, -1.0], [-1.0, 0.0]];
    assert!(polar(&crossing, false).meets_half_turn());
    assert!(!polar(&around, false).meets_half_turn());
    assert!(!polar(&open, false).meets_half_turn());
    assert!(polar(&open, true).meets_half_turn());
    assert!(!polar(&touching, false).meets_half_turn());
    let side = polar(&touching, false).radial_control_points()[1].get().v;
    assert!(side == 0.0 && side.is_sign_negative());
}
