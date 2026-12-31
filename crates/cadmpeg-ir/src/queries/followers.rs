// SPDX-License-Identifier: Apache-2.0
//! The couplings of a document as joint coordinates that follow others.
//!
//! A robot format and a solver state a coupling on the joint that follows:
//! its coordinate is a rate times the coordinate of a leader, plus an offset.
//! A leader follows nothing, because a solver can refuse a chain. Joints that
//! couplings connect in a row thus all follow the first one.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

use crate::design::construction::FrameAxis;
use crate::design::dimension::Dimension;
use crate::design::feature::{Feature, FeatureOperation};
use crate::design::ops::shared::{Coupling, DriveAxis, Joint, JointKind, JointMotion};
use crate::design::selection::{OccurrencePath, OrderedSelection, PickTarget, Picks};
use crate::disjoint_set::{roots, union_to_least};
use crate::document::CadIr;
use crate::ids::OccurrenceId;
use crate::math::{Point3, Vector3};
use crate::queries::joint_sides::{axis, Attached, JointSides};
use crate::queries::joint_trees::applied_motion;
use crate::scalar::{FiniteReal, Length};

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
pub fn applied_coupling<'f>(
    sides: &JointSides<'_>,
    feature: &'f Feature,
) -> Option<(&'f Coupling, Option<&'f OrderedSelection>)> {
    coupling(feature).filter(|_| sides.applies(feature))
}

fn coupling(feature: &Feature) -> Option<(&Coupling, Option<&OrderedSelection>)> {
    let FeatureOperation::Joint(joint) = &feature.definition.operation else {
        return None;
    };
    match &joint.kind {
        JointKind::Coupling { coupling, joints } => Some((coupling, joints.as_ref())),
        _ => None,
    }
}

/// The coordinates that a coupling relates.
#[derive(Debug, Clone, Copy)]
pub struct Coupled<'ir> {
    /// The two coordinates, that of the gear, the pinion, or the joint that
    /// turns a screw first.
    pub ends: [Coordinate<'ir>; 2],
    /// The change of the second coordinate per unit of the first, in radians
    /// or millimetres. `None` where the source states no value.
    pub rate: Option<f64>,
}

/// The couplings of a document with the joints that they act on.
pub struct Couplings<'ir> {
    ir: &'ir CadIr,
    sides: OnceCell<JointSides<'ir>>,
    motions: OnceCell<Motions<'ir>>,
}

struct Motions<'ir> {
    /// The part of each component that a rigid relation names.
    parts: BTreeMap<Part<'ir>, Part<'ir>>,
    joints: Vec<Motion<'ir>>,
}

/// A joint that leaves one rotation or one translation, where the document
/// places it.
struct Motion<'ir> {
    end: Coordinate<'ir>,
    /// The part on each side.
    parts: [Part<'ir>; 2],
    axis: Axis,
}

/// The first of the components that rigid relations hold together; `None` is
/// the world.
type Part<'ir> = Option<&'ir OccurrenceId>;

fn part(attached: Attached<'_>) -> Option<Part<'_>> {
    match attached {
        Attached::World => Some(None),
        Attached::Component(component) => Some(Some(component)),
        Attached::Repeated(_) | Attached::Absent => None,
    }
}

/// A point and a direction of unit length, in the coordinates of the document.
type Axis = (Point3, Vector3);

/// The largest sine between two axes that are parallel.
const PARALLEL: f64 = 1e-4;

/// The largest distance between two axes that are one, in millimetres.
const TOUCHING: f64 = 1e-3;

impl<'ir> Couplings<'ir> {
    /// The couplings of `ir`.
    #[must_use]
    pub const fn new(ir: &'ir CadIr) -> Self {
        Self {
            ir,
            sides: OnceCell::new(),
            motions: OnceCell::new(),
        }
    }

    fn sides(&self) -> &JointSides<'ir> {
        self.sides.get_or_init(|| JointSides::new(self.ir))
    }

    /// The coordinates that the coupling `feature` relates where it applies.
    /// `None` where a joint does not leave the one rotation or translation
    /// that the coupling needs.
    ///
    /// A coupling that picks no joints relates its two connectors. It acts on
    /// the joints that hold the components of the connectors to one part, each
    /// about or along the axis of the connector. The rate is that of the
    /// components about these axes, so the joints can have other senses.
    #[must_use]
    pub fn of(&self, feature: &'ir Feature) -> Option<Coupled<'ir>> {
        let (coupling, joints) = coupling(feature)?;
        match joints {
            Some(joints) => Some(Coupled {
                ends: self.picked(coupling, joints)?,
                rate: rate(self.ir, coupling),
            }),
            None => self.found(feature, coupling),
        }
    }

    fn picked(
        &self,
        coupling: &Coupling,
        joints: &OrderedSelection,
    ) -> Option<[Coordinate<'ir>; 2]> {
        let Picks::Named(picks) = &joints.picks else {
            return None;
        };
        let [first, second] = picks.as_slice() else {
            return None;
        };
        let motion = |target: &PickTarget| {
            let PickTarget::Feature(id) = target else {
                return None;
            };
            let mut features = self.ir.design.features.iter();
            let feature = features.find(|feature| feature.id == *id)?;
            let FeatureOperation::Joint(joint) = &feature.definition.operation else {
                return None;
            };
            match &joint.kind {
                JointKind::Motion { motion, .. } => Some((feature, &**joint, motion)),
                _ => None,
            }
        };
        let [first, second] = [motion(&first.target)?, motion(&second.target)?];
        let freedoms = match coupling {
            Coupling::Linear { axes, .. } => *axes,
            Coupling::Cam(cam) => [first.2.sole(true)?, cam.axis],
            _ => {
                let turns = turns(coupling)?;
                [first.2.sole(turns[0])?, second.2.sole(turns[1])?]
            }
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

    fn found(&self, feature: &'ir Feature, coupling: &Coupling) -> Option<Coupled<'ir>> {
        let FeatureOperation::Joint(joint) = &feature.definition.operation else {
            return None;
        };
        let turns = turns(coupling)?;
        let motions = self.motions.get_or_init(|| self.motions());
        let members = joint.connectors.each_ref().map(|connector| {
            let sides = self.sides();
            let side = sides.side(sides.owner(feature), connector)?;
            let placed = sides.placement(side.component)?;
            let axis = axis(&placed.compose(side.frame).ok()?, FrameAxis::Z)?;
            Some((motions.part(side.component), axis))
        });
        let [Some(first), Some(second)] = members else {
            return None;
        };
        let screw = matches!(coupling, Coupling::Screw { .. });
        let askew = first.1 .1.cross(second.1 .1).norm() > PARALLEL;
        if first.0 == second.0 || (screw && askew) {
            return None;
        }
        // A source can name the part that slides first.
        let mut orders = vec![[first, second]];
        if turns[0] != turns[1] {
            orders.push([second, first]);
        }
        let mut found = Vec::new();
        for [one, two] in orders {
            // The thread of a screw has the same sense about either direction
            // of its axis, so one axis measures both parts.
            let across = if screw { one.1 .1 } else { two.1 .1 };
            let mut bases = BTreeSet::new();
            for (first, base, along) in motions.holding(one, turns[0]) {
                let mut seconds = motions.holding(two, turns[1]);
                let Some((second, _, over)) = seconds.find(|(_, other, _)| *other == base) else {
                    continue;
                };
                // Two bearings of one shaft measure the same turn.
                if !bases.insert(base) {
                    continue;
                }
                let sense = along.dot(one.1 .1).signum() * over.dot(across).signum();
                // A nut goes back along the axis about which a right-handed
                // screw turns forward.
                let sense = if screw { -sense } else { sense };
                found.push(Coupled {
                    ends: [first, second],
                    rate: rate(self.ir, coupling).map(|rate| sense * rate),
                });
            }
        }
        // Another pair leaves open which one the coupling means.
        let [only] = found.as_slice() else {
            return None;
        };
        Some(*only)
    }

    /// The joints that hold a part about or along one axis, and the parts that
    /// rigid relations make of the components.
    fn motions(&self) -> Motions<'ir> {
        let sides = self.sides();
        let mut held: Vec<[Part<'ir>; 2]> = Vec::new();
        let mut named: BTreeSet<Part<'ir>> = BTreeSet::new();
        let mut joints = Vec::new();
        for feature in self
            .ir
            .design
            .features
            .iter()
            .filter(|it| sides.applies(it))
        {
            let mut attached = |path: Option<&OccurrencePath>| {
                let reached = part(sides.attached(sides.owner(feature), path));
                if path.is_some_and(|path| !path.0.is_empty()) {
                    named.extend(reached);
                }
                reached
            };
            if let FeatureOperation::RigidGroup(group) = &feature.definition.operation {
                let mut members = group.members.iter().filter_map(|path| attached(Some(path)));
                if let Some(first) = members.next() {
                    held.extend(members.map(|member| [first, member]));
                }
                continue;
            }
            let FeatureOperation::Joint(joint) = &feature.definition.operation else {
                continue;
            };
            if matches!(joint.kind, JointKind::Coupling { .. }) {
                continue;
            }
            let ends = joint.connectors.each_ref().map(|connector| {
                let path = connector.component_path();
                // Without a frame, no path can also be one that the source
                // does not resolve.
                (path.is_some() || connector.component_frame().is_some())
                    .then(|| attached(path))
                    .flatten()
            });
            let ([Some(first), Some(second)], JointKind::Motion { motion, .. }) =
                (ends, &joint.kind)
            else {
                continue;
            };
            let freedom = match motion {
                JointMotion::Rigid => {
                    held.push([first, second]);
                    continue;
                }
                JointMotion::Revolute { .. } | JointMotion::Cylindrical { .. } => motion.sole(true),
                JointMotion::Slider { .. } => motion.sole(false),
                _ => None,
            };
            let placed = freedom.and_then(|freedom| {
                let axis = sides.axis(feature, joint, freedom)?;
                Some((freedom, axis))
            });
            joints.extend(placed.map(|(freedom, axis)| Motion {
                end: Coordinate {
                    feature,
                    joint,
                    freedom,
                },
                parts: [first, second],
                axis,
            }));
        }
        // The first joint is the one that a tree takes.
        joints.sort_by_key(|joint| &joint.end.feature.id);
        held.extend(self.standing(&named));
        let parts: BTreeSet<Part<'ir>> = held.iter().copied().flatten().collect();
        let index: BTreeMap<_, _> = parts.iter().zip(0..).collect();
        let mut parents: Vec<usize> = (0..parts.len()).collect();
        for [first, second] in &held {
            union_to_least(&mut parents, index[first], index[second]);
        }
        let of: Vec<Part<'ir>> = parts.iter().copied().collect();
        let least = roots(parents).into_iter().map(|root| of[root]);
        let mut motions = Motions {
            parts: of.iter().copied().zip(least).collect(),
            joints,
        };
        for index in 0..motions.joints.len() {
            let parts = motions.joints[index].parts;
            motions.joints[index].parts = parts.map(|part| motions.part(part));
        }
        motions
    }

    /// Each component that stays in place in the component that holds it, with
    /// that one: it is grounded, or no relation is on it, it is no rigid body
    /// and not stated to be free, and nothing beside it is grounded.
    fn standing(&self, named: &BTreeSet<Part<'ir>>) -> Vec<[Part<'ir>; 2]> {
        let sides = self.sides();
        let states = self.ir.design.scopes.iter();
        let grounded: BTreeMap<_, _> = states
            .flat_map(|scope| &scope.occurrences)
            .filter_map(|(occurrence, state)| Some((occurrence, state.grounded?)))
            .collect();
        let fixed = grounded.iter().filter(|(_, grounded)| **grounded);
        let fixing: BTreeSet<_> = fixed
            .map(|(occurrence, _)| sides.definition(occurrence))
            .collect();
        let placed = self.ir.model.occurrences.iter();
        let stands = placed.filter(|occurrence| {
            let itself = Some(&occurrence.id);
            grounded.get(&occurrence.id).copied().unwrap_or_else(|| {
                !named.contains(&itself)
                    && !sides.is_rigid(&occurrence.id)
                    && !fixing.contains(&sides.definition(&occurrence.id))
            })
        });
        let held = stands.filter_map(|occurrence| {
            let definition = sides.definition(&occurrence.id);
            let path = [occurrence.id.clone()].into_iter().collect();
            let holder = part(sides.attached(definition, None))?;
            Some([holder, part(sides.attached(definition, Some(&path)))?])
        });
        held.collect()
    }
}

impl<'ir> Motions<'ir> {
    fn part(&self, component: Part<'ir>) -> Part<'ir> {
        self.parts.get(&component).copied().unwrap_or(component)
    }

    /// The joints that hold `part` about its axis, or along it where they do
    /// not `turn`: the coordinate, the part that the joint holds it to, and
    /// the direction about or along which it moves as the coordinate grows.
    fn holding(
        &self,
        (part, (at, along)): (Part<'ir>, Axis),
        turn: bool,
    ) -> impl Iterator<Item = (Coordinate<'ir>, Part<'ir>, Vector3)> + '_ {
        self.joints.iter().filter_map(move |joint| {
            let side = joint.parts.iter().position(|other| *other == part)?;
            let (from, way) = joint.axis;
            let one = !turn || way.cross(at.vector_from(from)).norm() <= TOUCHING;
            let fits = joint.end.freedom.is_rotation() == turn
                && joint.parts[0] != joint.parts[1]
                && way.cross(along).norm() <= PARALLEL
                && one;
            fits.then_some((
                joint.end,
                joint.parts[1 - side],
                if side == 1 { way } else { way.scale(-1.0) },
            ))
        })
    }
}

/// Whether each coordinate of a coupling between two parts is a rotation.
fn turns(coupling: &Coupling) -> Option<[bool; 2]> {
    match coupling {
        Coupling::Gear { .. } | Coupling::Belt { .. } => Some([true, true]),
        Coupling::RackPinion { .. } | Coupling::Screw { .. } => Some([true, false]),
        Coupling::Linear { .. } | Coupling::Cam(_) | Coupling::Native(_) => None,
    }
}

/// The change of the second member's coordinate per unit of the first's, each
/// a rotation in radians or a translation in millimetres. Where the source
/// states radii in place of a ratio, gears turn opposite ways and the pulleys
/// of a belt the same way, and a negative radius turns its member the other
/// way. `None` where the coupling states no value or no fixed ratio.
fn rate(ir: &CadIr, coupling: &Coupling) -> Option<f64> {
    let length = |stated: &Option<Dimension<Length>>| {
        let stated = ir.dimension_value(stated.as_ref()?).ok().flatten()?;
        Some(stated.get())
    };
    let ratio = |stated: &Dimension<FiniteReal>| {
        let stated = ir.dimension_value(stated).ok().flatten()?;
        Some(stated.get())
    };
    let of_radii =
        |[first, second]: &[Option<Dimension<Length>>; 2]| Some(length(first)? / length(second)?);
    let rate = match coupling {
        Coupling::Gear {
            ratio: Some(stated),
            ..
        }
        | Coupling::Belt {
            ratio: Some(stated),
            ..
        } => ratio(stated),
        Coupling::Gear { ratio: None, radii } => of_radii(radii).map(|rate| -rate),
        Coupling::Belt { ratio: None, radii } => of_radii(radii),
        Coupling::RackPinion {
            ratio: Some(stated),
            ..
        } => ratio(stated).map(|ratio| 1.0 / ratio),
        Coupling::RackPinion {
            ratio: None,
            pitch_radius,
        } => length(pitch_radius),
        Coupling::Screw { pitch } => length(pitch).map(|pitch| pitch / TAU),
        Coupling::Linear { ratio, .. } => Some(ratio.get()),
        Coupling::Cam(_) | Coupling::Native(_) => None,
    };
    rate.filter(|rate| rate.is_finite())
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
    let couplings = Couplings::new(ir);
    for feature in &ir.design.features {
        let Some(coupled) = couplings
            .of(feature)
            .filter(|_| couplings.sides().applies(feature))
        else {
            continue;
        };
        let apply = |end: &Coordinate<'_>| {
            applied_motion(couplings.sides(), end.feature).is_some() && usable(end)
        };
        if coupled.ends.iter().all(apply) {
            relations.extend(relation(couplings.sides(), feature, &coupled));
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
    coupled: &Coupled<'ir>,
) -> Option<Relation<'ir>> {
    let (coupling, _) = coupling(feature)?;
    let (ends, rate) = (coupled.ends, coupled.rate?);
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
