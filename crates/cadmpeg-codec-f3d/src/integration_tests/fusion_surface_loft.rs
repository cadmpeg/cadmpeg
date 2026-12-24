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
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::F3dLossCode::FeatureSweepResultModeInferred.kind()));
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

/// The solid flag stores neither `0` nor `1`, so that it states no form.
#[test]
fn a_loft_without_a_stored_form_states_the_kind_of_the_body_that_it_inserts() {
    use crate::records::feature::scope::DesignScopePayload;
    use crate::test_support::native_fixture::{decode_full, f3d_native};
    use crate::test_support::zip_fixture::with_member;

    let control: &[u8] = include_bytes!("../../../../corpus/f3d/reverse_normal_loft_control.f3d");
    let loft = |bytes: &[u8]| {
        let native = f3d_native(decode_full(bytes).ir());
        let mut lofts = native
            .design_parameter_scopes
            .into_iter()
            .filter_map(|scope| {
                let DesignScopePayload::Loft(Some(loft)) = scope.payload() else {
                    return None;
                };
                Some((loft.solid_flag, scope.inserted_body_kind))
            });
        let loft = lofts.next().expect("one Loft");
        assert!(lofts.next().is_none(), "one Loft");
        loft
    };
    let (flag, inserted) = loft(control);
    let flag = flag.expect("a solid flag");
    assert_eq!((flag.value, inserted), (0, None));
    let at = usize::try_from(flag.offset).unwrap();
    let edited = with_member(
        control,
        "FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat",
        |payload| {
            let mut payload = payload.to_vec();
            assert_eq!(payload[at], 0);
            payload[at] = 2;
            payload
        },
    );
    let (flag, inserted) = loft(&edited);
    assert_eq!(flag.map(|flag| flag.value), Some(2));
    assert_eq!(inserted, Some(cadmpeg_ir::topology::BodyKind::Sheet));
}

#[test]
fn a_stored_state_needs_entity_room_only_while_the_decode_reads_it() {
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
    let required = crate::f3z::decode_input(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        root,
    )
    .expect("decode the timeline");
    let Err(CodecError::ResourceLimit(limit)) = ctx.charge_entities(u64::MAX, "measure charge")
    else {
        panic!("session use is measurable");
    };
    assert!(!required.ir.design.containers.is_empty());
    let mut policy = DecodePolicy::default();
    // The largest stored state holds fewer entities than the decode keeps.
    policy.limits.max_entities = 2 * limit.used;
    let (bounded, root) =
        DecodeContext::from_root_bytes_at(bytes, &arena, &policy, DecodeDepth::Design)
            .expect("bounded fixture root");
    let decoded = crate::f3z::decode_input(
        &bounded,
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        root,
    )
    .expect("the budget admits the timeline");
    assert_eq!(decoded.ir, required.ir);
    assert_eq!(decoded.body.losses, required.body.losses);
}
