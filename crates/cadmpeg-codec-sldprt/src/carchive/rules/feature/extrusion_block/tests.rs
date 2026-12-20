use super::{
    drafted_block, drafted_block_start, drafted_tail_len, face_block_start, isclass,
    second_slot_tail_len,
};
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
    drafted_tail_len(&reader)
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

fn angular_display(bytes: &mut Vec<u8>, version: u32) {
    bytes.extend(0x8001_u16.to_le_bytes());
    bytes.resize(bytes.len() + 151, 0);
    bytes.extend(0_u32.to_le_bytes());
    bytes.resize(bytes.len() + if version < 11000 { 105 } else { 261 }, 0);
    bytes.extend([0xff, 0xfe, 0xff, 0]);
    bytes.resize(bytes.len() + 132 + 4, 0);
}

#[test]
fn drafted_blocks_read_one_or_two_angular_displays_before_the_tail() {
    for (version, leading_zeros) in [(10000, 20), (16000, 22)] {
        for count in [1, 2, 3] {
            let mut bytes = vec![0; 40];
            for _ in 0..count {
                angular_display(&mut bytes, version);
            }
            let mut ending = vec![0; leading_zeros];
            ending.extend(1_u32.to_le_bytes());
            ending.extend([0; 8]);
            ending.extend(declaration("moFromEndSpec_c"));
            bytes.extend(ending);
            let end = bytes.len() - declaration("moFromEndSpec_c").len();
            let arena = DecodeArena::new();
            let (ctx, _root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
            let known = HashMap::from([(1, Arc::<str>::from("moDisplayAngularDim_c"))]);
            let mut reader = Reader::new(&ctx, &bytes, 0, known, 2, Some(version));
            reader.depth = 1;
            let result = drafted_block(&mut reader);
            if count <= 2 {
                result.expect("drafted block");
                assert_eq!(reader.p, end);
            } else {
                assert!(result.is_err());
            }
        }
    }
}

#[test]
fn a_9000_drafted_block_ends_after_two_angular_displays_and_the_second_slot_tail() {
    let mut bytes = vec![0; 40];
    angular_display(&mut bytes, 9000);
    angular_display(&mut bytes, 9000);
    bytes.extend(second_slot_tail(4, 1, "moFromEndSpec_c"));
    let end = bytes.len() - declaration("moFromEndSpec_c").len();
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let known = HashMap::from([(1, Arc::<str>::from("moDisplayAngularDim_c"))]);
    let mut reader = Reader::new(&ctx, &bytes, 0, known, 2, Some(9000));
    reader.depth = 1;
    drafted_block(&mut reader).expect("drafted block");
    assert_eq!(reader.p, end);
    assert!(isclass(&reader, reader.p, &["moFromEndSpec_c"]).unwrap());
}

#[test]
fn a_compact_drafted_tail_requires_its_version_and_start_specification() {
    let mut bytes = vec![0; 20];
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend([0; 8]);
    bytes.extend(declaration("moFromEndSpec_c"));
    for version in [10000, 11000, 16000, 19000] {
        assert_eq!(tail_len(&bytes, version), Ok(Some(32)), "{version}");
    }
    assert_eq!(tail_len(&bytes, 9000), Ok(None));
    for at in [0, 20, 24] {
        let mut invalid = bytes.clone();
        invalid[at] = 2;
        assert_eq!(tail_len(&invalid, 10000), Ok(None));
    }
    bytes.truncate(32);
    assert_eq!(tail_len(&bytes, 10000), Ok(None));
}

fn slot_tail_len(bytes: &[u8], version: u32) -> Res<Option<usize>> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(version));
    second_slot_tail_len(&reader)
}

/// Twenty zero bytes, the u32 `flag`, `trailing` zero bytes and a declaration of `next`.
fn second_slot_tail(trailing: usize, flag: u32, next: &str) -> Vec<u8> {
    let mut bytes = vec![0; 20];
    bytes.extend(flag.to_le_bytes());
    bytes.extend(vec![0; trailing]);
    bytes.extend(declaration(next));
    bytes
}

#[test]
fn a_9000_tail_after_a_second_display_object_has_four_trailing_zero_bytes() {
    assert_eq!(
        slot_tail_len(&second_slot_tail(4, 1, "moFromEndSpec_c"), 9000),
        Ok(Some(28))
    );
}

#[test]
fn a_second_slot_tail_needs_swversion_9000_its_flag_and_start_specification() {
    let from_end = "moFromEndSpec_c";
    for trailing in [3, 5, 8] {
        assert_eq!(
            slot_tail_len(&second_slot_tail(trailing, 1, from_end), 9000),
            Ok(None),
            "{trailing}"
        );
    }
    for version in [10000, 15000, 19000] {
        for trailing in [4, 8] {
            assert_eq!(
                slot_tail_len(&second_slot_tail(trailing, 1, from_end), version),
                Ok(None),
                "{version} {trailing}"
            );
        }
    }
    assert_eq!(
        slot_tail_len(&second_slot_tail(4, 0, from_end), 9000),
        Ok(None)
    );
    assert_eq!(
        slot_tail_len(&second_slot_tail(4, 1, "moEndSpec_c"), 9000),
        Ok(None)
    );
    let mut one_slot = vec![0; 2];
    one_slot.extend(second_slot_tail(4, 1, from_end));
    assert_eq!(slot_tail_len(&one_slot, 9000), Ok(None));
}
