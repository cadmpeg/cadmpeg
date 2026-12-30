// SPDX-License-Identifier: Apache-2.0
//! Golden inspect and decode snapshots over code-built JT files.
//!
//! Inputs come from [`crate::test_support`] builders. Shared harness:
//! [`cadmpeg_test_support::golden`]. `UPDATE_GOLDEN=1` rewrites goldens only.

use cadmpeg_jt::container::ByteOrder;
use cadmpeg_test_support::golden::{decode_snapshot, inspect_snapshot, Branch, Harness};

use crate::test_support::{minimal_jt10_document, minimal_jt9_document, rich_jt9_mesh_document};
use crate::JtCodec;

const REGENERATE: &str = "UPDATE_GOLDEN=1 cargo test -p cadmpeg-codec-jt golden";

fn harness() -> Harness {
    Harness::new(env!("CARGO_MANIFEST_DIR"), "jt", REGENERATE)
}

fn branches() -> [Branch; 2] {
    [
        Branch::named("inspect", |bytes| inspect_snapshot(&JtCodec, bytes)),
        Branch::named("decode", |bytes| decode_snapshot(&JtCodec, bytes)),
    ]
}

fn inputs() -> Vec<(String, Vec<u8>)> {
    vec![
        ("rich_jt9_mesh".to_owned(), rich_jt9_mesh_document()),
        (
            "minimal_jt10_lzma".to_owned(),
            minimal_jt10_document(&[], ByteOrder::Little),
        ),
        (
            "minimal_jt9_big_endian".to_owned(),
            minimal_jt9_document(&[], ByteOrder::Big),
        ),
    ]
}

#[test]
fn golden_snapshots_hold() {
    harness().check_inputs(&inputs(), &branches());
}

#[test]
fn golden_output_is_deterministic() {
    harness().check_determinism_inputs(&inputs(), &branches());
}

#[test]
fn geometry_depth_agrees_with_full_depth() {
    let summary =
        cadmpeg_test_support::depth::assert_geometry_agrees_with_full(&JtCodec, &inputs());
    assert_eq!(summary.cut, summary.inputs - summary.refused, "{summary:?}");
}
