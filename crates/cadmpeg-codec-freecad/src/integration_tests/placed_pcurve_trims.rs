// SPDX-License-Identifier: Apache-2.0
//! USD trim curves of bodies whose cylinder pcurves are placed pcurves.

use std::io::Cursor;

use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::FcstdCodec;

/// The bodies that the USD export names as written with no trim curves.
fn untrimmed_bodies(bytes: &[u8]) -> String {
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let plan = cadmpeg_codec_usd::UsdCodec
        .plan(EncodeInput::new(decoded.ir(), None).with_target(TargetRequest::Explicit("usda-1.0")))
        .unwrap();
    plan.report()
        .losses
        .iter()
        .filter(|loss| loss.code.to_string().ends_with("export.brep-untrimmed"))
        .map(|loss| loss.message.clone())
        .collect()
}

#[test]
fn a_bore_body_whose_placed_trims_join_is_trimmed() {
    let bytes = include_bytes!("../../../../corpus/freecad_fcstd/fixtures/cam/cam-1.1.4.FCStd");
    let untrimmed = untrimmed_bodies(bytes);
    assert!(!untrimmed.contains("Bores"), "{untrimmed}");
}

#[test]
fn a_body_whose_trims_do_not_join_keeps_no_placed_trim() {
    let bytes =
        include_bytes!("../../../../corpus/freecad_fcstd/fixtures/core_design_product.FCStd");
    let untrimmed = untrimmed_bodies(bytes);
    assert!(untrimmed.contains("body#Cut:"), "{untrimmed}");
}
