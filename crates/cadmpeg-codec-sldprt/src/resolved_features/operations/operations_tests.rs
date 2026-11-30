//! Tests for the `operations` module.

use super::{
    enrich_history_split_lines, extrusion_operation, feature_inline_operation,
    feature_inline_operation_fields, feature_operation_code, inherit_configuration_operations,
    revolution_operation, revolution_operation_of, SPLIT_LINE_MODE_PROPERTY,
    SPLIT_LINE_PROJECTION_MODE, SPLIT_LINE_TOOL_PROPERTY,
};
use crate::records::FeatureSource;
use crate::records::ObjectId;
use crate::records::{
    Feature, FeatureHistory, FeatureInputClass, FeatureInputLane, FeatureInputName,
};
use cadmpeg_ir::design::options::BooleanOp as Stated;
use cadmpeg_ir::features::operation_settings::BooleanOp;
use std::collections::BTreeMap;

#[test]
fn split_line_projection_mode_requires_one_owned_project_class() {
    let native_feature = |id: &str, source: &str, class: &str| Feature {
        id: id.into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: Some(FeatureSource::try_from(source).expect("test feature source id")),
        ordinal: source.parse().expect("required invariant"),
        name: id.to_string(),
        kind: "Split Line".into(),
        input_class: Some(class.into()),
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    };
    let dimensions = BTreeMap::from([(cadmpeg_core::nonblank_literal!("D1"), "2".into())]);
    let mut split = native_feature("split", "40", "moPLine_c");
    split.parameters.clone_from(&dimensions);
    let mut sketch = native_feature("sketch", "30", "moProfileFeature_c");
    sketch.xml_tag = "Sketch".into();
    sketch.kind = "Sketch".into();
    sketch.parameters = dimensions;
    let mut history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![split, sketch, native_feature("next", "50", "moExtrusion_c")],
    };
    let lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: vec![0; 200].into(),
        classes: vec![FeatureInputClass {
            id: "project".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: 100,
            name: "moPLineProject_c".into(),
        }],
        names: vec![
            FeatureInputName {
                id: "split-name".into(),
                parent: "lane".into(),
                ordinal: 0,
                offset: 20,
                value: "split".into(),
                object_id: ObjectId::from_value(40),
            },
            FeatureInputName {
                id: "next-name".into(),
                parent: "lane".into(),
                ordinal: 1,
                offset: 150,
                value: "next".into(),
                object_id: ObjectId::from_value(50),
            },
        ],
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };

    let mut projected = vec![history.clone()];
    enrich_history_split_lines(&mut projected, std::slice::from_ref(&lane));
    assert_eq!(
        projected[0].features[0]
            .properties
            .get(SPLIT_LINE_MODE_PROPERTY)
            .map(String::as_str),
        Some(SPLIT_LINE_PROJECTION_MODE)
    );
    assert_eq!(
        projected[0].features[0]
            .properties
            .get(SPLIT_LINE_TOOL_PROPERTY)
            .map(String::as_str),
        Some("sketch")
    );

    let mut ambiguous_lane = lane.clone();
    ambiguous_lane.classes.push(FeatureInputClass {
        id: "second-project".into(),
        parent: "lane".into(),
        ordinal: 1,
        offset: 120,
        name: "moPLineProject_c".into(),
    });
    let mut ambiguous = vec![history.clone()];
    enrich_history_split_lines(&mut ambiguous, &[ambiguous_lane]);
    assert!(!ambiguous[0].features[0]
        .properties
        .contains_key(SPLIT_LINE_MODE_PROPERTY));

    let mut duplicate_sketch = history.features[1].clone();
    duplicate_sketch.id = "duplicate-sketch".into();
    duplicate_sketch.source_id = FeatureSource::from_value(20);
    history.features.insert(2, duplicate_sketch);
    let mut ambiguous_tool = vec![history];
    enrich_history_split_lines(&mut ambiguous_tool, &[lane]);
    assert_eq!(
        ambiguous_tool[0].features[0]
            .properties
            .get(SPLIT_LINE_MODE_PROPERTY)
            .map(String::as_str),
        Some(SPLIT_LINE_PROJECTION_MODE)
    );
    assert!(!ambiguous_tool[0].features[0]
        .properties
        .contains_key(SPLIT_LINE_TOOL_PROPERTY));
}
#[test]
fn inline_operation_binds_join_and_cut_to_their_family_words() {
    use crate::records::{FeatureInputLane, FeatureInputName};
    use cadmpeg_ir::design::options::BooleanOp as Stated;

    let value = "F";
    let name_offset = 10usize;
    let mut payload = vec![0; 40];
    let trailer = name_offset + 6 + 2;
    payload[trailer + 4] = 0x40;
    payload[trailer + 5] = 1;
    payload[trailer + 7] = 0xc0;
    payload[trailer + 8..trailer + 12].copy_from_slice(&7u32.to_le_bytes());
    payload[trailer + 16..trailer + 19].copy_from_slice(&[0xff, 0xfe, 0xff]);
    let lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: payload.into(),
        classes: Vec::new(),
        names: Vec::new(),
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };
    let name = FeatureInputName {
        id: "name".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: cadmpeg_core::decode::u64_from_index(name_offset),
        value: value.into(),
        object_id: ObjectId::from_value(7),
    };
    let mut lane = lane;
    lane.native_payload[name_offset - 6..name_offset - 2].copy_from_slice(&1u32.to_le_bytes());
    lane.native_payload[name_offset - 2..name_offset].copy_from_slice(&0x8d9au16.to_le_bytes());
    assert_eq!(
        feature_operation_code(&lane, &name, Some("moICE_c"), None),
        Some(1)
    );
    assert_eq!(
        feature_operation_code(&lane, &name, Some("moExtrusion_c"), None),
        None
    );
    assert_eq!(
        feature_operation_code(&lane, &name, Some("moICE_c"), Some(8)),
        Some(1)
    );
    assert_eq!(feature_inline_operation(&lane, &name), Some(Stated::Join));
    // The 0x01ca family supplies subtraction when its operation byte is zero.
    lane.native_payload[trailer + 4] = 0xca;
    assert_eq!(feature_inline_operation(&lane, &name), Some(Stated::Cut));
    assert!(feature_inline_operation_fields(&lane, &name).is_some());
    lane.native_payload[trailer + 6] = 2;
    assert_eq!(feature_inline_operation(&lane, &name), Some(Stated::Cut));
    lane.native_payload[trailer + 4] = 0x40;
    assert_eq!(feature_inline_operation(&lane, &name), None);
    lane.native_payload[trailer + 5] = 2;
    assert_eq!(
        feature_inline_operation_fields(&lane, &name),
        Some((0x0240, 2))
    );
    assert_eq!(feature_inline_operation(&lane, &name), None);
    lane.native_payload[trailer + 5] = 1;
    lane.native_payload[trailer + 6] = 3;
    assert_eq!(feature_inline_operation_fields(&lane, &name), None);

    lane.native_payload[trailer + 6] = 0;
    lane.native_payload[trailer + 16..trailer + 19].fill(0);
    lane.native_payload.resize(trailer + 40, 0);
    lane.native_payload[trailer + 22..trailer + 24].copy_from_slice(&[1, 0]);
    lane.native_payload[trailer + 24..trailer + 26].copy_from_slice(&0x0185u16.to_le_bytes());
    lane.native_payload[trailer + 38..trailer + 40].copy_from_slice(&0x019fu16.to_le_bytes());
    assert_eq!(feature_inline_operation(&lane, &name), Some(Stated::Join));
    lane.native_payload[trailer + 26..trailer + 30].copy_from_slice(&70_321u32.to_le_bytes());
    assert_eq!(feature_inline_operation(&lane, &name), Some(Stated::Join));
    lane.native_payload[trailer + 26..trailer + 30].fill(0xff);
    assert_eq!(feature_inline_operation_fields(&lane, &name), None);
    lane.native_payload[trailer + 26..trailer + 30].fill(0);
    lane.native_payload[trailer + 38..trailer + 40].fill(0);
    assert_eq!(feature_inline_operation_fields(&lane, &name), None);

    lane.native_payload[trailer + 4] = 0xca;
    lane.native_payload[trailer + 16..trailer + 40].fill(0);
    lane.native_payload[trailer + 18..trailer + 20].copy_from_slice(&[1, 0]);
    lane.native_payload[trailer + 20..trailer + 24].copy_from_slice(&360u32.to_le_bytes());
    lane.native_payload[trailer + 34..trailer + 36].copy_from_slice(&435u16.to_le_bytes());
    assert_eq!(
        feature_inline_operation_fields(&lane, &name),
        Some((0x01ca, 0))
    );
    assert_eq!(feature_inline_operation(&lane, &name), Some(Stated::Cut));

    // The common sparse form has its marker at +22 and final token at +38.
    lane.native_payload[trailer + 16..trailer + 40].fill(0);
    lane.native_payload[trailer + 6] = 2;
    lane.native_payload[trailer + 22..trailer + 24].copy_from_slice(&[1, 0]);
    lane.native_payload[trailer + 24..trailer + 26].copy_from_slice(&0x04efu16.to_le_bytes());
    lane.native_payload[trailer + 38..trailer + 40].copy_from_slice(&0x008bu16.to_le_bytes());
    assert_eq!(
        feature_inline_operation_fields(&lane, &name),
        Some((0x01ca, 2))
    );
    assert_eq!(feature_inline_operation(&lane, &name), Some(Stated::Cut));

    // An older schema stores u64(1) in the field before the final token.
    lane.native_payload[trailer + 30] = 1;
    assert_eq!(
        feature_inline_operation_fields(&lane, &name),
        Some((0x01ca, 2))
    );

    // A compact continuation may retain either secondary family word.
    lane.native_payload[trailer + 16..trailer + 40].fill(0);
    lane.native_payload[trailer + 20..trailer + 22].copy_from_slice(&0x00b3u16.to_le_bytes());
    lane.native_payload[trailer + 22..trailer + 24].copy_from_slice(&[1, 0]);
    lane.native_payload[trailer + 24..trailer + 28].copy_from_slice(&0x0252u32.to_le_bytes());
    lane.native_payload[trailer + 38..trailer + 40].copy_from_slice(&0x0097u16.to_le_bytes());
    assert_eq!(
        feature_inline_operation_fields(&lane, &name),
        Some((0x01ca, 2))
    );
    lane.native_payload[trailer + 20..trailer + 22].copy_from_slice(&0x00b2u16.to_le_bytes());
    assert_eq!(
        feature_inline_operation_fields(&lane, &name),
        Some((0x01ca, 2))
    );
}

#[test]
fn extrusion_form_codes_are_scoped_to_their_native_classes() {
    use cadmpeg_ir::design::options::BooleanOp as Stated;

    assert_eq!(
        extrusion_operation(Some("moExtrusion_c"), 82),
        Some(Stated::Join)
    );
    assert_eq!(
        extrusion_operation(Some("moExtrusion_c"), 4),
        Some(Stated::Join)
    );
    assert_eq!(extrusion_operation(Some("moICE_c"), 82), None);
    for code in [6, 21, 0x3ee4_f8b5] {
        assert_eq!(
            extrusion_operation(Some("moICE_c"), code),
            Some(Stated::Join)
        );
    }
    for code in [0, 1, 2, 5, 7, 10, 14, 15, 22_993] {
        assert_eq!(
            extrusion_operation(Some("moICE_c"), code),
            Some(Stated::Cut)
        );
    }
    assert_eq!(extrusion_operation(Some("moICE_c"), 11), None);
    assert_eq!(extrusion_operation(Some("moICE_c"), u32::MAX), None);
    assert_eq!(extrusion_operation(Some("moExtrusion_c"), 11), None);
    assert_eq!(extrusion_operation(Some("moExtrusion_c"), u32::MAX), None);
}

#[test]
fn ambiguous_form_code_padding_does_not_shift_the_code() {
    let direct_lane = |code: u32, preceding: u32, padding: usize| {
        let class_offset = 32usize;
        let class_name = "moICE_c";
        let name_offset = class_offset + 6 + class_name.len();
        let code_offset = class_offset - 4 - padding;
        let mut payload = vec![0; 128];
        payload[code_offset..code_offset + 4].copy_from_slice(&code.to_le_bytes());
        payload[class_offset..class_offset + 4].copy_from_slice(&[0xff, 0xff, 0x01, 0x00]);
        payload[class_offset + 4..class_offset + 6].copy_from_slice(
            &u16::try_from(class_name.len())
                .expect("class name length fits u16")
                .to_le_bytes(),
        );
        payload[class_offset + 6..name_offset].copy_from_slice(class_name.as_bytes());
        if padding == 4 {
            payload[class_offset - 12..class_offset - 8].copy_from_slice(&preceding.to_le_bytes());
        } else {
            payload[class_offset - 16..class_offset - 12].copy_from_slice(&preceding.to_le_bytes());
        }
        (
            FeatureInputLane {
                id: "lane".into(),
                configuration: None,
                native_payload: payload.into(),
                classes: vec![FeatureInputClass {
                    id: "class".into(),
                    parent: "lane".into(),
                    ordinal: 0,
                    offset: cadmpeg_core::decode::u64_from_index(class_offset),
                    name: class_name.into(),
                }],
                names: Vec::new(),
                scalars: Vec::new(),
                relation_bindings: Vec::new(),
                relation_instances: Vec::new(),
                body_selections: Vec::new(),
                edge_selections: Vec::new(),
                surface_selections: Vec::new(),
                generated_surface_identities: Vec::new(),
                references: Vec::new(),
                sketch_entities: Vec::new(),
            },
            FeatureInputName {
                id: "name".into(),
                parent: "lane".into(),
                ordinal: 0,
                offset: cadmpeg_core::decode::u64_from_index(name_offset),
                value: "Feature".into(),
                object_id: ObjectId::from_value(1),
            },
        )
    };

    let (lane, name) = direct_lane(3, 11, 4);
    assert_eq!(
        feature_operation_code(&lane, &name, Some("moICE_c"), None),
        Some(3)
    );

    let (lane, name) = direct_lane(0, 11, 4);
    assert_eq!(
        feature_operation_code(&lane, &name, Some("moICE_c"), None),
        None
    );

    let (lane, name) = direct_lane(11, 0, 8);
    assert_eq!(
        feature_operation_code(&lane, &name, Some("moICE_c"), None),
        None
    );

    let (lane, name) = direct_lane(0, 11, 4);
    assert_eq!(
        feature_operation_code(&lane, &name, Some("moICE_c"), Some(4)),
        Some(0)
    );

    let (lane, name) = direct_lane(11, 0, 8);
    assert_eq!(
        feature_operation_code(&lane, &name, Some("moICE_c"), Some(8)),
        Some(11)
    );

    let name_offset = 32usize;
    let mut payload = vec![0; 64];
    payload[name_offset - 14..name_offset - 10].copy_from_slice(&11_u32.to_le_bytes());
    payload[name_offset - 2..name_offset].copy_from_slice(&0x8d9a_u16.to_le_bytes());
    let compact_lane = FeatureInputLane {
        id: "compact-lane".into(),
        configuration: None,
        native_payload: payload.into(),
        classes: Vec::new(),
        names: Vec::new(),
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };
    let compact_name = FeatureInputName {
        id: "compact-name".into(),
        parent: "compact-lane".into(),
        ordinal: 0,
        offset: cadmpeg_core::decode::u64_from_index(name_offset),
        value: "Feature".into(),
        object_id: ObjectId::from_value(1),
    };

    assert_eq!(
        feature_operation_code(&compact_lane, &compact_name, Some("moICE_c"), None),
        None
    );
    assert_eq!(
        feature_operation_code(&compact_lane, &compact_name, Some("moICE_c"), Some(8),),
        Some(11)
    );
}

#[test]
fn form_code_padding_follows_the_solidworks_schema_version() {
    use crate::dialect::SldprtDialect;

    assert_eq!(
        SldprtDialect::from_declaration(None).form_code_padding(),
        None
    );
    assert_eq!(
        SldprtDialect::from_declaration(Some("")).form_code_padding(),
        None
    );
    assert_eq!(
        SldprtDialect::from_declaration(Some("11000")).form_code_padding(),
        Some(4)
    );
    assert_eq!(
        SldprtDialect::from_declaration(Some("12000")).form_code_padding(),
        Some(8)
    );
    assert_eq!(
        SldprtDialect::from_declaration(Some("34000")).form_code_padding(),
        Some(8)
    );
}

#[test]
fn revolution_form_eight_joins_and_other_forms_leave_the_operation_unread() {
    for code in [5, 6, 7, 11, 60, 20_322, 22_016] {
        assert_eq!(revolution_operation(Some("moRevolution_c"), code), None);
    }
    assert_eq!(
        revolution_operation(Some("moRevolution_c"), 8),
        Some(Stated::Join)
    );
}

#[test]
fn the_class_of_a_revolved_cut_states_its_operation() {
    let mut record = Feature {
        id: "spin".into(),
        parent: "history".into(),
        xml_tag: "Revolve".into(),
        tree_parent: None,
        source_id: None,
        ordinal: 0,
        name: "Spin".into(),
        kind: "Revolve".into(),
        input_class: Some("moRevCut_c".into()),
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    };
    assert_eq!(
        revolution_operation_of(&record, &[], None),
        Some(Stated::Cut)
    );
    record.input_class = Some("moRevolution_c".into());
    assert_eq!(revolution_operation_of(&record, &[], None), None);
}

#[test]
fn configuration_operation_fallback_fills_only_unresolved_matching_operations() {
    use cadmpeg_ir::features::extents::{
        AngularTermination, ExtrudeDirection, ExtrudeExtent, ExtrudeSide, ExtrudeStart,
        LinearTermination,
    };
    use cadmpeg_ir::features::profiles::{PlanarProfileRef, ProfileRef};
    use cadmpeg_ir::features::revolve::{RevolutionAxis, RevolveConstruction, RevolveExtent};
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::sketches::SketchId;

    let extrude = |op| {
        FeatureDefinition::Operation(FeatureOperation::Extrude {
            profile: ProfileRef::Planar(PlanarProfileRef::Sketch(
                SketchId::mint("synthetic:test:id#sketch").unwrap(),
            )),
            direction: ExtrudeDirection::ProfileNormal {},
            start: ExtrudeStart::ProfilePlane {},
            extent: ExtrudeExtent::OneSided {
                side: ExtrudeSide {
                    termination: LinearTermination::Blind {
                        length: cadmpeg_ir::scalar::NonZeroLength::new(1.0).unwrap(),
                    },
                    draft: None,
                },
            },
            op,
            solid: Some(true),
            face_maker: None,
            inner_wire_taper: None,
            length_along_profile_normal: None,
            allow_multi_profile_faces: None,
        })
    };
    let revolve = |op| {
        FeatureDefinition::Operation(FeatureOperation::Revolve {
            construction: RevolveConstruction::Resolved {
                profile: PlanarProfileRef::Sketch(
                    SketchId::mint("synthetic:test:id#sketch").unwrap(),
                ),
                axis: RevolutionAxis {
                    origin: cadmpeg_ir::features::geometry::FinitePoint3::new(Point3::new(
                        0.0, 0.0, 0.0,
                    ))
                    .unwrap(),
                    direction: cadmpeg_ir::features::geometry::FeatureDirection3::new(
                        Vector3::new(0.0, 0.0, 1.0),
                    )
                    .unwrap(),
                    reference: None,
                },
                extent: RevolveExtent::OneSided {
                    termination: AngularTermination::ThroughAll {},
                },
                solid: Some(true),
                face_maker: None,
                fuse_order: None,
                allow_multi_profile_faces: None,
            },
            op,
        })
    };
    let feature = |id: &str, native_ref: &str, definition| cadmpeg_ir::features::Feature {
        product_definition: None,
        id: cadmpeg_ir::features::FeatureId::mint(id).expect("identity grammar"),
        ordinal: 0,
        name: None,
        suppressed: Some(false),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        source_properties: BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: cadmpeg_ir::features::FeatureContent::default(),
        evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::from_definition(
            definition,
        ),
        native_ref: Some(native_ref.into()),
    };
    let native_feature = |id: &str, class: &str| Feature {
        id: id.into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(1),
        ordinal: 0,
        name: id.to_string(),
        kind: "operation".into(),
        input_class: Some(class.into()),
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    };
    let histories = [FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![
            native_feature("native-extrude", "moExtrusion_c"),
            native_feature("native-revolve", "moRevolution_c"),
        ],
    }];
    let base = vec![
        feature(
            "synthetic:test:id#extrude",
            "native-extrude",
            extrude(BooleanOp::Cut),
        ),
        feature(
            "synthetic:test:id#revolve",
            "native-revolve",
            revolve(BooleanOp::Join),
        ),
    ];
    let mut configured = vec![
        feature(
            "synthetic:test:id#extrude",
            "native-extrude",
            extrude(BooleanOp::Unresolved),
        ),
        feature(
            "synthetic:test:id#revolve",
            "native-revolve",
            revolve(BooleanOp::Unresolved),
        ),
    ];

    inherit_configuration_operations(&mut configured, &base, &histories, &[], None);

    assert!(matches!(
        configured[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Extrude {
            op: BooleanOp::Cut,
            ..
        })
    ));
    assert!(matches!(
        configured[1].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Revolve {
            op: BooleanOp::Join,
            ..
        })
    ));

    configured[0]
        .evaluation
        .set_definition(extrude(BooleanOp::NewBody));
    inherit_configuration_operations(&mut configured, &base, &histories, &[], None);
    assert!(matches!(
        configured[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Extrude {
            op: BooleanOp::NewBody,
            ..
        })
    ));

    let mut operation_lane = FeatureInputLane {
        id: "lane".into(),
        configuration: Some("0".into()),
        native_payload: vec![0; 128].into(),
        classes: vec![FeatureInputClass {
            id: "class".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: 33,
            name: "moExtrusion_c".into(),
        }],
        names: vec![FeatureInputName {
            id: "name".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: 52,
            value: "native-extrude".into(),
            object_id: ObjectId::from_value(1),
        }],
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };
    operation_lane.native_payload[25..29].copy_from_slice(&11_u32.to_le_bytes());
    let mut inherited = vec![feature(
        "synthetic:test:id#extrude",
        "native-extrude",
        extrude(BooleanOp::Unresolved),
    )];
    inherit_configuration_operations(
        &mut inherited,
        &base,
        &histories,
        &[operation_lane.clone()],
        Some(4),
    );
    assert!(matches!(
        inherited[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Extrude {
            op: BooleanOp::Cut,
            ..
        })
    ));

    operation_lane.native_payload[25..29].copy_from_slice(&999_u32.to_le_bytes());
    let mut unresolved = vec![feature(
        "synthetic:test:id#extrude",
        "native-extrude",
        extrude(BooleanOp::Unresolved),
    )];
    inherit_configuration_operations(
        &mut unresolved,
        &base,
        &histories,
        &[operation_lane],
        Some(4),
    );
    assert!(matches!(
        unresolved[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Extrude {
            op: BooleanOp::Unresolved,
            ..
        })
    ));
}

#[test]
fn ambiguous_thin_join_carrier_does_not_resolve_an_operation() {
    use cadmpeg_ir::features::extents::{
        ExtrudeDirection, ExtrudeExtent, ExtrudeSide, ExtrudeStart, LinearTermination,
    };
    use cadmpeg_ir::features::profiles::{PlanarProfileRef, ProfileRef};
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::sketches::SketchId;

    let mut payload = vec![0; 40];
    payload[22..24].copy_from_slice(&0x0140u16.to_le_bytes());
    payload[25] = 0xc0;
    payload[26..30].copy_from_slice(&7u32.to_le_bytes());
    payload[34..37].copy_from_slice(&[0xff, 0xfe, 0xff]);
    let lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: payload.into(),
        classes: Vec::new(),
        names: vec![FeatureInputName {
            id: "name".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: 10,
            value: "F".into(),
            object_id: ObjectId::from_value(7),
        }],
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };
    let native = |class: &str| Feature {
        id: "native".into(),
        parent: "history".into(),
        xml_tag: "Extrusion".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(7),
        ordinal: 0,
        name: "F".into(),
        kind: "Extrusion".into(),
        input_class: Some(class.into()),
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    };
    let project = |class: &str, initial, lanes: &[FeatureInputLane]| {
        let definition = FeatureDefinition::Operation(FeatureOperation::Extrude {
            profile: ProfileRef::Planar(PlanarProfileRef::Sketch(
                SketchId::mint("synthetic:test:id#sketch").unwrap(),
            )),
            direction: ExtrudeDirection::ProfileNormal {},
            start: ExtrudeStart::ProfilePlane {},
            extent: ExtrudeExtent::OneSided {
                side: ExtrudeSide {
                    termination: LinearTermination::Blind {
                        length: cadmpeg_ir::scalar::NonZeroLength::new(1.0).unwrap(),
                    },
                    draft: None,
                },
            },
            op: initial,
            solid: Some(true),
            face_maker: None,
            inner_wire_taper: None,
            length_along_profile_normal: None,
            allow_multi_profile_faces: None,
        });
        let mut features = [cadmpeg_ir::features::Feature {
            product_definition: None,
            id: cadmpeg_ir::features::FeatureId::mint("synthetic:test:id#extrude").unwrap(),
            ordinal: 0,
            name: None,
            suppressed: None,
            dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
            source_properties: BTreeMap::new(),
            source_tag: None,
            source_text: None,
            source_content: cadmpeg_ir::features::FeatureContent::default(),
            native_ref: Some("native".into()),
            evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::from_definition(
                definition,
            ),
        }];
        let histories = [FeatureHistory {
            id: "history".into(),
            part_name: None,
            properties: BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features: vec![native(class)],
        }];
        super::bind_extrusion_operations(&mut features, &histories, lanes, None);
        let lane_names = lanes
            .iter()
            .map(|lane| {
                (
                    lane,
                    crate::resolved_features::scalars::FeatureObjectNames::new(&lane.names),
                )
            })
            .collect::<Vec<_>>();
        if super::ambiguous_thin_join_operation(&histories[0].features[0], &lane_names) {
            let mut base = features.clone();
            base[0].evaluation.edit(|definition, _| {
                let FeatureDefinition::Operation(FeatureOperation::Extrude { op, .. }) = definition
                else {
                    panic!("Extrude feature")
                };
                *op = BooleanOp::Join;
            });
            inherit_configuration_operations(&mut features, &base, &histories, lanes, None);
        }
        let FeatureDefinition::Operation(FeatureOperation::Extrude { op, .. }) =
            features[0].evaluation.definition()
        else {
            panic!("Extrude feature")
        };
        *op
    };
    assert_eq!(
        project(
            "moExtrusion_c",
            BooleanOp::Unresolved,
            std::slice::from_ref(&lane)
        ),
        BooleanOp::Join
    );
    assert_eq!(
        project(
            "moCutThin_c",
            BooleanOp::Unresolved,
            std::slice::from_ref(&lane)
        ),
        BooleanOp::Unresolved
    );
    assert_eq!(
        project("moCutThin_c", BooleanOp::Cut, std::slice::from_ref(&lane)),
        BooleanOp::Cut
    );
    let mut cut = lane.clone();
    cut.native_payload[22..24].copy_from_slice(&0x01cau16.to_le_bytes());
    assert_eq!(
        project(
            "moCutThin_c",
            BooleanOp::Unresolved,
            std::slice::from_ref(&cut)
        ),
        BooleanOp::Cut
    );
    assert_eq!(
        project(
            "moCutThin_c",
            BooleanOp::Unresolved,
            &[cut.clone(), lane.clone()]
        ),
        BooleanOp::Unresolved
    );
    assert_eq!(
        project("moCutThin_c", BooleanOp::Unresolved, &[lane.clone(), cut]),
        BooleanOp::Unresolved
    );
    let mut mismatched = lane.clone();
    mismatched.native_payload[26..30].copy_from_slice(&8u32.to_le_bytes());
    assert_eq!(
        project("moCutThin_c", BooleanOp::Unresolved, &[mismatched]),
        BooleanOp::Unresolved
    );
    for end in 18..37 {
        let mut truncated = lane.clone();
        truncated.native_payload.truncate(end);
        assert_eq!(
            project("moCutThin_c", BooleanOp::Unresolved, &[truncated]),
            BooleanOp::Unresolved
        );
    }
}

#[test]
fn inline_long_zero_tail_requires_all_twelve_zeros_and_final_token() {
    let source = [
        0x00, 0x00, 0x00, 0x00, 0x40, 0x01, 0x00, 0xc0, 0x79, 0x05, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0xff, 0x7f, 0xf1, 0xb8, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x55, 0x45,
    ];
    let name = FeatureInputName {
        id: "name".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 0,
        value: "F".into(),
        object_id: ObjectId::from_value(1401),
    };
    let mut lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: vec![0; 8].into(),
        classes: Vec::new(),
        names: Vec::new(),
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };
    lane.native_payload.extend(source);
    assert_eq!(
        feature_inline_operation_fields(&lane, &name),
        Some((0x0140, 0))
    );
    assert_eq!(feature_inline_operation(&lane, &name), Some(Stated::Join));
    for length in 0..source.len() {
        let mut truncated = lane.clone();
        truncated.native_payload.truncate(8 + length);
        assert_eq!(feature_inline_operation_fields(&truncated, &name), None);
    }
    for offset in [0, 8, 12, 16, 22, 24, 30, 42] {
        let mut bad = lane.clone();
        if offset == 24 || offset == 42 {
            bad.native_payload[8 + offset..10 + offset].fill(0);
        } else {
            bad.native_payload[8 + offset] ^= 2;
        }
        assert_eq!(feature_inline_operation_fields(&bad, &name), None);
    }
    lane.native_payload[12..14].copy_from_slice(&0x01cau16.to_le_bytes());
    lane.native_payload[14] = 2;
    assert_eq!(feature_inline_operation(&lane, &name), Some(Stated::Cut));
}

fn trailer_lane(object_id: u32, trailer: &[u8]) -> (FeatureInputLane, FeatureInputName) {
    let name = FeatureInputName {
        id: "name".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 2,
        value: "F".into(),
        object_id: ObjectId::from_value(object_id),
    };
    let mut payload = vec![0; 2];
    payload.extend([0x4b, 0x87, 0xff, 0xfe, 0xff, 0x01, b'F', 0]);
    payload.extend(trailer);
    payload.extend([b'S', 0, 0, 0, 0, 0, 0, 0]);
    let lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: payload.into(),
        classes: Vec::new(),
        names: vec![name.clone()],
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };
    (lane, name)
}

#[test]
fn boundary_trailers_end_at_the_next_object() {
    let wide = [
        0x00, 0x00, 0x00, 0x00, 0x40, 0x01, 0x00, 0xc0, 0x4e, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x83, 0x88, 0x4b, 0x87, 0xff, 0xfe,
        0xff, 0x0a,
    ];
    let narrow = [
        0x00, 0x00, 0x00, 0x00, 0x40, 0x01, 0x00, 0xc0, 0x54, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x01, 0x00, 0x18, 0x81, 0x4b, 0x87, 0xff, 0xfe, 0xff, 0x06,
    ];
    for (object_id, trailer, marker, next) in
        [(0x4e, &wide[..], 22, 24), (0x54, &narrow[..], 18, 20)]
    {
        let (lane, name) = trailer_lane(object_id, trailer);
        assert_eq!(
            feature_inline_operation_fields(&lane, &name),
            Some((0x0140, 0))
        );
        assert_eq!(feature_inline_operation(&lane, &name), Some(Stated::Join));
        let mut cut = trailer.to_vec();
        cut[4..7].copy_from_slice(&[0xca, 0x01, 0x02]);
        let (lane, name) = trailer_lane(object_id, &cut);
        assert_eq!(feature_inline_operation(&lane, &name), Some(Stated::Cut));

        let mut no_marker = trailer.to_vec();
        no_marker[marker] = 2;
        let mut low_token = trailer.to_vec();
        low_token[next + 1] = 0x08;
        let mut no_name = trailer.to_vec();
        no_name[next + 4] = 0;
        let mut other_name_token = trailer.to_vec();
        other_name_token[next + 2] = 0x4c;
        let mut nonzero_prefix = trailer.to_vec();
        nonzero_prefix[16] = 1;
        for bad in [
            no_marker,
            low_token,
            no_name,
            other_name_token,
            nonzero_prefix,
        ] {
            let (lane, name) = trailer_lane(object_id, &bad);
            assert_eq!(feature_inline_operation_fields(&lane, &name), None);
        }
    }
}

#[test]
fn inline_trailer_replaces_the_classless_extrusion_default_join() {
    use cadmpeg_ir::features::extents::{
        ExtrudeDirection, ExtrudeExtent, ExtrudeSide, ExtrudeStart, LinearTermination,
    };
    use cadmpeg_ir::features::profiles::{PlanarProfileRef, ProfileRef};
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::sketches::SketchId;

    let sparse = |family: u16, operation: u8| {
        let mut trailer = vec![0; 40];
        trailer[4..6].copy_from_slice(&family.to_le_bytes());
        trailer[6] = operation;
        trailer[7] = 0xc0;
        trailer[8..12].copy_from_slice(&7u32.to_le_bytes());
        trailer[22] = 1;
        trailer[24..26].copy_from_slice(&0x0240u16.to_le_bytes());
        trailer[38..40].copy_from_slice(&0x0114u16.to_le_bytes());
        trailer
    };
    let classless = |kind: &str| Feature {
        id: "native".into(),
        parent: "history".into(),
        xml_tag: "Extrusion".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(7),
        ordinal: 0,
        name: "F".into(),
        kind: kind.into(),
        input_class: None,
        suppressed: false,
        parameters: BTreeMap::from([(cadmpeg_core::nonblank_literal!("D1"), "2".into())]),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: vec![crate::records::FeatureContent::Dimension("D1".into())],
    };
    let bind = |native: Feature, lane: &FeatureInputLane| {
        let mut features = [cadmpeg_ir::features::Feature {
            product_definition: None,
            id: cadmpeg_ir::features::FeatureId::mint("synthetic:test:id#extrude").unwrap(),
            ordinal: 0,
            name: None,
            suppressed: None,
            dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
            source_properties: BTreeMap::new(),
            source_tag: None,
            source_text: None,
            source_content: cadmpeg_ir::features::FeatureContent::default(),
            native_ref: Some("native".into()),
            evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::from_definition(
                FeatureDefinition::Operation(FeatureOperation::Extrude {
                    profile: ProfileRef::Planar(PlanarProfileRef::Sketch(
                        SketchId::mint("synthetic:test:id#sketch").unwrap(),
                    )),
                    direction: ExtrudeDirection::ProfileNormal {},
                    start: ExtrudeStart::ProfilePlane {},
                    extent: ExtrudeExtent::OneSided {
                        side: ExtrudeSide {
                            termination: LinearTermination::Blind {
                                length: cadmpeg_ir::scalar::NonZeroLength::new(2.0).unwrap(),
                            },
                            draft: None,
                        },
                    },
                    op: BooleanOp::Join,
                    solid: Some(true),
                    face_maker: None,
                    inner_wire_taper: None,
                    length_along_profile_normal: None,
                    allow_multi_profile_faces: None,
                }),
            ),
        }];
        let histories = [FeatureHistory {
            id: "history".into(),
            part_name: None,
            properties: BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features: vec![native],
        }];
        super::bind_extrusion_operations(
            &mut features,
            &histories,
            std::slice::from_ref(lane),
            None,
        );
        let FeatureDefinition::Operation(FeatureOperation::Extrude { op, .. }) =
            features[0].evaluation.definition()
        else {
            panic!("Extrude feature")
        };
        *op
    };
    let (cut_lane, _) = trailer_lane(7, &sparse(0x01ca, 2));
    let (join_lane, _) = trailer_lane(7, &sparse(0x0140, 0));
    let (bare_lane, _) = trailer_lane(7, &[0; 40]);

    assert_eq!(bind(classless("Extrusion"), &cut_lane), BooleanOp::Cut);
    assert_eq!(bind(classless("Extrusion"), &join_lane), BooleanOp::Join);
    assert_eq!(bind(classless("Extrusion"), &bare_lane), BooleanOp::Join);
    assert_eq!(bind(classless("BossExtrude"), &cut_lane), BooleanOp::Join);
    let mut explicit = classless("Extrusion");
    explicit
        .properties
        .insert(cadmpeg_core::nonblank_literal!("Operation"), "Join".into());
    assert_eq!(bind(explicit, &cut_lane), BooleanOp::Join);
    let mut classed = classless("Extrusion");
    classed.input_class = Some("moExtrusion_c".into());
    assert_eq!(bind(classed, &cut_lane), BooleanOp::Join);
}

mod sweep_consensus;

mod inline_continuations;
