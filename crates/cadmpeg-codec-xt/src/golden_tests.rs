// SPDX-License-Identifier: Apache-2.0
//! Golden inspect and decode snapshots over code-built transmit files.
//!
//! Inputs come from [`crate::test_support`] builders. Shared harness:
//! [`cadmpeg_test_support::golden`]. `UPDATE_GOLDEN=1` rewrites goldens only.

use cadmpeg_test_support::golden::{decode_snapshot, inspect_snapshot, Branch, Harness};

use crate::test_support::{cube_file, text_file};
use crate::XtCodec;

const REGENERATE: &str = "UPDATE_GOLDEN=1 cargo test -p cadmpeg-codec-xt golden";

fn harness() -> Harness {
    Harness::new(env!("CARGO_MANIFEST_DIR"), "xt", REGENERATE)
}

fn branches() -> [Branch; 2] {
    [
        Branch::named("inspect", |bytes| inspect_snapshot(&XtCodec, bytes)),
        Branch::named("decode", |bytes| decode_snapshot(&XtCodec, bytes)),
    ]
}

fn inputs() -> Vec<(String, Vec<u8>)> {
    vec![
        ("binary_cube".to_owned(), cube_file()),
        ("text_wire".to_owned(), text_file()),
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

/// A geometry-depth decode agrees with the full decode outside the design
/// arenas. Every admitted input stops at the geometry depth.
#[test]
fn geometry_depth_agrees_with_full_depth() {
    let summary =
        cadmpeg_test_support::depth::assert_geometry_agrees_with_full(&XtCodec, &inputs());
    assert_eq!(summary.cut, summary.inputs - summary.refused, "{summary:?}");
}
