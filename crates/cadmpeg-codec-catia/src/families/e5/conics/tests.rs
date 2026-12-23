// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::View;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::{curve_point, pcurve_uv};
use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface, SphereSurface};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};

use super::{great_circle, plane_conic, ChartFunction, E5Arc};
use crate::families::e5::graph::{parse_pcurve_payload, E5Pcurve};
use crate::families::e5::records::E5Surface;
use crate::nurbs::LaneRefusals;
use crate::test_support::test_b5::finite_pair;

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

fn carrier(geometry: SolvedSurfaceGeometry, uv_scale: [f64; 2]) -> E5Surface {
    E5Surface {
        pos: 0,
        record_id: 1,
        geometry: SurfaceGeometry::Solved(geometry),
        uv_scale: finite_pair(uv_scale),
        procedure: None,
        assumed_form: false,
    }
}

fn plane() -> PlaneSurface {
    PlaneSurface::try_new(ORIGIN, Z, X).expect("plane")
}

fn plane_carrier() -> E5Surface {
    carrier(SolvedSurfaceGeometry::Plane(plane()), [1.0, 1.0])
}

fn scalars(values: &[f64]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn linear(constant: f64, rate: f64) -> Vec<u8> {
    [vec![1, 0, 0x81], scalars(&[constant, rate, 0.0])].concat()
}

fn cosine(amplitude: f64, phase: f64, rate: f64, offset: f64) -> Vec<u8> {
    [vec![2, 0], scalars(&[amplitude, phase, rate, offset])].concat()
}

fn quotient(numerator: &[u8], denominator: &[u8]) -> Vec<u8> {
    [&[3, 0], numerator, denominator].concat()
}

fn combination(operands: [f64; 3], first: &[u8], second: &[u8]) -> Vec<u8> {
    [&[4, 0, 0x82], &scalars(&operands)[..], first, second].concat()
}

fn function_pcurve(range: [f64; 2], u: &[u8], v: &[u8]) -> E5Pcurve {
    let payload = [
        &[0x81, 0x81],
        &scalars(&[range[0], range[1], -10.0, 10.0])[..],
        u,
        v,
    ]
    .concat();
    parse_pcurve_payload(0x9b, &payload).expect("function p-curve")
}

fn chart_values(pcurve: &E5Pcurve, t: f64) -> [f64; 2] {
    let E5Pcurve::Functions { chart: [u, v], .. } = pcurve else {
        panic!("function p-curve");
    };
    [u.value(t), v.value(t)]
}

fn assert_near(actual: Point2, expected: [f64; 2]) {
    assert!(
        (actual.u - expected[0]).abs() < 1.0e-12 && (actual.v - expected[1]).abs() < 1.0e-12,
        "{actual:?} is not {expected:?}"
    );
}

fn uv_at(geometry: &PcurveGeometry, parameter: f64) -> Point2 {
    let uv = pcurve_uv(EvaluationAdmission::Standard, geometry, parameter)
        .expect("evaluate the p-curve");
    Point2::new(uv.u, uv.v)
}

#[test]
fn chart_functions_state_the_values_of_their_tags() {
    let read = |bytes: &[u8]| {
        let mut view = View::over_retained(bytes);
        let function = ChartFunction::read(&mut view)?;
        view.is_empty().then_some(function)
    };
    let t = 0.75_f64;
    let first = 2.0 + 3.0 * t;
    let second = 4.0 * (2.0 * t - 0.5).cos() + 7.0;
    let sum = combination(
        [2.0, -1.0, 0.25],
        &linear(2.0, 3.0),
        &cosine(4.0, 0.5, 2.0, 7.0),
    );
    for (bytes, expected) in [
        (linear(2.0, 3.0), first),
        (cosine(4.0, 0.5, 2.0, 7.0), second),
        (
            quotient(&linear(2.0, 3.0), &cosine(4.0, 0.5, 2.0, 7.0)),
            first / second,
        ),
        (sum, 2.0 * first - second + 0.25),
        (
            [vec![7, 0], scalars(&[5.0, 0.4, 1.5, 0.2, 1.0])].concat(),
            5.0 * (0.4 * (1.5 * t + 0.2).cos()).atan() + 1.0,
        ),
    ] {
        let value = read(&bytes).expect("function").value(t);
        assert!((value - expected).abs() < 1.0e-14, "{value} {expected}");
    }

    let mut wide_count = linear(2.0, 3.0);
    wide_count.splice(2..3, 1_u32.to_le_bytes());
    assert_eq!(read(&wide_count), read(&linear(2.0, 3.0)));
    assert!(read(&[5, 0]).is_none());
    assert!(read(&[3, 0].repeat(64)).is_none());
}

#[test]
fn ellipse_pcurve_places_its_ends_on_the_rotated_axes() {
    let payload = |tail: &[f64]| {
        let mut payload = vec![0x81, 0x81];
        payload.extend_from_slice(&scalars(&[1.0, 2.0]));
        payload.extend_from_slice(&[1, 0, 0, 0, 1, 0, 0, 0]);
        payload.extend_from_slice(&scalars(&[3.0, 4.0]));
        payload.extend_from_slice(&scalars(&[std::f64::consts::FRAC_PI_2]));
        payload.extend_from_slice(&scalars(&[0.0, 5.0 * std::f64::consts::FRAC_PI_2]));
        payload.extend_from_slice(&scalars(tail));
        payload
    };
    let pcurve = parse_pcurve_payload(0x98, &payload(&[1.0])).expect("ellipse");
    assert_eq!(
        parse_pcurve_payload(0x98, &payload(&[1.0, 6.0])),
        Some(pcurve.clone())
    );
    assert_eq!(parse_pcurve_payload(0x98, &payload(&[2.0])), None);

    let arc = E5Arc::of(&pcurve, &plane_carrier()).expect("arc");
    let end = arc.angle(pcurve.native_range()[1]);
    assert!((end - std::f64::consts::FRAC_PI_2).abs() < 1.0e-15);
    assert_near(arc.uv(0.0), [1.0, 5.0]);
    assert_near(arc.uv(end), [-3.0, 2.0]);
}

#[test]
fn arc_states_each_break_and_stays_on_the_circle() {
    let mut payload = vec![0x81, 0x81];
    payload.extend_from_slice(&scalars(&[1.0, 2.0]));
    payload.extend_from_slice(&[1, 0, 0, 0, 1, 0, 0, 0]);
    payload.extend_from_slice(&scalars(&[2.0, 0.0, 6.0, 0.0, 0.0]));
    let pcurve = parse_pcurve_payload(0x97, &payload).expect("circle");
    let arc = E5Arc::of(&pcurve, &plane_carrier()).expect("arc");
    let breaks = [0.0, 0.7, 3.0];
    let geometry = arc
        .geometry(&breaks, &mut LaneRefusals::new(), "fixture")
        .expect("rational arc");
    for angle in breaks {
        assert_near(
            uv_at(&geometry, angle),
            [1.0 + 2.0 * angle.cos(), 2.0 + 2.0 * angle.sin()],
        );
    }
    for angle in [0.3, 1.1, 2.4] {
        let uv = uv_at(&geometry, angle);
        assert!(((uv.u - 1.0).hypot(uv.v - 2.0) - 2.0).abs() < 1.0e-12);
    }
    assert!(arc
        .geometry(&[1.0, 1.0], &mut LaneRefusals::new(), "fixture")
        .is_none());
}

#[test]
fn quotients_with_one_denominator_state_a_conic() {
    let denominator = cosine(0.5, 0.0, 2.0, 1.0);
    let pcurve = function_pcurve(
        [0.0, 1.0],
        &quotient(&cosine(3.0, 0.2, 2.0, 0.0), &denominator),
        &quotient(&cosine(2.0, 1.4, 2.0, 0.5), &denominator),
    );
    let arc = E5Arc::of(&pcurve, &plane_carrier()).expect("conic");
    for t in [0.0, 0.4, 1.0] {
        assert!((arc.angle(t) - 2.0 * t).abs() < 1.0e-15);
        assert_near(arc.uv(arc.angle(t)), chart_values(&pcurve, t));
    }
    let geometry = arc
        .geometry(&[0.0, 2.0], &mut LaneRefusals::new(), "fixture")
        .expect("rational conic");
    assert_near(uv_at(&geometry, 0.0), chart_values(&pcurve, 0.0));
    assert_near(uv_at(&geometry, 2.0), chart_values(&pcurve, 1.0));

    let other = function_pcurve(
        [0.0, 1.0],
        &quotient(&cosine(3.0, 0.2, 2.0, 0.0), &cosine(0.25, 0.0, 2.0, 1.0)),
        &quotient(&cosine(2.0, 1.4, 2.0, 0.5), &denominator),
    );
    assert_eq!(E5Arc::of(&other, &plane_carrier()), None);
}

#[test]
fn a_linear_azimuth_and_a_cosine_height_state_a_cylinder_section() {
    let radius = 2.0;
    let surface = carrier(
        SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(ORIGIN, Z, X, radius).expect("cylinder"),
        ),
        [1.0 / radius, 1.0],
    );
    for rate in [1.0, -1.0] {
        let pcurve = function_pcurve(
            [0.0, 2.0],
            &linear(0.6, radius * rate),
            &cosine(3.0, 0.4, 1.0, 5.0),
        );
        let arc = E5Arc::of(&pcurve, &surface).expect("section");
        let geometry = arc
            .geometry(&[0.0, 2.0], &mut LaneRefusals::new(), "fixture")
            .expect("polar arc");
        assert!(matches!(geometry, PcurveGeometry::PolarNurbs { .. }));
        for t in [0.0, 2.0] {
            let [u, v] = chart_values(&pcurve, t);
            assert_near(arc.uv(t), [u / radius, v]);
            assert_near(uv_at(&geometry, t), [u / radius, v]);
        }
    }
    let unequal_rates = function_pcurve(
        [0.0, 2.0],
        &linear(0.6, radius),
        &cosine(3.0, 0.4, 1.5, 5.0),
    );
    assert_eq!(E5Arc::of(&unequal_rates, &surface), None);
}

#[test]
fn a_linear_azimuth_and_an_arc_tangent_latitude_state_a_great_circle() {
    let radius = 4.0;
    let surface = carrier(
        SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(ORIGIN, Z, X, radius).expect("sphere"),
        ),
        [1.0 / radius; 2],
    );
    for rate in [0.5, -0.5] {
        let pcurve = function_pcurve(
            [0.0, 2.0],
            &linear(0.8, radius * 0.5),
            &[vec![7, 0], scalars(&[radius, 0.7, rate, 0.3, 0.0])].concat(),
        );
        let circle = PcurveGeometry::SphericalGreatCircle(
            great_circle(&pcurve, &surface).expect("great circle"),
        );
        for t in [0.0, 0.9, 2.0] {
            let [u, v] = chart_values(&pcurve, t);
            assert_near(uv_at(&circle, t), [u / radius, v / radius]);
        }
        assert!(great_circle(&pcurve, &plane_carrier()).is_none());
    }
}

#[test]
fn plane_conic_separates_circles_from_ellipses() {
    let columns = |rows: [[f64; 2]; 3]| rows.map(|[u, v]| Point2::new(u, v));
    let (circle, phase) =
        plane_conic(&plane(), columns([[1.0, 2.0], [0.0, 3.0], [-3.0, 0.0]])).expect("circle");
    assert_eq!(phase, 0.0);
    let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) = circle else {
        panic!("circle");
    };
    assert_eq!(circle.radius().get(), 3.0);
    assert_eq!(*circle.frame().axis().as_raw(), Z);

    let conic = columns([[1.0, 2.0], [2.0, 1.0], [0.5, -3.0]]);
    let (ellipse, phase) = plane_conic(&plane(), conic).expect("ellipse");
    for angle in [0.0_f64, 1.0, 4.0] {
        let point = curve_point(EvaluationAdmission::Standard, &ellipse, angle - phase)
            .expect("evaluate the ellipse");
        let [center, p, q] = conic;
        assert_near(
            Point2::new(point.x, point.y),
            [
                center.u + p.u * angle.cos() + q.u * angle.sin(),
                center.v + p.v * angle.cos() + q.v * angle.sin(),
            ],
        );
        assert_eq!(point.z, 0.0);
    }
}
