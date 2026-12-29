// SPDX-License-Identifier: Apache-2.0

use crate::bytes::test_support::{assert_wire_preserved, assert_wire_refused};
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

#[test]
fn a_typed_operand_path_takes_no_arity_from_its_class_tags() {
    let mut wire = json::to_value(borrowed_assembly_path(true)).unwrap();
    wire["class_tag"] = cadmpeg_core::json!("386");
    wire["type_guid"] = cadmpeg_core::json!(super::TYPED_OCCURRENCE_PATH_TYPE_GUID);
    wire["occurrence_guids"] = cadmpeg_core::json!([
        "11111111-1111-4111-8111-111111111111",
        "22222222-2222-4222-8222-222222222222"
    ]);
    wire["occurrence_guid_offsets"] = cadmpeg_core::json!([400, 440]);
    let path: super::DesignAssemblyOperandPath = json::from_value(wire.clone()).unwrap();
    assert_eq!(path.occurrence_guids().len(), 2);
    wire["class_tag"] = cadmpeg_core::json!("412");
    wire["byte_offset"] = cadmpeg_core::json!(450);
    assert!(json::from_value::<super::DesignAssemblyOperandPath>(wire).is_err());
}

#[test]
fn an_untyped_operand_path_takes_no_arity_from_its_class_tags() {
    let mut wire = json::to_value(borrowed_assembly_path(true)).unwrap();
    wire["class_tag"] = cadmpeg_core::json!("413");
    let path: super::DesignAssemblyOperandPath = json::from_value(wire).unwrap();
    assert!(!path.admitted_by_type());
    assert_eq!(path.identity_guids().len(), 4);
}
