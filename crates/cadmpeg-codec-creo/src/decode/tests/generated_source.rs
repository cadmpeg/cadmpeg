// SPDX-License-Identifier: Apache-2.0
//! Tests: generated source.

use crate::decode::holes::counterbore::counterbore_dimension_tuple_matches_radius;
use crate::decode::holes::counterbore::counterbore_dimension_values;
use crate::decode::holes::counterbore::counterbore_placement_from_corner_envelopes;
use crate::decode::holes::drilled::clipped_drilled_hole_placement_from_cone_points;
use crate::decode::holes::drilled::dimension_pair_matches_envelope_spans;
use crate::decode::holes::drilled::drilled_hole_placement_from_corner_envelopes;
use crate::decode::holes::drilled::paired_corner_envelope_axis_spans;
use crate::test_support::dimension_table;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::NonZeroLength;
use cadmpeg_ir::scalar::PositiveLength;

fn admitted_spans(raw: [[Option<f64>; 2]; 3]) -> [[Option<PositiveLength>; 2]; 3] {
    raw.map(|axis| {
        axis.map(|span| span.map(|value| PositiveLength::new(value).expect("positive span")))
    })
}

#[test]
fn overflowing_corner_span_does_not_match_finite_hole_dimensions() {
    let corners = [[-f64::MAX, -f64::MAX, 0.0], [f64::MAX, f64::MAX, 0.0]];
    let spans =
        paired_corner_envelope_axis_spans(corners, corners).expect("finite corner coordinates");
    assert!(!dimension_pair_matches_envelope_spans(1.0, 1.0, spans));
}

#[test]
fn infinite_drilled_dimension_does_not_match_finite_envelope() {
    let spans = admitted_spans([[Some(4.0), None], [Some(5.0), None], [None, None]]);
    assert!(!dimension_pair_matches_envelope_spans(
        f64::INFINITY,
        5.0,
        spans,
    ));
}

#[test]
fn infinite_counterbore_radius_does_not_match_finite_diameter() {
    assert!(!counterbore_dimension_tuple_matches_radius(
        (2.0, 4.0, 1.0),
        f64::INFINITY,
    ));
}

#[test]
fn complementary_drilled_hole_envelopes_define_axis_placement() {
    let corners = [
        [[-10.0, 0.0, -10.0], [10.0, 45.0, 0.0]],
        [[-10.0, 0.0, 0.0], [10.0, 45.0, 10.0]],
    ];
    assert_eq!(
        drilled_hole_placement_from_corner_envelopes(corners, 20.0, 45.0),
        Some((Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0)))
    );

    let reversed = corners.map(|[first, second]| [second, first]);
    assert_eq!(
        drilled_hole_placement_from_corner_envelopes(reversed, 20.0, 45.0),
        Some((Point3::new(0.0, 45.0, 0.0), Vector3::new(0.0, -1.0, 0.0)))
    );
    assert!(drilled_hole_placement_from_corner_envelopes(corners, 10.0, 45.0).is_none());
    let mut opposed = corners;
    opposed[1].reverse();
    assert!(drilled_hole_placement_from_corner_envelopes(opposed, 20.0, 45.0).is_none());
    let mut diagonal_quadrants = corners;
    diagonal_quadrants[1][0][0] = 0.0;
    assert!(drilled_hole_placement_from_corner_envelopes(diagonal_quadrants, 20.0, 45.0).is_none());
}

#[test]
fn drill_tip_cone_points_define_a_clipped_radial_coordinate() {
    let corners = [
        [[0.461_241_074, 749.0, -25.0], [-144.0, 755.0, 0.0]],
        [[0.461_241_074, 755.0, -25.0], [-144.0, 761.0, 0.0]],
    ];
    let cone_points = [[-144.0, 755.0, -25.0], [-144.0, 761.0, -25.0]];
    assert_eq!(
        clipped_drilled_hole_placement_from_cone_points(corners, cone_points, 12.0, 25.0),
        Some((
            Point3::new(-144.0, 755.0, -25.0),
            Vector3::new(0.0, 0.0, 1.0),
        ))
    );

    let mut wrong_entry = cone_points;
    wrong_entry[1][2] = 0.0;
    assert!(
        clipped_drilled_hole_placement_from_cone_points(corners, wrong_entry, 12.0, 25.0,)
            .is_none()
    );
    let mut wrong_radial_corner = cone_points;
    wrong_radial_corner[0][0] = -143.0;
    assert!(clipped_drilled_hole_placement_from_cone_points(
        corners,
        wrong_radial_corner,
        12.0,
        25.0,
    )
    .is_none());
    assert!(
        clipped_drilled_hole_placement_from_cone_points(corners, cone_points, 10.0, 25.0,)
            .is_none()
    );
}

#[test]
fn overflowing_counterbore_diameter_is_not_admitted() {
    let table = dimension_table(&[(2, 0.098, 0), (2, 0.46, 1), (1, 0.15, 2), (2, f64::MAX, 3)]);
    assert_eq!(
        counterbore_dimension_values(std::iter::once(&table), &[f64::MAX]),
        None
    );
}

#[test]
fn counterbore_corner_envelopes_define_the_directed_stepped_span() {
    let bore = [
        [[-20.0, -32.0, -160.0], [20.0, 17.0, -140.0]],
        [[-20.0, -32.0, -140.0], [20.0, 17.0, -120.0]],
    ];
    let counterbore = [
        [[-60.0, -40.0, -200.0], [60.0, -32.0, -140.0]],
        [[-60.0, -40.0, -140.0], [60.0, -32.0, -80.0]],
    ];
    let expected = Some((
        Point3::new(0.0, -40.0, -140.0),
        Vector3::new(0.0, 1.0, 0.0),
        NonZeroLength::new(57.0).expect("nonzero length fixture"),
    ));
    assert_eq!(
        counterbore_placement_from_corner_envelopes(&[bore, counterbore], 40.0, 120.0, 8.0),
        expected
    );
    assert_eq!(
        counterbore_placement_from_corner_envelopes(&[counterbore, bore], 40.0, 120.0, 8.0),
        expected
    );

    let reverse_bore = [
        [[225.0, 174.0, -211.0], [257.0, 226.0, -185.0]],
        [[225.0, 174.0, -185.0], [257.0, 226.0, -159.0]],
    ];
    let reverse_counterbore = [
        [[257.0, 150.0, -235.0], [265.0, 250.0, -185.0]],
        [[257.0, 150.0, -185.0], [265.0, 250.0, -135.0]],
    ];
    assert_eq!(
        counterbore_placement_from_corner_envelopes(
            &[reverse_bore, reverse_counterbore],
            52.0,
            100.0,
            8.0,
        ),
        Some((
            Point3::new(265.0, 200.0, -185.0),
            Vector3::new(-1.0, 0.0, 0.0),
            NonZeroLength::new(40.0).expect("nonzero length fixture"),
        ))
    );

    let mut separated_counterbore = counterbore;
    for patch in &mut separated_counterbore {
        patch[0][1] -= 1.0;
        patch[1][1] -= 1.0;
    }
    assert!(counterbore_placement_from_corner_envelopes(
        &[bore, separated_counterbore],
        40.0,
        120.0,
        8.0,
    )
    .is_none());
    assert!(
        counterbore_placement_from_corner_envelopes(&[bore, counterbore], 40.0, 120.0, 9.0,)
            .is_none()
    );
}

mod extrusion_profiles;
