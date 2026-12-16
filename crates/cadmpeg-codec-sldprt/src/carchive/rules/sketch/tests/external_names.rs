//! Named external entities whose handle block holds two words in place of its sentinels, a named
//! face in a sketch's external entity, and in-context vertices and edges with a second context
//! component.

use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use super::{cstring, external_edge, external_vertex, read_external_edge, read_external_vertex};
use crate::carchive::reader::{Reader, Stop};
use crate::carchive::rules::feature::M12345;
use crate::test_support::carchive::put_u32;

/// The bytes from a named handle block's pair to the end of the entity: the pair, four zero bytes,
/// the version, eighteen zero bytes and a one-letter name.
const PAIR_FROM_END: usize = 8 + 4 + 4 + 18 + 6;

/// `bytes` with two u32 (an identifier and a count) in place of the named block's two i32 `-12345`.
fn with_words(mut bytes: Vec<u8>) -> Vec<u8> {
    let pair = bytes.len() - PAIR_FROM_END;
    assert_eq!(&bytes[pair..pair + 8], &M12345[..8]);
    bytes[pair..pair + 8].copy_from_slice(&[0x1d, 0, 0, 0, 3, 0, 0, 0]);
    bytes
}

#[test]
fn a_named_vertex_block_can_hold_two_words_in_place_of_its_sentinels() {
    for (file_version, near) in [(11000, 0), (9000, 4)] {
        let bytes = with_words(external_vertex(file_version, near, 4400, 18));
        assert_eq!(
            read_external_vertex(&bytes, file_version),
            Ok((Some("v".to_owned()), bytes.len())),
            "{file_version}"
        );
    }
}

#[test]
fn a_named_vertex_block_with_two_words_and_no_handle_block_version_is_not_read_as_named() {
    for version in [0, 4300] {
        let bytes = with_words(external_vertex(11000, 0, version, 18));
        let (name, end) = read_external_vertex(&bytes, 11000).expect("an entry");
        assert_eq!(name, None, "{version}");
        assert!(end < bytes.len(), "{version}");
    }
}

#[test]
fn a_named_edge_block_can_hold_two_words_in_place_of_its_sentinels() {
    for (file_version, zeros) in [(11000, 86), (9000, 82)] {
        let bytes = with_words(external_edge(file_version, zeros, 4400));
        assert_eq!(
            read_external_edge(&bytes, file_version),
            Ok((Some("e".to_owned()), bytes.len())),
            "{file_version}"
        );
    }
}

#[test]
fn a_named_edge_block_with_two_words_and_a_zero_version_is_not_read_as_named() {
    let bytes = with_words(external_edge(11000, 86, 0));
    let read = read_external_edge(&bytes, 11000);
    assert_ne!(read, Ok((Some("e".to_owned()), bytes.len())));
}

/// A `moUnitComponent_c` declaration and body as a file of `file_version` writes it, then the
/// component's zero byte and a null entity pointer.
fn unit_component(file_version: u32) -> Vec<u8> {
    let mut bytes = b"\xff\xff\x01\x00\x11\x00moUnitComponent_c".to_vec();
    bytes.extend_from_slice(&2_u16.to_le_bytes());
    bytes.extend_from_slice(&[0; 41]);
    if file_version >= 11000 {
        bytes.extend_from_slice(&[0xff; 16]);
        bytes.extend_from_slice(&[0; 8]);
    }
    bytes.extend_from_slice(&[0; 3]);
    bytes
}

/// A face in a sketch's external entity (`sgExtEnt_c`, `moSketchExtRef_w`) when `extent` is set,
/// or a `moSketchExtRef_w` alone, whose face has a name: six zero bytes, the 50-byte block of a
/// file below 10000 (two i32 `-12345`, u32 `0`, the version, eighteen zero bytes) and the name.
fn named_face(extent: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    if extent {
        bytes.extend_from_slice(b"\xff\xff\x01\x00\x0a\x00sgExtEnt_c");
    }
    bytes.extend_from_slice(b"\xff\xff\x01\x00\x10\x00moSketchExtRef_w");
    bytes.extend_from_slice(b"\xff\xff\x01\x00\x0c\x00moCompFace_c");
    bytes.extend(unit_component(9000));
    bytes.extend_from_slice(&[0; 6]);
    put_u32(&mut bytes, 0x175);
    bytes.extend_from_slice(&[0; 12]);
    bytes.extend_from_slice(&M12345[..8]);
    bytes.extend_from_slice(&[0; 4]);
    put_u32(&mut bytes, 8000);
    bytes.extend_from_slice(&[0; 18]);
    bytes.extend(cstring("f"));
    bytes
}

/// Where the read of the object at the start of `bytes` ends in a file of `swVersion` `version`.
fn read_object(bytes: &[u8], version: u32) -> Result<usize, Stop> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(version));
    reader.ptr(None)?;
    Ok(reader.p)
}

#[test]
fn a_named_face_in_a_sketch_external_entity_ends_at_its_name() {
    let bytes = named_face(true);
    assert_eq!(read_object(&bytes, 9000), Ok(bytes.len()));
}

#[test]
fn a_named_face_outside_a_sketch_external_entity_is_not_read_to_its_name() {
    let bytes = named_face(false);
    assert_ne!(read_object(&bytes, 9000), Ok(bytes.len()));
}

/// A `moContextChainComponent_c` of form B: its declaration, u16 `2`, null pointers, u16 `0`, kind,
/// u32 `1`, flag, identifier, two transform blocks and six u32 that end with the handle block's
/// version.
fn form_b_context() -> Vec<u8> {
    let mut bytes = b"\xff\xff\x01\x00\x19\x00moContextChainComponent_c".to_vec();
    bytes.extend_from_slice(&[2, 0, 0, 0, 0, 0, 0, 0, 0x6f, 0]);
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0x8e);
    bytes.extend_from_slice(&[1, 0, 1]);
    for value in [
        1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0_f64,
    ] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.push(0);
    bytes.extend_from_slice(&[1, 0, 0]);
    for value in [0.0, 0.0, 0.0, 1.0_f64] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.push(0);
    for word in [0, 0, 0x54, 4, 0, 4400] {
        put_u32(&mut bytes, word);
    }
    bytes
}

/// A vertex whose reference is followed by `lead` zero bytes, a form B context component,
/// `zeros` zero bytes and the name `v`.
fn in_context_vertex(file_version: u32, lead: usize, zeros: usize) -> Vec<u8> {
    let mut bytes = b"\xff\xff\x01\x00\x0e\x00moCompVertex_c".to_vec();
    bytes.extend(unit_component(file_version));
    bytes.resize(bytes.len() + lead, 0);
    bytes.extend(form_b_context());
    bytes.resize(bytes.len() + zeros, 0);
    bytes.extend(cstring("v"));
    bytes
}

#[test]
fn an_in_context_vertex_ends_at_its_name_after_a_form_b_component() {
    for (file_version, lead) in [(9000, 0), (9000, 4), (10000, 4)] {
        let bytes = in_context_vertex(file_version, lead, 18);
        assert_eq!(
            read_external_vertex(&bytes, file_version),
            Ok((Some("v".to_owned()), bytes.len())),
            "{file_version} {lead}"
        );
    }
}

#[test]
fn an_in_context_vertex_needs_its_u32_zero_from_10000_and_eighteen_zero_bytes_before_its_name() {
    for (file_version, lead, zeros) in [(10000, 0, 18), (9000, 0, 17)] {
        let bytes = in_context_vertex(file_version, lead, zeros);
        assert_ne!(
            read_external_vertex(&bytes, file_version),
            Ok((Some("v".to_owned()), bytes.len())),
            "{file_version} {lead} {zeros}"
        );
    }
}

/// An edge whose reference is followed by `lead` zero bytes, a form B context component,
/// eighteen zero bytes and the name `e`.
fn in_context_edge(file_version: u32, lead: usize) -> Vec<u8> {
    let mut bytes = b"\xff\xff\x01\x00\x0c\x00moCompEdge_c".to_vec();
    bytes.extend(unit_component(file_version));
    bytes.resize(bytes.len() + lead, 0);
    bytes.extend(form_b_context());
    bytes.extend_from_slice(&[0; 18]);
    bytes.extend(cstring("e"));
    bytes
}

#[test]
fn an_edge_second_context_component_stands_four_bytes_nearer_before_10000() {
    for (file_version, lead) in [(9000, 60), (10000, 64)] {
        let bytes = in_context_edge(file_version, lead);
        assert_eq!(
            read_external_edge(&bytes, file_version),
            Ok((Some("e".to_owned()), bytes.len())),
            "{file_version}"
        );
    }
}

#[test]
fn an_edge_second_context_component_sixty_bytes_after_the_component_from_10000_is_not_read() {
    let bytes = in_context_edge(10000, 60);
    assert_ne!(
        read_external_edge(&bytes, 10000),
        Ok((Some("e".to_owned()), bytes.len()))
    );
}
