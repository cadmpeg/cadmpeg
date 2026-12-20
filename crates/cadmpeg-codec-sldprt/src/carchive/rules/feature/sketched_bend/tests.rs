use super::further_children;
use crate::carchive::reader::Reader;
use crate::test_support::carchive::declaration;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;

/// A fold's feature transform (its declaration and eight zero bytes), then `next`.
fn transform_then(next: &[u8]) -> Vec<u8> {
    let mut bytes = declaration("moFoldUpDownFeatXformData_c");
    bytes.extend([0; 8]);
    bytes.extend(next);
    bytes
}

fn read(bytes: &[u8]) -> (bool, usize, usize) {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(19000));
    let mut kids = Vec::new();
    let ends = further_children(&mut reader, &mut kids).expect("the children read");
    (ends, kids.len(), reader.p)
}

#[test]
fn a_sketched_bend_block_ends_at_the_named_object_after_its_further_children() {
    let named = [
        declaration("moProfileFeature_c"),
        declaration("moNodeName_c"),
    ]
    .concat();
    let bytes = transform_then(&named);
    assert_eq!(read(&bytes), (true, 1, bytes.len() - named.len()));
    let bytes = transform_then(&[0; 4]);
    assert_eq!(read(&bytes), (false, 1, bytes.len() - 4));
}
