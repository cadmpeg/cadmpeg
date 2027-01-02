//! Tests for the `operations` module.

use super::{
    enrich_history_split_lines, extrusion_operation, SPLIT_LINE_MODE_PROPERTY,
    SPLIT_LINE_PROJECTION_MODE, SPLIT_LINE_TOOL_PROPERTY,
};
use crate::records::FeatureSource;
use crate::records::ObjectId;
use crate::records::{
    Feature, FeatureHistory, FeatureInputClass, FeatureInputLane, FeatureInputName,
};
use crate::resolved_features::stream_votes::StreamVotes;
use cadmpeg_ir::design::options::BooleanOp as Stated;
use cadmpeg_test_support::bytes::set_fields;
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
    enrich_history_split_lines(
        &mut projected,
        std::slice::from_ref(&lane),
        &StreamVotes::default(),
    );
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
    enrich_history_split_lines(&mut ambiguous, &[ambiguous_lane], &StreamVotes::default());
    assert!(!ambiguous[0].features[0]
        .properties
        .contains_key(SPLIT_LINE_MODE_PROPERTY));

    let mut duplicate_sketch = history.features[1].clone();
    duplicate_sketch.id = "duplicate-sketch".into();
    duplicate_sketch.source_id = FeatureSource::from_value(20);
    history.features.insert(2, duplicate_sketch);
    let mut ambiguous_tool = vec![history];
    enrich_history_split_lines(&mut ambiguous_tool, &[lane], &StreamVotes::default());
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
fn ambiguous_thin_join_carrier_does_not_resolve_an_operation() {
    let mut payload = vec![0; 40];
    set_fields(&mut payload, "@22 u16:0x0140 @25 c0 u32:7 @34 ff fe ff");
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
        super::extrusion_operation_of(
            &record,
            std::slice::from_ref(&record),
            &names,
            None,
            &crate::resolved_features::stream_votes::StreamVotes::default(),
        )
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
fn revolution_operation_of_rejects_disagreeing_non_join_lane() {
    fn names(
        lanes: &[FeatureInputLane],
    ) -> Vec<(
        &FeatureInputLane,
        crate::resolved_features::scalars::FeatureObjectNames<'_>,
    )> {
        lanes
            .iter()
            .map(|lane| {
                (
                    lane,
                    crate::resolved_features::scalars::FeatureObjectNames::new(&lane.names),
                )
            })
            .collect()
    }
    let lane_with_code = |id: &str, code: u32| {
        let mut payload = vec![0; 40];
        payload[6..10].copy_from_slice(&code.to_le_bytes());
        payload[18..20].copy_from_slice(&0x8001u16.to_le_bytes());
        let name = FeatureInputName {
            id: format!("{id}-name"),
            parent: id.into(),
            ordinal: 0,
            offset: 20,
            value: "Revolve1".into(),
            object_id: ObjectId::from_value(7),
        };
        FeatureInputLane {
            id: id.into(),
            configuration: None,
            native_payload: payload.into(),
            classes: Vec::new(),
            names: vec![name],
            scalars: Vec::new(),
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: Vec::new(),
        }
    };
    let record = Feature {
        id: "rev".into(),
        parent: "history".into(),
        xml_tag: "Revolution".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(7),
        ordinal: 0,
        name: "Revolve1".into(),
        kind: "Revolution".into(),
        input_class: Some("moRevolution_c".into()),
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    };
    let join = lane_with_code("join", 6);
    let other = lane_with_code("other", 9);
    assert_eq!(
        super::revolution_operation_of(
            &record,
            &names(std::slice::from_ref(&join)),
            Some(8),
            &crate::resolved_features::stream_votes::StreamVotes::default()
        ),
        Some(Stated::Join)
    );
    assert_eq!(
        super::revolution_operation_of(
            &record,
            &names(&[join, other]),
            Some(8),
            &crate::resolved_features::stream_votes::StreamVotes::default()
        ),
        None
    );
}

#[test]
fn lane_operation_rejects_disagreeing_unmapped_lane() {
    fn names(
        lanes: &[FeatureInputLane],
    ) -> Vec<(
        &FeatureInputLane,
        crate::resolved_features::scalars::FeatureObjectNames<'_>,
    )> {
        lanes
            .iter()
            .map(|lane| {
                (
                    lane,
                    crate::resolved_features::scalars::FeatureObjectNames::new(&lane.names),
                )
            })
            .collect()
    }
    let lane_with_code = |id: &str, code: u32| {
        let mut payload = vec![0; 40];
        payload[6..10].copy_from_slice(&code.to_le_bytes());
        payload[18..20].copy_from_slice(&0x8001u16.to_le_bytes());
        let name = FeatureInputName {
            id: format!("{id}-name"),
            parent: id.into(),
            ordinal: 0,
            offset: 20,
            value: "Cut1".into(),
            object_id: ObjectId::from_value(7),
        };
        FeatureInputLane {
            id: id.into(),
            configuration: Some(id.into()),
            native_payload: payload.into(),
            classes: Vec::new(),
            names: vec![name],
            scalars: Vec::new(),
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: Vec::new(),
        }
    };
    let record = Feature {
        id: "cut".into(),
        parent: "history".into(),
        xml_tag: "Cut".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(7),
        ordinal: 0,
        name: "Cut1".into(),
        kind: "Cut".into(),
        input_class: Some("moCut_c".into()),
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    };
    let cut = lane_with_code("cut", 11);
    let unmapped = lane_with_code("unmapped", 6);
    assert_eq!(
        super::lane_operation(
            &record,
            &names(std::slice::from_ref(&cut)),
            Some(8),
            false,
            &crate::resolved_features::stream_votes::StreamVotes::default()
        ),
        Some((Stated::Cut, false))
    );
    assert_eq!(
        super::lane_operation(
            &record,
            &names(&[cut, unmapped]),
            Some(8),
            false,
            &crate::resolved_features::stream_votes::StreamVotes::default()
        ),
        None
    );
}

#[test]
fn extrusion_form_11_cut_rejects_unreadable_lane() {
    fn names(
        lanes: &[FeatureInputLane],
    ) -> Vec<(
        &FeatureInputLane,
        crate::resolved_features::scalars::FeatureObjectNames<'_>,
    )> {
        lanes
            .iter()
            .map(|lane| {
                (
                    lane,
                    crate::resolved_features::scalars::FeatureObjectNames::new(&lane.names),
                )
            })
            .collect()
    }
    let lane = |id: &str, code: u32, unreadable_token: bool| {
        let mut payload = vec![0; 40];
        payload[6..10].copy_from_slice(&code.to_le_bytes());
        if !unreadable_token {
            payload[18..20].copy_from_slice(&0x8001u16.to_le_bytes());
        }
        let name = FeatureInputName {
            id: format!("{id}-name"),
            parent: id.into(),
            ordinal: 0,
            offset: 20,
            value: "Ice1".into(),
            object_id: ObjectId::from_value(7),
        };
        FeatureInputLane {
            id: id.into(),
            configuration: Some(id.into()),
            native_payload: payload.into(),
            classes: Vec::new(),
            names: vec![name],
            scalars: Vec::new(),
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: Vec::new(),
        }
    };
    let record = Feature {
        id: "ice".into(),
        parent: "history".into(),
        xml_tag: "Extrusion".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(7),
        ordinal: 0,
        name: "Ice1".into(),
        kind: "Extrusion".into(),
        input_class: Some("moICE_c".into()),
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    };
    let good = lane("good", 11, false);
    let unreadable = lane("bad", 11, true);
    assert!(super::extrusion_form_11_cut(
        &record,
        &names(std::slice::from_ref(&good)),
        Some(8),
        &crate::resolved_features::stream_votes::StreamVotes::default()
    ));
    assert!(!super::extrusion_form_11_cut(
        &record,
        &names(&[good, unreadable]),
        Some(8),
        &crate::resolved_features::stream_votes::StreamVotes::default()
    ));
}

mod sweep_consensus;

mod inline_continuations;
