// SPDX-License-Identifier: Apache-2.0
//! Incidence changes on a backwards walk of a partition. Keep both directions
//! while walking, then share just the sparse change history with readers.

use super::{Delta, StateNode};
use crate::records::node_type::{
    BLEND_SURF, BODY, BSPLINE_VERTICES, B_CURVE, B_SURFACE, CHART, CURVE_DATA, EDGE, FACE, FIN,
    INTERSECTION, INTERSECTION_DATA, KNOT_MULT, KNOT_SET, LIMIT, LOOP, NURBS_CURVE, NURBS_SURF,
    OFFSET_SURF, POINT, REGION, SHELL, SPUN_SURF, SP_CURVE, SURFACE_DATA, SWEPT_SURF,
    TRIMMED_CURVE, VERTEX,
};
use crate::records::PrimaryRecords;
use cadmpeg_ir::index::FastBuildHasher;
use std::collections::{HashMap, HashSet};

type Index<T> = HashMap<u32, T, FastBuildHasher>;
type Set = HashSet<u32, FastBuildHasher>;

#[derive(Default)]
struct XmtDependencyTracker {
    forward: Index<(u16, Vec<u32>)>,
    reverse: Index<Vec<u32>>,
}

impl XmtDependencyTracker {
    fn insert(&mut self, xmt: u32, kind: u16, mut targets: Vec<u32>) {
        targets.retain(|&target| target > 1);
        for &target in &targets {
            let users = self.reverse.entry(target).or_default();
            if !users.contains(&xmt) {
                users.push(xmt);
            }
        }
        self.forward.insert(xmt, (kind, targets));
    }

    fn remove(&mut self, xmt: u32) {
        let Some((_, targets)) = self.forward.remove(&xmt) else {
            return;
        };
        for target in targets {
            if let Some(users) = self.reverse.get_mut(&target) {
                if let Some(pos) = users.iter().position(|&user| user == xmt) {
                    users.swap_remove(pos);
                }
                if users.is_empty() {
                    self.reverse.remove(&target);
                }
            }
        }
    }

    /// The generations of a face and its supports include the boundary and
    /// control data they consume. Exclude list links between peer faces and
    /// body ownership links. Projected inputs are checked separately.
    fn affected(
        &self,
        delta: &Delta<'_>,
        dirty: &mut Set,
        visited: &mut Set,
        pending: &mut Vec<u32>,
    ) {
        pending.clear();
        pending.extend(delta.touched_xmt());
        visited.clear();
        while let Some(xmt) = pending.pop() {
            if !visited.insert(xmt) {
                continue;
            }
            dirty.insert(xmt);
            let Some(&(kind, ref targets)) = self.forward.get(&xmt) else {
                continue;
            };
            let mut follow = |next: u32, downward: bool| {
                let Some(&(other, _)) = self.forward.get(&next) else {
                    return;
                };
                let needed = match (kind, other) {
                    (BODY | REGION | SHELL, _) | (_, BODY | REGION | SHELL) => false,
                    (FACE, BLEND_SURF) | (LOOP, FIN) | (FIN, SP_CURVE) => true,
                    _ if downward => false,
                    (POINT, VERTEX)
                    | (VERTEX, EDGE | FIN)
                    | (EDGE, FIN)
                    | (FIN, LOOP)
                    | (LOOP, FACE) => true,
                    (KNOT_MULT | KNOT_SET | BSPLINE_VERTICES, NURBS_CURVE | NURBS_SURF)
                    | (NURBS_SURF | SURFACE_DATA, B_SURFACE)
                    | (NURBS_CURVE | CURVE_DATA, B_CURVE)
                    | (INTERSECTION_DATA | CHART | LIMIT, INTERSECTION) => true,
                    (FACE | LOOP | FIN | EDGE | VERTEX, _) => false,
                    (
                        _,
                        FACE | EDGE | FIN | SP_CURVE | TRIMMED_CURVE | INTERSECTION | BLEND_SURF
                        | OFFSET_SURF | SWEPT_SURF | SPUN_SURF,
                    ) => true,
                    _ => false,
                };
                if needed && !visited.contains(&next) {
                    pending.push(next);
                }
            };
            for &target in targets {
                follow(target, true);
            }
            if let Some(users) = self.reverse.get(&xmt) {
                for &user in users {
                    follow(user, false);
                }
            }
        }
    }
}

/// A mark can affect an owner through an old pointer as well as a new one.
/// On an opaque image or a dense change history, decline cross-mark solves.
pub(crate) fn generations(
    primary: &PrimaryRecords<'_>,
    deltas: &[Delta<'_>],
) -> Option<Index<Vec<usize>>> {
    let mut graph = XmtDependencyTracker::default();
    for node in primary.nodes() {
        graph.insert(
            node.index(),
            node.kind(),
            StateNode::Partition(node).pointer_targets()?,
        );
    }
    let mut changes = Index::<Vec<usize>>::default();
    let mut remaining = primary.records().len().checked_mul(16)?;
    let mut dirty = Set::default();
    let mut visited = Set::default();
    let mut pending = Vec::new();
    for (step, delta) in deltas.iter().enumerate() {
        dirty.clear();
        graph.affected(delta, &mut dirty, &mut visited, &mut pending);
        for xmt in delta.touched_xmt() {
            graph.remove(xmt);
            remaining = remaining.checked_add(16)?;
        }
        for image in delta.content.older.iter().chain(&delta.content.restored) {
            graph.insert(image.index(), image.kind(), image.pointer_targets()?);
        }
        graph.affected(delta, &mut dirty, &mut visited, &mut pending);
        remaining = remaining.checked_sub(dirty.len())?;
        for &xmt in &dirty {
            changes.entry(xmt).or_default().push(step);
        }
    }
    Some(changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacing_a_pointer_unlinks_only_the_old_incidence() {
        let mut graph = XmtDependencyTracker::default();
        graph.insert(4, FIN, vec![1, 5, 5, 6]);
        graph.insert(7, FIN, vec![6]);
        graph.remove(4);
        graph.insert(4, FIN, vec![8]);
        assert!(!graph.reverse.contains_key(&1));
        assert!(!graph.reverse.contains_key(&5));
        assert_eq!(graph.reverse[&6], [7]);
        assert!(graph.reverse[&8].contains(&4));
    }
}
