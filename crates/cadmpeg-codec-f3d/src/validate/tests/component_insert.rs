// SPDX-License-Identifier: Apache-2.0
use crate::test_support::native_fixture::f3d_native_mut;

#[test]
fn validation_accepts_transformed_insert_frames_with_other_paired_tags() {
    use crate::records::{
        decal::DesignRecordHeader,
        feature::{
            assembly_features::{DesignComponentInsertConstruction, DesignComponentInsertMatrix},
            scope::DesignParameterScope,
        },
        identity::Located,
        sketch_placement::SketchPlacementMatrix,
    };

    let stream = "f3d:Design/BulkStream.dat";
    let scope_id = format!("{stream}:design-parameter-scope#100");
    for (frame_length, paired_tag, transform_delta) in
        [(399, "260", 50), (381, "262", 49), (395, "259", 46)]
    {
        let mut scope = DesignParameterScope::empty(
            &scope_id,
            crate::records::feature::scope::DesignFeatureKind::ComponentInsert,
            169,
        );
        scope
            .try_edit(|draft| {
                draft.byte_offset = 100;
                draft.class_tag = "451".to_owned().try_into().unwrap();
                draft.frame_length = frame_length;
                draft.reference_count_offset = 229;
                draft.reference_members = crate::records::identity::ReferenceRun::from_columns(
                    vec![167],
                    vec![234],
                    "reference_members",
                )
                .unwrap();
                draft.kind_offset = 252;
                draft.paired_class_tag = paired_tag.to_owned().try_into().unwrap();
                draft.paired_byte_offset = 100 + frame_length;
                draft.feature_ordinal = std::num::NonZeroU32::MIN;
                draft.layout_fixture_tail();
            })
            .unwrap();
        if let crate::records::feature::scope::DesignScopePayloadMut::ComponentInsert(slot) =
            scope.payload_mut()
        {
            slot.construction = Some(DesignComponentInsertConstruction {
                relation_record_index: 167,
                carrier_record_index: 166,
                occurrence_identity: Some(17),
                neutron_role: "cccccccc-dddd-eeee-ffff-000000000000".into(),
                neutron_role_offset: 10,
                occurrence_key: None,
                placement: Some(DesignComponentInsertMatrix {
                    scope: Located {
                        value: SketchPlacementMatrix::IDENTITY,
                        offset: 100 + transform_delta,
                    },
                    carrier_offset: Some(30),
                }),
            });
        }
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        {
            let mut native = f3d_native_mut(&mut ir);
            native.design_record_headers.extend([
                DesignRecordHeader {
                    id: format!("{stream}:design-record-header#167"),
                    record_index: 167,
                    class_tag: "310".to_owned().try_into().unwrap(),
                    byte_offset: 80,
                },
                DesignRecordHeader {
                    id: format!("{stream}:design-record-header#169"),
                    record_index: 169,
                    class_tag: "451".to_owned().try_into().unwrap(),
                    byte_offset: 100,
                },
            ]);
            native.design_parameter_scopes.push(scope);
        }
        let findings = crate::test_support::with_decode_context(|ctx| {
            crate::validate::validate_native(ctx, &ir).unwrap()
        });
        assert!(!findings.iter().any(|finding| {
            finding.entity.as_deref() == Some(scope_id.as_str())
                && finding.message == "Fusion Design parameter scope has an invalid paired frame"
        }));
    }
}

#[test]
fn validation_accepts_identity_insert_frame_with_any_paired_class_tag() {
    use crate::records::{
        decal::DesignRecordHeader,
        feature::{
            assembly_features::DesignComponentInsertConstruction, scope::DesignParameterScope,
        },
    };

    let stream = "f3d:Design/BulkStream.dat";
    let scope_id = format!("{stream}:design-parameter-scope#100");
    let mut scope = DesignParameterScope::empty(
        &scope_id,
        crate::records::feature::scope::DesignFeatureKind::ComponentInsert,
        169,
    );
    scope
        .try_edit(|draft| {
            draft.byte_offset = 100;
            draft.class_tag =
                crate::records::references::DesignClassTag::try_from("357".to_owned()).unwrap();
            draft.frame_length = 272;
            draft.kind_offset = 252;
            draft.reference_count_offset = 229;
            draft.reference_members = crate::records::identity::ReferenceRun::from_columns(
                vec![167],
                vec![234],
                "reference_members",
            )
            .unwrap();
            draft.paired_class_tag =
                crate::records::references::DesignClassTag::try_from("262".to_owned()).unwrap();
            draft.paired_byte_offset = 372;
            draft.feature_ordinal = std::num::NonZeroU32::new(1).expect("nonzero ordinal");
            draft.feature_ordinal_offset = 284;

            draft.previous_history_state_id_offset = None;
        })
        .unwrap();
    if let crate::records::feature::scope::DesignScopePayloadMut::ComponentInsert(slot) =
        scope.payload_mut()
    {
        slot.construction = Some(DesignComponentInsertConstruction {
            relation_record_index: 167,
            carrier_record_index: 166,
            occurrence_identity: Some(17),
            neutron_role: "cccccccc-dddd-eeee-ffff-000000000000".into(),
            occurrence_key: None,
            neutron_role_offset: 259,
            placement: None,
        });
    }

    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    {
        let mut native = f3d_native_mut(&mut ir);
        native.design_record_headers.extend([
            DesignRecordHeader {
                id: format!("{stream}:design-record-header#167"),
                record_index: 167,
                class_tag: crate::records::references::DesignClassTag::try_from("310".to_owned())
                    .unwrap(),
                byte_offset: 0,
            },
            DesignRecordHeader {
                id: format!("{stream}:design-record-header#169"),
                record_index: 169,
                class_tag: crate::records::references::DesignClassTag::try_from("357".to_owned())
                    .unwrap(),
                byte_offset: 100,
            },
        ]);
        native.design_parameter_scopes.push(scope);
    }

    let findings = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, &ir).expect("validate the native namespace")
    });
    assert!(!findings.iter().any(|finding| {
        finding.entity.as_deref() == Some(scope_id.as_str())
            && finding.message == "Fusion Design parameter scope has an invalid paired frame"
    }));

    f3d_native_mut(&mut ir)
        .xref_references
        .push(crate::records::xref::XrefReference {
            current_pose: None,
            operation_pose: None,
            contained_poses: Vec::new(),
            owned_poses: Vec::new(),
            hidden_contained: Vec::new(),
            id: "f3d:xref:reference#0".into(),
            ordinal: 0,
            occurrence_ordinal: 0,
            placement_source: Some(crate::records::xref::XrefPlacementSource {
                frame_bytes: Vec::new().into(),
                occurrence_guid: None,
                stream: stream.into(),
                carrier_record_index: 166,
                owner: None,
            }),
            from: "root.f3d".to_owned().try_into().unwrap(),
            relative_path: "part.f3d".to_owned().try_into().unwrap(),
            neutron_role: "cccccccc-dddd-eeee-ffff-000000000000"
                .to_owned()
                .try_into()
                .unwrap(),
            neutron_data: String::new(),
            transform: Some(
                cadmpeg_ir::transform::Transform::identity()
                    .rows()
                    .try_into()
                    .unwrap(),
            ),
        });
    for (carrier, rejected) in [(166, false), (168, true)] {
        f3d_native_mut(&mut ir).xref_references[0]
            .placement_source
            .as_mut()
            .unwrap()
            .carrier_record_index = carrier;
        let findings = crate::test_support::with_decode_context(|ctx| {
            crate::validate::validate_native(ctx, &ir).unwrap()
        });
        assert_eq!(
            findings.iter().any(|finding| {
                finding.entity.as_deref() == Some(scope_id.as_str())
                    && finding.message
                        == "Fusion Design parameter scope has an invalid paired frame"
            }),
            rejected
        );
    }
    f3d_native_mut(&mut ir).xref_references.clear();

    let paired_frame_rejected = |ir: &cadmpeg_ir::CadIr| {
        let findings = crate::test_support::with_decode_context(|ctx| {
            crate::validate::validate_native(ctx, ir).unwrap()
        });
        findings.iter().any(|finding| {
            finding.entity.as_deref() == Some(scope_id.as_str())
                && finding.message == "Fusion Design parameter scope has an invalid paired frame"
        })
    };
    f3d_native_mut(&mut ir).design_parameter_scopes[0].paired_class_tag =
        crate::records::references::DesignClassTag::try_from("263".to_owned()).unwrap();
    assert!(!paired_frame_rejected(&ir));
}

#[test]
fn component_insert_roles_accept_qualified_strings_within_the_utf16_bound() {
    let guid = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
    for role in [
        guid.to_owned(),
        format!("{guid}_urn:example:component"),
        "urn:example:component".to_owned(),
    ] {
        assert!(super::super::assembly::valid_component_insert_role(&role));
    }
    for role in [
        String::new(),
        "invalid".to_owned(),
        format!("urn:{}", "x".repeat(253)),
    ] {
        assert!(!super::super::assembly::valid_component_insert_role(&role));
    }
}

#[test]
fn partial_insert_validation_checks_its_matrix_location_and_relation_carrier() {
    use crate::records::feature::assembly_features::DesignComponentInsertPlacement;
    use crate::records::feature::scope::{
        DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
    };
    let scope_id = "f3d:Design/BulkStream.dat:design-parameter-scope#100";
    // The relation is record 20; a carrier cannot be the relation itself.
    for (matrix_offset, carrier_record_index, rejected) in [
        (154, None, false),
        (155, None, true),
        (154, Some(10), false),
        (154, Some(20), true),
    ] {
        let mut scope =
            DesignParameterScope::empty(scope_id, DesignFeatureKind::ComponentInsert, 30);
        scope
            .try_edit(|draft| {
                draft.byte_offset = 100;
                draft.frame_length = 404;
                draft.paired_byte_offset = 504;
                draft.reference_count_offset = 361;
                draft.reference_members = crate::records::identity::ReferenceRun::from_columns(
                    vec![20],
                    vec![366],
                    "reference_members",
                )
                .unwrap();
                draft.kind_offset = 384;
                draft.feature_ordinal_offset = 416;
            })
            .unwrap();
        if let DesignScopePayloadMut::ComponentInsert(payload) = scope.payload_mut() {
            payload.unresolved_placement = Some(DesignComponentInsertPlacement {
                occurrence_identity: 19,
                matrix: Some(crate::records::identity::Located {
                    value: crate::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
                    offset: matrix_offset,
                }),
                carrier_record_index,
            });
        }
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        {
            let mut native = f3d_native_mut(&mut ir);
            native
                .design_record_headers
                .push(crate::records::decal::DesignRecordHeader {
                    id: "f3d:Design/BulkStream.dat:design-record-header#20".to_owned(),
                    record_index: 20,
                    class_tag: "299".to_owned().try_into().unwrap(),
                    byte_offset: 80,
                });
            native
                .design_record_headers
                .push(crate::records::decal::DesignRecordHeader {
                    id: "f3d:Design/BulkStream.dat:design-record-header#30".to_owned(),
                    record_index: 30,
                    class_tag: "256".to_owned().try_into().unwrap(),
                    byte_offset: 100,
                });
            native.design_parameter_scopes.push(scope);
        }
        let findings = crate::test_support::with_decode_context(|ctx| {
            crate::validate::validate_native(ctx, &ir).unwrap()
        });
        assert_eq!(
            findings
                .iter()
                .any(|finding| finding.entity.as_deref() == Some(scope_id)
                    && finding.message
                        == "Fusion Design parameter scope has an invalid paired frame"),
            rejected
        );
    }
}

#[test]
fn validation_reads_the_typed_insert_transform_at_its_fixed_offset() {
    use crate::records::{
        decal::DesignRecordHeader,
        feature::{
            assembly_features::{DesignComponentInsertConstruction, DesignComponentInsertMatrix},
            scope::DesignParameterScope,
        },
        identity::Located,
        sketch_placement::SketchPlacementMatrix,
    };

    let stream = "f3d:Design/BulkStream.dat";
    let scope_id = format!("{stream}:design-parameter-scope#100");
    let transform = crate::layout::component_insert_typed_matrix_scope_584_prefix::TRANSFORM;
    // The 584-byte typed frame stores its transform at offset 86, whether
    // the reference count stands at +293, after the 290-byte typed prefix, or
    // at +297.
    for reference_count_at in [393_u64, 397] {
        let mut scope = DesignParameterScope::empty(
            &scope_id,
            crate::records::feature::scope::DesignFeatureKind::ComponentInsert,
            169,
        );
        scope
            .try_edit(|draft| {
                draft.byte_offset = 100;
                draft.class_tag = "451".to_owned().try_into().unwrap();
                draft.frame_length = 584;
                draft.reference_count_offset = reference_count_at;
                draft.reference_members = crate::records::identity::ReferenceRun::from_columns(
                    vec![167],
                    vec![reference_count_at + 5],
                    "reference_members",
                )
                .unwrap();
                draft.kind_offset = reference_count_at + 23;
                draft.paired_class_tag = "260".to_owned().try_into().unwrap();
                draft.paired_byte_offset = 684;
                draft.feature_ordinal = std::num::NonZeroU32::MIN;
                draft.layout_fixture_tail();
            })
            .unwrap();
        if let crate::records::feature::scope::DesignScopePayloadMut::ComponentInsert(slot) =
            scope.payload_mut()
        {
            slot.construction = Some(DesignComponentInsertConstruction {
                relation_record_index: 167,
                carrier_record_index: 166,
                occurrence_identity: Some(17),
                neutron_role: "cccccccc-dddd-eeee-ffff-000000000000".into(),
                neutron_role_offset: 10,
                occurrence_key: None,
                placement: Some(DesignComponentInsertMatrix {
                    scope: Located {
                        value: SketchPlacementMatrix::IDENTITY,
                        offset: 100 + cadmpeg_core::decode::u64_from_index(transform),
                    },
                    carrier_offset: None,
                }),
            });
        }
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        {
            let mut native = f3d_native_mut(&mut ir);
            native.design_record_headers.extend([
                DesignRecordHeader {
                    id: format!("{stream}:design-record-header#167"),
                    record_index: 167,
                    class_tag: "310".to_owned().try_into().unwrap(),
                    byte_offset: 80,
                },
                DesignRecordHeader {
                    id: format!("{stream}:design-record-header#169"),
                    record_index: 169,
                    class_tag: "451".to_owned().try_into().unwrap(),
                    byte_offset: 100,
                },
            ]);
            native.design_parameter_scopes.push(scope);
        }
        let findings = crate::test_support::with_decode_context(|ctx| {
            crate::validate::validate_native(ctx, &ir).unwrap()
        });
        assert!(
            !findings.iter().any(|finding| {
                finding.entity.as_deref() == Some(scope_id.as_str())
                    && finding.message
                        == "Fusion Design parameter scope has an invalid paired frame"
            }),
            "reference count at {reference_count_at}"
        );
    }
}
