// SPDX-License-Identifier: Apache-2.0
//! The seeds and the member features of the patterns of a part's history.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::ids::FeatureId;

use crate::native::features::{
    FeatureOperationLabel, FeaturePatternCopies, FeaturePatternMember, FeaturePatternMembers,
};
use crate::native::operation::PatternRecord;
use crate::om::feature_constructions::ResolvedPattern;

/// The record of each pattern, by the id of its label. An `Instance Feature`
/// whose pattern states its members has no feature of its own, so it leaves
/// `features`.
///
/// `history` is in construction order.
pub(super) fn pattern_records<'a>(
    patterns: &BTreeMap<String, FeaturePatternMembers>,
    history: &[&'a FeatureOperationLabel],
    layout: impl Fn(&FeatureOperationLabel) -> Option<&'a ResolvedPattern>,
    features: &mut BTreeMap<&str, FeatureId>,
) -> BTreeMap<String, PatternRecord> {
    let mut records = BTreeMap::new();
    for label in history {
        let Some(pattern) = patterns.get(&label.id) else {
            continue;
        };
        let copied = pattern.copies.as_ref().and_then(|copies| {
            let mirror = label.value == "Mirror Feature";
            let resolved_layout = (!mirror).then(|| layout(label)).flatten();
            if !mirror && resolved_layout.is_none() {
                return None;
            }
            let record = copied_features(copies, label, history, resolved_layout, features)?;
            for instance in copies.members.iter().flat_map(|member| &member.instances) {
                features.remove(instance.as_str());
            }
            Some(record)
        });
        let record = copied.or_else(|| {
            let seeds = pattern.seeds.iter();
            Some(PatternRecord {
                seeds: seeds
                    .map(|seed| features.get(seed.as_str()).cloned())
                    .collect::<Option<_>>()?,
                members: None,
            })
        });
        if let Some(record) = record {
            records.insert(label.id.clone(), record);
        }
    }
    records
}

/// The record of a pattern whose instances repeat all features of its seeds.
/// `None` where an instance has other features, or where another feature stands
/// between the pattern and them.
fn copied_features(
    copies: &FeaturePatternCopies,
    pattern: &FeatureOperationLabel,
    history: &[&FeatureOperationLabel],
    layout: Option<&ResolvedPattern>,
    features: &BTreeMap<&str, FeatureId>,
) -> Option<PatternRecord> {
    let group = |operations: &[String]| {
        let wanted = operations
            .iter()
            .map(String::as_str)
            .collect::<BTreeSet<_>>();
        history
            .iter()
            .filter(|label| wanted.contains(label.id.as_str()))
            .filter_map(|label| Some((label.value.as_str(), features.get(label.id.as_str())?)))
            .collect::<Vec<_>>()
    };
    let ids = |group: &[(&str, &FeatureId)]| {
        group
            .iter()
            .map(|(_, feature)| (*feature).clone())
            .collect::<Vec<_>>()
    };
    let originals = group(&copies.originals);
    let members = copies
        .members
        .iter()
        .map(|member| {
            let copy = group(&member.copies);
            let same = copy
                .iter()
                .map(|(label, _)| label)
                .eq(originals.iter().map(|(label, _)| label));
            same.then_some((instance_index(member, layout)?, ids(&copy)))
        })
        .collect::<Option<Vec<_>>>()?;
    let instances = copies
        .members
        .iter()
        .flat_map(|member| &member.instances)
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    let copied = members
        .iter()
        .flat_map(|(_, features)| features)
        .collect::<BTreeSet<_>>();
    let following = history
        .iter()
        .skip_while(|label| label.id != pattern.id)
        .skip(1)
        .filter(|label| !instances.contains(label.id.as_str()))
        .filter_map(|label| features.get(label.id.as_str()))
        .take(copied.len())
        .collect::<BTreeSet<_>>();
    (!originals.is_empty() && !copied.is_empty() && following == copied).then(|| PatternRecord {
        seeds: ids(&originals),
        members: Some(members),
    })
}

/// The coordinates of `member` in a layout of one or two runs, or the single
/// reflection of a mirror (`layout == None`).
fn instance_index(
    member: &FeaturePatternMember,
    layout: Option<&ResolvedPattern>,
) -> Option<Vec<i32>> {
    let [first, second] = member.place.map(i32::try_from);
    let (first, second) = (first.ok()?, second.ok()?);
    match layout {
        None => (first == 1 && second == 0).then(|| vec![1]),
        Some(ResolvedPattern::Linear {
            second: Some(_), ..
        }) => Some(vec![first, second]),
        Some(
            ResolvedPattern::Linear { second: None, .. }
            | ResolvedPattern::Circular { radial: None, .. },
        ) => (second == 0).then(|| vec![first]),
        Some(ResolvedPattern::Circular {
            radial: Some(_), ..
        }) => None,
    }
}
