// SPDX-License-Identifier: Apache-2.0
//! The timeline's members in regeneration order.
//!
//! The tree walk lists members in Keywords serialization order, with nested
//! nodes before their parent. The active partition's persistent marks order
//! its recorded features, and compatible alternate orders supplement them.
//! A member follows the members that its stated picks name, with
//! serialization order breaking ties. A folder stays over the run its
//! members form in that order; a folder whose members no longer form one run
//! is dropped.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::graph::{dependency_order, keyed_cycles};
use cadmpeg_ir::design::container::Remapped;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::report::loss::LossNote;

use super::tree::Timeline;
use crate::loss::SldprtLossCode;

pub(super) fn regeneration_order<'a>(
    timeline: &mut Timeline,
    picks: &[(FeatureId, FeatureId)],
    orders: impl IntoIterator<Item = &'a [FeatureId]>,
) -> Option<LossNote> {
    let order = order(timeline, picks, orders)?;
    let mut position: Vec<usize> = order.iter().map(|_| 0).collect();
    for (at, &index) in order.iter().enumerate() {
        position[index] = at;
    }
    let mut slots = std::mem::take(&mut timeline.features)
        .into_iter()
        .map(Some)
        .collect::<Vec<_>>();
    timeline.features = order
        .iter()
        .filter_map(|&index| slots[index].take())
        .collect();
    let mut dropped = Vec::new();
    for folder in std::mem::take(&mut timeline.folders) {
        let new_index = |index| u32::try_from(*position.get(usize::try_from(index).ok()?)?).ok();
        match folder.remap(new_index) {
            Remapped::Run(folder) => timeline.folders.push(folder),
            Remapped::Split | Remapped::Empty => dropped.push(folder.name.unwrap_or_default()),
        }
    }
    (!dropped.is_empty()).then(|| {
        SldprtLossCode::DesignFolderDropped.note(format!(
            "{} feature folders hold members that regeneration order does not keep together: {}",
            dropped.len(),
            dropped.join(", ")
        ))
    })
}

/// The members of `timeline` in regeneration order, `None` where that is the
/// present order. Picks that form a cycle move no member of it.
fn order<'a>(
    timeline: &Timeline,
    picks: &[(FeatureId, FeatureId)],
    orders: impl IntoIterator<Item = &'a [FeatureId]>,
) -> Option<Vec<usize>> {
    let index = timeline
        .features
        .iter()
        .enumerate()
        .map(|(at, feature)| (&feature.id, at))
        .collect::<HashMap<_, _>>();
    let serialized = (0..timeline.features.len()).collect::<Vec<_>>();
    let mut marked_edges = HashSet::new();
    for marked in orders {
        let marks = marked
            .iter()
            .filter_map(|id| index.get(id).copied())
            .collect::<Vec<_>>();
        let first = marked_edges.is_empty();
        let added = marks
            .windows(2)
            .map(|pair| (pair[0], pair[1]))
            .filter(|&edge| marked_edges.insert(edge))
            .collect::<Vec<_>>();
        if !first && !added.is_empty() && sorted(&marked_edges, &serialized).is_none() {
            for edge in added {
                marked_edges.remove(&edge);
            }
        }
    }
    let mut picked_edges = HashSet::new();
    for (picked, feature) in picks {
        let (Some(&source), Some(&consumer)) = (index.get(picked), index.get(feature)) else {
            continue;
        };
        if source != consumer {
            picked_edges.insert((source, consumer));
        }
    }
    // A sketch whose stored entities refer to the feature made from it still stands before that
    // feature.
    let of_user = |&(source, consumer): &(usize, usize)| {
        is_sketch(&timeline.features[consumer])
            && !is_sketch(&timeline.features[source])
            && picked_edges.contains(&(consumer, source))
    };
    let of_user = picked_edges.iter().copied().filter(of_user);
    for edge in of_user.collect::<Vec<_>>() {
        picked_edges.remove(&edge);
    }
    let order = sorted(marked_edges.union(&picked_edges), &serialized).or_else(|| {
        let preferred = sorted(&marked_edges, &serialized)?;
        let mut priority: Vec<usize> = preferred.iter().map(|_| 0).collect();
        for (rank, index) in preferred.into_iter().enumerate() {
            priority[index] = rank;
        }
        sorted(&picked_edges, &priority).or_else(|| sorted(&acyclic(picked_edges), &serialized))
    })?;
    let moved = order.iter().enumerate().any(|(at, &index)| at != index);
    moved.then_some(order)
}

fn is_sketch(feature: &Feature) -> bool {
    match &feature.definition.operation {
        FeatureOperation::Sketch(_) => true,
        FeatureOperation::Unresolved { family, .. } => matches!(
            family,
            OperationFamily::Sketch | OperationFamily::SpatialSketch
        ),
        _ => false,
    }
}

/// `edges` without those that close a cycle: an edge between two members of
/// one cycle stays only where its source is serialized before its consumer.
fn acyclic(mut edges: HashSet<(usize, usize)>) -> HashSet<(usize, usize)> {
    let mut consumers = BTreeMap::<usize, Vec<usize>>::new();
    for &(source, consumer) in &edges {
        consumers.entry(source).or_default().push(consumer);
    }
    let set_of = keyed_cycles(consumers)
        .sets
        .into_iter()
        .enumerate()
        .flat_map(|(set, members)| members.into_iter().map(move |member| (member, set)))
        .collect::<HashMap<_, _>>();
    edges.retain(|(source, consumer)| {
        source < consumer
            || set_of
                .get(source)
                .is_none_or(|set| set_of.get(consumer) != Some(set))
    });
    edges
}

fn sorted<'a>(
    edges: impl IntoIterator<Item = &'a (usize, usize)>,
    priority: &[usize],
) -> Option<Vec<usize>> {
    let mut sources: Vec<Vec<usize>> = priority.iter().map(|_| Vec::new()).collect();
    for &(source, consumer) in edges {
        sources[consumer].push(source);
    }
    let order = dependency_order(
        priority.len(),
        |at| sources[at].iter().copied(),
        |at| priority[at],
    );
    (order.len() == priority.len()).then_some(order)
}
#[cfg(test)]
mod tests {
    use super::{acyclic, sorted};
    use std::collections::HashSet;

    #[test]
    fn a_cycle_of_picks_leaves_the_other_picks_in_force() {
        // 1 and 2 pick each other; 0 picks 3 and 4 picks 2.
        let edges = HashSet::from([(1, 2), (2, 1), (3, 0), (2, 4)]);
        let kept = acyclic(edges);
        assert_eq!(kept, HashSet::from([(1, 2), (3, 0), (2, 4)]));
        assert_eq!(sorted(&kept, &[0, 1, 2, 3, 4]), Some(vec![1, 2, 3, 0, 4]));
    }

    #[test]
    fn a_pick_that_joins_two_cycles_stays() {
        let kept = acyclic(HashSet::from([(0, 1), (1, 0), (2, 3), (3, 2), (2, 0)]));
        assert_eq!(kept, HashSet::from([(0, 1), (2, 3), (2, 0)]));
        assert_eq!(sorted(&kept, &[0, 1, 2, 3]), Some(vec![2, 0, 1, 3]));
    }
}
