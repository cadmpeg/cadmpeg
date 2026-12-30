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
    let mut resolved_mirrors = BTreeSet::new();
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
            if let Some(record) = copied_features(
                copies,
                label,
                history,
                resolved_layout,
                &resolved_mirrors,
                features,
            ) {
                for instance in copies.members.iter().flat_map(|member| &member.instances) {
                    features.remove(instance.as_str());
                }
                if mirror {
                    resolved_mirrors.insert(label.id.as_str());
                }
                return Some(record);
            }
            if let Some(record) =
                identical_outputs(pattern, copies, history, resolved_layout, features)
            {
                for member in &copies.members {
                    for instance in &member.instances {
                        features.remove(instance.as_str());
                    }
                    for copy in &member.copies {
                        features.remove(copy.as_str());
                    }
                }
                return Some(record);
            }
            None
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

/// The record of a pattern or mirror whose instances each hold one
/// `IDENTICAL INSTANCE OUTPUT` per seed feature (and no other owned feature).
/// Its `Instance Feature` and `IDENTICAL INSTANCE OUTPUT` records are absorbed
/// into the owning pattern while the pattern keeps `members: None` (implicit).
fn identical_outputs(
    pattern: &FeaturePatternMembers,
    copies: &FeaturePatternCopies,
    history: &[&FeatureOperationLabel],
    layout: Option<&ResolvedPattern>,
    features: &BTreeMap<&str, FeatureId>,
) -> Option<PatternRecord> {
    if pattern.seeds.is_empty() || copies.members.is_empty() {
        return None;
    }
    let seeds = pattern
        .seeds
        .iter()
        .map(|seed| features.get(seed.as_str()).cloned())
        .collect::<Option<Vec<_>>>()?;
    let labels_by_id = history
        .iter()
        .map(|label| (label.id.as_str(), label.value.as_str()))
        .collect::<BTreeMap<_, _>>();
    if copies
        .originals
        .iter()
        .any(|id| labels_by_id.get(id.as_str()) == Some(&"IDENTICAL INSTANCE OUTPUT"))
    {
        return None;
    }
    let mut seen_outputs = BTreeSet::new();
    for member in &copies.members {
        instance_index(member, layout)?;
        if member.instances.is_empty()
            || member.copies.len() != pattern.seeds.len()
            || member.copies.iter().any(|id| {
                labels_by_id.get(id.as_str()) != Some(&"IDENTICAL INSTANCE OUTPUT")
                    || !features.contains_key(id.as_str())
                    || !seen_outputs.insert(id.as_str())
            })
        {
            return None;
        }
    }
    Some(PatternRecord {
        seeds,
        members: None,
    })
}

/// The record of a pattern whose instances repeat all features of its seeds.
/// `None` where an instance has other features, or where another feature stands
/// between the pattern and them.
fn copied_features(
    copies: &FeaturePatternCopies,
    pattern: &FeatureOperationLabel,
    history: &[&FeatureOperationLabel],
    layout: Option<&ResolvedPattern>,
    resolved_mirrors: &BTreeSet<&str>,
    features: &BTreeMap<&str, FeatureId>,
) -> Option<PatternRecord> {
    let group = |operations: &[String]| {
        let wanted = operations
            .iter()
            .map(String::as_str)
            .collect::<BTreeSet<_>>();
        history
            .iter()
            .copied()
            .filter(|label| wanted.contains(label.id.as_str()))
            .filter_map(|label| Some((label, features.get(label.id.as_str())?)))
            .collect::<Vec<_>>()
    };
    let ids = |group: &[(&FeatureOperationLabel, &FeatureId)]| {
        group
            .iter()
            .map(|(_, feature)| (*feature).clone())
            .collect::<Vec<_>>()
    };
    let originals = group(&copies.originals);
    let mut original_labels = originals
        .iter()
        .map(|(label, _)| label.value.as_str())
        .collect::<Vec<_>>();
    original_labels.sort_unstable();
    let copies_by_member = copies
        .members
        .iter()
        .map(|member| {
            let copy = group(&member.copies);
            let mut copy_labels = copy
                .iter()
                .map(|(label, _)| label.value.as_str())
                .collect::<Vec<_>>();
            copy_labels.sort_unstable();
            Some((instance_index(member, layout)?, copy, copy_labels))
        })
        .collect::<Option<Vec<_>>>()?;
    let matches_direct = copies_by_member
        .iter()
        .all(|(_, _, copy_labels)| *copy_labels == original_labels);
    let originals = if matches_direct {
        originals
    } else {
        // When a seed is a resolved `Mirror Feature` whose mirrored copies were
        // already expanded into `originals`, an outer `Pattern Feature` lists
        // the flattened copies without the nested `Mirror Feature` wrapper.
        let any_mirror_in_copies = copies_by_member
            .iter()
            .any(|(_, _, copy_labels)| copy_labels.contains(&"Mirror Feature"));
        let filtered = originals
            .iter()
            .copied()
            .filter(|(label, _)| {
                !(label.value == "Mirror Feature" && resolved_mirrors.contains(label.id.as_str()))
            })
            .collect::<Vec<_>>();
        if any_mirror_in_copies || filtered.len() == originals.len() {
            return None;
        }
        let mut filtered_labels = filtered
            .iter()
            .map(|(label, _)| label.value.as_str())
            .collect::<Vec<_>>();
        filtered_labels.sort_unstable();
        if !copies_by_member
            .iter()
            .all(|(_, _, copy_labels)| *copy_labels == filtered_labels)
        {
            return None;
        }
        filtered
    };
    let members = copies_by_member
        .into_iter()
        .map(|(index, copy, _)| (index, ids(&copy)))
        .collect::<Vec<_>>();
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

    use super::{copied_features, identical_outputs};
    use crate::native::features::{
        FeatureOperationLabel, FeaturePatternCopies, FeaturePatternMember, FeaturePatternMembers,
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
        let empty_mirrors = std::collections::BTreeSet::new();
        let record = copied_features(
            &copies,
            &l_mirror,
            &history,
            None,
            &empty_mirrors,
            &features,
        )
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
        assert!(copied_features(
            &copies,
            &l_mirror,
            &bad_history,
            None,
            &empty_mirrors,
            &features
        )
        .is_none());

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
        assert!(copied_features(
            &copies,
            &l_mirror,
            &gap_history,
            None,
            &empty_mirrors,
            &gap_features
        )
        .is_none());
    }

    #[test]
    fn outer_pattern_accepts_flattened_copies_of_resolved_nested_mirror() {
        let l_ext = label("e0", "EXTRUDE");
        let l_mir = label("m0", "Mirror Feature");
        let l_mir_copy = label("mc0", "EXTRUDE");
        let l_pat = label("p0", "Pattern Feature");
        let l_inst = label("i0", "Instance Feature");
        let l_c0 = label("c0", "EXTRUDE");
        let l_c1 = label("c1", "EXTRUDE");
        let history = [&l_ext, &l_mir, &l_mir_copy, &l_pat, &l_inst, &l_c0, &l_c1];
        let mut features = BTreeMap::new();
        for l in &history {
            features.insert(
                l.id.as_str(),
                FeatureId::mint(format!("nx:test:feature#{}", l.id)).expect("id"),
            );
        }
        let copies = FeaturePatternCopies {
            originals: vec!["e0".to_owned(), "m0".to_owned(), "mc0".to_owned()],
            members: vec![FeaturePatternMember {
                place: [1, 0],
                instances: vec!["i0".to_owned()],
                copies: vec!["c0".to_owned(), "c1".to_owned()],
            }],
        };
        let layout = crate::om::feature_constructions::ResolvedPattern::Linear {
            first: crate::om::feature_constructions::holes_patterns::ResolvedLinearRun {
                count: 2,
                pitch_expression: "p1".to_owned(),
                direction: None,
            },
            second: None,
        };
        // Unresolved mirror must NOT be stripped.
        let empty = std::collections::BTreeSet::new();
        assert!(
            copied_features(&copies, &l_pat, &history, Some(&layout), &empty, &features).is_none()
        );

        // Resolved mirror wrapper is stripped when copies are flattened.
        let resolved = std::collections::BTreeSet::from(["m0"]);
        let record = copied_features(
            &copies,
            &l_pat,
            &history,
            Some(&layout),
            &resolved,
            &features,
        )
        .expect("flattened nested mirror copies");
        assert_eq!(record.seeds.len(), 2);
        let members = record.members.expect("members");
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].0, vec![1]);
        assert_eq!(members[0].1.len(), 2);
    }

    #[test]
    fn identical_outputs_require_one_output_per_seed_and_valid_place() {
        let l_s0 = label("s0", "EXTRUDE");
        let l_s1 = label("s1", "EXTRUDE");
        let l_pat = label("p0", "Pattern Feature");
        let l_i0 = label("i0", "Instance Feature");
        let l_o0 = label("o0", "IDENTICAL INSTANCE OUTPUT");
        let l_o1 = label("o1", "IDENTICAL INSTANCE OUTPUT");
        let history = [&l_s0, &l_s1, &l_pat, &l_i0, &l_o0, &l_o1];
        let mut features = BTreeMap::new();
        for l in &history {
            features.insert(
                l.id.as_str(),
                FeatureId::mint(format!("nx:test:feature#{}", l.id)).expect("id"),
            );
        }
        let pattern = FeaturePatternMembers {
            seeds: vec!["s0".to_owned(), "s1".to_owned()],
            copies: None,
        };
        let copies = FeaturePatternCopies {
            originals: vec!["s0".to_owned(), "s1".to_owned()],
            members: vec![FeaturePatternMember {
                place: [1, 0],
                instances: vec!["i0".to_owned()],
                copies: vec!["o0".to_owned(), "o1".to_owned()],
            }],
        };
        let layout = crate::om::feature_constructions::ResolvedPattern::Linear {
            first: crate::om::feature_constructions::holes_patterns::ResolvedLinearRun {
                count: 2,
                pitch_expression: "p1".to_owned(),
                direction: None,
            },
            second: None,
        };
        let record = identical_outputs(&pattern, &copies, &history, Some(&layout), &features)
            .expect("valid identical outputs");
        assert_eq!(record.seeds.len(), 2);
        assert_eq!(record.members, None);

        // Wrong output count must be refused.
        let mut bad_count = FeaturePatternCopies {
            originals: copies.originals.clone(),
            members: vec![FeaturePatternMember {
                place: [1, 0],
                instances: vec!["i0".to_owned()],
                copies: vec!["o0".to_owned()],
            }],
        };
        assert!(
            identical_outputs(&pattern, &bad_count, &history, Some(&layout), &features).is_none()
        );

        // Duplicate output id must be refused.
        bad_count.members[0].copies = vec!["o0".to_owned(), "o0".to_owned()];
        assert!(
            identical_outputs(&pattern, &bad_count, &history, Some(&layout), &features).is_none()
        );

        // Invalid place for 1D layout must be refused.
        let mut bad_place = FeaturePatternCopies {
            originals: copies.originals.clone(),
            members: vec![FeaturePatternMember {
                place: [1, 1],
                instances: vec!["i0".to_owned()],
                copies: vec!["o0".to_owned(), "o1".to_owned()],
            }],
        };
        assert!(
            identical_outputs(&pattern, &bad_place, &history, Some(&layout), &features).is_none()
        );

        // Non-identical output label must be refused.
        let l_other = label("o1", "EXTRUDE");
        let bad_history = [&l_s0, &l_s1, &l_pat, &l_i0, &l_o0, &l_other];
        bad_place.members[0].place = [1, 0];
        assert!(
            identical_outputs(&pattern, &bad_place, &bad_history, Some(&layout), &features)
                .is_none()
        );
    }
}
