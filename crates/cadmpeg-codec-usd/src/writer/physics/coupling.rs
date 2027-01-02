// SPDX-License-Identifier: Apache-2.0
//! Writes the couplings of joints for each simulator (spec §16.4).
//!
//! `PhysX` holds a coupling by a joint prim of its own. Newton reads the
//! `NewtonMimicAPI` of the joint that follows, or a `MjcTendon` where it
//! refuses a mimic, and for a slide and a turn, for which the two engines
//! apply the coefficient of a mimic in unlike units.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::shared::{AxisLimits, Coupling, DriveAxis, JointKind};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::physics::solver::{SolverSettings, SolverTarget, SolverValue};
use cadmpeg_ir::queries::followers::{self as queries, followers, Coordinate, Coupled, Follower};
use cadmpeg_ir::queries::joint_sides::{JointSides, ROTATION_TOLERANCE};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use super::super::physx::joint_placeholder;
use super::super::text::{real, Names};
use super::super::Writer;
use super::{finite_float, joint_type};
use crate::joint::Beside;
use crate::schema::physics::STILL;
use cadmpeg_ir::math::normalize_zero;

pub(super) const GEAR: &str = "PhysxPhysicsGearJoint";
pub(super) const RACK: &str = "PhysxPhysicsRackAndPinionJoint";
const MIMIC: &str = "NewtonMimicAPI";

/// The half width of the range that holds a tendon at a length. `MuJoCo`
/// refuses a range with no width.
const SLACK: f64 = 1e-6;

/// The travel, in millimetres per radian, of a pinion at the place to which a
/// slide on its axis moves. `PhysX` compares it with zero, in binary32.
const LEAST_TRAVEL: f64 = 1.0;

/// A `PhysX` joint that couples two joints, the turning one first.
#[derive(Debug, Clone)]
pub(super) struct CouplingPrim {
    pub(super) kind: &'static str,
    pub(super) members: [FeatureId; 2],
    ratio: f64,
}

/// Two joints that Newton couples without a mimic.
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
    /// The couplings without a prim that `mimics` hold in both engines.
    held: BTreeSet<FeatureId>,
    /// Linear couplings already represented by a source mimic schema in
    /// `solver_settings`, mapped to their two coupled joint features.
    stated_mimics: BTreeMap<FeatureId, [FeatureId; 2]>,
    /// The coordinate, in radians or millimetres, that is the zero of the prim
    /// of a joint that follows.
    zeros: BTreeMap<FeatureId, f64>,
    /// How far the frames of a slide move across it, in millimetres of the
    /// document, so that it is beside the axis of its pinion.
    asides: BTreeMap<FeatureId, Vector3>,
}

impl Couplings {
    /// The couplings of `ir` in a layer of `length` millimetres per unit.
    pub(super) fn new(ir: &CadIr, length: f64) -> Self {
        let coupled = queries::Couplings::new(ir);
        let stated = Stated::of(ir);
        let mut prims = BTreeMap::new();
        let mut stated_mimics = BTreeMap::new();
        for feature in &ir.design.features {
            let Some(found) = coupled.of(feature) else {
                continue;
            };
            let linear = matches!(
                &feature.definition.operation,
                FeatureOperation::Joint(joint) if matches!(
                    joint.kind,
                    JointKind::Coupling { coupling: Coupling::Linear { .. }, .. }
                )
            );
            let pair = ordered_pair(&found.ends[0].feature.id, &found.ends[1].feature.id);
            if linear && stated.mimic_pairs.contains(&pair) {
                stated_mimics.insert(
                    feature.id.clone(),
                    [
                        found.ends[0].feature.id.clone(),
                        found.ends[1].feature.id.clone(),
                    ],
                );
                continue;
            }
            if let Some(prim) = prim(feature, &found, length) {
                prims.insert(feature.id.clone(), prim);
            }
        }
        Self {
            prims,
            stated_mimics,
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

    /// How far the frames of a joint move across its axis, in the document.
    pub(super) fn aside(&self, feature: &FeatureId) -> Option<Vector3> {
        self.asides.get(feature).copied()
    }

    /// Moves the frames of each slide on the axis of its pinion beside it, and
    /// turns the ratio of each rack around that `PhysX` turns back. `reversed`
    /// states whether the frames of a joint are written with their axis turned
    /// back.
    pub(super) fn put_beside(
        &mut self,
        ir: &CadIr,
        sides: &JointSides<'_>,
        reversed: impl Fn(&FeatureId) -> bool,
    ) {
        let line = |id: &FeatureId, turns: bool| {
            let feature = ir
                .design
                .features
                .iter()
                .find(|feature| feature.id == *id)?;
            let FeatureOperation::Joint(joint) = &feature.definition.operation else {
                return None;
            };
            let JointKind::Motion { motion, .. } = &joint.kind else {
                return None;
            };
            let (at, along) = sides.axis(feature, joint, motion.sole(turns)?)?;
            Some((at, along.scale(if reversed(id) { -1.0 } else { 1.0 })))
        };
        let still = Vector3::new(0.0, 0.0, 0.0);
        let mut racks = Vec::new();
        for prim in self.prims.values_mut().filter(|prim| prim.kind == RACK) {
            let [hinge, slide] = &prim.members;
            let (Some(hinge), Some((at, along))) = (line(hinge, true), line(slide, false)) else {
                continue;
            };
            let aside = self.asides.get(slide).copied().unwrap_or(still);
            let Beside { travel, across } = Beside::of(hinge, (at.translated(aside, 1.0), along));
            let growth = across.dot(across);
            if growth.sqrt() > ROTATION_TOLERANCE && travel.abs() < LEAST_TRAVEL / 2.0 {
                let step = across.scale((LEAST_TRAVEL - travel) / growth);
                self.asides.insert(slide.clone(), aside + step);
            }
            racks.push((prim, hinge, (at, along)));
        }
        for (prim, hinge, (at, along)) in racks {
            let aside = self.asides.get(&prim.members[1]).copied();
            let at = at.translated(aside.unwrap_or(still), 1.0);
            if Beside::of(hinge, (at, along)).turns_back() {
                prim.ratio = -prim.ratio;
            }
        }
    }

    /// Moves the zero of each joint that follows another to where its leader is
    /// at zero, because `PhysX` couples the coordinates without an offset, and
    /// states the joint for Newton. `attached` states whether the bodies of a
    /// joint are written, and `together` whether one articulation holds two
    /// joints.
    pub(super) fn follow(
        &mut self,
        ir: &CadIr,
        length: f64,
        sides: &JointSides<'_>,
        attached: impl Fn(&FeatureId) -> bool,
        together: impl Fn(&FeatureId, &FeatureId) -> bool,
    ) {
        self.prims
            .retain(|_, prim| prim.members.iter().all(&attached));
        for (id, members) in &self.stated_mimics {
            if members.iter().all(&attached) {
                self.held.insert(id.clone());
            }
        }
        let found = followers(ir, |end| {
            attached(&end.feature.id) && moves(end.feature, end.freedom)
        });
        if found.is_empty() {
            return;
        }
        let stated = Stated::of(ir);
        // A source can state a position more turns away than a placement shows.
        let turned = |end: &Coordinate<'_>| {
            let position = stated.placed.get(&end.feature.id)?;
            Some(position - sides.coordinate(end.feature, end.joint, end.freedom)?)
        };
        for mut follower in found {
            let ends = [follower.follower, follower.leader];
            let [own, leader] = ends.map(|end| &end.feature.id);
            if stated.followers.contains(own)
                || stated.mimic_pairs.contains(&ordered_pair(own, leader))
            {
                continue;
            }
            let [own_turned, leader_turned] = ends.map(|end| turned(&end).unwrap_or(0.0));
            follower.offset += own_turned - follower.rate * leader_turned;
            let turns = ends.map(|end| end.freedom.is_rotation());
            let shown = if turns[0] {
                follower.offset.to_degrees()
            } else {
                follower.offset
            };
            if shown.abs() <= STILL {
                follower.offset = 0.0;
            } else if !stated.leaders.contains(own) && !stated.placed.contains_key(own) {
                self.zeros.insert(own.clone(), follower.offset);
                follower.offset = 0.0;
            }
            // Newton refuses a mimic in a chain or across articulations. PhysX
            // reads a mimic, too, so one with an offset would oppose the gear.
            let slides = turns == [false, false];
            let mimics = turns[0] == turns[1]
                && (slides || follower.offset == 0.0)
                && !stated.followers.contains(leader)
                && !stated.leaders.contains(own)
                && together(own, leader);
            if let Some(mimic) = mimics.then(|| mimic(&follower)).flatten() {
                self.mimics.push(mimic);
                if slides && bounded(&ends[0]) {
                    self.held.insert(follower.coupling.id.clone());
                }
                continue;
            }
            let [own_unit, leader_unit] = turns.map(|turns| if turns { 1.0 } else { length });
            self.tendons.push(Tendon {
                name: follower.coupling.name.clone(),
                follower: own.clone(),
                leader: leader.clone(),
                rate: follower.rate * leader_unit / own_unit,
                offset: follower.offset / own_unit,
            });
        }
    }
}

fn ordered_pair<'a>(a: &'a FeatureId, b: &'a FeatureId) -> [&'a FeatureId; 2] {
    if a <= b {
        [a, b]
    } else {
        [b, a]
    }
}

/// The joints that solver schemas of the source name.
#[derive(Default)]
struct Stated<'ir> {
    /// The joints with a mimic schema, and those that they follow.
    followers: BTreeSet<&'ir FeatureId>,
    leaders: BTreeSet<&'ir FeatureId>,
    /// Unordered joint pairs already coupled by a source mimic schema.
    mimic_pairs: BTreeSet<[&'ir FeatureId; 2]>,
    /// The start position of a joint, in radians or millimetres.
    placed: BTreeMap<&'ir FeatureId, f64>,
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
                MIMIC | "PhysxMimicJointAPI" => {
                    stated.followers.insert(joint);
                }
                "PhysicsJointStateAPI" => {
                    let position = settings
                        .values
                        .iter()
                        .find_map(|(name, value)| match value {
                            SolverValue::Real { value, .. } if name.ends_with(":position") => {
                                Some(value.get())
                            }
                            _ => None,
                        });
                    stated
                        .placed
                        .extend(position.map(|position| (joint, position)));
                    continue;
                }
                _ => continue,
            }
            for value in settings.values.values() {
                if let SolverValue::Targets { targets } = value {
                    for target in targets {
                        if let SolverTarget::Joint { joint: leader } = &target.entity {
                            stated.leaders.insert(leader);
                            stated.mimic_pairs.insert(ordered_pair(joint, leader));
                        }
                    }
                }
            }
        }
        stated
    }
}

/// The step to `zero`, in radians or millimetres, of a frame that turns about
/// z, or slides along it.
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

fn prim(feature: &Feature, coupled: &Coupled<'_>, length: f64) -> Option<CouplingPrim> {
    let Coupled { ends, rate } = *coupled;
    if !ends.iter().all(|end| moves(end.feature, end.freedom)) {
        return None;
    }
    let [first, second] = ends.map(|end| end.feature.id.clone());
    let (kind, members, ratio) = match ends.map(|end| end.freedom.is_rotation()) {
        [true, true] => (GEAR, [first, second], -rate?),
        [true, false] => {
            // A stated ratio of zero has no travel per turn.
            let turned = match rate {
                Some(rate) => 1.0 / rate,
                None => rack_ratio(feature)?,
            };
            (RACK, [first, second], (turned * length).to_degrees())
        }
        [false, true] => (RACK, [second, first], (rate? * length).to_degrees()),
        [false, false] => return None,
    };
    finite_float(ratio)?;
    Some(CouplingPrim {
        kind,
        members,
        ratio,
    })
}

/// The ratio that a rack and pinion states.
fn rack_ratio(feature: &Feature) -> Option<f64> {
    let FeatureOperation::Joint(joint) = &feature.definition.operation else {
        return None;
    };
    match &joint.kind {
        JointKind::Coupling {
            coupling:
                Coupling::RackPinion {
                    ratio: Some(Dimension::Literal(ratio)),
                    ..
                },
            ..
        } => Some(ratio.get()),
        _ => None,
    }
}

/// Whether the limits of a joint are finite, without which `PhysX` reads no
/// mimic.
fn bounded(end: &Coordinate<'_>) -> bool {
    let JointKind::Motion { limits, .. } = &end.joint.kind else {
        return false;
    };
    limits.iter().any(|limits| match limits {
        AxisLimits::Translation {
            axis,
            limits: Some(bounds),
            ..
        } => {
            let literal = |bound| matches!(bound, &Some(Dimension::Literal(_)));
            end.freedom == (DriveAxis::Translation { axis: *axis })
                && literal(&bounds.min)
                && literal(&bounds.max)
        }
        _ => false,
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

impl Writer<'_> {
    pub(super) fn coupling_lines(&mut self, prim: &CouplingPrim) {
        let names = if prim.kind == GEAR {
            ["physics:gearRatio", "physics:hinge0", "physics:hinge1"]
        } else {
            ["physics:ratio", "physics:hinge", "physics:prismatic"]
        };
        self.emit_joint_float(&format!("float {} = ", names[0]), prim.ratio);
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
                real(normalize_zero(-tendon.rate))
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
