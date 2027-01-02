// SPDX-License-Identifier: Apache-2.0
//! Images of curves that are no lines in the parameters of a surface.

use std::f64::consts::{FRAC_PI_2, PI};

use cadmpeg_ir::eval::admission::EvaluationAdmission::Standard;
use cadmpeg_ir::eval::decode::{curve_point, pcurve_uv};
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, EllipseCurve, LineCurve, SphereSurface, TorusSurface,
};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::revolved::RevolvedForm;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::math::{Point3, Vector3};

use super::{place, traced};

const RADIUS: f64 = 5.0;
const GAP: f64 = 1e-6;
const X: Vector3 = Vector3 {
    x: 1.0,
    y: 0.0,
    z: 0.0,
};
const Z: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: 1.0,
};
const ORIGIN: Point3 = Point3 {
    x: 0.0,
    y: 0.0,
    z: 0.0,
};

fn sphere() -> RevolvedForm {
    (&SphereSurface::try_new(ORIGIN, Z, X, RADIUS).expect("a sphere")).into()
}

fn circle(center: Point3, axis: Vector3, reference: Vector3, radius: f64) -> SolvedCurveGeometry {
    SolvedCurveGeometry::Circle(
        CircleCurve::try_new(center, axis, reference, radius).expect("a circle"),
    )
}

#[test]
fn an_oblique_arc_has_an_image_that_follows_it() {
    let half = 0.5_f64.sqrt();
    let oblique = Vector3::new(half, 0.0, half);
    let across = Vector3::new(half, 0.0, -half);
    let y = Vector3::new(0.0, 1.0, 0.0);
    let cylinder = CylinderSurface::try_new(ORIGIN, Z, X, RADIUS).expect("a cylinder");
    let cone = ConeSurface::try_new(ORIGIN, Z, X, RADIUS, 1.0, 0.3).expect("a cone");
    let torus = TorusSurface::try_new(ORIGIN, Z, X, 3.0 * RADIUS, RADIUS).expect("a torus");
    let ellipse =
        EllipseCurve::try_new(ORIGIN, oblique, across, RADIUS / half, RADIUS).expect("an ellipse");
    // The plane through the center that touches the tube on two sides cuts a
    // torus in two circles.
    let slope = (1.0_f64 / 3.0).asin();
    let tilted = Vector3::new(-slope.sin(), 0.0, slope.cos());
    let villarceau = circle(Point3::new(0.0, RADIUS, 0.0), tilted, y, 3.0 * RADIUS);
    // A sphere around the axis of the cone has no oblique circle on it, so the
    // edge there is the cut of an oblique plane.
    let tangent = 0.3_f64.tan();
    let cut = |along: f64| RADIUS / (1.0 - tangent * along);
    let (far, near) = (cut(0.5), cut(-0.5));
    let middle = f64::midpoint(far, -near);
    let run = Vector3::new(1.0, 0.0, 0.5).scale(1.25_f64.sqrt().recip());
    let center = Point3::new(middle, 0.0, 0.5 * middle);
    let major = f64::midpoint(far, near) * 1.25_f64.sqrt();
    let minor = (tangent.mul_add(center.z, RADIUS).powi(2) - middle * middle).sqrt();
    let normal = run.cross(y);
    let on_cone = EllipseCurve::try_new(center, normal, run, major, minor).expect("an ellipse");
    let cases = [
        (
            "sphere",
            sphere(),
            circle(ORIGIN, oblique, across, RADIUS),
            [0.2, 2.9],
        ),
        (
            "cylinder",
            (&cylinder).into(),
            SolvedCurveGeometry::Ellipse(ellipse),
            [0.1, 6.0],
        ),
        (
            "cone",
            (&cone).into(),
            SolvedCurveGeometry::Ellipse(on_cone),
            [0.3, 5.0],
        ),
        ("torus", (&torus).into(), villarceau, [0.4, 5.5]),
    ];
    for (name, form, curve, range) in cases {
        let image = traced(Standard, form, &curve, range, [GAP, GAP])
            .expect("no limit")
            .unwrap_or_else(|| panic!("the {name} has an image"));
        for step in 0..=97 {
            let t = (range[1] - range[0]).mul_add(f64::from(step) / 97.0, range[0]);
            let uv = pcurve_uv(Standard, &image, t).expect("a point").get();
            let on_curve = curve_point(Standard, &curve, t).expect("a point").get();
            let gap = place(&form, uv).distance(on_curve);
            assert!(gap <= 1.5 * GAP, "{name} at {t}: {gap}");
        }
    }
}

#[test]
fn a_curve_beside_the_surface_or_through_its_pole_has_no_image() {
    let beside = circle(ORIGIN, Z, X, RADIUS + 0.1);
    let through = circle(ORIGIN, X, Vector3::new(0.0, 1.0, 0.0), RADIUS);
    for (curve, range) in [(&beside, [0.0, 1.0]), (&through, [0.0, PI])] {
        assert_eq!(
            traced(Standard, sphere(), curve, range, [GAP, GAP]),
            Ok(None)
        );
    }
    let to_pole = traced(Standard, sphere(), &through, [0.0, FRAC_PI_2], [GAP, GAP]);
    assert!(to_pole.expect("no limit").is_some());
}

#[test]
fn a_pole_between_the_first_places_of_a_trace_is_found() {
    let meridian = circle(ORIGIN, X, Vector3::new(0.0, 1.0, 0.0), RADIUS);
    for range in [
        // The pole is at the middle of the first span.
        [FRAC_PI_2 - 0.3, 15.0_f64.mul_add(0.3, FRAC_PI_2)],
        [0.1, 2.9],
        [1.0, 1.9],
        [FRAC_PI_2 - 1e-3, 2.5],
        [0.3, FRAC_PI_2 + 1e-3],
    ] {
        assert_eq!(
            traced(Standard, sphere(), &meridian, range, [GAP, GAP]),
            Ok(None),
            "{range:?}"
        );
    }
}

#[test]
fn a_curve_with_a_corner_beside_a_cylinder_keeps_an_image_that_follows_it() {
    const BESIDE: f64 = 3e-3;
    let cylinder = CylinderSurface::try_new(ORIGIN, Z, X, RADIUS).expect("a cylinder");
    let form = RevolvedForm::from(&cylinder);
    let at = |angle: f64, height: f64| {
        let (sine, cosine) = angle.sin_cos();
        let radius = RADIUS + BESIDE;
        Point3::new(radius * cosine, radius * sine, height)
    };
    for step in 1..40 {
        let corner = f64::from(step) / 40.0;
        let poles = vec![at(0.0, 0.0), at(0.02, 0.1), at(0.03, -0.1)];
        let curve =
            NurbsCurve::from_checked_lanes(1, vec![0.0, 0.0, corner, 1.0, 1.0], poles, None, false)
                .expect("a curve");
        let curve = SolvedCurveGeometry::Nurbs(curve);
        let image = traced(Standard, form, &curve, [0.0, 1.0], [GAP / 20.0, GAP])
            .expect("no limit")
            .unwrap_or_else(|| panic!("an image with a corner at {corner}"));
        for part in 0..=997 {
            let t = f64::from(part) / 997.0;
            let uv = pcurve_uv(Standard, &image, t).expect("a point").get();
            let on_curve = curve_point(Standard, &curve, t).expect("a point").get();
            let gap = place(&form, uv).distance(on_curve);
            assert!(gap <= BESIDE + GAP, "{corner}, {t}: {gap}");
        }
    }
}

#[test]
fn a_curve_close_beside_a_pole_keeps_an_image_that_follows_it() {
    // The circle is the cut of a plane that leaves the pole out by 0.1 mm.
    let radius = (RADIUS * RADIUS - 0.01).sqrt();
    let center = Point3::new(0.1, 0.0, 0.0);
    let beside = circle(center, X, Vector3::new(0.0, 1.0, 0.0), radius);
    let image = traced(Standard, sphere(), &beside, [0.1, 2.9], [GAP, GAP])
        .expect("no limit")
        .expect("an image");
    for part in 0..=997 {
        let t = 2.8_f64.mul_add(f64::from(part) / 997.0, 0.1);
        let uv = pcurve_uv(Standard, &image, t).expect("a point").get();
        let on_curve = curve_point(Standard, &beside, t).expect("a point").get();
        let gap = place(&sphere(), uv).distance(on_curve);
        assert!(gap <= 2.0 * GAP, "{t}: {gap}");
    }
}

#[test]
fn a_curve_beside_a_cone_is_traced_at_its_nearest_points() {
    const BESIDE: f64 = 1e-3;
    let cone = ConeSurface::try_new(ORIGIN, Z, X, RADIUS, 1.0, PI / 4.0).expect("a cone");
    let form = RevolvedForm::from(&cone);
    let curve = circle(ORIGIN, Z, X, RADIUS + BESIDE);
    let image = traced(Standard, form, &curve, [0.0, 1.0], [GAP, GAP])
        .expect("no limit")
        .expect("an image");
    let uv = pcurve_uv(Standard, &image, 0.5).expect("a point").get();
    let on_curve = curve_point(Standard, &curve, 0.5).expect("a point").get();
    let gap = place(&form, uv).distance(on_curve);
    assert!((gap - BESIDE * 0.5_f64.sqrt()).abs() <= GAP, "{gap}");
}

#[test]
fn an_edge_that_ends_beside_the_tip_of_a_cone_keeps_its_angle() {
    const BESIDE: f64 = 2e-4;
    let cone = ConeSurface::try_new(ORIGIN, Z, X, RADIUS, 1.0, PI / 4.0).expect("a cone");
    let tip = Point3::new(0.0, BESIDE, -RADIUS);
    let half = 0.5_f64.sqrt();
    let along = Vector3::new(half, 0.0, half);
    let line = LineCurve::try_new(tip, along).expect("a line");
    let line = SolvedCurveGeometry::Line(line);
    let form = RevolvedForm::from(&cone);
    let image = traced(Standard, form, &line, [0.0, RADIUS], [GAP, 2.0 * BESIDE])
        .expect("no limit")
        .expect("an image");
    for part in 0..=64 {
        let t = RADIUS * f64::from(part) / 64.0;
        let uv = pcurve_uv(Standard, &image, t).expect("a point").get();
        let on_curve = curve_point(Standard, &line, t).expect("a point").get();
        let gap = place(&form, uv).distance(on_curve);
        assert!(
            gap <= 2.0 * BESIDE && uv.u.abs() <= 0.01,
            "{t}: {gap}, {uv:?}"
        );
    }
}
