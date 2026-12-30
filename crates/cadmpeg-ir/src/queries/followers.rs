// SPDX-License-Identifier: Apache-2.0
//! The couplings of a document as joint coordinates that follow others.
//!
//! A robot format and a solver state a coupling on the joint that follows:
//! its coordinate is a rate times the coordinate of a leader, plus an offset.
//! A leader follows nothing, because a solver can refuse a chain. Joints that
//! couplings connect in a row thus all follow the first one.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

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

/// The rounding of a placed coordinate, in radians or millimetres.
const PLACED: f64 = 1e-4;

/// The most turns from its zero at which a joint that turns another is looked
/// for.
const MOST_TURNS: f64 = 64.0;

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

/// The coordinates that a coupling relates, in its order. `None` for a cam,
/// and where a joint does not leave the one rotation or translation that the
/// coupling needs.
#[must_use]
pub fn coordinates<'ir>(
    ir: &'ir CadIr,
    coupling: &Coupling,
    joints: &OrderedSelection,
) -> Option<[Coordinate<'ir>; 2]> {
    let motions = coupled(ir, joints)?.map(|feature| {
        let FeatureOperation::Joint(joint) = &feature.definition.operation else {
            return None;
        };
        match &joint.kind {
            JointKind::Motion { motion, .. } => Some((feature, &**joint, motion)),
            _ => None,
        }
    });
    let [Some(first), Some(second)] = motions else {
        return None;
    };
    let freedoms = match coupling {
        Coupling::Gear { .. } | Coupling::Belt { .. } => {
            [first.2.sole(true)?, second.2.sole(true)?]
        }
        Coupling::RackPinion { .. } | Coupling::Screw { .. } => {
            [first.2.sole(true)?, second.2.sole(false)?]
        }
        Coupling::Linear { axes, .. } => *axes,
        Coupling::Cam(_) | Coupling::Native(_) => return None,
    };
    let end = |(feature, joint, motion): (&'ir Feature, &'ir Joint, &JointMotion), freedom| {
        (motion.leaves(freedom) == Some(true)).then_some(Coordinate {
            feature,
            joint,
            freedom,
        })
    };
    Some([end(first, freedoms[0])?, end(second, freedoms[1])?])
}

/// The coordinates of `ir` that follow another, each once, through the
/// couplings between coordinates that are `usable`. A coupling between two
/// coordinates that other couplings connect already gives none. A coupling
/// that states no offset keeps the coordinates that its joints have where the
/// document places their components, or zero where it does not place them.
#[must_use]
pub fn followers(ir: &CadIr, usable: impl Fn(&Coordinate<'_>) -> bool) -> Vec<Follower<'_>> {
    let mut found = Vec::new();
    let mut relations = Vec::new();
    let sides = std::cell::LazyCell::new(|| JointSides::new(ir));
    for feature in &ir.design.features {
        let coupling = applied_coupling(feature);
        let stated = coupling.and_then(|(coupling, joints)| {
            let ends = coordinates(ir, coupling, joints?)?;
            let apply = |end: &Coordinate<'_>| applied_motion(end.feature).is_some() && usable(end);
            ends.iter().all(apply).then_some((coupling, ends))
        });
        if let Some((coupling, ends)) = stated {
            relations.extend(relation(&sides, feature, coupling, ends));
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
                    continue;
                }
                found.push(Follower {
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
    sides: &JointSides<'ir>,
    feature: &'ir Feature,
    coupling: &Coupling,
    ends: [Coordinate<'ir>; 2],
) -> Option<Relation<'ir>> {
    let rate = coupling.rate()?;
    let [first, second] = [0, 1].map(|index: usize| {
        sides.coordinate(ends[index].feature, ends[index].joint, ends[index].freedom)
    });
    let placed = first
        .zip(second)
        .map(|(first, second)| second - rate * first);
    let offset = match coupling {
        Coupling::Linear { offset, .. } => {
            let stated = offset.get();
            let turns = ends.map(|end| end.freedom.is_rotation());
            stated + placed.map_or(0.0, |placed| whole_turns(placed - stated, rate, turns))
        }
        // A joint without a place starts at zero.
        _ => placed.unwrap_or(0.0),
    };
    Some(Relation {
        coupling: feature,
        ends,
        rate,
        offset,
    })
}

/// The part of `gap`, the offset of the placed coordinates less the stated
/// one, that whole turns of the coordinates that `turn` make, because a
/// placement does not state them. Zero where whole turns do not make the gap:
/// the document then places the joints where their relation does not hold.
fn whole_turns(gap: f64, rate: f64, turn: [bool; 2]) -> f64 {
    let first = if turn == [true, false] {
        let turns = (-gap / (rate * TAU)).round();
        if !turns.is_finite() {
            return 0.0;
        }
        turns..=turns
    } else if turn[0] {
        -MOST_TURNS..=MOST_TURNS
    } else {
        0.0..=0.0
    };
    let mut turns = *first.start();
    while turns <= *first.end() {
        let own = -rate * turns * TAU;
        let other = if turn[1] {
            ((gap - own) / TAU).round() * TAU
        } else {
            0.0
        };
        if (gap - own - other).abs() < PLACED {
            return own + other;
        }
        turns += 1.0;
    }
    0.0
}

#[cfg(test)]
mod tests;
