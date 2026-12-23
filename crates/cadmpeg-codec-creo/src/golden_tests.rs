// SPDX-License-Identifier: Apache-2.0
//! Golden snapshot harness for `inspect` and `decode` over the committed
//! fixtures.
//!
//! `tests/golden/fixtures/*.prt` are the frozen inputs.
//! Fixtures stay frozen; `UPDATE_GOLDEN=1` rewrites goldens only.
//! `inspect` pins the container summary; `decode` pins the IR, losses, and
//! source fidelity. Shared harness: [`cadmpeg_test_support::golden`].

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_test_support::golden::{decode_snapshot, inspect_snapshot, Branch, Harness};

use super::CreoCodec;

/// Extension of the committed fixture inputs.
const FIXTURE_EXTENSION: &str = "prt";

/// Crate-relative regeneration hint used in every failure message.
const REGENERATE: &str = "UPDATE_GOLDEN=1 cargo test -p cadmpeg-codec-creo golden";

fn harness() -> Harness {
    Harness::new(env!("CARGO_MANIFEST_DIR"), FIXTURE_EXTENSION, REGENERATE)
}

/// The branches this codec pins, in golden-directory order.
fn branches() -> [Branch; 2] {
    [
        Branch::named("inspect", |bytes| inspect_snapshot(&CreoCodec, bytes)),
        Branch::named("decode", |bytes| decode_snapshot(&CreoCodec, bytes)),
    ]
}

/// Every committed golden still matches what the codec produces.
#[test]
fn golden_snapshots_hold() {
    harness().check(&branches());
}

/// Putting the same bytes through a branch twice produces identical text.
#[test]
fn golden_output_is_deterministic() {
    harness().check_determinism(&branches());
}

/// A geometry-depth decode agrees with the full decode outside the design
/// arenas. This codec has no geometry-depth cut, so every input delivers full.
#[test]
fn geometry_depth_agrees_with_full_depth() {
    let summary = cadmpeg_test_support::depth::assert_geometry_agrees_with_full(
        &CreoCodec,
        &harness().fixture_inputs(),
    );
    assert_eq!(summary.cut, 0, "{summary:?}");
}

/// A geometry-depth decode states no native arena of its own: the only Creo
/// arena it keeps is the retained unknown records, while a full decode of the
/// same fixtures states the codec's native arenas.
#[test]
fn geometry_depth_omits_native_arenas() {
    let mut full_arenas = 0;
    for (name, bytes) in harness().fixture_inputs() {
        let decode = |depth: cadmpeg_core::decode::DecodeDepth| {
            CreoCodec.decode(
                &mut Cursor::new(bytes.clone()),
                &DecodeOptions {
                    demand: depth.into(),
                    ..DecodeOptions::default()
                },
            )
        };
        let (Ok(full), Ok(geometry)) = (
            decode(cadmpeg_core::decode::DecodeDepth::Design),
            decode(cadmpeg_core::decode::DecodeDepth::Geometry),
        ) else {
            continue;
        };
        let arenas = |result: &cadmpeg_ir::codec::DecodeResult| {
            result
                .ir()
                .native
                .namespace_any("creo")
                .map(|namespace| {
                    namespace
                        .arenas()
                        .keys()
                        .map(|key| key.as_str().to_owned())
                        .filter(|key| key != "unknowns")
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        };
        full_arenas += arenas(&full).len();
        assert_eq!(arenas(&geometry), Vec::<String>::new(), "{name}");
    }
    assert!(
        full_arenas > 0,
        "no fixture states a native arena at full depth"
    );
}
