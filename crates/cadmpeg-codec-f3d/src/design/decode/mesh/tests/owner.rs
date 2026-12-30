use super::*;
use cadmpeg_core::serde_erase::json;

#[test]
fn named_collection_owner_rejects_ambiguous_entries() {
    let graph = synthetic_mesh_graph(false);
    let design_type = registered_type(&graph.meta, COMPONENT_GUID);
    let mut bytes = identity_record(268, 110);
    bytes.extend_from_slice(&[0; 10]);
    for target in [100, 101] {
        lp_utf16(&mut bytes, "netfabb.mesh_body");
        push_reference(&mut bytes, target);
    }
    let frame = TypedPrimaryFrame {
        entity_id: 110,
        start: 0,
        end: bytes.len(),
        design_type,
    };
    assert!(parse_mesh_collection_owner_record(&bytes, frame).is_err());
}

#[test]
fn named_collection_owner_keeps_its_frame() {
    for version in [15, 17, 19, 20, 21, 22, 23] {
        let mut graph = synthetic_mesh_graph(false);
        registered_type_mut(&mut graph.meta, COMPONENT_GUID).version = version;
        let frame = sole_typed_frame(&graph, COMPONENT_GUID);
        let start = frame.start;
        let old_end = frame.end;
        let mut owner = Vec::new();
        push_indexed_header(&mut owner, 268, 110);
        owner.extend_from_slice(&[0; 10]);
        owner.extend_from_slice(&2_u32.to_le_bytes());
        lp_utf16(&mut owner, "arrangementsContainer");
        push_reference(&mut owner, 111);
        lp_utf16(&mut owner, "netfabb.mesh_body");
        push_reference(&mut owner, 100);
        owner.extend_from_slice(&[0; 16]);
        let expected = owner.clone();
        let delta = i64::try_from(owner.len()).unwrap() - i64::try_from(old_end - start).unwrap();
        graph.bytes.splice(start..old_end, owner);
        for record in &mut graph.meta.records {
            if record.bulk_offset > u64_from_index(start) {
                record.bulk_offset = record.bulk_offset.checked_add_signed(delta).unwrap();
            }
        }
        let features = parse_mesh_design_records(
            &graph.bytes,
            &graph.meta,
            "Synthetic/BulkStream.dat",
            &mut no_texture_asset,
        )
        .unwrap();
        let [feature] = features.as_slice() else {
            panic!("one feature")
        };
        let wire = json::to_value(feature).unwrap();
        let decoded: cadmpeg_f3d_native::records::mesh::DesignMeshFeature =
            json::from_value(wire).unwrap();
        assert_eq!(
            decoded
                .collection_owner
                .as_ref()
                .unwrap()
                .native_frame()
                .unwrap()
                .as_ref(),
            expected.as_slice()
        );
        assert_eq!(decoded, *feature);
        let losses: Vec<_> = super::super::mesh_feature_losses(&features)
            .into_iter()
            .filter(|loss| loss.code.local_code() == "mesh.owner-bytes-uninterpreted")
            .collect();
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code.local_code(),
            "mesh.owner-bytes-uninterpreted"
        );
    }
}

pub(super) fn version_twenty_one_owner_graph() -> SyntheticMeshGraph {
    let mut graph = synthetic_mesh_graph(false);
    registered_type_mut(&mut graph.meta, COMPONENT_GUID).version = 21;
    let start = sole_typed_frame(&graph, COMPONENT_GUID).start;
    let name = [3, 0, 0, 0, b'1', 0, b'_', 0, b'3', 0];
    graph.splice(start + 25..start + 25, name);
    graph
}

#[test]
fn mesh_graph_joins_a_version_twenty_one_collection_owner() {
    let graph = version_twenty_one_owner_graph();
    let start = sole_typed_frame(&graph, COMPONENT_GUID).start;
    let features = parse_mesh_design_records(
        &graph.bytes,
        &graph.meta,
        "Synthetic/BulkStream.dat",
        &mut no_texture_asset,
    )
    .expect("mesh graph with a version-21 owner");
    let [feature] = features.as_slice() else {
        panic!("one mesh feature");
    };
    let wire = json::to_value(feature).unwrap();
    assert_eq!(wire["collection_owner_name_count"], 3);
    assert_eq!(wire["collection_owner_backlink_offset"], start + 272);
    let decoded: cadmpeg_f3d_native::records::mesh::DesignMeshFeature =
        json::from_value(wire).unwrap();
    assert_eq!(decoded, *feature);
}
