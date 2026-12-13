// SPDX-License-Identifier: Apache-2.0
//! Pcurves placed by a two-dimensional affine map.
use cadmpeg_ir::geometry::pcurve::{
    CirclePcurve, LinePcurve, PcurveGeometry, PlacedPcurve, PolarHarmonicPcurve,
};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::transform::Transform2;

use super::super::pcurve_nurbs;

const TAU: f64 = std::f64::consts::TAU;

fn line(origin: [f64; 2], direction: [f64; 2]) -> PcurveGeometry {
    PcurveGeometry::Line(
        LinePcurve::try_new(
            Point2::new(origin[0], origin[1]),
            Point2::new(direction[0], direction[1]),
        )
        .expect("line"),
    )
}

fn placed(basis: PcurveGeometry, rows: [[f64; 3]; 2]) -> PcurveGeometry {
    PcurveGeometry::Transformed(
        PlacedPcurve::try_new(
            Box::new(basis),
            Transform2::affine(rows).expect("finite map"),
        )
        .expect("placed"),
    )
}

fn near(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() <= 1e-12 && (a[1] - b[1]).abs() <= 1e-12
}

#[test]
fn a_mirrored_line_pcurve_maps_its_ends_through_the_map() {
    let geometry = placed(
        line([0.0, -20.0], [1.0, 0.0]),
        [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
    );
    let curve = pcurve_nurbs(&geometry, Some([0.0, TAU])).expect("placed line");
    let [low, high] = curve.domain().expect("domain");
    assert!(near(curve.point_at(low).expect("start"), [0.0, -20.0]));
    assert!(near(curve.point_at(high).expect("end"), [-TAU, -20.0]));
}

#[test]
fn a_placed_circle_pcurve_lies_on_the_image_circle() {
    let circle = PcurveGeometry::Circle(
        CirclePcurve::try_new(
            Point2::new(1.0, 2.0),
            Point2::new(1.0, 0.0),
            Point2::new(0.0, 1.0),
            0.5,
        )
        .expect("circle"),
    );
    // A quarter turn about the origin, then a shift by (3, 4): the center
    // (1, 2) maps to (1, 5).
    let geometry = placed(circle, [[0.0, -1.0, 3.0], [1.0, 0.0, 4.0]]);
    let curve = pcurve_nurbs(&geometry, Some([0.0, TAU])).expect("placed circle");
    let [low, high] = curve.domain().expect("domain");
    for step in 0..=16 {
        let t = low + (high - low) * f64::from(step) / 16.0;
        let [u, v] = curve.point_at(t).expect("point");
        assert!(
            ((u - 1.0).portable_hypot(v - 5.0) - 0.5).abs() <= 1e-12,
            "{u} {v}"
        );
    }
    assert!(near(curve.point_at(low).expect("start"), [1.0, 5.5]));
}

#[test]
fn nested_placements_compose() {
    let inner = placed(
        line([0.0, 0.0], [1.0, 0.0]),
        [[2.0, 0.0, 1.0], [0.0, 1.0, 0.0]],
    );
    let geometry = placed(inner, [[1.0, 0.0, 0.0], [0.0, 1.0, 5.0]]);
    let curve = pcurve_nurbs(&geometry, Some([0.0, 1.0])).expect("nested");
    let [low, high] = curve.domain().expect("domain");
    assert!(near(curve.point_at(low).expect("start"), [1.0, 5.0]));
    assert!(near(curve.point_at(high).expect("end"), [3.0, 5.0]));
}

#[test]
fn a_singular_map_is_not_written() {
    let geometry = placed(
        line([0.0, 0.0], [1.0, 0.0]),
        [[1.0, 2.0, 0.0], [2.0, 4.0, 0.0]],
    );
    assert!(pcurve_nurbs(&geometry, Some([0.0, 1.0])).is_none());
}

#[test]
fn a_placed_basis_with_no_nurbs_form_is_not_written() {
    let basis = PcurveGeometry::PolarHarmonic(
        PolarHarmonicPcurve::try_new(
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
            Point2::new(0.0, 1.0),
            0.0,
            1.0,
            0.0,
        )
        .expect("polar harmonic"),
    );
    let geometry = placed(basis, [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
    assert!(pcurve_nurbs(&geometry, Some([0.0, 1.0])).is_none());
}

#[test]
fn a_map_whose_image_overflows_is_not_written() {
    let geometry = placed(
        line([0.0, 0.0], [1.0, 0.0]),
        [[f64::MAX, 0.0, 0.0], [0.0, 1.0, 0.0]],
    );
    assert!(pcurve_nurbs(&geometry, Some([0.0, 4.0])).is_none());
}
