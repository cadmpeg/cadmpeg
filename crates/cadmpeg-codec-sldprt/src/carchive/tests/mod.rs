//! Synthetic byte-level tests for the archive reader, the walk, and dispatch.

use crate::test_support::carchive::NODE_NAME;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::BTreeMap;

mod assembly;
mod base_bodies;
mod features;
mod sketches;
mod trailer;
mod walk;

pub(super) fn known() -> BTreeMap<u32, String> {
    BTreeMap::from([(1, NODE_NAME.to_owned())])
}

/// The count u32, a u16, then `rest` as the object stream.
pub(super) fn stream(count: u32, rest: &[u8]) -> Vec<u8> {
    let mut bytes = count.to_le_bytes().to_vec();
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(rest);
    bytes
}

pub(super) fn walk_with(bytes: &[u8], policy: &DecodePolicy) -> super::Walk {
    let arena = DecodeArena::new();
    let (ctx, _root) = DecodeContext::from_root_bytes(bytes, &arena, policy).expect("context");
    super::walk(&ctx, &known(), bytes, Some(17000), &[]).expect("the stream holds a count")
}

pub(super) fn walk_with_known(bytes: &[u8], known: &BTreeMap<u32, String>) -> super::Walk {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    super::walk(&ctx, known, bytes, Some(17000), &[]).expect("the stream holds a count")
}

/// The walk of `bytes` with the base class map in a file of `version`.
pub(super) fn walk_at(bytes: &[u8], version: u32) -> super::Walk {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    super::walk(&ctx, &known(), bytes, Some(version), &[]).expect("the stream holds a count")
}

/// A `CString` holding `text`.
pub(super) fn cstring(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xfe, 0xff, u8::try_from(text.len()).unwrap()];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

pub(super) fn put_cstring(bytes: &mut Vec<u8>, text: &str) {
    bytes.extend_from_slice(&[0xff, 0xfe, 0xff]);
    bytes.push(u8::try_from(text.len()).expect("short text"));
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
}
