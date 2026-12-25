// SPDX-License-Identifier: Apache-2.0
//! Great-circle pcurves on a sphere and their split at the poles.

use cadmpeg_ir::geometry::analytic::{CircleCurve, SphereSurface};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::revolved::RevolvedForm;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::math::{Point2, Point3, Vector3};

use crate::test_support::with_decode_context;
use crate::xt::emitted::project::SphereLineSpan;

fn meridian_poles(interval: [f64; 2], phase: f64, margin: f64) -> Vec<f64> {
    crate::xt::emitted::project::meridian_poles(interval, phase, margin).collect()
}

fn assert_close(actual: &[f64], expected: &[f64]) {
    assert_eq!(actual.len(), expected.len(), "{actual:?} != {expected:?}");
    for (actual, expected) in actual.iter().zip(expected) {
        assert!(
            (actual - expected).abs() < 1.0e-12,
            "{actual:?} != {expected:?}"
        );
    }
}

/// The unit sphere, and its great circle that has the latitude `phase + t` at
/// `longitude`.
fn meridian(longitude: f64, phase: f64) -> (RevolvedForm, SolvedCurveGeometry) {
    let sphere = SphereSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        1.0,
    )
    .expect("sphere");
    let circle = CircleCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(longitude.sin(), -longitude.cos(), 0.0),
        Vector3::new(
            phase.cos() * longitude.cos(),
            phase.cos() * longitude.sin(),
            phase.sin(),
        ),
        1.0,
    )
    .expect("great circle");
    (
        RevolvedForm::from(&sphere),
        SolvedCurveGeometry::Circle(circle),
    )
}

/// The origin and the direction of the chart line at the parameter `at`.
fn meridian_line(longitude: f64, phase: f64, at: f64) -> (Point2, Point2) {
    let (sphere, circle) = meridian(longitude, phase);
    line_of(&sphere.image(&circle, at).expect("meridian").pcurve)
}

fn line_of(geometry: &PcurveGeometry) -> (Point2, Point2) {
    let PcurveGeometry::Line(line) = geometry else {
        panic!("{geometry:?} is not a line");
    };
    (line.origin().get(), *line.direction().as_raw())
}

/// The spans over `interval` of the meridian at `longitude` with the latitude
/// `phase + t`.
fn meridian_spans(
    longitude: f64,
    phase: f64,
    interval: Option<[f64; 2]>,
    reversed: bool,
) -> Vec<SphereLineSpan> {
    let (sphere, circle) = meridian(longitude, phase);
    with_decode_context(|ctx| {
        crate::xt::emitted::project::meridian_spans(
            ctx, &sphere, &circle, interval, 1.0e-10, reversed,
        )
        .expect("spans")
    })
}

/// Every chart point of the image over each piece of `bounds` lifts to the
/// circle point of latitude `phase + t` at `longitude`, inside the poles.
fn assert_meridian_preserves_circle(longitude: f64, phase: f64, bounds: &[f64]) {
    use std::f64::consts::FRAC_PI_2;
    for pair in bounds.windows(2) {
        let (origin, direction) = meridian_line(longitude, phase, pair[0].midpoint(pair[1]));
        for fraction in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let parameter = pair[0] + fraction * (pair[1] - pair[0]);
            let u = origin.u + parameter * direction.u;
            let v = origin.v + parameter * direction.v;
            assert!(v.abs() <= FRAC_PI_2 + 1.0e-12, "latitude {v} off the chart");
            let latitude = phase + parameter;
            let actual = [v.cos() * u.cos(), v.cos() * u.sin(), v.sin()];
            let expected = [
                latitude.cos() * longitude.cos(),
                latitude.cos() * longitude.sin(),
                latitude.sin(),
            ];
            for (actual, expected) in actual.into_iter().zip(expected) {
                assert!((actual - expected).abs() < 1.0e-12);
            }
        }
    }
}

#[test]
fn spherical_meridian_splits_at_both_interior_poles() {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    let poles = meridian_poles([0.0, TAU], 0.0, 1.0e-10);
    assert_eq!(poles, vec![FRAC_PI_2, PI + FRAC_PI_2]);
    assert!(meridian_poles([FRAC_PI_2, PI + FRAC_PI_2], 0.0, 1.0e-10).is_empty());
}

#[test]
fn spherical_meridian_splits_at_every_pole_of_a_long_interval() {
    use std::f64::consts::{FRAC_PI_2, PI};
    let expected: Vec<f64> = (0..5)
        .map(|step| f64::from(step) * PI + FRAC_PI_2)
        .collect();
    assert_close(&meridian_poles([0.0, 5.0 * PI], 0.0, 1.0e-10), &expected);
    let mut bounds = vec![0.0];
    bounds.extend(&expected);
    bounds.push(5.0 * PI);
    assert_meridian_preserves_circle(0.3, 0.0, &bounds);
}

#[test]
fn spherical_meridian_keeps_a_pole_within_the_margin_of_an_end() {
    use std::f64::consts::FRAC_PI_2;
    let (phase, margin) = (0.4, 1.0e-10);
    let pole = FRAC_PI_2 - phase;
    assert_close(&meridian_poles([0.0, 2.0], phase, margin), &[pole]);
    assert!(meridian_poles([pole - 0.5 * margin, 2.0], phase, margin).is_empty());
    assert!(meridian_poles([0.0, pole + 0.5 * margin], phase, margin).is_empty());
}

#[test]
fn spherical_meridian_chart_fold_preserves_the_model_space_circle() {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    assert_meridian_preserves_circle(0.3, 0.0, &[0.0, FRAC_PI_2, PI + FRAC_PI_2, TAU]);
}

#[test]
fn spherical_meridian_fold_crosses_to_the_opposite_longitude_of_either_sign() {
    use std::f64::consts::TAU;
    let phase = 0.7;
    let mut bounds = vec![0.0];
    bounds.extend(meridian_poles([0.0, TAU], phase, 1.0e-10));
    bounds.push(TAU);
    assert_eq!(bounds.len(), 4);
    for longitude in [-0.3, -0.0, 0.0, 2.5] {
        assert_meridian_preserves_circle(longitude, phase, &bounds);
    }
    let middle = bounds[1].midpoint(bounds[2]);
    let (origin, direction) = meridian_line(-0.3, phase, middle);
    assert!((origin.u - (std::f64::consts::PI - 0.3)).abs() < 1.0e-12);
    assert_eq!(direction.v, -1.0);
    let (origin, _) = meridian_line(-0.0, phase, middle);
    assert_eq!(origin.u, std::f64::consts::PI);
}

#[test]
fn spherical_meridian_reversed_coedge_runs_its_pieces_backwards() {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    let spans = |reversed| meridian_spans(0.3, 0.0, Some([0.0, TAU]), reversed);
    let forward = spans(false);
    let backward = spans(true);
    let ranges = |spans: &[SphereLineSpan]| {
        spans
            .iter()
            .map(|span| span.range.expect("split piece range"))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        ranges(&forward),
        [
            [0.0, FRAC_PI_2],
            [FRAC_PI_2, PI + FRAC_PI_2],
            [PI + FRAC_PI_2, TAU],
        ]
    );
    assert_eq!(
        ranges(&backward),
        [
            [TAU, PI + FRAC_PI_2],
            [PI + FRAC_PI_2, FRAC_PI_2],
            [FRAC_PI_2, 0.0],
        ]
    );
    for (forward, backward) in forward.iter().zip(backward.iter().rev()) {
        assert_eq!(forward.geometry, backward.geometry);
    }
}

#[test]
fn spherical_meridian_without_a_stored_range_splits_between_its_vertices() {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    let (start, end) = (PI / 3.0, 2.0 * PI / 3.0);
    assert_eq!(
        crate::xt::emitted::project::meridian_interval(Some([0.0, 1.0]), Some([start, end]), false),
        Some([0.0, 1.0])
    );
    assert_eq!(
        crate::xt::emitted::project::meridian_interval(None, Some([1.0, 1.0]), true),
        Some([1.0, 1.0 + TAU])
    );
    assert_eq!(
        crate::xt::emitted::project::meridian_interval(None, None, false),
        None
    );
    let interval = crate::xt::emitted::project::meridian_interval(None, Some([start, end]), false);
    assert_eq!(interval, Some([start, end]));
    let spans = meridian_spans(0.0, 0.0, interval, false);
    let ranges: Vec<_> = spans.iter().filter_map(|span| span.range).collect();
    assert_eq!(ranges, [[start, FRAC_PI_2], [FRAC_PI_2, end]]);
    for span in &spans {
        let (origin, direction) = line_of(&span.geometry);
        for parameter in span.range.expect("split piece range") {
            let latitude = origin.v + parameter * direction.v;
            assert!(latitude.abs() <= FRAC_PI_2 + 1.0e-12, "latitude {latitude}");
        }
    }
}
