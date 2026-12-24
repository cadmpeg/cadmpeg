//! Byte-level tests of the sketch rules.

mod region_tail;

/// A u16 `0` can stand between two faces of a shell's list. It is no member.
#[test]
fn a_shell_list_reads_a_face_after_two_zero_bytes() {
    let mut bytes = 2_u16.to_le_bytes().to_vec();
    let face = crate::test_support::carchive::inline_declaration("moCompFace_c");
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&face);
    crate::test_support::carchive::read_with(&bytes, None, |reader| {
        reader.open.push(("moShell_c".into(), 0));
        reader.open.push(("suObList".into(), 0));
        assert!(super::oblist(reader).is_err());
        assert!(reader.p >= 2 + 2 + face.len());
    });
    crate::test_support::carchive::read_with(&bytes, None, |reader| {
        reader.open.push(("moChamfer_c".into(), 0));
        reader.open.push(("suObList".into(), 0));
        assert!(super::oblist(reader).is_err());
        assert!(reader.fillet_lists.is_empty());
    });
}
