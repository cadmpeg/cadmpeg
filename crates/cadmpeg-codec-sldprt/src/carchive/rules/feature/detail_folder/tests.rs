use super::author_record;
use crate::carchive::reader::{Reader, V};
use crate::test_support::carchive::{named_feature_object, AFTER_NAMED_OBJECT};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;
use std::sync::Arc;

/// The bytes of a named feature object with a header string before its feature-object block.
const BLOCK_AT: usize = 28;

/// A detail folder's author record: 104 bytes with f64 `1` at `one_at`, u32 `274`, the author,
/// a time stamp and a feature-object block, then [`AFTER_NAMED_OBJECT`].
fn author_bytes(one_at: usize, author: &str) -> Vec<u8> {
    let mut bytes = vec![0; 104];
    bytes[one_at..one_at + 8].copy_from_slice(&1.0_f64.to_le_bytes());
    bytes.extend(274_u32.to_le_bytes());
    bytes.extend([0xff, 0xfe, 0xff, u8::try_from(author.len()).unwrap()]);
    for unit in author.encode_utf16() {
        bytes.extend(unit.to_le_bytes());
    }
    bytes.extend(0x6a8d_acc2_u32.to_le_bytes());
    bytes.extend(&named_feature_object(true, true)[BLOCK_AT..]);
    bytes
}

fn read(bytes: &[u8]) -> (Option<V>, usize) {
    read_in(bytes, None)
}

/// The author record in `bytes`, read with the detail folder held by an object of `parent`.
fn read_in(bytes: &[u8], parent: Option<&str>) -> (Option<V>, usize) {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(10000));
    if let Some(parent) = parent {
        reader.open.push((Arc::from(parent), 0));
        reader.open.push((Arc::from("moDetailFolder_c"), 0));
    }
    let record = author_record(&mut reader, "moDetailFolder_c").expect("the record reads");
    (record.map(|(author, _)| author), reader.p)
}

#[test]
fn a_detail_folder_can_name_its_author_after_its_block() {
    let bytes = author_bytes(53, "coope");
    let (author, end) = read(&bytes);
    assert_eq!(author, Some(V::Str("coope".into())));
    assert_eq!(end, bytes.len() - AFTER_NAMED_OBJECT.len());
}

#[test]
fn a_detail_folder_without_its_author_string_has_no_author_record() {
    let mut bytes = author_bytes(53, "coope");
    bytes[110] = 0;
    assert_eq!(read(&bytes), (None, 0));
    let mut bytes = author_bytes(53, "coope");
    bytes[..9].fill(7);
    assert_eq!(read(&bytes), (None, 0));
}

#[test]
fn an_ink_view_reads_the_author_record_of_the_detail_folder_it_holds() {
    let bytes = author_bytes(53, "coope");
    assert_eq!(read_in(&bytes, Some("moInkMarkupView_c")), (None, 0));
    assert!(read_in(&bytes, Some("moFtrFolder_c")).0.is_some());
}
