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
    let mut original_labels = originals
        .iter()
        .map(|(label, _)| *label)
        .collect::<Vec<_>>();
    original_labels.sort_unstable();
    let members = copies
        .members
        .iter()
        .map(|member| {
            let copy = group(&member.copies);
            let mut copy_labels = copy.iter().map(|(label, _)| *label).collect::<Vec<_>>();
            copy_labels.sort_unstable();
            (copy_labels == original_labels)
                .then_some((instance_index(member, layout)?, ids(&copy)))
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use cadmpeg_ir::design::ids::FeatureId;

    use super::copied_features;
    use crate::native::features::{
        FeatureOperationLabel, FeaturePatternCopies, FeaturePatternMember,
    };

    fn label(id: &str, value: &str) -> FeatureOperationLabel {
        FeatureOperationLabel {
            id: id.to_owned(),
            ordinal: 0,
            chain_place: None,
            value: value.to_owned(),
            section_link: String::new(),
            stable_identity: None,
            source_offset: 0,
            objects: crate::om::header_references::HeaderReferences::from_wire(
                [None; 4],
                [&[0xff]; 4],
            )
            .expect("null header refs"),
        }
    }

    #[test]
    fn mirror_copies_accept_reordered_helper_labels_with_matching_multiset() {
        let l_seed_s = label("s0", "EXTRACT_STRING");
        let l_seed_f = label("s1", "EXTRACT_FACE");
        let l_seed_o = label("s2", "SHELL");
        let l_mirror = label("m", "Mirror Feature");
        let l_inst = label("i", "Instance Feature");
        let l_copy_f = label("c0", "EXTRACT_FACE");
        let l_copy_s = label("c1", "EXTRACT_STRING");
        let l_copy_o = label("c2", "SHELL");
        let history = [
            &l_seed_s, &l_seed_f, &l_seed_o, &l_mirror, &l_inst, &l_copy_f, &l_copy_s, &l_copy_o,
        ];
        let mut features = BTreeMap::new();
        for l in &history {
            features.insert(
                l.id.as_str(),
                FeatureId::mint(format!("nx:test:feature#{}", l.id)).expect("id"),
            );
        }
        let copies = FeaturePatternCopies {
            originals: vec!["s0".to_owned(), "s1".to_owned(), "s2".to_owned()],
            members: vec![FeaturePatternMember {
                place: [1, 0],
                instances: vec!["i".to_owned()],
                copies: vec!["c0".to_owned(), "c1".to_owned(), "c2".to_owned()],
            }],
        };
        let record = copied_features(&copies, &l_mirror, &history, None, &features)
            .expect("reordered helper labels with matching multiset");
        assert_eq!(record.seeds.len(), 3);
        let members = record.members.expect("members");
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].0, vec![1]);
        assert_eq!(members[0].1.len(), 3);

        // Mismatched multiset must still be refused.
        let l_wrong = label("c2", "EXTRUDE");
        let bad_history = [
            &l_seed_s, &l_seed_f, &l_seed_o, &l_mirror, &l_inst, &l_copy_f, &l_copy_s, &l_wrong,
        ];
        assert!(copied_features(&copies, &l_mirror, &bad_history, None, &features).is_none());

        // Non-following copy must still be refused.
        let l_gap = label("g", "DATUM_PLANE");
        let mut gap_features = features.clone();
        gap_features.insert(
            "g",
            FeatureId::mint("nx:test:feature#g".to_owned()).expect("id"),
        );
        let gap_history = [
            &l_seed_s, &l_seed_f, &l_seed_o, &l_mirror, &l_inst, &l_gap, &l_copy_f, &l_copy_s,
            &l_copy_o,
        ];
        assert!(copied_features(&copies, &l_mirror, &gap_history, None, &gap_features).is_none());
    }
}
