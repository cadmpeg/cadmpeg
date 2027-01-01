// SPDX-License-Identifier: Apache-2.0
//! Regions beside a spline or an elliptical arc.

use super::idle_regions::cut_between;
use super::{block, body, lines, sketch, SketchEntity, SketchEntityId, SketchGeometry};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, FinitePoint2, PositiveLength, UnitVector2};
use std::collections::BTreeSet;
use std::f64::consts::PI;

/// A spline and half an ellipse over the line from (1, 1) to (2, 1).
fn arches() -> [SketchGeometry; 2] {
    let spline = PcurveNurbs::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            Point2::new(1.0, 1.0),
            Point2::new(1.5, 1.6),
            Point2::new(2.0, 1.0),
        ],
        None::<Vec<f64>>,
        false,
    )
    .unwrap();
    let ellipse = PlanarCurve::Ellipse {
        center: FinitePoint2::new(Point2::new(1.5, 1.0)).unwrap(),
        major: UnitVector2::new([1.0, 0.0]).unwrap(),
        radii: [0.5, 0.3].map(|radius| PositiveLength::new(radius).unwrap()),
        range: Some([0.0, PI].map(|angle| Angle::new(angle).unwrap())),
    };
    [PlanarCurve::Nurbs(spline), ellipse].map(SketchGeometry::Curve)
}

/// Three cells side by side, the middle one under `arch`.
fn cells_under(arch: SketchGeometry) -> Vec<SketchEntity> {
    let mut entities = lines(&[
        ("bottom", (0.0, 0.0), (3.0, 0.0)),
        ("right", (3.0, 0.0), (3.0, 1.0)),
        ("last-top", (3.0, 1.0), (2.0, 1.0)),
        ("first-top", (1.0, 1.0), (0.0, 1.0)),
        ("left", (0.0, 1.0), (0.0, 0.0)),
        ("first", (1.0, 0.0), (1.0, 1.0)),
        ("second", (2.0, 0.0), (2.0, 1.0)),
    ]);
    entities.push(SketchEntity::new(
        SketchEntityId::mint("synthetic:test:curve#arch").unwrap(),
        sketch().id,
        arch,
    ));
    entities
}

fn region(curves: &[&str]) -> BTreeSet<String> {
    curves.iter().map(|curve| (*curve).to_owned()).collect()
}

const ARCHED: [&str; 4] = ["arch", "bottom", "first", "second"];

/// The part of the middle cell under the arch lies over air.
#[test]
fn a_cut_shows_a_region_beside_a_curve_that_is_no_line_and_no_arc() {
    for arch in arches() {
        let states = [
            body(&[block(10, [0.0, 3.0], -1.0, 2.0)]),
            body(&[
                block(11, [0.0, 1.0], -1.0, 2.0),
                block(12, [2.0, 3.0], -1.0, 2.0),
            ]),
        ];
        assert_eq!(
            cut_between(&cells_under(arch), states, None),
            Some((vec![region(&ARCHED)], 0))
        );
    }
}

#[test]
fn a_cut_leaves_a_region_beside_a_curve_that_is_no_line_and_no_arc() {
    for arch in arches() {
        let states = [
            body(&[block(10, [0.0, 3.0], -1.0, 2.0)]),
            body(&[block(11, [1.0, 3.0], -1.0, 2.0)]),
        ];
        let first = region(&["bottom", "first", "first-top", "left"]);
        assert_eq!(
            cut_between(&cells_under(arch), states, None),
            Some((vec![first], 0))
        );
    }
}

/// The first cell lies over air.
#[test]
fn rings_that_name_a_spline_or_an_ellipse_rule_out_a_region_over_air() {
    for arch in arches() {
        let states = [
            body(&[block(10, [1.0, 3.0], -1.0, 2.0)]),
            body(&[block(12, [2.0, 3.0], -1.0, 2.0)]),
        ];
        assert_eq!(
            cut_between(&cells_under(arch), states, Some((&ARCHED, &["left"]))),
            Some((vec![region(&ARCHED)], 1))
        );
    }
}
