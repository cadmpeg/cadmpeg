use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use crate::carchive::reader::{Reader, Stop, V};

/// A new-class declaration of `name`, whose object follows.
fn declaration(name: &str) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xff, 1, 0];
    bytes.extend_from_slice(
        &u16::try_from(name.len())
            .expect("name fits u16")
            .to_le_bytes(),
    );
    bytes.extend_from_slice(name.as_bytes());
    bytes
}

/// The prefix of a dimension handle in a file from 13000: 42 bytes, sixteen `ff` bytes, 20 bytes, the optional version
/// word, 14 bytes, a zero byte, i32 `-1` and six zero bytes.
fn handle_prefix(with_version: Option<u32>) -> Vec<u8> {
    let mut bytes = vec![0x05; 42];
    bytes.extend([0xff; 16]);
    bytes.extend([0; 20]);
    if let Some(version) = with_version {
        bytes.extend(version.to_le_bytes());
    }
    bytes.extend([0; 14]);
    bytes.extend([0x00, 0xff, 0xff, 0xff, 0xff]);
    bytes.extend([0; 6]);
    bytes
}

/// The body of a unit component: u16 `2`, a flag word, 39 bytes, sixteen `ff` bytes, 20 bytes and the optional version
/// word.
fn unit_component(with_version: Option<u32>) -> Vec<u8> {
    let mut bytes = vec![2, 0, 0, 0];
    bytes.extend([0; 39]);
    bytes.extend([0xff; 16]);
    bytes.extend([0; 20]);
    if let Some(version) = with_version {
        bytes.extend(version.to_le_bytes());
    }
    bytes
}

/// What an operand writes after its `moCompSketchEntHandle_c` tag: the unit component (declared when `declare`, else
/// by the class index `unit_index`), two u32 words, an entity handle object (declared when `declare`, else by the class
/// index `entity_index`) of slot `slot`, and the u32 `ordinal`.
fn operand_body(
    declare: bool,
    indexes: (u16, u16),
    with_version: Option<u32>,
    slot: u16,
    ordinal: u32,
) -> Vec<u8> {
    let mut bytes = if declare {
        declaration("moUnitComponent_c")
    } else {
        (0x8000 | indexes.0).to_le_bytes().to_vec()
    };
    bytes.extend(unit_component(with_version));
    bytes.extend([0x1a, 0, 0, 0, 0x44, 0x3d, 0x09, 0x6b]);
    if declare {
        bytes.extend(declaration("sgPointHandle"));
    } else {
        bytes.extend((0x8000 | indexes.1).to_le_bytes());
    }
    bytes.extend(slot.to_le_bytes());
    bytes.extend([0xff; 4]);
    bytes.extend([0; 4]);
    bytes.extend(ordinal.to_le_bytes());
    bytes
}

/// The four empty `CString` values and the 310 bytes of a sketch dimension handle.
fn strings_and_tail() -> Vec<u8> {
    let mut bytes = Vec::new();
    for _ in 0..4 {
        bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    }
    bytes.extend([0; 310]);
    bytes
}

/// A declared `moSkDimHandleValG2_c` in the spatial form: prefix, identifier, zero bytes, `extra` u32 `1` when given,
/// two operands and a block of `gap` bytes.
fn spatial_handle(version: Option<u32>, extra: bool, gap: usize) -> Vec<u8> {
    let mut bytes = declaration("moSkDimHandleValG2_c");
    bytes.extend(handle_prefix(version));
    bytes.extend([0xbc, 0]);
    bytes.extend([0; 16]);
    if extra {
        bytes.extend(1_u32.to_le_bytes());
    }
    bytes.extend(13_u16.to_le_bytes());
    bytes.extend(declaration("moCompSketchEntHandle_c"));
    bytes.extend(operand_body(true, (0, 0), version, 0, 2));
    bytes.extend(13_u16.to_le_bytes());
    // The classes of the walk are the handle (index 0), the operand (2), the unit component (4) and the entity
    // handle (6).
    bytes.extend((0x8000_u16 | 2).to_le_bytes());
    bytes.extend(operand_body(false, (4, 6), version, 1, 3));
    bytes.extend(vec![0; gap]);
    bytes.extend(strings_and_tail());
    bytes
}

/// Reads the object at the start of `bytes` in a file of `version`; returns the result and the end of the read.
fn read_handle(bytes: &[u8], version: u32) -> (Result<V, Stop>, usize) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(version));
    let result = reader.ptr(None).map(V::from);
    (result, reader.p)
}

#[test]
fn a_spatial_handle_reads_its_operands_and_an_18_byte_block_in_a_file_of_16000() {
    let bytes = spatial_handle(None, false, 18);
    let (result, end) = read_handle(&bytes, 16000);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(end, bytes.len());
}

#[test]
fn a_spatial_handle_reads_a_16_byte_block_in_a_file_of_14000() {
    let bytes = spatial_handle(None, false, 16);
    let (result, end) = read_handle(&bytes, 14000);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(end, bytes.len());
}

#[test]
fn a_spatial_handle_reads_the_extra_word_in_a_file_of_19000() {
    let bytes = spatial_handle(Some(19000), true, 18);
    let (result, end) = read_handle(&bytes, 19000);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(end, bytes.len());
}

#[test]
fn a_spatial_handle_with_a_block_of_another_length_stops() {
    for gap in [14, 17, 20] {
        let bytes = spatial_handle(None, false, gap);
        let (result, _) = read_handle(&bytes, 16000);
        assert!(matches!(result, Err(Stop::Bad(_))), "{gap}: {result:?}");
    }
}

#[test]
fn a_spatial_handle_whose_second_operand_has_no_mark_stops() {
    let mut bytes = spatial_handle(None, false, 18);
    let at = bytes
        .windows(4)
        .position(|window| window == [13, 0, 0x02, 0x80])
        .expect("second mark");
    bytes[at] = 14;
    let (result, _) = read_handle(&bytes, 16000);
    assert!(matches!(result, Err(Stop::Bad(_))), "{result:?}");
}

#[test]
fn a_planar_handle_keeps_its_twelve_bytes() {
    let mut bytes = declaration("moSkDimHandleValG2_c");
    bytes.extend(handle_prefix(None));
    bytes.extend([0xbe, 0]);
    bytes.extend(2_u32.to_le_bytes());
    bytes.extend([1, 0, 1, 0, 0, 0]);
    bytes.extend(strings_and_tail());
    let (result, end) = read_handle(&bytes, 16000);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(end, bytes.len());
}

#[test]
fn another_handle_class_reads_the_operands_as_an_entity_handle_list() {
    let mut bytes = spatial_handle(None, false, 18);
    let name = "moSkDimHandleRadial_c";
    let mut other = declaration(name);
    other.extend_from_slice(&bytes[declaration("moSkDimHandleValG2_c").len()..]);
    bytes = other;
    let (result, end) = read_handle(&bytes, 16000);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(end, bytes.len());
}

/// A radial handle whose entity handle list ends with the little-endian u16 `end`.
fn radial_handle_with_list_end(end: u16) -> Vec<u8> {
    let bytes = spatial_handle(None, false, 18);
    let mut radial = declaration("moSkDimHandleRadial_c");
    radial.extend_from_slice(&bytes[declaration("moSkDimHandleValG2_c").len()..]);
    let at = radial.len() - strings_and_tail().len() - 18;
    radial[at..at + 2].copy_from_slice(&end.to_le_bytes());
    radial
}

#[test]
fn an_entity_handle_list_can_end_with_u16_two() {
    let bytes = radial_handle_with_list_end(2);
    let (result, end) = read_handle(&bytes, 16000);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(end, bytes.len());
}

#[test]
fn an_entity_handle_list_ending_with_u16_three_stops() {
    let bytes = radial_handle_with_list_end(3);
    let (result, _) = read_handle(&bytes, 16000);
    assert!(matches!(result, Err(Stop::Bad(_))), "{result:?}");
}

fn spatial_flag_at(version: Option<u32>) -> usize {
    declaration("moSkDimHandleValG2_c").len() + handle_prefix(version).len() + 2
}

#[test]
fn spatial_flag_one_preserves_the_strings_and_boundary_in_each_version() {
    for (version, word, gap) in [
        (14000, None, 16),
        (16000, None, 18),
        (19000, Some(19000), 18),
    ] {
        let plain = spatial_handle(word, word.is_some(), gap);
        let mut flagged = plain.clone();
        let at = spatial_flag_at(word);
        flagged[at..at + 4].copy_from_slice(&1_u32.to_le_bytes());
        let (expected, plain_end) = read_handle(&plain, version);
        let (actual, flagged_end) = read_handle(&flagged, version);
        assert!(actual.is_ok(), "{version}: {actual:?}");
        assert_eq!(actual, expected);
        assert_eq!(plain_end, plain.len());
        assert_eq!(flagged_end, flagged.len());
    }
}

#[test]
fn a_spatial_flag_above_one_reads_the_operands_as_an_entity_handle_list() {
    for flag in [2_u32, u32::MAX] {
        let mut bytes = spatial_handle(None, false, 18);
        let at = spatial_flag_at(None);
        bytes[at..at + 4].copy_from_slice(&flag.to_le_bytes());
        let (result, end) = read_handle(&bytes, 16000);
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(end, bytes.len());
    }
}

#[test]
fn a_flagged_spatial_handle_with_a_nonzero_reserved_byte_reads_the_operands_as_an_entity_handle_list(
) {
    let mut bytes = spatial_handle(None, false, 18);
    let at = spatial_flag_at(None);
    bytes[at] = 1;
    bytes[at + 4] = 1;
    let (result, end) = read_handle(&bytes, 16000);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(end, bytes.len());
}

#[test]
fn a_flagged_spatial_handle_reuses_the_declared_classes() {
    let mut bytes = spatial_handle(None, false, 18);
    let first_end = bytes.len();
    bytes.extend(0x8000_u16.to_le_bytes());
    bytes.extend(handle_prefix(None));
    bytes.extend(91_u16.to_le_bytes());
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend([0; 12]);
    for ordinal in [3, 5] {
        bytes.extend(13_u16.to_le_bytes());
        bytes.extend(0x8002_u16.to_le_bytes());
        bytes.extend(operand_body(false, (4, 6), None, 7, ordinal));
    }
    bytes.extend([0; 18]);
    bytes.extend(strings_and_tail());
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, Some(16000));
    let first = reader.ptr(None).expect("first handle");
    assert_eq!(reader.p, first_end);
    let second = reader.ptr(None).expect("flagged handle");
    assert_eq!(first.value(), second.value());
    assert_eq!(reader.p, bytes.len());
}

#[test]
fn a_flagged_spatial_handle_with_two_block_boundaries_stops() {
    let mut bytes = spatial_handle(None, false, 18);
    bytes[spatial_flag_at(None)] = 1;
    let first_string = bytes.len() - strings_and_tail().len();
    bytes[first_string - 2..first_string].copy_from_slice(&[0xff, 0xfe]);
    let (result, _) = read_handle(&bytes, 16000);
    assert!(matches!(result, Err(Stop::Bad(_))), "{result:?}");
}
