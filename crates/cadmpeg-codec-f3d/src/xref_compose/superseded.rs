// SPDX-License-Identifier: Apache-2.0
//! The `superseded` mark of the own component-path poses of external occurrences.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::products::Occurrence;

use crate::design::components::LocalComponentSources;
use crate::ids::native_stream;
use crate::records::xref::XrefReference;

/// Marks each own pose whose occurrence chain is the present chain of no
/// instance.
///
/// The component that holds the placement decides the mark. A placement whose
/// owner is not known, or has no unique instantiated component, gets no mark,
/// and neither does a chain that cannot be followed: one with a record that is
/// no decoded occurrence, or an occurrence of an unknown component.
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
    let by_id = sources
        .occurrences
        .iter()
        .map(|carrier| (carrier.id.as_str(), carrier))
        .collect::<BTreeMap<_, _>>();
    // The component that each occurrence record places, where its definition is
    // known, and the one that holds the occurrence.
    let placed = sources
        .occurrences
        .iter()
        .filter_map(|carrier| {
            let stream = native_stream(&carrier.id)?;
            let component = sources
                .components
                .get(stream)
                .and_then(|components| components.roots.get(&carrier.component_record_index))
                .map(|definition| definition.root_entity);
            Some((
                (stream, u64::from(carrier.record_index)),
                (component, carrier.owner_entity),
            ))
        })
        .collect::<BTreeMap<_, _>>();
    let instantiated = local
        .iter()
        .filter_map(|occurrence| {
            let native_ref = occurrence.native_ref.as_ref()?;
            let carrier = by_id.get(cadmpeg_ir::ids::Identity::as_str(native_ref))?;
            let stream = native_stream(&carrier.id)?;
            let (component, _) = placed.get(&(stream, u64::from(carrier.record_index)))?;
            Some((stream, (*component)?))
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
        if !at_root && !(unique && instantiated.contains(&(stream, owner.target))) {
            continue;
        }
        if let Some(pose) = &mut reference.current_pose {
            pose.superseded =
                !at_root && crate::xref::own_path_chain_is_placement(&pose.frame_bytes);
        }
        for pose in &mut reference.owned_poses {
            let mut holder = Some(owner.target);
            let mut known = true;
            for record in &pose.owner_record_indices {
                holder = match placed.get(&(stream, *record)) {
                    None | Some((None, _)) => {
                        known = false;
                        None
                    }
                    Some((component, above)) if *component == holder => Some(*above),
                    Some(_) => None,
                };
            }
            let complete = crate::xref::owned_path_states_chain(&pose.frame_bytes);
            pose.superseded =
                known && holder.is_none_or(|holder| complete && holder != root.root_entity);
        }
    }
}
