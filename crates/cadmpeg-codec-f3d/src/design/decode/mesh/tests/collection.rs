// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_core::serde_erase::json;

#[test]
fn flagged_collection_direct_owner_joins_all_imported_bodies() {
    for (count, length, offsets) in [(1, 88, vec![66]), (2, 99, vec![66, 77])] {
        let mut graph =
            synthetic_mesh_graph_with_collection(false, count, CollectionForm::Flagged(9));
        graph.bytes[21..25].copy_from_slice(&0u32.to_le_bytes());
        let features = parse_mesh_design_records(
            &graph.bytes,
            &graph.meta,
            "Synthetic/BulkStream.dat",
            &mut no_texture_asset,
        )
        .unwrap();
        let [feature] = features.as_slice() else {
            panic!("one mesh collection");
        };
        let wire = json::to_value(feature).unwrap();
        assert_eq!(wire["collection_record"]["frame_length"], length);
        assert_eq!(
            wire["collection_body_reference_offsets"],
            cadmpeg_core::json!(offsets)
        );
        assert_eq!(wire["collection_flagged_data"]["word"], 9);
        assert_eq!(
            wire["collection_flagged_data"]["entries"],
            cadmpeg_core::json!([])
        );
        assert_eq!(wire["collection_owner_reference_offset"], length - 11);
        assert_eq!(feature.bodies()[0].placement.record().record_index(), 104);
        if count == 2 {
            assert_eq!(feature.bodies()[1].placement.record().record_index(), 117);
        }
        let decoded: cadmpeg_f3d_native::records::mesh::DesignMeshFeature =
            json::from_value(wire).unwrap();
        assert_eq!(*feature, decoded);
    }
}

pub(super) fn operation_body_graph() -> SyntheticMeshGraph {
    let mut graph = synthetic_mesh_graph_with_body_count(false, 2);
    let collection_start = sole_typed_frame(&graph, MESH_COLLECTION_TYPE_GUID).start;
    graph.bytes[collection_start + mesh_collection::BODY_COUNT
        ..collection_start + mesh_collection::BODY_COUNT + 4]
        .copy_from_slice(&1u32.to_le_bytes());
    let base_count = collection_start + mesh_collection::LEN + mesh_collection_base::BODY_COUNT;
    graph.bytes[base_count..base_count + 4].copy_from_slice(&1u32.to_le_bytes());
    let second_ref = collection_start + mesh_collection::LEN + mesh_collection_base::LEN + 11;
    graph.bytes.drain(second_ref..second_ref + 11);
    for record in &mut graph.meta.records {
        if record.bulk_offset > u64_from_index(second_ref) {
            record.bulk_offset -= 11;
        }
    }
    let scope_start = sole_typed_frame(&graph, MESH_FEATURE_SCOPE_TYPE_GUID).start;
    graph.bytes[scope_start + 21..scope_start + 25].copy_from_slice(&1u32.to_le_bytes());
    graph.bytes.drain(scope_start + 36..scope_start + 47);
    for record in &mut graph.meta.records {
        if record.bulk_offset > u64_from_index(scope_start + 36) {
            record.bulk_offset -= 11;
        }
    }
    let primary = design_primary_frames(&graph.bytes, &graph.meta).unwrap();
    let frames = PrimaryRecords::new(&primary, &graph.meta)
        .typed(MESH_BODY_TYPE_GUID, "test")
        .frames;
    let body_start = frames
        .iter()
        .find(|frame| frame.entity_id == 117)
        .unwrap()
        .start;
    put_reference(
        &mut graph.bytes,
        body_start + mesh_body::FEATURE_SCOPE_REFERENCE,
        122,
    );
    graph.meta.types.push(design_type(
        super::super::MESH_CUT_SCOPE_TYPE_GUID,
        Some(super::super::MESH_CUT_SCOPE_BASE_TYPE_GUID),
        1,
        FUSION_MODULE,
        vec![122],
    ));
    graph.meta.types.push(design_type(
        super::super::MESH_OPERATION_GROUP_TYPE_GUID,
        Some(super::super::MESH_OPERATION_GROUP_BASE_TYPE_GUID),
        0,
        FUSION_MODULE,
        vec![123],
    ));
    graph.meta.types.push(design_type(
        super::super::MESH_OPERATION_MEMBER_TYPE_GUID,
        Some(super::super::MESH_OPERATION_MEMBER_BASE_TYPE_GUID),
        0,
        FUSION_MODULE,
        vec![126],
    ));
    let mut scope = mesh_scope_record(271, 264, 122, &[], 123, 112);
    let mut input_reference = Vec::new();
    push_reference(&mut input_reference, 103);
    scope.splice(25..25, input_reference);
    let mut original_kind = Vec::new();
    lp_utf16(&mut original_kind, "Base Mesh Feature");
    let mut new_kind = Vec::new();
    lp_utf16(&mut new_kind, "MeshPlaneCut");
    let kind_at = scope
        .windows(original_kind.len())
        .position(|window| window == original_kind)
        .unwrap();
    scope.splice(kind_at..kind_at + original_kind.len(), new_kind);
    push_primary_frame(&mut graph.bytes, &mut graph.meta.records, 122, scope);
    let mut group = Vec::new();
    push_indexed_header(&mut group, 272, 123);
    group.extend_from_slice(&[0; 10]);
    group.extend_from_slice(&1u32.to_le_bytes());
    push_reference(&mut group, 126);
    group.extend_from_slice(&[0; 2]);
    group.extend_from_slice(&1u32.to_le_bytes());
    push_reference(&mut group, 140);
    group.extend_from_slice(&0x0000_0008_0000_0000u64.to_le_bytes());
    group.extend_from_slice(&[0; 10]);
    group.extend_from_slice(&180u32.to_le_bytes());
    group.extend_from_slice(&0.125f64.to_le_bytes());
    group.extend_from_slice(&180u32.to_le_bytes());
    push_reference(&mut group, 125);
    group.extend_from_slice(&[1, 1, 0]);
    push_reference(&mut group, 124);
    group.push(0);
    push_reference(&mut group, 122);
    push_indexed_header(&mut group, 264, 123);
    push_primary_frame(&mut graph.bytes, &mut graph.meta.records, 123, group);
    let mut member = Vec::new();
    push_indexed_header(&mut member, 273, 126);
    member.extend_from_slice(&[0; 10]);
    push_reference(&mut member, 117);
    member.extend_from_slice(&[1, 2, 3, 4]);
    push_primary_frame(&mut graph.bytes, &mut graph.meta.records, 126, member);
    graph
}

pub(super) fn two_scope_graph() -> SyntheticMeshGraph {
    let mut graph = synthetic_mesh_graph_with_body_count(false, 2);
    let primary = design_primary_frames(&graph.bytes, &graph.meta).unwrap();
    let body_frames = PrimaryRecords::new(&primary, &graph.meta)
        .typed(MESH_BODY_TYPE_GUID, "test")
        .frames;
    let second_body_start = body_frames
        .iter()
        .find(|frame| frame.entity_id == 117)
        .unwrap()
        .start;
    put_reference(
        &mut graph.bytes,
        second_body_start + mesh_body::FEATURE_SCOPE_REFERENCE,
        122,
    );
    let scope_start = sole_typed_frame(&graph, MESH_FEATURE_SCOPE_TYPE_GUID).start;
    graph.bytes[scope_start + 21..scope_start + 25].copy_from_slice(&1u32.to_le_bytes());
    graph.bytes.drain(scope_start + 36..scope_start + 47);
    for record in &mut graph.meta.records {
        if record.bulk_offset > u64_from_index(scope_start) {
            record.bulk_offset -= 11;
        }
    }
    graph.meta.types[7] = design_type(
        MESH_FEATURE_SCOPE_TYPE_GUID,
        Some(MESH_FEATURE_SCOPE_BASE_TYPE_GUID),
        MESH_FEATURE_SCOPE_TYPE_VERSION,
        FUSION_MODULE,
        vec![109, 122],
    );
    push_primary_frame(
        &mut graph.bytes,
        &mut graph.meta.records,
        122,
        mesh_scope_record(263, 264, 122, &[117], 140, 112),
    );
    graph
}

#[test]
fn mesh_collection_joins_bodies_from_two_scopes() {
    let graph = two_scope_graph();
    let features = parse_mesh_design_records(
        &graph.bytes,
        &graph.meta,
        "Synthetic/BulkStream.dat",
        &mut no_texture_asset,
    )
    .unwrap();
    let [feature] = features.as_slice() else {
        panic!("one collection");
    };
    assert_eq!(
        feature
            .scopes()
            .map(|scope| scope.record().record_index())
            .collect::<Vec<_>>(),
        [109, 122]
    );
    assert_eq!(
        feature
            .bodies()
            .iter()
            .map(|body| (
                body.placement.record().record_index(),
                body.scope_record_index,
                body.scope_body_ordinal
            ))
            .collect::<Vec<_>>(),
        [(104, Some(109), Some(0)), (117, Some(122), Some(0))]
    );
    let wire = json::to_value(feature).unwrap();
    assert_eq!(wire["scopes"][1]["scope_record"]["record_index"], 122);
    assert_eq!(wire["bodies"][1]["scope_record_index"], 122);
    assert_eq!(wire["bodies"][1]["scope_body_ordinal"], 0);
    assert_eq!(
        json::from_value::<cadmpeg_f3d_native::records::mesh::DesignMeshFeature>(wire).unwrap(),
        *feature
    );
}

#[test]
fn distinct_guid_records_for_one_container_do_not_join() {
    let graph = synthetic_mesh_graph(false);
    let parse = |stream| {
        parse_mesh_design_records(&graph.bytes, &graph.meta, stream, &mut no_texture_asset).unwrap()
    };
    let first = parse("First/BulkStream.dat");
    let second = parse("Second/BulkStream.dat");
    let entry = first[0].bodies()[0].entry.name().to_owned();
    let uuid = first[0].bodies()[0].guid.value().to_owned();
    let resolve = |designs: &[Vec<_>]| {
        super::super::MeshBodyIndex::new(designs).resolve(designs, &entry, &uuid)
    };
    assert_eq!(resolve(std::slice::from_ref(&first)), Some(vec![(0, 0, 0)]));
    assert_eq!(resolve(&[first, second]), None);
}

fn with_received_count(mut graph: SyntheticMeshGraph, count: u32) -> SyntheticMeshGraph {
    let collection_start = sole_typed_frame(&graph, MESH_COLLECTION_TYPE_GUID).start;
    graph.bytes[collection_start + mesh_collection::BODY_COUNT
        ..collection_start + mesh_collection::BODY_COUNT + 4]
        .copy_from_slice(&count.to_le_bytes());
    graph
}

fn parse(
    graph: &SyntheticMeshGraph,
) -> Result<Vec<cadmpeg_f3d_native::records::mesh::DesignMeshFeature>, CodecError> {
    parse_mesh_design_records(
        &graph.bytes,
        &graph.meta,
        "Synthetic/BulkStream.dat",
        &mut no_texture_asset,
    )
}

#[test]
fn collection_prefix_count_records_bodies_that_the_list_no_longer_holds() {
    let graph = with_received_count(synthetic_mesh_graph_with_body_count(false, 1), 2);
    let features = parse(&graph).unwrap();
    let [feature] = features.as_slice() else {
        panic!("one mesh collection");
    };
    assert_eq!(feature.bodies().len(), 1);
    assert_eq!(feature.collection().received_count(), Some(2));
    let wire = json::to_value(feature).unwrap();
    assert_eq!(wire["collection_received_count"], 2);
    let decoded: cadmpeg_f3d_native::records::mesh::DesignMeshFeature =
        json::from_value(wire).unwrap();
    assert_eq!(*feature, decoded);
}

#[test]
fn records_of_an_earlier_mesh_state_leave_the_current_bodies_joined() {
    let mut graph = synthetic_mesh_graph_with_body_count(false, 2);
    let primary = design_primary_frames(&graph.bytes, &graph.meta).unwrap();
    let second = PrimaryRecords::new(&primary, &graph.meta)
        .typed(MESH_BODY_TYPE_GUID, "test")
        .frames
        .into_iter()
        .find(|frame| frame.entity_id == 117)
        .unwrap()
        .start;
    put_reference(
        &mut graph.bytes,
        second + mesh_body::CONTAINER_GUID_REFERENCE,
        103,
    );
    let parsed = parse_mesh_graph(&graph);
    assert_eq!(parsed.features[0].bodies().len(), 2);
    assert!(parsed.collections_joined);
    assert!(parsed.losses.is_empty());
    assert_eq!(parsed.unnamed_entries.len(), 1);
}

fn push_state_scope(
    graph: &mut SyntheticMeshGraph,
    type_guid: &str,
    scope_index: u32,
    states: &[u32],
) {
    let version = super::super::MESH_STATE_SCOPE_TYPES
        .iter()
        .find(|(listed, _)| listed.eq_ignore_ascii_case(type_guid))
        .map_or(1, |(_, versions)| versions[0]);
    push_state_scope_of_version(graph, type_guid, version, scope_index, states);
}

fn push_state_scope_of_version(
    graph: &mut SyntheticMeshGraph,
    type_guid: &str,
    version: u32,
    scope_index: u32,
    states: &[u32],
) {
    graph.meta.types.push(design_type(
        type_guid,
        Some(super::super::MESH_CUT_SCOPE_BASE_TYPE_GUID),
        version,
        FUSION_MODULE,
        vec![u64::from(scope_index)],
    ));
    let mut scope = Vec::new();
    push_indexed_header(&mut scope, 271, scope_index);
    scope.extend_from_slice(&[0; 10]);
    for state in states {
        push_reference(&mut scope, *state);
    }
    push_primary_frame(
        &mut graph.bytes,
        &mut graph.meta.records,
        scope_index,
        scope,
    );
}

fn geometry_scopes(
    feature: &cadmpeg_f3d_native::records::mesh::DesignMeshFeature,
) -> Vec<Option<u32>> {
    feature
        .bodies()
        .iter()
        .map(|body| body.geometry_scope_record_index)
        .collect()
}

fn unsettled_scopes(
    feature: &cadmpeg_f3d_native::records::mesh::DesignMeshFeature,
) -> Vec<Option<u32>> {
    feature
        .bodies()
        .iter()
        .map(|body| body.unsettled_scope_record_index)
        .collect()
}

#[test]
fn an_operation_scope_changes_the_older_bodies_to_the_first_state_that_it_names() {
    for (scope_index, states, made) in [
        (122, &[116, 103][..], [None, Some(122)]),
        (122, &[103, 116][..], [Some(122), None]),
        (122, &[116, 116][..], [None, None]),
        (122, &[116][..], [None, None]),
        (99, &[116, 103][..], [None, None]),
    ] {
        let mut graph = synthetic_mesh_graph_with_body_count(false, 2);
        push_state_scope(
            &mut graph,
            super::super::MESH_CUT_SCOPE_TYPE_GUID,
            scope_index,
            states,
        );
        let parsed = parse_mesh_graph(&graph);
        let feature = &parsed.features[0];
        assert_eq!(geometry_scopes(feature), made, "{states:?}");
        assert_eq!(unsettled_scopes(feature), [None, None], "{states:?}");
        let wire = json::to_value(feature).unwrap();
        assert_eq!(
            json::from_value::<cadmpeg_f3d_native::records::mesh::DesignMeshFeature>(wire).unwrap(),
            *feature
        );
    }
}

#[test]
fn only_a_mesh_operation_that_makes_a_state_changes_a_body() {
    let changed = |type_guid: &str| {
        let mut graph = synthetic_mesh_graph_with_body_count(false, 2);
        push_state_scope(&mut graph, type_guid, 122, &[103, 116]);
        let feature = parse_mesh_graph(&graph).features.remove(0);
        let wire = json::to_value(&feature).unwrap();
        assert_eq!(
            json::from_value::<cadmpeg_f3d_native::records::mesh::DesignMeshFeature>(wire).unwrap(),
            feature
        );
        (geometry_scopes(&feature), unsettled_scopes(&feature))
    };
    let expected =
        |made: [Option<u32>; 2], unsettled: [Option<u32>; 2]| (made.to_vec(), unsettled.to_vec());
    for (made, _) in super::super::MESH_STATE_SCOPE_TYPES {
        for spelling in [made.to_owned(), made.to_lowercase()] {
            assert_eq!(
                changed(&spelling),
                expected([Some(122), None], [None, None]),
                "{spelling}"
            );
        }
    }
    for other in [
        "CA2AE956-FD81-4EBD-A601-F93A0F335722",
        "8136D47E-3955-4682-8BD7-B353B7B45624",
        "00000000-0000-4000-8000-000000000002",
    ] {
        assert_eq!(
            changed(other),
            expected([None, None], [Some(122), Some(122)]),
            "{other}"
        );
    }
}

#[test]
fn every_kind_of_leftover_mesh_record_is_charged() {
    for (type_guid, record, message) in [
        (
            MESH_ENTRY_NAME_TYPE_GUID,
            mesh_entry_record(256, 140, 103, "ParaMeshGeometry.CCCCCCCC-7777-4888-8999-AAAAAAAAAAAA.paramesh"),
            "mesh entry-name records [140] belong to no joined mesh body and to no mesh state of their own",
        ),
        (
            MESH_GUID_TYPE_GUID,
            mesh_guid_record(257, 140, 102, "CCCCCCCC-BBBB-4CCC-8DDD-EEEEEEEEEEEE"),
            "mesh GUID records [140] belong to no joined mesh body and to no mesh state of their own",
        ),
        (
            super::super::MESH_TEXTURE_TABLE_TYPE_GUID,
            mesh_texture_table_record(261, 140, &[], &[]),
            "mesh texture tables [140] belong to no joined mesh collection",
        ),
        (
            super::super::MESH_WRAPPER_TYPE_GUID,
            mesh_wrapper_record(262, 140, 104),
            "mesh wrappers [140] name no mesh body that names them back",
        ),
        (
            MESH_FEATURE_SCOPE_TYPE_GUID,
            mesh_scope_record(263, 264, 140, &[104], 141, 112),
            "mesh feature scopes [140] list a mesh body that does not name them back",
        ),
    ] {
        let mut graph = synthetic_mesh_graph_with_body_count(false, 1);
        register(&mut graph, type_guid, 140);
        push_primary_frame(&mut graph.bytes, &mut graph.meta.records, 140, record);
        let parsed = parse_mesh_graph(&graph);
        assert_eq!(parsed.features[0].bodies().len(), 1);
        let messages = parsed
            .losses
            .iter()
            .map(|loss| (loss.code.local_code(), loss.message.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(messages, [("mesh.record-unjoined", message)]);
        assert!(parsed.unnamed_entries.is_empty());
    }
}

fn register(graph: &mut SyntheticMeshGraph, type_guid: &str, index: u64) {
    let row = graph
        .meta
        .types
        .iter_mut()
        .find(|row| row.type_guid.as_str() == type_guid)
        .unwrap();
    let mut entities = row.entities.values().copied().collect::<Vec<_>>();
    entities.push(index);
    row.entities = cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(entities);
}

#[test]
fn a_body_that_reuses_a_scene_auxiliary_costs_only_its_own_mesh() {
    let mut graph = synthetic_mesh_graph_with_body_count(false, 2);
    let primary = design_primary_frames(&graph.bytes, &graph.meta).unwrap();
    let frames = PrimaryRecords::new(&primary, &graph.meta)
        .typed(SCENE_NODE_TYPE_GUID, "mesh-scene-node")
        .frames;
    let second = frames.iter().find(|frame| frame.entity_id == 120).unwrap();
    put_reference(
        &mut graph.bytes,
        second.start + scene_node::AUXILIARY_RECORD_REFERENCE,
        106,
    );
    let parsed = parse_mesh_graph(&graph);
    let [feature] = parsed.features.as_slice() else {
        panic!("one mesh feature");
    };
    assert_eq!(
        feature
            .bodies()
            .iter()
            .map(|body| body.placement.record().record_index())
            .collect::<Vec<_>>(),
        [104]
    );
    let [unjoined] = feature.unjoined_bodies() else {
        panic!("one unjoined body");
    };
    assert_eq!(
        (unjoined.collection_ordinal, unjoined.record_index),
        (1, 117)
    );
    assert_eq!(super::super::mesh_body_count(&parsed.features), 2);
    assert_eq!(loss_codes(&parsed), ["mesh.body-unjoined"]);
    let wire = json::to_value(feature).unwrap();
    assert_eq!(
        json::from_value::<cadmpeg_f3d_native::records::mesh::DesignMeshFeature>(wire).unwrap(),
        *feature
    );
}

fn start_of(graph: &SyntheticMeshGraph, type_guid: &str, index: u64) -> usize {
    let primary = design_primary_frames(&graph.bytes, &graph.meta).unwrap();
    PrimaryRecords::new(&primary, &graph.meta)
        .typed(type_guid, "test")
        .frames
        .into_iter()
        .find(|frame| frame.entity_id == index)
        .unwrap()
        .start
}

fn joined(graph: &super::super::MeshGraph) -> Vec<u32> {
    graph.features[0]
        .bodies()
        .iter()
        .map(|body| body.placement.record().record_index())
        .collect()
}

#[test]
fn a_body_with_a_wrong_record_reference_costs_only_its_own_mesh() {
    for (at, target) in [
        (mesh_body::WRAPPER_REFERENCE, 121),
        (mesh_body::SCENE_NODE_REFERENCE, 140),
        (mesh_body::BODY_OWNER_REFERENCE, 140),
        (600 - SAME_SEGMENT_REFERENCE_BYTES, 140),
    ] {
        let mut graph = synthetic_mesh_graph_with_body_count(false, 2);
        let first = start_of(&graph, MESH_BODY_TYPE_GUID, 104);
        put_reference(&mut graph.bytes, first + at, target);
        let parsed = parse_mesh_graph(&graph);
        assert_eq!(joined(&parsed), [117], "{at}");
        assert_eq!(parsed.features[0].unjoined_bodies()[0].record_index, 104);
        assert!(loss_codes(&parsed).contains(&"mesh.body-unjoined"));
    }
}

#[test]
fn a_mesh_body_of_another_registration_costs_only_its_own_mesh() {
    let mut graph = synthetic_mesh_graph_with_body_count(false, 2);
    let row = registered_type_mut(&mut graph.meta, MESH_BODY_TYPE_GUID);
    row.entities = cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(vec![104]);
    let mut other = row.clone();
    other.entities = cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(vec![117]);
    other.module = "Other".to_owned();
    let ordinal = u32::try_from(graph.meta.types.len()).unwrap();
    graph.meta.types.push(other);
    let second = graph
        .meta
        .records
        .iter()
        .find(|record| record.entity_id == 117);
    let second = usize::try_from(second.unwrap().bulk_offset).unwrap();
    graph.bytes[second + 4..second + 7].copy_from_slice((256 + ordinal).to_string().as_bytes());
    let parsed = parse_mesh_graph(&graph);
    assert_eq!(joined(&parsed), [104]);
    assert_eq!(parsed.features[0].unjoined_bodies()[0].record_index, 117);
}

#[test]
fn a_damaged_texture_leaves_the_mesh_without_textures() {
    let mut graph = synthetic_mesh_graph(true);
    let filename = start_of(&graph, super::super::MESH_TEXTURE_FILENAME_TYPE_GUID, 113);
    graph.bytes[filename + 11] = 1;
    let parsed = parse_mesh_graph(&graph);
    assert_eq!(joined(&parsed), [104]);
    assert!(parsed.features[0].texture_table.is_none());
    assert_eq!(loss_codes(&parsed), ["mesh.texture-unresolved"]);
    let wire = json::to_value(&parsed.features[0]).unwrap();
    assert!(wire.get("texture_table_record").is_none());
    assert_eq!(
        json::from_value::<cadmpeg_f3d_native::records::mesh::DesignMeshFeature>(wire).unwrap(),
        parsed.features[0]
    );
}

#[test]
fn a_collection_owner_that_names_another_record_leaves_the_mesh_without_owner() {
    let mut graph = synthetic_mesh_graph(false);
    let owner = sole_typed_frame(&graph, COMPONENT_GUID).start;
    put_reference(
        &mut graph.bytes,
        owner + collection_owner::COLLECTION_BACKLINK,
        101,
    );
    let parsed = parse_mesh_graph(&graph);
    assert_eq!(joined(&parsed), [104]);
    assert!(parsed.features[0].collection_owner.is_none());
    assert_eq!(loss_codes(&parsed), ["mesh.record-unjoined"]);
    let wire = json::to_value(&parsed.features[0]).unwrap();
    assert_eq!(
        json::from_value::<cadmpeg_f3d_native::records::mesh::DesignMeshFeature>(wire).unwrap(),
        parsed.features[0]
    );
}

#[test]
fn a_scope_that_lists_one_body_twice_leaves_the_meshes_without_scope_position() {
    let mut graph = synthetic_mesh_graph_with_body_count(false, 2);
    let start = sole_typed_frame(&graph, MESH_FEATURE_SCOPE_TYPE_GUID).start;
    put_reference(&mut graph.bytes, start + 36, 104);
    let parsed = parse_mesh_graph(&graph);
    assert_eq!(joined(&parsed), [104, 117]);
    assert_eq!(parsed.features[0].scopes().count(), 0);
    assert_eq!(loss_codes(&parsed), ["mesh.record-unjoined"]);
}

#[test]
fn the_records_beside_an_empty_collection_are_reported() {
    let mut graph = synthetic_mesh_graph_with_body_count(false, 0);
    register(&mut graph, MESH_BODY_TYPE_GUID, 140);
    push_primary_frame(
        &mut graph.bytes,
        &mut graph.meta.records,
        140,
        mesh_body_record(258, 140, 141, 109, 142, 111, 143, 100),
    );
    let parsed = parse_mesh_graph(&graph);
    assert!(parsed.features.is_empty());
    assert!(parsed.collections_joined);
    assert!(parsed.losses.iter().any(|loss| loss
        .message
        .starts_with("mesh body 140 is in no joined mesh collection")));
}

#[test]
fn a_registration_without_its_record_costs_only_what_names_it() {
    let mut missing = synthetic_mesh_graph(true);
    register(
        &mut missing,
        super::super::MESH_TEXTURE_FILENAME_TYPE_GUID,
        140,
    );
    let parsed = parse_mesh_graph(&missing);
    assert_eq!(joined(&parsed), [104]);
    assert!(parsed.features[0].texture_table.is_some());
    assert_eq!(
        loss_codes(&parsed),
        ["mesh.texture-unresolved", "mesh.record-unjoined"]
    );

    let mut member = synthetic_mesh_graph_with_body_count(false, 2);
    member.meta.types.push(design_type(
        super::super::MESH_OPERATION_MEMBER_TYPE_GUID,
        None,
        0,
        PARAMESH_MODULE,
        vec![140],
    ));
    let parsed = parse_mesh_graph(&member);
    assert_eq!(joined(&parsed), [104, 117]);
    assert_eq!(loss_codes(&parsed), ["mesh.record-unjoined"]);
}

#[test]
fn a_texture_name_that_two_type_rows_register_costs_only_the_texture() {
    let mut graph = synthetic_mesh_graph(true);
    let row = registered_type(&graph.meta, super::super::MESH_TEXTURE_FILENAME_TYPE_GUID).clone();
    graph.meta.types.push(row);
    let parsed = parse_mesh_graph(&graph);
    assert_eq!(joined(&parsed), [104]);
    assert!(parsed.features[0].texture_table.is_none());
    assert!(loss_codes(&parsed).contains(&"mesh.texture-unresolved"));
    assert!(loss_codes(&parsed).contains(&"mesh.record-unjoined"));
}

#[test]
fn a_record_that_its_row_lists_twice_is_one_record() {
    let mut graph = synthetic_mesh_graph(true);
    let filename = super::super::MESH_TEXTURE_FILENAME_TYPE_GUID;
    let expected = loss_codes(&parse_mesh_graph(&graph))
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    register(&mut graph, filename, 113);
    let parsed = parse_mesh_graph(&graph);
    assert_eq!(joined(&parsed), [104]);
    assert!(parsed.features[0].texture_table.is_some());
    assert_eq!(loss_codes(&parsed), expected);
}

#[test]
fn a_wrapper_scope_or_texture_table_beside_an_empty_collection_is_reported() {
    for (type_guid, record) in [
        (
            super::super::MESH_WRAPPER_TYPE_GUID,
            mesh_wrapper_record(262, 140, 104),
        ),
        (
            MESH_FEATURE_SCOPE_TYPE_GUID,
            mesh_scope_record(263, 264, 140, &[104], 141, 112),
        ),
        (
            super::super::MESH_TEXTURE_TABLE_TYPE_GUID,
            mesh_texture_table_record(261, 140, &[], &[]),
        ),
    ] {
        let mut graph = synthetic_mesh_graph_with_body_count(false, 0);
        for kind in [
            MESH_ENTRY_NAME_TYPE_GUID,
            MESH_GUID_TYPE_GUID,
            MESH_BODY_TYPE_GUID,
        ] {
            assert_eq!(registered_type(&graph.meta, kind).entities.len(), 0);
        }
        register(&mut graph, type_guid, 140);
        push_primary_frame(&mut graph.bytes, &mut graph.meta.records, 140, record);
        let parsed = parse_mesh_graph(&graph);
        assert!(parsed.features.is_empty());
        assert!(parsed.collections_joined);
        assert!(
            parsed.losses.iter().any(|loss| {
                loss.code.local_code() == "mesh.record-unjoined" && loss.message.contains("[140]")
            }),
            "{type_guid}: {:?}",
            parsed.losses
        );
    }
}

pub(super) fn parse_mesh_graph(graph: &SyntheticMeshGraph) -> super::super::MeshGraph {
    crate::test_support::with_decode_context(|ctx| {
        super::super::parse_mesh_design_records_with_frames(
            ctx,
            &graph.bytes,
            &graph.meta,
            "Synthetic/BulkStream.dat",
            &super::super::IndexedRecordOffsets::build(&graph.bytes),
            &super::super::design_primary_frames(&graph.bytes, &graph.meta).unwrap(),
            &mut |_: &str| Ok(None),
        )
    })
    .expect("mesh graph")
}

fn loss_codes(graph: &super::super::MeshGraph) -> Vec<&str> {
    graph
        .losses
        .iter()
        .map(|loss| loss.code.local_code())
        .collect()
}
