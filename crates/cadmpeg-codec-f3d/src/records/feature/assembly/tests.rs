// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

fn borrowed_assembly_path(with_identity: bool) -> super::DesignAssemblyOperandPath {
    let mut wire = cadmpeg_core::json!({
        "link": {
            "locator_reference_offset": 11, "locator_record_index": 10,
            "locator_class_tag": "363", "locator_byte_offset": 100,
            "locator_scope_reference_offset": 111, "wrapper_record_index": 20,
            "wrapper_reference_offset": 122, "wrapper_class_tag": "388",
            "wrapper_byte_offset": 200, "path_reference_offset": 211
        },
        "record_index": 30, "class_tag": "329", "byte_offset": 300,
        "occurrence_guids": ["11111111-1111-4111-8111-111111111111"],
        "occurrence_guid_offsets": [400]
    });
    if with_identity {
        wire["identity_guids"] = cadmpeg_core::json!([
            "11111111-1111-4111-8111-111111111111",
            "22222222-2222-4222-8222-222222222222",
            "33333333-3333-4333-8333-333333333333",
            "44444444-4444-4444-8444-444444444444"
        ]);
        wire["identity_guid_offsets"] = cadmpeg_core::json!([500, 580, 660, 740]);
    }
    json::from_value(wire).unwrap()
}

#[test]
fn assembly_operand_path_borrowed_wire_matches_owned_wire_bytes() {
    for path in [borrowed_assembly_path(false), borrowed_assembly_path(true)] {
        let owned = super::DesignAssemblyOperandPathWire::from(path.clone());
        assert_eq!(json::to_vec(&path).unwrap(), json::to_vec(&owned).unwrap());
    }
}

#[test]
fn assembly_operand_path_native_retained_limit_refuses_before_clone() {
    #[derive(serde::Serialize)]
    struct PathRecord<'a> {
        id: &'static str,
        path: &'a super::DesignAssemblyOperandPath,
    }
    let path = borrowed_assembly_path(true);
    let record = PathRecord {
        id: "f3d:native:assembly-operand-path#0",
        path: &path,
    };
    crate::test_support::native_fixture::assert_borrowed_native_retained_limit(
        &record,
        "design_parameter_scopes",
        &super::ASSEMBLY_OPERAND_PATH_CLONE_COUNT,
    );
}

#[test]
fn assembly_alignment_native_writer_refuses_retained_limit_before_record_completion() {
    use crate::records::feature::assembly::DesignAssemblyAlignment;
    use crate::records::identity::Located;

    #[derive(serde::Serialize)]
    struct Record<'a> {
        id: &'static str,
        alignment: &'a DesignAssemblyAlignment,
    }

    let alignment = DesignAssemblyAlignment::try_new(
        1.0,
        [0.0; 3],
        vec![Located {
            value: 7,
            offset: 9,
        }],
        None,
    )
    .unwrap();
    let record = Record {
        id: "f3d:design:alignment#1",
        alignment: &alignment,
    };
    cadmpeg_test_support::native_serialization::assert_native_limit(
        &record,
        cadmpeg_core::json!({
            "id": record.id,
            "alignment": {
                "angle": 1.0,
                "offset": [0.0, 0.0, 0.0],
                "owner_record_indices": [7],
                "value_offsets": [9],
            }
        }),
    );
}

fn axial_selector_for_serialization(version: bool) -> super::DesignAssemblyAxialSelectorIdentity {
    let prefix = r#"{"axis_record_index":0,"axis_class_tag":"327","axis_byte_offset":0,"axis_paired_class_tag":"327","axis_paired_byte_offset":0,"selector_record_index":0,"selector_class_tag":"327","selector_byte_offset":0,"selector_paired_class_tag":"327","selector_paired_byte_offset":0,"nested_record_index":0,"nested_record_index_offset":0,"selector_asset_id":"00000004-1111-4111-8111-111111111111","selector_asset_id_offset":0,"selector_context_id":"00000005-1111-4111-8111-111111111111","selector_context_id_offset":0,"occurrence_reference":0,"occurrence_reference_offset":0,"external_object_reference":0,"external_object_reference_offset":0,"external_segment":0,"external_segment_offset":0,"external_asset_id":"00000006-1111-4111-8111-111111111111","external_asset_id_offset":0,"external_link_name":"identity","external_link_name_offset":0"#;
    let suffix = r#","role_record_index":0,"role_class_tag":"327","role_byte_offset":0,"occurrence_role":"00000007-1111-4111-8111-111111111111","occurrence_role_offset":0}"#;
    let version_fields = if version {
        r#", "external_property_key":"aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa","external_property_key_offset":100,"external_version_urn":"urn","external_version_urn_offset":110"#
    } else {
        ""
    };
    serde_json::from_str(&format!("{prefix}{version_fields}{suffix}")).unwrap()
}

#[test]
fn assembly_axial_selector_borrowed_wire_matches_owned_wire_bytes() {
    for selector in [
        axial_selector_for_serialization(false),
        axial_selector_for_serialization(true),
    ] {
        let owned = super::DesignAssemblyAxialSelectorIdentityWire::from(selector.clone());
        assert_eq!(
            json::to_vec(&selector).unwrap(),
            json::to_vec(&owned).unwrap()
        );
    }
}

#[test]
fn assembly_axial_selector_native_retained_limit_refuses_before_clone() {
    let selector = axial_selector_for_serialization(true);
    crate::test_support::native_fixture::assert_nested_native_retained_limit(
        "f3d:native:assembly-axial-selector#0",
        &selector,
        "design_parameter_scopes",
        &super::ASSEMBLY_AXIAL_SELECTOR_CLONE_COUNT,
    );
}

#[test]
fn native_legacy_alignment_wire_rewrite_matches_the_typed_selection_walk() {
    use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
    let identity = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let selection = |record_index| {
        crate::records::feature::assembly::DesignAssemblyLegacySelection {
            record_index,
            byte_offset: 400,
            class_tag: crate::records::references::DesignClassTag::try_from("307".to_owned())
                .unwrap(),
            asset_id: "11111111-1111-4111-8111-111111111111"
                .to_owned()
                .try_into()
                .unwrap(),
            asset_id_offset: 411,
            context_id: "22222222-2222-4222-8222-222222222222"
                .to_owned()
                .try_into()
                .unwrap(),
            context_id_offset: 422,
            serialization_form:
                crate::records::topology::entity_selection::SelectionSerializationForm::Zero,
            recipe_record_index: 50,
            recipe_record_byte_offset: 500,
            recipe_id: "recipe".into(),
            recipe_kind: crate::records::recipes::ConstructionRecipeKind::Face,
            recipe_references: vec![json::from_value(cadmpeg_core::json!({
                "selector": 1, "selector_offset": 1, "token": "f3d:model:face#one", "token_offset": 2,
                "design_reference": 1, "design_reference_offset": 3,
                "candidate_faces": ["f3d:model:face#one"], "candidate_edges": ["f3d:model:edge#one"],
                "alternate_selector_faces": ["f3d:model:face#one"], "alternate_selector_edges": ["f3d:model:edge#one"]
            })).unwrap()],
            next_byte_offset: 600,
        }
    };
    let carriers = crate::records::feature::assembly::DesignAssemblyLegacyOperands::new(
        crate::records::feature::assembly::DesignAssemblyLegacyOperand {
            construction_class_tag: crate::records::references::DesignClassTag::try_from(
                "256".to_owned(),
            )
            .unwrap(),
            reference_offset: 11,
            construction: Box::new(
                crate::records::feature::work_geometry::DesignWorkPointConstruction {
                    point_record_index: 10,
                    point_record_byte_offset: 100,
                    position: crate::test_support::reals([1.0, 2.0, 3.0]),
                    position_offset: 125,
                    rule: crate::records::feature::work_geometry::DesignWorkPointRule::try_from(
                        crate::records::feature::work_geometry::DesignWorkPointRuleForm::Native {
                            reference_type: 0,
                            inputs: Vec::new(),
                        },
                    )
                    .expect("compatible WorkPoint rule"),
                    reference_type_offset: 150,
                },
            ),
            selection: selection(40),
        },
        crate::records::feature::assembly::DesignAssemblyLegacyOperand {
            construction_class_tag: crate::records::references::DesignClassTag::try_from(
                "257".to_owned(),
            )
            .unwrap(),
            reference_offset: 22,
            construction: Box::new(crate::records::feature::hole::DesignHoleConstruction {
                point_record_index: 20,
                point_record_byte_offset: 200,
                position: crate::test_support::reals([4.0, 5.0, 6.0]),
                position_offset: 225,
                direction: crate::test_support::reals([0.0, 0.0, 1.0]),
                direction_offset: 250,
                point_parameters: crate::test_support::reals([0.0, 0.0]),
                point_parameter_offsets: [275, 283],
                reference_type: 0,
                reference_type_offset: 291,
                tangent_point_data: None,
                input_records: Vec::new(),
                face_selection: None,
                plane_selection: None,
                locations: Vec::new(),
            }),
            selection: selection(41),
        },
    );
    let solved_frame = crate::records::feature::assembly::DesignAssemblySolvedFrame {
        reference_record_index: 30,
        reference_offset: 33,
        record_byte_offset: 300,
        class_tag: crate::records::references::DesignClassTag::try_from("258".to_owned()).unwrap(),
        transform: identity.try_into().unwrap(),
        transform_offset: 325,
    };

    let alignment = super::DesignAssemblyAlignment::try_new(
        0.0,
        [0.0; 3],
        Vec::new(),
        Some(super::DesignAssemblyAlignmentForm::LegacyAsBuilt421 {
            carriers,
            solved_frame,
            limits: None,
            frames_field_present: true,
        }),
    )
    .unwrap();
    let mut value = json::to_value(&alignment).unwrap();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let remap = |id: &str| {
        Ok(format!(
            "f3d:occurrence:{}",
            id.strip_prefix("f3d:model:").unwrap()
        ))
    };
    let expected = cadmpeg_ir::schema::rewrite::identities(&ctx, alignment, remap).unwrap();
    let mut identities = IdentityMap::new(remap);
    super::DesignAssemblyAlignment::rewrite_native_value(&ctx, &mut value, &mut identities)
        .unwrap();
    identities.finish().unwrap();
    assert_eq!(value, json::to_value(expected).unwrap());
    for operand in value["legacy_operand_carriers"].as_array().unwrap() {
        assert_eq!(
            operand["selection"]["recipe_references"][0]["candidate_faces"][0],
            "f3d:occurrence:face#one"
        );
        assert_eq!(
            operand["selection"]["recipe_references"][0]["token"],
            "f3d:model:face#one"
        );
    }
    drop(identities);
    ctx.finish_session().unwrap();
}

#[test]
fn root_operand_paths_refuse_continuations() {
    let path = |root, shift| {
        let mut wire = json::to_value(borrowed_assembly_path(true)).unwrap();
        wire["type_guid"] = cadmpeg_core::json!(super::TYPED_OCCURRENCE_PATH_TYPE_GUID);
        wire["byte_offset"] = cadmpeg_core::json!(300 + shift);
        wire["occurrence_guid_offsets"] = cadmpeg_core::json!([400 + shift]);
        wire["identity_guid_offsets"] =
            cadmpeg_core::json!([500 + shift, 580 + shift, 660 + shift, 740 + shift]);
        if root {
            wire["occurrence_guids"] =
                cadmpeg_core::json!(["00000000-0000-0000-0000-000000000000"]);
            wire["identity_guids"].as_array_mut().unwrap().truncate(2);
            wire["identity_guid_offsets"]
                .as_array_mut()
                .unwrap()
                .truncate(2);
        }
        let path: super::DesignAssemblyOperandPath = json::from_value(wire).unwrap();
        assert_eq!(path.is_root(), root);
        path
    };
    assert!(path(false, 0).try_append(path(false, 1000)).is_some());
    assert!(path(true, 0).try_append(path(true, 1000)).is_none());
    assert!(path(true, 0).try_append(path(false, 1000)).is_none());
    assert!(path(false, 0).try_append(path(true, 1000)).is_none());
}
