// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::{FRAC_PI_2, FRAC_PI_8, PI, TAU};

use cadmpeg_ir::scalar::PositiveLength;

use super::{layout, named_row_frame, prototype_frame, row_frame};
use crate::surface::{
    InlineSurfaceCarrier, InlineType26MinorRadius, PositionalCylinderFrame, SurfaceBodyBoundary,
    SurfaceKind, SurfaceNamedParameter, SurfaceNamedValue, SurfaceParameterCarrier,
    SurfaceParameterRecord, SurfacePrototypeFamily, SurfacePrototypeRecord,
};

const LIMITS: [f64; 4] = [0.0, 1.0, TAU, 4.0];
const OBLIQUE: [f64; 12] = [
    1.0, 0.0, 0.0, 0.0, 0.8, 0.6, 0.0, -0.6, 0.8, 10.0, 20.0, 30.0,
];
const OUTLINE: [f64; 6] = [5.0, 16.6, 27.8, 15.0, 26.4, 36.2];
const UPRIGHT: [u8; 7] = [0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe5, 0x0f];

fn scalars(values: &[f64]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for value in values {
        bytes.push(0xed);
        bytes.extend(value.to_be_bytes());
    }
    bytes
}

fn row(limits: [f64; 4], outline: [f64; 6], slots: [f64; 12], radius: f64) -> Vec<u8> {
    let mut body = scalars(&limits);
    body.extend(scalars(&outline));
    body.push(0xe3);
    body.extend(scalars(&slots));
    body.extend(scalars(&[radius]));
    body
}

fn oblique_row() -> Vec<u8> {
    row(LIMITS, OUTLINE, OBLIQUE, 5.0)
}

fn oblique_frame() -> PositionalCylinderFrame {
    row_frame(&oblique_row()).expect("oblique cylinder")
}

fn assert_close(actual: [f64; 3], expected: [f64; 3]) {
    for (actual, expected) in actual.into_iter().zip(expected) {
        assert!((actual - expected).abs() < 1.0e-12);
    }
}

fn named_field(name: &str, body: Vec<u8>) -> SurfaceNamedParameter {
    SurfaceNamedParameter {
        name: name.to_owned(),
        value: SurfaceNamedValue::Empty,
        body,
        offset: 0,
        value_offset: 0,
    }
}

fn prototype(local_system_tail: &[u8], radius_tail: &[u8]) -> SurfacePrototypeRecord {
    let mut local_system = vec![0xf9, 4, 3];
    local_system.extend(scalars(&OBLIQUE));
    local_system.extend(local_system_tail);
    let mut radius = scalars(&[5.0]);
    radius.extend(radius_tail);
    SurfacePrototypeRecord {
        family: SurfacePrototypeFamily::Cylinder,
        parameters: vec![
            named_field("local_sys", local_system),
            named_field("radius", radius),
        ],
        offset: 0,
    }
}

fn parameter(body: Vec<u8>) -> SurfaceParameterRecord {
    SurfaceParameterRecord {
        surface_id: 7,
        body,
        scalar_tokens: Vec::new(),
        opaque_spans: Vec::new(),
        scalar_frames: Vec::new(),
        carrier: SurfaceParameterCarrier::Unresolved(SurfaceKind::Cylinder),
        boundary: SurfaceBodyBoundary::NamedRecord,
        offset: 0,
        type26_minor_radius: InlineType26MinorRadius::Absent,
        body_offset: 0,
    }
}

#[test]
fn a_row_states_its_oblique_cylinder() {
    let frame = oblique_frame();
    assert_close(frame.frame().origin(), [10.0, 20.0, 30.0]);
    assert_close(frame.frame().axis(), [0.0, 0.6, 0.8]);
    assert_close(frame.frame().ref_direction(), [1.0, 0.0, 0.0]);
    assert_eq!(frame.radius().get(), 5.0);
    assert_eq!(frame.length().map(PositiveLength::get), Some(3.0));
    assert_eq!(frame.parameter_bounds(), Some([[0.0, TAU], [1.0, 4.0]]));
}

#[test]
fn a_full_turn_that_both_limits_pad_is_admitted() {
    let limits = [-1.0e-9, 1.0, TAU + 1.0e-9, 4.0];
    assert!(row_frame(&row(limits, OUTLINE, OBLIQUE, 5.0)).is_some());
    let limits = [0.0, 1.0, TAU + 1.0e-6, 4.0];
    assert!(row_frame(&row(limits, OUTLINE, OBLIQUE, 5.0)).is_none());
}

#[test]
fn an_outline_that_is_not_the_bounding_box_refuses_the_row() {
    for slot in 0..6 {
        let mut outline = OUTLINE;
        *outline.get_mut(slot).expect("outline coordinate") += 1.0e-6;
        assert!(row_frame(&row(LIMITS, outline, OBLIQUE, 5.0)).is_none());
    }
    assert!(row_frame(&row(LIMITS, OUTLINE, OBLIQUE, 5.1)).is_none());
}

#[test]
fn a_row_reads_constants_dictionary_and_short_tokens() {
    let mut body = vec![0x18, 0x0f, 0x11, 0xeb, 0x40, 0x10, 0, 0];
    body.extend(scalars(&[-0.185, 20.0, 31.0, -0.065, 20.06, 34.0]));
    body.push(0xe3);
    body.extend(UPRIGHT);
    body.extend([0xa4, 0, 0, 0, 0, 0, 0]);
    body.extend([0xeb, 0x40, 0x34, 0, 0, 0xeb, 0x40, 0x3e, 0, 0]);
    body.push(0x0b);
    let frame = row_frame(&body).expect("compact cylinder row");
    assert_eq!(frame.frame().origin(), [-0.125, 20.0, 30.0]);
    assert_eq!(frame.frame().axis(), [0.0, 0.0, 1.0]);
    assert_eq!(frame.radius().get(), 0.06);
    assert_eq!(frame.parameter_bounds(), Some([[0.0, PI], [1.0, 4.0]]));

    let last = body.len().checked_sub(1).expect("radius token");
    for unread in [0x07, 0x09, 0x0a, 0x0c, 0x17, 0x1c, 0x35, 0xee] {
        *body.get_mut(last).expect("radius token") = unread;
        assert!(row_frame(&body).is_none());
    }
}

#[test]
fn a_constant_token_replaces_its_low_bytes() {
    let upper = f64::from_bits(0x4009_21fb_5466_8930);
    assert!((upper - PI - 1.0e-9).abs() < 1.0e-14);
    let mut body = scalars(&[-1.0e-9]);
    body.extend([0x0f, 0x02, 0x11, 0x66, 0x89, 0x30]);
    body.extend(scalars(&[4.0]));
    body.extend(scalars(&[7.0; 6]));
    body.push(0xe3);
    body.extend(UPRIGHT);
    body.extend(scalars(&[1.0, 2.0, 3.0, 5.0]));
    let frame = row_frame(&body).expect("padded half turn");
    assert_eq!(
        frame.parameter_bounds(),
        Some([[-1.0e-9, upper], [1.0, 4.0]])
    );
}

#[test]
fn a_constant_replacement_reads_one_tenth_selector() {
    let tenth = f64::from_bits(0x3fb9_9999_9999_9998);
    assert!((tenth - 0.1).abs() < 1.0e-15);
    let mut body = scalars(&[0.0, 1.0, PI, 4.0, -5.0, 15.0, 30.0, 5.0, 20.0]);
    body.extend([0x00, 0x0c, 0x98]);
    let mut shifted = OBLIQUE;
    shifted[11] = tenth - 4.0;
    body.push(0xe3);
    body.extend(scalars(&shifted));
    body.extend(scalars(&[5.0]));
    // Use an upright cylinder so the tenth selector is the exact upper z bound.
    let mut upright = scalars(&[0.0, 0.0, PI, tenth, -5.0, 0.0, 0.0, 5.0, 5.0]);
    upright.extend([0x00, 0x0c, 0x98, 0xe3]);
    upright.extend(UPRIGHT);
    upright.extend(scalars(&[0.0, 0.0, 0.0, 5.0]));
    let frame = row_frame(&upright).expect("tenth upper bound");
    assert_eq!(frame.parameter_bounds(), Some([[0.0, PI], [0.0, tenth]]));
    assert!(row_frame(&body).is_none());
}

#[test]
fn a_one_point_outline_needs_a_half_turn() {
    let turn = |lower: f64, upper: f64| {
        row_frame(&row([lower, 1.0, upper, 4.0], [7.0; 6], OBLIQUE, 5.0)).is_some()
    };
    assert!(turn(0.0, PI));
    assert!(turn(-FRAC_PI_2, FRAC_PI_2));
    assert!(turn(PI, TAU));
    assert!(!turn(0.0, FRAC_PI_8));
    assert!(!turn(0.0, FRAC_PI_2));
    assert!(!turn(0.0, PI + 1.0e-6));
    assert!(!turn(0.0, TAU));
}

#[test]
fn reversed_or_empty_limits_refuse_the_row() {
    for limits in [
        [0.0, 4.0, TAU, 1.0],
        [0.0, 1.0, TAU, 1.0],
        [TAU, 1.0, 0.0, 4.0],
        [0.0, 1.0, 3.0 * PI, 4.0],
    ] {
        assert!(row_frame(&row(limits, OUTLINE, OBLIQUE, 5.0)).is_none());
    }
}

#[test]
fn a_left_handed_frame_refuses_the_row() {
    let mut slots = OBLIQUE;
    for slot in [2, 5, 8] {
        let value = slots.get_mut(slot).expect("frame coordinate");
        *value = -*value;
    }
    let outline = [5.0, 13.6, 23.8, 15.0, 23.4, 32.2];
    assert!(row_frame(&row(LIMITS, outline, slots, 5.0)).is_none());
}

#[test]
fn references_follow_the_outline_and_the_terminal_marker() {
    let mut body = scalars(&LIMITS);
    body.extend(scalars(&OUTLINE));
    body.extend([0xf7, 0x17, 0xe3]);
    body.extend(scalars(&OBLIQUE));
    body.extend(scalars(&[5.0]));
    body.extend([0xe1, 0xf7, 0x18]);
    assert_eq!(row_frame(&body), Some(oblique_frame()));

    body.push(0x18);
    assert!(row_frame(&body).is_none());
}

#[test]
fn a_repeat_stays_inside_its_run() {
    let mut body = vec![0xe4];
    body.extend(oblique_row());
    assert!(row_frame(&body).is_none());

    let mut body = scalars(&LIMITS);
    body.extend(scalars(&[7.0, 7.0]));
    body.extend([0xe7, 5, 0xe3]);
    body.extend(scalars(&OBLIQUE));
    body.extend(scalars(&[5.0]));
    assert!(row_frame(&body).is_none());
}

#[test]
fn the_complete_reading_bounds_the_row_before_the_next_header() {
    let mut bytes = oblique_row();
    let close = bytes.len();
    bytes.extend([0xe3, 9, 0x24]);
    let (frame, complete) = layout(&bytes).expect("complete row");
    assert_eq!(frame, oblique_frame());
    assert_eq!(complete.terminal_close, Some(close));
    assert!(complete.rotation_frame);
    assert_eq!(
        complete.carrier,
        Some(InlineSurfaceCarrier::Cylinder {
            frame,
            split_bounds: None,
        })
    );
    assert!(layout(bytes.get(..close).expect("open row")).is_none());
}

#[test]
fn a_named_prototype_completes_a_positional_envelope() {
    let mut envelope = scalars(&LIMITS);
    envelope.extend(scalars(&OUTLINE));
    let complete: [(&[u8], &[u8]); 4] = [
        (&[], &[]),
        (&[0xe1], &[0xe1]),
        (&[], &[0xf1, 0xf7, 0x0e]),
        (&[], &[0xf1, 0xf7, 0x0e, 0xe1]),
    ];
    for (local_system_tail, radius_tail) in complete {
        let frame = prototype_frame(
            &parameter(envelope.clone()),
            &prototype(local_system_tail, radius_tail),
        );
        assert_eq!(frame, Some(oblique_frame()));
    }
    let trailing: [(&[u8], &[u8]); 5] = [
        (&[0x18], &[]),
        (&[], &[0x18]),
        (&[], &[0xf1, 0xf7, 0]),
        (&[], &[0xf1, 0xf7]),
        (&[], &[0xf1, 0xf7, 0x0e, 0x18]),
    ];
    for (local_system_tail, radius_tail) in trailing {
        assert!(prototype_frame(
            &parameter(envelope.clone()),
            &prototype(local_system_tail, radius_tail),
        )
        .is_none());
    }

    let mut conflicting = scalars(&LIMITS);
    conflicting.extend(scalars(&[5.0, 16.6, 27.8, 15.0, 26.4, 36.3]));
    assert!(prototype_frame(&parameter(conflicting), &prototype(&[], &[])).is_none());
    envelope.push(0x18);
    assert!(prototype_frame(&parameter(envelope), &prototype(&[], &[])).is_none());
}

fn named_row(limits: [f64; 4], outline: [f64; 6]) -> Vec<u8> {
    let mut row = b"geom_id\0\x07\xe0\x02envlp\0\xf9\x02\x02".to_vec();
    row.extend(scalars(&limits));
    row.extend(b"\xe0\x02outline\0\xf9\x02\x03");
    row.extend(scalars(&outline));
    row.extend(b"\xe0\x00");
    row
}

#[test]
fn a_named_first_row_states_its_cylinder() {
    let stored = named_row(LIMITS, OUTLINE);
    assert_eq!(
        named_row_frame(&stored, &prototype(&[], &[])),
        Some((oblique_frame(), false))
    );

    let mut conflicting = OUTLINE;
    *conflicting.first_mut().expect("outline coordinate") = 5.5;
    assert!(named_row_frame(&named_row(LIMITS, conflicting), &prototype(&[], &[])).is_none());

    let twice = [stored.clone(), stored.clone()].concat();
    assert!(named_row_frame(&twice, &prototype(&[], &[])).is_none());

    let open = stored
        .get(..stored.len().checked_sub(2).expect("named header"))
        .expect("open named row");
    assert!(named_row_frame(open, &prototype(&[], &[])).is_none());
}
