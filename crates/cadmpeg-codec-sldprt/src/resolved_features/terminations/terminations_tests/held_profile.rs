//! An extrusion whose block holds its profile sketch ahead of its end spec.

use super::super::enrich_history_extrusion_terminations;
use crate::records::FeatureSource;
use crate::records::ObjectId;
use crate::records::{Feature, FeatureHistory, FeatureInputLane, FeatureInputName};
use std::collections::BTreeMap;

#[test]
fn extrusion_termination_passes_the_held_profile_where_no_end_spec_precedes_it() {
    let mut payload = vec![0; 600];
    let anchor = 350;
    payload[anchor..anchor + 2].copy_from_slice(&[0x20, 0x86]);
    payload[anchor + 4..anchor + 8].copy_from_slice(&1u32.to_le_bytes());
    payload[anchor + 18..anchor + 22].copy_from_slice(&1u32.to_le_bytes());
    payload[anchor + 30..anchor + 34].copy_from_slice(&[1, 0, 0, 1]);
    payload[anchor + 92] = 1;

    let feature = |id: &str, source_id: &str, input_class: &str| Feature {
        id: id.into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: Some(FeatureSource::try_from(source_id).expect("test feature source id")),
        ordinal: source_id.parse().expect("required invariant"),
        name: id.to_string(),
        kind: "Feature".into(),
        input_class: Some(input_class.into()),
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    };
    let mut histories = vec![FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![
            feature("extrusion", "10", "moICE_c"),
            feature("profile", "11", "moProfileFeature_c"),
            feature("next", "12", "Chamfer_c"),
        ],
    }];
    let lane = FeatureInputLane {
        id: "lane#7".into(),
        configuration: None,
        native_payload: payload.into(),
        classes: Vec::new(),
        names: vec![
            FeatureInputName {
                id: "extrusion-name".into(),
                parent: "lane#7".into(),
                ordinal: 0,
                offset: 10,
                value: "extrusion".into(),
                object_id: ObjectId::from_value(10),
            },
            FeatureInputName {
                id: "profile-name".into(),
                parent: "lane#7".into(),
                ordinal: 1,
                offset: 200,
                value: "profile".into(),
                object_id: ObjectId::from_value(11),
            },
            FeatureInputName {
                id: "next-name".into(),
                parent: "lane#7".into(),
                ordinal: 2,
                offset: 500,
                value: "next".into(),
                object_id: ObjectId::from_value(12),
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

    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &lane.native_payload,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    enrich_history_extrusion_terminations(
        &ctx,
        &mut histories,
        std::slice::from_ref(&lane),
        &crate::resolved_features::extrusion_start::WalkedStartTags::default(),
    )
    .unwrap();

    assert_eq!(
        histories[0].features[0].properties.get("EndCondition"),
        Some(&"ThroughAll".to_string())
    );
}
