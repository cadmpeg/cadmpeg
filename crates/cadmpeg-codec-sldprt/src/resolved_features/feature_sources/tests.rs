use super::{FeatureIndex, SourcedFeature};
use crate::records::{
    Feature, FeatureInputComponentPathEntry, FeatureInputLane, FeatureInputName,
    FeatureInputSurfaceSelection, FeatureInputSurfaceSelectionKind, FeatureSource, ObjectId,
};
use crate::resolved_features::component_paths::{
    component_path_input_features, component_path_terminal_feature,
    surface_selection_producer_features,
};
use crate::resolved_features::scalars::FeatureObjectNames;
use std::collections::BTreeMap;

fn feature(name: &str, source_id: Option<FeatureSource>, ordinal: u32) -> Feature {
    Feature {
        id: name.into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id,
        ordinal,
        name: name.into(),
        kind: "Feature".into(),
        input_class: None,
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    }
}

fn lane(names: &[(&str, Option<u32>)]) -> FeatureInputLane {
    FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: Vec::new().into(),
        classes: Vec::new(),
        names: names
            .iter()
            .map(|(name, source)| FeatureInputName {
                id: format!("name:{name}"),
                parent: "lane".into(),
                ordinal: 0,
                offset: 0,
                object_id: source.and_then(ObjectId::from_value),
                value: (*name).into(),
            })
            .collect(),
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: vec![FeatureInputSurfaceSelection {
            id: "selection".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: 0,
            selector: 0,
            kind: FeatureInputSurfaceSelectionKind::Component,
            object_name_ref: "name:consumer".into(),
            feature_ref: "consumer".into(),
            producer_feature_refs: Vec::new(),
            terminal_feature_ref: None,
            components: Vec::new(),
        }],
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    }
}

fn component(source: u32) -> FeatureInputComponentPathEntry {
    let mut signature = [0; 12];
    signature[4..8].copy_from_slice(&source.to_le_bytes());
    FeatureInputComponentPathEntry {
        instance: None,
        type_signature: signature.into(),
        local_id: Some(1),
    }
}

#[test]
fn a_path_names_features_by_stated_and_by_lane_sources() {
    let features = [
        feature("producer", None, 3),
        feature("consumer", FeatureSource::from_value(88), 2),
        feature("future", FeatureSource::from_value(99), 1),
    ];
    let path = [component(88), component(42), component(99), component(7)];
    let named = lane(&[("producer", Some(42)), ("consumer", Some(7))]);
    let index = FeatureIndex::for_lane(&features, &named);
    assert_eq!(
        component_path_input_features(&path, &index, "consumer"),
        ["producer"]
    );
    assert_eq!(
        surface_selection_producer_features(&path, Some("explicit"), &index),
        ["consumer", "producer", "future", "explicit"]
    );
    assert_eq!(
        component_path_terminal_feature(&path, &index).as_deref(),
        Some("future")
    );

    let index = FeatureIndex::for_lane(&features, &lane(&[]));
    assert!(component_path_input_features(&path, &index, "consumer").is_empty());
    assert_eq!(
        surface_selection_producer_features(&path, None, &index),
        ["consumer", "future"]
    );
}

#[test]
fn a_lane_source_that_another_feature_states_is_ambiguous() {
    let features = [
        feature("producer", None, 0),
        feature("other", FeatureSource::from_value(42), 1),
    ];
    let named = lane(&[("producer", Some(42))]);
    let path = [component(42)];
    let index = FeatureIndex::for_lane(&features, &named);
    assert_eq!(component_path_terminal_feature(&path, &index), None);
    let index = FeatureIndex::new(&features);
    assert_eq!(
        component_path_terminal_feature(&path, &index).as_deref(),
        Some("other")
    );
}

#[test]
fn a_lane_source_preserves_identity_and_requires_a_unique_named_object() {
    let source = |stated, names: &[(&str, Option<u32>)]| {
        let lane = lane(names);
        let names = FeatureObjectNames::new(&lane.names);
        SourcedFeature::in_lane(&feature("producer", stated, 0), &names).source
    };
    assert_eq!(
        source(None, &[("producer", Some(42))]),
        FeatureSource::from_value(42)
    );
    for stated in [Some(FeatureSource::Reserved), FeatureSource::from_value(99)] {
        assert_eq!(source(stated, &[("producer", Some(42))]), stated);
    }
    for names in [
        &[][..],
        &[("producer", None)],
        &[("producer", Some(42)), ("producer", Some(42))],
        &[("producer", Some(42)), ("producer", Some(99))],
    ] {
        assert_eq!(source(None, names), None);
    }
}

#[test]
fn records_with_duplicate_ids_keep_their_own_lane_sources() {
    let mut features = [feature("first", None, 0), feature("second", None, 1)];
    features[1].id = features[0].id.clone();
    let lane = lane(&[("first", Some(42)), ("second", Some(88))]);
    let index = FeatureIndex::for_lane(&features, &lane);
    for (source, feature) in [(42, &features[0]), (88, &features[1])] {
        let named = index.unique_by_source(source).unwrap();
        assert!(std::ptr::eq(named.feature, feature));
    }
}
