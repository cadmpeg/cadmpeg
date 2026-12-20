use super::axis_list_after_text;
use crate::carchive::reader::Reader;
use crate::test_support::carchive::declaration;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;

/// `lead` bytes of values, a Unicode `CString` of `text`, `gap` zero bytes and `next`.
fn head(lead: usize, text: &str, gap: usize, next: &[u8]) -> Vec<u8> {
    let mut bytes = vec![1; lead];
    bytes.extend([0xff, 0xfe, 0xff, u8::try_from(text.len()).unwrap()]);
    for unit in text.encode_utf16() {
        bytes.extend(unit.to_le_bytes());
    }
    bytes.extend(vec![0; gap]);
    bytes.extend(next);
    bytes
}

fn list_at(bytes: &[u8]) -> Option<usize> {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    let at = axis_list_after_text(&mut reader).expect("the head reads");
    assert_eq!(reader.p, 0);
    at
}

#[test]
fn a_revolve_axis_list_can_follow_a_guid_string() {
    let guid = "C17208E5-E6E2-4993-9728-D19A21F38CEF";
    let list = declaration("suObList");
    let bytes = head(60, guid, 20, &list);
    assert_eq!(list_at(&bytes), Some(bytes.len() - list.len()));
    assert_eq!(
        list_at(&head(60, guid, 20, &declaration("moNodeName_c"))),
        None
    );
    assert_eq!(list_at(&head(140, guid, 20, &list)), None);
}
