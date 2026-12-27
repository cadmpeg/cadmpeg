// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the state frame of an operation record.

use super::{operation_state, OperationState};
use crate::om::operation_record::OperationPayload;

/// A payload whose state frame holds `state`, with bytes on both sides.
fn payload_with_state(state: u8) -> Vec<u8> {
    let mut payload = vec![0x2a, 0x00, 0x00, 0x01, 0x00];
    payload.extend_from_slice(&[
        0x00, 0x00, 0xff, 0x1e, 0xa1, 0xff, 0xfd, 0x01, 0x00, 0x00, 0x80, 0xf0, 0x80, 0x8f, 0x01,
        0x03, 0x01,
    ]);
    payload.push(state);
    payload.extend_from_slice(&[
        0x02, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x47, 0x47, 0x41, 0x00,
    ]);
    payload
}

fn read(payload: &[u8]) -> Option<OperationState> {
    operation_state(OperationPayload::new(payload, 0, "EXTRUDE").expect("a payload"))
}

#[test]
fn the_state_byte_tells_an_active_operation_from_a_suppressed_one() {
    for (value, state, suppressed) in [
        (0x01, OperationState::Active, Some(false)),
        (0x02, OperationState::Suppressed, Some(true)),
        (0x03, OperationState::SuppressedByExpression, Some(true)),
        (0x05, OperationState::Other(0x05), None),
        (0x06, OperationState::Other(0x06), None),
        (0x11, OperationState::Other(0x11), None),
    ] {
        let read = read(&payload_with_state(value)).expect("a state frame");
        assert_eq!(read, state);
        assert_eq!(read.suppressed(), suppressed);
    }
}

#[test]
fn a_state_frame_admits_each_form_of_its_tokens() {
    // A payload reference as object, a second tagged value, the form 03 02.
    let frame = [
        0x00, 0x00, 0xf0, 0x0f, 0x09, 0xa1, 0xff, 0xfd, 0xc0, 0x01, 0x02, 0x03, 0x00, 0x00, 0x7c,
        0x80, 0xf0, 0x80, 0xad, 0x03, 0x02, 0x02, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x80,
        0xf0, 0x81, 0x5e,
    ];
    assert_eq!(read(&frame), Some(OperationState::Suppressed));
    for end in 0..frame.len() {
        assert_eq!(read(&frame[..end]), None, "{end} bytes");
    }
}

#[test]
fn an_operation_without_exactly_one_state_frame_states_no_state() {
    let one = payload_with_state(0x01);
    let mut two = one.clone();
    two.extend_from_slice(&payload_with_state(0x02));
    assert_eq!(read(&two), None);
    let mut other_kind = one;
    let kind = other_kind
        .windows(3)
        .position(|window| window == [0x01, 0x03, 0x01])
        .expect("the kind of the frame");
    other_kind[kind + 1] = 0x05;
    assert_eq!(read(&other_kind), None);
}
