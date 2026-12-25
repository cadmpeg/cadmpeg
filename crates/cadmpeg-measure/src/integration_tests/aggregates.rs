// SPDX-License-Identifier: Apache-2.0
//! Body and document aggregates over faces whose regions rest on readings:
//! area, box and area centroid, with expectations from geometry.

use std::f64::consts::{PI, SQRT_2};

use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::{BodyKind, Sense};
use cadmpeg_ir::CadIr;

use crate::reason::{Category, UnavailableReason};
use crate::report::{BodyMeasures, MeasureReport};
use crate::select::Selection;
use crate::test_support::builders::{
    assert_measured, measure, plate_with_hole, Builder, Frame, TEST_ABSOLUTE_FLOOR,
};
use crate::value::{BoxValue, Measured, Point, Quantity, Reading};

fn only_body(report: &MeasureReport) -> &BodyMeasures {
    let [body] = report.bodies().as_slice() else {
        panic!("one body row");
    };
    body
}

fn assert_point(found: Point3, expected: [f64; 3], scale: f64) {
    for (value, wanted) in [found.x, found.y, found.z].into_iter().zip(expected) {
        assert!(
            (value - wanted).abs() <= TEST_ABSOLUTE_FLOOR * scale,
            "{found:?} against {expected:?}"
        );
    }
}

fn assert_corners(value: &BoxValue, min: [f64; 3], max: [f64; 3], scale: f64) {
    assert_point(value.min.get(), min, scale);
    assert_point(value.max.get(), max, scale);
}

fn candidate<T: Copy>(measured: &Measured<T>, reading: Reading) -> T {
    *measured
        .candidates()
        .iter()
        .find(|candidate| candidate.reading() == reading)
        .expect("candidate")
        .value()
}

fn open_capsule(dome: Sense) -> CadIr {
    super::witnesses::domed_cylinder(dome)
        .0
        .finish(BodyKind::Sheet)
}

#[test]
fn a_contradicted_dome_leaves_the_area_centroid_to_its_candidates() {
    let report = measure(&open_capsule(Sense::Forward), &Selection::default());
    let centroid = only_body(&report)
        .area_centroid()
        .as_ref()
        .and_then(Quantity::measured)
        .expect("area centroid");
    assert_eq!(centroid.reading(), None);
    assert_point(centroid.value().value.get(), [0.0, 0.0, 7.5], 10.0);

    let report = measure(&open_capsule(Sense::Reversed), &Selection::default());
    let body = only_body(&report);
    let Some(Quantity::Unavailable(centroid)) = body.area_centroid() else {
        panic!("the area centroid is unavailable");
    };
    assert_eq!(
        centroid.reason(),
        UnavailableReason::RegionOrientationConflict
    );
    assert_eq!(centroid.category(), Category::Input);
    let reading = |reading: Reading| {
        centroid
            .candidates()
            .iter()
            .find(|candidate| candidate.reading() == reading)
            .map(|candidate| candidate.value().value.get())
            .expect("candidate")
    };
    assert_point(reading(Reading::FaceSense), [0.0, 0.0, 35.0 / 6.0], 10.0);
    assert_point(reading(Reading::LoopWinding), [0.0, 0.0, 7.5], 10.0);
    for candidate in centroid.candidates() {
        assert!(candidate.model_uncertainty().get() > 0.0, "{candidate:?}");
    }
}

#[test]
fn body_and_document_totals_rest_on_an_unconfirmed_cap() {
    let mut builder = Builder::new();
    let vertex = builder.vertex([8.0, 0.0, 6.0]);
    let circle = builder.circle(
        [0.0, 0.0, 6.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        8.0,
        &vertex,
    );
    let sphere = builder.sphere(Frame::z_up([0.0; 3]), 10.0);
    builder.face(
        &sphere,
        Sense::Forward,
        &[vec![(circle, Sense::Forward)]],
        true,
    );
    let ir = builder.finish(BodyKind::Sheet);
    let report = measure(&ir, &Selection::default());
    let body = only_body(&report);

    let bbox = body.bbox().measured().expect("body box");
    assert_eq!(bbox.reading(), Some(Reading::Declared));
    assert_corners(bbox.value(), [-8.0, -8.0, 6.0], [8.0, 8.0, 10.0], 10.0);
    assert_corners(
        &candidate(bbox, Reading::Complement),
        [-10.0; 3],
        [10.0, 10.0, 6.0],
        10.0,
    );

    let centroid = body
        .area_centroid()
        .as_ref()
        .and_then(Quantity::measured)
        .expect("area centroid");
    assert_eq!(centroid.reading(), Some(Reading::Declared));
    assert_point(centroid.value().value.get(), [0.0, 0.0, 8.0], 10.0);
    let other: Point = candidate(centroid, Reading::Complement);
    assert_point(other.value.get(), [0.0, 0.0, -2.0], 10.0);

    let document = report.document();
    let area = document
        .area()
        .as_ref()
        .and_then(Quantity::measured)
        .expect("document area");
    assert_eq!(area.reading(), Some(Reading::Declared));
    assert_measured(document.area().as_ref().expect("area"), 80.0 * PI, 400.0);
    let complement = candidate(area, Reading::Complement).value.get();
    assert!((complement - 320.0 * PI).abs() <= TEST_ABSOLUTE_FLOOR * 400.0 * PI);
    let bbox = document
        .bbox()
        .as_ref()
        .and_then(Quantity::measured)
        .expect("document box");
    assert_eq!(bbox.reading(), Some(Reading::Declared));
    assert_corners(
        &candidate(bbox, Reading::Complement),
        [-10.0; 3],
        [10.0, 10.0, 6.0],
        10.0,
    );
}

#[test]
fn the_area_centroid_states_its_model_uncertainty() {
    let ir = plate_with_hole(true);
    let tau = ir.tolerances.linear.get();
    let report = measure(&ir, &Selection::default());
    let centroid = only_body(&report)
        .area_centroid()
        .as_ref()
        .and_then(Quantity::measured)
        .expect("area centroid");
    assert_point(centroid.value().value.get(), [20.0, 20.0, 0.0], 40.0);
    let area = 1600.0 - 100.0 * PI;
    let expected = (160.0 + 20.0 * PI) * tau * 40.0 * SQRT_2 / area;
    let model = centroid.model_uncertainty().get();
    assert!(expected > 0.0);
    assert!(
        (model - expected).abs() <= TEST_ABSOLUTE_FLOOR * expected,
        "{model} against {expected}"
    );
}

#[test]
fn an_empty_declared_region_gives_the_area_centroid_of_the_complement() {
    let mut builder = Builder::new();
    let surface = builder.nurbs(
        (1, vec![0.0, 0.0, 1.0, 1.0]),
        (1, vec![0.0, 0.0, 1.0, 1.0]),
        &[
            vec![([0.0, 0.0, 0.0], 1.0), ([0.0, 2.0, 0.0], 1.0)],
            vec![([2.0, 0.0, 0.0], 1.0), ([2.0, 1.0, 0.0], 1.0)],
        ],
    );
    let vertices: Vec<_> = [[0.0, 0.0], [2.0, 0.0], [2.0, 1.0], [0.0, 2.0]]
        .iter()
        .map(|[x, y]| builder.vertex([*x, *y, 0.0]))
        .collect();
    let ring: Vec<_> = (0..4)
        .map(|index| {
            (
                builder.line(&vertices[index], &vertices[(index + 1) % 4]),
                Sense::Forward,
            )
        })
        .collect();
    builder.face(&surface, Sense::Reversed, &[ring], false);
    let ir = builder.finish(BodyKind::Sheet);
    let report = measure(&ir, &Selection::default());
    let body = only_body(&report);
    assert_measured(body.area().as_ref().expect("area"), 3.0, 4.0);
    let centroid = body
        .area_centroid()
        .as_ref()
        .and_then(Quantity::measured)
        .expect("area centroid");
    assert_eq!(centroid.reading(), None);
    assert_point(
        centroid.value().value.get(),
        [8.0 / 9.0, 7.0 / 9.0, 0.0],
        2.0,
    );
}
