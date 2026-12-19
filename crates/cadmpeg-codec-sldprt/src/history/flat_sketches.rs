// SPDX-License-Identifier: Apache-2.0
//! The bend-lines and bounding-box sketch features of a flat pattern.

use std::collections::{HashMap, HashSet};

use crate::records::{Feature, FeatureHistory};

/// The native class of the profile feature records that a flat pattern's
/// bend-lines and bounding-box sketches have.
const PROFILE_CLASSES: [&str; 2] = ["moProfileFeature_c", "mo3DProfileFeature_c"];

/// The most sketches one flat pattern holds: the bend-lines sketch and the
/// bounding-box sketch.
const FLAT_SKETCHES: u32 = 2;

fn is_flat_record(record: &Feature) -> bool {
    record.kind == "Flat-Pattern"
        || matches!(
            record.input_class.as_deref(),
            Some("moFlatPattern_c" | "moTemplateFlatPattern_c")
        )
}

fn is_profile_record(record: &Feature) -> bool {
    match record.input_class.as_deref() {
        Some(class) => PROFILE_CLASSES.contains(&class),
        None => record.kind == "Sketch",
    }
}

/// The sketch features of each flat pattern of `history`, as pairs of the
/// sketch's record and the flat pattern's record, where `flat_owner` accepts
/// the flat pattern's record.
///
/// The source creates the bend-lines sketch and the bounding-box sketch with
/// the flat pattern, so their source identifiers are the two just before the
/// flat pattern's own. A sketch binds to a flat pattern when it is a profile
/// feature (by native class, or by Keywords kind where the stream names none)
/// and its identifier is one of the two before the identifier of a flat
/// pattern (by native class, or by Keywords kind), the run stopping at the
/// first record that is not a profile feature. The name of the sketch, which
/// the user can change, plays no part. A source identifier that two records
/// share binds nothing.
pub(crate) fn pairs(
    history: &FeatureHistory,
    flat_owner: impl Fn(&Feature) -> bool,
) -> Vec<(&Feature, &Feature)> {
    let mut by_source = HashMap::<u32, Vec<&Feature>>::new();
    for record in &history.features {
        if let Some(source) = record.source_value() {
            by_source.entry(source).or_default().push(record);
        }
    }
    let alone = |source: u32| match by_source.get(&source).map(Vec::as_slice) {
        Some([record]) => Some(*record),
        _ => None,
    };
    let mut found = Vec::new();
    for flat in history
        .features
        .iter()
        .filter(|record| is_flat_record(record) && flat_owner(record))
    {
        let Some(source) = flat.source_value() else {
            continue;
        };
        if alone(source).is_none_or(|record| record.id != flat.id) {
            continue;
        }
        for back in 1..=FLAT_SKETCHES {
            let Some(record) = source.checked_sub(back).and_then(alone) else {
                break;
            };
            if !is_profile_record(record) {
                break;
            }
            found.push((record, flat));
        }
    }
    found
}

/// The record identifiers of the flat-pattern sketch features of `histories`.
pub(crate) fn sketch_ids(histories: &[FeatureHistory]) -> HashSet<&str> {
    histories
        .iter()
        .flat_map(|history| pairs(history, |_| true))
        .map(|(sketch, _)| sketch.id.as_str())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{pairs, sketch_ids};
    use crate::records::{Feature, FeatureHistory, FeatureSource};
    use std::collections::BTreeMap;

    fn record(id: u32, source: u32, kind: &str, class: Option<&str>) -> Feature {
        Feature {
            id: format!("feature#{id}"),
            parent: "history".into(),
            xml_tag: "Feature".into(),
            tree_parent: None,
            source_id: FeatureSource::try_from(source.to_string().as_str()).ok(),
            ordinal: id,
            name: format!("Name{id}"),
            kind: kind.into(),
            input_class: class.map(str::to_owned),
            suppressed: false,
            parameters: BTreeMap::new(),
            dimension_properties: BTreeMap::new(),
            properties: BTreeMap::new(),
            text: None,
            content: Vec::new(),
        }
    }

    fn history(features: Vec<Feature>) -> FeatureHistory {
        FeatureHistory {
            id: "history".into(),
            part_name: None,
            properties: BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features,
        }
    }

    #[test]
    fn the_two_profile_features_before_a_flat_pattern_pair_with_it() {
        let profile = Some("moProfileFeature_c");
        let history = history(vec![
            record(1, 10, "Sketch", profile),
            record(2, 11, "Sketch", profile),
            record(3, 12, "Sketch", profile),
            record(4, 13, "Flat-Pattern", Some("moFlatPattern_c")),
        ]);
        let found = pairs(&history, |_| true);
        let ids = found
            .iter()
            .map(|(sketch, flat)| (sketch.id.as_str(), flat.id.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(
            ids,
            [("feature#3", "feature#4"), ("feature#2", "feature#4")]
        );
        assert!(pairs(&history, |_| false).is_empty());
        let all = sketch_ids(std::slice::from_ref(&history));
        assert!(all.contains("feature#2") && all.contains("feature#3"));
        assert!(!all.contains("feature#1"));
    }
}
