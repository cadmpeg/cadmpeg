// SPDX-License-Identifier: Apache-2.0

#[test]
fn align_scopes_retain_typed_prefix_or_emit_exact_refusal_loss() {
    use crate::design::decode::scopes::parameter_scope::{
        decode_parameter_scopes, ParameterScopeSources,
    };
    use cadmpeg_f3d_native::records::feature::align::DesignAlignForm;
    use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    for form in [DesignAlignForm::Compact, DesignAlignForm::Extended] {
        for refusal in 0..3 {
            let refused = refusal == 1;
            let constructor_refused = refusal == 2;
            let archive =
                crate::test_support::align::align_archive(form, refused, constructor_refused);
            crate::test_support::zip_fixture::with_scan(&archive, |scan| {
                let result = decode_parameter_scopes(
                    &cadmpeg_core::decode::test_support::service_decode_context(),
                    scan,
                    &ParameterScopeSources::default(),
                )
                .unwrap();
                assert_eq!(result.scopes.len(), 1);
                assert_eq!(result.scopes[0].kind(), DesignFeatureKind::Align);
                assert_eq!(result.scopes[0].align_envelope().is_none(), refused);
                if let Some(envelope) = result.scopes[0].align_envelope() {
                    assert_eq!(envelope.construction.is_none(), constructor_refused);
                }
                let wire =
                    cadmpeg_f3d_native::native::parameter_scope_to_json_value(&result.scopes[0])
                        .unwrap();
                let back: DesignParameterScope =
                    cadmpeg_f3d_native::native::parameter_scope_from_json_value(wire.clone())
                        .unwrap();
                assert_eq!(back, result.scopes[0]);
                if !refused {
                    let mut wrong_kind = wire.clone();
                    wrong_kind["kind"] = "Move".into();
                    assert!(cadmpeg_f3d_native::native::parameter_scope_from_json_value(
                        wrong_kind
                    )
                    .is_err());
                    let mut null_construction = wire;
                    null_construction["align_envelope"]["construction"] = serde_json::Value::Null;
                    assert!(cadmpeg_f3d_native::native::parameter_scope_from_json_value(
                        null_construction
                    )
                    .is_err());
                }
                assert_eq!(result.losses.len(), 1);
                assert_eq!(
                    result.losses[0].code.to_string(),
                    if refused {
                        "f3d/feature.align-envelope-unparsed"
                    } else if constructor_refused {
                        "f3d/feature.align-construction-unparsed"
                    } else {
                        "f3d/feature.align-operands-unresolved"
                    }
                );
            });
        }
    }
}

#[test]
fn an_align_scope_reports_a_passed_over_readable_frame() {
    use crate::design::decode::scopes::parameter_scope::{
        decode_parameter_scopes, ParameterScopeSources,
    };
    use crate::test_support::move_face::{
        push_transform_frame, MoveFaceFrame, OTHER_GUID, TRANSFORM_GUID,
    };
    use cadmpeg_f3d_native::records::feature::align::DesignAlignForm;
    // Class 257 is rigid transform version 2 and class 258 another type, so
    // the frame of class 258 is passed over. The first reference of the fixture
    // is record 806.
    let types: [(&str, &str, u32, &str, &[u64]); 3] = [
        (OTHER_GUID, "", 1, "Fusion", &[]),
        (TRANSFORM_GUID, "", 2, "Fusion", &[]),
        (OTHER_GUID, "", 3, "Fusion", &[]),
    ];
    let archive = crate::test_support::align::align_archive_with(
        DesignAlignForm::Compact,
        false,
        false,
        &types,
        |bytes| {
            for class in [*b"257", *b"258"] {
                let frame = MoveFaceFrame {
                    class,
                    form: 4,
                    ..Default::default()
                };
                push_transform_frame(bytes, 806, &frame);
            }
        },
    );
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        let registered = crate::design::decode::meta::decode_types(scan).unwrap();
        let result = decode_parameter_scopes(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            scan,
            &ParameterScopeSources {
                types: &registered,
                ..Default::default()
            },
        )
        .unwrap();
        let envelope = result.scopes[0].align_envelope().expect("an envelope");
        assert!(envelope.motion.is_some(), "{:#?}", result.losses);
        let assumed = crate::loss::F3dLossCode::FeatureMoveTransformAssumed.kind();
        assert!(
            result
                .losses
                .iter()
                .any(|loss| loss.code == assumed && loss.message.contains("another readable frame")),
            "{:#?}",
            result.losses
        );
    });
}

#[test]
fn an_align_scope_does_not_count_a_partial_frame_as_readable() {
    use crate::design::decode::scopes::parameter_scope::{
        decode_parameter_scopes, ParameterScopeSources,
    };
    use crate::test_support::move_face::{
        push_transform_frame, MoveFaceFrame, OTHER_GUID, TRANSFORM_GUID,
    };
    use cadmpeg_f3d_native::records::feature::align::DesignAlignForm;
    // The second frame of record 806 leaves one reference out, which only the
    // marked frame of a move can do.
    let types: [(&str, &str, u32, &str, &[u64]); 3] = [
        (OTHER_GUID, "", 1, "Fusion", &[]),
        (TRANSFORM_GUID, "", 2, "Fusion", &[]),
        (OTHER_GUID, "", 3, "Fusion", &[]),
    ];
    let archive = crate::test_support::align::align_archive_with(
        DesignAlignForm::Compact,
        false,
        false,
        &types,
        |bytes| {
            for form in [4, 2] {
                let start = bytes.len();
                let frame = MoveFaceFrame {
                    form,
                    ..Default::default()
                };
                push_transform_frame(bytes, 806, &frame);
                if form == 2 {
                    // The first of the four marked references, after the
                    // header, the zero run, the scalar and two null bytes.
                    let at = start + 31;
                    bytes[at] = 0;
                    bytes.drain(at + 1..at + 11);
                }
            }
        },
    );
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        let registered = crate::design::decode::meta::decode_types(scan).unwrap();
        let result = decode_parameter_scopes(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            scan,
            &ParameterScopeSources {
                types: &registered,
                ..Default::default()
            },
        )
        .unwrap();
        let envelope = result.scopes[0].align_envelope().expect("an envelope");
        assert!(envelope.motion.is_some(), "{:#?}", result.losses);
        assert!(
            result
                .losses
                .iter()
                .all(|loss| !loss.message.contains("another readable frame")),
            "{:#?}",
            result.losses
        );
    });
}
