// SPDX-License-Identifier: Apache-2.0

use super::super::{operand_groups::validate_edge_identity_operands, Ctx};
use std::collections::HashMap;

fn native() -> crate::native::F3dNative {
    use crate::records::{
        decal::DesignRecordHeader,
        feature::scope::{DesignFeatureKind, DesignParameterScope},
        references::DesignClassTag,
    };
    let mut native = super::operand_group_carrier::native_with_identity();
    native
        .design_parameter_scopes
        .push(DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
            DesignFeatureKind::Fillet,
            10,
        ));
    native.design_record_headers.push(DesignRecordHeader {
        id: "f3d:Design/BulkStream.dat:design-record-header#101".into(),
        record_index: 101,
        class_tag: DesignClassTag::try_from("297".to_owned()).unwrap(),
        byte_offset: 100,
    });
    native
}

#[test]
fn edge_identity_valid_slot_has_no_finding() {
    crate::test_support::with_decode_context(|service_ctx| {
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let native = native();
        native
            .store(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d")),
            )
            .unwrap();
        let ctx = Ctx::new(
            &ir,
            &native,
            service_ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        );
        let mut findings = Vec::new();
        let records =
            validate_edge_identity_operands(&ctx, &mut findings, &[], &HashMap::new()).unwrap();
        assert!(findings.is_empty());
        assert!(records.contains(&("f3d:Design/BulkStream.dat", 101)));
    })
}

#[test]
fn edge_identity_rechecks_stored_candidates_under_the_depth_limit() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::report::check::Check;

    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut native = native();
    native.design_edge_identity_operands[0]
        .transition_edge_candidates
        .push(7);
    native
        .store(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d")),
        )
        .unwrap();

    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_recursion_depth = 1;
    let limited = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
    let ctx = Ctx::new(
        &ir,
        &native,
        &limited,
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
    );
    let mut findings = Vec::new();
    assert!(matches!(
        validate_edge_identity_operands(&ctx, &mut findings, &[], &HashMap::new()),
        Err(CodecError::ResourceLimit(limit)) if limit.dimension == ResourceDimension::RecursionDepth
    ));
    assert!(findings.is_empty());

    policy.limits.max_recursion_depth = 2;
    let admitted = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
    let ctx = Ctx::new(
        &ir,
        &native,
        &admitted,
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
    );
    let records =
        validate_edge_identity_operands(&ctx, &mut findings, &[], &HashMap::new()).unwrap();
    assert!(records.is_empty());
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].check, Check::NativeLinks);
    assert_eq!(
        findings[0].entity.as_deref(),
        Some(native.design_edge_identity_operands[0].id.as_str())
    );
}
