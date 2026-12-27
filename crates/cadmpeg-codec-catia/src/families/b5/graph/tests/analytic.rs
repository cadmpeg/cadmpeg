// SPDX-License-Identifier: Apache-2.0

use super::super::{parse_circle_pcurve, parse_opaque_pcurve, parse_sphere_great_circle_pcurve};
use crate::families::b5::graph::{B5Record, B5SphereGreatCirclePcurve, B5Surface};

#[test]
fn circle_pcurve_rejects_unbounded_subdivision_counts() {
    let mut payload = vec![0x81, 0x81];
    payload.extend_from_slice(&[0; 16]);
    payload.extend_from_slice(&[0x05, 0x05]);
    for value in [1.0e-300, 0.0, 1.0, 1.0, 0.0] {
        payload.extend_from_slice(&f64::to_le_bytes(value));
    }
    let record = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x19,
        object_id: 0,
        payload,
    };
    assert!(parse_circle_pcurve(&record, &[]).is_none());
}

#[test]
fn class_1d_pcurve_decodes_a_sphere_great_circle_plane() {
    let radius = 5.0;
    let chart_scale = 8.0;
    let chart_origin = 11.0;
    let mut payload = vec![0x81, 0x82];
    for value in [
        chart_scale * 0.25,
        chart_scale * 1.25,
        chart_origin,
        chart_origin + std::f64::consts::TAU * chart_scale,
    ] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.extend_from_slice(&[0x05, 0x81]);
    for value in [2.0_f64, -1.0, 0.0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.push(0x1d);
    for value in [chart_scale, -0.75, 1.0 / chart_scale, -1.25, 0.0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    let record = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x1d,
        object_id: 7,
        payload,
    };
    let sphere = B5Surface::Sphere {
        center: crate::test_support::test_b5::point([0.0; 3]),
        frame: crate::test_support::test_b5::frame([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        direction_y: crate::test_support::test_b5::unit([0.0, 1.0, 0.0]),
        radius: crate::test_support::test_b5::positive_length(radius),
        azimuth_range: crate::test_support::test_b5::increasing([0.0, 1.5]),
        latitude_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
        construction_radius: crate::test_support::test_b5::positive_length(chart_scale),
        chart_origin: crate::test_support::test_b5::finite(chart_origin),
    };

    assert_eq!(
        parse_sphere_great_circle_pcurve(&record, &sphere),
        Some(B5SphereGreatCirclePcurve {
            u_bounds: crate::test_support::test_b5::increasing([
                chart_scale * 0.25,
                chart_scale * 1.25
            ]),
            v_bounds: crate::test_support::test_b5::finite_pair([
                chart_origin,
                chart_origin + std::f64::consts::TAU * chart_scale,
            ]),
            chart_shift: crate::test_support::test_b5::finite(2.0),
            direction: crate::test_support::test_b5::finite(-1.0),
            chart_scale: crate::test_support::test_b5::positive(chart_scale),
            slope: crate::test_support::test_b5::finite(-0.75),
            phase: crate::test_support::test_b5::finite(-1.25),
            reflected: None,
        })
    );

    let parsed = parse_sphere_great_circle_pcurve(&record, &sphere).expect("principal curve");
    let at_lower = super::super::sphere_great_circle_point(
        &parsed,
        &sphere,
        crate::test_support::test_b5::finite(chart_scale * 0.25),
    )
    .expect("point at lower bound");
    let expected_azimuth = (2.0 - chart_scale * 0.25) / chart_scale;
    let expected_latitude = (-0.75 * (expected_azimuth - (2.0 / chart_scale - 1.25)).cos()).atan();
    let expected = [
        radius * expected_latitude.cos() * expected_azimuth.cos(),
        radius * expected_latitude.cos() * expected_azimuth.sin(),
        radius * expected_latitude.sin(),
    ];
    for (left, right) in crate::test_support::test_b5::coordinates(at_lower)
        .into_iter()
        .zip(expected)
    {
        assert!((left - right).abs() < 1.0e-12);
    }

    let mut outside_surface_chart = record.clone();
    outside_surface_chart.payload[2..10].copy_from_slice(&(-1.0_f64).to_le_bytes());
    assert_eq!(
        parse_sphere_great_circle_pcurve(&outside_surface_chart, &sphere),
        None
    );

    let mut approximate_reciprocal = outside_surface_chart.clone();
    approximate_reciprocal.payload[2..10].copy_from_slice(&(chart_scale * 0.25).to_le_bytes());
    let reciprocal_offset = 2 + 32 + 2 + 24 + 1 + 16;
    approximate_reciprocal.payload[reciprocal_offset..reciprocal_offset + 8]
        .copy_from_slice(&f64::from_bits((1.0 / chart_scale).to_bits() + 1).to_le_bytes());
    assert!(parse_sphere_great_circle_pcurve(&approximate_reciprocal, &sphere).is_some());
    approximate_reciprocal.payload[reciprocal_offset..reciprocal_offset + 8]
        .copy_from_slice(&(1.0 / chart_scale + 1.0e-6).to_le_bytes());
    assert_eq!(
        parse_sphere_great_circle_pcurve(&approximate_reciprocal, &sphere),
        None
    );

    let mut approximate_chart_scale = outside_surface_chart;
    approximate_chart_scale.payload[2..10].copy_from_slice(&(chart_scale * 0.25).to_le_bytes());
    let scale_offset = 2 + 32 + 2 + 24 + 1;
    approximate_chart_scale.payload[scale_offset..scale_offset + 8]
        .copy_from_slice(&f64::from_bits(chart_scale.to_bits() + 1).to_le_bytes());
    let rounded = parse_sphere_great_circle_pcurve(&approximate_chart_scale, &sphere)
        .expect("a chart scale within rounding");
    assert!(super::super::sphere_great_circle_point(
        &rounded,
        &sphere,
        crate::test_support::test_b5::finite(chart_scale * 0.25),
    )
    .is_some());
    approximate_chart_scale.payload[scale_offset..scale_offset + 8]
        .copy_from_slice(&(chart_scale + 1.0e-6).to_le_bytes());
    assert_eq!(
        parse_sphere_great_circle_pcurve(&approximate_chart_scale, &sphere),
        None
    );

    let mut rounded_surface_bounds = sphere;
    let rounded_lower = f64::from_bits(0.25_f64.to_bits() + 1);
    let B5Surface::Sphere { azimuth_range, .. } = &mut rounded_surface_bounds else {
        panic!("unexpected branch")
    };
    *azimuth_range = crate::test_support::test_b5::increasing([rounded_lower, 1.5]);
    assert!(parse_sphere_great_circle_pcurve(&record, &rounded_surface_bounds).is_some());
}

#[test]
fn an_equator_reflected_class_1d_pcurve_reverses_the_latitude() {
    let scale = 8.0;
    let sphere = B5Surface::Sphere {
        center: crate::test_support::test_b5::point([0.0; 3]),
        frame: crate::test_support::test_b5::frame([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        direction_y: crate::test_support::test_b5::unit([0.0, 1.0, 0.0]),
        radius: crate::test_support::test_b5::positive_length(5.0),
        azimuth_range: crate::test_support::test_b5::increasing([0.0, 1.5]),
        latitude_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
        construction_radius: crate::test_support::test_b5::positive_length(scale),
        chart_origin: crate::test_support::test_b5::finite(0.0),
    };
    let push = |bytes: &mut Vec<u8>, values: &[f64]| {
        for value in values {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    };
    let mut expression = vec![0x05, 0x81];
    push(&mut expression, &[0.0, 1.0, 0.0]);
    expression.push(0x1d);
    push(&mut expression, &[scale, 0.75, -1.0 / scale, 0.5, 0.0]);
    let bounds = [0.0, scale, 0.0, std::f64::consts::TAU * scale];
    let record = |tail: &[u8]| {
        let mut payload = vec![0x81, 0x82];
        push(&mut payload, &bounds);
        payload.extend_from_slice(tail);
        B5Record {
            offset: 0,
            family: 0xb5,
            class: 0x1d,
            object_id: 7,
            payload,
        }
    };
    let reflected = |v_selector: [f64; 3]| {
        let mut tail = vec![0x11, 0x82];
        push(&mut tail, &[1.0, 0.0, 0.0]);
        tail.extend_from_slice(&expression);
        tail.extend_from_slice(&[0x11, 0x82]);
        push(&mut tail, &v_selector);
        tail.extend_from_slice(&expression);
        record(&tail)
    };
    let principal = parse_sphere_great_circle_pcurve(&record(&expression), &sphere)
        .expect("principal great circle");
    let opposite = parse_sphere_great_circle_pcurve(&reflected([0.0, -1.0, 0.0]), &sphere)
        .expect("reflected great circle");
    for parameter in [0.0, 3.0, scale] {
        let parameter = crate::test_support::test_b5::finite(parameter);
        let point = |pcurve| {
            crate::test_support::test_b5::coordinates(
                super::super::sphere_great_circle_point(pcurve, &sphere, parameter)
                    .expect("point of the great circle"),
            )
        };
        let [above, below] = [point(&principal), point(&opposite)];
        for (left, right) in above.into_iter().zip([below[0], below[1], -below[2]]) {
            assert!((left - right).abs() < 1.0e-12);
        }
    }
    let unknown = reflected([0.0, 1.0, 0.0]);
    assert!(parse_sphere_great_circle_pcurve(&unknown, &sphere).is_none());
    assert!(parse_opaque_pcurve(&unknown).is_none());

    let shift = 2.0;
    let mut shifted_expr = vec![0x05, 0x81];
    push(&mut shifted_expr, &[shift, -1.0, 0.0]);
    shifted_expr.push(0x1d);
    push(
        &mut shifted_expr,
        &[scale, 0.75, 1.0 / scale, 0.5 - shift / scale, 0.0],
    );
    let mut shifted_tail = vec![0x11, 0x82];
    push(&mut shifted_tail, &[1.0, 0.0, 0.0]);
    shifted_tail.extend_from_slice(&shifted_expr);
    shifted_tail.extend_from_slice(&[0x11, 0x82]);
    push(&mut shifted_tail, &[0.0, -1.0, 0.0]);
    shifted_tail.extend_from_slice(&shifted_expr);
    let shifted_record = record(&shifted_tail);
    let shifted = parse_sphere_great_circle_pcurve(&shifted_record, &sphere)
        .expect("shifted reversed great circle");
    assert_eq!(shifted.direction.get(), -1.0);
    assert_eq!(
        shifted
            .reflected
            .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints),
        Some([shift - scale, shift])
    );
    let at_u0 = super::super::sphere_great_circle_point(
        &shifted,
        &sphere,
        crate::test_support::test_b5::finite(shift),
    )
    .expect("point at U = u_min");
    let at_u0_principal = super::super::sphere_great_circle_point(
        &principal,
        &sphere,
        crate::test_support::test_b5::finite(0.0),
    )
    .expect("principal point at U = 0");
    let [c0, c1] = [at_u0, at_u0_principal].map(crate::test_support::test_b5::coordinates);
    assert!((c0[0] - c1[0]).abs() < 1.0e-12);
    assert!((c0[1] - c1[1]).abs() < 1.0e-12);
    assert!((c0[2] + c1[2]).abs() < 1.0e-12);
    assert!(super::super::sphere_great_circle_point(
        &shifted,
        &sphere,
        crate::test_support::test_b5::finite(shift + 0.5),
    )
    .is_none());
}
