//! Named external entities whose handle block holds two words in place of its sentinels, a named
//! face in a sketch's external entity, in-context vertices and edges with a second context
//! component, and a temporary axis's handle-block version after its context component.

use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use super::super::tempaxis;
use super::{
    cstring, external_edge, external_vertex, read_external_edge, read_external_vertex,
    unit_component,
};
use crate::carchive::reader::{Reader, Stop};
use crate::carchive::rules::feature::M12345;
use crate::test_support::carchive::{put_f64s, put_u32};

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

/// Where the component of an external entity built by these helpers ends: `tail` bytes before
/// the end of `bytes`.
fn component_end(bytes: &[u8], tail: usize) -> usize {
    bytes.len() - tail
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
fn a_named_vertex_block_with_two_words_and_no_handle_block_version_ends_the_entity_at_its_component(
) {
    for version in [0, 4300] {
        let bytes = with_words(external_vertex(11000, 0, version, 18));
        assert_eq!(
            read_external_vertex(&bytes, 11000),
            Ok((None, component_end(&bytes, 6 + 20 + PAIR_FROM_END))),
            "{version}"
        );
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
fn a_named_edge_block_with_two_words_and_a_zero_version_ends_the_entity_at_its_component() {
    let bytes = with_words(external_edge(11000, 86, 0));
    assert_eq!(
        read_external_edge(&bytes, 11000),
        Ok((None, component_end(&bytes, 86 + PAIR_FROM_END)))
    );
}

/// The bytes of a named face after its component: six zero bytes, the 50-byte block of a file below
/// 10000 (two i32 `-12345`, u32 `0`, the version, eighteen zero bytes) and the name.
const NAMED_FACE_TAIL: usize = 6 + 50 + 6;

/// A face in a sketch's external entity (`sgExtEnt_c`, `moSketchExtRef_w`) when `extent` is set,
/// or a `moSketchExtRef_w` alone, whose face has a name.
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
fn a_named_face_outside_a_sketch_external_entity_ends_at_its_component() {
    let bytes = named_face(false);
    assert_eq!(
        read_object(&bytes, 9000),
        Ok(component_end(&bytes, NAMED_FACE_TAIL))
    );
}

/// A `moContextChainComponent_c` of form B: its declaration, u16 `2`, null pointers, u16 `0`, kind,
/// u32 `1`, flag, identifier, two transform blocks and six u32 that end with `version`.
fn form_b_context(version: u32) -> Vec<u8> {
    let mut bytes = b"\xff\xff\x01\x00\x19\x00moContextChainComponent_c".to_vec();
    bytes.extend_from_slice(&[2, 0, 0, 0, 0, 0, 0, 0, 0x6f, 0]);
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0x8e);
    bytes.extend_from_slice(&[1, 0, 1]);
    put_f64s(
        &mut bytes,
        &[
            1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0,
        ],
    );
    bytes.push(0);
    bytes.extend_from_slice(&[1, 0, 0]);
    put_f64s(&mut bytes, &[0.0, 0.0, 0.0, 1.0]);
    bytes.push(0);
    for word in [0, 0, 0x54, 4, 0, version] {
        put_u32(&mut bytes, word);
    }
    bytes
}

/// A vertex whose reference is followed by `lead` zero bytes, a form B context component whose six
/// u32 end with `version`, `zeros` zero bytes and the name `v`.
fn in_context_vertex(file_version: u32, lead: usize, version: u32, zeros: usize) -> Vec<u8> {
    let mut bytes = b"\xff\xff\x01\x00\x0e\x00moCompVertex_c".to_vec();
    bytes.extend(unit_component(file_version));
    bytes.resize(bytes.len() + lead, 0);
    bytes.extend(form_b_context(version));
    bytes.resize(bytes.len() + zeros, 0);
    bytes.extend(cstring("v"));
    bytes
}

#[test]
fn an_in_context_vertex_ends_at_its_name_after_a_form_b_component() {
    for (file_version, lead) in [(9000, 0), (9000, 4), (10000, 4)] {
        let bytes = in_context_vertex(file_version, lead, 4400, 18);
        assert_eq!(
            read_external_vertex(&bytes, file_version),
            Ok((Some("v".to_owned()), bytes.len())),
            "{file_version} {lead}"
        );
    }
}

#[test]
fn an_in_context_vertex_without_its_u32_zero_from_10000_ends_at_its_component() {
    let bytes = in_context_vertex(10000, 0, 4400, 18);
    let tail = form_b_context(4400).len() + 18 + cstring("v").len();
    assert_eq!(
        read_external_vertex(&bytes, 10000),
        Ok((None, component_end(&bytes, tail)))
    );
}

#[test]
fn an_in_context_vertex_needs_the_handle_block_version_and_eighteen_zero_bytes_before_its_name() {
    for (version, zeros) in [(4400, 17), (4401, 18)] {
        let bytes = in_context_vertex(9000, 0, version, zeros);
        assert!(
            matches!(read_external_vertex(&bytes, 9000), Err(Stop::Bad(_))),
            "{version} {zeros}"
        );
    }
}

/// An edge whose reference is followed by `lead` zero bytes, a form B context component,
/// eighteen zero bytes and the name `e`.
fn in_context_edge(file_version: u32, lead: usize) -> Vec<u8> {
    let mut bytes = b"\xff\xff\x01\x00\x0c\x00moCompEdge_c".to_vec();
    bytes.extend(unit_component(file_version));
    bytes.resize(bytes.len() + lead, 0);
    bytes.extend(form_b_context(4400));
    bytes.extend_from_slice(&[0; 18]);
    bytes.extend(cstring("e"));
    bytes
}

#[test]
fn an_edge_second_context_component_follows_the_narrow_edge_context_lead_before_10000() {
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
fn an_edge_second_context_component_after_the_narrow_lead_from_10000_ends_the_entity_at_its_component(
) {
    let bytes = in_context_edge(10000, 60);
    let tail = 60 + form_b_context(4400).len() + 18 + cstring("e").len();
    assert_eq!(
        read_external_edge(&bytes, 10000),
        Ok((None, component_end(&bytes, tail)))
    );
}

/// A temporary axis with a null entry, u16 `0`, u16 `1`, a form B context component, `word`,
/// `zeros` zero bytes, its seven f64, seven zero bytes and the name `a`.
fn in_context_axis(word: u32, zeros: usize) -> Vec<u8> {
    let mut bytes = vec![0, 0, 0, 0, 1, 0];
    bytes.extend(form_b_context(4400));
    put_u32(&mut bytes, word);
    bytes.resize(bytes.len() + zeros, 0);
    put_f64s(&mut bytes, &[0.123, 0.0, 0.0, 0.01, 0.02, 0.0, 1.0]);
    bytes.extend_from_slice(&[0; 7]);
    bytes.extend(cstring("a"));
    bytes
}

/// Where `tempaxis` ends the axis at the start of `bytes` in a file of `swVersion` 9000.
fn read_axis(bytes: &[u8]) -> Result<usize, Stop> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(9000));
    tempaxis(&mut reader)?;
    Ok(reader.p)
}

#[test]
fn a_temporary_axis_reads_a_handle_block_version_after_its_context_component() {
    let bytes = in_context_axis(6000, 20);
    assert_eq!(read_axis(&bytes), Ok(bytes.len()));
}

#[test]
fn a_temporary_axis_refuses_another_word_or_a_short_zero_run_after_its_context_component() {
    for (word, zeros) in [(6001, 20), (6000, 19)] {
        let bytes = in_context_axis(word, zeros);
        assert!(
            matches!(read_axis(&bytes), Err(Stop::Bad(_))),
            "{word} {zeros}"
        );
    }
}
