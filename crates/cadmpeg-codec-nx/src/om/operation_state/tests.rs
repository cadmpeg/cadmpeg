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

#[test]
fn two_object_state_frames_read_seven_and_eight_byte_tails() {
    // Seven-byte flag tail with two-object prefix (active, state 0x01).
    let seven = [
        0x00, 0x00, 0xff, 0x00, 0xff, 0x01, 0xc0, 0x1f, 0xff, 0xfd, 0x01, 0x00, 0x00, 0x81, 0x40,
        0x80, 0x98, 0x01, 0x03, 0x01, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x02,
    ];
    assert_eq!(read(&seven), Some(OperationState(0x01)));
    for end in 0..seven.len() {
        assert_eq!(read(&seven[..end]), None, "seven-byte truncated at {end}");
    }

    // Seven-byte flag tail with payload object reference and state 0x0d.
    let seven_ref = [
        0x00, 0x00, 0xff, 0x00, 0xf0, 0x12, 0x07, 0xc0, 0x1f, 0xff, 0xff, 0x01, 0x00, 0x00, 0x01,
        0x01, 0x01, 0x03, 0x02, 0x0d, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, 0x20, 0x20,
    ];
    assert_eq!(read(&seven_ref), Some(OperationState(0x0d)));

    // Eight-byte flag tail: disambiguated from the overlapping seven-byte parse
    // because only the eight-byte parse has equal ordinals (0x2a, 0x2a).
    let eight_failed = [
        0x00, 0x00, 0xff, 0x00, 0xff, 0x19, 0xc0, 0x1f, 0xff, 0xff, 0x01, 0x00, 0x00, 0x81, 0x73,
        0x80, 0xb4, 0x01, 0x03, 0x02, 0x05, 0x01, 0x03, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x2a,
        0x2a,
    ];
    assert_eq!(read(&eight_failed), Some(OperationState(0x05)));
    assert!(read(&eight_failed).expect("failed").failed());

    // Eight-byte flag tail with expression-suppressed state 0x03.
    let eight_suppressed = [
        0x00, 0x00, 0xff, 0x00, 0xff, 0x06, 0xc0, 0x1f, 0xff, 0xff, 0x01, 0x01, 0x02, 0x81, 0x72,
        0x80, 0x86, 0x01, 0x03, 0x02, 0x03, 0x01, 0x03, 0x00, 0x01, 0x01, 0x00, 0x00, 0x00, 0x21,
        0x21,
    ];
    assert_eq!(
        read(&eight_suppressed).and_then(OperationState::suppressed),
        Some(true)
    );

    // With unequal ordinals, the seven-byte parse still ends in `00`, which
    // states no save.
    let mut unequal = eight_failed;
    let tail_len = unequal.len();
    unequal[tail_len - 1] = 0x2b;
    assert_eq!(read(&unequal), Some(OperationState(0x05)));

    // Ambiguous overlapping seven- and eight-byte tails (both unequal ordinals)
    // must be refused.
    let mut ambiguous = unequal;
    ambiguous[tail_len - 3] = 0x01;
    assert_eq!(read(&ambiguous), None);

    // `7f` and `80 7f` are the saves 126 and 127, no equal pair.
    let wide = [&ambiguous[..tail_len - 2], &[0x7f, 0x80, 0x7f]].concat();
    assert_eq!(read(&wide), None);

    // A non-zero separator between the two objects must be refused.
    let mut bad_sep = seven;
    bad_sep[3] = 0x01;
    assert_eq!(read(&bad_sep), None);
}

#[test]
fn single_object_state_frame_admits_nonzero_split_tracking_low_byte() {
    let mut payload = payload_with_state(0x01);
    let split_low = payload.len() - 6;
    assert_eq!(payload[split_low], 0x00);
    payload[split_low] = 0x01;
    assert_eq!(read(&payload), Some(OperationState(0x01)));
    assert_eq!(
        read(&payload).and_then(OperationState::suppressed),
        Some(false)
    );
    payload[split_low] = 0x02;
    assert_eq!(read(&payload), None);
}
