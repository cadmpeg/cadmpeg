// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::test_support::carchive::{flange_display, with_display_reader};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;
use std::sync::Arc;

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

/// Whether a tail stands in `bytes` with the class map `known`, the position after it and the tails
/// read.
fn read_tail(bytes: &[u8], known: HashMap<u32, Arc<str>>) -> (bool, usize, Vec<(u32, u16)>) {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, bytes, 0, known, 0, None);
    let found = identity_tail(&mut reader);
    (found, reader.p, reader.chamfer_identity_tails)
}

#[test]
fn a_surface_identity_tail_reads_its_reps_and_edge_references() {
    let mut bytes = identity_lead_bytes(1);
    bytes.extend(surface_id_rep());
    bytes.extend_from_slice(&[0, 0]);
    assert_eq!(
        read_tail(&bytes, HashMap::new()),
        (true, bytes.len(), [(1, 0)].to_vec())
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
        assert!(!read_tail(&bytes, HashMap::new()).0, "{word} {one}");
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
        assert!(!read_tail(&bytes, HashMap::new()).0);
    }
}

#[test]
fn a_surface_identity_tail_reads_seventy_edge_references() {
    let mut bytes = identity_lead_bytes(1);
    bytes.extend(surface_id_rep());
    bytes.extend_from_slice(&70_u16.to_le_bytes());
    for _ in 0..70 {
        bytes.extend(surface_id_rep());
    }
    assert_eq!(
        read_tail(&bytes, HashMap::new()),
        (true, bytes.len(), [(1, 70)].to_vec())
    );
}

#[test]
fn a_surface_identity_tail_of_more_edge_references_than_the_stream_holds_is_not_read() {
    let mut bytes = identity_lead_bytes(1);
    bytes.extend(surface_id_rep());
    bytes.extend_from_slice(&65_u16.to_le_bytes());
    // The lead stays a lead the edge form can follow: the reader is left at the tail's first word.
    assert_eq!(read_tail(&bytes, HashMap::new()), (false, 0, Vec::new()));
}

#[test]
fn a_surface_identity_tail_of_more_reps_than_the_stream_holds_is_not_read() {
    let mut bytes = identity_lead_bytes(u32::MAX);
    bytes.extend(surface_id_rep());
    bytes.extend_from_slice(&[0, 0]);
    assert_eq!(read_tail(&bytes, HashMap::new()), (false, 0, Vec::new()));
}

/// The declaration of a `moCompEdge_c` object.
const EDGE: &[u8] = b"\xff\xff\x01\x00\x0c\x00moCompEdge_c";

/// The lead of a chamfer's edge in `bytes` with the class map `known`: the lead, the zero runs it
/// records and the assumptions it states.
fn read_lead(
    bytes: &[u8],
    known: HashMap<u32, Arc<str>>,
) -> (Option<usize>, Vec<usize>, Vec<String>) {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, bytes, 0, known, 0, None);
    let mut runs = Vec::new();
    let lead = edge_lead(&reader, &mut runs).unwrap();
    note_edge_zero_runs(&mut reader, 0, &runs);
    (lead, runs, reader.layout_assumptions)
}

#[test]
fn a_chamfered_edge_follows_the_zero_bytes_that_the_record_behind_it_leaves() {
    for zeros in [1, 4, 44, 54, 64] {
        let bytes = zeros_then(zeros, EDGE);
        let (lead, runs, assumptions) = read_lead(&bytes, HashMap::new());
        assert_eq!((lead, runs), (Some(zeros), vec![zeros]), "{zeros}");
        let [assumption] = assumptions.as_slice() else {
            panic!("one assumption at {zeros}: {assumptions:?}");
        };
        assert!(
            assumption.contains(&format!(
                "before 1 of its chamfered edges, in runs of {zeros} to {zeros}"
            )),
            "{assumption}"
        );
    }
}

#[test]
fn a_chamfered_edge_can_follow_a_class_tag_after_the_zero_bytes() {
    let bytes = zeros_then(4, &[0x46, 0x82, 0, 0]);
    let known = HashMap::from([(0x246, Arc::from("moCompEdge_c"))]);
    assert_eq!(read_lead(&bytes, known).0, Some(4));
}

#[test]
fn the_zero_run_assumption_names_every_run_a_chamfer_records() {
    let arena = DecodeArena::new();
    let bytes = [0; 8];
    let (ctx, _) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
    note_edge_zero_runs(&mut reader, 40, &[54, 58]);
    let [assumption] = reader.layout_assumptions.as_slice() else {
        panic!("one assumption: {:?}", reader.layout_assumptions);
    };
    assert!(
        assumption.starts_with("chamfer at 40: assume the zero bytes before 2 of its chamfered edges, in runs of 54 to 58 bytes"),
        "{assumption}"
    );
}

#[test]
fn a_class_tag_of_no_chamfered_edge_after_a_zero_run_is_no_lead() {
    let bytes = zeros_then(4, NEXT);
    assert_eq!(
        read_lead(&bytes, HashMap::new()),
        (None, Vec::new(), Vec::new())
    );
}

#[test]
fn a_zero_run_of_more_than_64_bytes_is_no_lead() {
    let bytes = zeros_then(65, EDGE);
    assert_eq!(
        read_lead(&bytes, HashMap::new()),
        (None, Vec::new(), Vec::new())
    );
}

#[test]
fn a_stated_lead_stands_before_the_zero_run_form() {
    // Form 1: `00 00`, a flag byte, `0a 01` and the edge.
    let bytes = [&[0, 0, 0, 0x0a, 0x01][..], EDGE].concat();
    assert_eq!(
        read_lead(&bytes, HashMap::new()),
        (Some(5), Vec::new(), Vec::new())
    );
    // No zero run and the edge at the read position.
    assert_eq!(
        read_lead(EDGE, HashMap::new()),
        (Some(0), Vec::new(), Vec::new())
    );
}

#[test]
fn a_zero_run_that_ends_at_no_edge_is_no_lead() {
    assert_eq!(
        read_lead(&[0; 54], HashMap::new()),
        (None, Vec::new(), Vec::new())
    );
}

#[test]
fn a_chamfer_end_block_can_end_ten_zero_bytes_before_the_next_object() {
    let bytes = chamfer_end(66, 1, &zeros_then(10, NEXT));
    assert_eq!(read_end(&bytes), Ok((1, bytes.len() - NEXT.len())));
}

#[test]
fn the_head_of_a_chamfer_end_block_can_stand_before_display_objects() {
    let mut bytes = vec![0; CHAMFER_END_ZEROS];
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(&FILLET_END[..CHAMFER_END_HEAD]);
    bytes.extend(flange_display());
    let read = with_display_reader(&bytes, |r| end(r).map(|word| (word, r.p)));
    assert_eq!(read, Ok((1, bytes.len())));
}

#[test]
fn a_display_group_is_a_u32_of_one_or_two_four_zero_bytes_and_a_display_object() {
    let group = |word: u32, zeros: [u8; 4]| {
        let bytes = [&word.to_le_bytes()[..], &zeros, &flange_display()].concat();
        with_display_reader(&bytes, |r| display_group(r))
    };
    assert_eq!(group(1, [0; 4]), Ok(true));
    assert_eq!(group(2, [0; 4]), Ok(true));
    assert_eq!(group(3, [0; 4]), Ok(false));
    assert_eq!(group(0, [0; 4]), Ok(false));
    assert_eq!(group(2, [0, 0, 1, 0]), Ok(false));
}

/// The declaration of a `moCompLoop_c` object.
const LOOP: &[u8] = b"\xff\xff\x01\x00\x0c\x00moCompLoop_c";

#[test]
fn a_word_lead_of_one_to_four_and_four_zero_bytes_stands_before_an_edge_face_or_loop() {
    for word in 1..=4_u32 {
        for next in [EDGE, LOOP] {
            let bytes = [&word.to_le_bytes()[..], &[0; 4], next].concat();
            assert_eq!(
                read_lead(&bytes, HashMap::new()),
                (Some(8), Vec::new(), Vec::new()),
                "{word}"
            );
        }
    }
    for bytes in [
        [&5_u32.to_le_bytes()[..], &[0; 4], LOOP].concat(),
        [&2_u32.to_le_bytes()[..], &[0, 0, 0, 1], LOOP].concat(),
        [&2_u32.to_le_bytes()[..], &[0; 4], NEXT].concat(),
    ] {
        assert_eq!(read_lead(&bytes, HashMap::new()).0, None);
    }
}

#[test]
fn the_flag_of_an_edge_lead_stands_before_its_tail() {
    for (lead, flag) in [
        (&[0, 0, 0, 0x0a, 1][..], Some(0)),
        (&[0, 0, 1, 0x0a, 1], Some(1)),
        (&[0, 0x0a, 1], Some(0)),
        (&[0, 0x0a, 0], None),
        (&[0x0a, 1], None),
        (&[], None),
    ] {
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(lead, &arena, &DecodePolicy::desktop()).unwrap();
        let reader = Reader::new(&ctx, lead, 0, HashMap::new(), 0, None);
        assert_eq!(lead_flag(&reader, lead.len()), flag, "{lead:?}");
    }
}
