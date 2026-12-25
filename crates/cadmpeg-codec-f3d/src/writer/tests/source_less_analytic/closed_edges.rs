// SPDX-License-Identifier: Apache-2.0
//! Source-less edges that store no parameter range.

use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point3, Vector3};

use crate::test_support::round_trip;

#[test]
fn generated_source_less_closed_circle_edge_without_range_spans_one_revolution() {
    let source_less = cadmpeg_test_support::solids::solid_cylinder();
    let round_trip = round_trip::write_and_decode(
        &source_less,
        "source-less cylinder encode",
        "source-less cylinder round trip",
    );
    let geometry = &round_trip.ir().geometry;
    let circle_ranges = geometry
        .edges
        .iter()
        .filter(|edge| edge.ends.as_ref().unwrap().start == edge.ends.as_ref().unwrap().end)
        .filter(|edge| {
            edge.curve().is_some_and(|curve_id| {
                geometry.curves.iter().any(|curve| {
                    curve.id == *curve_id
                        && matches!(
                            curve.geometry.solved(),
                            Some(SolvedCurveGeometry::Circle(_))
                        )
                })
            })
        })
        .map(|edge| edge.param_range().map(cadmpeg_ir::units::FiniteVector::get))
        .collect::<Vec<_>>();
    assert_eq!(
        circle_ranges,
        vec![Some([0.0, std::f64::consts::TAU]); 2],
        "each closed circle edge spans one revolution"
    );
}

#[test]
fn generated_source_less_closed_edge_off_its_carrier_start_spans_one_revolution_from_its_vertex() {
    let mut source_less = cadmpeg_test_support::solids::solid_cylinder();
    let bottom = source_less
        .geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id.as_str().ends_with("#bottom"))
        .expect("the cylinder has a bottom circle");
    bottom.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(0.0, 1.0, 0.0),
            cadmpeg_test_support::solids::CYLINDER_RADIUS,
        )
        .expect("circle"),
    ));
    let round_trip = round_trip::write_and_decode(
        &source_less,
        "source-less cylinder encode",
        "source-less cylinder round trip",
    );
    let turn = std::f64::consts::TAU;
    // The vertex on +x is three quarters of a turn from the reference +y.
    let from_vertex = [0.75 * turn, 1.75 * turn];
    assert!(
        round_trip.ir().geometry.edges.iter().any(|edge| {
            edge.param_range().is_some_and(|range| {
                range
                    .get()
                    .into_iter()
                    .zip(from_vertex)
                    .all(|(value, expected)| (value - expected).abs() <= 1.0e-12)
            })
        }),
        "{:#?}",
        round_trip.ir().geometry.edges
    );
}
