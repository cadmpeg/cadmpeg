use crate::design::decode::meta::decode_types;
use crate::design::decode::operands::construction_groups::decode_construction_operand_groups;
use crate::design::decode::scopes::parameter_scope::{
    decode_parameter_scopes, ParameterScopeSources,
};
use crate::design::decode::sketch::decode_related_record_headers;
use crate::loss::F3dLossCode;
use crate::records::feature::scope::DesignParameterScope;
use crate::test_support::move_face::{
    MoveFaceFixture, MoveFaceFrame, GROUP_GUID, OTHER_GUID, TRANSFORM_GUID, TRANSLATION,
};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::selection::Picks;

struct Projection {
    scope: DesignParameterScope,
    operation: FeatureOperation,
    /// The members of the decoded face group the motion marks.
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
        let stream = crate::ids::native_stream(&scope.id).unwrap();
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
        let groups =
            decode_construction_operand_groups(scan, &mut decoded.scopes, &headers, &[]).unwrap();
        let timelines = crate::design::test_support::synthetic_feature_timelines(&decoded.scopes);
        let mut ir = cadmpeg_ir::CadIr::empty();
        {
            let native = ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d"));
            native
                .set_arena(&ctx, "design_parameter_scopes", &decoded.scopes)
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

/// The design states the stored matrix, its translation in millimetres, as
/// the motion, and, where `resolved`, the members of the marked face group as
/// the moved faces.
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
fn framed_move_face_decodes_middle_transform_trailing_references_and_source_forms() {
    for marker_one in [false, true] {
        for form in [1, 2, 5] {
            for table in [
                &[50, 60, 71, 80, 81][..],
                &[50, 60, 80, 71, 81],
                &[71, 50, 60, 80],
            ] {
                let fixture = MoveFaceFixture {
                    marker_one,
                    references: table.to_vec(),
                    frames: vec![MoveFaceFrame {
                        form,
                        ..Default::default()
                    }],
                    ..Default::default()
                };
                let result = project(&fixture);
                assert_projected(&result, TRANSLATION, true);
                let native = result.scope.move_operation().unwrap();
                assert_eq!(u32::from(native.form), form);
                assert_eq!(native.face_group.as_ref().unwrap().value, 50);
                let group_at = if marker_one {
                    crate::layout::move_face_marker_one_prologue::GROUP_REFERENCE
                } else {
                    crate::layout::move_face_marker_zero_prologue::GROUP_REFERENCE
                };
                assert_eq!(
                    native.face_group.as_ref().unwrap().offset,
                    result.scope.byte_offset() + u64::try_from(group_at + 1).unwrap()
                );
            }
        }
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
    // A group reference of another type marks no face group.
    let result = project(&MoveFaceFixture {
        typed: Some((TRANSFORM_GUID, OTHER_GUID)),
        ..Default::default()
    });
    assert!(result.scope.move_operation().unwrap().face_group.is_none());
    assert_projected(&result, TRANSLATION, false);
}

#[test]
fn framed_move_face_retains_motion_through_inconsistent_selection_tables() {
    for marker_one in [false, true] {
        for with_metadata in [false, true] {
            for table in [
                &[][..],
                &[50],
                &[50, 60],
                &[50, 60, 71, 71],
                &[60, 50, 71],
                &[50, 71, 60],
            ] {
                let result = project(&MoveFaceFixture {
                    marker_one,
                    with_metadata,
                    references: table.to_vec(),
                    ..Default::default()
                });
                assert_projected(&result, TRANSLATION, false);
            }
        }
    }
    for fixture in [
        MoveFaceFixture {
            group_role: None,
            ..Default::default()
        },
        MoveFaceFixture {
            group_role: Some(0x0000_0004_0000_0000),
            ..Default::default()
        },
        MoveFaceFixture {
            group_mark: None,
            ..Default::default()
        },
        MoveFaceFixture {
            group_mark: Some(61),
            ..Default::default()
        },
    ] {
        assert_projected(&project(&fixture), TRANSLATION, false);
    }
}

#[test]
fn framed_move_face_missing_metadata_and_unknown_prefix_preserve_motion() {
    for with_metadata in [false, true] {
        let mut fixture = MoveFaceFixture {
            with_metadata,
            prefix: 7,
            ..Default::default()
        };
        fixture.types.truncate(1);
        let result = project(&fixture);
        assert_projected(&result, TRANSLATION, true);
        for code in [
            F3dLossCode::FeatureMoveFaceTypeAssumed,
            F3dLossCode::FeatureMoveFacePrologueAssumed,
        ] {
            assert!(result.losses.contains(&code.kind()));
        }
        let native = json::to_value(&result.scope).unwrap();
        assert_eq!(
            json::from_value::<DesignParameterScope>(native).unwrap(),
            result.scope
        );
    }
}

#[test]
fn framed_move_face_filters_candidates_before_ambiguity_and_prefers_registration() {
    let mut different = TRANSLATION;
    different[2][3] = 3.;
    for sibling in [
        MoveFaceFrame {
            class: *b"258",
            matrix: different,
            ..Default::default()
        },
        MoveFaceFrame {
            class: *b"999",
            matrix: different,
            ..Default::default()
        },
        MoveFaceFrame {
            malformed: true,
            ..Default::default()
        },
        MoveFaceFrame {
            class: *b"2x8",
            ..Default::default()
        },
    ] {
        for first in [false, true] {
            let mut frames = vec![MoveFaceFrame::default(), sibling.clone()];
            if first {
                frames.reverse();
            }
            let result = project(&MoveFaceFixture {
                frames,
                ..Default::default()
            });
            assert_projected(&result, TRANSLATION, true);
            assert!(!result
                .losses
                .contains(&F3dLossCode::FeatureMoveFaceTypeAssumed.kind()));
        }
    }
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
fn framed_move_face_keeps_a_version_3_matrix_in_a_version_2_frame_length() {
    let mut fixture = MoveFaceFixture::default();
    fixture.types[1] = (TRANSFORM_GUID, 3);
    let result = project(&fixture);
    assert_projected(&result, TRANSLATION, true);
    assert!(result
        .losses
        .contains(&F3dLossCode::FeatureMoveTransformAssumed.kind()));
    assert!(!result
        .losses
        .contains(&F3dLossCode::FeatureMoveFaceTypeConflict.kind()));
}

#[test]
fn framed_move_face_prefers_a_version_2_frame_over_a_version_3_sibling() {
    let mut different = TRANSLATION;
    different[2][3] = 3.;
    for version_3_length in [false, true] {
        for first in [false, true] {
            let mut frames = vec![
                MoveFaceFrame::default(),
                MoveFaceFrame {
                    class: *b"258",
                    matrix: different,
                    version_3_length,
                    ..Default::default()
                },
            ];
            if first {
                frames.reverse();
            }
            let mut fixture = MoveFaceFixture {
                frames,
                ..Default::default()
            };
            fixture.types[2] = (TRANSFORM_GUID, 3);
            let result = project(&fixture);
            assert_projected(&result, TRANSLATION, true);
            assert!(!result
                .losses
                .contains(&F3dLossCode::FeatureMoveTransformAssumed.kind()));
        }
    }
}

#[test]
fn framed_move_face_prefers_a_version_3_frame_that_keeps_its_frame_rules() {
    let mut different = TRANSLATION;
    different[2][3] = 3.;
    for first in [false, true] {
        let mut frames = vec![
            MoveFaceFrame {
                version_3_length: true,
                ..Default::default()
            },
            MoveFaceFrame {
                class: *b"258",
                matrix: different,
                ..Default::default()
            },
        ];
        if first {
            frames.reverse();
        }
        let mut fixture = MoveFaceFixture {
            frames,
            ..Default::default()
        };
        fixture.types[1] = (TRANSFORM_GUID, 3);
        fixture.types[2] = (TRANSFORM_GUID, 3);
        let result = project(&fixture);
        assert_projected(&result, TRANSLATION, true);
        assert!(!result
            .losses
            .contains(&F3dLossCode::FeatureMoveTransformAssumed.kind()));
    }
}

#[test]
fn framed_move_face_reports_a_version_3_frame_without_the_transform_grammar() {
    let mut fixture = MoveFaceFixture {
        frames: vec![MoveFaceFrame {
            malformed: true,
            version_3_length: true,
            ..Default::default()
        }],
        ..Default::default()
    };
    fixture.types[1] = (TRANSFORM_GUID, 3);
    let result = project(&fixture);
    assert!(result.scope.move_operation().is_none());
    assert!(result
        .losses
        .contains(&F3dLossCode::FeatureMoveFaceTypeConflict.kind()));
    assert!(!matches!(result.operation, FeatureOperation::MoveFaces(_)));
}

#[test]
fn framed_move_face_keeps_a_matrix_whose_form_word_breaks_its_frame_length() {
    for (version, form, length) in [(3, 5, 276), (2, 0, 253)] {
        let mut fixture = MoveFaceFixture {
            frames: vec![MoveFaceFrame {
                form,
                length: Some(length),
                ..Default::default()
            }],
            ..Default::default()
        };
        fixture.types[1] = (TRANSFORM_GUID, version);
        let result = project(&fixture);
        assert_projected(&result, TRANSLATION, true);
        assert!(
            result
                .losses
                .contains(&F3dLossCode::FeatureMoveTransformAssumed.kind()),
            "version {version}, form {form}, {length} bytes"
        );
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
    use crate::records::decal::DesignRecordHeader;
    use crate::records::feature::scope::DesignScopePayloadMut;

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

#[test]
fn move_face_native_links_keep_marked_motion_without_table_provenance() {
    use crate::design::decode::scopes::direct_face::move_operation_links_hold;
    use crate::records::decal::DesignRecordHeader;
    use crate::records::feature::scope::DesignScopePayloadMut;

    for (marker_one, header_start) in [(false, 243), (true, 247)] {
        let mut scope = project(&MoveFaceFixture {
            marker_one,
            references: Vec::new(),
            group_mark: None,
            group_role: None,
            ..Default::default()
        })
        .scope;
        let header = DesignRecordHeader {
            id: "synthetic:header:transform#71".into(),
            record_index: 71,
            class_tag: "257".to_owned().try_into().unwrap(),
            byte_offset: header_start,
        };
        assert!(move_operation_links_hold(&scope, Some(&header)));
        let DesignScopePayloadMut::MoveFace(Some(operation)) = scope.payload_mut() else {
            panic!("MoveFace payload");
        };
        operation.transform_reference_offset = None;
        assert!(!move_operation_links_hold(&scope, Some(&header)));
    }
}
