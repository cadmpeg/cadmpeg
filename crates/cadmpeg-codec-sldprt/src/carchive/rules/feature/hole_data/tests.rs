// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;

fn header_bytes(native: [u8; 6], diameter: f64) -> Vec<u8> {
    let mut bytes = native.to_vec();
    bytes.extend_from_slice(&diameter.to_le_bytes());
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes
}

fn header_from(bytes: &[u8]) -> Res<Header> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    let value = read_header(&mut reader)?;
    assert_eq!(reader.p, 18);
    Ok(value)
}

fn tail_from(words: [u32; 3], native: [u8; 8]) -> Res<[u8; 8]> {
    let mut bytes = words
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect::<Vec<_>>();
    bytes.extend_from_slice(&native);
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
    let value = read_catalog_tail(&mut reader)?;
    assert_eq!(reader.p, 20);
    Ok(value)
}

#[test]
fn header_keeps_every_native_cell_byte_and_the_diameter_slot() {
    for (native, diameter) in [([0; 6], 0.005), ([1; 6], 0.0), ([9, 8, 7, 6, 5, 4], 0.007)] {
        assert_eq!(
            header_from(&header_bytes(native, diameter)).unwrap(),
            Header { native, diameter }
        );
    }
}

#[test]
fn header_checks_guard_and_truncation() {
    let bytes = header_bytes([1; 6], 0.0);
    for end in 0..bytes.len() {
        assert!(header_from(&bytes[..end]).is_err());
    }
    let mut bad = bytes;
    bad[14] = 2;
    assert!(header_from(&bad).is_err());
}

#[test]
fn catalogue_tail_keeps_every_native_cell_byte() {
    for native in [[0; 8], [1; 8], [255; 8], [1, 2, 3, 4, 5, 6, 7, 8]] {
        assert_eq!(tail_from([1, 1, u32::MAX], native).unwrap(), native);
    }
}

#[test]
fn catalogue_tail_checks_its_fixed_words() {
    for index in 0..3 {
        let mut words = [1, 1, u32::MAX];
        words[index] = 2;
        assert!(tail_from(words, [1; 8]).is_err());
    }
}

#[test]
fn suffix_padding_ends_at_the_next_archive_object_or_stream_end() {
    for count in [0, 12, 24, 40, 128] {
        let declaration = [&[255, 255, 1, 0, 12, 0][..], b"moNodeName_c"].concat();
        for next in [&[][..], &[1, 128][..], &[0, 129][..], &declaration[..]] {
            let mut bytes = vec![0; count];
            bytes.extend_from_slice(next);
            let arena = DecodeArena::new();
            let (ctx, _) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
            let known = HashMap::from([
                (1, std::sync::Arc::from("moNodeName_c")),
                (256, std::sync::Arc::from("moNodeName_c")),
            ]);
            let mut reader = Reader::new(&ctx, &bytes, 0, known, 1000, None);
            finish(&mut reader).unwrap();
            assert_eq!(reader.p, count);
        }
    }
}

#[test]
fn suffix_preserves_nonzero_unframed_data_as_a_stopped_record() {
    let bytes = [0, 0, 2, 0];
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 1000, None);
    assert!(finish(&mut reader).is_err());
    assert_eq!(reader.p, 2);
}

#[test]
fn body_scope_keeps_pointer_and_identifier_only_forms() {
    use crate::test_support::carchive::declaration;

    for explicit in [false, true] {
        let mut bytes = Vec::new();
        if explicit {
            bytes.extend(1_u16.to_le_bytes());
            bytes.extend(declaration("moCompSolidBody_c"));
            bytes.extend(declaration("moUnitComponent_c"));
            bytes.extend([2, 0, 0, 0]);
            bytes.extend([0; 39]);
            bytes.extend([0xff; 16]);
            bytes.extend([0; 22]);
        }
        bytes.extend(2_u32.to_le_bytes());
        for word in [103_u32, 107, 27, 109, 53, 1] {
            bytes.extend(word.to_le_bytes());
        }
        let end = bytes.len();
        bytes.extend(declaration("moPMarkRecord_c"));
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
        let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 2, Some(16000));
        let scope = read_body_scope(&mut reader).unwrap();
        assert_eq!(reader.p, end);
        assert_eq!(scope.get("ids"), &V::List(vec![V::Int(103), V::Int(107)]));
        assert_eq!(
            scope.get("words"),
            &V::List(vec![V::Int(27), V::Int(109), V::Int(53), V::Int(1)])
        );
        if explicit {
            assert!(matches!(scope.get("bodies"), V::List(bodies) if bodies.len() == 1));
        } else {
            assert_eq!(scope.get("bodies"), &V::None);
        }
    }
}

#[test]
fn catalogue_tail_flags_can_be_zero() {
    for words in [[0, 0, u32::MAX], [0, 1, u32::MAX], [1, 0, u32::MAX]] {
        assert_eq!(tail_from(words, [3; 8]).unwrap(), [3; 8], "{words:?}");
    }
}

/// An instance list that opens with `word`, then its `keys` each with f64
/// 0.022, then `zeros`.
fn instance_list(word: u32, keys: &[u32], zeros: &[u8]) -> Vec<u8> {
    let mut bytes = word.to_le_bytes().to_vec();
    bytes.extend_from_slice(&u32::try_from(keys.len()).unwrap().to_le_bytes());
    for key in keys {
        bytes.extend_from_slice(&key.to_le_bytes());
        bytes.extend_from_slice(&0.022_f64.to_le_bytes());
    }
    bytes.extend_from_slice(zeros);
    bytes
}

fn instances_from(bytes: &[u8]) -> (Res<Vec<V>>, usize) {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    let value = read_instances(&mut reader);
    (value, reader.p)
}

#[test]
fn a_flagged_instance_list_holds_u32_one_in_its_zero_bytes() {
    let mut flagged = vec![0; 52];
    flagged[4] = 1;
    for (word, zeros) in [(0, vec![0; 52]), (2, vec![0; 52]), (2, flagged.clone())] {
        let bytes = instance_list(word, &[9, 6, 3, 0], &zeros);
        let (read, end) = instances_from(&bytes);
        assert_eq!(read.map(|keys| keys.len()).ok(), Some(4), "{word}");
        assert_eq!(end, bytes.len());
    }
    // Only the flagged list holds the u32 `1`, and only words `0` and `2` open a list.
    assert!(instances_from(&instance_list(0, &[9], &flagged)).0.is_err());
    assert!(instances_from(&instance_list(1, &[9], &[0; 52])).0.is_err());
}

fn pitch_end(bytes: &[u8]) -> usize {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    skip_pitch(&mut reader).unwrap();
    reader.p
}

#[test]
fn a_thread_pitch_and_u32_one_can_close_the_record() {
    for lead in [0, 4, 8] {
        for word in [0_u32, 1] {
            let mut bytes = vec![0; lead];
            bytes.extend_from_slice(&0.001_25_f64.to_le_bytes());
            bytes.extend_from_slice(&word.to_le_bytes());
            bytes.extend_from_slice(&[0; 8]);
            assert_eq!(pitch_end(&bytes), lead + 12, "{lead} {word}");
        }
    }
    // No pitch: a value of a metre or more, or another word after it.
    let mut long = 1.5_f64.to_le_bytes().to_vec();
    long.extend_from_slice(&1_u32.to_le_bytes());
    assert_eq!(pitch_end(&long), 0);
    let mut other = 0.001_25_f64.to_le_bytes().to_vec();
    other.extend_from_slice(&2_u32.to_le_bytes());
    assert_eq!(pitch_end(&other), 0);
}
