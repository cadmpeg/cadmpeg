// SPDX-License-Identifier: Apache-2.0

//! The eight-byte end trailer of a stream.

use super::super::Status;
use super::{stream, walk_with};
use cadmpeg_core::decode::DecodePolicy;

/// The eight bytes that end a stream: i32 `-1` and u32 `0`.
const STREAM_TRAILER: [u8; 8] = [0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0];

#[test]
fn the_eight_byte_trailer_ends_the_walk_after_zero_bytes() {
    let mut rest = vec![0; 24];
    rest.extend(STREAM_TRAILER);
    let walk = walk_with(&stream(2, &rest), &DecodePolicy::desktop());
    assert_eq!(walk.status, Status::End);
    assert_eq!(
        walk.layout_assumptions,
        ["stream: assume the eight-byte end trailer"]
    );
    assert_eq!(walk.tops, 13);
}

#[test]
fn the_eight_byte_trailer_ends_the_walk_directly_after_the_header() {
    let walk = walk_with(&stream(2, &STREAM_TRAILER), &DecodePolicy::desktop());
    assert_eq!(walk.status, Status::End);
    assert_eq!(
        walk.layout_assumptions,
        ["stream: assume the eight-byte end trailer"]
    );
    assert_eq!(walk.tops, 1);
}

#[test]
fn the_eight_byte_trailer_is_a_trailer_only_at_the_end_of_the_stream() {
    let mut rest = STREAM_TRAILER.to_vec();
    rest.extend([0, 0]);
    let walk = walk_with(&stream(2, &rest), &DecodePolicy::desktop());
    assert!(matches!(walk.status, Status::Stop(_)));
}

#[test]
fn eight_bytes_that_are_not_the_trailer_stop_the_walk() {
    let mut rest = STREAM_TRAILER.to_vec();
    rest[4] = 1;
    let walk = walk_with(&stream(2, &rest), &DecodePolicy::desktop());
    assert!(matches!(walk.status, Status::Stop(_)));
}
