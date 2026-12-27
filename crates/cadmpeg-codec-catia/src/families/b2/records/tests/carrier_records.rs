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
    cylinder.u_range = cadmpeg_ir::topology::IncreasingParameterInterval::new([0.0, tiny])
        .expect("increasing u range");
    cylinder.v_range = cadmpeg_ir::topology::IncreasingParameterInterval::new([0.0, tiny])
        .expect("increasing v range");
    assert!(crate::families::b2::records::b2_cylinder_point(&cylinder, [tiny, tiny]).is_some());
    assert!(
        crate::families::b2::records::b2_cylinder_point(&cylinder, [2.0 * tiny, tiny]).is_none()
    );
    assert!(
        crate::families::b2::records::b2_cylinder_point(&cylinder, [tiny, 2.0 * tiny]).is_none()
    );

    let mut cone = crate::families::b2::records::b2_cones(&b2_cone_stream()).remove(0);
    cone.slant_range = cadmpeg_ir::topology::IncreasingParameterInterval::new([0.0, tiny])
        .expect("increasing slant range");
    assert!(crate::families::b2::records::b2_cone_point(&cone, [0.0, tiny]).is_some());
    assert!(crate::families::b2::records::b2_cone_point(&cone, [0.0, 2.0 * tiny]).is_none());
}

#[test]
fn analytic_point_lifts_admit_finite_parameters_across_wide_domains() {
    let wide = cadmpeg_ir::topology::IncreasingParameterInterval::new([-f64::MAX, f64::MAX])
        .expect("finite wide range");
    let mut cylinder = crate::families::b2::records::b2_cylinders(&b2_cylinder_stream()).remove(0);
    cylinder.u_range = wide;
    cylinder.v_range = wide;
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
fn b2_circle_turn_checks_preserve_finite_wide_radius_ranges() {
    let radius = 4.0e307;
    let half_turn_range = [-std::f64::consts::PI * radius, 0.0];
    assert!(
        crate::families::b2::records::circle_range_is_within_full_turn(radius, half_turn_range,)
    );
    let full_turn_range = [
        -std::f64::consts::PI * radius,
        std::f64::consts::PI * radius,
    ];
    assert!(crate::families::b2::records::circle_range_is_full_turn(
        radius,
        full_turn_range,
    ));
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
    assert_eq!(cylinder.frame.axis().get(), [component, 0.0, 0.0]);
    assert_eq!(cylinder.frame.reference().get(), [-0.0, component, 0.0]);

    let mut quarter_turned = b2_cylinder_stream();
    quarter_turned[29] = 0x1c;
    quarter_turned[30..38].copy_from_slice(&component.to_le_bytes());
    quarter_turned[38..46].copy_from_slice(&0.0_f64.to_le_bytes());
    let cylinders = crate::families::b2::records::b2_cylinders(&quarter_turned);
    let [cylinder] = cylinders.as_slice() else {
        panic!("one quarter-turned B2 cylinder at the tolerance edge")
    };
    assert_eq!(cylinder.frame.axis().get(), [0.0, -component, 0.0]);
    assert_eq!(cylinder.frame.reference().get(), [component, 0.0, 0.0]);

    let mut range_origin = b2_range_origin_cylinder_stream();
    range_origin[30..38].copy_from_slice(&0.0_f64.to_le_bytes());
    range_origin[38..46].copy_from_slice(&component.to_le_bytes());
    let cylinders = crate::families::b2::records::b2_cylinders(&range_origin);
    let [cylinder] = cylinders.as_slice() else {
        panic!("one range-origin B2 cylinder at the tolerance edge")
    };
    assert_eq!(cylinder.frame.axis().get(), [0.0, 1.0, 0.0]);
    assert_eq!(cylinder.frame.reference().get(), [0.0, 0.0, component]);

    for mut outside in [b2_cylinder_stream(), b2_range_origin_cylinder_stream()] {
        let far = 1.0 + 2.0e-9_f64;
        outside[30..38].copy_from_slice(&far.to_le_bytes());
        outside[38..46].copy_from_slice(&0.0_f64.to_le_bytes());
        assert!(crate::families::b2::records::b2_cylinders(&outside).is_empty());
    }
}

#[test]
fn a_cylinder_takes_its_frame_from_the_radial_directions_that_its_mask_leaves_out() {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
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
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(surface)) =
            cylinder.surface_geometry()
        else {
            panic!("a cylinder");
        };
        let frame = surface.frame();
        [frame.axis(), frame.reference()].map(|axis| {
            let axis = axis.as_raw();
            [axis.x, axis.y, axis.z].map(|value| value + 0.0)
        })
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

#[test]
fn cylinder_circumference_tolerance_is_an_absolute_length() {
    let large_radius = 1.0e9;
    let outside = [0.0, std::f64::consts::TAU * large_radius + 0.25];
    assert!(!crate::families::b2::records::circle_range_is_full_turn(
        large_radius,
        outside
    ));
    assert!(!crate::families::b2::records::circle_range_is_within_full_turn(large_radius, outside));
    let small_radius = 0.001;
    let inside = [0.0, std::f64::consts::TAU * small_radius + 0.000_000_5];
    assert!(crate::families::b2::records::circle_range_is_full_turn(
        small_radius,
        inside
    ));
}
