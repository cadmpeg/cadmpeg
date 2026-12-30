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
    /// The joints that connect two components that the tree connects already.
    pub closing: Vec<&'ir Feature>,
}

#[derive(Clone, Copy)]
struct Edge<'ir> {
    feature: &'ir Feature,
    joint: &'ir Joint,
    moves: bool,
    sides: [Option<&'ir OccurrenceId>; 2],
}

/// The motion joint of a feature that applies, or `None` for another feature
/// and for a motion whose meaning is not established.
#[must_use]
pub fn applied_motion(feature: &Feature) -> Option<(&Joint, &JointMotion)> {
    if feature.unstated.is_some() || feature.suppressed == Some(Dimension::Literal(true)) {
        return None;
    }
    let FeatureOperation::Joint(joint) = &feature.definition.operation else {
        return None;
    };
    match &joint.kind {
        JointKind::Motion { motion, .. } if !matches!(motion, JointMotion::Native(_)) => {
            Some((joint, motion))
        }
        _ => None,
    }
}

/// The components that the frames of a joint move with: the last occurrence of
/// each path, and `None` for the world. `None` overall where a connector states
/// no component.
fn sides(joint: &Joint) -> Option<[Option<&OccurrenceId>; 2]> {
    let mut sides = [None; 2];
    for (side, connector) in sides.iter_mut().zip(&joint.connectors) {
        if let (Some(path), _) = connector.component_frame()? {
            *side = Some(path.last_occurrence_id()?);
        }
    }
    Some(sides)
}

/// The trees of the motion joints of `ir`: first those that a joint holds to
/// the world, then the free ones. A rigid joint is in a tree in preference to
/// a joint that moves, so that a joint that closes a loop is a rigid one only
/// where rigid joints alone close it. A free tree starts at the root of a
/// stated articulation, else at a component that is the second of no joint,
/// so that a source that names the parent first keeps its order. A component
/// that no motion joint names is in no tree.
#[must_use]
pub fn joint_trees(ir: &CadIr) -> Vec<JointTree<'_>> {
    let mut forest = Forest::new(ir);
    forest.grow(None);
    let stated =
        ir.model
            .articulations
            .iter()
            .filter_map(|articulation| match &articulation.root.entity {
                PhysicsTarget::Occurrence { occurrence } => Some(occurrence),
                PhysicsTarget::Body { .. } | PhysicsTarget::Definition { .. } => None,
            });
    let placed = ir.model.occurrences.iter().map(|occurrence| &occurrence.id);
    let seconds: BTreeSet<_> = forest.edges.iter().map(|edge| edge.sides[1]).collect();
    let firsts = placed
        .clone()
        .filter(|component| !seconds.contains(&Some(*component)));
    for base in stated.chain(firsts).chain(placed) {
        if forest.at.contains_key(&Some(base)) && !forest.tree_of.contains_key(base) {
            forest.plant(base);
            forest.grow(Some(base));
        }
    }
    forest.trees
}

struct Forest<'ir> {
    edges: Vec<Edge<'ir>>,
    /// The indices of the joints on each component, and on the world.
    at: BTreeMap<Option<&'ir OccurrenceId>, Vec<usize>>,
    tree_of: BTreeMap<&'ir OccurrenceId, usize>,
    used: BTreeSet<usize>,
    trees: Vec<JointTree<'ir>>,
}

impl<'ir> Forest<'ir> {
    fn new(ir: &'ir CadIr) -> Self {
        let mut edges: Vec<Edge<'ir>> = ir.design.features.iter().filter_map(Edge::of).collect();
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
        }
    }

    /// Starts a tree at `base`.
    fn plant(&mut self, base: &'ir OccurrenceId) -> usize {
        self.trees.push(JointTree {
            base,
            joints: Vec::new(),
            closing: Vec::new(),
        });
        let tree = self.trees.len() - 1;
        self.tree_of.insert(base, tree);
        tree
    }

    /// Takes each joint that `start` reaches, the rigid ones first and then
    /// the nearest one.
    fn grow(&mut self, start: Option<&'ir OccurrenceId>) {
        let mut pending = BTreeSet::new();
        self.reach(&mut pending, start, 0);
        while let Some((_, depth, index, from)) = pending.pop_first() {
            if !self.used.insert(index) {
                continue;
            }
            let edge = self.edges[index];
            let [first, second] = edge.sides;
            let other = if first == from { second } else { first };
            let child = other.filter(|other| !self.tree_of.contains_key(other));
            if let Some(child) = child {
                let tree = match from {
                    Some(parent) => self.tree_of[parent],
                    None => self.plant(child),
                };
                self.tree_of.insert(child, tree);
                self.trees[tree].joints.push(edge.hold(child));
                self.reach(&mut pending, Some(child), depth + 1);
            } else if let Some(tree) = from.or(other).map(|component| self.tree_of[component]) {
                self.trees[tree].closing.push(edge.feature);
            }
        }
    }

    fn reach(&self, pending: &mut Pending<'ir>, from: Option<&'ir OccurrenceId>, depth: usize) {
        let joints = self.at.get(&from).into_iter().flatten();
        pending.extend(joints.map(|&index| (self.edges[index].moves, depth, index, from)));
    }
}

/// Joints to take, in order: whether the joint moves, its distance from the
/// start, its index, and the component that reaches it.
type Pending<'ir> = BTreeSet<(bool, usize, usize, Option<&'ir OccurrenceId>)>;

impl<'ir> Edge<'ir> {
    fn of(feature: &'ir Feature) -> Option<Self> {
        let (joint, motion) = applied_motion(feature)?;
        let sides = sides(joint)?;
        (sides[0] != sides[1]).then_some(Self {
            feature,
            joint,
            moves: *motion != JointMotion::Rigid,
            sides,
        })
    }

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
