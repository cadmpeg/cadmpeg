// SPDX-License-Identifier: Apache-2.0

use crate::scalar;
use crate::surface::cylinder_frame_readers::{
    decode_selector_corner_interval_cylinder_frame, decode_type24_axial_interval_corner_candidates,
};
fn parameter_records(payload: &[u8]) -> Vec<crate::surface::SurfaceParameterRecord> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::desktop();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(payload, &arena, &policy)
        .expect("cylinder fixture is admitted");
    crate::surface::parameter_records(&ctx, payload).expect("parse the parameter records")
}
use crate::surface::PositionalCylinderFrame;
use crate::surface::SurfaceBodyBoundary;
use crate::surface::SurfaceParameterRecord;
use cadmpeg_ir::scalar::PositiveLength;

mod positional;

#[test]
fn bounded_rotation_reads_angular_literals_in_angular_slots() {
    fn scalar(value: f64) -> Vec<u8> {
        let bytes = value.to_be_bytes();
        let mut encoded = vec![if value < 0.0 { 0x46 } else { 0x2d }];
        encoded.extend_from_slice(&bytes[1..]);
        encoded
    }
    let mut body = vec![0x18];
    body.extend(scalar(30.0));
    body.push(0x12);
    body.extend(scalar(50.0));
    for value in [5.0, 20.0, -70.0, 10.0, 25.0, -50.0] {
        body.extend(scalar(value));
    }
    let (bounds, corners, consumed) =
        super::bounded_rotation_envelope(&body, &scalar::ScalarCache::default())
            .expect("bounded rotation envelope");
    for (actual, expected) in bounds
        .into_iter()
        .zip([0.0, 30.0, std::f64::consts::FRAC_PI_2, 50.0])
    {
        assert!((actual - expected).abs() < 1.0e-12);
    }
    for (actual, expected) in corners
        .into_iter()
        .zip([5.0, 20.0, -70.0, 10.0, 25.0, -50.0])
    {
        assert!((actual - expected).abs() < 1.0e-12);
    }
    assert_eq!(consumed, body.len());
    body.extend_from_slice(&[0xf7, 0x17]);
    let (_, _, consumed) = super::bounded_rotation_envelope(&body, &scalar::ScalarCache::default())
        .expect("bounded rotation envelope with entity reference");
    assert_eq!(consumed, body.len());
}

#[test]
fn bounded_rotation_retains_parameter_chart() {
    let slots = cadmpeg_ir::units::FiniteVector::new([
        0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 10.0, 20.0, -100.0,
    ])
    .expect("finite frame");
    let frame = super::bounded_rotation_cylinder_frame(
        [0.0, 30.0, std::f64::consts::FRAC_PI_2, 50.0],
        [5.0, 20.0, -70.0, 10.0, 25.0, -50.0],
        slots,
        5.0,
    )
    .expect("bounded cylinder frame");
    for (actual, expected) in frame.frame().origin().into_iter().zip([10.0, 20.0, -100.0]) {
        assert!((actual - expected).abs() < 1.0e-12);
    }
    for (actual, expected) in frame
        .frame()
        .ref_direction()
        .into_iter()
        .zip([0.0, 1.0, 0.0])
    {
        assert!((actual - expected).abs() < 1.0e-12);
    }
    let bounds = frame.parameter_bounds().expect("bounded chart");
    for (actual, expected) in
        bounds
            .into_iter()
            .flatten()
            .zip([0.0, std::f64::consts::FRAC_PI_2, 30.0, 50.0])
    {
        assert!((actual - expected).abs() < 1.0e-12);
    }
}

#[test]
fn round_edge_endpoint_coordinate_is_not_a_terminal_radius() {
    let mut body = vec![0x18];
    body.extend_from_slice(&[0x56, 0, 0, 0, 0, 0, 0]);
    body.push(0x12);
    body.extend_from_slice(&[0x6b, 0, 0, 0, 0, 0, 0]);
    body.extend_from_slice(&[0x0f, 0x0f, 0x0f, 0xe4, 0x2f, 0x00, 0x00]);
    body.extend_from_slice(&[0x54, 0x99, 0x99, 0x99, 0x99, 0x99, 0x9a]);
    body.extend_from_slice(&[0xf7, 0x17]);
    let mut payload = vec![7, 0x24, 4, 0x01, 0, 0];
    payload.extend_from_slice(&body);
    payload.push(0xe3);
    let record = parameter_records(&payload).remove(0);

    assert!(record.type24_round_edge_envelope().is_some());
    assert!(record.type24_generated_round_radius().is_none());
}

#[test]
fn decodes_extended_type24_round_edge_separator_and_shells() {
    let record = |shell: &[u8], delimiter: u8| {
        let mut body = shell.to_vec();
        for value in [2.0_f64, 3.0] {
            let raw = value.to_be_bytes();
            body.push(0x2d);
            body.extend_from_slice(&raw[1..]);
            if value == 2.0 {
                body.extend_from_slice(&[delimiter, 0, 0, 0, 0, 0, 0]);
            }
        }
        body.extend_from_slice(&[0x0f; 6]);
        SurfaceParameterRecord {
            surface_id: 7,
            body,
            scalar_tokens: Vec::new(),
            opaque_spans: Vec::new(),
            scalar_frames: Vec::new(),
            carrier: crate::surface::SurfaceParameterCarrier::Unresolved(
                crate::surface::SurfaceKind::Cylinder,
            ),
            boundary: SurfaceBodyBoundary::CompoundClose,
            offset: 0,
            type26_minor_radius: crate::surface::InlineType26MinorRadius::Absent,
            body_offset: 0,
        }
    };

    for delimiter in [0x90, 0x91] {
        for shell in [[0x18].as_slice(), &[0x39, 0x19, 0x00], &[0x39, 0x29, 0x00]] {
            let envelope = record(shell, delimiter)
                .type24_round_edge_envelope()
                .expect("extended round-edge envelope");
            assert_eq!(envelope.parameter_interval, [2.0, 3.0]);
            assert_eq!(envelope.vertices, [[0.0; 3], [0.0; 3]]);
        }
    }
}

#[test]
fn perpendicular_round_edge_uses_equal_endpoint_deltas_as_radius() {
    let mut body = vec![0x34, 0xe0, 0x00];
    body.extend_from_slice(&[0x56, 0, 0, 0, 0, 0, 0]);
    body.extend_from_slice(&[0x00, 0x12, 0x68]);
    body.extend_from_slice(&[0x6b, 0, 0, 0, 0, 0, 0]);
    body.extend_from_slice(&[0x0f, 0xe4, 0x2f, 0x00, 0x00]);
    body.extend_from_slice(&[0x0d, 0x2f, 0x00, 0x00, 0x0f]);
    body.extend_from_slice(&[0xf7, 0x17]);
    let record = SurfaceParameterRecord {
        surface_id: 7,
        body,
        scalar_tokens: Vec::new(),
        opaque_spans: Vec::new(),
        scalar_frames: Vec::new(),
        carrier: crate::surface::SurfaceParameterCarrier::Unresolved(
            crate::surface::SurfaceKind::Cylinder,
        ),
        boundary: SurfaceBodyBoundary::CompoundClose,
        offset: 0,
        type26_minor_radius: crate::surface::InlineType26MinorRadius::Absent,
        body_offset: 0,
    };

    assert!(record.type24_round_edge_envelope().is_some());
    assert_eq!(record.type24_generated_round_radius(), Some(1.0));
    assert!(crate::surface::SurfaceParameterRecord {
        carrier: crate::surface::SurfaceParameterCarrier::Unresolved(
            crate::surface::SurfaceKind::Cone
        ),
        ..record.clone()
    }
    .type24_round_edge_envelope()
    .is_none());
}

#[test]
fn selector_corner_interval_cylinders_resolve_axis_origin_and_radius() {
    let build = |selectors: [u8; 2], values: [f64; 8]| {
        let mut body = vec![selectors[0]];
        for (index, value) in values.into_iter().enumerate() {
            if index == 1 {
                body.push(selectors[1]);
            }
            let raw = value.to_be_bytes();
            assert_eq!(raw[0], 0x40, "test value uses the positive directrix form");
            body.push(0x2d);
            body.extend_from_slice(&raw[1..]);
        }
        body.extend_from_slice(&[0xf7, 0x17]);
        body
    };
    let cache = scalar::ScalarCache::default();
    let forward = build([0x12, 0x11], [2.0, 8.0, 12.0, 3.0, 5.0, 18.0, 7.0, 9.0]);
    assert_eq!(
        decode_selector_corner_interval_cylinder_frame(&forward, &cache),
        Some(
            PositionalCylinderFrame::new(
                [10.0, 7.0, 9.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                4.0,
                Some(6.0)
            )
            .expect("valid positional cylinder frame")
        )
    );
    let mut split_second_selector = forward.clone();
    split_second_selector.splice(9..10, [0x00, 0x11, 0x13]);
    assert_eq!(
        decode_selector_corner_interval_cylinder_frame(&split_second_selector, &cache),
        decode_selector_corner_interval_cylinder_frame(&forward, &cache)
    );
    let mut placeholder_corner = forward.clone();
    placeholder_corner.splice(58..66, [0x92, 0, 0, 0, 0, 0, 1]);
    assert_eq!(
        decode_selector_corner_interval_cylinder_frame(&placeholder_corner, &cache),
        decode_selector_corner_interval_cylinder_frame(&forward, &cache)
    );

    let reversed = build([0x14, 0x13], [2.0, 8.0, 18.0, 3.0, 5.0, 12.0, 7.0, 9.0]);
    assert_eq!(
        decode_selector_corner_interval_cylinder_frame(&reversed, &cache),
        Some(
            PositionalCylinderFrame::new(
                [20.0, 3.0, 5.0],
                [-1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                4.0,
                Some(6.0)
            )
            .expect("valid positional cylinder frame")
        )
    );
    let mut split_first_selector = build([0x13, 0x12], [2.0, 8.0, 18.0, 3.0, 5.0, 12.0, 7.0, 9.0]);
    split_first_selector.splice(0..1, [0x00, 0x13, 0x1a]);
    assert!(
        decode_selector_corner_interval_cylinder_frame(&split_first_selector, &cache).is_some()
    );

    let unequal_transverse_spans = build([0x12, 0x11], [2.0, 8.0, 12.0, 3.0, 5.0, 18.0, 7.0, 10.0]);
    assert!(
        decode_selector_corner_interval_cylinder_frame(&unequal_transverse_spans, &cache).is_none()
    );
}

#[test]
fn axial_interval_corner_envelope_retains_all_radial_quadrants() {
    let push_first = |body: &mut Vec<u8>, value: f64| {
        let raw = value.to_be_bytes();
        assert_eq!(raw[0], 0x40);
        body.push(0x2d);
        body.extend_from_slice(&raw[1..]);
    };
    let push_second = |body: &mut Vec<u8>, value: f64| {
        let raw = value.to_be_bytes();
        assert_eq!(raw[0], 0x40);
        body.push(0x46);
        body.extend_from_slice(&raw[1..]);
    };
    let mut body = vec![0x18];
    push_first(&mut body, 2.0);
    body.push(0x12);
    push_first(&mut body, 8.0);
    for corner in [[12.0, 3.0, 5.0], [18.0, 7.0, 9.0]] {
        push_first(&mut body, corner[0]);
        push_second(&mut body, corner[1]);
        push_second(&mut body, corner[2]);
    }
    body.extend_from_slice(&[0xf7, 0x17]);

    let candidates =
        decode_type24_axial_interval_corner_candidates(&body, &scalar::ScalarCache::default())
            .expect("complete axial-interval corner envelope");
    assert_eq!(candidates.len(), 4);
    assert_eq!(
        candidates
            .iter()
            .map(|candidate| candidate.frame().origin())
            .collect::<Vec<_>>(),
        [
            [10.0, 7.0, 9.0],
            [10.0, 7.0, 5.0],
            [10.0, 3.0, 5.0],
            [10.0, 3.0, 9.0],
        ]
    );
    assert!(candidates.iter().all(|candidate| {
        candidate.frame().axis() == [1.0, 0.0, 0.0]
            && candidate.radius.get() == 4.0
            && candidate.length.map(PositiveLength::get) == Some(6.0)
    }));
}

#[test]
fn numerical_followup_radial_sample_must_match_encoded_radius() {
    // Seven-byte IEEE forms preserve these dyadic values exactly.
    let radius = 2.0_f64.powi(-14);
    for radial in [radius, 1.0625 * radius] {
        let mut body = Vec::new();
        for _ in 0..2 {
            body.push(0x2c);
            body.extend_from_slice(&1.0_f64.to_be_bytes()[1..7]);
            body.push(if body.len() == 7 { 0x18 } else { 0x0e });
        }
        body.push(0x2c);
        body.extend_from_slice(&radial.to_be_bytes()[1..7]);
        body.extend_from_slice(&[0x0f, 0x0f, 0x71]);
        body.extend_from_slice(&radius.to_be_bytes()[1..7]);
        body.extend_from_slice(&[0xe4, 0x0f, 0xf7, 0x19]);
        let result = super::decode_axial_endpoint_radial_sample_cylinder_frame(
            &body,
            &scalar::ScalarCache::default(),
        );
        assert_eq!(result.is_some(), radial == radius);
        if let Some(frame) = result {
            assert_eq!(frame.radius().get(), radius);
        }
    }
}

#[test]
fn coordinate_axis_admission_tolerates_roundoff_only() {
    assert_eq!(super::exact_coordinate_axis([-1.0, 0.0, 0.0]), Some(0));
    assert_eq!(super::exact_coordinate_axis([0.0, 1.0, 0.0]), Some(1));
    // Stored rotation components carry floating-point roundoff: a residue
    // within the surface-agreement tolerance still names the coordinate axis.
    assert_eq!(super::exact_coordinate_axis([-1.0, -1.0e-15, 0.0]), Some(0));
    assert_eq!(super::exact_coordinate_axis([0.0, 1.0, 1.0e-12]), Some(1));
    // A residue beyond the tolerance, or a tilted axis, names no axis.
    assert_eq!(super::exact_coordinate_axis([-1.0, -1.0e-7, 0.0]), None);
    assert_eq!(super::exact_coordinate_axis([0.5, 0.5, 0.707]), None);
}
