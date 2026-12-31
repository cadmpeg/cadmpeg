// SPDX-License-Identifier: Apache-2.0
//! carrier records tests.

#![allow(clippy::doc_markdown)]

use cadmpeg_ir::math::Point3;

use super::{
    b2_cone_stream, b2_cylinder_stream, b2_edge_parameter_stream_for,
    b2_range_origin_cylinder_stream,
};

#[test]
fn b2_edge_parameter_parser_rejects_nonincreasing_ranges() {
    assert!(
        crate::families::b2::records::b2_edge_parameters(&b2_edge_parameter_stream_for(7.0, 2.0))
            .is_empty()
    );
    assert!(
        crate::families::b2::records::b2_edge_parameters(&b2_edge_parameter_stream_for(2.0, 2.0))
            .is_empty()
    );
}

#[test]
fn analytic_point_lifts_bound_tiny_parameter_domains_by_span() {
    let tiny = 1e-200_f64;
    let mut cylinder = crate::families::b2::records::b2_cylinders(&b2_cylinder_stream()).remove(0);
    cylinder.carrier.bounds = [[0.0, tiny]; 2].map(|range| {
        cadmpeg_ir::scalar::IncreasingParameterInterval::new(range).expect("increasing range")
    });
    assert!(crate::families::b2::records::b2_cylinder_point(&cylinder, [tiny, tiny]).is_some());
    assert!(
        crate::families::b2::records::b2_cylinder_point(&cylinder, [2.0 * tiny, tiny]).is_none()
    );
    assert!(
        crate::families::b2::records::b2_cylinder_point(&cylinder, [tiny, 2.0 * tiny]).is_none()
    );

    let mut cone = crate::families::b2::records::b2_cones(&b2_cone_stream()).remove(0);
    cone.slant_range = cadmpeg_ir::scalar::IncreasingParameterInterval::new([0.0, tiny])
        .expect("increasing slant range");
    assert!(crate::families::b2::records::b2_cone_point(&cone, [0.0, tiny]).is_some());
    assert!(crate::families::b2::records::b2_cone_point(&cone, [0.0, 2.0 * tiny]).is_none());
}

#[test]
fn analytic_point_lifts_admit_finite_parameters_across_wide_domains() {
    let wide = cadmpeg_ir::scalar::IncreasingParameterInterval::new([-f64::MAX, f64::MAX])
        .expect("finite wide range");
    let mut cylinder = crate::families::b2::records::b2_cylinders(&b2_cylinder_stream()).remove(0);
    cylinder.carrier.bounds = [wide; 2];
    assert!(
        crate::families::b2::records::b2_cylinder_point(&cylinder, [0.0, 0.0])
            .is_some_and(|point| point.is_finite())
    );

    let mut cone = crate::families::b2::records::b2_cones(&b2_cone_stream()).remove(0);
    cone.slant_range = wide;
    assert!(
        crate::families::b2::records::b2_cone_point(&cone, [0.0, 0.0])
            .is_some_and(|point| point.is_finite())
    );
}

#[test]
fn b2_circle_turn_check_preserves_finite_wide_radius_ranges() {
    let radius = 4.0e307;
    let full_turn_range = [
        -std::f64::consts::PI * radius,
        std::f64::consts::PI * radius,
    ];
    assert!(crate::families::b2::records::circle_range_is_full_turn(
        radius,
        full_turn_range,
    ));
}

/// The axis and the reference direction, with each negative zero as zero.
fn frame_of(cylinder: &crate::families::b2::records::B2Cylinder) -> [[f64; 3]; 2] {
    let frame = cylinder.carrier.surface.frame();
    [frame.axis(), frame.reference()].map(|axis| {
        let axis = axis.as_raw();
        [axis.x, axis.y, axis.z].map(|value| value + 0.0)
    })
}

#[test]
fn b2_cylinder_parser_admits_the_full_stored_pair_tolerance_band() {
    let deviation = 6.0e-10_f64;
    let component = 1.0 + deviation;
    let squared_deviation = (component * component - 1.0).abs();
    assert!(
        squared_deviation > 1.0e-9,
        "the pair is inside the stored-length band and outside the squared-length one"
    );

    let mut stream = b2_cylinder_stream();
    stream[30..38].copy_from_slice(&component.to_le_bytes());
    stream[38..46].copy_from_slice(&0.0_f64.to_le_bytes());
    let cylinders = crate::families::b2::records::b2_cylinders(&stream);
    let [cylinder] = cylinders.as_slice() else {
        panic!("one B2 cylinder with a stored pair at the tolerance edge")
    };
    assert_eq!(frame_of(cylinder), [[1.0, 0.0, 0.0], [0.0, component, 0.0]]);

    let mut quarter_turned = b2_cylinder_stream();
    quarter_turned[29] = 0x1c;
    quarter_turned[30..38].copy_from_slice(&component.to_le_bytes());
    quarter_turned[38..46].copy_from_slice(&0.0_f64.to_le_bytes());
    let cylinders = crate::families::b2::records::b2_cylinders(&quarter_turned);
    let [cylinder] = cylinders.as_slice() else {
        panic!("one quarter-turned B2 cylinder at the tolerance edge")
    };
    assert_eq!(
        frame_of(cylinder),
        [[0.0, -1.0, 0.0], [component, 0.0, 0.0]]
    );

    let mut range_origin = b2_range_origin_cylinder_stream();
    range_origin[30..38].copy_from_slice(&(-component).to_le_bytes());
    let cylinders = crate::families::b2::records::b2_cylinders(&range_origin);
    let [cylinder] = cylinders.as_slice() else {
        panic!("one range-origin B2 cylinder at the tolerance edge")
    };
    assert_eq!(
        frame_of(cylinder),
        [[0.0, 1.0, 0.0], [-component, 0.0, 0.0]]
    );

    for mut outside in [b2_cylinder_stream(), b2_range_origin_cylinder_stream()] {
        let far = 1.0 + 2.0e-9_f64;
        outside[30..38].copy_from_slice(&far.to_le_bytes());
        outside[38..46].copy_from_slice(&0.0_f64.to_le_bytes());
        assert!(crate::families::b2::records::b2_cylinders(&outside).is_empty());
    }
}

#[test]
fn a_cylinder_takes_its_frame_from_the_radial_directions_that_its_mask_leaves_out() {
    use std::f64::consts::PI;
    let read = |mask: u8, components: &[f64]| {
        let mut payload = Vec::new();
        for value in [1.0, 2.0, 3.0] {
            payload.extend_from_slice(&f64::to_le_bytes(value));
        }
        payload.push(mask);
        for value in components.iter().chain(&[2.0, 0.0, 4.0 * PI, -4.0, 5.0]) {
            payload.extend_from_slice(&value.to_le_bytes());
        }
        payload.push(0x03);
        payload.extend_from_slice(&0.0_f64.to_le_bytes());
        let stream = crate::test_support::test_b2::b2_frame(0x28, 5, &payload);
        let cylinders = crate::families::b2::records::b2_cylinders(&stream);
        let [cylinder] = cylinders.as_slice() else {
            panic!("mask {mask:#x} has no cylinder");
        };
        frame_of(cylinder)
    };
    assert_eq!(
        read(0x0e, &[-1.0, 0.0, 1.0]),
        [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]]
    );
    assert_eq!(
        read(0x0e, &[1.0, 0.0, 1.0]),
        [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0]]
    );
    assert_eq!(
        read(0x2a, &[0.6, 0.8, 1.0]),
        [[-0.8, 0.0, 0.6], [0.6, 0.0, 0.8]]
    );
}

#[test]
fn b2_cone_parser_accepts_and_canonicalizes_an_apex_origin() {
    let mut stream = b2_cone_stream();
    stream[109..117].copy_from_slice(&0.0_f64.to_le_bytes());
    stream[133..141].copy_from_slice(&(-5e-13f64).to_le_bytes());
    let cones = crate::families::b2::records::b2_cones(&stream);
    assert_eq!(cones.len(), 1);
    assert_eq!(cones[0].slant_range.endpoints(), [0.0, 8.0]);

    stream[133..141].copy_from_slice(&(-2e-12f64).to_le_bytes());
    assert!(crate::families::b2::records::b2_cones(&stream).is_empty());
}

#[test]
fn a_cone_starts_at_the_circle_of_its_reference_radius() {
    let right_handed = b2_cone_stream();
    let mut left_handed = b2_cone_stream();
    left_handed[61..69].copy_from_slice(&(-1.0f64).to_le_bytes());
    for (stream, turn) in [(right_handed, 1.0), (left_handed, -1.0)] {
        let [cone] = crate::families::b2::records::b2_cones(&stream)
            .try_into()
            .expect("one cone");
        let (azimuth, slant) = (0.75, 5.0);
        let radius = 4.0 + slant * 0.25_f64.cos();
        let expected = Point3::new(
            1.0 + radius * f64::cos(azimuth),
            2.0 + radius * f64::sin(azimuth) * turn,
            3.0 + slant * 0.25_f64.sin(),
        );
        let native = crate::families::b2::records::b2_cone_point(&cone, [3.0 * azimuth, slant])
            .expect("a point of the native chart");
        assert!(native.distance(expected) < 1.0e-12, "{native:?}");
        let [neutral_azimuth, height] = cone.chart().point([3.0 * azimuth, slant]);
        let on_surface =
            cone.surface.radius().get() + height * cone.surface.half_angle().get().tan();
        assert!((on_surface - radius).abs() < 1.0e-12, "{on_surface}");
        assert!(
            (neutral_azimuth - turn * azimuth).abs() < 1.0e-12,
            "{neutral_azimuth}"
        );
    }
}

fn admits_cylinder(radius: f64, u_range: [f64; 2]) -> bool {
    let mut stream = b2_cylinder_stream();
    for (at, value) in [(54, radius), (62, u_range[0]), (70, u_range[1])] {
        stream[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
    !crate::families::b2::records::b2_cylinders(&stream).is_empty()
}

#[test]
fn cylinder_circumference_tolerance_is_an_absolute_length() {
    let large_radius = 1.0e9;
    let outside = [0.0, std::f64::consts::TAU * large_radius + 0.25];
    assert!(!crate::families::b2::records::circle_range_is_full_turn(
        large_radius,
        outside
    ));
    assert!(!admits_cylinder(large_radius, outside));
    let small_radius = 0.001;
    let inside = [0.0, std::f64::consts::TAU * small_radius + 0.000_000_5];
    assert!(crate::families::b2::records::circle_range_is_full_turn(
        small_radius,
        inside
    ));
    assert!(admits_cylinder(small_radius, inside));
    let wide_radius = 4.0e307;
    let half_turn = [-std::f64::consts::PI * wide_radius, 0.0];
    assert!(admits_cylinder(wide_radius, half_turn));
}

#[test]
fn tag_3_cylinder_accepts_any_range_origin_containing_u_range() {
    let radius = 3.0_f64;
    let u_lo = radius * (std::f64::consts::PI + 0.5);
    let u_hi = u_lo + std::f64::consts::PI * radius;
    let mut stream = b2_range_origin_cylinder_stream();
    let base = stream.len() - 8;
    // Set radius, u0, u1, and range_origin = 0.5 * radius (full-turn domain contains [u_lo, u_hi]).
    let tail_at = stream.len() - 9;
    let v_end = tail_at - 16;
    let u_end = v_end - 16;
    let r_at = u_end - 8;
    stream[r_at..r_at + 8].copy_from_slice(&radius.to_le_bytes());
    stream[u_end..u_end + 8].copy_from_slice(&u_lo.to_le_bytes());
    stream[u_end + 8..u_end + 16].copy_from_slice(&u_hi.to_le_bytes());
    stream[base..base + 8].copy_from_slice(&(0.5 * radius).to_le_bytes());
    assert_eq!(crate::families::b2::records::b2_cylinders(&stream).len(), 1);

    // Out-of-turn range origin must still be rejected.
    stream[base..base + 8].copy_from_slice(&(u_lo + 1.0).to_le_bytes());
    assert!(crate::families::b2::records::b2_cylinders(&stream).is_empty());
}
