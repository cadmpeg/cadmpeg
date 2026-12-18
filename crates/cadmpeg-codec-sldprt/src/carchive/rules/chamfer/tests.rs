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

/// The declaration of the first identity rep of a surface-identity tail.
const SURFACE_ID_REP: &[u8] = b"\xff\xff\x01\x00\x10\x00moSurfaceIdRep_c";
/// The declaration of the `moFR_c` object that an identity rep holds.
const OWNER: &[u8] = b"\xff\xff\x01\x00\x06\x00moFR_c";

/// A surface-identity lead whose count lists `count` identity reps.
fn identity_lead_bytes(count: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    for word in [7_u32, 1, 7] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes.extend_from_slice(&[0; 50]);
    bytes.extend_from_slice(&count.to_le_bytes());
    bytes
}

/// One `moSurfaceIdRep_c` object: a null producer word and its `moFR_c`.
fn surface_id_rep() -> Vec<u8> {
    let mut bytes = SURFACE_ID_REP.to_vec();
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(OWNER);
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    bytes.extend_from_slice(&4_u32.to_le_bytes());
    bytes
}

/// Whether a tail stands in `bytes`, the position after it and the assumptions made.
fn read_tail(bytes: &[u8]) -> Res<(bool, usize, Vec<String>)> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    let found = identity_tail(&mut reader)?;
    Ok((found, reader.p, reader.layout_assumptions))
}

#[test]
fn a_surface_identity_tail_reads_its_reps_and_edge_references() {
    let mut bytes = identity_lead_bytes(1);
    bytes.extend(surface_id_rep());
    bytes.extend_from_slice(&[0, 0]);
    assert_eq!(
        read_tail(&bytes),
        Ok((
            true,
            bytes.len(),
            [
                "chamfer: assume the surface-identity tail (identity reps 1, edge references 0)"
                    .to_owned()
            ]
            .to_vec()
        ))
    );
}

#[test]
fn a_surface_identity_lead_needs_two_equal_words_around_u32_1() {
    for (word, one) in [(7_u32, 2_u32), (0, 1)] {
        let mut bytes = Vec::new();
        for value in [word, one, 8] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&[0; 50]);
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend(surface_id_rep());
        bytes.extend_from_slice(&[0, 0]);
        assert_eq!(
            read_tail(&bytes).map(|(found, _, _)| found),
            Ok(false),
            "{word} {one}"
        );
    }
}

#[test]
fn a_surface_identity_lead_needs_fifty_zero_bytes_a_count_and_an_identity_rep() {
    for bytes in [
        {
            // 49 zero bytes.
            let mut bytes = identity_lead_bytes(1);
            bytes.remove(14);
            bytes
        },
        {
            // No object where the first identity rep stands.
            let mut bytes = identity_lead_bytes(1);
            bytes.extend_from_slice(&[0, 0]);
            bytes
        },
        {
            // A count of zero.
            let mut bytes = identity_lead_bytes(0);
            bytes.extend(SURFACE_ID_REP.to_vec());
            bytes.extend_from_slice(&[0, 0]);
            bytes
        },
        {
            // A class that is no identity rep.
            let mut bytes = identity_lead_bytes(1);
            bytes.extend_from_slice(b"\xff\xff\x01\x00\x0b\x00moNodeName_c");
            bytes.extend_from_slice(&[0, 0]);
            bytes
        },
    ] {
        assert_eq!(read_tail(&bytes).map(|(found, _, _)| found), Ok(false));
    }
}

#[test]
fn a_surface_identity_tail_refuses_more_edge_references_than_it_lists() {
    let mut bytes = identity_lead_bytes(1);
    bytes.extend(surface_id_rep());
    bytes.extend_from_slice(&65_u16.to_le_bytes());
    assert!(read_tail(&bytes).is_err());
}
