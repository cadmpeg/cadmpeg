use crate::design::decode::meta::decode_types;
use crate::design::decode::operands::construction_groups::decode_construction_operand_groups;
use crate::design::decode::scopes::parameter_scope::{
    decode_parameter_scopes, ParameterScopeSources,
};
use crate::design::decode::sketch::decode_related_record_headers;
use crate::loss::F3dLossCode;
use crate::test_support::move_face::{
    MoveFaceFixture, MoveFaceFrame, GROUP_GUID, OTHER_GUID, TRANSFORM_GUID, TRANSLATION,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::selection::Picks;

struct Projection {
    scope: DesignParameterScope,
    operation: FeatureOperation,
    group_members: Option<Vec<i64>>,
    losses: Vec<cadmpeg_ir::report::loss::LossKind>,
}

fn project(fixture: &MoveFaceFixture) -> Projection {
    crate::test_support::zip_fixture::with_scan(&fixture.archive(), |scan| {
        let types = decode_types(scan).unwrap();
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut decoded = decode_parameter_scopes(
            &ctx,
            scan,
            &ParameterScopeSources {
                types: &types,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            decoded.scopes.len(),
            1,
            "table {:?}, group {:?}, role {:?}",
            fixture.references,
            fixture.group_mark,
            fixture.group_role
        );
        assert!(decoded.scopes[0]
            .reference_members()
            .values()
            .copied()
            .eq(fixture.references.iter().copied()));
        let scope = &decoded.scopes[0];
        let stream = cadmpeg_f3d_native::ids::native_stream(&scope.id).unwrap();
        let indices = scope
            .reference_members()
            .values()
            .copied()
            .chain(
                scope
                    .move_operation()
                    .map(|motion| motion.transform_record_index),
            )
            .chain(
                scope
                    .move_operation()
                    .and_then(|motion| motion.face_group.as_ref().map(|group| group.value)),
            )
            .map(|index| (stream.to_owned(), index))
            .collect::<Vec<_>>();
        let headers = decode_related_record_headers(scan, &indices).unwrap();
        let groups = decode_construction_operand_groups(
            scan,
            &mut decoded.scopes,
            &crate::design::decode::operands::face_sources::indexed_operand_headers(&headers),
            &[],
        )
        .unwrap();
        let timelines = crate::design::test_support::synthetic_feature_timelines(&decoded.scopes);
        let mut ir = cadmpeg_ir::CadIr::empty();
        {
            let native = ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d"));
            cadmpeg_f3d_native::native::set_parameter_scopes_arena(&ctx, native, &decoded.scopes)
                .unwrap();
            native
                .set_arena(&ctx, "design_construction_operand_groups", &groups)
                .unwrap();
            native
                .set_arena(&ctx, "design_feature_timelines", &timelines)
                .unwrap();
        }
        crate::design_v11::project(
            &ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &mut ir,
            cadmpeg_core::decode::DecodeDepth::Design,
            &std::collections::HashMap::new(),
            crate::design_v11::Reads::default(),
            &mut decoded.losses,
        )
        .unwrap();
        assert_eq!(ir.design.features.len(), 1);
        let scope = decoded.scopes.remove(0);
        let group_members = scope
            .move_operation()
            .and_then(|motion| motion.face_group.as_ref())
            .and_then(|marked| {
                groups
                    .iter()
                    .find(|group| group.record_index == marked.value)
            })
            .map(|group| {
                group
                    .members()
                    .iter()
                    .map(|member| i64::from(member.value))
                    .collect()
            });
        Projection {
            scope,
            operation: ir.design.features.remove(0).definition.operation,
            group_members,
            losses: crate::test_support::loss_codes(&decoded.losses),
        }
    })
}

fn assert_projected(result: &Projection, source: [[f64; 4]; 4], resolved: bool) {
    const EPS_RECONSTRUCTION: f64 = 1.0e-12;
    let FeatureOperation::MoveFaces(moved) = &result.operation else {
        panic!("expected Move Faces");
    };
    let actual = moved
        .transformation
        .resolved
        .as_ref()
        .expect("a stated motion")
        .affine_rows();
    for (row, (source, actual)) in source.into_iter().zip(actual).enumerate() {
        for (column, (source, actual)) in source.into_iter().zip(actual).enumerate() {
            let expected = source * if column == 3 { 10. } else { 1. };
            if expected == 0. {
                assert!(
                    actual.abs() <= EPS_RECONSTRUCTION,
                    "{row},{column}: {actual}"
                );
            } else {
                assert!(
                    actual != 0.
                        && (expected - actual).abs() <= EPS_RECONSTRUCTION * expected.abs(),
                    "{row},{column}: {actual} != {expected}"
                );
            }
        }
    }
    if resolved {
        let Picks::Named(picks) = &moved.faces.picks else {
            panic!("expected named faces");
        };
        let named = picks
            .as_slice()
            .iter()
            .map(|pick| match &pick.native.as_ref().unwrap().value {
                NativeNameValue::Integers(values) => values[0],
                NativeNameValue::Text(_) | NativeNameValue::Bytes(_) => {
                    panic!("expected a record")
                }
            })
            .collect::<Vec<_>>();
        assert_eq!(Some(named), result.group_members);
    }
}

#[test]
fn typed_move_face_prologue_decodes_marked_transform_and_group() {
    for marker_one in [false, true] {
        let result = project(&MoveFaceFixture {
            marker_one,
            typed: Some((TRANSFORM_GUID, GROUP_GUID)),
            ..Default::default()
        });
        assert_projected(&result, TRANSLATION, true);
        let native = result.scope.move_operation().unwrap();
        assert_eq!(native.transform_record_index, 71);
        let (transform_at, group_at) = if marker_one {
            (
                crate::layout::move_face_typed_marker_one_prologue::TRANSFORM_REFERENCE,
                crate::layout::move_face_typed_marker_one_prologue::GROUP_REFERENCE,
            )
        } else {
            (
                crate::layout::move_face_typed_marker_zero_prologue::TRANSFORM_REFERENCE,
                crate::layout::move_face_typed_marker_zero_prologue::GROUP_REFERENCE,
            )
        };
        assert_eq!(
            native.transform_reference_offset,
            Some(result.scope.byte_offset() + u64::try_from(transform_at).unwrap())
        );
        let group = native.face_group.as_ref().unwrap();
        assert_eq!(group.value, 50);
        assert_eq!(
            group.offset,
            result.scope.byte_offset() + u64::try_from(group_at + 1).unwrap()
        );
    }
}

#[test]
fn typed_move_face_prologue_requires_registered_reference_types() {
    let result = project(&MoveFaceFixture {
        typed: Some((OTHER_GUID, GROUP_GUID)),
        ..Default::default()
    });
    assert!(result.scope.move_operation().is_none());
    assert!(!matches!(result.operation, FeatureOperation::MoveFaces(_)));
    let result = project(&MoveFaceFixture {
        typed: Some((TRANSFORM_GUID, OTHER_GUID)),
        ..Default::default()
    });
    assert!(result.scope.move_operation().unwrap().face_group.is_none());
    assert_projected(&result, TRANSLATION, false);
}

#[test]
fn framed_move_face_refuses_conflicting_registration_and_actual_transform_ambiguity() {
    for registration in [(OTHER_GUID, 2), (TRANSFORM_GUID, 1)] {
        let mut fixture = MoveFaceFixture::default();
        fixture.types[1] = registration;
        let result = project(&fixture);
        assert!(result.scope.move_operation().is_none());
        assert!(result
            .losses
            .contains(&F3dLossCode::FeatureMoveFaceTypeConflict.kind()));
        assert!(!matches!(result.operation, FeatureOperation::MoveFaces(_)));
    }
    let mut distinct = MoveFaceFixture {
        frames: vec![
            MoveFaceFrame::default(),
            MoveFaceFrame {
                class: *b"258",
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    distinct.types[2] = (TRANSFORM_GUID, 2);
    assert!(project(&distinct).scope.move_operation().is_none());
    for registered in [false, true] {
        let mut fixture = MoveFaceFixture {
            frames: vec![MoveFaceFrame::default(); 2],
            ..Default::default()
        };
        if !registered {
            fixture.types.truncate(1);
        }
        let result = project(&fixture);
        assert!(result.scope.move_operation().is_none());
        assert!(!matches!(result.operation, FeatureOperation::MoveFaces(_)));
    }
}

#[test]
fn framed_move_face_reports_a_passed_over_readable_frame() {
    let mut fixture = MoveFaceFixture {
        frames: vec![
            MoveFaceFrame::default(),
            MoveFaceFrame {
                class: *b"258",
                version_3_length: true,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    fixture.types[2] = (TRANSFORM_GUID, 3);
    let result = project(&fixture);
    assert_projected(&result, TRANSLATION, true);
    assert!(result
        .losses
        .contains(&F3dLossCode::FeatureMoveTransformAssumed.kind()));
}

#[test]
fn framed_move_face_admits_a_version_3_registration_in_its_longer_frame() {
    for form in [0, 1, 2, 5] {
        let mut fixture = MoveFaceFixture {
            frames: vec![MoveFaceFrame {
                form,
                version_3_length: true,
                ..Default::default()
            }],
            ..Default::default()
        };
        fixture.types[1] = (TRANSFORM_GUID, 3);
        let result = project(&fixture);
        assert_projected(&result, TRANSLATION, true);
        for code in [
            F3dLossCode::FeatureMoveFaceTypeConflict,
            F3dLossCode::FeatureMoveFaceTypeAssumed,
            F3dLossCode::FeatureMoveTransformAssumed,
        ] {
            assert!(
                !result.losses.contains(&code.kind()),
                "form {form}: {code:?}"
            );
        }
    }
}

#[test]
fn archive_move_face_keeps_the_selected_header_when_the_table_omits_its_transform() {
    let fixture = MoveFaceFixture {
        references: vec![50, 60],
        with_timeline: true,
        frames: vec![
            MoveFaceFrame {
                class: *b"258",
                ..Default::default()
            },
            MoveFaceFrame::default(),
        ],
        ..Default::default()
    };
    let decoded = super::decode(fixture.archive());
    let native = crate::test_support::native_fixture::f3d_native(decoded.ir());
    let scope = native.design_parameter_scopes.first().unwrap();
    let motion = scope.move_operation().unwrap();
    let header = native
        .design_record_headers
        .iter()
        .find(|header| header.record_index == motion.transform_record_index)
        .unwrap();
    assert!(
        crate::design::decode::scopes::direct_face::move_operation_links_hold(scope, Some(header))
    );
    let feature = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| {
            feature
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some(scope.id.as_str())
        })
        .expect("decoded Move Face feature");
    let cadmpeg_ir::design::feature::FeatureOperation::MoveFaces(motion) =
        &feature.definition.operation
    else {
        panic!("expected design Move Faces");
    };
    assert_eq!(
        motion.transformation.resolved,
        cadmpeg_ir::transform::Transform::affine([
            [1.0, 0.0, 0.0, 2.5],
            [0.0, 1.0, 0.0, -5.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
    );
}

#[test]
fn framed_move_face_conserves_small_screw_and_tiny_nonidentity_rotation() {
    let mut screw = [
        [0., -1., 0., 0.25],
        [1., 0., 0., 0.],
        [0., 0., 1., 2.0e-14],
        [0., 0., 0., 1.],
    ];
    let (sine, cosine) = 2.0e-14_f64.sin_cos();
    let tiny = [
        [cosine, -sine, 0., 0.25],
        [sine, cosine, 0., 0.],
        [0., 0., 1., 0.],
        [0., 0., 0., 1.],
    ];
    let mut tiny_only = tiny;
    tiny_only[0][3] = 0.;
    let mut disparate = TRANSLATION;
    disparate[0][3] = 1.0e200;
    disparate[1][3] = 1.0e-200;
    for matrix in [screw, tiny, tiny_only, disparate] {
        let result = project(&MoveFaceFixture {
            frames: vec![MoveFaceFrame {
                matrix,
                ..Default::default()
            }],
            ..Default::default()
        });
        assert_projected(&result, matrix, true);
    }
    let mut identity = TRANSLATION;
    identity[0][3] = 0.;
    identity[1][3] = 0.;
    let result = project(&MoveFaceFixture {
        frames: vec![MoveFaceFrame {
            matrix: identity,
            ..Default::default()
        }],
        ..Default::default()
    });
    assert_projected(&result, identity, true);
    screw[2][3] = 0.;
    for matrix in [TRANSLATION, screw] {
        let result = project(&MoveFaceFixture {
            frames: vec![MoveFaceFrame {
                matrix,
                ..Default::default()
            }],
            ..Default::default()
        });
        assert_projected(&result, matrix, true);
    }
}

#[test]
fn move_face_native_links_validate_marked_offsets() {
    use crate::design::decode::scopes::direct_face::move_operation_links_hold;
    use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
    use cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut;

    for (marker_one, count, transform, group, header_start) in
        [(false, 127, 22, 38, 276), (true, 131, 26, 42, 280)]
    {
        let scope = project(&MoveFaceFixture {
            marker_one,
            ..Default::default()
        })
        .scope;
        assert_eq!(scope.reference_count_offset(), count);
        let motion = scope.move_operation().unwrap();
        assert_eq!(motion.transform_reference_offset, Some(transform));
        assert_eq!(motion.face_group.as_ref().unwrap().offset, group);
        let header = DesignRecordHeader {
            id: "synthetic:header:transform#71".into(),
            record_index: 71,
            class_tag: "257".to_owned().try_into().unwrap(),
            byte_offset: header_start,
        };
        assert!(move_operation_links_hold(&scope, Some(&header)));
        for (is_transform, offset) in [
            (true, 0),
            (true, if marker_one { 22 } else { 26 }),
            (false, 0),
            (false, if marker_one { 38 } else { 42 }),
        ] {
            let mut changed = scope.clone();
            let DesignScopePayloadMut::MoveFace(Some(operation)) = changed.payload_mut() else {
                panic!("MoveFace payload");
            };
            if is_transform {
                operation.transform_reference_offset = Some(offset);
            } else {
                operation.face_group.as_mut().unwrap().offset = offset;
            }
            assert!(!move_operation_links_hold(&changed, Some(&header)));
        }
    }
}
