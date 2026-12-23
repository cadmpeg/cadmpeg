// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

/// A mesh feature of `scope`, with a body for each of `tessellations`.
pub(crate) fn mesh_feature_fixture(
    id: &str,
    scope: u32,
    tessellations: &[Option<&str>],
) -> crate::records::mesh::DesignMeshFeature {
    let record = |index: u32, offset: usize, length: usize| {
        cadmpeg_core::json!({
            "class_tag": "256", "record_index": index, "byte_offset": offset,
            "frame_length": length
        })
    };
    let bodies = tessellations
        .iter()
        .enumerate()
        .map(|(ordinal, tessellation)| {
            let mut body = cadmpeg_core::json!({
                "scope_record_index": scope, "scope_body_ordinal": ordinal,
                "body_words": {"form": "plain", "body_word": 0}, "body_words_offset": 121,
                "body_record": record(104, 100, 575),
                "entry_name_record": record(104, 100, 62),
                "guid_record": record(104, 100, 200),
                "wrapper_record": record(104, 100, 40),
                "scene_state_record": record(104, 100, 95),
                "scene_node_record": record(104, 100, 133),
                "scene_auxiliary_record": record(104, 100, 200),
                "owner_record": record(104, 100, 200),
                "entry_name": "mesh.paramesh", "entry_name_offset": 136,
                "fusion_uuid": "AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE",
                "fusion_uuid_offset": 136,
                "transform": [
                    [1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]
                ],
                "transform_offsets": [142, 271], "scope_reference_offset": 608,
                "wrapper_reference_offset": 619, "owner_reference_offset": 630,
                "guid_reference_offset": 641, "scene_node_reference_offset": 653,
                "collection_reference_offset": 664, "wrapper_body_reference_offset": 121,
                "entry_guid_reference_offset": 121, "guid_entry_reference_offset": 172,
                "scene_state_reference_offset": 133, "scene_auxiliary_reference_offset": 148
            });
            if let Some(tessellation) = tessellation {
                body["tessellation_id"] = cadmpeg_core::json!(tessellation);
            }
            body
        })
        .collect::<Vec<_>>();
    let count = bodies.len();
    let offsets = |start: usize| (0..count).map(|at| start + 11 * at).collect::<Vec<_>>();
    json::from_value(cadmpeg_core::json!({
        "id": id,
        "scopes": [{
            "scope_record": record(scope, 100, 200),
            "scope_base_record": record(scope, 270, 30),
            "scope_owner_record_index": 109, "scope_owner_reference_offset": 289,
            "scope_body_count_offset": 121
        }],
        "collection_record": record(104, 0, 73 + 11 * count),
        "collection_base_record": record(104, 38, 35 + 11 * count),
        "texture_table_record": record(104, 100, 29),
        "body_count_offsets": [21, 58],
        "body_record_indices": vec![104; count],
        "scope_body_reference_offsets": offsets(125),
        "collection_body_reference_offsets": offsets(62),
        "texture_table_reference_offset": 27,
        "collection_owner_record": record(104, 100, 273),
        "collection_owner_reference_offset": 62 + 11 * count,
        "collection_owner_backlink_offset": 362,
        "texture_flags_count_offset": 121, "texture_filename_count_offset": 125,
        "bodies": bodies, "textures": []
    }))
    .expect("mesh feature")
}

/// A mesh operation reference field: the marker, the target and six zero bytes.
pub(crate) fn reference(target: u32) -> [u8; 11] {
    let mut bytes = [0; 11];
    bytes[0] = 1;
    bytes[1..5].copy_from_slice(&target.to_le_bytes());
    bytes
}
