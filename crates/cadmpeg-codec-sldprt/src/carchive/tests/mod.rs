//! Synthetic byte-level tests for the archive reader, the walk, and dispatch.

use crate::test_support::carchive::NODE_NAME;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::BTreeMap;

mod assembly;
mod base_bodies;
mod features;
mod pin;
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

pub(super) fn walk_with_known(
    bytes: &[u8],
    known: &BTreeMap<u32, String>,
    version: u32,
) -> super::Walk {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    super::walk(&ctx, known, bytes, Some(version), &[]).expect("the stream holds a count")
}
