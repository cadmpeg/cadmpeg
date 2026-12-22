// SPDX-License-Identifier: Apache-2.0

use super::bind;
use crate::brep::feature_source::FeatureSourceId;
use crate::records::{
    Feature, FeatureHistory, FeatureInputLane, FeatureInputName, FeatureSource, ObjectId,
};
use std::collections::{BTreeMap, HashMap};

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

#[test]
fn walked_revolve_profile_requires_one_named_sketch_and_lane_agreement() {
    let mut sketch = feature(20);
    sketch.input_class = Some("moProfileFeature_c".into());
    let mut revolve = feature(30);
    revolve.input_class = Some("moRevolution_c".into());
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![sketch, revolve],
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

    let mut histories = [history.clone()];
    let inputs = HashMap::from([(
        "lane".into(),
        vec![("Feature30".into(), "Feature20".into())],
    )]);
    bind(&mut histories, std::slice::from_ref(&lane), &inputs);
    assert_eq!(
        histories[0].features[1]
            .properties
            .get("Profile")
            .map(String::as_str),
        Some("20")
    );
    let mut explicit = [history.clone()];
    explicit[0].features[1]
        .properties
        .insert(cadmpeg_core::nonblank_literal!("Profile"), "99".into());
    bind(&mut explicit, std::slice::from_ref(&lane), &inputs);
    assert_eq!(
        explicit[0].features[1]
            .properties
            .get("Profile")
            .map(String::as_str),
        Some("99")
    );
    let mut helix = history.clone();
    helix.features[1].input_class = Some("moHelix_c".into());
    let mut helices = [helix];
    bind(&mut helices, std::slice::from_ref(&lane), &inputs);
    assert_eq!(
        helices[0].features[1]
            .properties
            .get("Profile")
            .map(String::as_str),
        Some("20")
    );
    let mut duplicate_lane = lane.clone();
    let mut duplicate_name = duplicate_lane.names[1].clone();
    duplicate_name.object_id = ObjectId::from_value(40);
    duplicate_lane.names.push(duplicate_name);
    let mut duplicate = [history.clone()];
    bind(&mut duplicate, &[duplicate_lane], &inputs);
    assert!(!duplicate[0].features[1].properties.contains_key("Profile"));
    let mut repeated = [history.clone(), history.clone()];
    bind(&mut repeated, std::slice::from_ref(&lane), &inputs);
    assert!(repeated
        .iter()
        .all(|history| !history.features[1].properties.contains_key("Profile")));
    let mut absent = [history.clone()];
    bind(&mut absent, std::slice::from_ref(&lane), &HashMap::new());
    assert!(!absent[0].features[1].properties.contains_key("Profile"));
    let mut other = lane.clone();
    other.id = "other".into();
    let mut conflicting = inputs;
    conflicting.insert(
        "other".into(),
        vec![("Feature30".into(), "other sketch".into())],
    );
    let mut rejected = [history];
    bind(&mut rejected, &[lane, other], &conflicting);
    assert!(!rejected[0].features[1].properties.contains_key("Profile"));
}

#[test]
fn an_extrusion_takes_the_profile_feature_its_block_holds() {
    for (class, binds) in [
        ("moExtrusion_c", true),
        ("moICE_c", true),
        ("moCut_c", true),
        ("moHelix_c", true),
        ("moSweepThread_c", false),
    ] {
        let mut sketch = feature(20);
        sketch.input_class = Some("moProfileFeature_c".into());
        let mut owner = feature(30);
        owner.input_class = Some(class.into());
        let history = FeatureHistory {
            id: "history".into(),
            part_name: None,
            properties: BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features: vec![sketch, owner],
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
        let mut histories = [history];
        let inputs = HashMap::from([(
            "lane".into(),
            vec![("Feature30".into(), "Feature20".into())],
        )]);
        bind(&mut histories, std::slice::from_ref(&lane), &inputs);
        assert_eq!(
            histories[0].features[1]
                .properties
                .get("Profile")
                .map(String::as_str),
            binds.then_some("20"),
            "{class}"
        );
    }
}

#[test]
fn an_extrusion_takes_its_block_profile_across_intervening_features() {
    let mut sketch = feature(20);
    sketch.input_class = Some("moProfileFeature_c".into());
    let mut plane = feature(25);
    plane.input_class = Some("moRefPlane_c".into());
    let mut other = feature(27);
    other.input_class = Some("moProfileFeature_c".into());
    let mut extrusion = feature(30);
    extrusion.input_class = Some("moExtrusion_c".into());
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![sketch, plane, other, extrusion],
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
    let mut histories = [history];
    let inputs = HashMap::from([(
        "lane".into(),
        vec![("Feature30".into(), "Feature20".into())],
    )]);
    bind(&mut histories, std::slice::from_ref(&lane), &inputs);
    assert_eq!(
        histories[0].features[3]
            .properties
            .get("Profile")
            .map(String::as_str),
        Some("20")
    );
    assert!(!histories[0].features[2].properties.contains_key("Profile"));
}
