// SPDX-License-Identifier: Apache-2.0
//! Golden snapshot harness for `inspect` and `decode` over the committed
//! fixtures.
//!
//! `tests/golden/fixtures/*.catpart` are the frozen inputs.
//! Fixtures stay frozen; `UPDATE_GOLDEN=1` rewrites goldens only.
//! `inspect` pins the container summary; `decode` pins the IR, losses, and
//! source fidelity. Shared harness: [`cadmpeg_test_support::golden`].

use cadmpeg_test_support::golden::{decode_snapshot, inspect_snapshot, Branch, Harness};

use super::CatiaCodec;

const FIXTURE_EXTENSION: &str = "catpart";

const REGENERATE: &str = "UPDATE_GOLDEN=1 cargo test -p cadmpeg-codec-catia golden";

fn harness() -> Harness {
    Harness::new(env!("CARGO_MANIFEST_DIR"), FIXTURE_EXTENSION, REGENERATE)
}

fn branches() -> [Branch; 2] {
    [
        Branch::named("inspect", |bytes| inspect_snapshot(&CatiaCodec, bytes)),
        Branch::named("decode", |bytes| decode_snapshot(&CatiaCodec, bytes)),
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

#[test]
fn geometry_depth_agrees_with_full_depth() {
    let summary = cadmpeg_test_support::depth::assert_geometry_agrees_with_full(
        &CatiaCodec,
        &harness().fixture_inputs(),
    );
    assert_eq!(summary.cut, 0, "{summary:?}");
}

#[test]
fn unchanged_parts_replay_verbatim() {
    for (name, bytes) in harness().fixture_inputs() {
        if crate::classify_v5_document(&bytes) == crate::V5DocumentKind::CatPart {
            cadmpeg_test_support::roundtrip::verbatim_replay_holds(&CatiaCodec, &name, &bytes);
        }
    }
}
