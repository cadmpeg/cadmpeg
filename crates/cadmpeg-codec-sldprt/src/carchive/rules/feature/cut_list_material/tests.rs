//! Byte-level tests of a cut-list folder's material folder.

use super::material_before_bodies;
use crate::carchive::reader::{Reader, Stop, V};
use crate::test_support::carchive::{
    declaration, named_feature_object, put_empty_cstring, read_object, AFTER_NAMED_OBJECT,
};

/// `lead` zero bytes, a `moMaterialFolder_c` (its feature, an empty `CString` and u32 `0`),
/// `gap` zero bytes and `after`; returns the bytes and the offset of `after`.
fn material_then(lead: usize, gap: usize, after: &[u8]) -> (Vec<u8>, usize) {
    let mut bytes = vec![0; lead];
    bytes.extend(declaration("moMaterialFolder_c"));
    let mut folder = named_feature_object(false, false);
    folder.truncate(folder.len() - AFTER_NAMED_OBJECT.len());
    bytes.extend(folder);
    put_empty_cstring(&mut bytes);
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(vec![0; gap]);
    let at = bytes.len();
    bytes.extend(after);
    (bytes, at)
}

fn read(bytes: &[u8]) -> (Result<V, Stop>, usize) {
    read_object(bytes, Some(9000), |r: &mut Reader<'_>| {
        material_before_bodies(r, 12).map(|folder| V::Bool(folder.is_some()))
    })
}

#[test]
fn a_cut_list_can_write_its_material_folder_before_its_body_list() {
    for (lead, gap) in [(12, 2), (0, 0), (4, 8)] {
        let (bytes, at) = material_then(lead, gap, &declaration("suObList"));
        let (result, end) = read(&bytes);
        assert!(
            matches!(result, Ok(V::Bool(true))),
            "{lead} {gap}: {result:?}"
        );
        assert_eq!(end, at, "{lead} {gap}");
    }
}

#[test]
fn a_cut_list_without_a_material_folder_reads_nothing() {
    let mut bytes = vec![0; 12];
    bytes.extend(declaration("suObList"));
    let (result, end) = read(&bytes);
    assert!(matches!(result, Ok(V::Bool(false))), "{result:?}");
    assert_eq!(end, 0);
}

#[test]
fn a_material_folder_without_a_body_list_after_it_stops() {
    let (bytes, _) = material_then(12, 2, &declaration("moNodeName_c"));
    assert!(read(&bytes).0.is_err());
}
