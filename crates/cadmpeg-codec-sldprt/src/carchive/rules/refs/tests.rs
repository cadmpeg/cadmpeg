use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use crate::carchive::reader::Reader;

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
