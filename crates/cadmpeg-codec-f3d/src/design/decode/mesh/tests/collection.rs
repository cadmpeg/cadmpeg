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
        let decoded: crate::records::mesh::DesignMeshFeature = json::from_value(wire).unwrap();
        assert_eq!(*feature, decoded);
    }
}

#[test]
fn flagged_collection_direct_owner_requires_a_complete_terminal_reference() {
    let mut graph = synthetic_mesh_graph_with_collection(false, 1, CollectionForm::Flagged(9));
    graph.bytes[21..25].copy_from_slice(&0u32.to_le_bytes());
    {
        let mut frame = sole_typed_frame(&graph, MESH_COLLECTION_TYPE_GUID);
        frame.end -= 1;
        assert!(
            super::super::parse_mesh_collection_record(&graph.bytes, &graph.meta, frame).is_err()
        );
    }
    graph.bytes[77] = 0;
    let frame = sole_typed_frame(&graph, MESH_COLLECTION_TYPE_GUID);
    assert!(super::super::parse_mesh_collection_record(&graph.bytes, &graph.meta, frame).is_err());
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
    let frames =
        typed_primary_frames(&graph.bytes, &graph.meta, MESH_BODY_TYPE_GUID, "test").unwrap();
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

#[test]
fn mesh_operation_member_links_an_unlisted_body() {
    let graph = operation_body_graph();
    let features = parse_mesh_design_records(
        &graph.bytes,
        &graph.meta,
        "Synthetic/BulkStream.dat",
        &mut no_texture_asset,
    )
    .unwrap();
    let [operation] = features[0].operation_bodies.as_slice() else {
        panic!("one operation body");
    };
    assert_eq!(
        (
            operation.scope.record.record_index(),
            operation.group.record.record_index(),
            operation.member.record.record_index()
        ),
        (122, 123, 126)
    );
    assert_eq!(operation.body.placement.record().record_index(), 117);
    assert_eq!(operation.body.scope_body_ordinal, None);
    let [input] = operation.inputs.as_slice() else {
        panic!("one operation input");
    };
    assert_eq!(input.guid.record.record_index(), 103);
    assert_eq!(input.entry.record.record_index(), 102);
    let wire = json::to_value(&features[0]).unwrap();
    assert_eq!(
        wire["operation_bodies"][0]["member"]["record"]["record_index"],
        126
    );
    assert_eq!(
        wire["operation_bodies"][0]["inputs"][0]["guid"]["record"]["record_index"],
        103
    );
    assert_eq!(
        wire["operation_bodies"][0]["inputs"][0]["entry"]["record"]["record_index"],
        102
    );
    assert_eq!(
        json::from_value::<crate::records::mesh::DesignMeshFeature>(wire).unwrap(),
        features[0]
    );
}

pub(super) fn shared_guid_graph() -> SyntheticMeshGraph {
    let mut graph = synthetic_mesh_graph_with_body_count(false, 2);
    let frames =
        typed_primary_frames(&graph.bytes, &graph.meta, MESH_BODY_TYPE_GUID, "test").unwrap();
    let second = frames
        .iter()
        .find(|frame| frame.entity_id == 117)
        .unwrap()
        .start;
    put_reference(
        &mut graph.bytes,
        second + mesh_body::CONTAINER_GUID_REFERENCE,
        103,
    );
    let mut removed = Vec::new();
    for guid in [MESH_ENTRY_NAME_TYPE_GUID, MESH_GUID_TYPE_GUID] {
        removed.extend(
            typed_primary_frames(&graph.bytes, &graph.meta, guid, "test")
                .unwrap()
                .into_iter()
                .filter(|frame| frame.entity_id == 115 || frame.entity_id == 116)
                .map(|frame| (frame.entity_id, frame.start, frame.end)),
        );
    }
    removed.sort_unstable_by_key(|(_, start, _)| std::cmp::Reverse(*start));
    for (entity, start, end) in removed {
        graph.bytes.drain(start..end);
        graph
            .meta
            .records
            .retain(|record| record.entity_id != entity);
        for record in &mut graph.meta.records {
            if record.bulk_offset > u64_from_index(start) {
                record.bulk_offset -= u64_from_index(end - start);
            }
        }
    }
    graph.meta.types[0] = design_type(
        MESH_ENTRY_NAME_TYPE_GUID,
        Some(MESH_ENTRY_NAME_BASE_TYPE_GUID),
        MESH_ENTRY_NAME_TYPE_VERSION,
        PARAMESH_MODULE,
        vec![102],
    );
    graph.meta.types[1] = design_type(
        MESH_GUID_TYPE_GUID,
        Some(MESH_GUID_BASE_TYPE_GUID),
        MESH_GUID_TYPE_VERSION,
        PARAMESH_MODULE,
        vec![103],
    );
    graph
}

#[test]
fn mesh_bodies_can_share_a_guid_and_container() {
    let graph = shared_guid_graph();
    let features = parse_mesh_design_records(
        &graph.bytes,
        &graph.meta,
        "Synthetic/BulkStream.dat",
        &mut no_texture_asset,
    )
    .unwrap();
    assert_eq!(
        features[0]
            .bodies()
            .iter()
            .map(|body| body.guid.record().record_index())
            .collect::<Vec<_>>(),
        [103, 103]
    );
    assert_eq!(
        resolve_mesh_bodies(
            &[features],
            "ParaMeshGeometry.11111111-2222-4333-8444-555555555555.paramesh",
            "AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE"
        ),
        Some(vec![(0, 0, 0), (0, 0, 1)])
    );
}

pub(super) fn two_scope_graph() -> SyntheticMeshGraph {
    let mut graph = synthetic_mesh_graph_with_body_count(false, 2);
    let body_frames =
        typed_primary_frames(&graph.bytes, &graph.meta, MESH_BODY_TYPE_GUID, "test").unwrap();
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
        json::from_value::<crate::records::mesh::DesignMeshFeature>(wire).unwrap(),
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
    assert_eq!(
        resolve_mesh_bodies(std::slice::from_ref(&first), &entry, &uuid),
        Some(vec![(0, 0, 0)])
    );
    assert_eq!(resolve_mesh_bodies(&[first, second], &entry, &uuid), None);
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
) -> Result<Vec<crate::records::mesh::DesignMeshFeature>, CodecError> {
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
    let decoded: crate::records::mesh::DesignMeshFeature = json::from_value(wire).unwrap();
    assert_eq!(*feature, decoded);
}

#[test]
fn collection_prefix_count_equal_to_the_list_records_nothing() {
    let graph = synthetic_mesh_graph_with_body_count(false, 1);
    let features = parse(&graph).unwrap();
    assert_eq!(features[0].collection().received_count(), None);
    assert!(json::to_value(&features[0])
        .unwrap()
        .get("collection_received_count")
        .is_none());
}

#[test]
fn collection_with_an_empty_list_and_a_received_body_is_an_empty_registry() {
    let graph = with_received_count(
        synthetic_mesh_graph_with_collection(false, 0, CollectionForm::Plain),
        1,
    );
    assert!(parse(&graph).unwrap().is_empty());
}

#[test]
fn collection_prefix_count_below_the_list_is_rejected() {
    let graph = with_received_count(synthetic_mesh_graph_with_body_count(false, 2), 1);
    assert!(parse(&graph).is_err());
}

#[test]
fn mesh_inventory_counts_collection_members_without_container_geometry() {
    for count in [1, 2] {
        let graph = synthetic_mesh_graph_with_collection(false, count, CollectionForm::Flagged(9));
        let features = parse_mesh_design_records(
            &graph.bytes,
            &graph.meta,
            "Synthetic/BulkStream.dat",
            &mut no_texture_asset,
        )
        .unwrap();
        assert_eq!(super::super::mesh_body_count(&features), count);
        assert!(features
            .iter()
            .flat_map(crate::records::mesh::DesignMeshFeature::bodies)
            .all(|body| body.tessellation_id.is_none()));
    }
}

/// A mesh operation keeps the GUID and entry-name records of the state before
/// it, which no mesh body names.
#[test]
fn records_of_an_earlier_mesh_state_leave_the_current_bodies_joined() {
    let mut graph = synthetic_mesh_graph_with_body_count(false, 2);
    let second = typed_primary_frames(&graph.bytes, &graph.meta, MESH_BODY_TYPE_GUID, "test")
        .unwrap()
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

/// A body that a mesh operation makes names the scope of the operation, and no
/// `Base Mesh Feature` scope lists it.
#[test]
fn a_listed_body_of_an_operation_scope_has_no_scope_ordinal() {
    let mut graph = synthetic_mesh_graph_with_body_count(false, 1);
    let body = sole_typed_frame(&graph, MESH_BODY_TYPE_GUID).start;
    put_reference(
        &mut graph.bytes,
        body + mesh_body::FEATURE_SCOPE_REFERENCE,
        122,
    );
    let parsed = parse_mesh_graph(&graph);
    let [feature] = parsed.features.as_slice() else {
        panic!("one mesh feature");
    };
    let [body] = feature.bodies() else {
        panic!("one body");
    };
    assert_eq!(body.scope_record_index, Some(122));
    assert_eq!(body.scope_body_ordinal, None);
    assert_eq!(feature.scopes().count(), 0);
    let wire = json::to_value(feature).unwrap();
    assert_eq!(
        json::from_value::<crate::records::mesh::DesignMeshFeature>(wire).unwrap(),
        *feature
    );
}

/// Append a scope of type `type_guid` that names the GUID records `states`.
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

fn geometry_scopes(feature: &crate::records::mesh::DesignMeshFeature) -> Vec<Option<u32>> {
    feature
        .bodies()
        .iter()
        .map(|body| body.geometry_scope_record_index)
        .collect()
}

fn unsettled_scopes(feature: &crate::records::mesh::DesignMeshFeature) -> Vec<Option<u32>> {
    feature
        .bodies()
        .iter()
        .map(|body| body.unsettled_scope_record_index)
        .collect()
}

/// An operation scope names the state that it makes before the state that it
/// takes. A scope that names one state, once or twice, makes no mesh. A body
/// that is newer than the scope holds a copy of the state.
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
            json::from_value::<crate::records::mesh::DesignMeshFeature>(wire).unwrap(),
            *feature
        );
    }
}

/// The import scope 109 and the body 117 are both newer than a scope 99, so
/// the body holds a copy. Between the two, scope 113 is newer than the import
/// and older than the body.
#[test]
fn a_body_newer_than_an_operation_after_its_import_is_unsettled() {
    for (scope_index, unsettled) in [(99, None), (113, Some(113)), (122, None)] {
        let mut graph = synthetic_mesh_graph_with_body_count(false, 2);
        push_state_scope(
            &mut graph,
            super::super::MESH_CUT_SCOPE_TYPE_GUID,
            scope_index,
            &[116, 103],
        );
        let feature = parse_mesh_graph(&graph).features.remove(0);
        assert_eq!(unsettled_scopes(&feature), [None, unsettled]);
    }
}

/// The two mesh references of a face-group scope have no settled order, and an
/// unknown scope type has no known references. The bodies whose state such a
/// scope names keep the scope.
#[test]
fn only_a_mesh_operation_that_makes_a_state_changes_a_body() {
    let changed = |type_guid: &str| {
        let mut graph = synthetic_mesh_graph_with_body_count(false, 2);
        push_state_scope(&mut graph, type_guid, 122, &[103, 116]);
        let feature = parse_mesh_graph(&graph).features.remove(0);
        let wire = json::to_value(&feature).unwrap();
        assert_eq!(
            json::from_value::<crate::records::mesh::DesignMeshFeature>(wire).unwrap(),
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
        // GenerateFaceGroups
        "CA2AE956-FD81-4EBD-A601-F93A0F335722",
        // CombineFaceGroups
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

/// The order of the two references is known for the listed type versions. A
/// scope of another version leaves the mesh to the import and is unsettled.
#[test]
fn a_mesh_operation_of_another_version_makes_no_state() {
    for (type_guid, known) in [
        // MeshPlaneCut
        ("E3EB3760-4362-48D6-ABF3-698B0C12C5A9", &[1][..]),
        // MeshCombine
        ("EE0E56E8-5894-4D65-BAF4-9DAAF811307F", &[1, 2][..]),
        // MeshReduce
        ("BE693D4C-741E-4794-A93E-5BFED71E9E13", &[2][..]),
        // MeshRepair
        ("68691143-5EE3-428E-9CD3-F728E4718559", &[4][..]),
        // MeshRemesh
        ("828DDA62-2750-447D-8728-06C9B7C2B117", &[2][..]),
        // MeshSmooth
        ("F84CD988-9696-458D-8AF3-795D12E6B9EF", &[2][..]),
        // MeshShell
        ("1514CDB8-BB81-4895-A953-7B12F4504F99", &[2][..]),
        // MeshReverseNormals
        ("4AB7A6BD-C40C-4C44-B7CA-0D415B6E4412", &[0][..]),
    ] {
        for version in 0..6 {
            for states in [&[103, 116][..], &[103][..]] {
                let mut graph = synthetic_mesh_graph_with_body_count(false, 2);
                push_state_scope_of_version(&mut graph, type_guid, version, 122, states);
                let feature = parse_mesh_graph(&graph).features.remove(0);
                let (made, unsettled) = if known.contains(&version) {
                    ((states.len() == 2).then_some(122), [None, None])
                } else {
                    (None, [Some(122), (states.len() == 2).then_some(122)])
                };
                let case = format!("{type_guid} version {version}, states {states:?}");
                assert_eq!(geometry_scopes(&feature), [made, None], "{case}");
                assert_eq!(unsettled_scopes(&feature), unsettled, "{case}");
            }
        }
    }
}

/// A face-group scope is unsettled also where it names one state. Another scope
/// that names one state only uses it.
#[test]
fn a_scope_that_names_one_state_is_unsettled_only_for_face_groups() {
    for (type_guid, unsettled) in [
        ("CA2AE956-FD81-4EBD-A601-F93A0F335722", Some(122)),
        // MeshSection
        ("8FFFCBD2-7102-4A62-BCA0-8229A3C3B9DB", None),
    ] {
        let mut graph = synthetic_mesh_graph_with_body_count(false, 2);
        push_state_scope(&mut graph, type_guid, 122, &[103]);
        let feature = parse_mesh_graph(&graph).features.remove(0);
        assert_eq!(geometry_scopes(&feature), [None, None]);
        assert_eq!(unsettled_scopes(&feature), [unsettled, None]);
    }
}

#[test]
fn a_state_reference_that_crosses_the_end_of_its_scope_is_not_read() {
    let mut graph = synthetic_mesh_graph_with_body_count(false, 2);
    push_state_scope(
        &mut graph,
        super::super::MESH_CUT_SCOPE_TYPE_GUID,
        122,
        &[103, 116],
    );
    let guids = guid_records(&graph);
    let mut frames = super::super::design_primary_frames(&graph.bytes, &graph.meta).unwrap();
    let scopes = |frames: &[super::super::DesignPrimaryFrame<'_>]| {
        super::super::mesh_state_scopes(&graph.bytes, frames, &guids).made
    };
    assert_eq!(scopes(&frames).get(&103), Some(&122));
    let scope = frames
        .iter_mut()
        .find(|frame| frame.entity_id == 122)
        .unwrap();
    scope.end -= 1;
    assert!(scopes(&frames).is_empty());
}

fn guid_records(
    graph: &SyntheticMeshGraph,
) -> std::collections::HashMap<u32, super::super::MeshGuidRecord> {
    typed_primary_frames(&graph.bytes, &graph.meta, MESH_GUID_TYPE_GUID, "test")
        .unwrap()
        .into_iter()
        .map(|frame| {
            let guid = super::super::parse_mesh_guid_record(&graph.bytes, frame).unwrap();
            (guid.guid.record().record_index(), guid)
        })
        .collect()
}

/// Each kind of record that no mesh body uses has its own loss. The bodies of
/// the graph keep their meshes.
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

/// An import scope whose bodies are all deleted lists no body.
#[test]
fn an_import_scope_without_a_body_is_no_leftover() {
    let mut graph = synthetic_mesh_graph_with_body_count(false, 1);
    register(&mut graph, MESH_FEATURE_SCOPE_TYPE_GUID, 140);
    push_primary_frame(
        &mut graph.bytes,
        &mut graph.meta.records,
        140,
        mesh_scope_record(263, 264, 140, &[], 141, 112),
    );
    assert!(parse_mesh_graph(&graph).losses.is_empty());
}

/// Add record `index` to the registered type `type_guid`.
fn register(graph: &mut SyntheticMeshGraph, type_guid: &str, index: u64) {
    let row = graph
        .meta
        .types
        .iter_mut()
        .find(|row| row.type_guid.as_str() == type_guid)
        .unwrap();
    let mut entities = row.entities.values().copied().collect::<Vec<_>>();
    entities.push(index);
    row.entities = crate::records::identity::ReferenceRun::unlocated(entities);
}

#[test]
fn a_body_that_reuses_a_scene_auxiliary_costs_only_its_own_mesh() {
    let mut graph = synthetic_mesh_graph_with_body_count(false, 2);
    let frames = typed_primary_frames(
        &graph.bytes,
        &graph.meta,
        SCENE_NODE_TYPE_GUID,
        "mesh-scene-node",
    )
    .unwrap();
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
        json::from_value::<crate::records::mesh::DesignMeshFeature>(wire).unwrap(),
        *feature
    );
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
            &mut no_texture_asset,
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
