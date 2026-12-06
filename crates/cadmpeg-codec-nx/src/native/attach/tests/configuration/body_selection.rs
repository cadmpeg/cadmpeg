use crate::native::attach::body_selection::boolean_target_writer;
use crate::native::attach::body_selection::feature_body_selection;
use crate::native::attach::body_selection::feature_body_selection_with_offset_blocks;
use crate::native::attach::boolean_operation_definition;
use crate::native::attach::feature_body_outputs;
use crate::native::attach::native_primary_body_references;
use crate::native::operation::{BodyOperand, Definition};
use crate::native::segments::BooleanOffsetStoreResolution;
use cadmpeg_ir::ids::BodyId;
use std::collections::BTreeMap;

#[test]
fn feature_body_selection_retains_complete_input_local_identities_atomically() {
    let first = BodyId::mint("nx:s2:body#3".to_string()).expect("identity grammar");
    let roots = BTreeMap::from([(94, 94), (122, 122)]);
    assert_eq!(
        feature_body_selection(
            &[94, 122],
            &roots,
            &BTreeMap::new(),
            "nx:om-object-indices#94,122".to_string()
        )
        .into_operand(),
        BodyOperand::local(
            vec![
                "nx:om-body-object#94".to_string(),
                "nx:om-body-object#122".to_string(),
            ],
            "nx:om-object-indices#94,122".to_string(),
        )
    );
    assert!(matches!(
        feature_body_selection(
            &[94, 123],
            &roots,
            &BTreeMap::new(),
            "nx:om-object-indices#94,123".to_string()
        )
        .into_operand(),
        BodyOperand::Native(_)
    ));
    let aliases = BTreeMap::from([(94, 94), (150, 94)]);
    assert_eq!(
        feature_body_selection(
            &[94, 150],
            &aliases,
            &BTreeMap::new(),
            "nx:om-object-indices#94,150".to_string()
        )
        .into_operand(),
        BodyOperand::local(
            vec!["nx:om-body-object#94".to_string()],
            "nx:om-object-indices#94,150".to_string(),
        )
    );
    let bindings = BTreeMap::from([(94, vec![first.clone()])]);
    let segment_binding = |id: &str, stream_ordinal, body_object_index, alias| {
        crate::native::segments::SegmentBodyBinding {
            id: id.to_string(),
            stream_link: format!("stream-link#{stream_ordinal}"),
            stream_ordinal,
            stream_kind: crate::parasolid::StreamKind::Partition,
            body_object_index,
            body_alias_object_index: alias,
            stream_role: 0,
            source_offset: 0,
        }
    };
    let segment_bindings = [segment_binding("binding#0", 0, 94, 150)];
    assert_eq!(
        feature_body_selection(
            &[94],
            &roots,
            &bindings,
            "nx:om-object-index#94".to_string()
        )
        .into_operand(),
        BodyOperand::resolved(
            vec![("nx:om-body-object#94".to_string(), first.clone())],
            "nx:om-object-index#94".to_string()
        )
    );
    assert_eq!(
        feature_body_outputs(94, &segment_bindings, &bindings),
        vec![first]
    );
    let ambiguous_body_bindings = BTreeMap::from([(
        94,
        vec![
            BodyId::mint("nx:s2:body#3".to_string()).expect("identity grammar"),
            BodyId::mint("nx:s2:body#4".to_string()).expect("identity grammar"),
        ],
    )]);
    assert!(feature_body_outputs(94, &segment_bindings, &ambiguous_body_bindings).is_empty());
    assert!(feature_body_outputs(123, &segment_bindings, &bindings).is_empty());
    let ambiguous_bindings = [
        segment_binding("binding#0", 0, 94, 150),
        segment_binding("binding#1", 1, 94, 151),
    ];
    assert!(feature_body_outputs(94, &ambiguous_bindings, &bindings).is_empty());
}

#[test]
fn feature_body_selection_uses_complete_offset_store_proof_for_colliding_index() {
    let selection = feature_body_selection_with_offset_blocks(
        &[94],
        &BTreeMap::from([(94, 94)]),
        &BTreeMap::from([(94, "nx:om-data-blocks-3:block#94".to_string())]),
        &BTreeMap::new(),
        "nx:om-object-index#94".to_string(),
    );
    assert_eq!(
        selection.into_operand(),
        BodyOperand::local(
            vec!["nx:om-data-blocks-3:block#94".to_string()],
            "nx:om-object-index#94".to_string(),
        )
    );
}
#[test]
fn native_primary_body_references_retain_only_proven_body_namespaces() {
    use crate::native::features::{
        FeatureBodyDataBlockUse, FeatureBodyReference, FeatureBodySegmentUse, FeatureInputBlock,
    };
    use crate::native::om::{DataBlock, DataBlockRole};

    let reference = |id: &str, operation_label: &str, body_object_index| FeatureBodyReference {
        ordinal: None,
        id: id.to_string(),
        operation_label: operation_label.to_string(),
        body: crate::om::reference_index::FeatureReferenceToken::from_wire(
            body_object_index,
            &[u8::try_from(body_object_index).expect("fixture value fits u8")],
        )
        .unwrap(),
        source_offset: 0,
    };
    let references = [
        reference("reference#segment", "operation#segment", 10),
        reference("reference#exact", "operation#exact", 99),
        reference("reference#missing", "operation#missing", 100),
        reference("reference#ambiguous", "operation#ambiguous", 101),
        reference("reference#duplicate-a", "operation#duplicate", 102),
        reference("reference#duplicate-b", "operation#duplicate", 103),
    ];
    let input = |id: &str, operation_label: &str, slot: u8, data_block: &str| FeatureInputBlock {
        id: id.to_string(),
        operation_label: operation_label.to_string(),
        input_slot: crate::om::header_references::HeaderSlot::try_from(slot).unwrap(),
        object: crate::om::reference_index::FeatureReferenceToken::from_wire(
            u32::from(slot),
            &[slot],
        )
        .unwrap(),
        data_block: data_block.to_string(),
        source_offset: 0,
    };
    let blocks = [
        DataBlock {
            id: "block#exact-input".to_string(),
            section_ordinal: 2,
            block_ordinal: 3,
            role: DataBlockRole::Column,
            section_offset: 0,
            byte_len: 0,
            sha256: cadmpeg_ir::hash::digest::Sha256Digest::digest(&[]),
            stable_identity: None,
            source_entry: String::new(),
            source_offset: 0,
        },
        DataBlock {
            id: "block#missing-input".to_string(),
            section_ordinal: 2,
            block_ordinal: 4,
            role: DataBlockRole::Column,
            section_offset: 0,
            byte_len: 0,
            sha256: cadmpeg_ir::hash::digest::Sha256Digest::digest(&[]),
            stable_identity: None,
            source_entry: String::new(),
            source_offset: 0,
        },
        DataBlock {
            id: "block#ambiguous-input-1".to_string(),
            section_ordinal: 2,
            block_ordinal: 5,
            role: DataBlockRole::Column,
            section_offset: 0,
            byte_len: 0,
            sha256: cadmpeg_ir::hash::digest::Sha256Digest::digest(&[]),
            stable_identity: None,
            source_entry: String::new(),
            source_offset: 0,
        },
        DataBlock {
            id: "block#ambiguous-input-2".to_string(),
            section_ordinal: 3,
            block_ordinal: 6,
            role: DataBlockRole::Column,
            section_offset: 0,
            byte_len: 0,
            sha256: cadmpeg_ir::hash::digest::Sha256Digest::digest(&[]),
            stable_identity: None,
            source_entry: String::new(),
            source_offset: 0,
        },
    ];
    let data_block_uses = [FeatureBodyDataBlockUse {
        id: "data-block-use#exact".to_string(),
        feature_body_reference: references[1].id.clone(),
        data_block: "block#exact-output".to_string(),
    }];
    let inputs = [
        input("input#exact", "operation#exact", 0, "block#exact-input"),
        input(
            "input#missing",
            "operation#missing",
            0,
            "block#missing-input",
        ),
        input(
            "input#ambiguous-1",
            "operation#ambiguous",
            0,
            "block#ambiguous-input-1",
        ),
        input(
            "input#ambiguous-2",
            "operation#ambiguous",
            1,
            "block#ambiguous-input-2",
        ),
    ];

    let native = {
        native_primary_body_references(
            &references,
            &data_block_uses,
            &[FeatureBodySegmentUse {
                id: "segment-use#exact".to_string(),
                feature_body_reference: references[1].id.clone(),
                segment_body_binding: "binding#exact".to_string(),
            }],
            &inputs,
            &blocks,
        )
    };
    assert_eq!(native.get("operation#segment"), Some(&10));
    assert_eq!(native.get("operation#exact"), Some(&99));
    assert!(!native.contains_key("operation#missing"));
    assert!(!native.contains_key("operation#ambiguous"));
    assert!(!native.contains_key("operation#duplicate"));
}

#[test]
fn nx_boolean_retains_disjoint_current_and_input_local_bodies() {
    let operation = crate::native::features::FeatureBooleanOperation {
        id: "boolean#0".to_string(),
        operation_label: "operation#0".to_string(),
        kind: crate::native::features::FeatureBooleanKind::Subtract,
        target: crate::test_support::native_references::boolean_reference(94, 0),
        tools: vec![crate::test_support::native_references::boolean_reference(
            122, 1,
        )],
        source_offset: 0,
    };
    let body = BodyId::mint("nx:s18:body#3".to_string()).expect("identity grammar");
    let definition = boolean_operation_definition(
        &operation,
        &BTreeMap::from([(94, 94), (122, 122)]),
        &BooleanOffsetStoreResolution::None,
        &BTreeMap::from([(94, vec![body.clone()])]),
    );

    assert_eq!(
        definition,
        Definition::Combine {
            kind: crate::native::features::FeatureBooleanKind::Subtract,
            target: BodyOperand::resolved(
                vec![("nx:om-body-object#94".to_string(), body)],
                "nx:om-object-index#94".to_string()
            ),
            tools: BodyOperand::local(
                vec!["nx:om-body-object#122".to_string()],
                "nx:om-object-indices#122".to_string(),
            )
        }
    );
}

#[test]
fn nx_boolean_projects_unique_offset_store_body_blocks_as_local_bodies() {
    let operation = crate::native::features::FeatureBooleanOperation {
        id: "boolean#offset".to_string(),
        operation_label: "operation#offset".to_string(),
        kind: crate::native::features::FeatureBooleanKind::Unite,
        target: crate::test_support::native_references::boolean_reference(401, 0),
        tools: vec![
            crate::test_support::native_references::boolean_reference(402, 1),
            crate::test_support::native_references::boolean_reference(403, 2),
        ],
        source_offset: 0,
    };
    let blocks = BTreeMap::from([
        (401, "nx:om-data-blocks-3:block#401".to_string()),
        (402, "nx:om-data-blocks-3:block#402".to_string()),
        (403, "nx:om-data-blocks-3:block#403".to_string()),
    ]);

    assert_eq!(
        boolean_operation_definition(
            &operation,
            &BTreeMap::new(),
            &BooleanOffsetStoreResolution::Complete(blocks.clone()),
            &BTreeMap::new(),
        ),
        Definition::Combine {
            kind: crate::native::features::FeatureBooleanKind::Unite,
            target: BodyOperand::local(
                vec!["nx:om-data-blocks-3:block#401".to_string()],
                "nx:om-object-index#401".to_string(),
            ),
            tools: BodyOperand::local(
                vec![
                    "nx:om-data-blocks-3:block#402".to_string(),
                    "nx:om-data-blocks-3:block#403".to_string(),
                ],
                "nx:om-object-indices#402,403".to_string(),
            )
        }
    );
}

#[test]
fn nx_boolean_writers_follow_selected_identity_namespace() {
    let operation = crate::native::features::FeatureBooleanOperation {
        id: "boolean#writer-namespace".to_string(),
        operation_label: "nx:feature-history:operation-label#section-7".to_string(),
        kind: crate::native::features::FeatureBooleanKind::Unite,
        target: crate::test_support::native_references::boolean_reference(401, 0),
        tools: vec![crate::test_support::native_references::boolean_reference(
            402, 1,
        )],
        source_offset: 0,
    };
    let blocks = BTreeMap::from([
        (401, "nx:om-data-blocks-3:block#401".to_string()),
        (402, "nx:om-data-blocks-3:block#402".to_string()),
    ]);
    let definition = boolean_operation_definition(
        &operation,
        &BTreeMap::new(),
        &BooleanOffsetStoreResolution::Complete(blocks.clone()),
        &BTreeMap::new(),
    );
    assert_eq!(
        boolean_target_writer(&definition, 401),
        (None, Some("nx:om-data-blocks-3:block#401"))
    );

    let native_definition = Definition::Combine {
        kind: crate::native::features::FeatureBooleanKind::Unite,
        target: BodyOperand::Native("nx:om-object-index#401".to_string()),
        tools: BodyOperand::Native("nx:om-object-indices#402".to_string()),
    };
    assert_eq!(
        boolean_target_writer(&native_definition, 401),
        (Some(401), None)
    );
}

#[test]
fn nx_boolean_offset_store_resolution_requires_one_unique_store() {
    use crate::native::features::FeatureBooleanKind;
    use crate::native::om::{DataBlock, DataBlockRole};

    let operation = crate::native::features::FeatureBooleanOperation {
        id: "boolean#offset-store".to_string(),
        operation_label: "nx:feature-history:operation-label#section-7".to_string(),
        kind: FeatureBooleanKind::Unite,
        target: crate::test_support::native_references::boolean_reference(401, 0),
        tools: vec![
            crate::test_support::native_references::boolean_reference(402, 1),
            crate::test_support::native_references::boolean_reference(403, 2),
        ],
        source_offset: 0,
    };
    let block = |section_ordinal, block_ordinal| DataBlock {
        id: format!("nx:om-data-blocks-{section_ordinal}:block#{block_ordinal}"),
        section_ordinal,
        block_ordinal,
        role: DataBlockRole::Column,
        section_offset: 0,
        byte_len: 0,
        sha256: cadmpeg_ir::hash::digest::Sha256Digest::digest(&[]),
        stable_identity: None,
        source_entry: String::new(),
        source_offset: 0,
    };
    let resolution = |operation: &crate::native::features::FeatureBooleanOperation,
                      blocks: &[DataBlock]| {
        crate::native::segments::boolean_offset_store_resolution(operation, blocks)
    };
    let same_store = vec![block(3, 401), block(3, 402), block(3, 403)];
    assert_eq!(
        resolution(&operation, &same_store),
        crate::native::segments::BooleanOffsetStoreResolution::Complete(BTreeMap::from([
            (401, "nx:om-data-blocks-3:block#401".to_string()),
            (402, "nx:om-data-blocks-3:block#402".to_string()),
            (403, "nx:om-data-blocks-3:block#403".to_string()),
        ]))
    );
    let mixed_store = vec![block(3, 401), block(4, 402), block(4, 403)];
    assert!(matches!(
        resolution(&operation, &mixed_store),
        crate::native::segments::BooleanOffsetStoreResolution::Unresolved
    ));
    assert!(matches!(
        resolution(&operation, &[]),
        crate::native::segments::BooleanOffsetStoreResolution::None
    ));
    let mut control = block(3, 0);
    control.role = DataBlockRole::Control;
    let control_operation = crate::native::features::FeatureBooleanOperation {
        target: crate::test_support::native_references::boolean_reference(
            0,
            operation.target.offset,
        ),
        tools: [401, 402]
            .into_iter()
            .zip(operation.tools.iter())
            .map(|(value, token)| {
                crate::test_support::native_references::boolean_reference(value, token.offset)
            })
            .collect(),
        ..operation.clone()
    };
    assert!(matches!(
        resolution(&control_operation, &[control, block(3, 401), block(3, 402)],),
        crate::native::segments::BooleanOffsetStoreResolution::Unresolved
    ));
}
