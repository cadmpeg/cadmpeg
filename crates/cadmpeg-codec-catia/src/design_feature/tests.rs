// SPDX-License-Identifier: Apache-2.0
//! Design-feature transfer tests over synthetic CATPart streams.

#![allow(clippy::doc_markdown)]

use super::{transfer_design_features, DesignFeatureTransfer};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;

use crate::decode::ModelingGraphScope;
use crate::native::named_records::NamedRecords;
use crate::native::{
    CatiaDesignClass, CatiaDesignObject, CatiaDesignObjectRelation,
    CatiaDesignObjectRelationSource, CatiaNative, CatiaObjectOwner, CatiaObjectRecord,
    CatiaObjectRecordReferenceSource,
};
use crate::object_graph::ObjectPayload;
use crate::object_graph::PayloadField;
use crate::operation::{Operation, Record};
use crate::test_support::test_feature_tree::stream_with_catalog;
use crate::test_support::test_object_graph::design_object;

mod reference_planes;

/// The features of `native`, whose records have no source bytes.
fn transfer_native(
    ctx: &DecodeContext<'_>,
    native: &CatiaNative,
) -> Result<DesignFeatureTransfer, CodecError> {
    let named = NamedRecords::new(&[], native);
    transfer_design_features(ctx, native, &named, &ModelingGraphScope::Unscoped)
}

/// The record of a feature the design object `object` is.
fn feature(object: &str, ordinal: u64) -> Record {
    Record {
        id: FeatureId::from(
            crate::ids::neutral_history_id(object, &cadmpeg_ir::identity_component!("feature"))
                .expect("identity grammar"),
        ),
        native_ref: object.to_string(),
        ordinal,
        operation: Operation::Plane,
        parents: Vec::new(),
    }
}

fn transfer(features: &[(&str, u64)]) -> DesignFeatureTransfer {
    DesignFeatureTransfer {
        operations: features
            .iter()
            .map(|(object, ordinal)| feature(object, *ordinal))
            .collect(),
        ..DesignFeatureTransfer::default()
    }
}

fn payload_relation(target_object: &str, payload_offset: u64) -> CatiaDesignObjectRelation {
    CatiaDesignObjectRelation {
        source_field: "source-field".to_string(),
        source_class: None,
        source: CatiaDesignObjectRelationSource::Payload {
            payload_offset,
            container: CatiaObjectRecordReferenceSource::Field,
        },
        target_entity_id: u32::try_from(payload_offset).expect("fixture value fits u32"),
        target_field: "target-field".to_string(),
        target_class: None,
        target_design_object: Some(target_object.to_string()),
    }
}

fn storage_relation(target_object: &str) -> CatiaDesignObjectRelation {
    let mut relation = payload_relation(target_object, 0);
    relation.source = CatiaDesignObjectRelationSource::Storage;
    relation
}

fn declared_object(
    id: &str,
    owner_design_object: Option<&str>,
    owner_entity_id: u32,
    owner_record: &str,
    class_name: &str,
    class_entry: &str,
) -> CatiaDesignObject {
    let mut object = design_object(id, owner_design_object);
    object.owner_entity_id = owner_entity_id;
    object.owner_record = Some(owner_record.to_string());
    object.owner_class = Some(CatiaDesignClass {
        entry: class_entry.to_string(),
        name: class_name.to_string(),
    });
    object
}

fn object_record(
    id: &str,
    design_object: Option<&str>,
    entity_id: Option<u32>,
    owner: Option<u32>,
    class_name: Option<&str>,
    class_entry: Option<&str>,
) -> CatiaObjectRecord {
    CatiaObjectRecord {
        id: id.to_string(),
        parent: "graph".to_string(),
        design_object: design_object.map(str::to_string),
        entity: entity_id.map(|id| crate::native::CatiaObjectEntity {
            record: String::new(),
            id,
        }),
        ordinal: 0,
        byte_offset: 0,
        byte_len: 0,
        lead: 0,
        head: Vec::new(),
        inline_body: None,
        owner: owner.map(CatiaObjectOwner::Entity),
        class: match (class_name, class_entry) {
            (None, None) => None,
            (class_name, class_entry) => Some(crate::native::CatiaObjectClass {
                ordinal: 0,
                name: class_name.map(str::to_string),
                entry: class_entry.map(str::to_string),
            }),
        },
        storage: None,
        payload: ObjectPayload {
            size: 1,
            fields: vec![PayloadField::Terminator],
            nonzero_list_openers: 0,
        },
        references: Vec::new(),
    }
}

#[test]
fn assigns_only_prior_payload_feature_dependencies_in_relation_order() {
    let mut source = design_object("synthetic:test:object#source-object", None);
    let mut unresolved = payload_relation("unresolved-object", 6);
    unresolved.target_design_object = None;
    source.relations = vec![
        payload_relation("synthetic:test:object#first-object", 0),
        payload_relation("synthetic:test:object#first-object", 1),
        payload_relation("synthetic:test:object#second-child", 2),
        payload_relation("synthetic:test:object#forward-object", 3),
        storage_relation("synthetic:test:object#storage-object"),
        payload_relation("synthetic:test:object#source-object", 5),
        unresolved,
        payload_relation("synthetic:test:object#broken-object", 7),
        payload_relation("synthetic:test:object#cycle-first", 8),
    ];
    let broken = design_object(
        "synthetic:test:object#broken-object",
        Some("missing-object"),
    );
    let cycle_first = design_object(
        "synthetic:test:object#cycle-first",
        Some("synthetic:test:object#cycle-second"),
    );
    let cycle_second = design_object(
        "synthetic:test:object#cycle-second",
        Some("synthetic:test:object#cycle-first"),
    );
    let native = CatiaNative {
        design_objects: vec![
            design_object("synthetic:test:object#first-object", None),
            design_object("synthetic:test:object#second-object", None),
            design_object(
                "synthetic:test:object#second-child",
                Some("synthetic:test:object#second-object"),
            ),
            design_object("synthetic:test:object#forward-object", None),
            design_object("synthetic:test:object#storage-object", None),
            broken,
            cycle_first,
            cycle_second,
            source,
        ],
        ..CatiaNative::default()
    };
    let mut transfer = transfer(&[
        ("synthetic:test:object#first-object", 10),
        ("synthetic:test:object#second-object", 15),
        ("synthetic:test:object#source-object", 20),
        ("synthetic:test:object#forward-object", 30),
        ("synthetic:test:object#storage-object", 5),
    ]);

    transfer.assign_dependencies(&native);

    for record in &transfer.operations {
        let expected = if record.native_ref == "synthetic:test:object#source-object" {
            vec![
                feature("synthetic:test:object#first-object", 0).id,
                feature("synthetic:test:object#second-object", 0).id,
            ]
        } else {
            Vec::new()
        };
        assert_eq!(record.parents, expected);
    }
}

/// An entity record of `graph` whose compact definition names `class`.
fn compact_entity(
    object: &mut CatiaObjectRecord,
    class: &str,
) -> crate::native::entity_record::CatiaEntityRecord {
    let pair = object.entity.as_mut().unwrap();
    let entity_id = pair.id;
    pair.record = format!("entity-{entity_id}");
    crate::native::entity_record::CatiaEntityRecord {
        id: pair.record.clone(),
        object_graph: object.parent.clone(),
        object_record: object.id.clone(),
        ordinal: 0,
        byte_offset: 0,
        lead: 0,
        body: crate::native::entity_record::CatiaEntityRecordBody::empty_nested(),
        definition_schema_selections: Vec::new(),
        compact_class: Some(crate::native::feature_tree::CatiaCompactClass {
            token: crate::native::feature_tree::CatiaFieldToken::Tag(0x40),
            ordinal: 12,
            entry: "class-entry".to_string(),
            name: class.to_string(),
        }),
        entity_id,
        value_schema_selections: Vec::new(),
        relation_expression: None,
        formula_relation: None,
        reference_signature: None,
        suffix_framing: None,
        cached_value_views: crate::native::entity_record::CachedValueViews::default(),
    }
}

/// One record whose compact definition names the entries at `class` and
/// `second`.
fn one_sketch(class: u8, second: u8) -> CatiaNative {
    CatiaNative::decode(&stream_with_catalog(
        &[(2, vec![0x00, 0x08, class, second], vec![0xfe])],
        &[
            "CATCatalogManager",
            "catalogManager",
            "catalogLinks",
            "",
            "Sketch",
            "PRTSketch",
            "Pad",
        ],
    ))
}

/// A record is a sketch where its definition names `PRTSketch` and `Sketch`.
#[test]
fn a_sketch_is_a_record_whose_definition_names_it() {
    let transfer = |class: u8, second: u8| {
        let native = one_sketch(class, second);
        crate::test_support::with_service_context(|ctx| transfer_native(ctx, &native))
            .expect("transfer design features")
    };
    let admitted = transfer(0x39, 0x38);
    let [sketch] = admitted.sketches().collect::<Vec<_>>()[..] else {
        panic!("one sketch");
    };
    assert_eq!(sketch.feature, admitted.operations[0].id);
    assert!(sketch.frame.is_none());
    assert_eq!(admitted.sketch_owner_records.len(), 1);
    for (class, second) in [(0x39, 0x39), (0x38, 0x38), (0x3a, 0x38)] {
        assert!(transfer(class, second).operations.is_empty());
    }
}

#[test]
fn design_sketch_entity_limit_refuses_the_sketch() {
    let native = one_sketch(0x39, 0x38);
    let error = crate::test_support::with_entity_limit(0, |ctx| transfer_native(ctx, &native));
    let Err(error) = error else {
        panic!("one sketch exceeds zero entities");
    };
    assert!(
        matches!(error, cadmpeg_core::CodecError::ResourceLimit(limit)
        if limit.dimension == cadmpeg_core::decode::ResourceDimension::Entities
            && limit.operation == "admit CATIA design sketch")
    );
}

#[test]
fn design_sketch_feature_limit_refuses_its_feature() {
    let native = one_sketch(0x39, 0x38);
    let error = crate::test_support::with_entity_limit(1, |ctx| transfer_native(ctx, &native));
    let Err(error) = error else {
        panic!("sketch and feature exceed one entity");
    };
    assert!(
        matches!(error, cadmpeg_core::CodecError::ResourceLimit(limit)
        if limit.dimension == cadmpeg_core::decode::ResourceDimension::Entities
            && limit.operation == "admit CATIA design feature")
    );
}

#[test]
fn an_unpaired_compact_principal_plane_is_charged() {
    let mut native = CatiaNative::decode(&stream_with_catalog(
        &[(2, vec![0x00, 0x08, 0x39, 0x38], vec![0xfe])],
        &[
            "CATCatalogManager",
            "catalogManager",
            "catalogLinks",
            "",
            "xy-plane",
            "GSMPlane",
        ],
    ));
    native.object_graphs[0].records.clear();
    let transfer = crate::test_support::with_service_context(|ctx| transfer_native(ctx, &native))
        .expect("transfer design features");
    assert!(transfer.operations.is_empty());
    assert_eq!(transfer.unpaired_compact_count, 1);
}
