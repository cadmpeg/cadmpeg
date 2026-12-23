// SPDX-License-Identifier: Apache-2.0
//! `F3dCodec::decode_full_native` keeps the source-backed native arenas that
//! a decode retaining the source image omits.

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::F3dCodec;

fn arena_len(result: &cadmpeg_ir::DecodeResult, arena: &str) -> usize {
    let ir = cadmpeg_core::serde_erase::json::to_value(result.ir()).expect("serialize IR");
    ir["native"]["f3d"][arena].as_array().map_or(0, Vec::len)
}

fn both(bytes: &[u8]) -> (cadmpeg_ir::DecodeResult, cadmpeg_ir::DecodeResult) {
    let options = DecodeOptions::default();
    let compact = F3dCodec
        .decode(&mut std::io::Cursor::new(bytes), &options)
        .expect("default decode");
    let full = F3dCodec
        .decode_full_native(&mut std::io::Cursor::new(bytes), &options)
        .expect("full-native decode");
    (compact, full)
}

#[test]
fn standalone_keeps_operand_groups() {
    let (compact, full) = both(include_bytes!(
        "../../../../corpus/f3d/extrude_offset_start_plus5.f3d"
    ));
    assert_eq!(arena_len(&compact, "design_construction_operand_groups"), 0);
    assert!(arena_len(&full, "design_construction_operand_groups") > 0);
    assert!(arena_len(&full, "design_feature_timelines") > 0);
    // the neutral layers do not change
    let wire = |r: &cadmpeg_ir::DecodeResult| {
        cadmpeg_core::serde_erase::json::to_value(r.ir()).expect("serialize IR")
    };
    assert_eq!(wire(&compact)["design"], wire(&full)["design"]);
    assert_eq!(wire(&compact)["model"], wire(&full)["model"]);
}

#[test]
fn archive_keeps_member_timelines() {
    let (compact, full) = both(include_bytes!("../../../../corpus/f3d/F30a.f3z"));
    assert!(
        arena_len(&full, "design_feature_timelines")
            > arena_len(&compact, "design_feature_timelines")
    );
}
