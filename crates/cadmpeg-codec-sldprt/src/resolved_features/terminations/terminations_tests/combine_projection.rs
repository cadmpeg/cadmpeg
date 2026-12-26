//! Generated Combine operand projection.

use super::super::combine_path;
use super::{Feature, FeatureHistory, FeatureInputLane, FeatureSource};
use crate::resolved_features::feature_sources::FeatureIndex;
use crate::resolved_features::selections::COMPACT_EDGE_VECTOR_MARKER;
use std::collections::BTreeMap;

#[test]
fn combine_projection_binds_generated_target_and_tool_bodies() {
    let feature = |id: &str, source| Feature {
        id: id.into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(source),
        ordinal: source,
        name: id.into(),
        kind: "Feature".into(),
        input_class: None,
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    };
    let mut combine = feature("combine", 44);
    combine.properties.insert(
        cadmpeg_core::nonblank_literal!("Target"),
        "sldprt:feature-input:body-path:7:12".into(),
    );
    combine.properties.insert(
        cadmpeg_core::nonblank_literal!("Tools"),
        "sldprt:feature-input:body-path:7:112".into(),
    );
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![feature("target", 42), feature("tools", 43), combine],
    };
    let mut payload = vec![0; 200];
    for (marker, source, local_id) in [(12, 42u32, 6u32), (112, 43, 7)] {
        payload[marker - 12..marker - 8].copy_from_slice(&1u32.to_le_bytes());
        payload[marker - 8..marker - 4].copy_from_slice(&[0, 3, 0, 0]);
        payload[marker..marker + 16].copy_from_slice(&COMPACT_EDGE_VECTOR_MARKER);
        let entry = marker + 18;
        payload[entry..entry + 4].copy_from_slice(&[0x32, 0x80, 0, 0]);
        payload[entry + 4..entry + 16].fill(1);
        payload[entry + 8..entry + 12].copy_from_slice(&source.to_le_bytes());
        payload[entry + 16..entry + 20].copy_from_slice(&local_id.to_le_bytes());
    }
    let lane = FeatureInputLane {
        id: "lane#7".into(),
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
    let features = FeatureIndex::new(&history.features);
    let consumer = &history.features[2];
    let target = combine_path(
        "sldprt:feature-input:body-path:7:12",
        consumer,
        &features,
        std::slice::from_ref(&lane),
    )
    .unwrap();
    assert_eq!(target.producer, "target");
    assert_eq!(target.dependencies, ["target"]);
    assert_eq!(target.local_ids, "6");
    let tools = combine_path(
        "sldprt:feature-input:body-path:7:112",
        consumer,
        &features,
        std::slice::from_ref(&lane),
    )
    .unwrap();
    assert_eq!(tools.producer, "tools");
    assert_eq!(tools.dependencies, ["tools"]);
    assert_eq!(tools.local_ids, "7");
    for source in [44u32, 45] {
        let mut invalid_lane = lane.clone();
        invalid_lane.native_payload[38..42].copy_from_slice(&source.to_le_bytes());
        let mut invalid_history = history.clone();
        invalid_history.features.push(feature("future", 45));
        assert!(combine_path(
            "sldprt:feature-input:body-path:7:12",
            &invalid_history.features[2],
            &FeatureIndex::new(&invalid_history.features),
            &[invalid_lane]
        )
        .is_none());
    }
}
