// SPDX-License-Identifier: Apache-2.0
//! Reads a chain of joints and links as the one joint that it states
//! (spec §16.4).
//!
//! A chain is read as one joint only where that joint states all that the
//! chain does. Every other link is a body, and its joints are joints.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::construction::FrameAxis;
use cadmpeg_ir::design::ops::joint::turn_within;
use cadmpeg_ir::design::ops::shared::DriveAxis;
use cadmpeg_ir::queries::joint_sides::ROTATION_TOLERANCE;
use cadmpeg_ir::transform::Transform;

use super::{joint_frame, PendingJoint};
use crate::joint::{instance, slid, source_axis};
use crate::schema::physics::{
    joint, mass, JointData, JointType, Limit, FILTERED_PAIRS, FILTERED_PAIRS_API, LINK_API,
    LINK_INERTIA, LINK_MASS, STILL,
};
use crate::schema::physx::{applied, split};
use crate::schema::xform::local_transform;
use crate::schema::{real, Issues};
use crate::stage::{Prim, Stage};

/// The largest part by which a number of single precision is off its value.
const SINGLE_PRECISION: f64 = 1e-6;

/// The chains of a stage that are one joint each.
#[derive(Debug, Default)]
pub(in crate::model) struct Chains {
    links: BTreeSet<String>,
    /// The paths of the joints of each chain, and the joint that they are.
    rows: Vec<(Vec<String>, JointData)>,
}

impl Chains {
    /// The chains of `stage`, whose unit is `scale` millimetres.
    pub(in crate::model) fn of(stage: &Stage<'_>, scale: f64) -> Self {
        let links: BTreeSet<&str> = stage
            .prims
            .iter()
            .filter(|prim| is_bare_link(prim, scale))
            .map(|prim| prim.path.as_str())
            .collect();
        if links.is_empty() {
            return Self::default();
        }
        let joints: Vec<(&Prim<'_>, JointData)> = stage
            .prims
            .iter()
            .filter_map(|prim| {
                let kind = prim.type_name().and_then(JointType::of)?;
                // The joints are read again with their issues.
                Some((prim, joint(prim, kind, &mut Issues::default())))
            })
            .collect();
        let end = |data: &JointData, side: usize| -> Option<String> {
            let body = data.bodies.as_ref()?.get(side)?.clone()?;
            links.contains(body.as_str()).then_some(body)
        };
        // The joints that name each link, per side.
        let mut named: [BTreeMap<String, Vec<usize>>; 2] = Default::default();
        for (index, (_, data)) in joints.iter().enumerate() {
            for (side, named) in named.iter_mut().enumerate() {
                if let Some(link) = end(data, side) {
                    named.entry(link).or_default().push(index);
                }
            }
        }
        let mut chains = Self::default();
        for (prim, data) in &joints {
            if end(data, 0).is_some() {
                continue;
            }
            let mut row = vec![(*prim, data)];
            let mut held = BTreeSet::new();
            let mut next = end(data, 1);
            while let Some(link) = next {
                let after = match [0, 1].map(|side| named[side].get(&link).map(Vec::as_slice)) {
                    [Some([after]), Some([_])] => joints.get(*after),
                    _ => None,
                };
                held.insert(link);
                let Some((prim, data)) = after else {
                    row.clear();
                    break;
                };
                row.push((prim, data));
                next = end(data, 1);
            }
            let joint = whole(&row).filter(|_| stands(stage, &row, scale) == Some(true));
            if let Some(joint) = joint {
                chains.links.append(&mut held);
                let paths = row.iter().map(|(prim, _)| prim.path.clone()).collect();
                chains.rows.push((paths, joint));
            }
        }
        chains
    }

    /// Whether `prim` is the body between two joints of a chain.
    pub(in crate::model) fn link(&self, prim: &Prim<'_>) -> bool {
        self.links.contains(&prim.path)
    }

    /// `joints` with each chain as one joint at the path of its first one, and
    /// the first and last body of each chain.
    pub(super) fn joined(
        &self,
        joints: Vec<PendingJoint>,
    ) -> (Vec<PendingJoint>, BTreeSet<[String; 2]>) {
        let paths: BTreeSet<String> = joints.iter().map(|joint| joint.path.clone()).collect();
        let mut firsts = BTreeMap::new();
        let mut rest = BTreeSet::new();
        let mut pairs = BTreeSet::new();
        for (row, data) in &self.rows {
            let [first, others @ ..] = row.as_slice() else {
                continue;
            };
            if !row.iter().all(|path| paths.contains(path)) {
                continue;
            }
            firsts.insert(first, data);
            rest.extend(others);
            if let Some([Some(first), Some(last)]) = &data.bodies {
                pairs.insert([first.clone(), last.clone()]);
            }
        }
        let joints = joints
            .into_iter()
            .filter(|joint| !rest.contains(&joint.path))
            .map(|joint| match firsts.get(&joint.path) {
                Some(data) => PendingJoint {
                    chained: true,
                    data: (*data).clone(),
                    ..joint
                },
                None => joint,
            })
            .collect();
        (joints, pairs)
    }
}

/// Whether `prim` states a link and nothing else.
fn is_bare_link(prim: &Prim<'_>, scale: f64) -> bool {
    if !prim.api_schemas().contains(LINK_API) {
        return false;
    }
    let near = |value: f64, expected: f64| (value / expected - 1.0).abs() < SINGLE_PRECISION;
    let data = mass(prim, &mut Issues::default());
    let moment = LINK_INERTIA / scale.powi(2);
    prim.type_name() == Some("Xform")
        && prim.children.is_empty()
        && prim.api_schemas() == BTreeSet::from([LINK_API, "PhysicsMassAPI", "PhysicsRigidBodyAPI"])
        && prim.property_names().iter().all(|name| {
            name.starts_with("xformOp")
                || matches!(*name, "physics:mass" | "physics:diagonalInertia")
        })
        && data.mass.is_some_and(|mass| near(mass, LINK_MASS))
        && data
            .diagonal_inertia
            .is_some_and(|moments| moments.iter().all(|value| near(*value, moment)))
}

/// The one freedom of a joint of a chain. `None` where the joint states what
/// one freedom of a joint does not.
fn freedom(prim: &Prim<'_>, data: &JointData) -> Option<DriveAxis> {
    let axis = source_axis(data.axis);
    let (freedom, sole) = match data.kind {
        JointType::Revolute => (DriveAxis::Rotation { axis }, "angular"),
        JointType::Prismatic => (DriveAxis::Translation { axis }, "linear"),
        _ => return None,
    };
    let known = applied(prim).into_iter().all(|schema| {
        let (base, instance) = split(schema);
        matches!(base, "PhysicsDriveAPI" | "PhysicsJointStateAPI") && instance == Some(sole)
    });
    let velocity = format!("state:{sole}:physics:velocity");
    let plain = data.enabled
        && data.real_options.is_empty()
        && data.collision.is_none()
        && data.dropped.is_empty()
        && !data.limit.locks()
        && !prim.has_attribute(&velocity);
    (known && plain).then_some(freedom)
}

/// The joint that the joints of `chain` are together: one or two slides, then
/// at most one turn. `None` where they are not in a row, or leave a motion that
/// no chain states.
fn whole(chain: &[(&Prim<'_>, &JointData)]) -> Option<JointData> {
    use DriveAxis::{Rotation, Translation};
    let ([(_, first), .., (_, last)], true) = (chain, chain.len() > 1) else {
        return None;
    };
    for pair in chain.windows(2) {
        let [(_, before), (_, next)] = pair else {
            return None;
        };
        let still = before.positions[1] == [0.0; 3]
            && next.positions[0] == [0.0; 3]
            && before.rotations[1] == [1.0, 0.0, 0.0, 0.0]
            && next.rotations[0] == [1.0, 0.0, 0.0, 0.0];
        if !still || before.outside_articulation != next.outside_articulation {
            return None;
        }
    }
    let freedoms = chain
        .iter()
        .map(|(prim, data)| freedom(prim, data))
        .collect::<Option<Vec<_>>>()?;
    let mut limits: BTreeMap<String, Limit> = DriveAxis::ALL
        .into_iter()
        .map(|freedom| (instance(freedom).to_owned(), Limit::LOCKED))
        .collect();
    match freedoms.as_slice() {
        [Translation { .. }, Rotation { .. }] => {}
        [Translation { axis: a }, Translation { axis: b }, Rotation { axis: c }]
            if a != b && b != c && a != c => {}
        // The planar joint of two slides cannot turn.
        [Translation { axis: a }, Translation { axis: b }] if a != b => {
            let axis = [FrameAxis::X, FrameAxis::Y, FrameAxis::Z]
                .into_iter()
                .find(|axis| axis != a && axis != b)?;
            let still = Limit {
                low: Some(0.0),
                high: Some(0.0),
            };
            limits.insert(instance(Rotation { axis }).to_owned(), still);
        }
        _ => return None,
    }
    let mut drives = Vec::new();
    for ((_, data), freedom) in chain.iter().zip(freedoms) {
        let name = instance(freedom);
        limits.insert(name.to_owned(), data.limit.clone());
        for drive in &data.drives {
            let mut drive = drive.clone();
            name.clone_into(&mut drive.instance);
            drives.push(drive);
        }
    }
    let [first_body, _] = first.bodies.clone()?;
    let [_, last_body] = last.bodies.clone()?;
    Some(JointData {
        kind: JointType::Generic,
        bodies: Some([first_body, last_body]),
        positions: [first.positions[0], last.positions[1]],
        rotations: [first.rotations[0], last.rotations[1]],
        limit: Limit::FREE,
        limits,
        drives,
        ..(*first).clone()
    })
}

/// Whether each joint of `chain` is at its stated position where the bodies
/// and the links stand. One joint states no other start than the place of its
/// two bodies. `None` where a body has no rigid place.
fn stands(stage: &Stage<'_>, chain: &[(&Prim<'_>, &JointData)], scale: f64) -> Option<bool> {
    let place = |data: &JointData, side: usize| {
        let body = match &data.bodies.as_ref()?[side] {
            Some(body) => world(stage, body)?,
            None => Transform::identity(),
        };
        let frame = Transform::from(joint_frame(data, side)?);
        let (place, _) = body.compose(frame).ok()?.scaled_rigid(ROTATION_TOLERANCE)?;
        Some(Transform::from(place))
    };
    let mut links = chain.len();
    for (prim, data) in chain {
        links = links.checked_sub(1)?;
        let freedom = freedom(prim, data)?;
        let [first, second] = [place(data, 0)?, place(data, 1)?];
        let apart = first.try_inverse_affine().ok()?.compose(second).ok()?;
        let at = freedom.coordinate(&apart);
        let sole = if freedom.is_rotation() {
            "angular"
        } else {
            "linear"
        };
        let state = format!("state:{sole}:physics:position");
        let stated = real(prim, &state, &mut Issues::default()).unwrap_or(0.0);
        let far = first.translation().get().norm() + second.translation().get().norm();
        // The writer leaves out a position below `STILL`.
        let still = if freedom.is_rotation() {
            let limits = data.limit.range();
            let is_at = |turn: f64| {
                let off = (turn_within(turn, limits, 360.0) - stated).abs();
                off <= 2.0 * STILL + stated.abs() * SINGLE_PRECISION
            };
            // A half turn is the same one in either sense.
            let at = at.to_degrees();
            is_at(at) || at.abs() > 180.0 - STILL && is_at(at - 360.0_f64.copysign(at))
        } else {
            (at - stated).abs() <= 2.0 * STILL / scale + (far + stated.abs()) * SINGLE_PRECISION
        };
        if !still {
            return Some(false);
        }
        // A link is on the axis of its joint. The second body of the chain is
        // where the source places it.
        if links > 0 {
            let DriveAxis::Translation { axis } = freedom else {
                return Some(false);
            };
            let near = STILL / scale + far * SINGLE_PRECISION;
            if !apart.agrees_with(slid(axis, at)?, near, ROTATION_TOLERANCE) {
                return Some(false);
            }
        }
    }
    Some(true)
}

/// The place of the prim at `path` in the coordinates of the stage.
fn world(stage: &Stage<'_>, path: &str) -> Option<Transform> {
    let mut world = Transform::identity();
    let mut path = path;
    while !path.is_empty() {
        let local = local_transform(stage.find(path)?, &mut Issues::default()).ok()?;
        world = local.matrix.compose(world).ok()?;
        if local.resets_stack {
            break;
        }
        path = path.rsplit_once('/')?.0;
    }
    Some(world)
}

/// The paths of the prims that name a body in [`FILTERED_PAIRS`] to which no
/// chain in `pairs` connects them.
pub(super) fn unread_filters(stage: &Stage<'_>, pairs: &BTreeSet<[String; 2]>) -> Vec<String> {
    let chained = |prim: &Prim<'_>| {
        let targets = prim.authored_relationship_targets(FILTERED_PAIRS);
        let mut targets = targets.into_iter().peekable();
        targets.peek().is_some() && targets.all(|other| pairs.contains(&[other, prim.path.clone()]))
    };
    let prims = stage.prims.iter();
    prims
        .filter(|prim| prim.api_schemas().contains(FILTERED_PAIRS_API) && !chained(prim))
        .map(|prim| prim.path.clone())
        .collect()
}
