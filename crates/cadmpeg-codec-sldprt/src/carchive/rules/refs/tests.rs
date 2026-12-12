use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use crate::carchive::reader::{Ptr, Reader, Stop, V};

/// A declared `moFaceRef_c` with no hops and its eight zero bytes, then `rest`,
/// with the offset where `rest` starts.
fn face_reference(rest: &[u8]) -> (Vec<u8>, usize) {
    let name = "moFaceRef_c";
    let mut bytes = vec![0xff, 0xff, 0, 0];
    bytes.extend_from_slice(
        &u16::try_from(name.len())
            .expect("name fits u16")
            .to_le_bytes(),
    );
    bytes.extend_from_slice(name.as_bytes());
    for value in [1_u32, 0, 0, 0, 1] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&super::MARKER);
    bytes.extend_from_slice(&[0; 2 + 8]);
    let end = bytes.len();
    bytes.extend_from_slice(rest);
    (bytes, end)
}

/// The reader position after the face reference in `bytes` at `version`.
fn end_after(bytes: &[u8], version: u32) -> usize {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(version));
    reader
        .ptr(Some(&["moFaceRef_c"]))
        .expect("the reference reads");
    reader.p
}

#[test]
fn a_face_reference_below_swversion_14000_ends_with_four_zero_bytes() {
    for version in [12000, 13000] {
        let (bytes, end) = face_reference(&[0, 0, 0, 0, 0xaa, 0xaa]);
        assert_eq!(end_after(&bytes, version), end + 4, "swVersion {version}");
        let (bytes, end) = face_reference(&[0, 0, 1, 0, 0xaa, 0xaa]);
        assert_eq!(end_after(&bytes, version), end, "swVersion {version}");
    }
}

#[test]
fn a_swversion_14000_face_reference_ends_with_its_version_word() {
    let mut rest = 14000_u32.to_le_bytes().to_vec();
    rest.extend_from_slice(&[0, 0, 0, 0, 0, 0, 1, 0]);
    let (bytes, end) = face_reference(&rest);
    assert_eq!(end_after(&bytes, 14000), end + 8);
}

#[test]
fn a_swversion_14000_face_reference_without_a_version_word_reads_no_zero_bytes_more() {
    let (bytes, end) = face_reference(&[0, 0, 0, 0, 0xaa, 0xaa]);
    assert_eq!(end_after(&bytes, 14000), end);
}

/// The bytes that stand after a reference in the stream: a class tag that is no zero run.
const AFTER: [u8; 6] = [0x42, 0x82, 0x01, 0x00, 0x00, 0x00];

/// A declared reference of `class` with `count` null entries and `trailer` zero bytes, then `AFTER`.
fn reference(class: &str, count: u32, trailer: usize) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xff, 1, 0];
    bytes.extend_from_slice(
        &u16::try_from(class.len())
            .expect("name fits u16")
            .to_le_bytes(),
    );
    bytes.extend_from_slice(class.as_bytes());
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&count.to_le_bytes());
    bytes.extend_from_slice(&[0, 2, 0, 0]);
    bytes.extend_from_slice(&7_u32.to_le_bytes());
    bytes.extend_from_slice(&super::MARKER);
    bytes.extend_from_slice(&[0, 0]);
    for _ in 0..count {
        bytes.extend_from_slice(&[0, 0]);
    }
    bytes.resize(bytes.len() + trailer, 0);
    bytes.extend_from_slice(&AFTER);
    bytes
}

/// Reads the reference at the start of `bytes` in a file of `ver`; the object's value and the
/// read position behind it, or the stop.
fn read(bytes: &[u8], ver: Option<u32>) -> Result<(V, usize), Stop> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, ver);
    match reader.ptr(None)? {
        Ptr::Obj { value, .. } => Ok((value, reader.p)),
        other => panic!("an object, not {}", other.kind()),
    }
}

#[test]
fn an_edge_reference_ends_with_eight_zero_bytes() {
    let bytes = reference("moEdgeRef_c", 3, 8);
    let (value, end) = read(&bytes, Some(11000)).expect("the reference reads");
    assert_eq!(value.get("cnt"), &V::from(3_u32));
    assert_eq!(end, bytes.len() - AFTER.len());
}

#[test]
fn a_reference_below_10000_with_eight_zero_bytes_reads_them_all() {
    let bytes = reference("moEdgeRef_c", 2, 8);
    let (_, end) = read(&bytes, Some(9000)).expect("the reference reads");
    assert_eq!(end, bytes.len() - AFTER.len());
}

#[test]
fn an_edge_reference_below_10000_can_end_with_four_zero_bytes() {
    for class in ["moEdgeRef_c", "moLoopRef_c"] {
        let bytes = reference(class, 5, 4);
        let (value, end) = read(&bytes, Some(9000)).expect("the reference reads");
        assert_eq!(value.get("cnt"), &V::from(5_u32));
        assert_eq!(end, bytes.len() - AFTER.len());
    }
}

/// A reference whose last counted hop is null writes no trailer: it ends after its hops, and the
/// zero bytes after them belong to the next object.
fn ends_after_its_hops(bytes: &[u8], ver: Option<u32>, trailer: usize) {
    let (value, end) = read(bytes, ver).expect("the reference reads");
    assert_eq!(value.get("guid"), &V::None);
    assert_eq!(end, bytes.len() - AFTER.len() - trailer);
}

#[test]
fn an_edge_reference_from_10000_on_with_a_null_last_hop_ends_before_four_zero_bytes() {
    let bytes = reference("moEdgeRef_c", 2, 4);
    for ver in [Some(10000), Some(11000), None] {
        ends_after_its_hops(&bytes, ver, 4);
    }
}

#[test]
fn a_reference_with_a_null_last_hop_ends_before_fewer_than_four_zero_bytes() {
    ends_after_its_hops(&reference("moEdgeRef_c", 2, 3), Some(9000), 3);
}

#[test]
fn a_face_reference_below_10000_with_a_null_last_hop_ends_before_four_zero_bytes() {
    ends_after_its_hops(&reference("moFaceRef_c", 2, 4), Some(9000), 4);
}
