//! Byte-level tests of where a framed block ends at the next named feature.

use super::named_end;
use crate::test_support::carchive::{declaration, reader_over};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

/// Four zero bytes, then a declared `class` object followed by its declared name object.
fn named(class: &str) -> Vec<u8> {
    [vec![0; 4], declaration(class), declaration("moNodeName_c")].concat()
}

fn end_of(bytes: &[u8], frame: Option<usize>) -> Option<usize> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    named_end(&reader_over(&ctx, bytes), 64, frame).expect("search")
}

#[test]
fn a_framed_block_ends_at_the_next_named_feature_before_its_frame() {
    assert_eq!(end_of(&named("moNetBlend_c"), None), Some(4));
    assert_eq!(end_of(&named("moNetBlend_c"), Some(2)), None);
    assert_eq!(end_of(&named("moDisplayDim_c"), None), None);
    let unnamed = [vec![0; 4], declaration("moNetBlend_c"), vec![0; 8]].concat();
    assert_eq!(end_of(&unnamed, None), None);
}
