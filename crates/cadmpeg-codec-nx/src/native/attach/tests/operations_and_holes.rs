// SPDX-License-Identifier: Apache-2.0

use super::labeled;
use crate::native::attach::feature_projection::block_placement;
use crate::native::attach::feature_projection::non_modeling_history_definition;
use crate::native::attach::feature_projection::sphere_body_projection;
use crate::native::attach::feature_projection::FeatureProjectionIndex;
use crate::native::attach::feature_projection::ProjectionArenas;
use crate::native::attach::feature_projection::{label_definition, HoleProjection, LabelSources};
use crate::native::attach::projects_neutral_feature;
use crate::native::attach::text_semantic_annotation;
use crate::native::attach::BodyId;
use crate::native::attach::CadIr;
use crate::native::attach::DeleteBodyField;
use crate::native::attach::{
    boolean_operation_definition, delete_body_definition, extract_body_definition,
    offset_store_trim_body_definition, sew_body_definition, trim_body_definition,
};
use crate::native::features::FeatureBooleanKind;
use crate::native::operation::{
    Block, BlockSize, BodyOperand, DatumKind, Definition, Extrude, FaceOperand, Hole, HoleChamfer,
    HoleExtent, HoleHead, Sphere,
};
use crate::native::segments::BooleanOffsetStoreResolution;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;
use std::collections::BTreeMap;

fn resolved_body(object: u32, body: &str) -> (String, BodyId) {
    (
        format!("nx:om-body-object#{object}"),
        BodyId::mint(body).expect("identity grammar"),
    )
}

fn combine(kind: FeatureBooleanKind, target: BodyOperand, tools: BodyOperand) -> Definition {
    Definition::Combine {
        kind,
        target,
        tools,
    }
}

fn trim(target: BodyOperand, tools: BodyOperand) -> Definition {
    Definition::TrimBody { target, tools }
}

fn hole(label: &str, payload_strings: &[&str]) -> Hole {
    let sources = LabelSources {
        payload_strings,
        ..LabelSources::default()
    };
    match label_definition(label, sources) {
        Definition::Hole(hole) => hole,
        other => panic!("{label} is no hole: {other:?}"),
    }
}

fn unread_hole(head: HoleHead) -> Hole {
    Hole {
        head,
        near_chamfer: None,
        far_chamfer: None,
        diameter: None,
        extent: None,
        positions: Vec::new(),
    }
}

fn native() -> Definition {
    Definition::Native {
        parameters: BTreeMap::new(),
    }
}

#[test]
fn nx_boolean_keeps_body_namespace_proofs_atomic() {
    use cadmpeg_ir::ids::BodyId;

    let operation = crate::native::features::FeatureBooleanOperation {
        id: "boolean#mixed-namespaces".to_string(),
        operation_label: "operation#mixed-namespaces".to_string(),
        kind: crate::native::features::FeatureBooleanKind::Subtract,
        target: crate::test_support::native_references::boolean_reference(94, 0),
        tools: vec![crate::test_support::native_references::boolean_reference(
            122, 1,
        )],
        source_offset: 0,
    };
    let body = BodyId::mint("nx:s18:body#3".to_string()).expect("identity grammar");
    let blocks = BTreeMap::from([(122, "nx:om-data-blocks-3:block#122".to_string())]);

    assert_eq!(
        boolean_operation_definition(
            &operation,
            &BTreeMap::from([(94, 94)]),
            &BooleanOffsetStoreResolution::Complete(blocks.clone()),
            &BTreeMap::from([(94, vec![body])]),
        ),
        combine(
            FeatureBooleanKind::Subtract,
            BodyOperand::Native("nx:om-object-index#94".to_string()),
            BodyOperand::Native("nx:om-object-indices#122".to_string()),
        )
    );
    assert_eq!(
        boolean_operation_definition(
            &operation,
            &BTreeMap::from([(94, 94), (122, 122)]),
            &BooleanOffsetStoreResolution::Unresolved,
            &BTreeMap::from([(
                94,
                vec![BodyId::mint("nx:s18:body#3".to_string()).expect("identity grammar")]
            )]),
        ),
        combine(
            FeatureBooleanKind::Subtract,
            BodyOperand::Native("nx:om-object-index#94".to_string()),
            BodyOperand::Native("nx:om-object-indices#122".to_string()),
        )
    );

    let colliding_blocks = BTreeMap::from([
        (94, "nx:om-data-blocks-3:block#94".to_string()),
        (122, "nx:om-data-blocks-3:block#122".to_string()),
    ]);
    assert_eq!(
        boolean_operation_definition(
            &operation,
            &BTreeMap::from([(94, 94)]),
            &BooleanOffsetStoreResolution::Complete(colliding_blocks.clone()),
            &BTreeMap::from([(
                94,
                vec![BodyId::mint("nx:s18:body#3".to_string()).expect("identity grammar")]
            )]),
        ),
        combine(
            FeatureBooleanKind::Subtract,
            BodyOperand::local(
                vec!["nx:om-data-blocks-3:block#94".to_string()],
                "nx:om-object-index#94".to_string(),
            ),
            BodyOperand::local(
                vec!["nx:om-data-blocks-3:block#122".to_string()],
                "nx:om-object-indices#122".to_string(),
            ),
        )
    );

    let mixed_store_blocks = BTreeMap::from([
        (401, "nx:om-data-blocks-3:block#401".to_string()),
        (402, "nx:om-data-blocks-4:block#402".to_string()),
        (403, "nx:om-data-blocks-4:block#403".to_string()),
    ]);
    let mixed_store_operation = crate::native::features::FeatureBooleanOperation {
        id: "boolean#mixed-stores".to_string(),
        operation_label: "operation#mixed-stores".to_string(),
        kind: crate::native::features::FeatureBooleanKind::Unite,
        target: crate::test_support::native_references::boolean_reference(401, 0),
        tools: vec![
            crate::test_support::native_references::boolean_reference(402, 1),
            crate::test_support::native_references::boolean_reference(403, 2),
        ],
        source_offset: 0,
    };
    assert_eq!(
        boolean_operation_definition(
            &mixed_store_operation,
            &BTreeMap::new(),
            &BooleanOffsetStoreResolution::Complete(mixed_store_blocks.clone()),
            &BTreeMap::new(),
        ),
        combine(
            FeatureBooleanKind::Unite,
            BodyOperand::Native("nx:om-object-index#401".to_string()),
            BodyOperand::Native("nx:om-object-indices#402,403".to_string()),
        )
    );
}

#[test]
fn nx_sew_projects_ordered_body_operands_without_inventing_tolerance() {
    use cadmpeg_ir::ids::BodyId;

    let operand = |ordinal, object_index| crate::native::features::FeatureOperationBodyOperand {
        id: format!("operand#{ordinal}"),
        operation_label: "operation#0".to_string(),
        body_object_index: 10,
        body_reference_ordinal: 0,
        ordinal,
        operand: crate::om::compact::LocatedCompactIndex {
            atom: crate::om::compact::CompactIndexAtom::from_wire(
                object_index,
                &[u8::try_from(object_index).expect("fixture value fits u8")],
            )
            .unwrap(),
            offset: u64::from(ordinal),
        },
        operand_data_block: None,
        segment_body_bindings: vec![format!("binding#{ordinal}")],
    };
    let operands = [operand(0, 20), operand(1, 30)];
    let references = operands.iter().collect::<Vec<_>>();
    let roots = BTreeMap::from([(10, 10), (20, 20), (30, 30)]);

    assert_eq!(
        sew_body_definition(Some(10), &[], &references, &roots, &BTreeMap::new(),),
        Some(Definition::Sew {
            bodies: BodyOperand::local(
                vec![
                    "nx:om-body-object#10".to_string(),
                    "nx:om-body-object#20".to_string(),
                    "nx:om-body-object#30".to_string(),
                ],
                "nx:om-object-indices#10,20,30".to_string(),
            )
        })
    );
    assert!(matches!(
    sew_body_definition(
            Some(736),
            &[],
            &references,
            &roots,
            &BTreeMap::new(),
        ),
     Some(Definition::Sew { bodies: BodyOperand::Local { bodies, .. } }) if bodies == [
            "nx:om-body-object#736",
            "nx:om-body-object#20",
            "nx:om-body-object#30",
        ]));
    let resolved = BTreeMap::from([
        (
            10,
            vec![BodyId::mint("test:model:entity#target".to_string()).expect("identity grammar")],
        ),
        (
            20,
            vec![
                BodyId::mint("test:model:entity#first-tool".to_string()).expect("identity grammar")
            ],
        ),
        (
            30,
            vec![BodyId::mint("test:model:entity#second-tool".to_string())
                .expect("identity grammar")],
        ),
    ]);
    assert_eq!(
        sew_body_definition(Some(10), &[], &references, &roots, &resolved,),
        Some(Definition::Sew {
            bodies: BodyOperand::resolved(
                vec![
                    resolved_body(10, "test:model:entity#target"),
                    resolved_body(20, "test:model:entity#first-tool"),
                    resolved_body(30, "test:model:entity#second-tool")
                ],
                "nx:om-object-indices#10,20,30".to_string()
            )
        })
    );
    assert_eq!(
        sew_body_definition(Some(10), &[], &[], &roots, &BTreeMap::new(),),
        None
    );

    let alias_roots = BTreeMap::from([(10, 10), (20, 20), (30, 20)]);
    assert_eq!(
        sew_body_definition(Some(10), &[], &references, &alias_roots, &BTreeMap::new(),),
        Some(Definition::Sew {
            bodies: BodyOperand::local(
                vec![
                    "nx:om-body-object#10".to_string(),
                    "nx:om-body-object#20".to_string(),
                ],
                "nx:om-object-indices#10,20,30".to_string(),
            )
        })
    );

    let offset_operand = |ordinal: u32, object_index: u32, data_block: &str| {
        crate::native::features::FeatureOperationBodyOperand {
            id: format!("offset-operand#{ordinal}"),
            operation_label: "operation#0".to_string(),
            body_object_index: 72,
            body_reference_ordinal: 0,
            ordinal,
            operand: crate::om::compact::LocatedCompactIndex {
                atom: crate::om::compact::CompactIndexAtom::from_wire(
                    object_index,
                    &[u8::try_from(object_index).expect("fixture value fits u8")],
                )
                .unwrap(),
                offset: u64::from(ordinal),
            },
            operand_data_block: Some(data_block.to_string()),
            segment_body_bindings: Vec::new(),
        }
    };
    let offset_operands = [
        offset_operand(0, 71, "nx:om-data-blocks-4:block#71"),
        offset_operand(1, 70, "nx:om-data-blocks-4:block#70"),
    ];
    let offset_references = offset_operands.iter().collect::<Vec<_>>();
    assert_eq!(
        sew_body_definition(
            None,
            &[(72, "nx:om-data-blocks-4:block#72".to_string())],
            &offset_references,
            &BTreeMap::new(),
            &BTreeMap::new(),
        ),
        Some(Definition::Sew {
            bodies: BodyOperand::local(
                vec![
                    "nx:om-data-blocks-4:block#72".to_string(),
                    "nx:om-data-blocks-4:block#71".to_string(),
                    "nx:om-data-blocks-4:block#70".to_string(),
                ],
                "nx:om-object-indices#72,71,70".to_string(),
            )
        })
    );
    let mut mixed_operands = offset_operands.clone();
    mixed_operands[1].operand_data_block = None;
    mixed_operands[1].segment_body_bindings = vec!["segment-binding".to_string()];
    let mixed_references = mixed_operands.iter().collect::<Vec<_>>();
    assert_eq!(
        sew_body_definition(
            None,
            &[(72, "nx:om-data-blocks-4:block#72".to_string())],
            &mixed_references,
            &BTreeMap::new(),
            &BTreeMap::new(),
        ),
        Some(Definition::Sew {
            bodies: BodyOperand::Native("nx:om-object-indices#72,71,70".to_string())
        })
    );
}

#[test]
fn nx_delete_body_requires_a_primary_body_field() {
    let roots = BTreeMap::from([(20, 20)]);
    assert_eq!(
        delete_body_definition(DeleteBodyField::Native(20), &roots, &BTreeMap::new()),
        Definition::DeleteBody {
            bodies: BodyOperand::local(
                vec!["nx:om-body-object#20".to_string()],
                "nx:om-object-index#20".to_string(),
            )
        }
    );
    assert_eq!(
        delete_body_definition(DeleteBodyField::Native(72), &roots, &BTreeMap::new()),
        Definition::DeleteBody {
            bodies: BodyOperand::local(
                vec!["nx:om-body-object#72".to_string()],
                "nx:om-object-index#72".to_string(),
            )
        }
    );
    assert_eq!(
        delete_body_definition(
            DeleteBodyField::OffsetStore {
                object_index: 72,
                data_block: "nx:om-data-blocks-2:block#72",
            },
            &roots,
            &BTreeMap::new(),
        ),
        Definition::DeleteBody {
            bodies: BodyOperand::local(
                vec!["nx:om-data-blocks-2:block#72".to_string()],
                "nx:om-object-index#72".to_string(),
            )
        }
    );
}

#[test]
fn nx_trim_body_retains_exact_input_store_target_and_tools() {
    let body = (114, "nx:om-data-blocks-2:block#114".to_string());
    let operand = crate::native::features::FeatureOperationBodyOperand {
        id: "operand#0".to_string(),
        operation_label: "operation#0".to_string(),
        body_object_index: 114,
        body_reference_ordinal: 0,
        ordinal: 0,
        operand: crate::om::compact::LocatedCompactIndex {
            atom: crate::om::compact::CompactIndexAtom::from_wire(113, &[113]).unwrap(),
            offset: 0,
        },
        operand_data_block: Some("nx:om-data-blocks-2:block#113".to_string()),
        segment_body_bindings: Vec::new(),
    };
    assert_eq!(
        offset_store_trim_body_definition(std::slice::from_ref(&body), &[&operand],),
        Some(trim(
            BodyOperand::local(
                vec!["nx:om-data-blocks-2:block#114".to_string()],
                "nx:om-object-index#114".to_string(),
            ),
            BodyOperand::local(
                vec!["nx:om-data-blocks-2:block#113".to_string()],
                "nx:om-object-indices#113".to_string(),
            ),
        ))
    );
    assert!(offset_store_trim_body_definition(&[], &[&operand]).is_none());
    assert!(offset_store_trim_body_definition(&[body.clone(), body], &[&operand],).is_none());
    assert_eq!(
        offset_store_trim_body_definition(
            std::slice::from_ref(&(114, "nx:om-data-blocks-2:block#114".to_string())),
            &[],
        ),
        Some(trim(
            BodyOperand::local(
                vec!["nx:om-data-blocks-2:block#114".to_string()],
                "nx:om-object-index#114".to_string(),
            ),
            BodyOperand::Unread,
        ))
    );
}

#[test]
fn nx_trim_body_projects_distinct_target_and_ordered_tools() {
    use cadmpeg_ir::ids::BodyId;

    let operands = [crate::native::features::FeatureOperationBodyOperand {
        id: "operand#0".to_string(),
        operation_label: "operation#0".to_string(),
        body_object_index: 10,
        body_reference_ordinal: 0,
        ordinal: 0,
        operand: crate::om::compact::LocatedCompactIndex {
            atom: crate::om::compact::CompactIndexAtom::from_wire(20, &[20]).unwrap(),
            offset: 0,
        },
        operand_data_block: None,
        segment_body_bindings: vec!["binding#0".to_string()],
    }];
    let references = operands.iter().collect::<Vec<_>>();
    let roots = BTreeMap::from([(10, 10), (20, 20)]);

    assert_eq!(
        trim_body_definition(10, &references, &roots, &BTreeMap::new()),
        trim(
            BodyOperand::local(
                vec!["nx:om-body-object#10".to_string()],
                "nx:om-object-index#10".to_string(),
            ),
            BodyOperand::local(
                vec!["nx:om-body-object#20".to_string()],
                "nx:om-object-indices#20".to_string(),
            ),
        )
    );
    let resolved = BTreeMap::from([
        (
            10,
            vec![BodyId::mint("test:model:entity#target".to_string()).expect("identity grammar")],
        ),
        (
            20,
            vec![BodyId::mint("test:model:entity#tool".to_string()).expect("identity grammar")],
        ),
    ]);
    assert_eq!(
        trim_body_definition(10, &references, &roots, &resolved),
        trim(
            BodyOperand::resolved(
                vec![resolved_body(10, "test:model:entity#target")],
                "nx:om-object-index#10".to_string()
            ),
            BodyOperand::resolved(
                vec![resolved_body(20, "test:model:entity#tool")],
                "nx:om-object-indices#20".to_string()
            ),
        )
    );
    assert_eq!(
        trim_body_definition(10, &[], &roots, &BTreeMap::new()),
        trim(
            BodyOperand::local(
                vec!["nx:om-body-object#10".to_string()],
                "nx:om-object-index#10".to_string(),
            ),
            BodyOperand::Unread,
        )
    );

    let same_body = BTreeMap::from([(10, 10), (20, 10)]);
    assert_eq!(
        trim_body_definition(10, &references, &same_body, &BTreeMap::new(),),
        trim(
            BodyOperand::Native("nx:om-object-index#10".to_string()),
            BodyOperand::Native("nx:om-object-indices#20".to_string())
        )
    );

    let mut mixed_operand = operands[0].clone();
    mixed_operand.operand_data_block = Some("nx:om-data-blocks-2:block#20".to_string());
    mixed_operand.segment_body_bindings.clear();
    let mixed_references = vec![&mixed_operand];
    assert_eq!(
        trim_body_definition(10, &mixed_references, &roots, &BTreeMap::new(),),
        trim(
            BodyOperand::Native("nx:om-object-index#10".to_string()),
            BodyOperand::Native("nx:om-object-indices#20".to_string())
        )
    );
}

#[test]
fn nx_named_operation_families_preserve_unresolved_semantics() {
    let simple = |template| hole("SIMPLE HOLE", &[template]);
    assert_eq!(
        simple("Hole_GeneralHole_Simple_Through_StartChamfer_EndChamfer"),
        Hole {
            near_chamfer: Some(HoleChamfer::Unread),
            far_chamfer: Some(HoleChamfer::Unread),
            extent: Some(HoleExtent::Through),
            ..unread_hole(HoleHead::Plain)
        }
    );
    assert_eq!(simple("unrelated"), unread_hole(HoleHead::Plain));
    assert_eq!(
        hole("CBORE_HOLE", &["Hole_GeneralHole_Counterbored_Through"]),
        Hole {
            extent: Some(HoleExtent::Through),
            ..unread_hole(HoleHead::Counterbore(None))
        }
    );
    assert_eq!(
        simple("Hole_GeneralHole_Simple_Blind"),
        unread_hole(HoleHead::Plain)
    );
    assert_eq!(
        hole("CSUNK_HOLE", &["Hole_GeneralHole_Countersunk_Through"]),
        Hole {
            extent: Some(HoleExtent::Through),
            ..unread_hole(HoleHead::Countersink)
        }
    );
    for competing in [
        "Hole_GeneralHole_Simple_Through_StartChamfer_EndChamfer",
        "Hole_Unknown",
    ] {
        assert_eq!(
            hole(
                "SIMPLE HOLE",
                &[
                    "Hole_GeneralHole_Simple_Through_StartChamfer_EndChamfer",
                    competing,
                ],
            ),
            unread_hole(HoleHead::Plain)
        );
    }
    assert_eq!(labeled("DATUM_PLANE"), Definition::Datum(DatumKind::Plane));
    assert_eq!(
        labeled("EXTRACT_DATUM_PLANE"),
        Definition::Datum(DatumKind::Plane)
    );
    assert_eq!(
        labeled("DATUM_CSYS"),
        Definition::Datum(DatumKind::CoordinateSystem)
    );
    assert_eq!(labeled("MASTER SNAPSHOT BODY"), Definition::Snapshot);
    assert_eq!(labeled("TEXT"), native());
    assert!(!projects_neutral_feature("TEXT"));
    let block = Block {
        size: Some(BlockSize {
            values: [10.0, 20.0, 30.0]
                .map(|size| cadmpeg_ir::scalar::PositiveLength::new(size).unwrap()),
            expressions: ["length", "width", "height"].map(str::to_owned),
        }),
        ..Block::default()
    };
    let sources = LabelSources {
        block: block.clone(),
        ..LabelSources::default()
    };
    assert_eq!(label_definition("BLOCK", sources), Definition::Block(block));
    assert_eq!(labeled("BLOCK"), Definition::Block(Block::default()));
}

#[test]
fn nx_extract_string_projects_as_history_only_without_semantic_lanes() {
    let object_indices = [None; 4];
    let source_properties = BTreeMap::from([
        ("object_index.0".to_string(), "null".to_string()),
        ("object_index.1".to_string(), "null".to_string()),
        ("object_index.2".to_string(), "null".to_string()),
        ("object_index.3".to_string(), "null".to_string()),
        ("operation_record".to_string(), "record".to_string()),
        (
            "operation_terminal_frame".to_string(),
            "terminal".to_string(),
        ),
    ]);
    assert_eq!(
        non_modeling_history_definition(
            "EXTRACT_STRING",
            &object_indices,
            &[],
            0,
            0,
            0,
            &source_properties,
        ),
        Some(Definition::HistoryNode)
    );

    let rejected = [
        (
            [Some(7), None, None, None],
            Vec::new(),
            0,
            0,
            0,
            source_properties.clone(),
        ),
        (
            object_indices,
            vec![BodyId::mint("test:model:entity#body").expect("identity grammar")],
            0,
            0,
            0,
            source_properties.clone(),
        ),
        (
            object_indices,
            Vec::new(),
            1,
            0,
            0,
            source_properties.clone(),
        ),
        (
            object_indices,
            Vec::new(),
            0,
            1,
            0,
            source_properties.clone(),
        ),
        (
            object_indices,
            Vec::new(),
            0,
            0,
            1,
            source_properties.clone(),
        ),
    ];
    for (object_indices, outputs, body_references, body_operands, strings, properties) in rejected {
        assert!(non_modeling_history_definition(
            "EXTRACT_STRING",
            &object_indices,
            &outputs,
            body_references,
            body_operands,
            strings,
            &properties,
        )
        .is_none());
    }

    let mut extra_property = source_properties.clone();
    extra_property.insert("input_block.0".into(), "block".into());
    assert!(non_modeling_history_definition(
        "EXTRACT_STRING",
        &object_indices,
        &[],
        0,
        0,
        0,
        &extra_property,
    )
    .is_none());
}

#[test]
fn nx_text_payload_projects_semantic_text_and_font_family() {
    let annotation = text_semantic_annotation("nx:test:text#1", &["plate label", "Arial"])
        .expect("annotation admission")
        .expect("valid text annotation");
    assert_eq!(annotation.object.as_str(), "nx:test:text#1");
    assert_eq!(
        annotation.kind,
        cadmpeg_ir::semantic_annotations::SemanticAnnotationKind::Text
    );
    assert_eq!(annotation.text, ["plate label"]);
    assert_eq!(annotation.parameters["font_family"], "Arial");
    assert_eq!(annotation.native_ref.as_deref(), Some("nx:test:text#1"));

    let empty = text_semantic_annotation("nx:test:text#empty", &["", ""])
        .expect("annotation admission")
        .expect("empty text fields remain a valid annotation");
    assert_eq!(empty.text, [""]);
    assert_eq!(empty.parameters["font_family"], "");

    assert!(
        text_semantic_annotation("nx:test:text#2", &["ambiguous", "Arial", "extra"])
            .unwrap()
            .is_none()
    );
}

#[test]
fn nx_extract_body_projects_its_primary_source_namespace() {
    use cadmpeg_ir::ids::BodyId;

    let roots = BTreeMap::from([(20, 20)]);
    let bodies = BTreeMap::from([(
        20,
        vec![BodyId::mint("test:model:entity#body".to_string()).expect("identity grammar")],
    )]);
    assert_eq!(
        extract_body_definition(Some(20), &[], &roots, &bodies),
        Definition::ExtractBody {
            source: BodyOperand::resolved(
                vec![resolved_body(20, "test:model:entity#body")],
                "nx:om-object-index#20".to_string()
            )
        }
    );
    assert_eq!(
        extract_body_definition(
            None,
            &[(72, "nx:om-data-blocks-2:block#72".to_string())],
            &roots,
            &BTreeMap::new(),
        ),
        Definition::ExtractBody {
            source: BodyOperand::local(
                vec!["nx:om-data-blocks-2:block#72".to_string()],
                "nx:om-object-index#72".to_string(),
            )
        }
    );
    assert_eq!(
        extract_body_definition(
            None,
            &[
                (72, "nx:om-data-blocks-2:block#72".to_string()),
                (73, "nx:om-data-blocks-2:block#73".to_string()),
            ],
            &roots,
            &BTreeMap::new(),
        ),
        Definition::ExtractBody {
            source: BodyOperand::Unread
        }
    );
}

#[test]
fn nx_mainstream_operation_labels_project_typed_unresolved_definitions() {
    for (label, kind) in [
        ("UNITE", FeatureBooleanKind::Unite),
        ("SUBTRACT", FeatureBooleanKind::Subtract),
        ("INTERSECT", FeatureBooleanKind::Intersect),
    ] {
        assert_eq!(
            labeled(label),
            Definition::Combine {
                kind,
                target: BodyOperand::Unread,
                tools: BodyOperand::Unread,
            }
        );
    }
    assert_eq!(
        labeled("EXTRACT_BODY"),
        Definition::ExtractBody {
            source: BodyOperand::Unread,
        }
    );
    assert_eq!(labeled("SKIN"), Definition::Loft);
    assert_eq!(labeled("Studio Surface"), Definition::FreeformSurface);
    assert_eq!(labeled("POINT"), Definition::Datum(DatumKind::Point));
    assert_eq!(labeled("DRAFT"), Definition::Draft);
    assert_eq!(
        labeled("HOLE PACKAGE"),
        Definition::Hole(unread_hole(HoleHead::Unread))
    );
    let sources = LabelSources {
        hole: HoleProjection {
            diameter: Some(cadmpeg_ir::scalar::Length::new(8.0).unwrap()),
            ..HoleProjection::default()
        },
        ..LabelSources::default()
    };
    assert_eq!(
        label_definition("HOLE PACKAGE", sources),
        Definition::Hole(Hole {
            diameter: Some(cadmpeg_ir::scalar::PositiveLength::new(8.0).unwrap()),
            ..unread_hole(HoleHead::Unread)
        })
    );
    assert_eq!(labeled("RIB"), Definition::Rib);
    assert_eq!(labeled("BLEND"), native());
    assert_eq!(labeled("FACE_BLEND"), native());
    assert_eq!(labeled("CPROJ"), Definition::ProjectedCurve);
    assert_eq!(labeled("TRIMMED_SH"), Definition::TrimSheet);
    assert_eq!(labeled("EXTEND_SHEET"), Definition::ExtendSheet);
    assert_eq!(labeled("CHAMFER"), Definition::Chamfer);
    assert_eq!(
        labeled("SEW"),
        Definition::Sew {
            bodies: BodyOperand::Unread,
        }
    );
    assert_eq!(
        labeled("TRIM BODY"),
        Definition::TrimBody {
            target: BodyOperand::Unread,
            tools: BodyOperand::Unread,
        }
    );
    assert_eq!(labeled("EXTRUDE"), Definition::Extrude(Extrude::default()));
    assert_eq!(
        labeled("OFFSET"),
        Definition::Offset {
            faces: FaceOperand::Unread,
            distance: None,
        }
    );
    assert_eq!(
        labeled("THICKEN_SHEET"),
        Definition::Thicken {
            faces: FaceOperand::Unread,
            thickness: None,
            side: None,
        }
    );
    for label in [
        "Pattern Feature",
        "Pattern Geometry",
        "Geometry Instance",
        "IDENTICAL INSTANCE OUTPUT",
        "Instance Feature",
    ] {
        assert_eq!(labeled(label), Definition::Pattern);
    }
}

#[test]
fn nx_container_record_is_not_a_modeling_feature() {
    assert!(!projects_neutral_feature("Container"));
    assert!(projects_neutral_feature("EXTRUDE"));
}

#[test]
fn nx_block_placement_requires_native_dimensions_and_unique_axes() {
    ({
        let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
        let dimensions = [10.0, 20.0, 30.0];
        for axis in 0..3 {
            let mut surfaces = ir
                .geometry
                .surfaces
                .iter_mut()
                .filter_map(|surface| {
                    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) =
                        &mut surface.geometry
                    else {
                        return None;
                    };
                    let normal = plane_surface.frame().axis().as_raw();
                    let components = [normal.x.abs(), normal.y.abs(), normal.z.abs()];
                    (components[axis] > 0.5).then_some(plane_surface)
                })
                .collect::<Vec<_>>();
            assert_eq!(surfaces.len(), 2);
            surfaces.sort_by(|first, second| {
                let first = first.origin();
                let second = second.origin();
                [first.x, first.y, first.z][axis].total_cmp(&[second.x, second.y, second.z][axis])
            });
            for (index, surface) in surfaces.into_iter().enumerate() {
                let origin = surface.origin();
                let normal = surface.frame().axis().as_raw();
                let u_axis = surface.frame().reference().as_raw();
                let mut origin = *origin;
                let coordinate = if index == 0 { 0.0 } else { dimensions[axis] };
                match axis {
                    0 => origin.x = coordinate,
                    1 => origin.y = coordinate,
                    2 => origin.z = coordinate,
                    _ => unreachable!(),
                }
                *surface =
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(origin, *normal, *u_axis)
                        .unwrap();
            }
        }
        let output = ir.geometry.bodies[0].id.clone();
        let block = |ir: &CadIr, dimensions, outputs: &[BodyId]| {
            let index = FeatureProjectionIndex::new(ProjectionArenas::of(ir));
            block_placement(&index, &ir.tolerances, dimensions, outputs)
        };
        let placement = |ir: &CadIr, dimensions, outputs: &[BodyId]| {
            block(ir, dimensions, outputs).map(|(_, transform)| transform)
        };

        assert_eq!(
            placement(&ir, dimensions, std::slice::from_ref(&output)),
            Some(cadmpeg_ir::transform::Transform::identity())
        );
        assert_eq!(
            block(&ir, dimensions, &[]),
            Some((output.clone(), cadmpeg_ir::transform::Transform::identity()))
        );
        assert_eq!(
            placement(&ir, dimensions, &[]),
            Some(cadmpeg_ir::transform::Transform::identity())
        );
        assert_eq!(
            placement(&ir, dimensions, &[output.clone(), output.clone()],),
            None
        );
        assert_eq!(
            placement(&ir, [10.0, 10.0, 30.0], std::slice::from_ref(&output),),
            None
        );

        let mut repeated = ir.clone();
        let high_y = repeated
            .geometry
            .surfaces
            .iter_mut()
            .find_map(|surface| {
                let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) =
                    &mut surface.geometry
                else {
                    return None;
                };
                let origin = plane_surface.origin();
                let normal = plane_surface.frame().axis().as_raw();
                (normal.y.abs() > 0.5 && origin.y > 0.0).then_some(plane_surface)
            })
            .expect("positive y plane");
        let origin = high_y.origin();
        let normal = high_y.frame().axis().as_raw();
        let u_axis = high_y.frame().reference().as_raw();
        let mut origin = *origin;
        origin.y = 10.0;
        *high_y = cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(origin, *normal, *u_axis)
            .unwrap();
        assert_eq!(
            placement(&repeated, [10.0, 10.0, 30.0], std::slice::from_ref(&output),),
            None
        );

        let mut stepped = ir.clone();
        let mut intermediate_surface = stepped
        .geometry
        .surfaces
        .iter()
        .find(|surface| {
            matches!(&surface.geometry, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface))
            if {
                let normal = plane_surface.frame().axis().as_raw();
                normal.x.abs() > 0.5
            })
        })
        .expect("x-normal plane")
        .clone();
        intermediate_surface.id =
            cadmpeg_ir::ids::SurfaceId::mint("test:model:entity#intermediate-plane")
                .expect("identity grammar");
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) =
            &mut intermediate_surface.geometry
        else {
            unreachable!()
        };
        let origin = plane_surface.origin();
        let normal = plane_surface.frame().axis().as_raw();
        let u_axis = plane_surface.frame().reference().as_raw();
        let mut origin = *origin;
        origin.x = 5.0;
        *plane_surface =
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(origin, *normal, *u_axis)
                .unwrap();
        stepped.geometry.surfaces.push(intermediate_surface);
        let mut intermediate_face = stepped.geometry.faces.first().expect("cube face").clone();
        intermediate_face.id = cadmpeg_ir::ids::FaceId::mint("test:model:entity#intermediate-face")
            .expect("identity grammar");
        intermediate_face.surface =
            cadmpeg_ir::ids::SurfaceId::mint("test:model:entity#intermediate-plane")
                .expect("identity grammar");
        intermediate_face.loops = cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new());
        stepped.geometry.faces.push(intermediate_face);
        assert_eq!(
            placement(&stepped, dimensions, std::slice::from_ref(&output)),
            None
        );

        let mut nonplanar = ir.clone();
        nonplanar.geometry.surfaces[0].geometry =
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
                cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
                    cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    1.0,
                )
                .unwrap(),
            ));
        assert_eq!(
            placement(&nonplanar, dimensions, std::slice::from_ref(&output)),
            None
        );

        let mut missing_surface = ir.clone();
        let removed = missing_surface
            .geometry
            .surfaces
            .pop()
            .expect("cube surface");
        assert!(missing_surface
            .geometry
            .faces
            .iter()
            .any(|face| face.surface == removed.id));
        assert_eq!(placement(&missing_surface, dimensions, &[]), None);

        let mut curved_feature = ir.clone();
        let mut curved_surface = curved_feature.geometry.surfaces[0].clone();
        curved_surface.id =
            cadmpeg_ir::ids::SurfaceId::mint("test:model:entity#later-curved-surface")
                .expect("identity grammar");
        curved_surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
                cadmpeg_ir::math::Point3::new(5.0, 10.0, 15.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .unwrap(),
        ));
        curved_feature.geometry.surfaces.push(curved_surface);
        let mut curved_face = curved_feature.geometry.faces[0].clone();
        curved_face.id = cadmpeg_ir::ids::FaceId::mint("test:model:entity#later-curved-face")
            .expect("identity grammar");
        curved_face.surface =
            cadmpeg_ir::ids::SurfaceId::mint("test:model:entity#later-curved-surface")
                .expect("identity grammar");
        curved_face.loops = cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new());
        curved_feature.geometry.faces.push(curved_face);
        assert_eq!(
            placement(&curved_feature, dimensions, &[]),
            Some(cadmpeg_ir::transform::Transform::identity())
        );

        let mut sheet = ir.clone();
        sheet.geometry.bodies[0].kind = cadmpeg_ir::topology::BodyKind::Sheet;
        assert_eq!(
            placement(&sheet, dimensions, std::slice::from_ref(&output)),
            None
        );

        let mut disconnected = ir.clone();
        let mut second_region = disconnected.geometry.regions[0].clone();
        second_region.id = cadmpeg_ir::ids::RegionId::mint("test:model:entity#second-region")
            .expect("identity grammar");
        second_region.set_shells(Vec::new());
        disconnected.geometry.regions.push(second_region);
        assert_eq!(
            placement(&disconnected, dimensions, std::slice::from_ref(&output),),
            None
        );
    });
}

#[test]
fn nx_sphere_projection_requires_one_complete_spherical_body() {
    ({
        let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
        let body = ir.geometry.bodies[0].id.clone();
        let face = ir.geometry.faces[0].id.clone();
        let surface = ir.geometry.faces[0].surface.clone();
        ir.geometry.faces.retain(|candidate| candidate.id == face);
        ir.geometry
            .surfaces
            .retain(|candidate| candidate.id == surface);
        ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
                Point3::new(1.0, 2.0, 3.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                f64::EPSILON,
            )
            .unwrap(),
        ));
        let sphere = |ir: &CadIr, outputs: &[BodyId]| {
            sphere_body_projection(
                &FeatureProjectionIndex::new(ProjectionArenas::of(ir)),
                outputs,
            )
        };

        assert_eq!(
            sphere(&ir, &[]),
            Some((
                body.clone(),
                Sphere {
                    center: cadmpeg_ir::features::geometry::FinitePoint3::new(Point3::new(
                        1., 2., 3.
                    ))
                    .expect("literal sphere center is finite"),
                    radius: cadmpeg_ir::scalar::PositiveLength::new(f64::EPSILON)
                        .expect("the sphere radius is positive")
                }
            ))
        );
        assert_eq!(
            sphere(&ir, std::slice::from_ref(&body)),
            Some((
                body.clone(),
                Sphere {
                    center: cadmpeg_ir::features::geometry::FinitePoint3::new(Point3::new(
                        1., 2., 3.
                    ))
                    .expect("literal sphere center is finite"),
                    radius: cadmpeg_ir::scalar::PositiveLength::new(f64::EPSILON)
                        .expect("the sphere radius is positive")
                }
            ))
        );
        let mut shadowed = ir.clone();
        let mut shadow = shadowed.geometry.surfaces[0].clone();
        shadow.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
        shadowed.geometry.surfaces.push(shadow);
        assert_eq!(
            sphere(&shadowed, std::slice::from_ref(&body)),
            sphere(&ir, std::slice::from_ref(&body))
        );
        shadowed.geometry.surfaces.swap(0, 1);
        assert!(sphere(&shadowed, std::slice::from_ref(&body)).is_none());

        let mut second_body = ir.geometry.bodies[0].clone();
        second_body.id = BodyId::mint("test:model:entity#second-body").expect("identity grammar");
        let mut second_region = ir.geometry.regions[0].clone();
        second_region.id = cadmpeg_ir::ids::RegionId::mint("test:model:entity#second-region")
            .expect("identity grammar");
        second_region.body = second_body.id.clone();
        second_region.set_shells(vec![cadmpeg_ir::ids::ShellId::mint(
            "test:model:entity#second-shell",
        )
        .expect("identity grammar")]);
        let mut second_shell = ir.geometry.shells[0].clone();
        second_shell.id = cadmpeg_ir::ids::ShellId::mint("test:model:entity#second-shell")
            .expect("identity grammar");
        second_shell.region = second_region.id.clone();
        let mut second_face = ir.geometry.faces[0].clone();
        second_face.id = cadmpeg_ir::ids::FaceId::mint("test:model:entity#second-face")
            .expect("identity grammar");
        second_face.shell = second_shell.id.clone();
        second_face.surface = cadmpeg_ir::ids::SurfaceId::mint("test:model:entity#second-surface")
            .expect("identity grammar");
        let mut second_surface = ir.geometry.surfaces[0].clone();
        second_surface.id = second_face.surface.clone();
        ir.geometry.bodies.push(second_body);
        ir.geometry.regions.push(second_region);
        ir.geometry.shells.push(second_shell);
        ir.geometry.faces.push(second_face);
        ir.geometry.surfaces.push(second_surface);

        assert!(sphere(&ir, &[]).is_none());
        assert!(sphere(
            &ir,
            &[
                body,
                BodyId::mint("test:model:entity#second-body").expect("identity grammar")
            ]
        )
        .is_none());
    });
}

mod hole_geometry;

mod provisional_blocks;

#[test]
fn nx_combined_projection_keeps_native_parameters_without_target_face_semantics() {
    let parameters = BTreeMap::from([(cadmpeg_core::nonblank_literal!("p7"), "23".to_string())]);
    let sources = LabelSources {
        native_parameters: parameters.clone(),
        ..LabelSources::default()
    };
    assert_eq!(
        label_definition("CPROJ_CMB", sources),
        Definition::CombinedProjection { parameters }
    );
}
