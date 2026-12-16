// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;

/// The declaration of a class that follows a chamfer.
const NEXT: &[u8] = b"\xff\xff\x01\x00\x0c\x00moNodeName_c";

/// A chamfer's end: `zeros` zero bytes, the u32 `word`, the end block and `tail`.
fn chamfer_end(zeros: usize, word: u32, tail: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0; zeros];
    bytes.extend_from_slice(&word.to_le_bytes());
    bytes.extend_from_slice(&FILLET_END);
    bytes.extend_from_slice(tail);
    bytes
}

/// The u32 and the read position after `end` reads `bytes`.
fn read_end(bytes: &[u8]) -> Res<(u32, usize)> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    end(&mut reader).map(|word| (word, reader.p))
}

fn zeros_then(zeros: usize, next: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0; zeros];
    bytes.extend_from_slice(next);
    bytes
}

#[test]
fn a_chamfer_end_of_66_zero_bytes_ends_six_zero_bytes_after_its_end_block() {
    let bytes = chamfer_end(66, 1, &zeros_then(6, NEXT));
    assert_eq!(read_end(&bytes), Ok((1, bytes.len() - NEXT.len())));
}

#[test]
fn a_chamfer_end_of_62_zero_bytes_ends_five_zero_bytes_after_its_end_block() {
    for word in [1, 2] {
        let bytes = chamfer_end(62, word, &zeros_then(5, NEXT));
        assert_eq!(
            read_end(&bytes),
            Ok((word, bytes.len() - NEXT.len())),
            "{word}"
        );
    }
}

#[test]
fn a_chamfer_end_block_can_end_with_zero_bytes_at_the_end_of_the_stream() {
    for (zeros, tail) in [(66, 6), (62, 10), (66, 10)] {
        let bytes = chamfer_end(zeros, 1, &[0; 16][..tail]);
        assert_eq!(read_end(&bytes), Ok((1, bytes.len())), "{zeros} {tail}");
    }
}

#[test]
fn a_chamfer_end_with_another_zero_run_or_tail_stops() {
    for bytes in [
        chamfer_end(64, 1, &zeros_then(6, NEXT)),
        chamfer_end(62, 3, &zeros_then(5, NEXT)),
        chamfer_end(66, 1, &zeros_then(5, NEXT)),
        chamfer_end(62, 1, &zeros_then(4, NEXT)),
        chamfer_end(62, 1, &zeros_then(6, NEXT)),
        chamfer_end(62, 1, &[&[1, 0, 0, 0, 0, 1, 0, 0, 0, 0], NEXT].concat()),
        zeros_then(62, &[&1_u32.to_le_bytes(), NEXT].concat()),
    ] {
        assert!(read_end(&bytes).is_err());
    }
}
