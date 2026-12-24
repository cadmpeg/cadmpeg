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

use cadmpeg_ir::design::container::{Folder, Remapped};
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
    let mut picked_edges = HashSet::new();
    for (picked, feature) in picks {
        let (Some(&source), Some(&consumer)) = (index.get(picked), index.get(feature)) else {
            continue;
        };
        if source != consumer {
            picked_edges.insert((source, consumer));
        }
    }
    let edges = marked_edges.union(&picked_edges).copied().collect();
    let order = sorted(&edges, &serialized).or_else(|| {
        let preferred = sorted(&marked_edges, &serialized)?;
        let mut priority = vec![0; preferred.len()];
        for (rank, index) in preferred.into_iter().enumerate() {
            priority[index] = rank;
        }
        sorted(&picked_edges, &priority)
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

/// `folders` after the members that do not stay leave their timeline, and the
/// names of the folders that lose every member. `stays` states for each member
/// in timeline order whether it stays.
pub(super) fn keep_folders<'a>(
    folders: impl IntoIterator<Item = &'a Folder>,
    stays: impl IntoIterator<Item = bool>,
) -> (Vec<Folder>, Vec<String>) {
    let mut next = 0_u32;
    let positions = stays
        .into_iter()
        .map(|stays| {
            stays.then(|| {
                let position = next;
                next += 1;
                position
            })
        })
        .collect::<Vec<_>>();
    let mut kept = Vec::new();
    let mut emptied = Vec::new();
    for folder in folders {
        match folder.remap(|index| *positions.get(usize::try_from(index).ok()?)?) {
            Remapped::Run(folder) => kept.push(folder),
            Remapped::Split | Remapped::Empty => {
                emptied.push(folder.name.clone().unwrap_or_default());
            }
        }
    }
    (kept, emptied)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_keeps_the_members_that_stay_and_is_named_when_none_does() {
        let folder = |name: &str, first, last| Folder {
            name: Some(name.to_owned()),
            first,
            last,
        };
        let folders = [
            folder("part", 1, 3),
            folder("gone", 2, 2),
            folder("later", 4, 4),
        ];
        let (kept, emptied) = keep_folders(&folders, [true, true, false, true, true]);
        assert_eq!(kept, [folder("part", 1, 2), folder("later", 3, 3)]);
        assert_eq!(emptied, ["gone"]);
    }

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
