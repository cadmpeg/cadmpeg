// SPDX-License-Identifier: Apache-2.0
//! Registered native CHECK validates body-write selector and frame boundaries.

use crate::test_support::decode_prt;
use crate::test_support::native_findings;
use crate::test_support::{assert_native_link_error, set_nx_arena};
use cadmpeg_ir::codec::CodecBackend;

#[test]
fn body_write_native_check_rejects_zero_class_indices() {
    for arena in [
        "feature_operation_body_writes",
        "feature_unlabeled_operation_body_writes",
    ] {
        let id = if arena == "feature_operation_body_writes" {
            "nx:feature-history:operation-body-write#0"
        } else {
            "nx:feature-history:unlabeled-operation-body-write#0"
        };
        let mut wire = cadmpeg_core::json!({
            "id": id, "operation_record":"record", "ordinal":0,
            "body_identity":11, "group_node":1, "raw_group_node":"01",
            "group_node_source_offset":103, "endpoint_class_index":17,
            "body_image_object_index":2, "raw_body_image_object_index":"02",
            "body_image_object_index_source_offset":109, "byte_len":11, "source_offset":100
        });
        crate::test_support::with_decode_context(|ctx| {
            let mut ir = cadmpeg_ir::CadIr::empty();
            set_nx_arena(ctx, &mut ir, arena, &[&wire]);
            assert!(native_findings(ctx, &ir).is_empty());
            wire["endpoint_class_index"] = cadmpeg_core::json!(0);
            set_nx_arena(ctx, &mut ir, arena, &[&wire]);
            let findings = native_findings(ctx, &ir);
            assert_native_link_error(&findings, "endpoint_class_index must be nonzero");
        });
    }
}

#[test]
fn multiple_body_writes_form_one_checked_feature_result() {
    let payload = crate::test_support::test_om::composed_feature_history_payload(
        &[(
            &[0xff; 4],
            "BLOCK",
            vec![
                0x01, 0x02, 0x11, 0x31, 0x97, 0x75, 0x01, 0x02, 0x10, 0x41, 0xff, 0x01, 0x02, 0x12,
                0x31, 0x97, 0x75, 0x01, 0x02, 0x10, 0x42, 0xff,
            ],
        )],
        &[],
    );
    let file = crate::test_support::test_prt::prt_with_named_payloads(&[(
        "/Root/UG_PART/UG_PART",
        payload,
    )]);
    let result = decode_prt(file);
    let namespace = result.ir().native.namespace_any("nx").unwrap();
    let writes = &namespace.arenas()["feature_operation_body_writes"];
    assert_eq!(writes.len(), 2);
    let writes = writes
        .iter()
        .map(|write| cadmpeg_core::serde_erase::json::to_value(write).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(writes[0]["body_identity"], 17);
    assert_eq!(writes[1]["body_identity"], 18);
    assert_eq!(writes[0]["operation_record"], writes[1]["operation_record"]);
    let (ir, _report, fidelity) = result.into_parts();
    let validation = cadmpeg_check::validate::validate_neutral_with_source_fidelity(&ir, &fidelity)
        .expect("complete model/fidelity check");
    assert!(validation.is_ok(), "{validation:#?}");
    crate::test_support::with_decode_context(|ctx| {
        assert!(<crate::NxCodec as CodecBackend>::validate_native(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::NxCodec),
            &ir,
            Some(&fidelity)
        )
        .unwrap()
        .is_empty());
    });
}

#[test]
fn named_operation_body_writes_charge_the_entity_budget() {
    use cadmpeg_core::decode::ResourceDimension;
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    use std::io::Cursor;

    let mut writes = Vec::new();
    for id in 0x11u8..0x19 {
        writes.extend([
            0x01, 0x02, id, 0x31, 0x97, 0x75, 0x01, 0x02, 0x10, 0x41, 0xff,
        ]);
    }
    let payload = crate::test_support::test_om::composed_feature_history_payload(
        &[(&[0xff; 4], "BLOCK", writes)],
        &[],
    );
    let file = crate::test_support::test_prt::prt_with_named_payloads(&[(
        "/Root/UG_PART/UG_PART",
        payload,
    )]);
    let mut options = DecodeOptions::default();
    options.policy.limits.max_entities = 5;
    let error = crate::NxCodec
        .decode(&mut Cursor::new(file), &options)
        .expect_err("eight named body writes must exceed a 5-entity budget");
    assert!(
        matches!(
            error,
            cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::Entities
                    && limit.operation == "NX operation body write"
        ),
        "{error:?}"
    );
}
