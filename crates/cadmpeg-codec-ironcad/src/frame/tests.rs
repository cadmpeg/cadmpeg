// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use super::payload;
use crate::test_support::{framed, BLOCK_SIZE};

fn read(stream: &[u8]) -> Result<Vec<u8>, cadmpeg_core::CodecError> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, root) = DecodeContext::from_root_bytes(stream, &arena, &policy).unwrap();
    payload(&ctx, root).map(|frame| frame.payload.window().to_vec())
}

#[test]
fn payload_is_the_declared_prefix_of_the_inflated_block() {
    assert_eq!(read(&framed(b"payload")).unwrap(), b"payload");
    assert_eq!(read(&framed(b"")).unwrap(), b"");
}

#[test]
fn block_that_inflates_to_another_size_is_rejected() {
    let mut stream = framed(b"abc");
    stream[4..8].copy_from_slice(&(BLOCK_SIZE + 1).to_le_bytes());
    assert!(read(&stream).is_err());
}

/// Bytes `0, 1, ..., 250, 0, 1, ...` of `length`.
fn pattern(length: usize) -> Vec<u8> {
    (0..length)
        .map(|index| u8::try_from(index % 251).unwrap())
        .collect()
}

#[test]
fn a_payload_longer_than_one_block_spans_consecutive_blocks() {
    let block = usize::try_from(BLOCK_SIZE).unwrap();
    for length in [block, block + 1, 2 * block + 7] {
        let payload = pattern(length);
        assert_eq!(read(&framed(&payload)).unwrap(), payload);
    }
}

#[test]
fn bytes_after_the_last_block_are_counted_and_the_payload_is_kept() {
    let mut stream = framed(b"abc");
    stream.extend_from_slice(&[0; 4]);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, root) = DecodeContext::from_root_bytes(&stream, &arena, &policy).unwrap();
    let frame = payload(&ctx, root).unwrap();
    assert_eq!(frame.payload.window(), b"abc");
    assert_eq!(frame.trailing, 4);
}
