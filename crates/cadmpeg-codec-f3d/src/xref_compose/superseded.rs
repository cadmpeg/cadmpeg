// SPDX-License-Identifier: Apache-2.0
//! The `superseded` mark of the own component-path poses of external occurrences.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::report::loss::LossNote;

use crate::design::components::paths::{carriers_by_record, follow_chain, passes_sourced_frame};
use crate::design::components::LocalComponentSources;
use crate::ids::native_stream;
use crate::loss::F3dLossCode;
use crate::records::feature::assembly_features::DesignComponentOccurrence;
use crate::records::xref::XrefReference;

/// Marks each own pose whose occurrence chain is the present chain of no
/// instance.
///
/// The component that holds the placement decides the mark. A placement whose
/// owner is not known, or has no unique instantiated component, gets no mark,
/// and neither does a chain that cannot be followed: one with a record that is
/// no decoded occurrence, or an occurrence of an unknown component. A chain
/// through a fixed frame with a source reference is assumed to be current.
pub(crate) fn mark(
    references: &mut [XrefReference],
    sources: &LocalComponentSources<'_>,
    local: &[Occurrence],
    losses: &mut Vec<LossNote>,
) {
    if references
        .iter()
        .all(|reference| reference.current_pose.is_none() && reference.owned_poses.is_empty())
    {
        return;
    }
    let carriers = carriers_by_record(sources.occurrences);
    let by_id = sources
        .occurrences
        .iter()
        .map(|carrier| (carrier.id.as_str(), carrier))
        .collect::<BTreeMap<_, _>>();
    // The components that the document instantiates.
    let instantiated = local
        .iter()
        .filter_map(|occurrence| {
            let native_ref = occurrence.native_ref.as_ref()?;
            let carrier = by_id.get(cadmpeg_ir::ids::Identity::as_str(native_ref))?;
            let stream = native_stream(&carrier.id)?;
            let components = sources.components.get(stream)?;
            let definition = components.roots.get(&carrier.component_record_index)?;
            Some((stream, definition.root_entity))
        })
        .collect::<BTreeSet<_>>();
    let plain = sources
        .occurrences
        .iter()
        .any(DesignComponentOccurrence::has_fixed_source_record)
        .then(|| without_sourced_frames(sources));
    for reference in references {
        let Some(source) = &reference.placement_source else {
            continue;
        };
        let stream = source.stream.as_str();
        let (Some(owner), Some(components)) = (&source.owner, sources.components.get(stream))
        else {
            continue;
        };
        let Some(root) = components
            .root_component
            .and_then(|record| components.roots.get(&record))
        else {
            continue;
        };
        let at_root = owner.target == root.root_entity;
        let unique = components
            .roots
            .values()
            .filter(|definition| definition.root_entity == owner.target)
            .count()
            == 1;
        if !(at_root || unique && instantiated.contains(&(stream, owner.target))) {
            continue;
        }
        if let Some(pose) = &mut reference.current_pose {
            pose.superseded =
                !at_root && crate::xref::own_path_chain_is_placement(&pose.frame_bytes);
        }
        for pose in &mut reference.owned_poses {
            // An element list can omit outer owners, so it can start anywhere.
            let container =
                crate::xref::owned_path_states_chain(&pose.frame_bytes).then_some(root.root_entity);
            let owners = pose.owner_record_indices.iter().rev().copied();
            pose.superseded = follow_chain(owners, container, (stream, components), &carriers)
                .is_some_and(|(holder, contained)| !contained || holder != owner.target);
            let assumed_owner = plain
                .as_ref()
                .is_some_and(|plain| !at_root && !plain.contains(&(stream, owner.target)));
            if pose.superseded
                && passes_sourced_frame(&pose.owner_record_indices, stream, &carriers)
            {
                pose.superseded = false;
                losses.push(F3dLossCode::LocalOccurrenceCarrierAssumed.note(format!(
                    "component-path carrier {} of external occurrence carrier {} in {stream} is assumed to be current; its occurrence chain passes a fixed local component-occurrence frame with a source reference and is the present chain of no instance",
                    pose.carrier_record_index, source.carrier_record_index
                )));
            } else if pose.superseded && assumed_owner {
                losses.push(F3dLossCode::LocalOccurrenceCarrierAssumed.note(format!(
                    "component-path carrier {} of external occurrence carrier {} in {stream} is assumed to be superseded; only fixed local component-occurrence frames with a source reference place the component that holds the external occurrence",
                    pose.carrier_record_index, source.carrier_record_index
                )));
            }
        }
    }
}

/// The components that the root component of each Design stream reaches without a
/// fixed frame with a source reference, by stream and root entity.
fn without_sourced_frames<'a>(sources: &LocalComponentSources<'a>) -> BTreeSet<(&'a str, u64)> {
    let mut links = BTreeMap::<(&str, u64), Vec<u64>>::new();
    for carrier in sources.occurrences {
        let Some(stream) = native_stream(&carrier.id) else {
            continue;
        };
        let target = sources
            .components
            .get(stream)
            .and_then(|components| components.roots.get(&carrier.component_record_index));
        if let Some(target) = target.filter(|_| !carrier.has_fixed_source_record()) {
            links
                .entry((stream, carrier.owner_entity))
                .or_default()
                .push(target.root_entity);
        }
    }
    let mut pending = sources
        .components
        .iter()
        .filter_map(|(stream, components)| {
            let root = components.roots.get(&components.root_component?)?;
            Some((stream.as_str(), root.root_entity))
        })
        .collect::<Vec<_>>();
    let mut reached = BTreeSet::new();
    while let Some(entity) = pending.pop() {
        if reached.insert(entity) {
            let below = links.get(&entity).into_iter().flatten();
            pending.extend(below.map(|target| (entity.0, *target)));
        }
    }
    reached
}
