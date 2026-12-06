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

use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_ir::design::container::Folder;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::report::loss::LossNote;

use super::tree::Timeline;
use crate::loss::SldprtLossCode;

/// Apply the active partition's regeneration order and `picks`, each a
/// picked feature with the feature that picks it. Returns the note of the
/// folders that no longer form a run.
pub(super) fn regeneration_order<'a>(
    timeline: &mut Timeline,
    picks: &[(FeatureId, FeatureId)],
    orders: impl IntoIterator<Item = &'a [FeatureId]>,
) -> Option<LossNote> {
    let order = order(timeline, picks, orders)?;
    let mut position = vec![0; order.len()];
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
        match run(&folder, &position) {
            Some((first, last)) => {
                timeline.folders.push(Folder {
                    first,
                    last,
                    ..folder
                });
            }
            None => dropped.push(folder.name.unwrap_or_default()),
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

/// The member indices in regeneration order, or `None` where that is the
/// present order or the picks form a cycle.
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
    let mut edges = marked_edges.clone();
    for (picked, feature) in picks {
        let (Some(&source), Some(&consumer)) = (index.get(picked), index.get(feature)) else {
            continue;
        };
        if source != consumer {
            edges.insert((source, consumer));
        }
    }
    let order = sorted(&edges, &serialized).or_else(|| {
        if marked_edges.is_empty() {
            return None;
        }
        let picked = edges.difference(&marked_edges).copied().collect();
        let preferred = sorted(&picked, &serialized).unwrap_or_else(|| serialized.clone());
        let mut priority = vec![0; preferred.len()];
        for (rank, index) in preferred.into_iter().enumerate() {
            priority[index] = rank;
        }
        sorted(&marked_edges, &priority)
    })?;
    let moved = order.iter().enumerate().any(|(at, &index)| at != index);
    moved.then_some(order)
}

fn sorted(edges: &HashSet<(usize, usize)>, priority: &[usize]) -> Option<Vec<usize>> {
    let mut outgoing = vec![Vec::new(); priority.len()];
    let mut indegree = vec![0usize; priority.len()];
    for &(source, consumer) in edges {
        outgoing[source].push(consumer);
        indegree[consumer] += 1;
    }
    let mut ready = (0..priority.len())
        .filter(|&at| indegree[at] == 0)
        .map(|at| (priority[at], at))
        .collect::<BTreeSet<_>>();
    let mut order = Vec::with_capacity(priority.len());
    while let Some((_, at)) = ready.pop_first() {
        order.push(at);
        for &consumer in &outgoing[at] {
            indegree[consumer] -= 1;
            if indegree[consumer] == 0 {
                ready.insert((priority[consumer], consumer));
            }
        }
    }
    (order.len() == priority.len()).then_some(order)
}

/// The run that the members of `folder` form after the reorder, if they form
/// one.
fn run(folder: &Folder, position: &[usize]) -> Option<(u32, u32)> {
    let first = usize::try_from(folder.first).ok()?;
    let last = usize::try_from(folder.last).ok()?;
    let moved = position.get(first..=last)?;
    let low = *moved.iter().min()?;
    let high = *moved.iter().max()?;
    if high - low != last - first {
        return None;
    }
    Some((u32::try_from(low).ok()?, u32::try_from(high).ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dependency_on_a_later_feature_moves_that_feature_before_its_consumer() {
        let edges = HashSet::from([(2, 0)]);
        let ordered = sorted(&edges, &[0, 1, 2]).unwrap();
        let mut position = [0; 3];
        for (ordinal, index) in ordered.into_iter().enumerate() {
            position[index] = ordinal;
        }
        assert!(position[2] < position[0]);
        for (source, consumer) in edges {
            assert!(position[source] < position[consumer]);
        }
    }
}
