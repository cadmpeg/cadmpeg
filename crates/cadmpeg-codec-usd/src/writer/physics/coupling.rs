// SPDX-License-Identifier: Apache-2.0
//! Writes the couplings of joints for each simulator (spec §16.4).
//!
//! `PhysX` holds a coupling by a joint prim of its own. Newton reads the
//! `NewtonMimicAPI` of the joint that follows, or, for a slide and a turn, a
//! `MjcTendon`: the two engines apply the coefficient of a mimic between unlike
//! coordinates in unlike units.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::shared::{Coupling, DriveAxis, JointKind, JointMotion};
use cadmpeg_ir::design::selection::OrderedSelection;
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::physics::solver::{SolverSettings, SolverTarget, SolverValue};
use cadmpeg_ir::queries::followers::{coupled, followers, Follower};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use super::super::physx::joint_placeholder;
use super::super::text::{real, unsigned_zero, Names};
use super::super::Writer;
use super::{finite_float, joint_type, STILL};

pub(super) const GEAR: &str = "PhysxPhysicsGearJoint";
pub(super) const RACK: &str = "PhysxPhysicsRackAndPinionJoint";
const MIMIC: &str = "NewtonMimicAPI";

/// The half width of the range that holds a tendon at a length. `MuJoCo`
/// refuses a range with no width.
const SLACK: f64 = 1e-6;

/// A `PhysX` joint that couples two joints, the turning one first.
#[derive(Debug, Clone)]
pub(super) struct CouplingPrim {
    pub(super) kind: &'static str,
    members: [FeatureId; 2],
    ratio: Option<f64>,
}

/// A slide and a turn that Newton couples.
#[derive(Debug, Clone)]
struct Tendon {
    name: Option<String>,
    follower: FeatureId,
    leader: FeatureId,
    rate: f64,
    offset: f64,
}

#[derive(Debug, Default)]
pub(super) struct Couplings {
    prims: BTreeMap<FeatureId, CouplingPrim>,
    /// The mimic schemas that the source does not state.
    pub(super) mimics: Vec<SolverSettings>,
    tendons: Vec<Tendon>,
    /// The couplings that `mimics` hold.
    held: BTreeSet<FeatureId>,
    /// The coordinate, in radians or millimetres, that is the zero of the prim
    /// of a joint that follows.
    zeros: BTreeMap<FeatureId, f64>,
}

impl Couplings {
    /// The couplings of `ir` in a layer of `length` millimetres per unit.
    pub(super) fn new(ir: &CadIr, length: f64) -> Self {
        let prims = ir.design.features.iter().filter_map(|feature| {
            let FeatureOperation::Joint(joint) = &feature.definition.operation else {
                return None;
            };
            let JointKind::Coupling { coupling, joints } = &joint.kind else {
                return None;
            };
            let prim = prim(ir, coupling, joints.as_ref()?, length)?;
            Some((feature.id.clone(), prim))
        });
        Self {
            prims: prims.collect(),
            ..Self::default()
        }
    }

    pub(super) fn prim(&self, feature: &FeatureId) -> Option<&CouplingPrim> {
        self.prims.get(feature)
    }

    pub(super) fn holds(&self, feature: &FeatureId) -> bool {
        self.held.contains(feature)
    }

    /// The coordinate of a joint that is the zero of its prim.
    pub(super) fn zero(&self, feature: &FeatureId) -> f64 {
        self.zeros.get(feature).copied().unwrap_or(0.0)
    }

    /// Moves the zero of each joint that follows another to where its leader is
    /// at zero, because `PhysX` couples the coordinates without an offset, and
    /// states the joint for Newton. `together` states whether one articulation
    /// holds two joints.
    pub(super) fn follow(
        &mut self,
        ir: &CadIr,
        length: f64,
        together: impl Fn(&FeatureId, &FeatureId) -> bool,
    ) {
        let found = followers(ir).followers;
        if found.is_empty() {
            return;
        }
        let stated = Stated::of(ir);
        for follower in &found {
            let [own, leader] = [&follower.follower.feature.id, &follower.leader.feature.id];
            let ends = [follower.follower, follower.leader];
            if stated.followers.contains(own)
                || !ends.iter().all(|end| moves(end.feature, end.freedom))
            {
                continue;
            }
            let mut follower = *follower;
            let turns = follower.follower.freedom.is_rotation();
            let shown = if turns {
                follower.offset.to_degrees()
            } else {
                follower.offset
            };
            if shown.abs() <= STILL {
                follower.offset = 0.0;
            } else if !stated.leaders.contains(own) && !stated.placed.contains(own) {
                self.zeros.insert(own.clone(), follower.offset);
                follower.offset = 0.0;
            }
            // Newton refuses a leader that follows another joint, and a pair
            // that two articulations hold.
            if stated.followers.contains(leader)
                || stated.leaders.contains(own)
                || !together(own, leader)
            {
                continue;
            }
            if turns == follower.leader.freedom.is_rotation() {
                if let Some(mimic) = mimic(&follower) {
                    self.mimics.push(mimic);
                    self.held.insert(follower.coupling.id.clone());
                }
            } else {
                let [rate, offset] = if turns {
                    [follower.rate * length, follower.offset]
                } else {
                    [follower.rate / length, follower.offset / length]
                };
                self.tendons.push(Tendon {
                    name: follower.coupling.name.clone(),
                    follower: own.clone(),
                    leader: leader.clone(),
                    rate,
                    offset,
                });
            }
        }
    }
}

/// The joints that solver schemas of the source name.
#[derive(Default)]
struct Stated<'ir> {
    /// The joints with a mimic schema, and those that they follow.
    followers: BTreeSet<&'ir FeatureId>,
    leaders: BTreeSet<&'ir FeatureId>,
    /// The joints with a start position.
    placed: BTreeSet<&'ir FeatureId>,
}

impl<'ir> Stated<'ir> {
    fn of(ir: &'ir CadIr) -> Self {
        let mut stated = Self::default();
        for settings in &ir.model.solver_settings {
            let base = crate::schema::physx::split(&settings.schema).0;
            let SolverTarget::Joint { joint } = &settings.target.entity else {
                continue;
            };
            match base {
                MIMIC | "PhysxMimicJointAPI" => stated.followers.insert(joint),
                "PhysicsJointStateAPI" => stated.placed.insert(joint),
                _ => continue,
            };
            for value in settings.values.values() {
                if let SolverValue::Targets { targets } = value {
                    let joints = targets.iter().filter_map(|target| match &target.entity {
                        SolverTarget::Joint { joint } => Some(joint),
                        _ => None,
                    });
                    stated.leaders.extend(joints);
                }
            }
        }
        stated
    }
}

/// The step to the zero of a frame that turns about z, or slides along it.
pub(super) fn moved(zero: f64, turns: bool) -> Option<Transform> {
    let ([sin, cos], along) = if turns {
        let (sin, cos) = zero.portable_sin_cos();
        ([sin, cos], 0.0)
    } else {
        ([0.0, 1.0], zero)
    };
    Transform::affine([
        [cos, -sin, 0.0, 0.0],
        [sin, cos, 0.0, 0.0],
        [0.0, 0.0, 1.0, along],
    ])
}

/// Whether the prim of the joint `feature` leaves `freedom` and no other.
fn moves(feature: &Feature, freedom: DriveAxis) -> bool {
    let FeatureOperation::Joint(joint) = &feature.definition.operation else {
        return false;
    };
    let JointKind::Motion { motion, .. } = &joint.kind else {
        return false;
    };
    let kind = if freedom.is_rotation() {
        "PhysicsRevoluteJoint"
    } else {
        "PhysicsPrismaticJoint"
    };
    joint_type(joint) == Some(kind) && motion.leaves(freedom) == Some(true)
}

fn prim(
    ir: &CadIr,
    coupling: &Coupling,
    joints: &OrderedSelection,
    length: f64,
) -> Option<CouplingPrim> {
    let [first, second] = coupled(ir, joints)?;
    let sole = |feature: &Feature, turns| match &feature.definition.operation {
        FeatureOperation::Joint(joint) => match &joint.kind {
            JointKind::Motion { motion, .. } => JointMotion::sole(motion, turns),
            _ => None,
        },
        _ => None,
    };
    let axes = match coupling {
        Coupling::Gear { .. } | Coupling::Belt { .. } => [sole(first, true)?, sole(second, true)?],
        Coupling::RackPinion { .. } | Coupling::Screw { .. } => {
            [sole(first, true)?, sole(second, false)?]
        }
        Coupling::Linear { axes, .. } => *axes,
        Coupling::Cam(_) | Coupling::Native(_) => return None,
    };
    if !moves(first, axes[0]) || !moves(second, axes[1]) {
        return None;
    }
    let rate = coupling.rate();
    let [first, second] = [first.id.clone(), second.id.clone()];
    let (kind, members, ratio) = match axes.map(DriveAxis::is_rotation) {
        [true, true] => (GEAR, [first, second], rate.map(|rate| -rate)),
        [true, false] => {
            // A stated ratio of zero has no travel per turn.
            let turned = match coupling {
                Coupling::RackPinion {
                    ratio: Some(Dimension::Literal(ratio)),
                    ..
                } => Some(ratio.get()),
                _ => rate.map(|rate| 1.0 / rate),
            };
            (
                RACK,
                [first, second],
                turned.map(|turned| (turned * length).to_degrees()),
            )
        }
        [false, true] => (
            RACK,
            [second, first],
            rate.map(|rate| (rate * length).to_degrees()),
        ),
        [false, false] => return None,
    };
    Some(CouplingPrim {
        kind,
        members,
        ratio,
    })
}

fn mimic(follower: &Follower<'_>) -> Option<SolverSettings> {
    let own = follower.follower;
    let real = |value: f64, dimension| {
        let value = FiniteReal::new(value)?;
        Some(SolverValue::Real { value, dimension })
    };
    let place = if own.freedom.is_rotation() {
        Quantity::of(0, 0, 1, 0)
    } else {
        Quantity::of(1, 0, 0, 0)
    };
    let joint = |feature: &Feature| SolverTarget::Joint {
        joint: feature.id.clone(),
    };
    let mut values = BTreeMap::from([
        (
            "newton:mimicJoint".to_owned(),
            SolverValue::Targets {
                targets: vec![joint(follower.leader.feature).into()],
            },
        ),
        (
            "newton:mimicCoef1".to_owned(),
            real(follower.rate, Quantity::of(0, 0, 0, 0))?,
        ),
    ]);
    if follower.offset != 0.0 {
        values.insert(
            "newton:mimicCoef0".to_owned(),
            real(follower.offset, place)?,
        );
    }
    Some(SolverSettings {
        values,
        ..SolverSettings::new(
            crate::ids::solver_settings(own.feature.id.as_str(), MIMIC),
            "newton".to_owned(),
            MIMIC.to_owned(),
            joint(own.feature).into(),
        )
    })
}

impl Writer<'_, '_> {
    pub(super) fn coupling_lines(&mut self, prim: &CouplingPrim) {
        let names = if prim.kind == GEAR {
            ["physics:gearRatio", "physics:hinge0", "physics:hinge1"]
        } else {
            ["physics:ratio", "physics:hinge", "physics:prismatic"]
        };
        match prim.ratio.and_then(finite_float) {
            Some(text) => self.out.line(&format!("float {} = {text}", names[0])),
            None => self.unwritten.joint_properties += 1,
        }
        for (name, member) in names[1..].iter().zip(&prim.members) {
            let key = joint_placeholder(member.as_str());
            self.out.line(&format!("rel {name} = <{key}>"));
        }
    }

    /// Writes each tendon as the length `follower - rate · leader`, which its
    /// range holds at the offset, in radians and layer lengths.
    pub(super) fn tendons(&mut self, names: &mut Names) {
        for tendon in std::mem::take(&mut self.physics.couplings.tendons) {
            let name = names.unique(tendon.name.as_deref().unwrap_or("Tendon"));
            let metadata: Vec<String> = super::super::display_name(tendon.name.as_deref(), &name)
                .into_iter()
                .collect();
            self.prim_head("def MjcTendon", &name, &metadata);
            self.out.open();
            self.out.line("uniform token mjc:type = \"fixed\"");
            let [follower, leader] =
                [&tendon.follower, &tendon.leader].map(|joint| joint_placeholder(joint.as_str()));
            self.out
                .line(&format!("rel mjc:path = [<{follower}>, <{leader}>]"));
            self.out.line(&format!(
                "uniform double[] mjc:path:coef = [1, {}]",
                real(unsigned_zero(-tendon.rate))
            ));
            self.out.line("uniform token mjc:limited = \"true\"");
            for (bound, value) in [
                ("min", tendon.offset - SLACK),
                ("max", tendon.offset + SLACK),
            ] {
                self.out.line(&format!(
                    "uniform double mjc:range:{bound} = {}",
                    real(value)
                ));
            }
            self.out.close();
        }
    }
}
