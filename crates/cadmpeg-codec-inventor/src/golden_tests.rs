// SPDX-License-Identifier: Apache-2.0
//! Golden inspect and decode snapshots over field-built CFB declarations.
//!
//! Inputs are constructed in code by [`crate::test_support::test_fixtures::fixture`] and
//! [`crate::test_support::test_fixtures::primary_envelope_fixture`]. Shared harness:
//! [`cadmpeg_test_support::golden`]. `UPDATE_GOLDEN=1` rewrites goldens only.

use cadmpeg_test_support::golden::{decode_snapshot, inspect_snapshot, Branch, Harness};

use crate::InventorCodec;

const REGENERATE: &str = "UPDATE_GOLDEN=1 cargo test -p cadmpeg-codec-inventor golden";

fn harness() -> Harness {
    Harness::new(env!("CARGO_MANIFEST_DIR"), "ipt", REGENERATE)
}

fn branches() -> [Branch; 2] {
    [
        Branch::named("inspect", |bytes| inspect_snapshot(&InventorCodec, bytes)),
        Branch::named("decode", |bytes| decode_snapshot(&InventorCodec, bytes)),
    ]
}

fn inputs() -> Vec<(String, Vec<u8>)> {
    vec![
        (
            "structural".to_string(),
            crate::test_support::test_fixtures::fixture(true),
        ),
        (
            "primary".to_string(),
            crate::test_support::test_fixtures::primary_envelope_fixture(),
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

/// A geometry-depth decode agrees with the full decode outside the design
/// arenas. A geometry request stops before design projection, so every input
/// is cut.
#[test]
fn geometry_depth_agrees_with_full_depth() {
    let inputs = inputs();
    let summary =
        cadmpeg_test_support::depth::assert_geometry_agrees_with_full(&InventorCodec, &inputs);
    assert_eq!(summary.cut, inputs.len(), "{summary:?}");
}
