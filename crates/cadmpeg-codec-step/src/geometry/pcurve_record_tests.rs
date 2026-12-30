// SPDX-License-Identifier: Apache-2.0
//! Records written for a curve in a surface parameter plane.

use cadmpeg_ir::geometry::pcurve::{
    CirclePcurve, LinePcurve, PcurveGeometry, PlacedPcurve, TrimmedPcurve,
};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::transform::Transform2;

use crate::writer::Emitter;

fn written(geometry: &PcurveGeometry) -> Option<String> {
    let mut emitter = Emitter::new();
    super::pcurve(&mut emitter, geometry)?;
    Some(emitter.into_lines().join("\n"))
}

#[test]
fn a_trimmed_pcurve_states_parameter_values() {
    let line = LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).expect("line");
    let trimmed = TrimmedPcurve::try_new([0.0, 1.0], true, Box::new(PcurveGeometry::Line(line)))
        .expect("trimmed");
    let text = written(&PcurveGeometry::Trimmed(trimmed)).expect("a record");
    assert!(text.contains("TRIMMED_CURVE('',#"), "{text}");
    assert!(text.contains("(PARAMETER_VALUE(0.))"), "{text}");
    assert!(text.contains("(PARAMETER_VALUE(1.))"), "{text}");
    assert!(text.contains(",.T.,.PARAMETER."), "{text}");
}

#[test]
fn a_small_uniform_scale_still_writes_the_placed_circle() {
    let circle = CirclePcurve::try_new(
        Point2::new(0.0, 0.0),
        Point2::new(1.0, 0.0),
        Point2::new(0.0, 1.0),
        2.0,
    )
    .expect("circle");
    let transform = Transform2::affine([[1.0e-13, 0.0, 0.0], [0.0, 1.0e-13, 0.0]]).expect("scale");
    let placed = PcurveGeometry::Transformed(
        PlacedPcurve::try_new(Box::new(PcurveGeometry::Circle(circle)), transform).expect("placed"),
    );
    let text = written(&placed).expect("a finite similarity has a record");
    assert!(
        text.contains("CIRCLE(") || text.contains("CURVE_REPLICA("),
        "{text}"
    );
}

#[test]
fn a_shear_writes_no_curve() {
    let circle = CirclePcurve::try_new(
        Point2::new(0.0, 0.0),
        Point2::new(1.0, 0.0),
        Point2::new(0.0, 1.0),
        2.0,
    )
    .expect("circle");
    let transform = Transform2::affine([[1.0, 0.5, 0.0], [0.0, 1.0, 0.0]]).expect("shear");
    let placed = PcurveGeometry::Transformed(
        PlacedPcurve::try_new(Box::new(PcurveGeometry::Circle(circle)), transform).expect("placed"),
    );
    assert!(written(&placed).is_none());
}
