// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;

use super::scalars::FeatureObjectNames;
use crate::records::{FeatureHistory, FeatureInputLane};

pub(crate) fn bind(
    histories: &mut [FeatureHistory],
    lanes: &[FeatureInputLane],
    inputs: &HashMap<String, Vec<(String, String)>>,
) {
    let mut name_counts = HashMap::<String, usize>::new();
    for feature in histories.iter().flat_map(|history| &history.features) {
        *name_counts.entry(feature.name.clone()).or_default() += 1;
    }
    for history in histories {
        let mut bindings = Vec::new();
        for owner in &history.features {
            if owner.properties.contains_key("Profile")
                || !owner.input_class.as_deref().is_some_and(|class| {
                    crate::carchive::rules::feature::PROFILE_OWNERS.contains(&class)
                })
                || name_counts.get(&owner.name) != Some(&1)
            {
                continue;
            }
            let mut profile = None;
            let mut valid = true;
            for lane in lanes {
                if FeatureObjectNames::new(&lane.names).of(owner).is_none() {
                    continue;
                }
                if lane
                    .names
                    .iter()
                    .filter(|name| name.value == owner.name)
                    .count()
                    != 1
                {
                    valid = false;
                    break;
                }
                let mut candidates = inputs
                    .get(&lane.id)
                    .into_iter()
                    .flatten()
                    .filter(|(name, _)| name == &owner.name);
                let Some((_, name)) = candidates.next() else {
                    valid = false;
                    break;
                };
                if candidates.next().is_some() || profile.is_some_and(|previous| previous != name) {
                    valid = false;
                    break;
                }
                profile = Some(name);
            }
            if !valid {
                continue;
            }
            let Some(name) = profile else {
                continue;
            };
            if name_counts.get(name) != Some(&1) {
                continue;
            }
            let mut sketches = history
                .features
                .iter()
                .filter(|feature| &feature.name == name);
            let Some(sketch) = sketches.next() else {
                continue;
            };
            let Some(source) = sketch.source_value() else {
                continue;
            };
            if sketches.next().is_none()
                && sketch.input_class.as_deref() == Some("moProfileFeature_c")
            {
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
