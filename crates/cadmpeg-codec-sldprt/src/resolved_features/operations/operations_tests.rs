//! Tests for the `operations` module.

use super::{
    enrich_history_split_lines, extrusion_operation, feature_inline_operation,
    feature_inline_operation_fields, feature_operation_code, revolution_operation,
    revolution_operation_of, SPLIT_LINE_MODE_PROPERTY, SPLIT_LINE_PROJECTION_MODE,
    SPLIT_LINE_TOOL_PROPERTY,
};
use crate::records::FeatureSource;
use crate::records::ObjectId;
use crate::records::{
    Feature, FeatureHistory, FeatureInputClass, FeatureInputLane, FeatureInputName,
};
use cadmpeg_ir::design::options::BooleanOp as Stated;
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

    // The u16 at +30 is the suppression flag of the lane's configuration.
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

    for code in [1, 2, 4, 11, 82, u32::MAX] {
        assert_eq!(
            extrusion_operation(Some("moExtrusion_c"), code),
            Some((Stated::Join, false))
        );
    }
    assert_eq!(extrusion_operation(Some("moICE_c"), 82), None);
    for code in [3, 0x3ee4_f8b5] {
        assert_eq!(
            extrusion_operation(Some("moICE_c"), code),
            Some((Stated::Join, false))
        );
    }
    for code in [0, 2, 7, 10, 11, 14, 15, 22_993] {
        assert_eq!(
            extrusion_operation(Some("moICE_c"), code),
            Some((Stated::Cut, false))
        );
    }
    for class in [None, Some("moCut_c")] {
        assert_eq!(extrusion_operation(class, 11), Some((Stated::Cut, false)));
    }
    for class in ["moCutThin_c", "moBossThin_c", "moExtruRefSurface_c"] {
        assert_eq!(extrusion_operation(Some(class), 11), None);
    }
    for code in [1, 5] {
        assert_eq!(
            extrusion_operation(Some("moICE_c"), code),
            Some((Stated::Cut, true))
        );
    }
    for code in [6, 21, u32::MAX] {
        assert_eq!(extrusion_operation(Some("moICE_c"), code), None);
    }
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
fn revolution_forms_six_and_eight_join_and_other_forms_leave_the_operation_unread() {
    for code in [5, 7, 11, 60, 20_322, 22_016] {
        assert_eq!(revolution_operation(Some("moRevolution_c"), code), None);
    }
    for code in [6, 8] {
        assert_eq!(
            revolution_operation(Some("moRevolution_c"), code),
            Some(Stated::Join)
        );
    }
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
    record.input_class = Some("moRevCutThin_c".into());
    assert_eq!(
        revolution_operation_of(&record, &[], None),
        Some(Stated::Cut)
    );
    record.input_class = Some("moRevolution_c".into());
    assert_eq!(revolution_operation_of(&record, &[], None), None);
}

#[test]
fn ambiguous_thin_join_carrier_does_not_resolve_an_operation() {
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
    let read = |class: &str, lanes: &[FeatureInputLane]| {
        let record = native(class);
        let names = lanes
            .iter()
            .map(|lane| {
                (
                    lane,
                    crate::resolved_features::scalars::FeatureObjectNames::new(&lane.names),
                )
            })
            .collect::<Vec<_>>();
        super::extrusion_operation_of(&record, std::slice::from_ref(&record), &names, None)
    };
    assert_eq!(
        read("moExtrusion_c", std::slice::from_ref(&lane)),
        Some(Stated::Join)
    );
    assert_eq!(read("moCutThin_c", std::slice::from_ref(&lane)), None);
    let mut cut = lane.clone();
    cut.native_payload[22..24].copy_from_slice(&0x01cau16.to_le_bytes());
    assert_eq!(
        read("moCutThin_c", std::slice::from_ref(&cut)),
        Some(Stated::Cut)
    );
    assert_eq!(read("moCutThin_c", &[cut.clone(), lane.clone()]), None);
    assert_eq!(read("moCutThin_c", &[lane.clone(), cut]), None);
    let mut mismatched = lane.clone();
    mismatched.native_payload[26..30].copy_from_slice(&8u32.to_le_bytes());
    assert_eq!(read("moCutThin_c", &[mismatched]), None);
    for end in 18..37 {
        let mut truncated = lane.clone();
        truncated.native_payload.truncate(end);
        assert_eq!(read("moCutThin_c", &[truncated]), None);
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
fn zero_continuation_compact_trailer_states_the_family_operation() {
    let compact = |family: u16, operation: u8| {
        let mut trailer = vec![0; 40];
        trailer[4..6].copy_from_slice(&family.to_le_bytes());
        trailer[6] = operation;
        trailer[7] = 0xc0;
        trailer[8..12].copy_from_slice(&7u32.to_le_bytes());
        trailer[18] = 1;
        trailer[20..22].copy_from_slice(&0x0274u16.to_le_bytes());
        trailer[34..36].copy_from_slice(&0x00d2u16.to_le_bytes());
        trailer
    };
    let (lane, name) = trailer_lane(7, &compact(0x0140, 0));
    assert_eq!(feature_inline_operation(&lane, &name), Some(Stated::Join));
    let (lane, name) = trailer_lane(7, &compact(0x01ca, 0));
    assert_eq!(
        feature_inline_operation_fields(&lane, &name),
        Some((0x01ca, 0))
    );
    assert_eq!(feature_inline_operation(&lane, &name), Some(Stated::Cut));
    let mut nonzero_continuation = compact(0x01ca, 2);
    nonzero_continuation[16..18].copy_from_slice(&3u16.to_le_bytes());
    let (lane, name) = trailer_lane(7, &nonzero_continuation);
    assert_eq!(feature_inline_operation(&lane, &name), Some(Stated::Cut));
    let mut unbounded = compact(0x01ca, 0);
    unbounded[20..22].copy_from_slice(&0x8000u16.to_le_bytes());
    let (lane, name) = trailer_lane(7, &unbounded);
    assert_eq!(feature_inline_operation(&lane, &name), Some(Stated::Cut));
    for (index, value) in [(18, 2), (22, 1), (34, 0), (36, 1)] {
        let mut broken = compact(0x01ca, 0);
        broken[index] = value;
        let (lane, name) = trailer_lane(7, &broken);
        assert_eq!(
            feature_inline_operation_fields(&lane, &name),
            None,
            "byte {index} of the compact form"
        );
    }
    let mut no_reference = compact(0x01ca, 0);
    no_reference[20..22].copy_from_slice(&0u16.to_le_bytes());
    let (lane, name) = trailer_lane(7, &no_reference);
    assert_eq!(feature_inline_operation_fields(&lane, &name), None);
    let (lane, name) = trailer_lane(7, &compact(0x01ca, 0)[..39]);
    assert_eq!(feature_inline_operation_fields(&lane, &name), None);
}

#[test]
fn inline_trailer_states_a_classless_extrusion_operation() {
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
    let read = |native: Feature, lane: &FeatureInputLane| {
        let names = crate::resolved_features::scalars::FeatureObjectNames::new(&lane.names);
        super::extrusion_operation_of(
            &native,
            std::slice::from_ref(&native),
            &[(lane, names)],
            None,
        )
    };
    let (cut_lane, _) = trailer_lane(7, &sparse(0x01ca, 2));
    let (join_lane, _) = trailer_lane(7, &sparse(0x0140, 0));
    let (bare_lane, _) = trailer_lane(7, &[0; 40]);

    assert_eq!(read(classless("Extrusion"), &cut_lane), Some(Stated::Cut));
    assert_eq!(read(classless("Extrusion"), &join_lane), Some(Stated::Join));
    assert_eq!(read(classless("Extrusion"), &bare_lane), None);
    assert_eq!(
        read(classless("BossExtrude"), &cut_lane),
        Some(Stated::Join)
    );
}

mod sweep_consensus;

mod inline_continuations;
