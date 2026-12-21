//! The in-context lead of an axis reference, a false context tag before a plane tail's next object
//! and an up-to-face block's tail.

use crate::carchive::reader::Reader;
use crate::carchive::rules::endspec::{uptoface_tail_at, UPTOFACE_TAIL};
use crate::carchive::rules::sketch::{axis_context_at, false_context_tag_at};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;
use std::sync::Arc;

/// The class index of `moContextChainComponent_c` in the test's class map.
const CONTEXT: u32 = 0x100;
/// The class index of `moFromEndSpec_c` in the test's class map.
const FROM_END: u32 = 0x381;

/// Runs `check` on a reader over `bytes` whose class map holds the two classes.
fn with_classes(bytes: &[u8], check: impl FnOnce(&Reader<'_>)) {
    let known = HashMap::from([
        (CONTEXT, Arc::<str>::from("moContextChainComponent_c")),
        (FROM_END, Arc::<str>::from("moFromEndSpec_c")),
    ]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    check(&Reader::new(&ctx, bytes, 0, known, 0, None));
}

/// The tag of class `index`.
fn tag(index: u32) -> [u8; 2] {
    u16::try_from(0x8000 | index).expect("tag").to_le_bytes()
}

#[test]
fn an_axis_context_lead_is_u16_zero_and_zero_or_one_before_a_context_component() {
    for word in [0_u8, 1] {
        let mut bytes = vec![0, 0, word, 0];
        bytes.extend(tag(CONTEXT));
        bytes.extend([0; 8]);
        with_classes(&bytes, |r| assert!(axis_context_at(r, 0), "{word}"));
    }
    let mut bytes = vec![0, 0, 2, 0];
    bytes.extend(tag(CONTEXT));
    bytes.extend([0; 8]);
    with_classes(&bytes, |r| assert!(!axis_context_at(r, 0)));
    let mut bytes = vec![0, 0, 1, 0];
    bytes.extend(tag(FROM_END));
    bytes.extend([0; 8]);
    with_classes(&bytes, |r| assert!(!axis_context_at(r, 0)));
}

#[test]
fn a_zero_byte_before_an_object_tag_is_no_context_component() {
    // `00 81` reads as the context component's tag, and `81 83` is the from-end
    // specification's.
    let mut bytes = vec![0];
    bytes.extend(tag(FROM_END));
    bytes.extend([0; 8]);
    with_classes(&bytes, |r| {
        assert!(false_context_tag_at(r, 0));
        assert!(!false_context_tag_at(r, 1));
    });
    let mut bytes = vec![0, 0x81, 0, 0];
    bytes.extend([0; 8]);
    with_classes(&bytes, |r| assert!(!false_context_tag_at(r, 0)));
}

#[test]
fn an_up_to_face_tail_opens_with_01_00_00_and_ends_with_eight_zero_bytes() {
    let mut tail = vec![0; UPTOFACE_TAIL];
    tail[0] = 1;
    tail[59] = 1;
    with_classes(&tail, |r| assert!(uptoface_tail_at(r, 0)));
    tail[59] = 2;
    with_classes(&tail, |r| assert!(!uptoface_tail_at(r, 0)));
    tail[59] = 0;
    tail[70] = 1;
    with_classes(&tail, |r| assert!(!uptoface_tail_at(r, 0)));
}
