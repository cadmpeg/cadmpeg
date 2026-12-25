// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

#[test]
fn mesh_record_identity_borrowed_wire_matches_owned_wire_bytes() {
    let record: super::DesignMeshRecordIdentity = serde_json::from_str(
        r#"{"class_tag":"256","record_index":1,"byte_offset":100,"frame_length":11}"#,
    )
    .unwrap();
    let owned = super::DesignMeshRecordIdentityWire::from(record.clone());
    assert_eq!(
        json::to_vec(&record).unwrap(),
        json::to_vec(&owned).unwrap()
    );
}

#[test]
fn mesh_record_identity_native_retained_limit_refuses_before_record_clone() {
    let identity: super::DesignMeshRecordIdentity = serde_json::from_str(
        r#"{"class_tag":"256","record_index":1,"byte_offset":100,"frame_length":11}"#,
    )
    .unwrap();
    crate::test_support::native_fixture::assert_nested_native_retained_limit(
        "f3d:native:mesh-record#0",
        &identity,
        "design_mesh_features",
        &super::MESH_RECORD_IDENTITY_CLONE_COUNT,
    );
}

fn mesh_feature_wire_for_borrowed(count: usize, textures: bool) -> serde_json::Value {
    let identity = cadmpeg_core::json!({
        "class_tag":"256", "record_index":104, "byte_offset":100, "frame_length":200
    });
    let body = cadmpeg_core::json!({
        "scope_record_index":104, "scope_body_ordinal":0,
        "body_words":{"form":"plain","body_word":0}, "body_words_offset":121,
        "body_record":{"class_tag":"256","record_index":104,"byte_offset":100,"frame_length":575},
        "entry_name_record":{"class_tag":"256","record_index":104,"byte_offset":100,"frame_length":62},
        "guid_record":identity,"wrapper_record":{"class_tag":"256","record_index":104,"byte_offset":100,"frame_length":40},
        "scene_state_record":{"class_tag":"256","record_index":104,"byte_offset":100,"frame_length":95},
        "scene_node_record":{"class_tag":"256","record_index":104,"byte_offset":100,"frame_length":133},
        "scene_auxiliary_record":identity,"owner_record":identity,
        "entry_name":"mesh.paramesh","entry_name_offset":136,
        "fusion_uuid":"AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE","fusion_uuid_offset":136,
        "transform":[[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]],
        "transform_offsets":[142,271],"scope_reference_offset":608,
        "wrapper_reference_offset":619,"owner_reference_offset":630,
        "guid_reference_offset":641,"scene_node_reference_offset":653,
        "collection_reference_offset":664,"wrapper_body_reference_offset":121,
        "entry_guid_reference_offset":121,"guid_entry_reference_offset":172,
        "scene_state_reference_offset":133,"scene_auxiliary_reference_offset":148
    });
    let texture_rows = if textures {
        let row = |ordinal, filename_ordinal, guid, flags_guid, filename_guid| {
            cadmpeg_core::json!({
                "ordinal":ordinal,"resource_guid":guid,"flags_guid_offset":flags_guid,
                "flags":7,"flags_offset":flags_guid + 36,
                "filename_ordinal":filename_ordinal,"filename_guid_offset":filename_guid,
                "filename_record":{"class_tag":"256","record_index":8,"byte_offset":300,"frame_length":35},
                "filename_record_reference_offset":filename_guid + 36,
                "filename":"a.png","filename_offset":325,
                "archive_entry_name":"Textures/a.png","asset":"test:model:asset#texture"
            })
        };
        cadmpeg_core::json!([
            row(1, 0, "BBBBBBBB-BBBB-4CCC-8DDD-EEEEEEEEEEEE", 173, 221),
            row(0, 1, "AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE", 129, 272)
        ])
    } else {
        cadmpeg_core::json!([])
    };
    let body_indices = [104, 104];
    let scope_offsets = [125, 136];
    let collection_offsets = [62, 73];
    let mut second_body = body.clone();
    second_body["scope_body_ordinal"] = cadmpeg_core::json!(1);
    let body_rows = [body, second_body];
    cadmpeg_core::json!({
        "id":"f3d:native:mesh-feature#0", "scopes":[{"scope_record":identity,
        "scope_base_record":{"class_tag":"256","record_index":104,"byte_offset":270,"frame_length":30}, "scope_owner_record_index":109,"scope_owner_reference_offset":289,"scope_body_count_offset":121}],
        "collection_record":{"class_tag":"256","record_index":104,"byte_offset":0,"frame_length":73 + 11 * count},
        "collection_base_record":{"class_tag":"256","record_index":104,"byte_offset":38,"frame_length":35 + 11 * count},
        "texture_table_record":{"class_tag":"256","record_index":104,"byte_offset":100,"frame_length":if textures {219} else {29}},
        "body_count_offsets":[21,58],
        "body_record_indices":&body_indices[..count],
        "scope_body_reference_offsets":&scope_offsets[..count],
        "collection_body_reference_offsets":&collection_offsets[..count],
        "texture_table_reference_offset":27,
        "collection_owner_record":{"class_tag":"256","record_index":104,"byte_offset":100,"frame_length":273},
        "collection_owner_reference_offset":62 + 11 * count,
        "collection_owner_backlink_offset":362,
        "texture_flags_count_offset":121,
        "texture_filename_count_offset":if textures {213} else {125},
        "bodies":&body_rows[..count], "textures":texture_rows
    })
}

#[test]
fn mesh_feature_borrowed_wire_matches_owned_wire_bytes() {
    for (count, textures) in [(0, false), (1, false), (2, true)] {
        let wire = mesh_feature_wire_for_borrowed(count, textures);
        let feature: super::DesignMeshFeature = json::from_value(wire).unwrap();
        let owned = super::DesignMeshFeatureWire::from(feature.clone());
        assert_eq!(
            json::to_vec(&feature).unwrap(),
            json::to_vec(&owned).unwrap()
        );
    }
}

#[test]
fn mesh_feature_native_retained_limit_refuses_before_clone() {
    let feature: super::DesignMeshFeature =
        json::from_value(mesh_feature_wire_for_borrowed(2, true)).unwrap();
    crate::test_support::native_fixture::assert_borrowed_native_retained_limit(
        &feature,
        "design_mesh_features",
        &super::MESH_FEATURE_CLONE_COUNT,
    );
}

#[test]
fn mesh_texture_table_checks_permutations_and_preserves_wire_row_order() {
    const GUID_A: &str = "AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE";
    const GUID_B: &str = "BBBBBBBB-BBBB-4CCC-8DDD-EEEEEEEEEEEE";
    let record = |length| {
        crate::records::mesh::DesignMeshRecordIdentity::new(
            crate::records::references::DesignClassTag::try_from("256".to_owned()).unwrap(),
            4,
            0,
            length,
        )
        .unwrap()
    };
    let row = |ordinal, filename_ordinal, guid, flags_guid, filename_guid| {
        cadmpeg_core::json!({
            "ordinal": ordinal, "resource_guid": guid, "flags_guid_offset": flags_guid,
            "flags": 7, "flags_offset": flags_guid + 36,
            "filename_ordinal": filename_ordinal, "filename_guid_offset": filename_guid,
            "filename_record": {"class_tag": "256", "record_index": 8, "byte_offset": 300, "frame_length": 35},
            "filename_record_reference_offset": filename_guid + 36,
            "filename": "a.png", "filename_offset": 325,
            "archive_entry_name": "Textures/a.png", "asset": "test:model:asset#texture"
        })
    };
    let rows = cadmpeg_core::json!([row(1, 0, GUID_B, 73, 121), row(0, 1, GUID_A, 29, 172)]);
    let parse = |rows: serde_json::Value| {
        crate::records::mesh::DesignMeshTextureTable::from_wire(
            record(219),
            21,
            113,
            json::from_value(rows).unwrap(),
        )
    };
    let table = parse(rows.clone()).unwrap();
    assert_eq!(
        table
            .resources_in_flags_order()
            .iter()
            .map(|resource| resource.resource_guid.as_str())
            .collect::<Vec<_>>(),
        [GUID_A, GUID_B]
    );
    let (identity, flags_count, filename_count, encoded) = table.into_wire();
    assert_eq!(identity, record(219));
    assert_eq!((flags_count, filename_count), (21, 113));
    assert_eq!(json::to_value(encoded).unwrap(), rows);
    let mut duplicate = rows.clone();
    duplicate[0]["ordinal"] = 0.into();
    duplicate[0]["flags_guid_offset"] = 29.into();
    duplicate[0]["flags_offset"] = 65.into();
    assert!(parse(duplicate).unwrap_err().contains("ordinal"));
    let mut duplicate = rows.clone();
    duplicate[0]["filename_ordinal"] = 1.into();
    duplicate[0]["filename_guid_offset"] = 172.into();
    duplicate[0]["filename_record_reference_offset"] = 208.into();
    assert!(parse(duplicate).unwrap_err().contains("filename_ordinal"));
    let mut duplicate = rows.clone();
    duplicate[0]["resource_guid"] = GUID_A.to_ascii_lowercase().into();
    assert!(parse(duplicate).unwrap_err().contains("resource_guid"));
    let mut out_of_range = rows.clone();
    out_of_range[0]["ordinal"] = 2.into();
    out_of_range[0]["flags_guid_offset"] = 117.into();
    out_of_range[0]["flags_offset"] = 153.into();
    assert!(parse(out_of_range).unwrap_err().contains("ordinal"));
    for field in [
        "flags_guid_offset",
        "flags_offset",
        "filename_guid_offset",
        "filename_record_reference_offset",
    ] {
        let mut bad = rows.clone();
        bad[0][field] = (u64::MAX - 35).into();
        assert!(parse(bad).is_err());
    }
    assert!(crate::records::mesh::DesignMeshTextureTable::from_wire(
        record(218),
        21,
        113,
        json::from_value(rows.clone()).unwrap()
    )
    .is_err());
    assert!(crate::records::mesh::DesignMeshTextureTable::from_wire(
        record(219),
        21,
        112,
        json::from_value(rows).unwrap()
    )
    .is_err());
    assert!(crate::records::mesh::DesignMeshTextureTable::new(record(29), Vec::new()).is_ok());
}
