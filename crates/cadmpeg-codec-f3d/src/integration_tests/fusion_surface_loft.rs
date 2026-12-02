// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of a new-body surface Loft.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::design_facts::{bodies_after, rows, wire};
use crate::F3dCodec;

fn assert_surface_loft(bytes: &[u8]) {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation =
        cadmpeg_ir::validate_neutral(result.ir(), result.report().losses.clone()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let inferred = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::F3dLossCode::FeatureLoftSolidInferred.kind())
        .collect::<Vec<_>>();
    assert_eq!(inferred.len(), 1);
    assert!(
        inferred[0]
            .message
            .contains("the form of its result follows the kinds of its result bodies"),
        "{}",
        inferred[0].message
    );
    let ir = wire(result.ir());
    let mut lofts = rows(&ir["design"]["features"])
        .iter()
        .filter(|feature| feature["definition"]["operation"]["kind"] == "loft");
    let loft = lofts.next().expect("one Loft");
    assert!(lofts.next().is_none(), "one Loft");
    let bodies = bodies_after(&ir, loft);
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    let output = rows(&ir["geometry"]["bodies"])
        .iter()
        .find(|body| body["id"].as_str().is_some_and(|id| bodies.contains(id)))
        .expect("output body");
    assert_eq!(output["kind"], "sheet");
    let output = &loft["definition"]["operation"]["value"]["output"];
    assert_eq!(output["boolean"]["kind"], "new_body");
    assert_eq!(output["body"]["kind"], "sheet");
}

#[test]
fn a_new_body_loft_with_a_sheet_output_is_a_surface_loft() {
    assert_surface_loft(include_bytes!(
        "../../../../corpus/f3d/reverse_normal_loft_control.f3d"
    ));
    assert_surface_loft(include_bytes!(
        "../../../../corpus/f3d/reverse_normal_loft.f3d"
    ));
}

#[test]
fn the_design_timeline_fits_within_the_measured_entity_budget() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
    use cadmpeg_core::CodecError;

    let bytes = include_bytes!("../../../../corpus/f3d/reverse_normal_loft.f3d");
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes_at(
        bytes,
        &arena,
        &DecodePolicy::default(),
        DecodeDepth::Design,
    )
    .expect("fixture root");
    let required = crate::decode::decode(&ctx, root).expect("decode the timeline");
    let Err(CodecError::ResourceLimit(limit)) = ctx.charge_entities(u64::MAX, "measure charge")
    else {
        panic!("session use is measurable");
    };
    assert!(!required.ir.design.containers.is_empty());
    let mut policy = DecodePolicy::default();
    policy.limits.max_entities = limit.used;
    let (bounded, root) =
        DecodeContext::from_root_bytes_at(bytes, &arena, &policy, DecodeDepth::Design)
            .expect("bounded fixture root");
    let decoded =
        crate::decode::decode(&bounded, root).expect("the measured budget admits the timeline");
    assert_eq!(decoded.ir, required.ir);
    assert!(decoded
        .body
        .losses
        .iter()
        .any(|loss| { loss.code == crate::loss::F3dLossCode::FeatureLoftSolidInferred.kind() }));
}
