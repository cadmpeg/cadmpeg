// SPDX-License-Identifier: Apache-2.0
//! The couplings of a document as joint coordinates that follow others.
//!
//! A robot format and a solver state a coupling on the joint that follows:
//! its coordinate is a rate times the coordinate of a leader, plus an offset.
//! A leader follows nothing, because a solver can refuse a chain. Joints that
//! couplings connect in a row thus all follow the first one.

use std::collections::{BTreeMap, BTreeSet};

use crate::design::dimension::Dimension;
use crate::design::feature::{Feature, FeatureOperation};
use crate::design::ops::shared::{Coupling, DriveAxis, Joint, JointKind, JointMotion};
use crate::design::selection::{OrderedSelection, PickTarget, Picks};
use crate::document::CadIr;
use crate::queries::joint_sides::JointSides;
use crate::queries::joint_trees::applied_motion;

/// One coordinate of a motion joint.
#[derive(Debug, Clone, Copy)]
pub struct Coordinate<'ir> {
    /// The design feature of the joint.
    pub feature: &'ir Feature,
    /// The joint.
    pub joint: &'ir Joint,
    /// The freedom that the coordinate measures.
    pub freedom: DriveAxis,
}

/// A coordinate that couplings hold at `rate` times that of `leader`, plus
/// `offset`, in radians or millimetres.
#[derive(Debug, Clone, Copy)]
pub struct Follower<'ir> {
    /// The coordinate that follows.
    pub follower: Coordinate<'ir>,
    /// The coordinate that it follows, which is no follower.
    pub leader: Coordinate<'ir>,
    /// The change of the follower per unit of the leader.
    pub rate: f64,
    /// The follower where the leader is zero.
    pub offset: f64,
    /// The coupling through which the follower is reached.
    pub coupling: &'ir Feature,
}

/// The couplings of a document that apply.
#[derive(Debug, Clone, Default)]
pub struct Followers<'ir> {
    /// Each coordinate that follows, once.
    pub followers: Vec<Follower<'ir>>,
    /// The couplings that no follower states: a cam, a coupling without a
    /// fixed rate or without two joints of the matching motion, and one
    /// between two coordinates that other couplings connect already.
    pub unstated: Vec<&'ir Feature>,
}

struct Relation<'ir> {
    coupling: &'ir Feature,
    ends: [Coordinate<'ir>; 2],
    rate: f64,
    offset: f64,
}

/// The coupling of a feature that applies, with the joints that it picks.
#[must_use]
pub fn applied_coupling(feature: &Feature) -> Option<(&Coupling, Option<&OrderedSelection>)> {
    if feature.unstated.is_some() || feature.suppressed == Some(Dimension::Literal(true)) {
        return None;
    }
    let FeatureOperation::Joint(joint) = &feature.definition.operation else {
        return None;
    };
    match &joint.kind {
        JointKind::Coupling { coupling, joints } => Some((coupling, joints.as_ref())),
        _ => None,
    }
}

/// The two joints that a coupling picks, in its order.
#[must_use]
pub fn coupled<'ir>(ir: &'ir CadIr, joints: &OrderedSelection) -> Option<[&'ir Feature; 2]> {
    let Picks::Named(picks) = &joints.picks else {
        return None;
    };
    let [first, second] = picks.as_slice() else {
        return None;
    };
    let joint = |target: &PickTarget| match target {
        PickTarget::Feature(id) => ir.design.features.iter().find(|feature| feature.id == *id),
        _ => None,
    };
    Some([joint(&first.target)?, joint(&second.target)?])
}

/// The followers of `ir`. A coupling that states no offset keeps the
/// coordinates that its joints have where the document places their
/// components.
#[must_use]
pub fn followers(ir: &CadIr) -> Followers<'_> {
    let mut found = Followers::default();
    let mut relations = Vec::new();
    let sides = std::cell::LazyCell::new(|| JointSides::new(ir));
    for feature in &ir.design.features {
        if let Some((coupling, joints)) = applied_coupling(feature) {
            match joints.and_then(|joints| relation(ir, &sides, feature, coupling, joints)) {
                Some(relation) => relations.push(relation),
                None => found.unstated.push(feature),
            }
        }
    }
    let mut at: BTreeMap<_, Vec<usize>> = BTreeMap::new();
    for (index, relation) in relations.iter().enumerate() {
        for end in &relation.ends {
            at.entry(key(end)).or_default().push(index);
        }
    }
    let mut placed = BTreeSet::new();
    let mut used = BTreeSet::new();
    // The coordinate that a motor turns leads.
    let ends = || relations.iter().flat_map(|relation| relation.ends);
    let driven = ends().filter(|end| drives(end));
    for leader in driven.chain(ends()) {
        if !placed.insert(key(&leader)) {
            continue;
        }
        let mut pending = vec![(leader, 1.0, 0.0)];
        while let Some((from, rate, offset)) = pending.pop() {
            for &index in &at[&key(&from)] {
                let relation = &relations[index];
                let backward = usize::from(key(&relation.ends[0]) != key(&from));
                let follower = relation.ends[1 - backward];
                if !used.insert(index) {
                    continue;
                }
                // follower = own.0 · from + own.1
                let own = if backward == 0 {
                    (relation.rate, relation.offset)
                } else {
                    (1.0 / relation.rate, -relation.offset / relation.rate)
                };
                let (rate, offset) = (own.0 * rate, own.0 * offset + own.1);
                let states = rate.is_finite() && offset.is_finite();
                if !states || !placed.insert(key(&follower)) {
                    found.unstated.push(relation.coupling);
                    continue;
                }
                found.followers.push(Follower {
                    follower,
                    leader,
                    rate,
                    offset,
                    coupling: relation.coupling,
                });
                pending.push((follower, rate, offset));
            }
        }
    }
    found
}

fn key<'ir>(end: &Coordinate<'ir>) -> (&'ir str, DriveAxis) {
    (end.feature.id.as_str(), end.freedom)
}

fn drives(end: &Coordinate<'_>) -> bool {
    matches!(&end.joint.kind, JointKind::Motion { drives, .. }
        if drives.iter().any(|drive| drive.axis == end.freedom))
}

fn relation<'ir>(
    ir: &'ir CadIr,
    sides: &JointSides<'ir>,
    feature: &'ir Feature,
    coupling: &Coupling,
    joints: &OrderedSelection,
) -> Option<Relation<'ir>> {
    let [first, second] = coupled(ir, joints)?;
    let rate = coupling.rate()?;
    let motions = [applied_motion(first)?, applied_motion(second)?];
    let sole = |turns: [bool; 2]| {
        let [first, second] = [0, 1].map(|index: usize| {
            let (_, motion): (_, &JointMotion) = motions[index];
            motion.sole(turns[index])
        });
        Some([first?, second?])
    };
    let axes = match coupling {
        Coupling::Gear { .. } | Coupling::Belt { .. } => sole([true, true])?,
        Coupling::RackPinion { .. } | Coupling::Screw { .. } => sole([true, false])?,
        Coupling::Linear { axes, .. } => *axes,
        Coupling::Cam(_) | Coupling::Native(_) => return None,
    };
    let ends = [(first, motions[0], axes[0]), (second, motions[1], axes[1])];
    if ends
        .iter()
        .any(|(_, (_, motion), freedom)| motion.leaves(*freedom) != Some(true))
    {
        return None;
    }
    let ends = ends.map(|(feature, (joint, _), freedom)| Coordinate {
        feature,
        joint,
        freedom,
    });
    let offset = if let Coupling::Linear { offset, .. } = coupling {
        offset.get()
    } else {
        let at = |end: &Coordinate<'_>| sides.coordinate(end.feature, end.joint, end.freedom);
        at(&ends[1])? - rate * at(&ends[0])?
    };
    Some(Relation {
        coupling: feature,
        ends,
        rate,
        offset,
    })
}

#[cfg(test)]
mod tests;
