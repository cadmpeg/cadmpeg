//! Component indexes retain only sources named by the path.

use super::{component_path_features, component_path_terminal_feature, sketch_block_hosts};
use crate::brep::feature_source::FeatureSourceId;
use crate::records::{
    Feature, FeatureHistory, FeatureInputComponentPathEntry, FeatureInputLane, FeatureInputName,
    FeatureSource, ObjectId,
};
use crate::resolved_features::feature_sources::FeatureIndex;
use std::collections::BTreeMap;

fn feature(source: u32) -> Feature {
    Feature {
        id: format!("synthetic:feature#{source}"),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: Some(FeatureSource::Id(
            FeatureSourceId::try_from(source).unwrap(),
        )),
        ordinal: source,
        name: format!("Feature{source}"),
        kind: "Extrude".into(),
        input_class: None,
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    }
}

fn component(source: u32) -> FeatureInputComponentPathEntry {
    let mut type_signature = [0; 12];
    type_signature[4..8].copy_from_slice(&source.to_le_bytes());
    FeatureInputComponentPathEntry {
        instance: None,
        type_signature: type_signature.into(),
        local_id: None,
    }
}

#[test]
fn component_indexes_resolve_referenced_sources() {
    let features = (1..=3).map(feature).collect::<Vec<_>>();
    let index = FeatureIndex::new(&features);
    let components = [component(2)];
    assert_eq!(
        component_path_features(&components, &index),
        ["synthetic:feature#2"]
    );
    assert_eq!(
        component_path_terminal_feature(&components, &index),
        Some("synthetic:feature#2".into())
    );
}

#[test]
fn component_indexes_preserve_ambiguous_source_identity() {
    let mut second = feature(500);
    second.id = "synthetic:feature#duplicate".into();
    let features = [feature(500), second];
    let index = FeatureIndex::new(&features);
    let components = [component(500)];
    assert!(component_path_features(&components, &index).is_empty());
    assert_eq!(component_path_terminal_feature(&components, &index), None);
}

#[test]
fn block_instance_host_requires_a_owned_serialized_sequence() {
    let mut profile = feature(20);
    profile.kind = "Sketch".into();
    profile.xml_tag = "Sketch".into();
    profile.input_class = Some("moProfileFeature_c".into());
    profile.properties.insert(
        cadmpeg_core::nonblank_literal!("DissectableChildren"),
        "23".into(),
    );
    let mut definition = feature(23);
    definition.kind = "Block".into();
    definition.input_class = Some("moSketchBlockDef_c".into());
    let mut instance = feature(25);
    instance.kind = "Instance".into();
    instance.input_class = Some("moSketchBlockInst_c".into());
    instance.properties.insert(
        cadmpeg_core::nonblank_literal!("BlockDefinition"),
        "23".into(),
    );
    let mut extrusion = feature(30);
    extrusion.input_class = Some("moExtrusion_c".into());
    let mut history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![profile, instance, definition, extrusion],
    };
    let names = history
        .features
        .iter()
        .enumerate()
        .map(|(i, f)| FeatureInputName {
            id: format!("name-{i}"),
            parent: "lane".into(),
            ordinal: u32::try_from(i).unwrap(),
            offset: u64::try_from(i * 100).unwrap(),
            value: f.name.clone(),
            object_id: ObjectId::from_value(f.source_value().unwrap()),
        })
        .collect();
    let lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: Vec::new().into(),
        classes: Vec::new(),
        names,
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
    let hosts = sketch_block_hosts(std::slice::from_ref(&history), std::slice::from_ref(&lane));
    assert_eq!(
        hosts.get("synthetic:feature#25"),
        Some(&"synthetic:feature#20")
    );
    history.features[1].properties.insert(
        cadmpeg_core::nonblank_literal!("BlockDefinition"),
        "24".into(),
    );
    assert!(sketch_block_hosts(&[history.clone()], std::slice::from_ref(&lane)).is_empty());
    history.features[1].properties.insert(
        cadmpeg_core::nonblank_literal!("BlockDefinition"),
        "23".into(),
    );
    // The profile lists its definitions, so any feature can follow the sequence.
    history.features[3].input_class = Some("moTrimRefSurface_c".into());
    let hosts = sketch_block_hosts(std::slice::from_ref(&history), std::slice::from_ref(&lane));
    assert_eq!(
        hosts.get("synthetic:feature#25"),
        Some(&"synthetic:feature#20")
    );
    // Without the list, an extrusion ends the sequence.
    let listed = std::mem::take(&mut history.features[0].properties);
    assert!(sketch_block_hosts(&[history.clone()], std::slice::from_ref(&lane)).is_empty());
    history.features[0].properties = listed;
    history.features[2].input_class = Some("moRefPlane_c".into());
    assert!(sketch_block_hosts(&[history], &[lane]).is_empty());
}
