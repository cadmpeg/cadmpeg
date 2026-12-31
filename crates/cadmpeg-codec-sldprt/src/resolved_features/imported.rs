// SPDX-License-Identifier: Apache-2.0
//! Values of base-body objects read by the archive walk.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::text::NonBlankString;

use crate::carchive::reader::BaseBody;
use crate::records::FeatureHistory;

pub(crate) fn enrich(
    histories: &mut [FeatureHistory],
    bodies: &[BaseBody],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let unique_names = cadmpeg_core::decode::unique_keys(
        histories
            .iter()
            .flat_map(|history| &history.features)
            .map(|feature| feature.name.clone()),
    );
    let mut bound = std::collections::BTreeSet::new();
    for feature in histories
        .iter_mut()
        .flat_map(|history| &mut history.features)
    {
        if !(feature.input_class.as_deref() == Some("moBaseBody_c")
            || (feature.input_class.is_none()
                && feature.kind.trim().eq_ignore_ascii_case("Imported")))
            || !bound.insert(feature.name.clone())
        {
            continue;
        }
        let mut matching = bodies.iter().filter(|body| body.name == feature.name);
        let Some(body) = matching.next() else {
            continue;
        };
        let mut assumed = body.assumed;
        let mut tail_unread = body.tail_unread;
        let mut disagreeing = Vec::new();
        for other in matching {
            assumed |= other.assumed;
            tail_unread |= other.tail_unread;
            let lane = other.lane.as_str();
            if other.properties != body.properties && !disagreeing.contains(&lane) {
                disagreeing.push(lane);
            }
        }
        let mut reasons = Vec::new();
        if !disagreeing.is_empty() {
            reasons.push(format!(
                "the reading of lane {} disagrees with the reading of lane {}",
                disagreeing.join(", "),
                body.lane
            ));
        }
        if !unique_names.contains(&feature.name) {
            reasons.push("another feature of the same name is in a second history".to_owned());
        }
        let held = body
            .properties
            .keys()
            .filter(|key| feature.properties.contains_key(key.as_str()))
            .cloned()
            .collect::<Vec<_>>();
        if !held.is_empty() {
            reasons.push(format!("the feature already holds {}", held.join(", ")));
        }
        if !reasons.is_empty() {
            losses.push(
                crate::loss::SldprtLossCode::FeatureImportedHeadLaneDisagreement
                    .note(format!(
                    "feature {} ({}): {}; the reading of lane {} is kept where the feature holds \
                     no value.",
                    feature.id,
                    feature.name,
                    reasons.join(" and "),
                    body.lane
                ))
                    .with_entity(feature.id.as_str()),
            );
        }
        if assumed {
            losses.push(crate::loss::SldprtLossCode::FeatureImportedHeadLayoutAssumed.note(format!(
                "feature {}: imported head fields use expected field classes or a checked short-tail boundary without a reconciled archive header.", feature.id)).with_entity(feature.id.as_str()));
        }
        if tail_unread {
            losses.push(
                crate::loss::SldprtLossCode::FeatureImportedTailUnread
                    .note(format!(
                        "feature {}: fields after its imported head remain in native input bytes.",
                        feature.id
                    ))
                    .with_entity(feature.id.as_str()),
            );
        }
        for (key, value) in &body.properties {
            if let Some(key) = NonBlankString::new(key.clone()) {
                feature
                    .properties
                    .entry(key)
                    .or_insert_with(|| value.clone());
            }
        }
    }
}

pub(crate) fn recover(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    histories: &[FeatureHistory],
    lanes: &[crate::records::FeatureInputLane],
    bodies: &mut Vec<BaseBody>,
    version: impl Fn(&crate::records::FeatureInputLane) -> Option<u32>,
    votes: &super::stream_votes::StreamVotes,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), cadmpeg_core::CodecError> {
    use super::scalars::FeatureObjects;
    use crate::layout::mfc_new_class_header;
    use cadmpeg_core::decode::u64_from_index;

    let features = histories
        .iter()
        .flat_map(|history| &history.features)
        .collect::<Vec<_>>();
    let mut name_counts = std::collections::HashMap::<&str, usize>::new();
    for feature in &features {
        let count = name_counts.entry(feature.name.as_str()).or_default();
        if let Some(next) = count.checked_add(1) {
            *count = next;
        }
    }
    let mut lane_objects = lanes
        .iter()
        .map(|lane| (lane, FeatureObjects::new(histories, lane)))
        .collect::<Vec<_>>();
    // `enrich` keeps the first reading of a body: that of the active lane.
    lane_objects.sort_by_key(|(lane, _)| !votes.is_active(lane));
    for feature in &features {
        let base = feature.input_class.as_deref() == Some("moBaseBody_c");
        if !(base
            || (feature.input_class.is_none()
                && feature.kind.trim().eq_ignore_ascii_case("Imported")))
            || name_counts.get(feature.name.as_str()).copied() != Some(1)
            || bodies.iter().any(|body| body.name == feature.name)
        {
            continue;
        }
        for (lane, objects) in &lane_objects {
            let Some(name) = objects
                .names()
                .of(feature)
                .filter(|name| name.value == feature.name)
            else {
                continue;
            };
            let direct = lane.classes.iter().any(|class| {
                class.name == "moBaseBody_c"
                    && u64_from_index(mfc_new_class_header::LEN)
                        .checked_add(u64_from_index(class.name.len()))
                        .and_then(|len| class.offset.checked_add(len))
                        == Some(name.offset)
            });
            let Some(span) = objects.span(feature) else {
                continue;
            };
            if !(direct
                || base
                    && super::operations::repeated_class_token(&lane.native_payload, span.start)
                        .is_some_and(super::is_class_token))
            {
                continue;
            }
            let reading = crate::carchive::recover_base_body(
                ctx,
                &lane.native_payload[..span.end],
                span.start,
                &feature.name,
                version(lane),
            )?;
            if reading.depth_stopped {
                losses.push(
                    crate::loss::SldprtLossCode::FeatureInputArchiveWalkStopped.note(format!(
                        "feature {} ({}), lane {}: the archive object nesting limit {} stopped \
                     imported head or tail recovery; decoded fields are kept and unread fields \
                     remain in native input bytes.",
                        feature.id,
                        feature.name,
                        lane.id,
                        ctx.policy().limits.max_recursion_depth
                    )),
                );
            }
            if let Some(mut body) = reading.body {
                body.lane.clone_from(&lane.id);
                bodies.push(body);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::test_support::records::history_feature;

    use super::*;

    fn history() -> Vec<FeatureHistory> {
        vec![crate::test_support::history::history(vec![
            history_feature("base", "Base", "Imported", Some("moBaseBody_c")),
        ])]
    }

    fn body(word: &str) -> BaseBody {
        lane_body("Config-0", word)
    }

    fn lane_body(lane: &str, word: &str) -> BaseBody {
        BaseBody {
            lane: lane.into(),
            name: "Base".into(),
            assumed: false,
            tail_unread: false,
            properties: [("BaseBodyTrailerWord".into(), word.into())].into(),
        }
    }

    #[test]
    fn agreed_values_reach_native_properties() {
        let mut histories = history();
        enrich(&mut histories, &[body("7"), body("7")], &mut Vec::new());
        assert_eq!(
            histories[0].features[0].properties["BaseBodyTrailerWord"],
            "7"
        );
    }

    #[test]
    fn conflicting_configuration_values_remain_in_their_lanes() {
        let mut histories = history();
        let mut losses = Vec::new();
        enrich(
            &mut histories,
            &[lane_body("Config-0", "7"), lane_body("Config-1", "8")],
            &mut losses,
        );
        assert_eq!(
            histories[0].features[0].properties["BaseBodyTrailerWord"],
            "7"
        );
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::SldprtLossCode::FeatureImportedHeadLaneDisagreement.kind()
        );
        assert!(losses[0].message.contains("Base"));
        assert!(losses[0].message.contains("Config-0"));
        assert!(losses[0].message.contains("Config-1"));
    }

    #[test]
    fn duplicate_names_keep_the_first_history_and_charge_the_loss() {
        let mut histories = history();
        let mut other = histories[0].clone();
        other.id = "other-history".into();
        other.features[0].id = "other-base".into();
        other.features[0].parent = other.id.clone();
        histories.push(other);
        let mut losses = Vec::new();
        enrich(&mut histories, &[body("7")], &mut losses);
        assert_eq!(
            histories[0].features[0].properties["BaseBodyTrailerWord"],
            "7"
        );
        assert!(histories[1].features[0].properties.is_empty());
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::SldprtLossCode::FeatureImportedHeadLaneDisagreement.kind()
        );
    }

    #[test]
    fn an_unclassified_imported_kind_keeps_an_assumed_named_head() {
        let mut histories = history();
        histories[0].features[0].input_class = None;
        let mut reading = body("7");
        reading.assumed = true;
        let mut losses = Vec::new();
        enrich(&mut histories, &[reading], &mut losses);
        assert_eq!(
            histories[0].features[0].properties["BaseBodyTrailerWord"],
            "7"
        );
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::SldprtLossCode::FeatureImportedHeadLayoutAssumed.kind()
        );
    }
}
