// SPDX-License-Identifier: Apache-2.0
//! Construction order from serialized feature objects.

use cadmpeg_ir::report::loss::LossNote;

use super::scalars::FeatureObjectNames;
use crate::loss::SldprtLossCode;
use crate::records::{FeatureHistory, FeatureInputLane};

pub(crate) fn assign(
    histories: &mut [FeatureHistory],
    lanes: &[FeatureInputLane],
    losses: &mut Vec<LossNote>,
) {
    let lane = lanes.iter().find(|lane| {
        lane.id
            .starts_with("sldprt:feature-input:resolved-features#")
            && lane.configuration.as_deref() == Some("0")
    });
    let names = lane.map(|lane| FeatureObjectNames::new(&lane.names));
    for history in histories {
        let Some(names) = names.as_ref() else {
            losses.push(
                SldprtLossCode::HistoryConstructionOrderAssumed.note(format!(
                "{} uses Keywords construction order because Config-0 ResolvedFeatures is absent",
                history.id
            )),
            );
            continue;
        };
        let mut positions = history
            .features
            .iter()
            .enumerate()
            .filter_map(|(index, feature)| Some((index, names.of(feature)?.offset)))
            .collect::<Vec<_>>();
        positions.sort_by_key(|(_, offset)| *offset);
        let mut ordinals = positions
            .iter()
            .map(|(index, _)| history.features[*index].ordinal)
            .collect::<Vec<_>>();
        ordinals.sort_unstable();
        for ((index, _), ordinal) in positions.into_iter().zip(ordinals) {
            history.features[index].ordinal = ordinal;
        }
        history.features.sort_by_key(|feature| feature.ordinal);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::records::{Feature, FeatureInputName, FeatureSource};

    fn feature(name: &str, source: u32, ordinal: u32) -> Feature {
        Feature {
            id: name.into(),
            parent: "history".into(),
            xml_tag: "Feature".into(),
            tree_parent: None,
            source_id: FeatureSource::from_value(source),
            ordinal,
            name: name.into(),
            kind: "Custom".into(),
            input_class: None,
            suppressed: false,
            parameters: std::collections::BTreeMap::default(),
            dimension_properties: std::collections::BTreeMap::default(),
            properties: std::collections::BTreeMap::default(),
            text: None,
            content: Vec::new(),
        }
    }

    fn history() -> FeatureHistory {
        FeatureHistory {
            id: "history".into(),
            part_name: None,
            properties: std::collections::BTreeMap::default(),
            content: Vec::new(),
            configurations: Vec::new(),
            features: vec![
                feature("Mirror", 338, 0),
                feature("unmatched", 99, 1),
                feature("Sketch", 34, 2),
                feature("Boss", 35, 3),
            ],
        }
    }

    #[test]
    fn object_order_replaces_tag_and_text_id_order() {
        let mut history = history();
        let names = ["Sketch", "Boss", "Mirror"]
            .into_iter()
            .enumerate()
            .map(|(index, value)| FeatureInputName {
                id: value.into(),
                parent: "lane".into(),
                ordinal: u32::try_from(index).unwrap(),
                offset: u64::try_from(index * 100).unwrap(),
                object_id: None,
                value: value.into(),
            })
            .collect();
        let lane = FeatureInputLane {
            id: "sldprt:feature-input:resolved-features#0".into(),
            configuration: Some("0".into()),
            names,
            native_payload: Vec::new().into(),
            classes: Vec::new(),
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
        let mut losses = Vec::new();
        assign(std::slice::from_mut(&mut history), &[lane], &mut losses);
        assert_eq!(
            history
                .features
                .iter()
                .map(|feature| feature.name.as_str())
                .collect::<Vec<_>>(),
            ["Sketch", "unmatched", "Boss", "Mirror"]
        );
        assert!(losses.is_empty());
    }

    #[test]
    fn missing_stream_retains_order_with_named_loss() {
        let mut history = history();
        let original = history.clone();
        let mut losses = Vec::new();
        assign(std::slice::from_mut(&mut history), &[], &mut losses);
        assert_eq!(history, original);
        assert_eq!(losses.len(), 1);
    }
}
