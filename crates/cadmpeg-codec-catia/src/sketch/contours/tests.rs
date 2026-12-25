// SPDX-License-Identifier: Apache-2.0
use std::collections::BTreeMap;

use cadmpeg_ir::design::ids::{FeatureId, SketchId};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::units::FinitePoint2;

use super::*;
use crate::sketch::record::{SketchCurve, SketchSpline};

fn id(name: &str) -> SketchEntityId {
    SketchEntityId::mint(format!("catia:outer:sketch-entity#{name}")).unwrap()
}

fn at([u, v]: [f64; 2]) -> FinitePoint2 {
    FinitePoint2::new(Point2::new(u, v)).unwrap()
}

fn line(name: &str, start: [f64; 2], end: [f64; 2]) -> SketchCurve {
    drawn(
        name,
        PlanarCurve::Line {
            start: at(start),
            end: at(end),
        },
    )
}

fn circle(name: &str) -> SketchCurve {
    drawn(
        name,
        PlanarCurve::Circle {
            center: at([50.0, 50.0]),
            radius: PositiveLength::new(1.0).unwrap(),
        },
    )
}

fn drawn(name: &str, curve: PlanarCurve) -> SketchCurve {
    SketchCurve {
        id: id(name),
        native_ref: name.to_owned(),
        curve,
        construction: Some(false),
        centerline: None,
    }
}

fn sketch(curves: Vec<SketchCurve>) -> SketchRecord {
    SketchRecord {
        id: SketchId::mint("catia:outer:sketch#s").unwrap(),
        feature: FeatureId::mint("catia:outer:feature#s").unwrap(),
        native_ref: "s".to_owned(),
        compact: true,
        frame: None,
        curves,
        splines: Vec::new(),
        projections: Vec::new(),
        points: BTreeMap::new(),
        unstated_constraints: false,
        unread: Unread::Source,
    }
}

/// Whether a feature that generates from the elements `generators` uses each
/// contour of `sketch`.
fn used(sketch: &SketchRecord, generators: &[&str]) -> bool {
    let generators = generators.iter().map(|name| id(name)).collect::<Vec<_>>();
    each_used(sketch, &generators.iter().collect())
}

/// Two lines whose ends meet within the tolerance of a model.
fn corner() -> Vec<SketchCurve> {
    vec![
        line("a", [0.0, 0.0], [4.0, 0.0]),
        line("b", [4.0, 5.0e-4], [4.0, 3.0]),
    ]
}

#[test]
fn a_feature_uses_the_only_run_of_its_sketch() {
    assert!(used(&sketch(corner()), &[]));
    assert!(used(&sketch(vec![circle("c")]), &[]));
    let mut triangle = corner();
    triangle.push(line("c", [4.0, 3.0], [0.0, 0.0]));
    assert!(used(&sketch(triangle), &[]));
}

#[test]
fn a_curve_with_a_mark_and_a_point_are_no_contour() {
    let mut curves = corner();
    curves.push(SketchCurve {
        construction: Some(true),
        ..circle("axis")
    });
    curves.push(SketchCurve {
        construction: None,
        ..drawn("point", PlanarCurve::Point(at([9.0, 9.0])))
    });
    assert!(used(&sketch(curves), &[]));
}

#[test]
fn each_of_several_runs_needs_a_generator() {
    let mut curves = corner();
    curves.push(circle("c"));
    let sketch = sketch(curves);
    assert!(!used(&sketch, &[]));
    assert!(!used(&sketch, &["a", "b"]));
    assert!(used(&sketch, &["b", "c"]));
}

/// Ends that are farther apart than the tolerance do not meet.
#[test]
fn a_gap_ends_a_run() {
    let apart = sketch(vec![
        line("a", [0.0, 0.0], [4.0, 0.0]),
        line("b", [4.0, 0.01], [4.0, 3.0]),
    ]);
    assert!(!used(&apart, &["a"]));
    assert!(used(&apart, &["a", "b"]));
}

#[test]
fn each_curve_of_a_branched_contour_needs_a_generator() {
    let mut curves = corner();
    curves.push(line("c", [4.0, 0.0], [9.0, 0.0]));
    let sketch = sketch(curves);
    assert!(!used(&sketch, &[]));
    assert!(!used(&sketch, &["a", "b"]));
    assert!(used(&sketch, &["a", "b", "c"]));
}

#[test]
fn a_curve_that_is_not_read_leaves_the_contours_unknown() {
    let every = ["a", "b"];
    let mut undrawn = sketch(corner());
    undrawn.unread = Unread::Curve;
    let mut unmarked = sketch(corner());
    unmarked.curves[1].construction = None;
    let mut splined = sketch(corner());
    splined.splines.push(SketchSpline {
        id: id("spline"),
        native_ref: "spline".to_owned(),
        fits: Vec::new(),
    });
    for sketch in [undrawn, unmarked, splined, sketch(Vec::new())] {
        assert!(!used(&sketch, &every), "{sketch:?}");
    }
}
