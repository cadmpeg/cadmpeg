// SPDX-License-Identifier: Apache-2.0
//! Reads `PhysxMimicJointAPI`, `NewtonMimicAPI`, and narrow-range fixed
//! `MjcTendon` prims into neutral `Coupling::Linear` features, deduplicating
//! agreeing statements of one relation and reporting conflicts (spec §16.8,
//! §16.9).

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::design::construction::FrameAxis;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::shared::{Coupling, DriveAxis, JointKind, JointMotion};
use cadmpeg_ir::math::normalize_zero;
use cadmpeg_ir::physics::solver::{SolverTarget, SolverValue};
use cadmpeg_ir::products::Placements;
use cadmpeg_ir::queries::followers::Couplings;
use cadmpeg_ir::queries::joint_sides::JointSides;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::transform::Transform;

use super::joint_component;
use crate::schema::physics::JointType;
use crate::schema::physx::{axis_freedom, split, Freedom, DEGREES, DISTANCE};
use crate::schema::{real, reals, token, Issues};
use crate::stage::Prim;

/// The half width of a fixed tendon's range, normalized by the dependent
/// coefficient, at or below which the tendon holds a rigid linear relation
/// (`writer/physics/coupling.rs` writes `1e-6`).
const TENDON_NARROW_HALF_WIDTH: f64 = 1e-5;

/// Relative tolerance for comparing coupling rates (above binary32 precision).
const RATE_REL_TOL: f64 = 1e-4;
/// Absolute floor for comparing coupling rates near zero.
const RATE_ABS_TOL: f64 = 1e-9;
/// Absolute tolerance for comparing angular offsets, in radians.
const ANGULAR_OFFSET_TOL: f64 = 1e-4;
/// Absolute tolerance for comparing linear offsets, in millimetres.
const LINEAR_OFFSET_TOL: f64 = 2e-3;
/// Relative tolerance for comparing coupling offsets.
const OFFSET_REL_TOL: f64 = 1e-4;

const TENDON_PROPERTIES: &[&str] = &[
    "mjc:type",
    "mjc:path",
    "mjc:path:coef",
    "mjc:limited",
    "mjc:range:min",
    "mjc:range:max",
];

type Coord = (FeatureId, DriveAxis);
type PairKey = [(FeatureId, u8); 2];

#[derive(Debug, Clone)]
struct StatedRelation {
    first: Coord,
    second: Coord,
    /// `second = rate * first + offset`, in CADIR radians or millimetres.
    rate: f64,
    offset: f64,
    enabled: bool,
    source: String,
}

struct Candidate {
    relation: StatedRelation,
    feature_id: FeatureId,
    name: Option<String>,
    prim_path: String,
}

struct ParsedTendon {
    lead_path: String,
    dep_path: String,
    c_lead: f64,
    c_dep: f64,
    mid: f64,
}

pub(in crate::model) fn is_tendon_type(type_name: Option<&str>) -> bool {
    type_name == Some("MjcTendon")
}

fn axis_ord(axis: DriveAxis) -> u8 {
    match axis {
        DriveAxis::Translation { axis } => match axis {
            FrameAxis::X => 0,
            FrameAxis::Y => 1,
            FrameAxis::Z => 2,
        },
        DriveAxis::Rotation { axis } => match axis {
            FrameAxis::X => 3,
            FrameAxis::Y => 4,
            FrameAxis::Z => 5,
        },
    }
}

fn pair_key(first: &Coord, second: &Coord) -> PairKey {
    let a = (first.0.clone(), axis_ord(first.1));
    let b = (second.0.clone(), axis_ord(second.1));
    if a <= b {
        [a, b]
    } else {
        [b, a]
    }
}

fn single_dof(motion: &JointMotion) -> Option<DriveAxis> {
    match (motion.sole(true), motion.sole(false)) {
        (Some(axis), None) | (None, Some(axis)) => Some(axis),
        _ => None,
    }
}

fn resolve_axis(motion: &JointMotion, token_name: Option<&str>) -> Option<DriveAxis> {
    match token_name {
        Some(name) => {
            if let Some(axis) = crate::joint::drive_axis(name) {
                if motion.leaves(axis) == Some(true) {
                    return Some(axis);
                }
            }
            let freedom = axis_freedom(name)?;
            let sole = single_dof(motion)?;
            (sole.is_rotation() == (freedom == Freedom::Angular)).then_some(sole)
        }
        None => single_dof(motion),
    }
}

fn rates_close(a: f64, b: f64) -> bool {
    (a - b).abs() <= RATE_ABS_TOL + RATE_REL_TOL * a.abs().max(b.abs())
}

fn offset_tol(axis: DriveAxis, magnitude: f64) -> f64 {
    let abs = if axis.is_rotation() {
        ANGULAR_OFFSET_TOL
    } else {
        LINEAR_OFFSET_TOL
    };
    abs + OFFSET_REL_TOL * magnitude
}

fn relations_agree(a: &StatedRelation, b: &StatedRelation) -> bool {
    if a.enabled != b.enabled {
        return false;
    }
    if a.first == b.first && a.second == b.second {
        let tol = offset_tol(a.second.1, a.offset.abs().max(b.offset.abs()));
        rates_close(a.rate, b.rate) && (a.offset - b.offset).abs() <= tol
    } else if a.first == b.second && a.second == b.first {
        if a.rate == 0.0 || b.rate == 0.0 {
            return false;
        }
        let b_rate_in_a = 1.0 / b.rate;
        if !b_rate_in_a.is_finite() || !rates_close(a.rate, b_rate_in_a) {
            return false;
        }
        let tol = offset_tol(a.first.1, b.offset.abs())
            + b.rate.abs() * offset_tol(a.second.1, a.offset.abs());
        (b.rate * a.offset + b.offset).abs() <= tol
    } else {
        false
    }
}

fn parse_fixed_tendon(prim: &Prim<'_>, issues: &mut Issues) -> Option<ParsedTendon> {
    if token(prim, "mjc:type", issues).as_deref() != Some("fixed") {
        return None;
    }
    let (targets, unmapped) = prim.relationship_targets_checked("mjc:path");
    if unmapped {
        return None;
    }
    let [path0, path1] = targets.as_slice() else {
        return None;
    };
    if path0 == path1 {
        return None;
    }
    let coef = reals(prim, "mjc:path:coef", 1, issues)?;
    let [c0, c1] = coef.as_slice() else {
        return None;
    };
    if !c0.is_finite() || !c1.is_finite() || (*c0 == 0.0 && *c1 == 0.0) {
        return None;
    }
    let require_strict_order = match token(prim, "mjc:limited", issues).as_deref() {
        Some("true") => false,
        Some("auto") | None => true,
        _ => return None,
    };
    let min = real(prim, "mjc:range:min", issues)?;
    let max = real(prim, "mjc:range:max", issues)?;
    if !min.is_finite() || !max.is_finite() {
        return None;
    }
    let valid_range = if require_strict_order {
        min < max
    } else {
        min <= max
    };
    if !valid_range {
        return None;
    }
    let (lead_path, dep_path, c_lead, c_dep) = if *c0 == 0.0 {
        (path0.clone(), path1.clone(), *c0, *c1)
    } else {
        (path1.clone(), path0.clone(), *c1, *c0)
    };
    let mid = 0.5 * (min + max);
    let half = 0.5 * (max - min);
    let normalized_half = half / c_dep.abs();
    let normalized_mid = (mid / c_dep).abs();
    if !normalized_half.is_finite()
        || !normalized_mid.is_finite()
        || normalized_half > TENDON_NARROW_HALF_WIDTH * normalized_mid.max(1.0)
    {
        return None;
    }
    Some(ParsedTendon {
        lead_path,
        dep_path,
        c_lead,
        c_dep,
        mid,
    })
}

fn state_position(
    states: &BTreeMap<FeatureId, Vec<(Option<String>, f64)>>,
    feature_id: &FeatureId,
    freedom: DriveAxis,
    motion: &JointMotion,
) -> Option<f64> {
    let entries = states.get(feature_id)?;
    let is_rot = freedom.is_rotation();
    for (instance, position) in entries {
        let Some(instance) = instance.as_deref() else {
            continue;
        };
        if let Some(axis) = crate::joint::drive_axis(instance) {
            if axis == freedom {
                return Some(*position);
            }
        }
        if single_dof(motion) == Some(freedom)
            && axis_freedom(instance).is_some_and(|kind| (kind == Freedom::Angular) == is_rot)
        {
            return Some(*position);
        }
    }
    None
}

fn pick_bodies(
    leader: &[Option<String>; 2],
    follower: &[Option<String>; 2],
) -> [Option<String>; 2] {
    let pick = |own: &[Option<String>; 2], other: &[Option<String>; 2]| {
        if own[1].is_some() && own[1] != other[1] {
            own[1].clone()
        } else if own[0].is_some() && own[0] != other[1] {
            own[0].clone()
        } else {
            own[1].clone().or_else(|| own[0].clone())
        }
    };
    [pick(leader, follower), pick(follower, leader)]
}

impl crate::model::Builder<'_, '_, '_, '_> {
    fn skip_tendon(&mut self) {
        let entry = self
            .tallies
            .skipped_types
            .entry("MjcTendon".to_owned())
            .or_default();
        if let Some(next) = entry.checked_add(1) {
            *entry = next;
        }
    }

    /// Reads `NewtonMimicAPI`, `PhysxMimicJointAPI`, and narrow-range fixed
    /// `MjcTendon` prims into neutral `Coupling::Linear` features,
    /// deduplicating agreeing couplings and reporting disagreements.
    pub(in crate::model) fn couplings(&mut self) -> Result<(), cadmpeg_core::CodecError> {
        let tendons = std::mem::take(&mut self.pending_tendons);
        if self.ctx.depth() < DecodeDepth::Design {
            for path in tendons {
                let mut local_issues = Issues::default();
                let valid = self
                    .stage
                    .find(&path)
                    .and_then(|prim| parse_fixed_tendon(prim, &mut local_issues))
                    .is_some_and(|parsed| {
                        [&parsed.lead_path, &parsed.dep_path]
                            .into_iter()
                            .all(|target| {
                                self.admitted_joints.contains(target)
                                    && self
                                        .stage
                                        .find(target)
                                        .and_then(Prim::type_name)
                                        .and_then(JointType::of)
                                        .is_some_and(|kind| {
                                            matches!(
                                                kind,
                                                JointType::Revolute
                                                    | JointType::Prismatic
                                                    | JointType::Generic
                                            )
                                        })
                            })
                    });
                if valid {
                    self.design_beyond_depth = true;
                } else {
                    self.skip_tendon();
                }
            }
            return Ok(());
        }

        let feature_paths: BTreeMap<FeatureId, String> = self
            .joint_paths
            .iter()
            .map(|(path, id)| (id.clone(), path.clone()))
            .collect();
        let motions: BTreeMap<FeatureId, JointMotion> = self
            .ir
            .design
            .features
            .iter()
            .filter_map(|feature| {
                let FeatureOperation::Joint(joint) = &feature.definition.operation else {
                    return None;
                };
                let JointKind::Motion { motion, .. } = &joint.kind else {
                    return None;
                };
                Some((feature.id.clone(), motion.clone()))
            })
            .collect();

        // Collect PhysicsJointStateAPI positions for start-coordinate offsets of
        // gear and rack-and-pinion couplings.
        let mut joint_states: BTreeMap<FeatureId, Vec<(Option<String>, f64)>> = BTreeMap::new();
        for settings in &self.ir.model.solver_settings {
            let (base, instance) = split(&settings.schema);
            if base != "PhysicsJointStateAPI" {
                continue;
            }
            let SolverTarget::Joint { joint } = &settings.target.entity else {
                continue;
            };
            let position = settings
                .values
                .iter()
                .find_map(|(name, value)| match value {
                    SolverValue::Real { value, .. } if name.ends_with(":position") => {
                        Some(value.get())
                    }
                    _ => None,
                });
            if let Some(position) = position {
                joint_states
                    .entry(joint.clone())
                    .or_default()
                    .push((instance.map(str::to_owned), position));
            }
        }

        // Index existing PhysxPhysicsGearJoint / PhysxPhysicsRackAndPinionJoint
        // features as the highest-priority baseline for deduplication.
        let mut existing: BTreeMap<PairKey, StatedRelation> = BTreeMap::new();
        {
            let couplings = Couplings::new(self.ir);
            let sides = JointSides::new(self.ir);
            for feature in &self.ir.design.features {
                let FeatureOperation::Joint(joint) = &feature.definition.operation else {
                    continue;
                };
                let JointKind::Coupling { coupling, .. } = &joint.kind else {
                    continue;
                };
                if !matches!(
                    coupling,
                    Coupling::Gear { .. } | Coupling::RackPinion { .. }
                ) {
                    continue;
                }
                let Some(coupled) = couplings.of(feature) else {
                    continue;
                };
                let (first_end, second_end, rate) = match coupled.rate {
                    Some(rate) => (coupled.ends[0], coupled.ends[1], rate),
                    None => match coupling {
                        Coupling::RackPinion {
                            ratio: Some(Dimension::Literal(ratio)),
                            ..
                        } if ratio.get() == 0.0 => (coupled.ends[1], coupled.ends[0], 0.0),
                        _ => continue,
                    },
                };
                let start = |end: cadmpeg_ir::queries::followers::Coordinate<'_>| {
                    let motion = motions.get(&end.feature.id);
                    motion
                        .and_then(|motion| {
                            state_position(&joint_states, &end.feature.id, end.freedom, motion)
                        })
                        .or_else(|| sides.coordinate(end.feature, end.joint, end.freedom))
                        .unwrap_or(0.0)
                };
                let offset = start(second_end) - rate * start(first_end);
                if !rate.is_finite() || !offset.is_finite() {
                    continue;
                }
                let relation = StatedRelation {
                    first: (first_end.feature.id.clone(), first_end.freedom),
                    second: (second_end.feature.id.clone(), second_end.freedom),
                    rate: normalize_zero(rate),
                    offset: normalize_zero(offset),
                    enabled: feature.suppressed != Some(Dimension::Literal(true)),
                    source: feature_paths
                        .get(&feature.id)
                        .cloned()
                        .unwrap_or_else(|| feature.id.to_string()),
                };
                let key = pair_key(&relation.first, &relation.second);
                if let Some(prior) = existing.get(&key) {
                    if !relations_agree(prior, &relation) {
                        self.tallies.coupling_conflicts.push(format!(
                            "{} disagrees with {}",
                            relation.source, prior.source
                        ));
                    }
                } else {
                    existing.insert(key, relation);
                }
            }
        }

        // Gather candidates from NewtonMimicAPI, then PhysxMimicJointAPI, then MjcTendon.
        let mut candidates = Vec::new();
        for target_base in ["NewtonMimicAPI", "PhysxMimicJointAPI"] {
            for settings in &self.ir.model.solver_settings {
                let (base, instance) = split(&settings.schema);
                if base != target_base {
                    continue;
                }
                let SolverTarget::Joint { joint: follower_id } = &settings.target.entity else {
                    continue;
                };
                let Some(follower_path) = feature_paths.get(follower_id) else {
                    continue;
                };
                let Some(follower_prim) = self.stage.find(follower_path) else {
                    continue;
                };
                let Some(follower_motion) = motions.get(follower_id) else {
                    continue;
                };
                let (rel_name, rate_attr, offset_attr, is_physx) = if base == "NewtonMimicAPI" {
                    (
                        "newton:mimicJoint".to_owned(),
                        "newton:mimicCoef1".to_owned(),
                        "newton:mimicCoef0".to_owned(),
                        false,
                    )
                } else {
                    let Some(instance) = instance else {
                        continue;
                    };
                    (
                        format!("physxMimicJoint:{instance}:referenceJoint"),
                        format!("physxMimicJoint:{instance}:gearing"),
                        format!("physxMimicJoint:{instance}:offset"),
                        true,
                    )
                };
                let (targets, unmapped) = follower_prim.relationship_targets_checked(&rel_name);
                if unmapped || targets.len() != 1 {
                    continue;
                }
                let Some(SolverValue::Targets { targets }) = settings.values.get(&rel_name) else {
                    continue;
                };
                let [target] = targets.as_slice() else {
                    continue;
                };
                let SolverTarget::Joint { joint: leader_id } = &target.entity else {
                    continue;
                };
                if leader_id == follower_id {
                    self.tallies
                        .joint_properties
                        .push(format!("{follower_path}: {rel_name} (self-reference)"));
                    continue;
                }
                let Some(leader_motion) = motions.get(leader_id) else {
                    continue;
                };
                let (follower_axis, leader_axis) = if is_physx {
                    let Some(follower_axis) = resolve_axis(follower_motion, instance) else {
                        continue;
                    };
                    let ref_axis_attr = format!(
                        "physxMimicJoint:{}:referenceJointAxis",
                        instance.unwrap_or_default()
                    );
                    let ref_axis = match settings.values.get(&ref_axis_attr) {
                        Some(SolverValue::Token { value }) => Some(value.as_str()),
                        _ => None,
                    };
                    if follower_prim.has_attribute(&ref_axis_attr) && ref_axis.is_none() {
                        continue;
                    }
                    let leader_axis = match ref_axis {
                        Some(stated) => resolve_axis(leader_motion, Some(stated)),
                        None => single_dof(leader_motion).or_else(|| {
                            (leader_motion.leaves(DriveAxis::Rotation { axis: FrameAxis::Z })
                                == Some(true))
                            .then_some(DriveAxis::Rotation { axis: FrameAxis::Z })
                        }),
                    };
                    let Some(leader_axis) = leader_axis else {
                        continue;
                    };
                    (follower_axis, leader_axis)
                } else {
                    let (Some(follower_axis), Some(leader_axis)) =
                        (single_dof(follower_motion), single_dof(leader_motion))
                    else {
                        continue;
                    };
                    (follower_axis, leader_axis)
                };
                let raw_rate = if follower_prim.has_attribute(&rate_attr) {
                    match settings.values.get(&rate_attr) {
                        Some(SolverValue::Real { value, .. }) => value.get(),
                        _ => continue,
                    }
                } else {
                    let dim_of = |axis: DriveAxis| {
                        if axis.is_rotation() {
                            DEGREES
                        } else {
                            DISTANCE
                        }
                    };
                    let Some(dim) = dim_of(follower_axis).over(dim_of(leader_axis)) else {
                        continue;
                    };
                    self.physx_factor(dim)
                };
                let raw_offset = if follower_prim.has_attribute(&offset_attr) {
                    match settings.values.get(&offset_attr) {
                        Some(SolverValue::Real { value, .. }) => value.get(),
                        _ => continue,
                    }
                } else {
                    0.0
                };
                let (rate, offset) = if is_physx {
                    (-raw_rate, -raw_offset)
                } else {
                    (raw_rate, raw_offset)
                };
                if !rate.is_finite() || !offset.is_finite() {
                    continue;
                }
                let enabled = if is_physx {
                    true
                } else if follower_prim.has_attribute("newton:mimicEnabled") {
                    match settings.values.get("newton:mimicEnabled") {
                        Some(SolverValue::Bool { value }) => *value,
                        _ => continue,
                    }
                } else {
                    true
                };
                candidates.push(Candidate {
                    relation: StatedRelation {
                        first: (leader_id.clone(), leader_axis),
                        second: (follower_id.clone(), follower_axis),
                        rate: normalize_zero(rate),
                        offset: normalize_zero(offset),
                        enabled,
                        source: format!("{follower_path}.{}", settings.schema),
                    },
                    feature_id: crate::ids::joint_feature(&format!(
                        "{follower_path}.{}",
                        settings.schema
                    )),
                    name: Some(format!("{}_mimic", follower_prim.display_name())),
                    prim_path: follower_path.clone(),
                });
            }
        }

        // Parse MjcTendon prims.
        for path in tendons {
            let Some(prim) = self.stage.find(&path) else {
                continue;
            };
            let mut local_issues = Issues::default();
            let Some(parsed) = parse_fixed_tendon(prim, &mut local_issues) else {
                self.skip_tendon();
                continue;
            };
            let resolved = (|| {
                let leader_id = self.joint_paths.get(&parsed.lead_path)?.clone();
                let follower_id = self.joint_paths.get(&parsed.dep_path)?.clone();
                if leader_id == follower_id {
                    return None;
                }
                let leader_axis = single_dof(motions.get(&leader_id)?)?;
                let follower_axis = single_dof(motions.get(&follower_id)?)?;
                let u_lead = if leader_axis.is_rotation() {
                    1.0
                } else {
                    self.scale
                };
                let u_dep = if follower_axis.is_rotation() {
                    1.0
                } else {
                    self.scale
                };
                let rate = normalize_zero(-(parsed.c_lead / parsed.c_dep) * (u_dep / u_lead));
                let offset = normalize_zero((parsed.mid / parsed.c_dep) * u_dep);
                if !rate.is_finite() || !offset.is_finite() {
                    return None;
                }
                Some((
                    leader_id,
                    leader_axis,
                    follower_id,
                    follower_axis,
                    rate,
                    offset,
                ))
            })();
            let Some((leader_id, leader_axis, follower_id, follower_axis, rate, offset)) = resolved
            else {
                self.skip_tendon();
                continue;
            };
            self.issues.extend(local_issues);
            self.tallies.schemas(prim, |_| false);
            for prop in prim.property_names() {
                if !TENDON_PROPERTIES.contains(&prop) {
                    self.tallies
                        .solver_properties
                        .push(format!("{path}.{prop}"));
                }
            }
            candidates.push(Candidate {
                relation: StatedRelation {
                    first: (leader_id, leader_axis),
                    second: (follower_id, follower_axis),
                    rate,
                    offset,
                    enabled: true,
                    source: path.clone(),
                },
                feature_id: crate::ids::joint_feature(&path),
                name: Some(prim.display_name().to_owned()),
                prim_path: path,
            });
        }

        if candidates.is_empty() {
            return Ok(());
        }

        let placements = Placements::new(
            &self.ir.model.product_definitions,
            &self.ir.model.occurrences,
        );
        let occurrences: BTreeMap<_, _> = self
            .ir
            .model
            .occurrences
            .iter()
            .map(|occurrence| (&occurrence.id, occurrence))
            .collect();

        let mut features_to_add = Vec::new();
        for candidate in candidates {
            let key = pair_key(&candidate.relation.first, &candidate.relation.second);
            if let Some(prior) = existing.get(&key) {
                if !relations_agree(prior, &candidate.relation) {
                    self.tallies.coupling_conflicts.push(format!(
                        "{} disagrees with {}",
                        candidate.relation.source, prior.source
                    ));
                }
                continue;
            }
            let (Some(ratio), Some(offset)) = (
                FiniteReal::new(candidate.relation.rate),
                FiniteReal::new(candidate.relation.offset),
            ) else {
                continue;
            };
            let leader_bodies = self
                .joint_bodies
                .get(&candidate.relation.first.0)
                .cloned()
                .unwrap_or([None, None]);
            let follower_bodies = self
                .joint_bodies
                .get(&candidate.relation.second.0)
                .cloned()
                .unwrap_or([None, None]);
            let bodies = pick_bodies(&leader_bodies, &follower_bodies);
            let (component, routes) =
                joint_component(&placements, &occurrences, &candidate.prim_path, &bodies)
                    .unwrap_or_else(|| (crate::ids::stage(), [None, None]));
            let [first_route, second_route] = routes;
            let sides = [
                crate::joint::Side {
                    body: first_route,
                    frame: Transform::identity(),
                },
                crate::joint::Side {
                    body: second_route,
                    frame: Transform::identity(),
                },
            ];
            let Some(joint) = crate::joint::linear_coupling(
                sides,
                [
                    candidate.relation.first.0.clone(),
                    candidate.relation.second.0.clone(),
                ],
                [candidate.relation.first.1, candidate.relation.second.1],
                ratio,
                offset,
            ) else {
                continue;
            };
            existing.insert(key, candidate.relation.clone());
            features_to_add.push(Feature {
                name: candidate.name,
                suppressed: Some(Dimension::Literal(!candidate.relation.enabled)),
                component: Some(component),
                ..Feature::new(
                    candidate.feature_id,
                    FeatureDefinition::new(FeatureOperation::Joint(Box::new(joint))),
                )
            });
        }
        drop(occurrences);
        drop(placements);

        for feature in features_to_add {
            self.ir.design.features.push(feature);
            self.admit("usd_joint_feature")?;
        }
        Ok(())
    }
}
