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
    assert_eq!(table.record, record(219));
    assert_eq!(
        (table.flags_count_offset(), table.filename_count_offset()),
        (21, 113)
    );
    let encoded = super::serialize::TextureRows(Some(&table));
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

#[test]
fn compact_mesh_matrix_accepts_negative_zero_identity() {
    let mut cells: [f64; 16] = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -0.0, 0.0, 0.0, 1.0,
    ];
    let mut frame = [0u8; 232];
    frame[41] = 0;
    for (index, value) in cells.iter().enumerate() {
        let at = 42 + index * 8;
        frame[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
    frame[170] = 1;
    for offset in [172, 183, 194, 206] {
        frame[offset] = 1;
        frame[offset + 1] = 1;
    }
    let layout = crate::records::mesh::VariableMeshBodyLayout {
        presence_offsets: [41, 170],
        reference_offsets: [171, 172, 183, 194, 206],
    };
    let identity = crate::records::mesh::DesignMeshRecordIdentity::new(
        crate::records::references::DesignClassTag::try_from("256".to_owned()).unwrap(),
        4,
        0,
        232,
    )
    .unwrap();
    let transform = crate::records::mesh::MeshAffineTransform::new(cells).unwrap();
    let placement = crate::records::mesh::DesignMeshPlacement::new_variable(
        identity.clone(),
        transform,
        false,
        String::new(),
        cadmpeg_ir::native::bytes::NativeBytes::new(frame.to_vec()),
        layout.clone(),
    )
    .unwrap();
    assert_eq!(
        <[[f64; 4]; 4]>::from(placement.transform())[3][0].to_bits(),
        (-0.0_f64).to_bits()
    );

    // A non-identity matrix paired with a compact presence byte is still rejected.
    cells[3] = 1.0;
    for (index, value) in cells.iter().enumerate() {
        let at = 42 + index * 8;
        frame[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
    let shifted = crate::records::mesh::MeshAffineTransform::new(cells).unwrap();
    assert_eq!(
        crate::records::mesh::DesignMeshPlacement::new_variable(
            identity,
            shifted,
            false,
            String::new(),
            cadmpeg_ir::native::bytes::NativeBytes::new(frame.to_vec()),
            layout,
        )
        .unwrap_err(),
        "compact matrix must use the identity reading"
    );
}

#[test]
fn flagged_mesh_collection_rejects_overflowing_entry_offset() {
    let prefix = cadmpeg_core::decode::u64_from_index(
        crate::layout::paramesh_flagged_mesh_collection_prefix::LEN,
    );
    let base_offset = u64::MAX - 11;
    let record_offset = base_offset - prefix;
    let tag = crate::records::references::DesignClassTag::try_from("256".to_owned()).unwrap();
    let record = crate::records::mesh::DesignMeshRecordIdentity::new(
        tag.clone(),
        1,
        record_offset,
        prefix + 11,
    )
    .unwrap();
    let base =
        crate::records::mesh::DesignMeshRecordIdentity::new(tag, 1, base_offset, 11).unwrap();
    let flagged = crate::records::mesh::DesignMeshFlaggedCollection {
        word: 0,
        word_offset: 0,
        entries: Vec::new(),
    };
    let error = crate::records::mesh::DesignMeshCollection::new(record, base, 1, Some(flagged))
        .unwrap_err();
    assert!(error.contains("overflow"), "unexpected error: {error}");
}
