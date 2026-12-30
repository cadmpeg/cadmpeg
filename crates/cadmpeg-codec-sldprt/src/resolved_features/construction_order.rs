// SPDX-License-Identifier: Apache-2.0
//! Construction order from serialized feature objects.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;

use cadmpeg_ir::report::loss::LossNote;

use super::scalars::FeatureObjectNames;
use crate::classification::TreeNodeRole;
use crate::history::classify::HistoryRoles;
use crate::loss::SldprtLossCode;
use crate::records::{Feature, FeatureHistory, FeatureInputLane};

pub(crate) fn assign(
    histories: &mut [FeatureHistory],
    lanes: &[FeatureInputLane],
    scene_classes: &HashMap<u32, String>,
    losses: &mut Vec<LossNote>,
    active: Option<usize>,
    referenced: impl Fn(&FeatureInputLane) -> HashMap<u32, (u64, u64)>,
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
    let referenced = lane.map(referenced).unwrap_or_default();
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
            .map(|feature| {
                let own = names.of(feature).map(|name| (name.offset, 0));
                own.or_else(|| referenced.get(&feature.source_value()?).copied())
            })
            .collect::<Vec<_>>();
        let claimed_once = cadmpeg_core::decode::unique_keys(matches.iter().flatten().copied());
        let positions = matches
            .iter()
            .enumerate()
            .filter_map(|(index, offset)| {
                let offset = (*offset)?;
                claimed_once.contains(&offset).then_some((index, offset))
            })
            .collect::<Vec<_>>();
        let unresolved = matches
            .iter()
            .enumerate()
            .filter(|(index, offset)| {
                !metadata[*index] && offset.is_none_or(|offset| !claimed_once.contains(&offset))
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
        let mut siblings =
            std::collections::HashMap::<Option<String>, Vec<(usize, (u64, u64))>>::new();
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
        } else if let Some(unreached) = history.features.len().checked_sub(order.len()) {
            losses.push(
                SldprtLossCode::HistoryConstructionOrderAssumed.note(format!(
                    "{} keeps the order of siblings: the feature tree does not reach {} of {} features",
                    history.id,
                    unreached,
                    history.features.len()
                )),
            );
        }
    }
}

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
    use crate::test_support::history::bare_feature;
    use crate::test_support::history::bare_lane;

    fn feature(name: &str, source: u32, ordinal: u32) -> Feature {
        Feature {
            source_id: FeatureSource::from_value(source),
            ordinal,
            kind: "Custom".into(),
            ..bare_feature(name)
        }
    }

    fn assigned(
        history: &mut FeatureHistory,
        lanes: &[FeatureInputLane],
        classes: &HashMap<u32, String>,
        active: Option<usize>,
    ) -> Vec<LossNote> {
        let mut losses = Vec::new();
        assign(
            std::slice::from_mut(history),
            lanes,
            classes,
            &mut losses,
            active,
            |_| HashMap::new(),
        );
        losses
    }

    fn feature_names(history: &FeatureHistory) -> Vec<&str> {
        history
            .features
            .iter()
            .map(|feature| feature.name.as_str())
            .collect()
    }

    fn history() -> FeatureHistory {
        crate::test_support::history::history(vec![
            feature("Mirror", 338, 0),
            feature("unmatched", 99, 1),
            feature("Sketch", 34, 2),
            feature("Boss", 35, 3),
        ])
    }

    fn lane(values: &[&str]) -> FeatureInputLane {
        FeatureInputLane {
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
            ..bare_lane("sldprt:feature-input:resolved-features#0")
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
        let losses = assigned(
            &mut history,
            &[lane(&["Mirror", "Sketch", "Boss"]), active.clone(), active],
            &HashMap::new(),
            Some(1),
        );
        assert_eq!(feature_names(&history), ["Boss", "Sketch", "Mirror"]);
        assert!(losses.is_empty());
    }

    #[test]
    fn conflicting_rosters_keep_source_order() {
        let mut history = history();
        let original = history.clone();
        let losses = assigned(
            &mut history,
            &[lane(&["Boss", "Mirror"]), lane(&["Mirror", "Boss"])],
            &HashMap::new(),
            Some(0),
        );
        assert_eq!(history, original);
        assert_eq!(losses.len(), 1);
    }

    #[test]
    fn shared_name_claims_keep_their_slots() {
        let mut history = history();
        history.features[1].name = "Mirror".into();
        let losses = assigned(
            &mut history,
            &[lane(&["Sketch", "Boss", "Mirror"])],
            &HashMap::new(),
            Some(0),
        );
        assert_eq!(history.features[0].id, "Mirror");
        assert_eq!(history.features[1].id, "unmatched");
        assert_eq!(losses.len(), 1);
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
        let lane = FeatureInputLane { names, ..lane(&[]) };
        let losses = assigned(&mut history, &[lane], &HashMap::new(), Some(0));
        assert_eq!(
            feature_names(&history),
            ["Sketch", "unmatched", "Boss", "Mirror"]
        );
        assert_eq!(losses.len(), 1);
        assert!(losses[0]
            .message
            .contains("1 unmatched or ambiguous features"));
    }

    #[test]
    fn scene_classed_nodes_keep_their_slots_without_loss() {
        let mut history = history();
        let losses = assigned(
            &mut history,
            &[lane(&["Sketch", "Boss", "Mirror"])],
            &HashMap::from([(99, "moDirectionLight_c".to_owned())]),
            Some(0),
        );
        assert_eq!(
            feature_names(&history),
            ["Sketch", "unmatched", "Boss", "Mirror"]
        );
        assert!(losses.is_empty());
    }

    #[test]
    fn sole_roster_configuration_orders_an_unresolved_active_configuration() {
        let mut history = history();
        history
            .features
            .retain(|feature| feature.name != "unmatched");
        let losses = assigned(
            &mut history,
            &[
                lane(&["Boss", "Sketch", "Mirror"]),
                lane(&["Boss", "Sketch", "Mirror"]),
            ],
            &HashMap::new(),
            None,
        );
        assert_eq!(feature_names(&history), ["Boss", "Sketch", "Mirror"]);
        assert_eq!(losses.len(), 1);
        assert!(losses[0].message.contains("follows the Config-0 roster"));
    }

    #[test]
    fn rosters_of_several_configurations_need_the_active_index() {
        let mut history = history();
        let original = history.clone();
        let mut other = lane(&["Boss", "Sketch", "Mirror"]);
        other.configuration = Some("1".into());
        let losses = assigned(
            &mut history,
            &[lane(&["Boss", "Sketch", "Mirror"]), other],
            &HashMap::new(),
            None,
        );
        assert_eq!(history, original);
        assert_eq!(losses.len(), 1);
        assert!(losses[0].message.contains("4 construction features"));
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
        let losses = assigned(
            &mut history,
            &[lane(&["Boss1", "Cut", "Boss2"])],
            &HashMap::new(),
            Some(0),
        );
        assert_eq!(losses.len(), 1);
        assert!(losses[0]
            .message
            .contains("1 unmatched or ambiguous features"));
    }

    #[test]
    fn features_that_the_tree_does_not_reach_charge_the_loss() {
        let mut history = history();
        history
            .features
            .retain(|feature| feature.name != "unmatched");
        history.features[0].tree_parent = Some(crate::records::TreeParent::Record {
            record_id: "missing".into(),
            source_id: None,
        });
        let losses = assigned(
            &mut history,
            &[lane(&["Boss", "Sketch", "Mirror"])],
            &HashMap::new(),
            Some(0),
        );
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            SldprtLossCode::HistoryConstructionOrderAssumed.kind()
        );
    }

    /// The lane names `Mirror` and `Boss`. A reference between them stands for `Sketch`, whose
    /// object another stream holds, and `unmatched` stands in the object of `Sketch`.
    #[test]
    fn a_feature_of_another_stream_stands_at_the_reference_to_it() {
        let mut history = history();
        let mut lane = lane(&["Boss", "Other", "Mirror"]);
        for (name, offset) in lane.names.iter_mut().zip([10, 15, 30]) {
            name.offset = offset;
        }
        let referenced = HashMap::from([(34, (20, 0)), (99, (20, 700))]);
        let mut losses = Vec::new();
        assign(
            std::slice::from_mut(&mut history),
            &[lane],
            &HashMap::new(),
            &mut losses,
            Some(0),
            |_| referenced.clone(),
        );
        assert_eq!(
            feature_names(&history),
            ["Boss", "Sketch", "unmatched", "Mirror"]
        );
        assert!(losses.is_empty());
    }
}
