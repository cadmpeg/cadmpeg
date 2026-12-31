// SPDX-License-Identifier: Apache-2.0
//! The `superseded` mark of the component-path poses of external occurrences and
//! of the occurrences several placements inside them.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound::Excluded;

use cadmpeg_core::CodecError;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::report::loss::LossNote;

use crate::design::components::paths::{carriers_by_record, follow_chain, passes_sourced_frame};
use crate::design::components::LocalComponentSources;
use crate::loss::F3dLossCode;
use crate::xref::operation_pose::LastOperations;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::entity_header::DesignFeatureTimeline;
use cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrence;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::xref::XrefReference;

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
    let instances = super::OwnerInstances::new(sources, local);
    for reference in references {
        let Some(source) = &reference.placement_source else {
            continue;
        };
        let stream = source.stream.as_str();
        let (Some(owner), Some(components)) = (&source.owner, sources.components.get(stream))
        else {
            continue;
        };
        let Some(root) = components.stated_root() else {
            continue;
        };
        let at_root = match instances.place(stream, owner.target) {
            super::OwnerPlace::Root => true,
            super::OwnerPlace::Instances { assumed: false, .. } => false,
            _ => continue,
        };
        if let Some(pose) = &mut reference.current_pose {
            pose.superseded =
                !at_root && crate::xref::own_path_chain_is_placement(&pose.frame_bytes);
        }
        for pose in &mut reference.owned_poses {
            let container =
                crate::xref::owned_path_states_chain(&pose.frame_bytes).then_some(root.root_entity);
            let owners = pose.owner_record_indices.iter().rev().copied();
            pose.superseded = follow_chain(owners, container, (stream, components), &carriers)
                .is_some_and(|(holder, contained)| !contained || holder != owner.target);
            if pose.superseded
                && passes_sourced_frame(&pose.owner_record_indices, stream, &carriers)
            {
                pose.superseded = false;
                losses.push(F3dLossCode::LocalOccurrenceCarrierAssumed.note(format!(
                    "component-path carrier {} of external occurrence carrier {} in {stream} is assumed to be current; its occurrence chain passes a fixed local component-occurrence frame with a source reference and is the present chain of no instance",
                    pose.carrier_record_index, source.carrier_record_index
                )));
            }
        }
    }
}

/// The records of the timeline steps of each Design stream, by native scope.
#[derive(Debug, Default)]
pub(crate) struct TimelineSteps(BTreeMap<String, BTreeSet<u64>>);

impl TimelineSteps {
    /// The timeline names its items at every decode depth. The scopes add the
    /// steps of a stream whose timeline does not decode.
    pub(crate) fn new(
        timelines: &[DesignFeatureTimeline],
        scopes: &[DesignParameterScope],
    ) -> Self {
        let mut steps = BTreeMap::<String, BTreeSet<u64>>::new();
        for timeline in timelines {
            if let Some(stream) = native_stream(timeline.id()) {
                let items = timeline.frame().items().iter().map(|item| item.value);
                steps.entry(stream.to_owned()).or_default().extend(items);
            }
        }
        for scope in scopes {
            if let Some(stream) = native_stream(&scope.id) {
                let step = u64::from(scope.record_index);
                steps.entry(stream.to_owned()).or_default().insert(step);
            }
        }
        Self(steps)
    }

    /// Whether a step of `stream` lies strictly between two records.
    fn between(&self, stream: &str, first: u64, last: u64) -> bool {
        first < last
            && self.0.get(stream).is_some_and(|steps| {
                steps
                    .range((Excluded(first), Excluded(last)))
                    .next()
                    .is_some()
            })
    }
}

/// Reads the last operation of each external occurrence with component paths
/// that go several placements inside it, and marks the poses that it supersedes.
pub(crate) fn mark_nested_paths(
    scan: &crate::container::ContainerScan<'_>,
    references: &mut [XrefReference],
    timelines: &[DesignFeatureTimeline],
    scopes: &[DesignParameterScope],
) -> Result<(), CodecError> {
    if !references.iter().any(|reference| {
        reference.current_pose.is_some() && !reference.nested_contained_poses.is_empty()
    }) {
        return Ok(());
    }
    let operations = LastOperations::read(scan)?;
    state_last_operations(
        references,
        &operations,
        &TimelineSteps::new(timelines, scopes),
    );
    Ok(())
}

pub(crate) fn state_last_operations(
    references: &mut [XrefReference],
    operations: &LastOperations,
    steps: &TimelineSteps,
) {
    for reference in references
        .iter_mut()
        .filter(|reference| !reference.nested_contained_poses.is_empty())
    {
        let (Some(source), Some(current)) =
            (&reference.placement_source, &mut reference.current_pose)
        else {
            continue;
        };
        current.last_operation_record_index =
            operations.of(&source.stream, source.carrier_record_index);
        let stream = source.stream.as_str();
        let marks = reference
            .nested_contained_poses
            .iter()
            .map(|pose| {
                reference
                    .superseding_operation(pose)
                    .is_some_and(|operation| {
                        !steps.between(stream, operation, pose.carrier_record_index)
                    })
            })
            .collect::<Vec<_>>();
        for (pose, superseded) in reference.nested_contained_poses.iter_mut().zip(marks) {
            pose.superseded = superseded;
        }
    }
}

/// The components that the root component of each Design stream reaches only
/// through a fixed frame with a source reference, by stream and root entity. A
/// component that it does not reach at all is not one of them.
pub(super) fn placed_only_by_sourced_frames<'a>(
    sources: &LocalComponentSources<'a>,
) -> BTreeSet<(&'a str, u64)> {
    if !sources
        .occurrences
        .iter()
        .any(DesignComponentOccurrence::has_fixed_source_record)
    {
        return BTreeSet::new();
    }
    let others = reached_from_root(sources, |carrier| !carrier.has_fixed_source_record());
    let mut reached = reached_from_root(sources, |_| true);
    reached.retain(|entity| !others.contains(entity));
    reached
}

/// The components that the root component of each Design stream reaches through
/// the occurrences that `follows` admits.
fn reached_from_root<'a>(
    sources: &LocalComponentSources<'a>,
    follows: impl Fn(&DesignComponentOccurrence) -> bool,
) -> BTreeSet<(&'a str, u64)> {
    let mut links = BTreeMap::<(&str, u64), Vec<u64>>::new();
    for carrier in sources
        .occurrences
        .iter()
        .filter(|carrier| follows(carrier))
    {
        let Some(stream) = native_stream(&carrier.id) else {
            continue;
        };
        let target = sources
            .components
            .get(stream)
            .and_then(|components| components.roots.get(&carrier.component_record_index));
        if let Some(target) = target {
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
            let root = components.stated_root()?;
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
