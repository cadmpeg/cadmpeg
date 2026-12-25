// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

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
