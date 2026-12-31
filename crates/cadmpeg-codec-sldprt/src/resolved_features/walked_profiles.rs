// SPDX-License-Identifier: Apache-2.0

use crate::sole::sole_in;

use super::scalars::named_lanes;
use super::stream_votes::StreamVotes;
use crate::records::{FeatureHistory, FeatureInputLane};

pub(crate) fn bind(
    histories: &mut [FeatureHistory],
    lanes: &[FeatureInputLane],
    exact: &super::profiles::ExactProfiles,
    votes: &StreamVotes,
) {
    let unique_names = cadmpeg_core::decode::unique_keys(
        histories
            .iter()
            .flat_map(|history| &history.features)
            .map(|feature| feature.name.clone()),
    );
    let named = named_lanes(lanes);
    for history in histories {
        let mut bindings = Vec::new();
        for owner in &history.features {
            if owner.properties.contains_key("Profile")
                || owner.input_class.as_deref().is_none_or(|class| {
                    !crate::carchive::rules::feature::PROFILE_OWNERS.contains(&class)
                })
                || !unique_names.contains(&owner.name)
            {
                continue;
            }
            let readings = named
                .iter()
                .filter(|(_, object_names)| object_names.of(owner).is_some())
                .map(|&(lane, _)| {
                    let names = lane.names.iter().filter(|name| name.value == owner.name);
                    let read = exact.walks.get(&lane.id).and_then(|walk| {
                        sole_in(&walk.profile_inputs, |(name, _)| *name == owner.name)
                    });
                    let profile = (names.count() == 1).then_some(read).flatten();
                    (lane, profile.map(|(_, name)| name))
                })
                .collect::<Vec<_>>();
            let Some(&name) = votes.decided(&readings) else {
                continue;
            };
            if !unique_names.contains(name) {
                continue;
            }
            let Some(sketch) = sole_in(&history.features, |feature| &feature.name == name) else {
                continue;
            };
            let Some(source) = sketch.source_value() else {
                continue;
            };
            if sketch.input_class.as_deref() == Some("moProfileFeature_c") {
                bindings.push((owner.id.clone(), source));
            }
        }
        for (id, source) in bindings {
            if let Some(owner) = history.features.iter_mut().find(|feature| feature.id == id) {
                owner.properties.insert(
                    cadmpeg_core::nonblank_literal!("Profile"),
                    source.to_string(),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests;
