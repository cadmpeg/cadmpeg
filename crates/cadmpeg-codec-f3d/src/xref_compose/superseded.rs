// SPDX-License-Identifier: Apache-2.0
//! The `superseded` mark of the own component-path poses of external occurrences.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::products::Occurrence;

use crate::design::components::paths::{carriers_by_record, follow_chain, passes_sourced_frame};
use crate::design::components::LocalComponentSources;
use crate::ids::native_stream;
use crate::records::xref::XrefReference;

/// Marks each own pose whose occurrence chain is the present chain of no
/// instance.
///
/// The component that holds the placement decides the mark. A placement whose
/// owner is not known, or has no unique instantiated component, gets no mark,
/// and neither does a chain that cannot be followed: one with a record that is
/// no decoded occurrence, or an occurrence of an unknown component. A chain
/// through a fixed frame with a source reference gets no mark either.
pub(crate) fn mark(
    references: &mut [XrefReference],
    sources: &LocalComponentSources<'_>,
    local: &[Occurrence],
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
            pose.superseded = !passes_sourced_frame(&pose.owner_record_indices, stream, &carriers)
                && follow_chain(owners, container, (stream, components), &carriers)
                    .is_some_and(|(holder, contained)| !contained || holder != owner.target);
        }
    }
}
