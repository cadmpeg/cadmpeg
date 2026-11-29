// SPDX-License-Identifier: Apache-2.0
//! The physical records of a composed layer (spec §16).
//!
//! Masses are scaled by `kilogramsPerUnit`, lengths to millimetres, and
//! angles from degrees to radians. An assembly joint's frame is turned so
//! that its z axis is the joint axis. At design depth each joint is also a
//! design `Joint` feature on the joint's local frames (`crate::joint`).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::design::container::{Container, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};

use cadmpeg_ir::features::geometry::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::physics::{
    Articulation, Collider, ColliderShape, MassProperties, PhysicalMaterial, PhysicsTarget,
    PrincipalInertia, RigidBody,
};
use cadmpeg_ir::products::{
    self, AssemblyJoint, DriveAxis, DriveMode, FrameAxis, JointConnector, JointDrive, JointId,
    JointLimits, JointOperand, PairedJointKind,
};
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal, NonZeroReal, PositiveReal};
use cadmpeg_ir::transform::Transform;

use cadmpeg_ir::physics::solver::SolverTarget;

use cadmpeg_ir::unknown::part::{dropped_with, Cause, GivenUpRecord};

use crate::schema::physics::{Drive, JointData, JointType, Limit};
use crate::schema::physx::Holder;
use crate::schema::xform::{compose, quaternion, Affine};
use crate::stage::Prim;

/// The record whose physics a prim's physics schemas describe: the body of
/// its definition, the mesh that is its definition's geometry, or the
/// occurrence of the prim.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PhysicsOwner {
    Body,
    Mesh,
    Occurrence,
}

/// A joint prim collected for the pass after the traversal.
pub(super) struct PendingJoint {
    pub(super) path: String,
    pub(super) data: JointData,
}

/// Why the decoder leaves a joint prim out of the document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum JointRejection {
    /// A joint frame is not a finite rigid transform.
    FrameMalformed,
    /// A body relationship names a prim that is not a transferred
    /// occurrence.
    BodyNotTransferred,
    /// A body relationship names a path that is no prim of a stage that the
    /// decoder composed whole (spec §16.4).
    BodyAbsent,
    /// Both body relationships are empty, so each side is the world.
    NoBody,
    /// A coupling relationship targets no joint that the decoder adds.
    CouplingUnresolved,
    /// A coupling relationship names no prim in a fully composed stage.
    CoupledPrimAbsent,
}

impl JointRejection {
    /// The cause, as the predicate of one joint.
    const fn one(self) -> &'static str {
        match self {
            Self::FrameMalformed => "has a malformed frame",
            Self::BodyNotTransferred => "names a body that is not a transferred prim",
            Self::BodyAbsent => "names a body that is no prim of the stage",
            Self::NoBody => "names no body",
            Self::CouplingUnresolved => "couples a joint that is not a transferred joint",
            Self::CoupledPrimAbsent => "couples a path that is no prim of the stage",
        }
    }

    /// The cause of the joint's give-up: unreadable where the joint breaks
    /// §16.4.
    const fn cause(self) -> Cause {
        match self {
            Self::BodyAbsent | Self::CoupledPrimAbsent => Cause::Unreadable,
            Self::FrameMalformed
            | Self::BodyNotTransferred
            | Self::NoBody
            | Self::CouplingUnresolved => Cause::Undecoded,
        }
    }
}

fn frame_axis(letter: char) -> FrameAxis {
    match letter {
        'X' => FrameAxis::X,
        'Y' => FrameAxis::Y,
        _ => FrameAxis::Z,
    }
}

impl super::Builder<'_, '_, '_, '_> {
    /// The joint frame of one side, in millimetres, turned to `alignment`.
    fn joint_frame(&self, data: &JointData, side: usize, alignment: &Affine) -> Option<Transform> {
        let mut rotation = quaternion(data.rotations[side])?;
        rotation = compose(&rotation, alignment);
        for (row, value) in rotation.iter_mut().zip(data.positions[side]) {
            row[3] = value;
        }
        self.transform(&rotation)
    }

    /// Collects the joints and physics scenes of the subtree at `index`,
    /// which has no occurrences; `world` is the composed transform of its
    /// parent.
    pub(super) fn collect_unplaced(
        &mut self,
        index: usize,
        world: &Affine,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let stage = self.stage;
        let Some(prim) = stage.prims.get(index) else {
            return Ok(());
        };
        if super::physx::is_scene_type(prim.type_name()) {
            return self.scene(prim);
        }
        if let Some(kind) = prim.type_name().and_then(JointType::of) {
            let data = crate::schema::physics::joint(prim, kind, &mut self.issues);
            self.pending_joints.push(PendingJoint {
                path: prim.path.clone(),
                data,
            });
            return Ok(());
        }
        let local = crate::schema::xform::local_transform(prim, &mut self.issues)
            .map_or(crate::schema::xform::IDENTITY, |local| local.matrix);
        let world = compose(world, &local);
        for child in prim.children.clone() {
            self.collect_unplaced(child, &world)?;
        }
        Ok(())
    }

    /// Reads the physics API schemas of the prim of occurrence `path`, which
    /// defines `key` whose geometry is `owner`.
    pub(super) fn physics_apis(
        &mut self,
        prim: &Prim<'_>,
        key: &str,
        owner: PhysicsOwner,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let schemas = prim.api_schemas();
        let occurrence = PhysicsTarget::Occurrence {
            occurrence: crate::ids::occurrence(&prim.path),
        };
        for name in crate::schema::physics::unread_body_properties(prim) {
            self.tallies
                .physics_properties
                .push(format!("{}.{name}", prim.path));
        }
        if schemas.contains("PhysicsRigidBodyAPI") {
            let data = crate::schema::physics::rigid_body(prim, &mut self.issues);
            self.ir.model.rigid_bodies.push(RigidBody {
                id: crate::ids::rigid_body(&prim.path),
                target: occurrence.clone().into(),
                kinematic: data.kinematic,
                enabled: data.enabled,
                linear_velocity: data.velocity.and_then(|[x, y, z]| {
                    FiniteVector3::new(Vector3::new(x * self.scale, y * self.scale, z * self.scale))
                }),
                angular_velocity: data.angular_velocity.and_then(|[x, y, z]| {
                    FiniteVector3::new(Vector3::new(x.to_radians(), y.to_radians(), z.to_radians()))
                }),
                starts_asleep: data.starts_asleep,
                native_ref: Some(prim.path.clone()),
            });
            self.admit("usd_rigid_body")?;
        }
        if schemas.contains("PhysicsArticulationRootAPI") {
            self.ir.model.articulations.push(Articulation {
                id: crate::ids::articulation(&prim.path),
                root: occurrence.clone().into(),
                native_ref: Some(prim.path.clone()),
            });
            self.admit("usd_articulation")?;
        }
        if schemas.contains("PhysicsMassAPI") {
            let data = crate::schema::physics::mass(prim, &mut self.issues);
            let kilograms = self.kilograms_per_unit;
            let density = |value: f64| value * kilograms / self.scale.powi(3);
            let inertia = data.diagonal_inertia.and_then(|moments| {
                let factor = kilograms * self.scale * self.scale;
                let moments = [0, 1, 2]
                    .map(|axis| NonNegativeReal::new(moments[axis] * factor))
                    .into_iter()
                    .collect::<Option<Vec<_>>>()?;
                let axes = data
                    .principal_axes
                    .filter(|axes| *axes != [1.0, 0.0, 0.0, 0.0])
                    .and_then(quaternion)
                    .and_then(Transform::affine);
                Some(PrincipalInertia {
                    moments: [moments[0], moments[1], moments[2]],
                    axes,
                })
            });
            self.ir.model.mass_properties.push(MassProperties {
                id: crate::ids::mass_properties(&prim.path),
                target: occurrence.clone().into(),
                mass: data
                    .mass
                    .and_then(|value| PositiveReal::new(value * kilograms)),
                density: data
                    .density
                    .and_then(|value| PositiveReal::new(density(value))),
                center_of_mass: data.center_of_mass.and_then(|[x, y, z]| {
                    FinitePoint3::new(Point3::new(x * self.scale, y * self.scale, z * self.scale))
                }),
                inertia,
                material: None,
                native_ref: Some(prim.path.clone()),
            });
            self.admit("usd_mass")?;
        }
        if schemas.contains("PhysicsCollisionAPI") {
            self.collider(prim, key, owner)?;
        } else {
            let target = match owner {
                PhysicsOwner::Body => SolverTarget::Body {
                    body: crate::ids::body(key),
                },
                PhysicsOwner::Mesh => SolverTarget::Definition {
                    definition: crate::ids::definition(key),
                },
                PhysicsOwner::Occurrence => SolverTarget::Occurrence {
                    occurrence: crate::ids::occurrence(&prim.path),
                },
            };
            self.physx(prim, &[Holder::Collision], Some(&target), None);
        }
        let articulation = if schemas.contains("PhysicsArticulationRootAPI") {
            SolverTarget::Articulation {
                articulation: crate::ids::articulation(&prim.path),
            }
        } else {
            SolverTarget::Occurrence {
                occurrence: crate::ids::occurrence(&prim.path),
            }
        };
        self.physx(prim, &[Holder::Articulation], Some(&articulation), None);
        self.physx(
            prim,
            &[Holder::Body],
            Some(&SolverTarget::Occurrence {
                occurrence: crate::ids::occurrence(&prim.path),
            }),
            None,
        );
        Ok(())
    }

    /// Reads the collision schemas of `prim`: a collider of the body or the
    /// mesh of definition `key` where `owner` names one, and of the occurrence
    /// of `prim` otherwise.
    pub(super) fn collider(
        &mut self,
        prim: &Prim<'_>,
        key: &str,
        owner: PhysicsOwner,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let occurrence = PhysicsTarget::Occurrence {
            occurrence: crate::ids::occurrence(&prim.path),
        };
        let data = crate::schema::physics::collision(prim, &mut self.issues);
        let shape = match data.approximation.as_deref() {
            None | Some("none") => ColliderShape::Exact,
            Some("convexHull") => ColliderShape::ConvexHull,
            Some("convexDecomposition") => ColliderShape::ConvexDecomposition,
            Some("boundingCube") => ColliderShape::BoundingBox,
            Some("boundingSphere") => ColliderShape::BoundingSphere,
            Some("meshSimplification") => ColliderShape::Simplified,
            Some(other) => ColliderShape::Native {
                name: other.to_owned(),
            },
        };
        let material = self.physics_material(prim)?;
        let (id, target) = match owner {
            PhysicsOwner::Body => (
                crate::ids::collider(key),
                PhysicsTarget::Body {
                    body: crate::ids::body(key),
                },
            ),
            PhysicsOwner::Mesh => (
                crate::ids::collider(key),
                PhysicsTarget::Definition {
                    definition: crate::ids::definition(key),
                },
            ),
            PhysicsOwner::Occurrence => (crate::ids::collider(&prim.path), occurrence),
        };
        if !self
            .ir
            .model
            .colliders
            .iter()
            .any(|collider| collider.id == id)
        {
            self.ir.model.colliders.push(Collider {
                id: id.clone(),
                target: target.into(),
                shape,
                enabled: data.enabled,
                material,
                native_ref: Some(prim.path.clone()),
            });
            self.admit("usd_collider")?;
            self.physx(
                prim,
                &[Holder::Collision],
                Some(&SolverTarget::Collider { collider: id }),
                None,
            );
        }
        Ok(())
    }

    /// The joints that a coupling joint names, when each relationship names
    /// one joint that was added.
    fn coupled_joints(&self, coupled: &[Option<String>]) -> Option<Vec<JointId>> {
        coupled
            .iter()
            .map(|target| {
                let id = crate::ids::joint(target.as_deref()?);
                self.ir
                    .model
                    .assembly_joints
                    .iter()
                    .any(|joint| joint.id == id)
                    .then_some(id)
            })
            .collect()
    }

    fn reject_joint(
        &mut self,
        id: JointId,
        rejection: JointRejection,
        rejected: &mut BTreeSet<JointId>,
    ) {
        self.tallies.given_up.push(GivenUpRecord::new(
            &id,
            rejection.cause(),
            format_args!("the joint {}", rejection.one()),
        ));
        rejected.insert(id);
    }

    /// The physics material that `prim` binds: its physics-purpose binding,
    /// or its all-purpose binding, when that material applies
    /// `PhysicsMaterialAPI`.
    fn physics_material(
        &mut self,
        prim: &Prim<'_>,
    ) -> Result<Option<cadmpeg_ir::ids::PhysicalMaterialId>, cadmpeg_core::CodecError> {
        let targets = {
            let physics = prim.relationship_targets("material:binding:physics");
            if physics.is_empty() {
                prim.relationship_targets("material:binding")
            } else {
                physics
            }
        };
        let stage = self.stage;
        let Some(material) = targets
            .first()
            .and_then(|path| stage.find(path))
            .filter(|material| material.api_schemas().contains("PhysicsMaterialAPI"))
        else {
            return Ok(None);
        };
        let id = crate::ids::physical_material(&material.path);
        if self.physical_materials.insert(material.path.clone()) {
            let data = crate::schema::physics::material(material, &mut self.issues);
            let density = data
                .density
                .map(|value| value * self.kilograms_per_unit / self.scale.powi(3));
            self.ir.model.physical_materials.push(PhysicalMaterial {
                id: id.clone(),
                name: Some(material.name.clone()),
                density: density.and_then(PositiveReal::new),
                static_friction: data.static_friction.and_then(NonNegativeReal::new),
                dynamic_friction: data.dynamic_friction.and_then(NonNegativeReal::new),
                restitution: data.restitution.and_then(NonNegativeReal::new),
                native_ref: Some(material.path.clone()),
            });
            self.admit("usd_physical_material")?;
            self.physx(
                material,
                &[Holder::Material],
                Some(&SolverTarget::PhysicalMaterial {
                    material: id.clone(),
                }),
                None,
            );
        }
        Ok(Some(id))
    }

    /// One drive in IR units, or `None` when the joint type has no degree of
    /// freedom for its instance.
    fn drive(&self, kind: JointType, drive: &Drive) -> Option<JointDrive> {
        let axis = match (kind, drive.instance.as_str()) {
            (JointType::Revolute, "angular") => DriveAxis::Rotation { axis: FrameAxis::Z },
            (JointType::Prismatic, "linear") => DriveAxis::Translation { axis: FrameAxis::Z },
            (JointType::Generic, instance) => {
                let letter = instance.chars().last()?;
                match instance.get(..instance.len() - 1)? {
                    "trans" => DriveAxis::Translation {
                        axis: frame_axis(letter),
                    },
                    "rot" => DriveAxis::Rotation {
                        axis: frame_axis(letter),
                    },
                    _ => return None,
                }
            }
            _ => return None,
        };
        let millimetres = self.scale;
        let kilograms = self.kilograms_per_unit;
        let degrees = 180.0 / std::f64::consts::PI;
        // Angular drives state torques per degree; linear drives forces per
        // scene length. Coefficients are in kilograms, millimetres, seconds,
        // and radians.
        let (position, response, limit) = match axis {
            DriveAxis::Rotation { .. } => (
                1.0 / degrees,
                kilograms * millimetres * millimetres * degrees,
                kilograms * millimetres * millimetres,
            ),
            DriveAxis::Translation { .. } => (self.scale, kilograms, kilograms * millimetres),
        };
        Some(JointDrive {
            axis,
            mode: if drive.acceleration {
                DriveMode::Acceleration
            } else {
                DriveMode::Force
            },
            target_position: drive
                .target_position
                .and_then(|value| FiniteReal::new(value * position)),
            target_velocity: drive
                .target_velocity
                .and_then(|value| FiniteReal::new(value * position)),
            stiffness: drive
                .stiffness
                .and_then(|value| NonNegativeReal::new(value * response)),
            damping: drive
                .damping
                .and_then(|value| NonNegativeReal::new(value * response)),
            max_force: drive
                .max_force
                .and_then(|value| PositiveReal::new(value * limit)),
        })
    }

    /// Adds the joints collected during the traversal.
    pub(super) fn joints(
        &mut self,
        pending: Vec<PendingJoint>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let occurrences: BTreeSet<String> = self
            .ir
            .model
            .occurrences
            .iter()
            .map(|occurrence| occurrence.id.to_string())
            .collect();
        // A coupling joint names the joints it couples, so it is added after
        // them.
        let mut pending = pending;
        pending.sort_by_key(|joint| {
            matches!(joint.data.kind, JointType::Gear | JointType::RackPinion)
        });
        // The joints left out so far.
        let mut rejected = BTreeSet::new();
        for PendingJoint { path, data } in pending {
            let alignment = match data.kind {
                JointType::Revolute | JointType::Prismatic => {
                    crate::joint::alignment(crate::joint::source_axis(data.axis))
                }
                _ => crate::schema::xform::IDENTITY,
            };
            let id = crate::ids::joint(&path);
            let mut connectors = Vec::new();
            let mut rejection = None;
            for side in 0..2 {
                let Some(frame) = self.joint_frame(&data, side, &alignment) else {
                    rejection = Some(JointRejection::FrameMalformed);
                    break;
                };
                let operand = match &data.bodies[side] {
                    Some(body) => {
                        let occurrence = crate::ids::occurrence(body);
                        if !occurrences.contains(occurrence.as_str()) {
                            rejection = Some(if self.stage.holds_no_prim(body) {
                                JointRejection::BodyAbsent
                            } else {
                                JointRejection::BodyNotTransferred
                            });
                            break;
                        }
                        Some(JointOperand::occurrence(
                            occurrence,
                            body.clone(),
                            Vec::new(),
                        ))
                    }
                    None => None,
                };
                connectors.push((operand, frame));
            }
            let rejection = rejection.or_else(|| {
                connectors
                    .iter()
                    .all(|(operand, _)| operand.is_none())
                    .then_some(JointRejection::NoBody)
            });
            if let Some(rejection) = rejection {
                self.reject_joint(id, rejection, &mut rejected);
                continue;
            }
            // A coupling needs each joint it couples.
            let mut coupled_joints = Vec::new();
            if matches!(data.kind, JointType::Gear | JointType::RackPinion) {
                if let Some(needed) = data
                    .coupled
                    .iter()
                    .flatten()
                    .map(|target| crate::ids::joint(target))
                    .find(|target| rejected.contains(target))
                {
                    self.tallies.dependents.push(dropped_with(&id, &needed));
                    rejected.insert(id);
                    continue;
                }
                let Some(ids) = self.coupled_joints(&data.coupled) else {
                    let rejection = if data
                        .coupled
                        .iter()
                        .flatten()
                        .any(|target| self.stage.holds_no_prim(target))
                    {
                        JointRejection::CoupledPrimAbsent
                    } else {
                        JointRejection::CouplingUnresolved
                    };
                    self.reject_joint(id, rejection, &mut rejected);
                    continue;
                };
                coupled_joints = ids;
            }
            let connector = |(operand, frame): (Option<JointOperand>, Transform)| JointConnector {
                operand: operand.unwrap_or_else(|| JointOperand::root("/", Vec::new())),
                frame,
                detached: false,
            };
            let degrees = |value: f64| value.to_radians();
            let limits = |lower: Option<f64>, upper: Option<f64>, factor: &dyn Fn(f64) -> f64| {
                JointLimits::new(lower.map(factor), upper.map(factor))
            };
            let scale = self.scale;
            let generic = (data.kind == JointType::Generic)
                .then(|| generic_kind(&data.limits, scale))
                .flatten();
            let mut joint = match data.kind {
                JointType::Fixed if connectors.iter().any(|(operand, _)| operand.is_none()) => {
                    let (grounded, world): (Vec<_>, Vec<_>) = connectors
                        .into_iter()
                        .partition(|(operand, _)| operand.is_some());
                    let world = world.into_iter().next().map(|(_, frame)| frame);
                    let Some(grounded) = grounded.into_iter().next() else {
                        continue;
                    };
                    AssemblyJoint::grounded(id, connector(grounded), world)
                }
                kind => {
                    let paired = match kind {
                        JointType::Fixed => PairedJointKind::Fixed {
                            angle: None,
                            translation_offset: None,
                            angular_limits: None,
                            linear_limits: None,
                        },
                        JointType::Revolute => PairedJointKind::Revolute {
                            angle: None,
                            angular_limits: limits(data.lower, data.upper, &degrees),
                        },
                        JointType::Prismatic => PairedJointKind::Slider {
                            distance: None,
                            translation_offset: None,
                            linear_limits: limits(data.lower, data.upper, &|value| value * scale),
                        },
                        JointType::Spherical => PairedJointKind::Ball {},
                        JointType::Distance => PairedJointKind::Distance {
                            distance: data
                                .max_distance
                                .and_then(|value| FiniteReal::new(value * scale)),
                        },
                        JointType::Gear | JointType::RackPinion => {
                            if data.kind == JointType::Gear {
                                PairedJointKind::Gears {
                                    distance: None,
                                    distance2: None,
                                    ratio: data.ratio.and_then(|ratio| NonZeroReal::new(-ratio)),
                                    coupled_joints,
                                }
                            } else {
                                PairedJointKind::RackPinion {
                                    distance: None,
                                    distance2: None,
                                    ratio: data.ratio.and_then(|ratio| {
                                        NonZeroReal::new(ratio.to_radians() / scale)
                                    }),
                                    coupled_joints,
                                }
                            }
                        }
                        JointType::Generic => {
                            generic.clone().unwrap_or_else(|| PairedJointKind::Native {
                                name: "PhysicsJoint".to_owned(),
                                angle: None,
                                translation_offset: None,
                                distance: None,
                                distance2: None,
                                angular_limits: None,
                                linear_limits: None,
                            })
                        }
                    };
                    let mut iter = connectors.into_iter();
                    let (Some(first), Some(second)) = (iter.next(), iter.next()) else {
                        continue;
                    };
                    AssemblyJoint::paired(id, paired, [connector(first), connector(second)], None)
                }
            };
            joint.suppressed = !data.enabled;
            joint.native_ref = Some(path.clone());
            for drive in &data.drives {
                match self.drive(data.kind, drive) {
                    Some(drive) => joint.drives.push(drive),
                    None => self
                        .tallies
                        .joint_properties
                        .push(format!("{path}: drive {}", drive.instance)),
                }
            }
            let mut dropped = data.dropped.clone();
            if matches!(data.kind, JointType::Revolute | JointType::Prismatic)
                && matches!((data.lower, data.upper), (Some(lower), Some(upper)) if lower > upper)
            {
                dropped.push("physics:lowerLimit and physics:upperLimit (reversed)".to_owned());
            }
            if data.kind == JointType::Distance && data.min_distance.is_some() {
                dropped.push("physics:minDistance".to_owned());
            }
            let design = self.ctx.depth() >= DecodeDepth::Design;
            let feature = if design {
                let feature = self.joint_feature(&path, &data, &joint);
                if feature.is_none() {
                    self.tallies
                        .joint_properties
                        .push(format!("{path}: the design joint feature"));
                }
                feature
            } else {
                self.joints_beyond_depth = true;
                None
            };
            if feature.is_some() {
                dropped.retain(|name| {
                    !(data.real_options.iter().any(|(option, value)| {
                        let factor = if option.contains("coneAngle") {
                            std::f64::consts::PI / 180.0
                        } else if option == "physics:breakForce" {
                            self.kilograms_per_unit * self.scale
                        } else {
                            self.kilograms_per_unit * self.scale * self.scale
                        };
                        option == name && (value * factor).is_finite()
                    }) || data.bool_options.iter().any(|(option, _)| option == name)
                        || (data.cone_axis.is_some() && name == "physics:axis"))
                });
            }
            if generic.is_some() || (data.kind == JointType::Generic && feature.is_some()) {
                dropped.retain(|name| {
                    !["transX", "transY", "transZ", "rotX", "rotY", "rotZ"]
                        .into_iter()
                        .any(|dof| {
                            name == &format!("limit:{dof}:physics:low")
                                || name == &format!("limit:{dof}:physics:high")
                        })
                });
            } else if data.kind == JointType::Generic {
                dropped.push("the degrees of freedom of a generic joint".to_owned());
            }
            for property in dropped {
                self.tallies
                    .joint_properties
                    .push(format!("{path}: {property}"));
            }
            let joint_id = joint.id.clone();
            self.ir.model.assembly_joints.push(joint);
            self.admit("usd_joint")?;
            let target = feature.map(|feature| {
                self.joint_features.insert(joint_id, feature.clone());
                SolverTarget::Joint { joint: feature }
            });
            if target.is_some() {
                self.admit("usd_joint_feature")?;
            }
            if let Some(prim) = self.stage.find(&path).filter(|_| design) {
                self.physx(
                    prim,
                    &[Holder::Joint],
                    target.as_ref(),
                    Some(super::physx::joint_freedom(data.kind)),
                );
            }
        }
        self.joint_scope()
    }

    /// States the design joint feature of the joint prim at `path`, which
    /// restates `joint`, and returns its id. `None` where the joint's bodies
    /// have no occurrence path from one definition or the joint has no
    /// design form.
    fn joint_feature(
        &mut self,
        path: &str,
        data: &JointData,
        joint: &AssemblyJoint,
    ) -> Option<FeatureId> {
        let axis = match data.kind {
            JointType::Revolute | JointType::Prismatic => crate::joint::source_axis(data.axis),
            _ => cadmpeg_ir::design::construction::FrameAxis::Z,
        };
        let (component, routes) = self.joint_component(path, &data.bodies)?;
        let mut sides = Vec::new();
        for (side, body) in routes.into_iter().enumerate() {
            let frame = self.joint_frame(data, side, &crate::schema::xform::IDENTITY)?;
            sides.push(crate::joint::Side { body, frame });
        }
        let sides: [crate::joint::Side; 2] = sides.try_into().ok()?;
        let features = &self.joint_features;
        let mut design = crate::joint::design(joint, axis, sides, &|id| features.get(id).cloned())?;
        if data.kind == JointType::Generic {
            design.native_options.insert(
                cadmpeg_ir::codec_name!("usd:jointType"),
                cadmpeg_ir::design::options::NativeOption::Text(Dimension::Literal(
                    cadmpeg_core::text::NonBlankString::new("PhysicsJoint".to_owned())?,
                )),
            );
            if let cadmpeg_ir::design::ops::shared::JointKind::Motion { drives, .. } =
                &mut design.kind
            {
                design.kind =
                    crate::joint::generic_motion(&data.limits, self.scale, std::mem::take(drives));
            }
        }
        for (name, value) in &data.real_options {
            use cadmpeg_ir::design::options::NativeOption;
            let option = if name.contains("coneAngle") {
                cadmpeg_ir::scalar::Angle::new(value.to_radians())
                    .map(|value| NativeOption::Angle(Dimension::Literal(value)))
            } else {
                let factor = if name == "physics:breakForce" {
                    self.kilograms_per_unit * self.scale
                } else {
                    self.kilograms_per_unit * self.scale * self.scale
                };
                FiniteReal::new(value * factor)
                    .map(|value| NativeOption::Real(Dimension::Literal(value)))
            };
            if let (Some(key), Some(option)) = (
                cadmpeg_ir::design::names::CodecName::new(&cadmpeg_ir::codec_id!("usd"), name),
                option,
            ) {
                design.native_options.insert(key, option);
            }
        }
        if let Some(axis) = data.cone_axis {
            design.native_options.insert(
                cadmpeg_ir::codec_name!("usd:physics:axis"),
                cadmpeg_ir::design::options::NativeOption::Text(Dimension::Literal(
                    cadmpeg_core::text::NonBlankString::new(axis.to_owned())?,
                )),
            );
        }
        for (name, value) in &data.bool_options {
            if let Some(key) =
                cadmpeg_ir::design::names::CodecName::new(&cadmpeg_ir::codec_id!("usd"), name)
            {
                design.native_options.insert(
                    key,
                    cadmpeg_ir::design::options::NativeOption::Bool(Dimension::Literal(*value)),
                );
            }
        }
        let id = crate::ids::joint_feature(path);
        let name = self.stage.find(path).map(|prim| prim.name.clone());
        self.ir.design.features.push(Feature {
            unstated: None,
            id: id.clone(),
            name,
            suppressed: Some(Dimension::Literal(!data.enabled)),
            definition: FeatureDefinition {
                operation: FeatureOperation::Joint(Box::new(design)),
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: Some(component),
            native_ref: Some(path.to_owned()),
        });
        Some(id)
    }

    /// The definition a joint at `path` belongs to, with the occurrence path
    /// from it to each body: the stage for a world side, otherwise the
    /// nearest occurrence prim above the joint that places both bodies, or
    /// the stage. A shared ancestor cannot state a world joint per instance.
    fn joint_component(
        &self,
        path: &str,
        bodies: &[Option<String>; 2],
    ) -> Option<(ProductDefinitionId, [Option<Vec<OccurrenceId>>; 2])> {
        let model = &self.ir.model;
        let route = |component: &ProductDefinitionId, body: &str| {
            let mut route = vec![crate::ids::occurrence(body)];
            for _ in 0..=model.occurrences.len() {
                let owner = products::owner(&model.product_definitions, route.first()?)?;
                if &owner.id == component {
                    return Some(route);
                }
                let placement = products::sole_placement(&model.occurrences, &owner.id)?;
                route.insert(0, placement.id.clone());
            }
            None
        };
        let mut candidates = Vec::new();
        let world = bodies.iter().any(Option::is_none);
        let mut prefix = path;
        while let Some(end) = prefix.rfind('/').filter(|end| *end > 0) {
            prefix = &prefix[..end];
            let occurrence = crate::ids::occurrence(prefix);
            if let Some(placed) = model
                .occurrences
                .iter()
                .find(|record| record.id == occurrence)
            {
                if world
                    && products::sole_placement(&model.occurrences, &placed.prototype).is_none()
                {
                    return None;
                }
                candidates.push(placed.prototype.clone());
            }
        }
        if world {
            candidates.clear();
        }
        candidates.push(crate::ids::stage());
        candidates.into_iter().find_map(|component| {
            let [first, second] = bodies;
            let first = first.as_deref().map(|body| route(&component, body));
            let second = second.as_deref().map(|body| route(&component, body));
            let routes = [
                first.map_or(Some(None), |route| route.map(Some))?,
                second.map_or(Some(None), |route| route.map(Some))?,
            ];
            Some((component, routes))
        })
    }

    /// Lists the stated joint features in an unordered group that is a root
    /// container of the stage definition's scope.
    fn joint_scope(&mut self) -> Result<(), cadmpeg_core::CodecError> {
        if self.joint_features.is_empty() {
            return Ok(());
        }
        let group = crate::ids::joint_group();
        self.ir.design.containers.push(Container::Unordered {
            id: group.clone(),
            kind: UnorderedKind::Group,
            members: self
                .joint_features
                .values()
                .cloned()
                .map(Member::Feature)
                .collect(),
        });
        self.admit("usd_joint_group")?;
        let definition = crate::ids::stage();
        if let Some(scope) = self
            .ir
            .design
            .scopes
            .iter_mut()
            .find(|scope| scope.definition == definition)
        {
            scope.roots.push(group);
            return Ok(());
        }
        let spanned = self.ir.spanned_definitions(&definition);
        let unproduced = self
            .ir
            .model
            .product_definitions
            .iter()
            .filter(|record| spanned.contains(record.id.as_str()))
            .flat_map(|record| record.bodies.iter().cloned())
            .collect();
        self.ir.design.scopes.push(DesignScope {
            definition,
            roots: vec![group],
            active_configuration: None,
            active_arrangements: BTreeSet::new(),
            occurrences: BTreeMap::new(),
            current: Vec::new(),
            unproduced,
            unstated: None,
        });
        self.admit("usd_joint_scope")
    }
}

/// The neutral kind of a generic joint whose `PhysicsLimitAPI` instances lock
/// `transX`, `transY`, `rotX` and `rotY`: a cylindrical joint along its Z
/// axis, or a revolute or slider joint when `transZ` or `rotZ` is locked too,
/// with the limits of the free degrees of freedom. `None` for another
/// generic joint.
fn generic_kind(limits: &[Limit], scale: f64) -> Option<PairedJointKind> {
    let limit = |instance: &str| limits.iter().find(|limit| limit.instance == instance);
    let locked = |instance: &str| limit(instance).is_some_and(Limit::locks);
    if !["transX", "transY", "rotX", "rotY"].into_iter().all(locked) || limit("distance").is_some()
    {
        return None;
    }
    let range = |instance: &str, factor: f64| {
        limit(instance).and_then(|limit| {
            JointLimits::new(
                limit
                    .low
                    .filter(|value| value.is_finite())
                    .map(|low| low * factor),
                limit
                    .high
                    .filter(|value| value.is_finite())
                    .map(|high| high * factor),
            )
        })
    };
    let angular = range("rotZ", std::f64::consts::PI / 180.0);
    let linear = range("transZ", scale);
    Some(match (locked("rotZ"), locked("transZ")) {
        (false, false) => PairedJointKind::Cylindrical {
            angle: None,
            distance: None,
            angular_limits: angular,
            linear_limits: linear,
        },
        (false, true) => PairedJointKind::Revolute {
            angle: None,
            angular_limits: angular,
        },
        (true, false) => PairedJointKind::Slider {
            distance: None,
            translation_offset: None,
            linear_limits: linear,
        },
        (true, true) => return None,
    })
}
