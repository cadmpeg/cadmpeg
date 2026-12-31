// SPDX-License-Identifier: Apache-2.0
//! Native-namespace tests over synthetic CATPart streams.

#![allow(clippy::doc_markdown)]

use super::decode_and_load;
use cadmpeg_test_support::wire;

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::test_object_graph::{
    catalog_stream, object_graph_record, sequential_entity_backed_object_graph,
    standard_catpart_with_nested_design_objects, value_block_stream,
};
use crate::CatiaCodec;

fn inner_container(stream: &[u8]) -> Vec<u8> {
    [b"V5_CFV2\0".as_slice(), &[0; 8], stream].concat()
}

#[test]
fn native_design_objects_preserve_storage_relations_before_payload_relations() {
    let bytes = sequential_entity_backed_object_graph(&[
        object_graph_record(&[0x54, 0x01, 0x85, 0x82, 0x84], &[0x81, 0x84, 0xfe]),
        object_graph_record(&[0x14, 0x01, 0x86, 0x82], &[0xfe]),
        object_graph_record(&[0x14, 0x01, 0x87, 0x84], &[0xfe]),
    ]);
    let bytes = inner_container(&bytes);
    let native = crate::native::CatiaNative::decode(&bytes);
    let graph = &native.object_graphs[0];
    let decoded = CatiaCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("decode storage and payload relations");

    assert_eq!(
        native.design_objects[0].relations,
        [
            crate::native::CatiaDesignObjectRelation {
                source_field: graph.records[0].id.clone(),
                source_class: None,
                source: crate::native::CatiaDesignObjectRelationSource::Storage,
                target_entity_id: 3,
                target_field: graph.records[2].id.clone(),
                target_class: None,
                target_design_object: Some(native.design_objects[1].id.clone()),
            },
            crate::native::CatiaDesignObjectRelation {
                source_field: graph.records[0].id.clone(),
                source_class: None,
                source: crate::native::CatiaDesignObjectRelationSource::Payload {
                    payload_offset: 0,
                    container: crate::native::CatiaObjectRecordReferenceSource::Field,
                },
                target_entity_id: 3,
                target_field: graph.records[2].id.clone(),
                target_class: None,
                target_design_object: Some(native.design_objects[1].id.clone()),
            },
        ]
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_DESIGN_OBJECT_RELATION_COUNT.as_str()
        ),
        2
    );

    let mut malformed = native.clone();
    malformed.design_objects[0].relations.swap(0, 1);
    let mut namespace = cadmpeg_ir::NativeNamespace::default();
    malformed
        .store(&mut namespace)
        .expect("store reordered design relations");
    assert!(matches!(
        crate::native::CatiaNative::load(&namespace),
        Err(cadmpeg_ir::NativeConvertError::InvalidOwner(_))
    ));
}

#[test]
fn native_design_objects_preserve_relations_to_unowned_fields() {
    let records = [
        object_graph_record(&[0x14, 0x01, 0x85, 0x82], &[0x81, 0x83, 0xfe]),
        object_graph_record(&[0x04, 0x01, 0xe5, 0xff, 0xff, 0xff, 0xe4], &[0xfe]),
    ];
    let bytes = sequential_entity_backed_object_graph(&records);
    let (decoded, native) = decode_and_load(inner_container(&bytes));
    let graph = &native.object_graphs[0];

    assert_eq!(native.design_objects.len(), 1);
    assert_eq!(
        native.design_objects[0].relations,
        [crate::native::CatiaDesignObjectRelation {
            source_field: graph.records[0].id.clone(),
            source_class: None,
            source: crate::native::CatiaDesignObjectRelationSource::Payload {
                payload_offset: 0,
                container: crate::native::CatiaObjectRecordReferenceSource::Field,
            },
            target_entity_id: 2,
            target_field: graph.records[1].id.clone(),
            target_class: None,
            target_design_object: None,
        }]
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_DESIGN_UNOWNED_FIELD_RELATION_COUNT.as_str()
        ),
        1
    );
}

#[test]
fn native_design_objects_preserve_reflexive_field_relations() {
    let records = [object_graph_record(
        &[0x14, 0x01, 0x85, 0x82],
        &[0x81, 0x82, 0xfe],
    )];
    let bytes = sequential_entity_backed_object_graph(&records);
    let (decoded, native) = decode_and_load(inner_container(&bytes));
    let field = &native.object_graphs[0].records[0];

    assert_eq!(
        native.design_objects[0].relations,
        [crate::native::CatiaDesignObjectRelation {
            source_field: field.id.clone(),
            source_class: None,
            source: crate::native::CatiaDesignObjectRelationSource::Payload {
                payload_offset: 0,
                container: crate::native::CatiaObjectRecordReferenceSource::Field,
            },
            target_entity_id: 1,
            target_field: field.id.clone(),
            target_class: None,
            target_design_object: Some(native.design_objects[0].id.clone()),
        }]
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_DESIGN_SAME_OBJECT_RELATION_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_DESIGN_REFLEXIVE_FIELD_RELATION_COUNT.as_str()
        ),
        1
    );
}

#[test]
fn design_object_class_copies_are_charged_before_they_are_made() {
    let mut bytes = sequential_entity_backed_object_graph(&[
        object_graph_record(&[0x14, 0x01, 0x85, 0x82], &[0x81, 0x84, 0xfe]),
        object_graph_record(&[0x14, 0x01, 0x86, 0x82], &[0xfe]),
        object_graph_record(&[0x14, 0x01, 0x87, 0x84], &[0xfe]),
    ]);
    bytes.extend(catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "Profile",
        "Limit",
        "Pad",
    ]));
    let native = crate::native::CatiaNative::decode(&bytes);
    assert!(native.design_objects[0].relations[0].source_class.is_some());
    let error = crate::test_support::with_retained_limit(0, |ctx| {
        super::super::design_objects(ctx, &native.object_graphs)
    })
    .expect_err("design-object class copies are charged before they are made");
    assert!(matches!(
        error,
        cadmpeg_core::CodecError::ResourceLimit(limit)
            if limit.dimension == cadmpeg_core::decode::ResourceDimension::RetainedBytes
                && limit.operation == "retain CATIA schema class text"
    ));
}

#[test]
fn compact_design_objects_use_field_vocabulary_not_anchor_class() {
    let mut bytes = sequential_entity_backed_object_graph(&[
        object_graph_record(&[0x12, 0x85, 0x83], &[0xfe]),
        object_graph_record(&[0x12, 0x86, 0x83], &[0xfe]),
    ]);
    bytes.extend(value_block_stream(&[0x81]));
    bytes.extend(catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "BaseFeature",
        "Groove",
    ]));

    let native = crate::native::CatiaNative::decode(&bytes);
    assert_eq!(native.design_objects.len(), 1);
    let object = &native.design_objects[0];
    assert_eq!(object.owner_entity_id, 2);
    assert!(object.owner_record.is_some());
    assert_eq!(object.owner_class, None);
    assert_eq!(object.owner_storage_ref, None);
    assert_eq!(
        object.field_classes,
        [
            crate::native::CatiaDesignClass {
                entry: native.catalogs[0].entries[4].id.clone(),
                name: "BaseFeature".to_string(),
            },
            crate::native::CatiaDesignClass {
                entry: native.catalogs[0].entries[5].id.clone(),
                name: "Groove".to_string(),
            },
        ]
    );
}

#[test]
fn null_storage_roles_are_not_unresolved_storage_links() {
    let mut bytes = sequential_entity_backed_object_graph(&[
        object_graph_record(&[0x12, 0x85, 0x82, 0x81], &[0xfe]),
        object_graph_record(&[0x12, 0x85, 0x83], &[0xfe]),
    ]);
    bytes.extend(value_block_stream(&[0x81]));
    bytes.extend(catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "BaseFeature",
    ]));

    let bytes = inner_container(&bytes);
    let decoded = CatiaCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode null storage role");

    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::UNRESOLVED_STORAGE_RECORD_COUNT.as_str()
        ),
        0
    );
}

#[test]
fn native_design_objects_retain_and_validate_parallel_reference_tables() {
    let list_a = [0x3b, 0x83, 0x81, 0x84, 0x81, 0x85, 0x81, 0x85, 0xfe];
    let list_b = [0x3b, 0x83, 0x81, 0x85, 0x81, 0x84, 0x81, 0x86, 0xfe];
    let mut bytes = sequential_entity_backed_object_graph(&[
        object_graph_record(&[0x14, 0x01, 0x84, 0x82], &list_a),
        object_graph_record(&[0x14, 0x01, 0x85, 0x82], &list_b),
        object_graph_record(&[0x14, 0x01, 0x84, 0x84], &[0xfe]),
        object_graph_record(&[0x14, 0x01, 0x85, 0x84], &[0xfe]),
    ]);
    bytes.extend(catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "Profile",
        "Limit",
        "Profile",
        "Limit",
    ]));
    let native = crate::native::CatiaNative::decode(&bytes);
    let table = native.design_objects[0]
        .parallel_reference_table
        .as_ref()
        .expect("parallel reference table");
    assert_eq!(
        table
            .columns
            .iter()
            .map(|column| &column.field)
            .collect::<Vec<_>>(),
        native.design_objects[0].fields.iter().collect::<Vec<_>>()
    );
    assert!(table
        .columns
        .iter()
        .all(|column| column.field_class.is_some()));
    assert!(table
        .columns
        .iter()
        .all(|column| column.list_payload_offset == 0));
    assert_eq!(table.rows().len(), 2);
    assert_eq!(
        table
            .rows
            .iter()
            .map(|row| {
                row.cells
                    .iter()
                    .map(super::super::CatiaDesignReferenceCell::entity_id)
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>(),
        [vec![3, 4], vec![4, 3]]
    );
    assert_eq!(
        table
            .rows
            .iter()
            .map(|row| {
                row.cells
                    .iter()
                    .map(super::super::CatiaDesignReferenceCell::payload_offset)
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>(),
        [vec![2, 2], vec![4, 4]]
    );
    assert!(table.rows().iter().flat_map(|row| &row.cells).all(|cell| {
        cell.field().is_some() && cell.field_class().is_some() && cell.design_object().is_some()
    }));
    assert_eq!(
        table.rows()[0].matching_design_object,
        table.rows()[0].cells[0].design_object().map(str::to_owned)
    );
    assert!(table.rows()[0].matching_design_object.is_some());
    assert!(table.rows()[1].matching_design_object.is_none());

    let mut malformed = native.clone();
    let malformed_cell = malformed.design_objects[0]
        .parallel_reference_table
        .as_ref()
        .expect("parallel reference table")
        .rows[0]
        .cells[0]
        .clone();
    let malformed_entity_id = malformed_cell.entity_id() + 1;
    malformed.design_objects[0]
        .parallel_reference_table
        .as_mut()
        .expect("parallel reference table")
        .rows[0]
        .cells[0] = malformed_cell.with_entity_id(malformed_entity_id);
    let mut namespace = cadmpeg_ir::NativeNamespace::default();
    malformed
        .store(&mut namespace)
        .expect("store malformed parallel reference table");
    assert!(matches!(
        crate::native::CatiaNative::load(&namespace),
        Err(cadmpeg_ir::NativeConvertError::InvalidOwner(_))
    ));

    let mut malformed_offset = native.clone();
    let offset_cell = malformed_offset.design_objects[0]
        .parallel_reference_table
        .as_ref()
        .expect("parallel reference table")
        .rows[0]
        .cells[0]
        .clone();
    let next_offset = offset_cell.payload_offset() + 1;
    malformed_offset.design_objects[0]
        .parallel_reference_table
        .as_mut()
        .expect("parallel reference table")
        .rows[0]
        .cells[0] = offset_cell.with_payload_offset(next_offset);
    let mut namespace = cadmpeg_ir::NativeNamespace::default();
    malformed_offset
        .store(&mut namespace)
        .expect("store malformed parallel-reference cell offset");
    assert!(matches!(
        crate::native::CatiaNative::load(&namespace),
        Err(cadmpeg_ir::NativeConvertError::InvalidOwner(_))
    ));

    let mut malformed_list_offset = native.clone();
    malformed_list_offset.design_objects[0]
        .parallel_reference_table
        .as_mut()
        .expect("parallel reference table")
        .columns[0]
        .list_payload_offset += 1;
    let mut namespace = cadmpeg_ir::NativeNamespace::default();
    malformed_list_offset
        .store(&mut namespace)
        .expect("store malformed parallel-reference list offset");
    assert!(matches!(
        crate::native::CatiaNative::load(&namespace),
        Err(cadmpeg_ir::NativeConvertError::InvalidOwner(_))
    ));

    let three_references = [
        0x3b, 0x84, 0x81, 0x84, 0x81, 0x85, 0x81, 0x84, 0x81, 0x86, 0xfe,
    ];
    let mismatched = sequential_entity_backed_object_graph(&[
        object_graph_record(&[0x14, 0x01, 0x84, 0x82], &list_a),
        object_graph_record(&[0x14, 0x01, 0x85, 0x82], &three_references),
        object_graph_record(&[0x14, 0x01, 0x86, 0x84], &[0xfe]),
        object_graph_record(&[0x14, 0x01, 0x87, 0x85], &[0xfe]),
    ]);
    assert!(
        crate::native::CatiaNative::decode(&mismatched).design_objects[0]
            .parallel_reference_table
            .is_none()
    );
}

#[test]
fn parallel_reference_row_match_requires_distinct_target_fields() {
    let list_a = [0x3b, 0x83, 0x81, 0x84, 0x81, 0x84, 0x81, 0x85, 0xfe];
    let list_b = [0x3b, 0x83, 0x81, 0x85, 0x81, 0x84, 0x81, 0x86, 0xfe];
    let mut bytes = sequential_entity_backed_object_graph(&[
        object_graph_record(&[0x14, 0x01, 0x84, 0x82], &list_a),
        object_graph_record(&[0x14, 0x01, 0x85, 0x82], &list_b),
        object_graph_record(&[0x14, 0x01, 0x84, 0x84], &[0xfe]),
        object_graph_record(&[0x14, 0x01, 0x85, 0x84], &[0xfe]),
    ]);
    bytes.extend(catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "Profile",
        "Profile",
        "Profile",
        "Profile",
    ]));
    let native = crate::native::CatiaNative::decode(&bytes);
    let table = native.design_objects[0]
        .parallel_reference_table
        .as_ref()
        .expect("parallel reference table");

    assert!(table.rows()[0].matching_design_object.is_some());
    assert!(table.rows()[1].matching_design_object.is_none());
    assert_eq!(
        table.rows[1].cells[0].field(),
        table.rows[1].cells[1].field()
    );
}

#[test]
fn decode_links_design_objects_through_their_owner_record_group() {
    let (decoded, native) = decode_and_load(standard_catpart_with_nested_design_objects());

    assert_eq!(native.design_objects.len(), 2);
    assert_eq!(native.design_objects[0].owner_entity_id, 2);
    assert_eq!(native.design_objects[1].owner_entity_id, 3);
    assert_eq!(
        native.design_objects[0].owner_design_object.as_deref(),
        Some(native.design_objects[1].id.as_str())
    );
    assert_eq!(native.design_objects[1].owner_design_object, None);
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_DESIGN_OBJECT_OWNER_LINK_COUNT.as_str()
        ),
        1
    );
}

#[test]
fn duplicate_entity_ids_leave_storage_and_payload_references_unresolved() {
    let bytes = sequential_entity_backed_object_graph(&[
        object_graph_record(&[0x54, 0x01, 0x85, 0x82, 0x84], &[0x81, 0x84, 0xfe]),
        object_graph_record(&[0x14, 0x01, 0x86, 0x82], &[0xfe]),
        object_graph_record(&[0x14, 0x01, 0x87, 0x84], &[0xfe]),
    ]);
    let mut runs = crate::test_support::with_service_context(|ctx| {
        crate::entity_table::parse_runs(ctx, &bytes).expect("parse runs")
    })
    .runs;
    let mut entity_records = runs.pop().expect("one entity run");
    let end = entity_records.last().expect("non-empty").pos
        + entity_records.last().expect("non-empty").total_len();
    let mut roots = std::collections::HashMap::new();
    roots.insert(end + 1, entity_records.len());
    let mut graphs = crate::object_graph::scan(&bytes, &roots).graphs;
    let graph = graphs.pop().expect("one object graph");
    let duplicate_id = entity_records[2].entity_id;
    entity_records[1].entity_id = duplicate_id;
    let (projected, _) = crate::test_support::with_service_context(|ctx| {
        crate::native::projection::native_object_graph(ctx, graph, entity_records, None, None)
    })
    .expect("native graph");
    let source = &projected.records[0];
    assert_eq!(
        source.storage.as_ref().and_then(|s| s.record.as_deref()),
        None,
        "ambiguous storage target must stay unresolved"
    );
    assert_eq!(
        source.references[0].target(),
        None,
        "ambiguous payload reference must stay unresolved"
    );
}

#[test]
fn duplicate_entity_ids_name_no_design_owner() {
    let bytes = sequential_entity_backed_object_graph(&[
        object_graph_record(&[0x54, 0x01, 0x85, 0x82, 0x84], &[0x81, 0x84, 0xfe]),
        object_graph_record(&[0x14, 0x01, 0x86, 0x82], &[0xfe]),
        object_graph_record(&[0x14, 0x01, 0x87, 0x84], &[0xfe]),
    ]);
    let objects = |duplicate: Option<u32>| {
        crate::test_support::with_service_context(|ctx| {
            let mut runs = crate::entity_table::parse_runs(ctx, &bytes)
                .expect("parse runs")
                .runs;
            let mut entities = runs.pop().expect("one entity run");
            let end = entities.last().expect("non-empty").pos
                + entities.last().expect("non-empty").total_len();
            let mut roots = std::collections::HashMap::new();
            roots.insert(end + 1, entities.len());
            let graph = crate::object_graph::scan(&bytes, &roots)
                .graphs
                .pop()
                .expect("one object graph");
            if let Some(id) = duplicate {
                entities[1].entity_id = id;
                entities[2].entity_id = id;
            }
            let (graph, _) =
                crate::native::projection::native_object_graph(ctx, graph, entities, None, None)
                    .expect("native graph");
            super::super::design_objects(ctx, &[graph]).expect("design objects")
        })
    };
    let owner = objects(None)
        .first()
        .expect("an owned field")
        .owner_entity_id;
    let ambiguous = objects(Some(owner));
    let object = ambiguous
        .iter()
        .find(|object| object.owner_entity_id == owner)
        .expect("the same owner");
    assert_eq!(object.owner_record, None);
}

#[test]
fn a_duplicate_entity_id_names_no_entity_of_a_relation() {
    let (_, native) = decode_and_load(standard_catpart_with_nested_design_objects());
    let mut entities = native.entity_records.clone();
    let graph = entities[0].object_graph.clone();
    let id = entities[0].entity_id;
    entities[1].object_graph = graph.clone();
    entities[1].entity_id = id;
    let (_, by_identity) = super::super::semantic_entity_indices(&entities);
    let classes = super::super::entity_class_index(std::iter::empty());
    let reference = crate::test_support::with_service_context(|ctx| {
        super::super::CatiaEntityReferenceIndex {
            entities: &by_identity,
            classes: &classes,
        }
        .reference(ctx, &graph, id)
    })
    .expect("reference");
    assert_eq!(
        reference,
        super::super::CatiaEntityReference::numbered(id, None, None)
    );
}
