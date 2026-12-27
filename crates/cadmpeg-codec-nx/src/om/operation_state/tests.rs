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
    for (value, suppressed, follows, failed) in [
        (0x01, Some(false), false, false),
        (0x02, Some(true), false, false),
        (0x03, Some(true), false, false),
        (0x05, Some(false), false, true),
        (0x06, None, false, false),
        (0x0d, None, false, false),
        (0x11, Some(false), true, false),
        (0x12, Some(true), true, false),
        (0x21, None, false, false),
    ] {
        let state = read(&payload_with_state(value)).expect("a state frame");
        assert_eq!(state, OperationState(value));
        assert_eq!(state.suppressed(), suppressed);
        assert_eq!(state.follows_current_feature(), follows);
        assert_eq!(state.failed(), failed);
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
    assert_eq!(read(&frame), Some(OperationState(0x02)));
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
