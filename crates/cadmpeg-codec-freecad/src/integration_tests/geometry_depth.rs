// SPDX-License-Identifier: Apache-2.0
//! A `Geometry` decode keeps of the `fcstd` native records only those the
//! model names, and its report says so.

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::FcstdCodec;

fn decode(depth: DecodeDepth) -> cadmpeg_ir::codec::DecodeResult {
    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/freecad_fcstd/fixtures/named_constraint_0.21.2_P12a.FCStd"),
    )
    .expect("read fixture");
    FcstdCodec
        .decode(
            &mut std::io::Cursor::new(bytes),
            &DecodeOptions {
                demand: depth.into(),
                ..DecodeOptions::default()
            },
        )
        .expect("decode fixture")
}

fn arenas(decoded: &cadmpeg_ir::codec::DecodeResult) -> Vec<String> {
    decoded
        .ir()
        .native
        .namespace_any("fcstd")
        .into_iter()
        .flat_map(|namespace| namespace.arenas().keys())
        .map(ToString::to_string)
        .collect()
}

#[test]
fn a_geometry_decode_keeps_only_the_native_records_the_model_names() {
    let design = decode(DecodeDepth::Design);
    assert!(arenas(&design).iter().any(|arena| arena == "entries"));
    assert!(crate::test_support::validate_native(design.ir()).is_empty());
    let geometry = decode(DecodeDepth::Geometry);
    assert_eq!(arenas(&geometry), ["document", "objects"]);
    assert!(crate::test_support::validate_native(geometry.ir()).is_empty());
    assert!(geometry
        .report()
        .notes
        .iter()
        .any(|note| note == crate::GEOMETRY_NATIVE_NOTE));
    assert!(!design
        .report()
        .notes
        .iter()
        .any(|note| note == crate::GEOMETRY_NATIVE_NOTE));
}
