// SPDX-License-Identifier: Apache-2.0
//! Construction order from serialized feature objects.

use std::collections::HashMap;

use cadmpeg_ir::report::loss::LossNote;

use super::scalars::FeatureObjectNames;
use crate::classification::TreeNodeRole;
use crate::history::classify::HistoryRoles;
use crate::loss::SldprtLossCode;
use crate::records::{Feature, FeatureHistory, FeatureInputLane};

/// Order each history by the object-name roster of the active configuration.
///
/// With no active index, the roster of the one configuration all rosters
/// belong to orders the history, and the loss names that roster.
/// `scene_classes` maps source identifiers to the classes that scene-object
/// records bind them to. Metadata nodes never charge the loss.
pub(crate) fn assign(
    histories: &mut [FeatureHistory],
    lanes: &[FeatureInputLane],
    scene_classes: &HashMap<u32, String>,
    losses: &mut Vec<LossNote>,
    active: Option<usize>,
) {
    let rosters = lanes
        .iter()
        .filter(|lane| {
            lane.id
                .starts_with("sldprt:feature-input:resolved-features#")
        })
        .collect::<Vec<_>>();
    let in_configuration = |configuration: Option<&str>| {
        rosters
            .iter()
            .copied()
            .filter(|lane| lane.configuration.as_deref() == configuration)
            .collect::<Vec<_>>()
    };
    let active = active.map(|index| index.to_string());
    let mut candidates = in_configuration(active.as_deref());
    let mut assumed = None;
    if candidates.is_empty() && active.is_none() {
        let mut configurations = rosters.iter().map(|lane| lane.configuration.as_deref());
        if let Some(Some(sole)) = configurations.next() {
            if configurations.all(|configuration| configuration == Some(sole)) {
                candidates = in_configuration(Some(sole));
                assumed = Some(sole);
            }
        }
    }
    let lane = candidates.first().copied().filter(|first| {
        candidates.iter().all(|other| {
            first
                .names
                .iter()
                .map(|name| (name.offset, name.object_id, &name.value))
                .eq(other
                    .names
                    .iter()
                    .map(|name| (name.offset, name.object_id, &name.value)))
        })
    });
    let names = lane.map(|lane| FeatureObjectNames::new(&lane.names));
    let mut classified = histories.to_vec();
    crate::history::enrich_scene_classes(&mut classified, scene_classes);
    for (history, classified) in histories.iter_mut().zip(&classified) {
        let roles = HistoryRoles::new(&classified.features);
        let metadata = classified
            .features
            .iter()
            .map(|feature| metadata_node(feature, &classified.features, &roles))
            .collect::<Vec<_>>();
        let steps = metadata.iter().filter(|metadata| !**metadata).count();
        if steps < 2 {
            continue;
        }
        let Some(names) = names.as_ref() else {
            losses.push(SldprtLossCode::HistoryConstructionOrderAssumed.note(format!(
                "{} keeps Keywords order for {steps} construction features: active configuration roster is absent or conflicting",
                history.id
            )));
            continue;
        };
        if let Some(configuration) = assumed {
            losses.push(SldprtLossCode::HistoryConstructionOrderAssumed.note(format!(
                "{} follows the Config-{configuration} roster: the active configuration index is unresolved",
                history.id
            )));
        }
        let matches = history
            .features
            .iter()
            .map(|feature| names.of(feature).map(|name| name.offset))
            .collect::<Vec<_>>();
        let mut claims = HashMap::new();
        for offset in matches.iter().flatten() {
            *claims.entry(*offset).or_insert(0usize) += 1;
        }
        let positions = matches
            .iter()
            .enumerate()
            .filter_map(|(index, offset)| {
                let offset = (*offset)?;
                (claims[&offset] == 1).then_some((index, offset))
            })
            .collect::<Vec<_>>();
        let unresolved = matches
            .iter()
            .enumerate()
            .filter(|(index, offset)| {
                !metadata[*index] && !offset.is_some_and(|offset| claims[&offset] == 1)
            })
            .count();
        if unresolved > 0 {
            losses.push(
                SldprtLossCode::HistoryConstructionOrderAssumed.note(format!(
                    "{} keeps Keywords slots for {unresolved} unmatched or ambiguous features",
                    history.id
                )),
            );
        }
        let mut siblings = std::collections::HashMap::<Option<String>, Vec<(usize, u64)>>::new();
        for (index, offset) in positions {
            siblings
                .entry(
                    history.features[index]
                        .tree_parent_record_id()
                        .map(str::to_owned),
                )
                .or_default()
                .push((index, offset));
        }
        for positions in siblings.values_mut() {
            positions.sort_by_key(|(_, offset)| *offset);
            let mut ordinals = positions
                .iter()
                .map(|(index, _)| history.features[*index].ordinal)
                .collect::<Vec<_>>();
            ordinals.sort_unstable();
            for ((index, _), ordinal) in positions.iter().zip(ordinals) {
                history.features[*index].ordinal = ordinal;
            }
        }
        history.features.sort_by_key(|feature| feature.ordinal);
        let mut pending = history
            .features
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, feature)| feature.tree_parent_record_id().is_none())
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        let mut children = std::collections::HashMap::<&str, Vec<usize>>::new();
        for (index, feature) in history.features.iter().enumerate() {
            if let Some(parent) = feature.tree_parent_record_id() {
                children.entry(parent).or_default().push(index);
            }
        }
        let mut order = Vec::new();
        let mut visited = std::collections::HashSet::new();
        while let Some(index) = pending.pop() {
            if !visited.insert(index) {
                continue;
            }
            order.push(index);
            if let Some(indices) = children.get(history.features[index].id.as_str()) {
                pending.extend(indices.iter().rev().copied());
            }
        }
        if order.len() == history.features.len() {
            let mut ordinals = history
                .features
                .iter()
                .map(|feature| feature.ordinal)
                .collect::<Vec<_>>();
            ordinals.sort_unstable();
            for (index, ordinal) in order.into_iter().zip(ordinals) {
                history.features[index].ordinal = ordinal;
            }
            history.features.sort_by_key(|feature| feature.ordinal);
        }
    }
}

/// Whether `feature` is a metadata node: a feature-tree node role other than
/// a feature folder or the model origin, with no nested features.
fn metadata_node(feature: &Feature, features: &[Feature], roles: &HistoryRoles<'_>) -> bool {
    !matches!(
        roles.role(feature),
        None | Some(TreeNodeRole::FeatureFolder | TreeNodeRole::ModelOrigin)
    ) && !features
        .iter()
        .any(|other| other.tree_parent_record_id() == Some(feature.id.as_str()))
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

    fn lane(values: &[&str]) -> FeatureInputLane {
        FeatureInputLane {
            id: "sldprt:feature-input:resolved-features#0".into(),
            configuration: Some("0".into()),
            names: values
                .iter()
                .enumerate()
                .map(|(index, value)| crate::records::FeatureInputName {
                    id: format!("name:{index}"),
                    parent: "lane".into(),
                    ordinal: u32::try_from(index).unwrap(),
                    offset: u64::try_from(index).unwrap(),
                    object_id: None,
                    value: (*value).into(),
                })
                .collect(),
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
        }
    }

    #[test]
    fn active_roster_selects_order_and_equal_duplicates_agree() {
        let mut history = history();
        history
            .features
            .retain(|feature| feature.name != "unmatched");
        let mut active = lane(&["Boss", "Sketch", "Mirror"]);
        active.configuration = Some("1".into());
        let mut losses = Vec::new();
        assign(
            std::slice::from_mut(&mut history),
            &[lane(&["Mirror", "Sketch", "Boss"]), active.clone(), active],
            &HashMap::new(),
            &mut losses,
            Some(1),
        );
        assert_eq!(
            history
                .features
                .iter()
                .map(|feature| feature.name.as_str())
                .collect::<Vec<_>>(),
            ["Boss", "Sketch", "Mirror"]
        );
        assert!(losses.is_empty());
    }

    #[test]
    fn established_scene_metadata_keeps_its_source_slot() {
        let mut history = history();
        history.features[1].input_class = Some("moAmbientLight_c".into());
        let mut losses = Vec::new();
        assign(
            std::slice::from_mut(&mut history),
            &[lane(&["Sketch", "Boss", "Mirror"])],
            &HashMap::new(),
            &mut losses,
            Some(0),
        );
        assert_eq!(history.features[1].id, "unmatched");
        assert!(losses.is_empty());
    }

    #[test]
    fn empty_roster_reports_every_feature() {
        let mut history = history();
        let original = history.clone();
        let mut losses = Vec::new();
        assign(
            std::slice::from_mut(&mut history),
            &[lane(&[])],
            &HashMap::new(),
            &mut losses,
            Some(0),
        );
        assert_eq!(history, original);
        assert_eq!(losses.len(), 1);
        assert!(losses[0]
            .message
            .contains("4 unmatched or ambiguous features"));
    }

    #[test]
    fn conflicting_rosters_keep_source_order() {
        let mut history = history();
        let original = history.clone();
        let mut losses = Vec::new();
        assign(
            std::slice::from_mut(&mut history),
            &[lane(&["Boss", "Mirror"]), lane(&["Mirror", "Boss"])],
            &HashMap::new(),
            &mut losses,
            Some(0),
        );
        assert_eq!(history, original);
        assert_eq!(losses.len(), 1);
    }

    #[test]
    fn shared_name_claims_keep_their_slots() {
        let mut history = history();
        history.features[1].name = "Mirror".into();
        let mut losses = Vec::new();
        assign(
            std::slice::from_mut(&mut history),
            &[lane(&["Sketch", "Boss", "Mirror"])],
            &HashMap::new(),
            &mut losses,
            Some(0),
        );
        assert_eq!(history.features[0].id, "Mirror");
        assert_eq!(history.features[1].id, "unmatched");
        assert_eq!(losses.len(), 1);
    }

    #[test]
    fn trivial_histories_need_no_order_assumption() {
        for count in 0..=1 {
            let mut history = history();
            history.features.truncate(count);
            let mut losses = Vec::new();
            assign(
                std::slice::from_mut(&mut history),
                &[],
                &HashMap::new(),
                &mut losses,
                None,
            );
            assert!(losses.is_empty());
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
        assign(
            std::slice::from_mut(&mut history),
            &[lane],
            &HashMap::new(),
            &mut losses,
            Some(0),
        );
        assert_eq!(
            history
                .features
                .iter()
                .map(|feature| feature.name.as_str())
                .collect::<Vec<_>>(),
            ["Sketch", "unmatched", "Boss", "Mirror"]
        );
        assert_eq!(losses.len(), 1);
        assert!(losses[0]
            .message
            .contains("1 unmatched or ambiguous features"));
    }

    #[test]
    fn missing_stream_retains_order_with_named_loss() {
        let mut history = history();
        let original = history.clone();
        let mut losses = Vec::new();
        assign(
            std::slice::from_mut(&mut history),
            &[],
            &HashMap::new(),
            &mut losses,
            Some(0),
        );
        assert_eq!(history, original);
        assert_eq!(losses.len(), 1);
    }

    #[test]
    fn scene_classed_nodes_keep_their_slots_without_loss() {
        let mut history = history();
        let mut losses = Vec::new();
        assign(
            std::slice::from_mut(&mut history),
            &[lane(&["Sketch", "Boss", "Mirror"])],
            &HashMap::from([(99, "moDirectionLight_c".to_owned())]),
            &mut losses,
            Some(0),
        );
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
    fn classed_features_without_a_roster_record_charge_the_loss() {
        let mut history = history();
        history.features[1].input_class = Some("moExtrusion_c".into());
        let mut losses = Vec::new();
        assign(
            std::slice::from_mut(&mut history),
            &[lane(&["Sketch", "Boss", "Mirror"])],
            &HashMap::from([(99, "moDirectionLight_c".to_owned())]),
            &mut losses,
            Some(0),
        );
        assert_eq!(losses.len(), 1);
        assert!(losses[0]
            .message
            .contains("1 unmatched or ambiguous features"));
    }

    #[test]
    fn sole_roster_configuration_orders_an_unresolved_active_configuration() {
        let mut history = history();
        history
            .features
            .retain(|feature| feature.name != "unmatched");
        let mut losses = Vec::new();
        assign(
            std::slice::from_mut(&mut history),
            &[
                lane(&["Boss", "Sketch", "Mirror"]),
                lane(&["Boss", "Sketch", "Mirror"]),
            ],
            &HashMap::new(),
            &mut losses,
            None,
        );
        assert_eq!(
            history
                .features
                .iter()
                .map(|feature| feature.name.as_str())
                .collect::<Vec<_>>(),
            ["Boss", "Sketch", "Mirror"]
        );
        assert_eq!(losses.len(), 1);
        assert!(losses[0].message.contains("follows the Config-0 roster"));
    }

    #[test]
    fn rosters_of_several_configurations_need_the_active_index() {
        let mut history = history();
        let original = history.clone();
        let mut other = lane(&["Boss", "Sketch", "Mirror"]);
        other.configuration = Some("1".into());
        let mut losses = Vec::new();
        assign(
            std::slice::from_mut(&mut history),
            &[lane(&["Boss", "Sketch", "Mirror"]), other],
            &HashMap::new(),
            &mut losses,
            None,
        );
        assert_eq!(history, original);
        assert_eq!(losses.len(), 1);
        assert!(losses[0].message.contains("4 construction features"));
    }

    #[test]
    fn one_construction_feature_needs_no_order_assumption() {
        let mut history = history();
        history.features.truncate(2);
        let mut losses = Vec::new();
        assign(
            std::slice::from_mut(&mut history),
            &[],
            &HashMap::from([(338, "moAmbientLight_c".to_owned())]),
            &mut losses,
            None,
        );
        assert!(losses.is_empty());
    }

    #[test]
    fn folder_outside_the_roster_charges_the_loss() {
        let mut folder = feature("Folder", 40, 1);
        folder.input_class = Some("moFtrFolder_c".into());
        let mut cut = feature("Cut", 41, 2);
        cut.tree_parent = Some(crate::records::TreeParent::Record {
            record_id: "Folder".into(),
            source_id: None,
        });
        let mut history = history();
        history.features = vec![
            feature("Boss1", 30, 0),
            folder,
            cut,
            feature("Boss2", 31, 3),
        ];
        let mut losses = Vec::new();
        assign(
            std::slice::from_mut(&mut history),
            &[lane(&["Boss1", "Cut", "Boss2"])],
            &HashMap::new(),
            &mut losses,
            Some(0),
        );
        assert_eq!(losses.len(), 1);
        assert!(losses[0]
            .message
            .contains("1 unmatched or ambiguous features"));
    }

    #[test]
    fn metadata_with_a_roster_record_follows_the_roster() {
        let mut history = history();
        history.features[0].input_class = Some("moAmbientLight_c".into());
        let mut losses = Vec::new();
        assign(
            std::slice::from_mut(&mut history),
            &[lane(&["Sketch", "Mirror", "Boss", "unmatched"])],
            &HashMap::new(),
            &mut losses,
            Some(0),
        );
        assert_eq!(
            history
                .features
                .iter()
                .map(|feature| feature.name.as_str())
                .collect::<Vec<_>>(),
            ["Sketch", "Mirror", "Boss", "unmatched"]
        );
        assert!(losses.is_empty());
    }
}
