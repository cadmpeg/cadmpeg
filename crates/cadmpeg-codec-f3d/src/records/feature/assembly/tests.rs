// SPDX-License-Identifier: Apache-2.0

use crate::test_support::{assert_wire_preserved, assert_wire_refused};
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
fn component_occurrence_keeps_a_later_identity_ordinal_and_requires_a_nonzero_one() {
    let prefix = r#"{"id":"occurrence","class_tag":"327","record_index":7,"byte_offset":0,"component_record_index":8,"component_guid":"00000001-1111-4111-8111-111111111111","component_guid_offset":48,"occurrence_guid":"00000002-1111-4111-8111-111111111111","occurrence_guid_offset":124,"occurrence_ordinal":"#;
    let matrix = r#","transform":[[1.0,0.0,0.0,2.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]],"transform_offset":209"#;
    let owner = |placed| {
        format!(
            r#","owner_entity":5,"owner_entity_offset":{}"#,
            if placed { 347 } else { 219 }
        )
    };
    for (ordinal, placed) in [
        (1, false),
        (2, false),
        (u32::MAX, false),
        (1, true),
        (2, true),
        (u32::MAX, true),
    ] {
        let suffix = if placed { matrix } else { "" };
        let wire = format!("{prefix}{ordinal}{suffix}{}}}", owner(placed));
        let occurrence: crate::records::feature::assembly_features::DesignComponentOccurrence =
            assert_wire_preserved(&wire);
        assert_eq!(occurrence.occurrence_ordinal(), ordinal);
    }
    for (ordinal, placed) in [(0, false), (0, true)] {
        let suffix = if placed { matrix } else { "" };
        let wire = format!("{prefix}{ordinal}{suffix}{}}}", owner(placed));
        assert_wire_refused::<crate::records::feature::assembly_features::DesignComponentOccurrence>(
            &wire,
            &["occurrence_ordinal"],
        );
    }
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
