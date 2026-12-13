// SPDX-License-Identifier: Apache-2.0
//! A decode below `Design` holds no carrier census, and the native validator
//! accepts its namespace without one.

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

fn holds_census(decoded: &cadmpeg_ir::codec::DecodeResult) -> bool {
    decoded
        .ir()
        .native
        .namespace("fcstd")
        .expect("fcstd namespace")
        .arenas()
        .contains_key("carrier_census")
}

#[test]
fn only_a_design_decode_holds_a_carrier_census() {
    let design = decode(DecodeDepth::Design);
    assert!(holds_census(&design));
    assert!(crate::test_support::validate_native(design.ir()).is_empty());
    let geometry = decode(DecodeDepth::Geometry);
    assert!(!holds_census(&geometry));
    assert!(crate::test_support::validate_native(geometry.ir()).is_empty());
}
