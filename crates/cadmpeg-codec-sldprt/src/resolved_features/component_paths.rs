//! Component path resolution and selection value encoding.
use super::feature_sources::{FeatureSources, SourcedFeature};
use super::operations::feature_inline_operation_fields;
use super::scalars::FeatureObjectNames;
use crate::classification::{native_object_class, NativeClassKind};
use crate::design_read::nodes::{Node, Role};
use crate::records::{
    FeatureInputComponentPathEntry, FeatureInputEdgeSelection, FeatureInputLane, FeatureInputName,
};
use cadmpeg_core::decode::View;
use std::collections::{HashMap, HashSet};

enum ComponentProducer<'a> {
    Missing,
    Unique(&'a str),
    Ambiguous,
}

fn component_producers<'feature>(
    components: &[FeatureInputComponentPathEntry],
    features: impl IntoIterator<Item = impl Into<SourcedFeature<'feature>>>,
) -> HashMap<u32, ComponentProducer<'feature>> {
    let mut by_source = HashMap::new();
    for component in components {
        let Some(source) = View::u32_le_at(component.type_signature.as_ref(), 4) else {
            continue;
        };
        by_source.insert(source, ComponentProducer::Missing);
    }
    if by_source.is_empty() {
        return by_source;
    }
    for feature in features {
        let feature = feature.into();
        let Some(source) = feature.source_value() else {
            continue;
        };
        let Some(producer) = by_source.get_mut(&source) else {
            continue;
        };
        *producer = match producer {
            ComponentProducer::Missing => ComponentProducer::Unique(feature.feature.id.as_str()),
            ComponentProducer::Unique(_) | ComponentProducer::Ambiguous => {
                ComponentProducer::Ambiguous
            }
        };
    }
    by_source
}

pub(super) fn component_path_features<'a>(
    components: &[FeatureInputComponentPathEntry],
    features: impl IntoIterator<Item = impl Into<SourcedFeature<'a>>>,
) -> Vec<String> {
    let by_source = component_producers(components, features);
    let mut result: Vec<String> = Vec::new();
    for component in components {
        let Some(source_id) = View::u32_le_at(component.type_signature.as_ref(), 4) else {
            continue;
        };
        let Some(ComponentProducer::Unique(feature)) = by_source.get(&source_id) else {
            continue;
        };
        if !result.iter().any(|existing| existing == feature) {
            result.push((*feature).to_owned());
        }
    }
    result
}

pub(super) fn component_path_consumer<'a>(
    features: &FeatureSources<'a>,
    consumer_ref: &str,
) -> Option<SourcedFeature<'a>> {
    features
        .iter()
        .find(|consumer| consumer.feature.id == consumer_ref)
}

pub(super) fn component_feature_precedes(
    feature: SourcedFeature<'_>,
    consumer: SourcedFeature<'_>,
) -> bool {
    if feature.feature.parent != consumer.feature.parent {
        return false;
    }
    match (
        feature.source_value().filter(|source| *source != 0),
        consumer.source_value().filter(|source| *source != 0),
    ) {
        (Some(feature_source), Some(consumer_source)) => feature_source < consumer_source,
        _ => feature.feature.ordinal < consumer.feature.ordinal,
    }
}

pub(super) fn component_path_input_features(
    components: &[FeatureInputComponentPathEntry],
    features: &FeatureSources<'_>,
    consumer_ref: &str,
) -> Vec<String> {
    let mut producers = component_path_features(components, features.iter());
    if producers.is_empty() {
        return producers;
    }
    let Some(consumer) = component_path_consumer(features, consumer_ref) else {
        return Vec::new();
    };
    let mut retained = 0;
    for index in 0..producers.len() {
        let found = features
            .iter()
            .find(|feature| feature.feature.id == producers[index]);
        if let Some(feature) = found {
            if component_feature_precedes(feature, consumer) {
                producers.swap(retained, index);
                retained += 1;
            }
        }
    }
    producers.truncate(retained);
    producers
}

pub(crate) fn surface_selection_producer_features(
    components: &[FeatureInputComponentPathEntry],
    terminal_feature_ref: Option<&str>,
    features: &FeatureSources<'_>,
) -> Vec<String> {
    let mut producers = component_path_features(components, features.iter());
    if let Some(terminal) = terminal_feature_ref {
        if !producers.iter().any(|producer| producer == terminal) {
            producers.push(terminal.to_owned());
        }
    }
    producers
}

pub(crate) fn component_path_terminal_feature<'a>(
    components: &[FeatureInputComponentPathEntry],
    features: impl IntoIterator<Item = impl Into<SourcedFeature<'a>>>,
) -> Option<String> {
    let by_source = component_producers(components, features);
    for component in components.iter().rev() {
        let Some(source_id) = View::u32_le_at(component.type_signature.as_ref(), 4) else {
            continue;
        };
        match by_source.get(&source_id) {
            Some(ComponentProducer::Unique(feature)) => return Some((*feature).to_owned()),
            Some(ComponentProducer::Ambiguous) => return None,
            Some(ComponentProducer::Missing) | None => {}
        }
    }
    None
}

/// The record of the profile of each extrusion that every lane places beside
/// the same profile, by record id.
pub(crate) fn adjacent_extrusion_profiles<'a>(
    histories: &'a [crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) -> HashMap<&'a str, &'a str> {
    #[derive(PartialEq)]
    enum ProfileVote<'a> {
        Missing,
        Unique { profile: &'a str, strength: u8 },
        Ambiguous { strength: u8 },
    }

    let native_features = crate::records::HistoryFeatures::new(histories);
    let mut history_metadata = HashMap::new();
    for history in histories {
        history_metadata.insert(
            history.id.as_str(),
            crate::history::classify::HistoryMetadata::new(&history.features),
        );
    }
    let mut profiles = HashMap::<&str, Vec<ProfileVote<'_>>>::new();
    for lane in lanes {
        let names = FeatureObjectNames::new(&lane.names);
        let mut objects = native_features
            .iter()
            .filter(|feature| feature.input_class.as_deref() != Some("moSketchBitmap_c"))
            .filter_map(|feature| Some((names.of(feature)?, feature)))
            .filter(|(_, feature)| {
                !history_metadata
                    .get(feature.parent.as_str())
                    .is_some_and(|metadata| metadata.contains(feature))
            })
            .enumerate()
            .collect::<Vec<_>>();
        objects.sort_unstable_by(
            |(left_index, (left_name, _)), (right_index, (right_name, _))| {
                (left_name.offset, *left_index).cmp(&(right_name.offset, *right_index))
            },
        );
        let object_kind = |name: &FeatureInputName, feature: &crate::records::Feature| {
            let kind = native_object_class(feature.input_class.as_deref().unwrap_or_default());
            if is_profile_feature_object(feature) {
                NativeClassKind::ProfileFeature
            } else if kind == NativeClassKind::Unknown
                && (matches!(feature.xml_tag.as_str(), "Extrusion" | "Cut")
                    || feature_inline_operation_fields(lane, name).is_some())
            {
                NativeClassKind::Extrusion
            } else {
                kind
            }
        };
        let is_dissectable = |feature: &crate::records::Feature| {
            feature.properties.contains_key("DissectableChildren")
                || feature.properties.get("Dissectable").map(String::as_str) == Some("true")
        };
        for (_, (name, feature)) in &objects {
            if object_kind(name, feature) == NativeClassKind::Extrusion {
                profiles
                    .entry(feature.id.as_str())
                    .or_default()
                    .push(ProfileVote::Missing);
            }
        }
        let mut associations = Vec::new();
        for pair in objects.windows(2) {
            let [(_, (first_name, first)), (_, (second_name, second))] = pair else {
                continue;
            };
            let first_kind = object_kind(first_name, first);
            let second_kind = object_kind(second_name, second);
            let association = match (first_kind, second_kind) {
                (NativeClassKind::ProfileFeature, NativeClassKind::Extrusion) => {
                    Some((*first, *second, 0))
                }
                (NativeClassKind::Extrusion, NativeClassKind::ProfileFeature)
                    if is_dissectable(first) || is_dissected_profile_feature(second) =>
                {
                    Some((*second, *first, 1))
                }
                _ => None,
            };
            if let Some(association) = association {
                associations.push(association);
            }
        }
        for extrusion_index in 1..objects.len() {
            let (_, (extrusion_name, extrusion)) = objects[extrusion_index];
            if object_kind(extrusion_name, extrusion) != NativeClassKind::Extrusion {
                continue;
            }
            let mut selected = None;
            for profile_index in (0..extrusion_index).rev() {
                let (_, (profile_name, profile)) = objects[profile_index];
                if object_kind(profile_name, profile) == NativeClassKind::ProfileFeature
                    && profile_owns_intervening_sketch_blocks(
                        profile,
                        objects[profile_index + 1..extrusion_index]
                            .iter()
                            .map(|(_, (_, feature))| *feature),
                    )
                {
                    selected = Some(profile);
                    break;
                }
            }
            if let Some(profile) = selected {
                associations.push((profile, extrusion, 2));
            }
        }
        for (profile, extrusion, strength) in associations {
            let Some(vote) = profiles
                .get_mut(extrusion.id.as_str())
                .and_then(|votes| votes.last_mut())
            else {
                continue;
            };
            *vote = match vote {
                ProfileVote::Missing => ProfileVote::Unique {
                    profile: profile.id.as_str(),
                    strength,
                },
                ProfileVote::Unique {
                    profile: existing,
                    strength: existing_strength,
                } if *existing == profile.id.as_str() => ProfileVote::Unique {
                    profile: existing,
                    strength: (*existing_strength).max(strength),
                },
                ProfileVote::Unique {
                    strength: existing_strength,
                    ..
                }
                | ProfileVote::Ambiguous {
                    strength: existing_strength,
                } if strength > *existing_strength => ProfileVote::Unique {
                    profile: profile.id.as_str(),
                    strength,
                },
                ProfileVote::Unique {
                    strength: existing_strength,
                    ..
                } if strength == *existing_strength => ProfileVote::Ambiguous { strength },
                ProfileVote::Unique { .. } | ProfileVote::Ambiguous { .. } => {
                    continue;
                }
            };
        }
    }
    profiles
        .into_iter()
        .filter_map(|(extrusion, votes)| {
            let Some(&ProfileVote::Unique { profile, .. }) = votes.first() else {
                return None;
            };
            votes
                .iter()
                .all(|vote| matches!(vote, ProfileVote::Unique { profile: candidate, .. } if *candidate == profile))
                .then_some((extrusion, profile))
        })
        .collect()
}

pub(crate) fn is_profile_feature_object(feature: &crate::records::Feature) -> bool {
    native_object_class(feature.input_class.as_deref().unwrap_or_default())
        == NativeClassKind::ProfileFeature
        || (feature.input_class.is_none()
            && feature.xml_tag.eq_ignore_ascii_case("Sketch")
            && feature.source_value().is_some_and(|source| source != 0))
}

pub(super) fn profile_owns_intervening_sketch_blocks<'a>(
    profile: &crate::records::Feature,
    objects: impl IntoIterator<Item = &'a crate::records::Feature>,
) -> bool {
    let explicit_children = if let Some(encoded) = profile.properties.get("DissectableChildren") {
        let mut children = HashSet::new();
        for value in encoded.split(',') {
            let Ok(source) = value.trim().parse::<u32>() else {
                return false;
            };
            if source == 0 || !children.insert(source) {
                return false;
            }
        }
        Some(children)
    } else {
        None
    };
    let mut definitions = HashSet::new();
    let mut referenced_definitions = HashSet::new();
    let mut object_ids = HashSet::new();
    let mut has_instance = false;
    for feature in objects {
        let kind = native_object_class(feature.input_class.as_deref().unwrap_or_default());
        let Some(source) = feature.source_value().filter(|source| *source != 0) else {
            return false;
        };
        if !object_ids.insert(source) {
            return false;
        }
        match kind {
            NativeClassKind::SketchBlockDefinition => {
                definitions.insert(source);
            }
            NativeClassKind::SketchBlockInstance => {
                has_instance = true;
                let Some(definition) = feature
                    .properties
                    .get("BlockDefinition")
                    .and_then(|source| source.parse::<u32>().ok())
                    .filter(|source| *source != 0)
                else {
                    continue;
                };
                referenced_definitions.insert(definition);
            }
            _ => return false,
        }
    }
    if let Some(children) = explicit_children.as_ref() {
        return &definitions == children;
    }
    if definitions.len() != 1 || !has_instance {
        return false;
    }
    referenced_definitions.is_empty() || referenced_definitions == definitions
}

/// A block instance's profile feature where each lane that names the
/// instance places it in a uniquely owned block sequence before an extrusion.
pub(crate) fn sketch_block_hosts<'a>(
    histories: &'a [crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) -> HashMap<&'a str, &'a str> {
    let mut votes = HashMap::<&str, Option<&str>>::new();
    for history in histories {
        if !history.features.iter().any(|feature| {
            native_object_class(feature.input_class.as_deref().unwrap_or_default())
                == NativeClassKind::SketchBlockInstance
        }) {
            continue;
        }
        for lane in lanes {
            let names = FeatureObjectNames::new(&lane.names);
            let mut objects = history
                .features
                .iter()
                .filter_map(|feature| Some((names.of(feature)?.offset, feature)))
                .collect::<Vec<_>>();
            objects.sort_unstable_by_key(|(offset, _)| *offset);
            let mut hosts = HashMap::new();
            for (index, (_, profile)) in objects.iter().enumerate() {
                if !is_profile_feature_object(profile) {
                    continue;
                }
                let end = (index + 1..objects.len())
                    .find(|&at| {
                        !matches!(
                            native_object_class(
                                objects[at].1.input_class.as_deref().unwrap_or_default()
                            ),
                            NativeClassKind::SketchBlockDefinition
                                | NativeClassKind::SketchBlockInstance
                        )
                    })
                    .unwrap_or(objects.len());
                let blocks = &objects[index + 1..end];
                // A profile that lists its block definitions owns them whatever feature follows.
                let listed =
                    !blocks.is_empty() && profile.properties.contains_key("DissectableChildren");
                if !listed
                    && objects
                        .get(end)
                        .and_then(|(_, feature)| crate::classification::classify(feature))
                        != Some(crate::classification::FeatureClass::Extrude)
                    || objects
                        .get(index + 1)
                        .is_some_and(|next| next.0 == objects[index].0)
                    || end > index + 1
                        && objects
                            .get(end)
                            .is_some_and(|next| next.0 == objects[end - 1].0)
                    || blocks.windows(2).any(|pair| pair[0].0 == pair[1].0)
                    || !profile_owns_intervening_sketch_blocks(
                        profile,
                        blocks.iter().map(|(_, feature)| *feature),
                    )
                {
                    continue;
                }
                let definitions = blocks
                    .iter()
                    .filter(|(_, feature)| {
                        native_object_class(feature.input_class.as_deref().unwrap_or_default())
                            == NativeClassKind::SketchBlockDefinition
                    })
                    .filter_map(|(_, feature)| feature.source_value())
                    .collect::<HashSet<_>>();
                for (_, instance) in blocks.iter().filter(|(_, feature)| {
                    native_object_class(feature.input_class.as_deref().unwrap_or_default())
                        == NativeClassKind::SketchBlockInstance
                }) {
                    if instance
                        .properties
                        .get("BlockDefinition")
                        .and_then(|value| value.parse::<u32>().ok())
                        .is_some_and(|source| definitions.contains(&source))
                    {
                        hosts.insert(instance.id.as_str(), profile.id.as_str());
                    }
                }
            }
            for (_, instance) in objects.iter().filter(|(_, feature)| {
                native_object_class(feature.input_class.as_deref().unwrap_or_default())
                    == NativeClassKind::SketchBlockInstance
            }) {
                let host = hosts.get(instance.id.as_str()).copied();
                votes
                    .entry(instance.id.as_str())
                    .and_modify(|previous| {
                        if *previous != host {
                            *previous = None;
                        }
                    })
                    .or_insert(host);
            }
        }
    }
    votes
        .into_iter()
        .filter_map(|(instance, host)| Some((instance, host?)))
        .collect()
}

pub(crate) fn is_dissected_profile_feature(feature: &crate::records::Feature) -> bool {
    feature.properties.get("Description") == Some(&feature.name)
        && feature
            .name
            .rsplit_once('<')
            .and_then(|(_, suffix)| suffix.strip_suffix('>'))
            .is_some_and(|ordinal| {
                !ordinal.is_empty() && ordinal.bytes().all(|byte| byte.is_ascii_digit())
            })
}

/// Mark each unbound sketch that repeats the profile of the one sketch feature
/// it names.
pub(crate) fn project_dissected_sketches(
    nodes: &mut [Node],
    histories: &[crate::records::FeatureHistory],
) {
    let native_features = crate::records::HistoryFeatures::new(histories);
    let planar = nodes
        .iter()
        .filter(|node| matches!(node.role, Role::Sketch(_)))
        .map(|node| node.id.clone())
        .collect::<HashSet<_>>();
    for node in nodes {
        if !node.is_unbound_sketch()
            || !native_features
                .get(node.native_ref.as_str())
                .is_some_and(is_dissected_profile_feature)
        {
            continue;
        }
        let mut owners = node
            .references
            .iter()
            .filter(|reference| planar.contains(*reference));
        let Some(owner) = owners.next() else {
            continue;
        };
        if owners.all(|other| other == owner) {
            node.role = Role::Dissected(owner.clone());
        }
    }
}

fn append_compact_edge_path(value: &mut String, selection: &FeatureInputEdgeSelection) {
    if selection.components.is_empty() || !selection.references.is_empty() {
        append_joined_ids(value, selection.local_edge_ids.iter());
    } else {
        for (index, component) in selection.components.iter().enumerate() {
            if index != 0 {
                value.push(',');
            }
            if let Some(id) = component.local_id {
                value.push_str(&id.to_string());
            } else {
                value.push('_');
            }
        }
    }
}

fn append_joined_ids(value: &mut String, ids: impl Iterator<Item = impl std::fmt::Display>) {
    for (index, id) in ids.enumerate() {
        if index != 0 {
            value.push(',');
        }
        value.push_str(&id.to_string());
    }
}

pub(crate) fn compact_edge_path_value(selection: &FeatureInputEdgeSelection) -> String {
    let mut value = String::new();
    append_compact_edge_path(&mut value, selection);
    value
}

pub(crate) fn compact_edge_selection_set_value(
    selections: &[&FeatureInputEdgeSelection],
) -> String {
    let mut value = String::from(if selections.len() == 1 {
        "sldprt:feature-input:edge-ids:"
    } else {
        "sldprt:feature-input:edge-selection-vectors:"
    });
    if let [selection] = selections {
        if selection
            .components
            .iter()
            .all(|component| component.local_id.is_some())
        {
            append_joined_ids(&mut value, selection.local_edge_ids.iter());
            return value;
        }
    }
    for (index, selection) in selections.iter().enumerate() {
        if index != 0 {
            value.push(';');
        }
        append_compact_edge_path(&mut value, selection);
    }
    value
}

#[cfg(test)]
mod component_paths_tests;

#[cfg(test)]
mod tests;
