//! Compact pattern face seed projection tests.

use crate::records::{
    Feature as NativeFeature, FeatureHistory, FeatureInputComponentPathEntry, FeatureInputLane,
    FeatureInputName, FeatureInputSurfaceSelection, FeatureInputSurfaceSelectionKind,
    FeatureSource,
};
use std::collections::BTreeMap;

fn pattern_fixture() -> (FeatureHistory, FeatureInputLane) {
    let native = |id: &str, source: &str| NativeFeature {
        id: id.into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: Some(FeatureSource::try_from(source).expect("source identity")),
        ordinal: 0,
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
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![
            native("producer-native", "10"),
            native("pattern-native", "20"),
        ],
    };
    let mut signature = [0u8; 12];
    signature[4..8].copy_from_slice(&10_u32.to_le_bytes());
    let lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: vec![0; 16].into(),
        classes: Vec::new(),
        names: vec![FeatureInputName {
            id: "name".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: 0,
            object_id: None,
            value: "pattern-native".into(),
        }],
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: vec![FeatureInputSurfaceSelection {
            id: "seed".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: 0,
            selector: 0,
            kind: FeatureInputSurfaceSelectionKind::Component,
            object_name_ref: "name".into(),
            feature_ref: "pattern-native".into(),
            producer_feature_refs: vec!["producer-native".into()],
            terminal_feature_ref: Some("producer-native".into()),
            components: vec![FeatureInputComponentPathEntry {
                instance: Some(0x8020),
                type_signature: signature.into(),
                local_id: Some(7),
            }],
        }],
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };
    (history, lane)
}

#[test]
fn pattern_surface_selection_keeps_the_producer_and_local_identity() {
    let (history, lane) = pattern_fixture();
    let [selection] = lane.surface_selections.as_slice() else {
        panic!("one surface selection");
    };
    assert_eq!(selection.feature_ref, history.features[1].id);
    assert_eq!(
        selection.terminal_feature_ref.as_deref(),
        Some(history.features[0].id.as_str())
    );
    assert_eq!(
        selection.producer_feature_refs,
        [history.features[0].id.clone()]
    );
    assert_eq!(selection.components[0].local_id, Some(7));
}

#[test]
fn surface_provenance_does_not_invent_linear_or_mirror_seeds() {
    for class in ["moLPattern_c", "moMirrorPattern_c", "moMirrorSolid_c"] {
        let (mut history, lane) = pattern_fixture();
        history.features[1].input_class = Some(class.into());
        let patterns = crate::resolved_features::patterns::pattern_operands(
            std::slice::from_ref(&history),
            std::slice::from_ref(&lane),
        )
        .expect("pattern reading");
        assert!(patterns
            .get("pattern-native")
            .is_none_or(|pattern| pattern.seeds.is_empty()));
        assert_eq!(
            lane.surface_selections[0].terminal_feature_ref.as_deref(),
            Some("producer-native")
        );
    }
}

#[test]
fn mirror_compact_plane_source_selects_one_datum() {
    let (mut history, mut lane) = pattern_fixture();
    history.features[0].input_class = Some("moRefPlane_c".into());
    history.features[1].input_class = Some("moMirrorPattern_c".into());
    let mut bytes = vec![0; 138];
    bytes[0..4].copy_from_slice(&10u32.to_le_bytes());
    bytes[14] = 1;
    for offset in [15, 47, 79] {
        bytes[offset..offset + 8].copy_from_slice(&1.0f64.to_le_bytes());
    }
    bytes[122..126].copy_from_slice(&4u32.to_le_bytes());
    bytes[126..130].fill(0xff);
    lane.native_payload = bytes.into();
    let histories = [history.clone()];
    let patterns = crate::resolved_features::patterns::pattern_operands(
        &histories,
        std::slice::from_ref(&lane),
    )
    .expect("pattern operands");
    assert_eq!(
        patterns["pattern-native"].plane_sources,
        [&histories[0].features[0]]
    );
    let mut duplicate = history.features[0].clone();
    duplicate.id = "other-plane".into();
    history.features.push(duplicate);
    let histories = [history];
    let lanes = [lane];
    let patterns = crate::resolved_features::patterns::pattern_operands(&histories, &lanes)
        .expect("pattern operands");
    assert!(patterns["pattern-native"].plane_sources.is_empty());
}
