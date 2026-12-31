// SPDX-License-Identifier: Apache-2.0
//! The motion joints of a document as trees of the components they connect.
//!
//! A robot format that holds bodies in a tree, and a solver that solves the
//! joints of a tree as one system, need one joint that holds each component
//! and the joints that close a loop apart from the others.

use std::collections::{BTreeMap, BTreeSet};

use crate::design::dimension::Dimension;
use crate::design::feature::{Feature, FeatureOperation};
use crate::design::ops::shared::{Joint, JointKind, JointMotion};
use crate::document::CadIr;
use crate::ids::OccurrenceId;
use crate::physics::PhysicsTarget;
use crate::queries::joint_sides::JointSides;

/// A joint that holds one component of a tree to another, or to the world.
#[derive(Debug, Clone, Copy)]
pub struct TreeJoint<'ir> {
    /// The design feature of the joint.
    pub feature: &'ir Feature,
    /// The joint.
    pub joint: &'ir Joint,
    /// The component nearer to the root; `None` is the world.
    pub parent: Option<&'ir OccurrenceId>,
    /// The component that the joint holds.
    pub child: &'ir OccurrenceId,
    /// The index of the connector on `child`.
    pub child_side: usize,
}

/// Components that joints connect, each held by one joint but the base.
#[derive(Debug, Clone)]
pub struct JointTree<'ir> {
    /// The component that no other component holds. The first of `joints`
    /// holds it to the world, or it is free.
    pub base: &'ir OccurrenceId,
    /// The joints of the tree. The joint that holds a component comes before
    /// each joint that the component holds.
    pub joints: Vec<TreeJoint<'ir>>,
    /// The joints on a component of the tree that are not in it: each
    /// connects two components that joints hold already, or is one that a
    /// tree of its kind does not take.
    pub closing: Vec<&'ir Feature>,
}

#[derive(Clone, Copy)]
struct Edge<'ir> {
    feature: &'ir Feature,
    joint: &'ir Joint,
    /// The place of the joint in the order in which a tree takes joints.
    /// `None` for one that no tree takes.
    order: Option<u8>,
    /// Whether a tree can take the joint from its second component.
    reverses: bool,
    sides: [Option<&'ir OccurrenceId>; 2],
}

/// The motion joint of a feature that applies, or `None` for another feature.
#[must_use]
pub fn applied_motion(feature: &Feature) -> Option<(&Joint, &JointMotion)> {
    if feature.unstated.is_some() || feature.suppressed == Some(Dimension::Literal(true)) {
        return None;
    }
    let FeatureOperation::Joint(joint) = &feature.definition.operation else {
        return None;
    };
    match &joint.kind {
        JointKind::Motion { motion, .. } => Some((joint, motion)),
        _ => None,
    }
}

/// The order of a joint that the source keeps out of an articulation. A rigid
/// joint is one before a joint that moves.
const OUTSIDE: u8 = 2;

/// The trees of the motion joints of `ir` as articulations: first those that a
/// joint holds to the world, then the free ones. One joint holds a tree to the
/// world, a rigid one where there is one, and each other joint of its
/// components to the world closes a loop. A rigid joint between components is
/// in a tree in preference to a joint that moves. A free tree starts at the
/// root of a stated articulation, else at a component that is the second of no
/// joint, so that a source that names the parent first keeps its order. A
/// component that no motion joint names is in no tree. [`JointSides`] gives the
/// component that each side of a joint is on.
///
/// An articulation does not take a joint that the source keeps outside, and it
/// does not take a joint from its second component where the first alone can
/// hold the motion ([`Joint::reverses`]).
#[must_use]
pub fn joint_trees(ir: &CadIr) -> Vec<JointTree<'_>> {
    Forest::new(ir, |_, joint, moves| {
        let taken = joint.outside_articulation != Some(true);
        (taken.then_some(moves), joint.reverses())
    })
    .grown(ir)
}

/// The trees of the joints of `ir` that `reads` accepts, for a model that can
/// hold a component by each side of a joint. The order is that of
/// [`joint_trees`], and a joint that the source keeps out of an articulation is
/// in a tree where no other joint holds a component. Each accepted joint that
/// is in no tree thus closes a loop.
#[must_use]
pub fn link_trees<'ir>(
    ir: &'ir CadIr,
    reads: impl Fn(&'ir Feature) -> bool,
) -> Vec<JointTree<'ir>> {
    Forest::new(ir, |feature, joint, moves| {
        let outside = joint.outside_articulation == Some(true);
        let order = if outside { OUTSIDE | moves } else { moves };
        (reads(feature).then_some(order), true)
    })
    .grown(ir)
}

struct Forest<'ir> {
    edges: Vec<Edge<'ir>>,
    /// The indices of the joints on each component, and on the world.
    at: BTreeMap<Option<&'ir OccurrenceId>, Vec<usize>>,
    tree_of: BTreeMap<&'ir OccurrenceId, usize>,
    used: BTreeSet<usize>,
    trees: Vec<JointTree<'ir>>,
    /// The first order that trees do not take yet.
    end: u8,
}

impl<'ir> Forest<'ir> {
    /// The joints of `ir` between two components. `takes` gives the order of a
    /// joint, from 1 where it moves and 0 where it is rigid, and whether a tree
    /// can take it from its second component.
    fn new(ir: &'ir CadIr, takes: impl Fn(&'ir Feature, &Joint, u8) -> (Option<u8>, bool)) -> Self {
        let sides = JointSides::new(ir);
        let features = ir.design.features.iter();
        let mut edges: Vec<Edge<'ir>> = features
            .filter_map(|feature| {
                let (joint, motion) = applied_motion(feature)?;
                let sides = sides.of(feature, joint)?.map(|side| side.component);
                let (order, reverses) =
                    takes(feature, joint, u8::from(*motion != JointMotion::Rigid));
                (sides[0] != sides[1]).then_some(Edge {
                    feature,
                    joint,
                    order,
                    reverses,
                    sides,
                })
            })
            .collect();
        edges.sort_by_key(|edge| &edge.feature.id);
        let mut at: BTreeMap<_, Vec<usize>> = BTreeMap::new();
        for (index, edge) in edges.iter().enumerate() {
            for side in edge.sides {
                at.entry(side).or_default().push(index);
            }
        }
        Self {
            edges,
            at,
            tree_of: BTreeMap::new(),
            used: BTreeSet::new(),
            trees: Vec::new(),
            end: OUTSIDE,
        }
    }

    /// Puts the joints in trees.
    fn grown(mut self, ir: &'ir CadIr) -> Vec<JointTree<'ir>> {
        self.ground();
        // A joint outside the articulations holds what no other joint does.
        self.end = u8::MAX;
        for tree in 0..self.trees.len() {
            self.grow(tree);
        }
        self.ground();
        let articulations = ir.model.articulations.iter();
        let stated = articulations.filter_map(|articulation| match &articulation.root.entity {
            PhysicsTarget::Occurrence { occurrence } => Some(occurrence),
            PhysicsTarget::Body { .. } | PhysicsTarget::Definition { .. } => None,
        });
        let placed = ir.model.occurrences.iter().map(|occurrence| &occurrence.id);
        let seconds: BTreeSet<_> = self.edges.iter().map(|edge| edge.sides[1]).collect();
        let firsts = placed
            .clone()
            .filter(|component| !seconds.contains(&Some(*component)));
        for base in stated.chain(firsts).chain(placed) {
            if self.at.contains_key(&Some(base)) && !self.tree_of.contains_key(base) {
                let tree = self.plant(base);
                self.grow(tree);
            }
        }
        self.close();
        self.trees
    }

    /// Starts a tree at each component that a joint can hold to the world.
    fn ground(&mut self) {
        let mut grounds = Pending::new();
        self.reach(&mut grounds, None, 0);
        for (_, _, index, _) in grounds {
            if let Some(base) = self.free_end(index, None) {
                let tree = self.plant(base);
                self.take(index, base);
                self.grow(tree);
            }
        }
    }

    /// Starts a tree at `base`.
    fn plant(&mut self, base: &'ir OccurrenceId) -> usize {
        let tree = self.trees.len();
        self.trees.push(JointTree {
            base,
            joints: Vec::new(),
            closing: Vec::new(),
        });
        self.tree_of.insert(base, tree);
        tree
    }

    /// Takes each joint that `tree` reaches between components, in their order
    /// and then the nearest one.
    fn grow(&mut self, tree: usize) {
        let mut pending = Pending::new();
        let JointTree { base, joints, .. } = &self.trees[tree];
        for from in [*base].into_iter().chain(joints.iter().map(|it| it.child)) {
            self.reach(&mut pending, Some(from), 0);
        }
        while let Some((_, depth, index, from)) = pending.pop_first() {
            if let Some(child) = self.free_end(index, from) {
                self.tree_of.insert(child, tree);
                self.take(index, child);
                self.reach(&mut pending, Some(child), depth + 1);
            }
        }
    }

    /// The component in no tree that the joint at `index` can hold to `from`.
    fn free_end(&self, index: usize, from: Option<&'ir OccurrenceId>) -> Option<&'ir OccurrenceId> {
        let edge = &self.edges[index];
        let from_first = edge.sides[0] == from;
        let child = edge.sides[usize::from(from_first)]?;
        let free = !self.tree_of.contains_key(child) && (from_first || edge.reverses);
        free.then_some(child)
    }

    /// Puts the joint at `index` in the tree of `child`, which it holds.
    fn take(&mut self, index: usize, child: &'ir OccurrenceId) {
        let held = self.edges[index].hold(child);
        self.trees[self.tree_of[child]].joints.push(held);
        self.used.insert(index);
    }

    /// Gives each joint that no tree took to the tree of its first component.
    fn close(&mut self) {
        for (index, edge) in self.edges.iter().enumerate() {
            let mut components = edge.sides.into_iter().flatten();
            let tree = components.find_map(|component| self.tree_of.get(component));
            if let (Some(tree), false) = (tree, self.used.contains(&index)) {
                self.trees[*tree].closing.push(edge.feature);
            }
        }
    }

    fn reach(&self, pending: &mut Pending<'ir>, from: Option<&'ir OccurrenceId>, depth: usize) {
        let joints = self.at.get(&from).into_iter().flatten();
        pending.extend(joints.filter_map(|&index| {
            let order = self.edges[index].order?;
            (order < self.end).then_some((order, depth, index, from))
        }));
    }
}

/// Joints to take: the order of the joint, its distance from the start, its
/// index, and the component that reaches it.
type Pending<'ir> = BTreeSet<(u8, usize, usize, Option<&'ir OccurrenceId>)>;

impl<'ir> Edge<'ir> {
    fn hold(&self, child: &'ir OccurrenceId) -> TreeJoint<'ir> {
        let child_side = usize::from(self.sides[1] == Some(child));
        TreeJoint {
            feature: self.feature,
            joint: self.joint,
            parent: self.sides[1 - child_side],
            child,
            child_side,
        }
    }
}

#[cfg(test)]
mod tests;
