use super::super::{drafted_block_start, face_block_start};
use crate::carchive::reader::{Reader, Res};
use crate::test_support::carchive::declaration;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;
use std::sync::Arc;

fn read_start(bytes: &[u8], at: usize, version: u32, face: bool) -> Res<Option<usize>> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let class = if face {
        "moSingleFaceRef_w"
    } else {
        "moDisplayAngularDim_c"
    };
    let known = HashMap::from([(1, Arc::<str>::from(class))]);
    let mut reader = Reader::new(&ctx, bytes, 0, known, 2, Some(version));
    reader.p = at;
    if face {
        face_block_start(&reader)
    } else {
        drafted_block_start(&reader)
    }
}

fn prefix(face: bool, declared: bool) -> Vec<u8> {
    let mut bytes = if face {
        vec![0, 0, 1, 1, 0]
    } else {
        let mut bytes = vec![0, 0, 1, 0, 0, 1, 0, 0];
        bytes.resize(40, 0);
        bytes
    };
    let class = if face {
        "moSingleFaceRef_w"
    } else {
        "moDisplayAngularDim_c"
    };
    if declared {
        bytes.extend(declaration(class));
    } else {
        bytes.extend(0x8001_u16.to_le_bytes());
    }
    bytes
}

#[test]
fn an_older_block_can_start_four_bytes_before_the_reader() {
    for face in [false, true] {
        for declared in [false, true] {
            let bytes = prefix(face, declared);
            assert_eq!(read_start(&bytes, 4, 9000, face), Ok(Some(0)));
            assert_eq!(read_start(&bytes, 4, 10000, face), Ok(None));
            assert_eq!(read_start(&bytes, 3, 9000, face), Ok(None));
        }
    }
}

#[test]
fn existing_block_starts_keep_their_boundaries() {
    for version in [9000, 11000, 19000] {
        assert_eq!(
            read_start(&prefix(true, true), 0, version, true),
            Ok(Some(0))
        );
        assert_eq!(
            read_start(&prefix(false, true), 2, version, false),
            Ok(Some(0))
        );
    }
}

#[test]
fn an_overlapped_block_needs_its_header_and_child() {
    for face in [false, true] {
        let mut bytes = prefix(face, false);
        bytes[0] = 2;
        assert_eq!(read_start(&bytes, 4, 9000, face), Ok(None));
        let mut bytes = prefix(face, false);
        let end = bytes.len();
        bytes[end - 2..].copy_from_slice(&0x8002_u16.to_le_bytes());
        assert_eq!(read_start(&bytes, 4, 9000, face), Ok(None));
        bytes.truncate(end - 2);
        assert_eq!(read_start(&bytes, 4, 9000, face), Ok(None));
    }
}

fn tail_len(bytes: &[u8], version: u32) -> Res<Option<usize>> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(version));
    super::super::drafted_tail_len(&reader)
}

fn tail(zeros: usize, flag: u32) -> Vec<u8> {
    let mut bytes = vec![0; 22];
    bytes.extend(flag.to_le_bytes());
    bytes.resize(26 + zeros, 0);
    bytes.extend(declaration("moFromEndSpec_c"));
    bytes
}

#[test]
fn a_short_drafted_tail_ends_before_the_start_specification() {
    let bytes = tail(4, 1);
    assert_eq!(tail_len(&bytes, 9000), Ok(Some(30)));
    assert_eq!(tail_len(&bytes, 10000), Ok(None));
    assert_eq!(tail_len(&tail(4, 0), 9000), Ok(None));
    let mut pad = bytes.clone();
    pad[27] = 1;
    assert_eq!(tail_len(&pad, 9000), Ok(None));
    let mut truncated = bytes;
    truncated.truncate(30);
    assert_eq!(tail_len(&truncated, 9000), Ok(None));
}

#[test]
fn the_long_drafted_tail_keeps_both_flag_values() {
    for flag in [0, 1] {
        for version in [9000, 11000, 19000] {
            assert_eq!(tail_len(&tail(8, flag), version), Ok(Some(34)));
        }
    }
}
