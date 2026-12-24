use super::*;

const STREAM: &str = "Design/BulkStream.dat";

fn invalid_mesh_features(graph: &SyntheticMeshGraph, omitted_scope: Option<u64>) -> Vec<String> {
    let features =
        parse_mesh_design_records(&graph.bytes, &graph.meta, STREAM, &mut no_texture_asset)
            .expect("mesh graph");
    let records = super::super::IndexedRecordOffsets::build(&graph.bytes);
    let mut scopes = Vec::new();
    for frame in typed_primary_frames(
        &graph.bytes,
        &graph.meta,
        MESH_FEATURE_SCOPE_TYPE_GUID,
        "test scope",
    )
    .unwrap()
    {
        if Some(frame.entity_id) == omitted_scope {
            continue;
        }
        let identity = super::super::record_identity(
            &graph.bytes[frame.start..frame.end],
            frame,
            "test scope",
        )
        .unwrap();
        let mut scope = super::super::parse_parameter_scope_with_type_guid(
            &graph.bytes,
            &records,
            identity.record_index(),
            identity.class_tag(),
            u64_from_index(frame.start),
            Some(MESH_FEATURE_SCOPE_TYPE_GUID),
        )
        .unwrap()
        .expect("mesh parameter scope");
        scope
            .try_edit(|draft| {
                draft.id = format!("f3d:{STREAM}:design-parameter-scope#{}", frame.start);
            })
            .unwrap();
        scopes.push(scope);
    }
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture");
    {
        let mut native = crate::test_support::native_fixture::f3d_native_mut(&mut ir);
        native.design_parameter_scopes.extend(scopes);
        native.design_mesh_features.extend(features);
    }
    crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, &ir).expect("validate the native namespace")
    })
    .into_iter()
    .filter(|finding| {
        finding.message == "Fusion Design mesh feature has an invalid frame or object graph"
    })
    .filter_map(|finding| finding.entity)
    .collect()
}

#[test]
fn validation_accepts_collection_owners_of_versions_twenty_one_and_twenty_two() {
    assert!(invalid_mesh_features(&synthetic_mesh_graph(false), None).is_empty());
    assert!(
        invalid_mesh_features(&super::owner::version_twenty_one_owner_graph(), None).is_empty()
    );
}

#[test]
fn validation_accepts_a_collection_with_two_scopes() {
    let graph = super::collection::two_scope_graph();
    assert!(invalid_mesh_features(&graph, None).is_empty());
    assert_eq!(invalid_mesh_features(&graph, Some(122)).len(), 1);
}

#[test]
fn validation_accepts_bodies_that_share_a_guid_record() {
    assert!(invalid_mesh_features(&super::collection::shared_guid_graph(), None).is_empty());
}

#[test]
fn validation_accepts_a_placed_scene_node() {
    let mut graph = synthetic_mesh_graph(false);
    let mut transform = [0.0; 16];
    for diagonal in 0..4 {
        transform[diagonal * 5] = 1.0;
    }
    super::losses::replace_frame(&mut graph, SCENE_NODE_TYPE_GUID, 107, |_| {
        placed_mesh_scene_node_record(
            266,
            107,
            105,
            106,
            transform,
            [1.0, 1.0, 1.0, 0.0, 0.0, 0.0],
        )
    });
    assert!(invalid_mesh_features(&graph, None).is_empty());
}

#[test]
fn validation_accepts_a_collection_with_an_unjoined_body() {
    let mut graph = synthetic_mesh_graph_with_body_count(false, 2);
    let second = typed_primary_frames(&graph.bytes, &graph.meta, MESH_BODY_TYPE_GUID, "test")
        .unwrap()
        .into_iter()
        .find(|frame| frame.entity_id == 117)
        .unwrap()
        .start;
    // The second body names a wrapper that no record is.
    put_reference(&mut graph.bytes, second + mesh_body::WRAPPER_REFERENCE, 140);
    let feature = super::collection::parse_mesh_graph(&graph)
        .features
        .remove(0);
    assert_eq!(feature.unjoined_bodies().len(), 1);
    assert!(invalid_mesh_features(&graph, None).is_empty());
}

#[test]
fn mesh_leftovers_are_listed_in_ascending_order() {
    use super::super::MeshLeftovers;
    let messages = |leftovers: MeshLeftovers| {
        leftovers
            .losses()
            .into_iter()
            .map(|note| {
                assert_eq!(note.code.local_code(), "mesh.record-unjoined");
                note.message
            })
            .collect::<Vec<_>>()
    };
    assert!(messages(MeshLeftovers::default()).is_empty());
    let expected = [
        "mesh body 7 is in no joined mesh collection, so the design states no mesh for it",
        "mesh body 212 is in no joined mesh collection, so the design states no mesh for it",
        "mesh body 357 is in no joined mesh collection, so the design states no mesh for it",
        "mesh entry-name records [8, 213, 358] belong to no joined mesh body and to no mesh state of their own",
        "mesh GUID records [9, 214, 359] belong to no joined mesh body and to no mesh state of their own",
        "mesh texture tables [10, 215, 360] belong to no joined mesh collection",
        "mesh wrappers [11, 216, 361] name no mesh body that names them back",
        "mesh feature scopes [12, 217, 362] list a mesh body that does not name them back",
    ];
    for order in [[357, 7, 212], [212, 357, 7], [7, 212, 357]] {
        let records = |kind: u32| order.map(|record| record + kind).to_vec();
        assert_eq!(
            messages(MeshLeftovers {
                bodies: records(0),
                entry_names: records(1),
                guids: records(2),
                texture_tables: records(3),
                wrappers: records(4),
                scopes: records(5),
            }),
            expected
        );
    }
}
