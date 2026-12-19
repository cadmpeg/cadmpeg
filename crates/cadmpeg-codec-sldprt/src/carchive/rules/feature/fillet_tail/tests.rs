// SPDX-License-Identifier: Apache-2.0

use super::{entry_tail, note_finished, short_end_len, stream_end_at};
use crate::carchive::reader::Reader;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;

/// A declaration of a class.
const OBJECT: &[u8] = b"\xff\xff\x01\x00\x08\x00suObList";

/// The 26-byte head of a fillet's end block with `word` at +10.
fn end_head(word: u32) -> Vec<u8> {
    let mut bytes = vec![6, 0, 0, 0, 0, 0];
    for value in [0x5230, word, 0x5b2d, 0x58b7, 0x59d1] {
        bytes.extend(u32::to_le_bytes(value));
    }
    bytes
}

/// `head`, `zeros` zero bytes and `next`.
fn end(head: &[u8], zeros: usize, next: &[u8]) -> Vec<u8> {
    let mut bytes = head.to_vec();
    bytes.resize(head.len() + zeros, 0);
    bytes.extend_from_slice(next);
    bytes
}

/// Runs `read` on a reader over `bytes` of a file of `version`.
fn with_reader<T>(
    bytes: &[u8],
    version: Option<u32>,
    read: impl FnOnce(&mut Reader<'_>) -> T,
) -> T {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, version);
    read(&mut reader)
}

/// The reader's position after `entry_tail`, or `None` when it refuses the bytes.
fn tail_end(bytes: &[u8], version: u32) -> Option<usize> {
    with_reader(bytes, Some(version), |reader| {
        entry_tail(reader).ok().map(|()| reader.p)
    })
}

#[test]
fn an_entry_of_a_file_from_6000_to_9000_ends_with_58_zero_bytes() {
    let next_entry = end(&[], 58, &[0, 0, 0, 0, 1, 0, 0, 0]);
    for version in [6000, 6999, 7000, 8000, 9000] {
        assert_eq!(tail_end(&next_entry, version), Some(58), "{version}");
        assert_eq!(tail_end(&end(&[], 57, &[1]), version), None, "{version}");
    }
}

#[test]
fn an_entry_of_another_file_skips_62_zero_bytes_when_they_stand() {
    for version in [5000, 9001, 9500, 9999, 10000, 17000] {
        assert_eq!(
            tail_end(&end(&[], 62, &[1]), version),
            Some(62),
            "{version}"
        );
        assert_eq!(tail_end(&end(&[], 58, &[6]), version), Some(0), "{version}");
    }
}

/// A short end block: the head with `word` at +10, five zero bytes, the byte `byte` and three zero
/// bytes.
fn short_end(word: u32, byte: u8) -> Vec<u8> {
    let mut bytes = end(&end_head(word), 5, &[byte]);
    bytes.resize(35, 0);
    bytes
}

/// The length that `short_end_len` gives for `bytes` in a file of `version`.
fn short_len(bytes: &[u8], version: Option<u32>) -> Option<usize> {
    with_reader(bytes, version, |reader| short_end_len(reader))
}

#[test]
fn a_short_end_block_is_35_bytes_before_an_object() {
    for (version, word, byte) in [
        (7000, 8, 0),
        (9000, 0x15, 0),
        (9000, 0x19, 1),
        (8000, 0x13, 0),
    ] {
        let bytes = [short_end(word, byte).as_slice(), OBJECT].concat();
        assert_eq!(
            short_len(&bytes, Some(version)),
            Some(35),
            "{version} {word} {byte}"
        );
    }
}

#[test]
fn an_end_block_of_6000_is_its_head_before_an_object() {
    let head = [end_head(0x11).as_slice(), OBJECT].concat();
    assert_eq!(short_len(&head, Some(6000)), Some(26));
    assert_eq!(short_len(&head, Some(6500)), None);
    assert_eq!(short_len(&head, Some(6999)), None);
    assert_eq!(short_len(&head, Some(7000)), None);
    assert_eq!(short_len(&head, Some(5000)), None);
    let long = [short_end(0x11, 0).as_slice(), OBJECT].concat();
    assert_eq!(short_len(&long, Some(6000)), None);
    assert_eq!(short_len(&end_head(0x11), Some(6000)), None);
}

#[test]
fn a_short_end_block_can_end_the_stream_with_zero_bytes() {
    for (byte, zeros) in [(0, 0), (0, 4), (1, 4)] {
        let mut bytes = short_end(0x15, byte);
        bytes.resize(35 + zeros, 0);
        assert_eq!(
            short_len(&bytes, Some(9000)),
            Some(bytes.len()),
            "{byte} {zeros}"
        );
    }
}

#[test]
fn a_short_end_block_needs_its_version_head_byte_and_zero_bytes() {
    let exact = [short_end(0x15, 0).as_slice(), OBJECT].concat();
    for version in [
        Some(5000),
        Some(6500),
        Some(6999),
        Some(9001),
        Some(9500),
        Some(9999),
        Some(10000),
        Some(16000),
        None,
    ] {
        assert_eq!(short_len(&exact, version), None, "{version:?}");
    }
    let mut other_word = exact.clone();
    other_word[14] = 0x2e;
    let mut other_lead = exact.clone();
    other_lead[0] = 7;
    let mut long_form_flag = exact.clone();
    long_form_flag[30] = 1;
    for bytes in [
        other_word,
        other_lead,
        long_form_flag,
        [short_end(0x15, 2).as_slice(), OBJECT].concat(),
        end(&end_head(0x15), 8, OBJECT),
        end(&end_head(0x15), 10, OBJECT),
        [short_end(0x15, 0).as_slice(), &[7, 0, 0, 0]].concat(),
        [short_end(0x15, 0).as_slice(), &[0, 0, 0, 0, 1]].concat(),
    ] {
        assert_eq!(short_len(&bytes, Some(9000)), None);
    }
}

#[test]
fn a_fillet_from_16000_can_end_the_stream_with_22_zero_bytes() {
    for version in [16000, 19000] {
        assert!(with_reader(
            &[0; 22],
            Some(version),
            |reader| stream_end_at(reader)
        ));
    }
}

#[test]
fn zero_bytes_in_place_of_an_end_block_need_the_version_and_the_stream_end() {
    for version in [Some(9000), Some(15000), None] {
        assert!(!with_reader(&[0; 22], version, |reader| stream_end_at(
            reader
        )));
    }
    for bytes in [vec![0; 21], vec![0; 23], end(&[], 22, &[1])] {
        assert!(!with_reader(&bytes, Some(16000), |reader| stream_end_at(
            reader
        )));
    }
}

#[test]
fn a_short_fillet_end_is_noted_when_the_entries_or_the_short_block_reach_it() {
    let noted = |version, entries, short_end| {
        with_reader(&[], Some(version), |reader| {
            note_finished(reader, entries, short_end);
            reader.note_refused_class("Chamfer_c", 80);
            reader.stopped_chamfer_after_short_end()
        })
    };
    assert_eq!(noted(9000, 0, false), None);
    assert_eq!(noted(9000, 1, false), Some(80));
    assert_eq!(noted(9000, 0, true), Some(80));
    assert_eq!(noted(6000, 2, false), Some(80));
    assert_eq!(noted(6999, 1, false), Some(80));
    assert_eq!(noted(6999, 0, false), None);
    assert_eq!(noted(9001, 1, true), None);
    assert_eq!(noted(9500, 1, true), None);
    assert_eq!(noted(9999, 1, true), None);
    assert_eq!(noted(15000, 1, true), None);
    assert_eq!(noted(5000, 1, true), None);
}
