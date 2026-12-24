// SPDX-License-Identifier: Apache-2.0
//! Golden inspect and decode snapshots over the designs in
//! `tests/golden/fixtures`.
//!
//! Shared harness:
//! [`cadmpeg_test_support::golden`]. `UPDATE_GOLDEN=1` rewrites goldens only.

use cadmpeg_core::serde_erase::json;
use cadmpeg_test_support::golden::{decode_snapshot_with, inspect_snapshot, Branch, Harness};

use crate::SolidcraftCodec;

const REGENERATE: &str = "UPDATE_GOLDEN=1 cargo test -p cadmpeg-codec-solidcraft golden";

fn harness() -> Harness {
    Harness::new(env!("CARGO_MANIFEST_DIR"), "sc", REGENERATE)
}

fn branches() -> [Branch; 2] {
    [
        Branch::named("inspect", |bytes| inspect_snapshot(&SolidcraftCodec, bytes)),
        Branch::named("decode", |bytes| {
            decode_snapshot_with(&SolidcraftCodec, bytes, |_, fidelity| {
                json::to_value(fidelity).expect("serialize source_fidelity")
            })
        }),
    ]
}

#[test]
fn golden_snapshots_hold() {
    harness().check(&branches());
}

#[test]
fn golden_output_is_deterministic() {
    harness().check_determinism(&branches());
}
