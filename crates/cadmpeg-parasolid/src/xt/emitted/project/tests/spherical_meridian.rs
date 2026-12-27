// SPDX-License-Identifier: Apache-2.0
//! Great-circle pcurves on a sphere and their split at the poles.

use cadmpeg_ir::geometry::analytic::{CircleCurve, SphereSurface};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::revolved::RevolvedForm;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::math::{Point2, Point3, Vector3};

use crate::test_support::with_decode_context;
use crate::xt::emitted::project::SphereLineSpan;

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

fn line_of(geometry: &PcurveGeometry) -> (Point2, Point2) {
    let PcurveGeometry::Line(line) = geometry else {
        panic!("{geometry:?} is not a line");
    };
    (line.origin().get(), *line.direction().as_raw())
}

fn meridian_spans(
    longitude: f64,
    phase: f64,
    interval: Option<[f64; 2]>,
    reversed: bool,
) -> Vec<SphereLineSpan> {
    spans_with_margin(longitude, phase, interval, 1.0e-10, reversed)
}

fn spans_with_margin(
    longitude: f64,
    phase: f64,
    interval: Option<[f64; 2]>,
    margin: f64,
    reversed: bool,
) -> Vec<SphereLineSpan> {
    let (sphere, circle) = meridian(longitude, phase);
    with_decode_context(|ctx| {
        crate::xt::emitted::project::meridian_spans(
            ctx, &sphere, &circle, interval, margin, reversed,
        )
        .expect("spans")
    })
}

#[test]
fn spherical_meridian_splits_at_the_pole_of_a_sphere_smaller_than_its_tolerance() {
    use std::f64::consts::{FRAC_PI_2, PI};
    for margin in [FRAC_PI_2, 2.0, 1.0e3] {
        let spans = spans_with_margin(0.3, 0.0, Some([0.0, PI]), margin, false);
        let ranges: Vec<_> = spans.iter().map(|span| span.range).collect();
        assert_eq!(ranges, [Some([0.0, FRAC_PI_2]), Some([FRAC_PI_2, PI])]);
    }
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
