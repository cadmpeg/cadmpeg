// SPDX-License-Identifier: Apache-2.0

use super::parameter_records;
use crate::scalar;
use crate::surface::decode_positional_cone_frame;
use crate::surface::inline_close;
use crate::surface::SurfaceParameterRecord;

#[test]
fn inline_close_refuses_nonfinite_values() {
    for value in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
        assert!(!inline_close(value, 1.0));
        assert!(!inline_close(1.0, value));
        assert!(!inline_close(value, value));
    }
}

fn push_inline_test_negative_coordinate(bytes: &mut Vec<u8>, value: f64) {
    let raw = value.to_be_bytes();
    assert_eq!(raw[0], 0xc0, "test coordinate must be negative");
    bytes.push(0x2d);
    bytes.extend_from_slice(&raw[1..]);
}

fn complete_support_apex_cone_operand(
    apex: f64,
    reference_payload: [u8; 7],
    angle: f64,
) -> Vec<u8> {
    let mut body = vec![0x18, 0xe4, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0xe4];
    push_inline_test_negative_coordinate(&mut body, apex);
    body.push(0x19);
    body.extend_from_slice(&reference_payload);
    body.extend_from_slice(&[0x20, 0, 0]);
    let raw = angle.to_be_bytes();
    let prefix = match raw[..2] {
        [0x3f, 0xe9] => 0x74,
        [0x3f, 0xf0] => 0x7b,
        _ => panic!("unsupported test cone angle"),
    };
    body.push(prefix);
    body.extend_from_slice(&raw[2..]);
    body
}

fn support_apex_cone_record(body: &[u8]) -> SurfaceParameterRecord {
    let mut payload = vec![7, 0x25, 4, 0x01, 0, 0];
    payload.extend_from_slice(body);
    payload.extend_from_slice(&[0xe3, 0x98]);
    let records = parameter_records(&payload);
    assert_eq!(records.len(), 1);
    records.into_iter().next().unwrap()
}

#[test]
fn cone_operand_agreement_requires_one_order_independent_component_range() {
    let operands = [-4.0, -4.0 - 0.75e-12, -4.0 - 1.5e-12]
        .map(|apex| complete_support_apex_cone_operand(apex, [0; 7], 1.0));
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let mut body = Vec::new();
        for (index, operand) in order.into_iter().enumerate() {
            if index != 0 {
                body.push(0xe3);
            }
            body.extend_from_slice(&operands[operand]);
        }
        assert!(decode_positional_cone_frame(&body, &scalar::ScalarCache::default()).is_none());
        assert!(support_apex_cone_record(&body)
            .positional_cone_frame()
            .is_none());
    }
}

#[test]
fn owned_radius_consensus_withholds_conflicting_pairs_and_offsets() {
    use crate::surface::InlineType26MinorRadius;
    let mut coherent = InlineType26MinorRadius::Absent;
    coherent.observe(0.5, 0.25, 20, 22);
    coherent.observe(0.5, 0.25, 20, 22);
    assert!(matches!(coherent, InlineType26MinorRadius::Unique { .. }));
    for (major, minor, start, end) in [
        (1.0, 0.25, 20, 22),
        (0.5, 0.5, 20, 22),
        (0.5, 0.25, 19, 22),
        (0.5, 0.25, 20, 23),
    ] {
        let mut evidence = coherent;
        evidence.observe(major, minor, start, end);
        evidence.observe(0.5, 0.25, 20, 22);
        assert_eq!(evidence, InlineType26MinorRadius::Withheld);
    }
}

#[test]
fn positional_cylinder_prefers_column_major_orthonormal_frame_over_row_major_fallback() {
    // 12-slot local_sys with asymmetric right-handed orthonormal rotation:
    // col0 (ref) = (0, 1, 0), col1 = (0, 0, 1), col2 (axis) = (1, 0, 0), origin = (0, 0, 0).
    // Note that columns != rows: row2 is (0, 1, 0) while col2 is (1, 0, 0).
    // Row-major storage of those 3 basis columns followed by origin:
    // row0 = [0, 0, 1], row1 = [1, 0, 0], row2 = [0, 1, 0], origin = [0, 0, 0].
    let mut body = vec![0x99, 0xe3];
    // 12 slots in torus/orthonormal local-system lane: 0x18 = 0.0, 0x0f = 1.0
    body.extend_from_slice(&[
        0x18, 0x18, 0x0f, // row0: (0, 0, 1)
        0x0f, 0x18, 0x18, // row1: (1, 0, 0)
        0x18, 0x0f, 0x18, // row2: (0, 1, 0)
        0x18, 0x18, 0x18, // origin: (0, 0, 0)
    ]);
    // Radius = 1.0 in type26 radius-slot lane (0x0f), then closing 0xe3.
    body.extend_from_slice(&[0x0f, 0xe3]);
    let parsed = crate::decode::with_service_context(|ctx| {
        crate::surface::legacy_inline_surface_body(
            ctx,
            crate::surface::SurfaceKind::Cylinder,
            &body,
            &scalar::ScalarCache::default(),
            &mut Vec::new(),
        )
    })
    .expect("bounded parse")
    .expect("orthonormal cylinder carrier");
    let Some(crate::surface::InlineSurfaceCarrier::Cylinder { frame, .. }) = parsed.carrier else {
        panic!("expected cylinder carrier");
    };
    assert_eq!(frame.frame.axis(), [1.0, 0.0, 0.0]);
    assert_eq!(frame.frame.ref_direction(), [0.0, 1.0, 0.0]);
    assert!((frame.radius.get() - 1.0).abs() <= 1.0e-12);
}

/// The carrier of a cylinder body with one identity frame for each radius.
fn cylinder_from_readings(
    radii: &[f64],
    capped: bool,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<crate::surface::InlineSurfaceCarrier> {
    use crate::surface::{InlineReading, InlineReadings, SurfaceKind};
    let identity = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
    let readings = InlineReadings {
        readings: radii
            .iter()
            .map(|radius| InlineReading {
                frame: scalar::InlineLocalSystemFrame {
                    values: cadmpeg_ir::units::FiniteVector::new(identity).expect("finite"),
                    cursor: 12,
                },
                suffix: [*radius, 0.0],
                end: 15,
            })
            .collect(),
        withheld_cone_end: None,
        capped,
    };
    let found = readings
        .interpret(SurfaceKind::Cylinder, 0, losses, |reading| {
            let directions =
                crate::surface::inline_suffix_frame_directions(reading.frame.values.get())?;
            Some(crate::surface::inline_surface_suffix_carrier(
                SurfaceKind::Cylinder,
                reading,
                directions,
            ))
        })
        .expect("geometric readings");
    found.layout(0, 15, found.agreed_carrier()).carrier
}

#[test]
fn a_reading_outside_the_radius_domain_does_not_contradict_a_carrier() {
    let mut losses = Vec::new();
    assert!(cylinder_from_readings(&[2.0, -2.0], false, &mut losses).is_some());
    assert!(cylinder_from_readings(&[2.0, 3.0], false, &mut losses).is_none());
    assert!(losses.is_empty());
}

#[test]
fn a_capped_search_withholds_its_carrier_with_one_loss() {
    let mut losses = Vec::new();
    for _ in 0..2 {
        assert!(cylinder_from_readings(&[2.0], true, &mut losses).is_none());
    }
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::CreoLossCode::InlineFrameReadingsCapped.kind()
    );
}
