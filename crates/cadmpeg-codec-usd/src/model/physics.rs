// SPDX-License-Identifier: Apache-2.0
//! The physical records of a composed layer (spec §16).
//!
//! Masses are scaled by `kilogramsPerUnit`, lengths to millimetres, and
//! angles from degrees to radians. At design depth each joint is a design
//! `Joint` feature on the joint's local frames (`crate::joint`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(super) mod chain;
pub(super) mod coupling;
mod primitive;

use std::cell::LazyCell;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::selection::OccurrencePath;
use cadmpeg_ir::document::Model;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};

use cadmpeg_ir::design::ops::shared::{Coupling, DriveAxis, DriveMode, JointDrive, JointKind};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::physics::{
    Articulation, Collider, ColliderShape, MassProperties, PhysicalMaterial, PhysicsTarget,
    PrincipalInertia, RigidBody,
};
use cadmpeg_ir::products::{sole, JointId, Occurrence, Placements};
use cadmpeg_ir::queries::followers::Couplings;
use cadmpeg_ir::queries::joint_sides::JointSides;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal, PositiveReal};
use cadmpeg_ir::transform::ProperRigidTransform;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use cadmpeg_ir::physics::solver::SolverTarget;

use cadmpeg_ir::unknown::part::{dropped_with, Cause, GivenUpRecord};

use crate::joint::Beside;
use crate::schema::physics::{Drive, JointData, JointType};
use crate::schema::physx::Holder;
use crate::stage::{Prim, Stage};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PhysicsOwner {
    Body,
    Mesh,
    Occurrence,
}

/// The indices of the racks whose pinion moves against the axis of the slide.
fn racks_against(ir: &CadIr) -> Vec<usize> {
    let couplings = Couplings::new(ir);
    let sides = LazyCell::new(|| JointSides::new(ir));
    let features = ir.design.features.iter().enumerate();
    let racks = features.filter(|(_, feature)| is_rack(feature));
    let against = racks.filter_map(|(index, feature)| {
        let lines = couplings.of(feature)?.ends;
        let [hinge, slide] = lines.map(|end| sides.axis(end.feature, end.joint, end.freedom));
        Beside::of(hinge?, slide?).turns_back().then_some(index)
    });
    against.collect()
}

fn is_rack(feature: &Feature) -> bool {
    matches!(
        &feature.definition.operation,
        FeatureOperation::Joint(joint) if matches!(
            joint.kind,
            JointKind::Coupling { coupling: Coupling::RackPinion { .. }, .. }
        )
    )
}

fn rack_ratio(kind: &mut JointKind) -> Option<&mut Dimension<FiniteReal>> {
    match kind {
        JointKind::Coupling {
            coupling: Coupling::RackPinion { ratio, .. },
            ..
        } => ratio.as_mut(),
        _ => None,
    }
}

pub(super) struct PendingJoint {
    pub(super) path: String,
    /// Whether a chain of joints states the joint.
    pub(super) chained: bool,
    pub(super) data: JointData,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum JointRejection {
    FrameMalformed,
    BodyNotTransferred,
    /// A body relationship names more than one prim, or a path outside the
    /// referenced prim of its layer (spec §16.4).
    BodyAmbiguous,
    /// A body relationship names a path that is no prim of a stage that the
    /// decoder composed whole (spec §16.4).
    BodyAbsent,
    NoBody,
    CouplingUnresolved,
    CoupledPrimAbsent,
}

impl JointRejection {
    const fn one(self) -> &'static str {
        match self {
            Self::FrameMalformed => "has a malformed frame",
            Self::BodyNotTransferred => "names a body that is not a transferred prim",
            Self::BodyAmbiguous => "has a side that does not name one prim of the stage",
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
            Self::BodyAmbiguous | Self::BodyAbsent | Self::CoupledPrimAbsent => Cause::Unreadable,
            Self::FrameMalformed
            | Self::BodyNotTransferred
            | Self::NoBody
            | Self::CouplingUnresolved => Cause::Undecoded,
        }
    }
}

fn report_physics_drops(out: &mut Vec<String>, path: &str, items: &[(&str, bool, bool)]) {
    for &(name, authored, kept) in items {
        if authored && !kept {
            out.push(format!("{path}.{name}"));
        }
    }
}

/// Whether `type_name` is a physics prim that the decoder does not transfer
/// into its own record, such as a collision group or an unsupported joint.
pub(super) fn is_unread_physics_type(type_name: Option<&str>) -> bool {
    let Some(name) = type_name else {
        return false;
    };
    name == "PhysicsCollisionGroup"
        || ((name.starts_with("Physics") || name.starts_with("PhysxPhysics"))
            && name.ends_with("Joint"))
}

impl super::Builder<'_, '_, '_, '_> {
    fn joint_frame(&self, data: &JointData, side: usize) -> Option<Transform> {
        self.transform(joint_frame(data, side)?.into())
    }

    pub(super) fn collect_joint(&mut self, prim: &Prim<'_>, kind: JointType) {
        self.tallies.schemas(prim, |schema| {
            schema == "PhysicsArticulationRootAPI"
                || schema.starts_with(super::DRIVE_API_PREFIX)
                || schema.starts_with(super::LIMIT_API_PREFIX)
                || crate::schema::physx::holder(crate::schema::physx::split(schema).0).is_some()
        });
        let data = crate::schema::physics::joint(prim, kind, &mut self.issues);
        self.pending_joints.push(PendingJoint {
            path: prim.path.clone(),
            chained: false,
            data,
        });
    }

    /// Collects scenes, joints, and skipped physics prims below a container
    /// that has no occurrences.
    pub(super) fn collect_unplaced(
        &mut self,
        index: usize,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let mut pending = vec![index];
        let mut seen = BTreeSet::new();
        while let Some(index) = pending.pop() {
            if !seen.insert(index) {
                continue;
            }
            let stage = self.stage;
            let Some(prim) = stage.prims.get(index) else {
                continue;
            };
            if super::physx::is_scene_type(prim.type_name()) {
                self.scene(prim)?;
                continue;
            }
            if let Some(kind) = prim.type_name().and_then(JointType::of) {
                self.collect_joint(prim, kind);
                continue;
            }
            if coupling::is_tendon_type(prim.type_name()) {
                self.pending_tendons.push(prim.path.clone());
                continue;
            }
            if self.chains.link(prim) || super::role(prim.type_name()) == super::Role::Consumed {
                continue;
            }
            if is_unread_physics_type(prim.type_name()) {
                let name = prim.type_name().unwrap_or("untyped").to_owned();
                let entry = self.tallies.skipped_types.entry(name).or_default();
                if let Some(next) = entry.checked_add(1) {
                    *entry = next;
                }
                continue;
            }
            // Push in reverse so children are collected in stage order.
            pending.extend(prim.children.iter().rev().copied());
        }
        Ok(())
    }

    pub(super) fn physics_apis(
        &mut self,
        prim: &Prim<'_>,
        key: &str,
        owner: PhysicsOwner,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let schemas = crate::schema::physx::applied(prim);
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
            let linear_velocity = data.velocity.and_then(|[x, y, z]| {
                FiniteVector3::new(Vector3::new(x * self.scale, y * self.scale, z * self.scale))
            });
            let angular_velocity = data.angular_velocity.and_then(|[x, y, z]| {
                FiniteVector3::new(Vector3::new(x.to_radians(), y.to_radians(), z.to_radians()))
            });
            report_physics_drops(
                &mut self.tallies.physics_properties,
                &prim.path,
                &[
                    (
                        "physics:velocity",
                        data.velocity.is_some(),
                        linear_velocity.is_some(),
                    ),
                    (
                        "physics:angularVelocity",
                        data.angular_velocity.is_some(),
                        angular_velocity.is_some(),
                    ),
                ],
            );
            self.ir.model.rigid_bodies.push(RigidBody {
                linear_velocity,
                angular_velocity,
                ..RigidBody::new(
                    crate::ids::rigid_body(&prim.path),
                    occurrence.clone().into(),
                    data.kinematic,
                    data.enabled,
                    data.starts_asleep,
                )
            });
            self.admit("usd_rigid_body")?;
        }
        if schemas.contains("PhysicsArticulationRootAPI") {
            self.ir.model.articulations.push(Articulation {
                id: crate::ids::articulation(&prim.path),
                root: occurrence.clone().into(),
                joint: None,
            });
            self.admit("usd_articulation")?;
        }
        if schemas.contains("PhysicsMassAPI") {
            let data = crate::schema::physics::mass(prim, &mut self.issues);
            let kilograms = self.kilograms_per_unit;
            let density = |value: f64| value * (kilograms / self.scale.powi(3));
            let mut principal_axes_dropped = false;
            let inertia = data.diagonal_inertia.and_then(|moments| {
                let factor = kilograms * self.scale * self.scale;
                let moments = [0, 1, 2]
                    .map(|axis| NonNegativeReal::new(moments[axis] * factor))
                    .into_iter()
                    .collect::<Option<Vec<_>>>()?;
                let axes = match data
                    .principal_axes
                    .filter(|axes| *axes != [1.0, 0.0, 0.0, 0.0])
                {
                    Some(axes) => match ProperRigidTransform::from_quaternion(axes) {
                        Some(rotation) => Some(Transform::from(rotation)),
                        None => {
                            principal_axes_dropped = true;
                            None
                        }
                    },
                    None => None,
                };
                Some(PrincipalInertia {
                    axes,
                    ..PrincipalInertia::new([moments[0], moments[1], moments[2]])
                })
            });
            principal_axes_dropped |= data.principal_axes.is_some() && inertia.is_none();
            let mass = data
                .mass
                .and_then(|value| PositiveReal::new(value * kilograms));
            let scaled_density = data
                .density
                .and_then(|value| PositiveReal::new(density(value)));
            let center_of_mass = data.center_of_mass.and_then(|[x, y, z]| {
                FinitePoint3::new(Point3::new(x * self.scale, y * self.scale, z * self.scale))
            });
            report_physics_drops(
                &mut self.tallies.physics_properties,
                &prim.path,
                &[
                    ("physics:mass", data.mass.is_some(), mass.is_some()),
                    (
                        "physics:density",
                        data.density.is_some(),
                        scaled_density.is_some(),
                    ),
                    (
                        "physics:centerOfMass",
                        data.center_of_mass.is_some(),
                        center_of_mass.is_some(),
                    ),
                    (
                        "physics:diagonalInertia",
                        data.diagonal_inertia.is_some(),
                        inertia.is_some(),
                    ),
                    ("physics:principalAxes", principal_axes_dropped, false),
                ],
            );
            self.ir.model.mass_properties.push(MassProperties {
                id: crate::ids::mass_properties(&prim.path),
                target: occurrence.clone().into(),
                mass,
                density: scaled_density,
                center_of_mass,
                inertia,
                material: None,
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
        if self.colliders.insert(id.clone()) {
            self.ir.model.colliders.push(Collider {
                material,
                ..Collider::new(id.clone(), target.into(), shape, data.enabled)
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

    fn physics_material(
        &mut self,
        prim: &Prim<'_>,
    ) -> Result<Option<cadmpeg_ir::ids::PhysicalMaterialId>, cadmpeg_core::CodecError> {
        let (physics_targets, unmapped) = prim.relationship_targets_checked(PHYSICS_BINDING);
        let bound = if physics_targets.is_empty() && !unmapped {
            match prim.relationship_targets_checked("material:binding") {
                (targets, false) => targets
                    .first()
                    .and_then(|path| physical_material(self.stage, path)),
                (_, true) => None,
            }
        } else {
            physics_binding(self.stage, prim)
        };
        let Some(material) = bound else {
            return Ok(None);
        };
        self.read_material(material).map(Some)
    }

    /// Reads the materials that hold engineering data and that no collider
    /// binds.
    pub(super) fn materials_with_data(&mut self) -> Result<(), cadmpeg_core::CodecError> {
        let stage = self.stage;
        for prim in &stage.prims {
            if prim.in_instance.is_none()
                && prim
                    .api_schemas()
                    .contains(crate::design::MATERIAL_DATA_API)
            {
                self.read_material(prim)?;
            }
        }
        Ok(())
    }

    fn read_material(
        &mut self,
        material: &Prim<'_>,
    ) -> Result<cadmpeg_ir::ids::PhysicalMaterialId, cadmpeg_core::CodecError> {
        let id = crate::ids::physical_material(&material.path);
        if self.physical_materials.insert(material.path.clone()) {
            let data = crate::schema::physics::material(material, &mut self.issues);
            let engineering = match super::design::material_data(material, &mut self.issues) {
                Ok(Some((data, unread))) => {
                    for name in unread {
                        let entry = self.tallies.unread_properties.entry(name).or_default();
                        *entry = entry.checked_add(1).ok_or_else(|| {
                            cadmpeg_core::CodecError::malformed("unread property count overflows")
                        })?;
                    }
                    Some(data)
                }
                Ok(None) => None,
                Err(reason) => {
                    let schema = crate::design::MATERIAL_DATA_API;
                    self.issues.malformed(material, schema, reason);
                    None
                }
            };
            let density = data.density.and_then(|value| {
                PositiveReal::new(value * (self.kilograms_per_unit / self.scale.powi(3)))
            });
            report_physics_drops(
                &mut self.tallies.physics_properties,
                &material.path,
                &[("physics:density", data.density.is_some(), density.is_some())],
            );
            self.ir.model.physical_materials.push(PhysicalMaterial {
                name: Some(material.display_name().to_owned()),
                density,
                static_friction: data.static_friction.and_then(NonNegativeReal::new),
                dynamic_friction: data.dynamic_friction.and_then(NonNegativeReal::new),
                restitution: data.restitution.and_then(NonNegativeReal::new),
                data: engineering.map(Box::new),
                ..PhysicalMaterial::new(id.clone())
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
        Ok(id)
    }

    fn drive(&self, data: &JointData, drive: &Drive) -> Option<JointDrive> {
        let axis = match (data.kind, drive.instance.as_str()) {
            (JointType::Revolute, "angular") => DriveAxis::Rotation {
                axis: crate::joint::source_axis(data.axis),
            },
            (JointType::Prismatic, "linear") => DriveAxis::Translation {
                axis: crate::joint::source_axis(data.axis),
            },
            (JointType::Generic, instance) => DriveAxis::ALL
                .into_iter()
                .find(|freedom| crate::joint::instance(*freedom) == instance)?,
            _ => return None,
        };
        let factors =
            crate::joint::DriveFactors::for_axis(axis, self.scale, self.kilograms_per_unit);
        Some(JointDrive {
            target_position: drive
                .target_position
                .and_then(|value| FiniteReal::new(value * factors.position)),
            target_velocity: drive
                .target_velocity
                .and_then(|value| FiniteReal::new(value * factors.position)),
            stiffness: drive
                .stiffness
                .and_then(|value| NonNegativeReal::new(value * factors.response)),
            damping: drive
                .damping
                .and_then(|value| NonNegativeReal::new(value * factors.response)),
            max_force: drive
                .max_force
                .and_then(|value| NonNegativeReal::new(value * factors.limit)),
            ..JointDrive::new(
                axis,
                if drive.acceleration {
                    DriveMode::Acceleration
                } else {
                    DriveMode::Force
                },
            )
        })
    }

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
        let (mut pending, pairs) = self.chains.joined(pending);
        let unread = chain::unread_filters(self.stage, &pairs);
        if !unread.is_empty() {
            let schema = crate::schema::physics::FILTERED_PAIRS_API.to_owned();
            self.tallies.api_schemas.insert(schema, unread.len());
            let property = crate::schema::physics::FILTERED_PAIRS;
            let unread = unread.into_iter().map(|path| format!("{path}.{property}"));
            self.tallies.physics_properties.extend(unread);
        }
        pending.sort_by_key(|joint| {
            matches!(joint.data.kind, JointType::Gear | JointType::RackPinion)
        });
        let design = self.ctx.depth() >= DecodeDepth::Design;
        let components = if design {
            joint_components(&self.ir.model, &pending)
        } else {
            pending.iter().map(|_| None).collect()
        };
        let mut rejected = BTreeSet::new();
        let mut admitted = BTreeSet::new();
        for (joint, component) in pending.into_iter().zip(components) {
            let PendingJoint {
                path,
                chained,
                data,
            } = joint;
            let id = crate::ids::joint(&path);
            let Some(bodies) = &data.bodies else {
                self.reject_joint(id, JointRejection::BodyAmbiguous, &mut rejected);
                continue;
            };
            let mut rejection = None;
            for (side, body) in bodies.iter().enumerate() {
                if self.joint_frame(&data, side).is_none() {
                    rejection = Some(JointRejection::FrameMalformed);
                    break;
                }
                if let Some(body) = body {
                    let occurrence = crate::ids::occurrence(body);
                    if !occurrences.contains(occurrence.as_str()) {
                        rejection = Some(if self.stage.holds_no_prim(body) {
                            JointRejection::BodyAbsent
                        } else {
                            JointRejection::BodyNotTransferred
                        });
                        break;
                    }
                }
            }
            let rejection = rejection.or_else(|| {
                bodies
                    .iter()
                    .all(Option::is_none)
                    .then_some(JointRejection::NoBody)
            });
            if let Some(rejection) = rejection {
                self.reject_joint(id, rejection, &mut rejected);
                continue;
            }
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
                if !data.coupled.iter().all(|target| {
                    target
                        .as_ref()
                        .is_some_and(|target| admitted.contains(&crate::ids::joint(target)))
                }) {
                    let rejection = if data.coupled_ambiguous
                        || data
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
                }
            }
            let generic = data.kind == JointType::Generic && {
                let locked = |name: &str| {
                    data.limits
                        .get(name)
                        .is_some_and(crate::schema::physics::Limit::locks)
                };
                ["transX", "transY", "rotX", "rotY"].into_iter().all(locked)
                    && !data.limits.contains_key("distance")
                    && !(locked("rotZ") && locked("transZ"))
            };
            let mut drives = Vec::new();
            for drive in &data.drives {
                match self.drive(&data, drive) {
                    Some(stated) => {
                        for (field, value, unread) in [
                            (
                                "targetPosition",
                                drive.target_position,
                                stated.target_position.is_none(),
                            ),
                            (
                                "targetVelocity",
                                drive.target_velocity,
                                stated.target_velocity.is_none(),
                            ),
                            ("stiffness", drive.stiffness, stated.stiffness.is_none()),
                            ("damping", drive.damping, stated.damping.is_none()),
                            ("maxForce", drive.max_force, stated.max_force.is_none()),
                        ] {
                            if value.is_some() && unread {
                                self.tallies.joint_properties.push(format!(
                                    "{path}: drive:{}:physics:{field}",
                                    drive.instance
                                ));
                            }
                        }
                        drives.push(stated);
                    }
                    None => self
                        .tallies
                        .joint_properties
                        .push(format!("{path}: drive {}", drive.instance)),
                }
            }
            let mut dropped = data.dropped.clone();
            let mut report_limit =
                |names: [&str; 2], limit: &crate::schema::physics::Limit, factor: f64| {
                    for (name, value) in names.into_iter().zip(limit.range()) {
                        if value.is_some_and(|v| !(v * factor).is_finite()) {
                            self.tallies
                                .joint_properties
                                .push(format!("{path}: {name}"));
                        }
                    }
                };
            let deg = cadmpeg_ir::design::units::UnitSymbol::Deg.canonical().0;
            match data.kind {
                JointType::Revolute | JointType::Prismatic if data.limit.locks() => {
                    dropped.push("physics:lowerLimit and physics:upperLimit (reversed)".to_owned());
                }
                JointType::Revolute | JointType::Prismatic => {
                    let factor = if data.kind == JointType::Revolute {
                        deg
                    } else {
                        self.scale
                    };
                    report_limit(
                        ["physics:lowerLimit", "physics:upperLimit"],
                        &data.limit,
                        factor,
                    );
                }
                JointType::Distance if data.distance.locks() => {
                    dropped
                        .push("physics:minDistance and physics:maxDistance (reversed)".to_owned());
                }
                JointType::Distance => {
                    report_limit(
                        ["physics:minDistance", "physics:maxDistance"],
                        &data.distance,
                        self.scale,
                    );
                }
                JointType::Generic => {
                    for freedom in DriveAxis::ALL {
                        let dof = crate::joint::instance(freedom);
                        if let Some(limit) = data.limits.get(dof).filter(|limit| !limit.locks()) {
                            let factor = match freedom {
                                DriveAxis::Rotation { .. } => deg,
                                DriveAxis::Translation { .. } => self.scale,
                            };
                            let [low, high] =
                                ["low", "high"].map(|end| format!("limit:{dof}:physics:{end}"));
                            report_limit([&low, &high], limit, factor);
                        }
                    }
                }
                JointType::Gear | JointType::RackPinion => {
                    if let Some(ratio) = data.ratio {
                        let (name, scaled) = if data.kind == JointType::Gear {
                            ("physics:gearRatio", -ratio)
                        } else {
                            ("physics:ratio", ratio.to_radians() / self.scale)
                        };
                        if !scaled.is_finite() {
                            self.tallies
                                .joint_properties
                                .push(format!("{path}: {name}"));
                        }
                    }
                }
                _ => {}
            }
            let feature = if design {
                let feature = self.joint_feature(&path, &data, chained, drives, component);
                if feature.is_none() {
                    self.tallies
                        .joint_properties
                        .push(format!("{path}: the design joint feature"));
                }
                feature
            } else {
                self.design_beyond_depth = true;
                None
            };
            if feature.is_some() {
                dropped.retain(|name| {
                    !(data.real_options.iter().any(|(option, value)| {
                        option == name
                            && crate::joint::real_option_factor(
                                option,
                                self.scale,
                                self.kilograms_per_unit,
                            )
                            .is_some_and(|factor| (value * factor).is_finite())
                    }) || (data.collision.is_some() && name == "physics:collisionEnabled")
                        || (data.outside_articulation.is_some()
                            && name == "physics:excludeFromArticulation")
                        || (data.cone_axis.is_some() && name == "physics:axis"))
                });
            }
            if generic || (data.kind == JointType::Generic && feature.is_some()) {
                dropped.retain(|name| {
                    !DriveAxis::ALL
                        .into_iter()
                        .map(crate::joint::instance)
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
            let joint_id = id;
            admitted.insert(joint_id.clone());
            self.admitted_joints.insert(path.clone());
            self.admit("usd_joint")?;
            if let Some(prim) = self.stage.find(&path) {
                self.articulation_joint(prim, bodies, feature.as_ref())?;
            }
            let target = feature.map(|feature| {
                self.joint_paths.insert(path.clone(), feature.clone());
                self.joint_features.insert(joint_id, feature.clone());
                self.joint_bodies.insert(feature.clone(), bodies.clone());
                SolverTarget::Joint { joint: feature }
            });
            if target.is_some() {
                self.admit("usd_joint_feature")?;
            }
            // The start of a chain is where its bodies stand.
            if let Some(prim) = self.stage.find(&path).filter(|_| design && !chained) {
                self.physx(
                    prim,
                    &[Holder::Joint],
                    target.as_ref(),
                    Some(data.kind.freedom()),
                );
            }
        }
        self.turn_racks();
        Ok(())
    }

    /// Turns the ratio of each rack around whose pinion moves against its slide,
    /// as `PhysX` does.
    fn turn_racks(&mut self) {
        for index in racks_against(self.ir) {
            let operation = &mut self.ir.design.features[index].definition.operation;
            let FeatureOperation::Joint(joint) = operation else {
                continue;
            };
            if let Some(Dimension::Literal(ratio)) = rack_ratio(&mut joint.kind) {
                *ratio = ratio.negated();
            }
        }
    }

    /// Reads an articulation whose root API is on the joint that holds its root
    /// body to the world.
    fn articulation_joint(
        &mut self,
        prim: &Prim<'_>,
        bodies: &[Option<String>; 2],
        feature: Option<&FeatureId>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        if !crate::schema::physx::applied(prim).contains("PhysicsArticulationRootAPI") {
            return Ok(());
        }
        let ([Some(body), None] | [None, Some(body)], Some(feature)) = (bodies, feature) else {
            self.tallies
                .joint_properties
                .push(format!("{}: PhysicsArticulationRootAPI", prim.path));
            return Ok(());
        };
        let id = crate::ids::articulation(&prim.path);
        self.ir.model.articulations.push(Articulation {
            id: id.clone(),
            root: PhysicsTarget::Occurrence {
                occurrence: crate::ids::occurrence(body),
            }
            .into(),
            joint: Some(feature.clone()),
        });
        self.admit("usd_articulation")?;
        self.physx(
            prim,
            &[Holder::Articulation],
            Some(&SolverTarget::Articulation { articulation: id }),
            None,
        );
        Ok(())
    }

    fn joint_feature(
        &mut self,
        path: &str,
        data: &JointData,
        chained: bool,
        drives: Vec<JointDrive>,
        component: Option<JointComponent>,
    ) -> Option<FeatureId> {
        let (component, routes) = component?;
        let mut sides = Vec::new();
        for (side, body) in routes.into_iter().enumerate() {
            let frame = self.joint_frame(data, side)?;
            sides.push(crate::joint::Side { body, frame });
        }
        let sides: [crate::joint::Side; 2] = sides.try_into().ok()?;
        let features = &self.joint_features;
        let mut design = crate::joint::from_source(data, self.scale, sides, drives, &|id| {
            features.get(id).cloned()
        })?;
        if data.kind == JointType::Generic && !chained {
            design.native_options.insert(
                cadmpeg_ir::codec_name!("usd:jointType"),
                cadmpeg_ir::design::options::NativeOption::Text(Dimension::Literal(
                    cadmpeg_core::text::NonBlankString::new("PhysicsJoint".to_owned())?,
                )),
            );
        }
        for (name, value) in &data.real_options {
            use cadmpeg_ir::design::options::NativeOption;
            let Some(factor) =
                crate::joint::real_option_factor(name, self.scale, self.kilograms_per_unit)
            else {
                continue;
            };
            let option = if name.contains("coneAngle") {
                cadmpeg_ir::scalar::Angle::new(value * factor)
                    .map(|value| NativeOption::Angle(Dimension::Literal(value)))
            } else {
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
        if let Some(collision) = data.collision {
            design.native_options.insert(
                cadmpeg_ir::codec_name!("usd:physics:collisionEnabled"),
                cadmpeg_ir::design::options::NativeOption::Bool(Dimension::Literal(collision)),
            );
        }
        design.outside_articulation = data.outside_articulation;
        let id = crate::ids::joint_feature(path);
        let name = self
            .stage
            .find(path)
            .map(|prim| prim.display_name().to_owned());
        self.ir.design.features.push(Feature {
            name,
            suppressed: Some(Dimension::Literal(!data.enabled)),
            component: Some(component),
            ..Feature::new(
                id.clone(),
                FeatureDefinition::new(FeatureOperation::Joint(Box::new(design))),
            )
        });
        Some(id)
    }
}

/// The frame of a side of a joint in its body, in scene units.
fn joint_frame(data: &JointData, side: usize) -> Option<ProperRigidTransform> {
    let rotation = ProperRigidTransform::from_quaternion(data.rotations[side])?;
    let [x, y, z] = data.positions[side];
    let position = FiniteVector3::new(Vector3::new(x, y, z))?;
    Some(rotation.with_translation(position))
}

fn physical_material<'s, 'l>(stage: &'s Stage<'l>, path: &str) -> Option<&'s Prim<'l>> {
    stage
        .find(path)
        .filter(|material| material.api_schemas().contains("PhysicsMaterialAPI"))
}

const PHYSICS_BINDING: &str = "material:binding:physics";

/// The material that `material:binding:physics` of `prim` binds. A binding
/// binds only where it has one target.
fn physics_binding<'s, 'l>(stage: &'s Stage<'l>, prim: &Prim<'_>) -> Option<&'s Prim<'l>> {
    let (targets, unmapped) = prim.relationship_targets_checked(PHYSICS_BINDING);
    if unmapped {
        return None;
    }
    match targets.as_slice() {
        [target] => physical_material(stage, target),
        _ => None,
    }
}

/// Whether the collider of `prim` takes its material from
/// `material:binding:physics`.
pub(super) fn reads_physics_binding(stage: &Stage<'_>, prim: &Prim<'_>) -> bool {
    crate::schema::physx::applied(prim).contains("PhysicsCollisionAPI")
        && physics_binding(stage, prim).is_some()
}

type JointComponent = (ProductDefinitionId, [Option<OccurrencePath>; 2]);

fn joint_components(model: &Model, pending: &[PendingJoint]) -> Vec<Option<JointComponent>> {
    let placements = Placements::new(&model.product_definitions, &model.occurrences);
    let occurrences: BTreeMap<_, _> = model
        .occurrences
        .iter()
        .map(|occurrence| (&occurrence.id, occurrence))
        .collect();
    pending
        .iter()
        .map(|joint| {
            let bodies = joint.data.bodies.as_ref()?;
            joint_component(&placements, &occurrences, &joint.path, bodies)
        })
        .collect()
}

fn joint_component(
    placements: &Placements<'_>,
    occurrences: &BTreeMap<&OccurrenceId, &Occurrence>,
    path: &str,
    bodies: &[Option<String>; 2],
) -> Option<JointComponent> {
    let route = |component: &ProductDefinitionId, body: &Option<String>| {
        let Some(body) = body else {
            return Some(None);
        };
        let occurrence = occurrences.get(&crate::ids::occurrence(body))?;
        let steps = placements.path_to(occurrence, |owner| owner.id == *component, sole)?;
        Some(Some(
            steps.into_iter().map(|step| step.id.clone()).collect(),
        ))
    };
    let mut candidates = Vec::new();
    let world = bodies.iter().any(Option::is_none);
    let mut prefix = path;
    while let Some(end) = prefix.rfind('/').filter(|end| *end > 0) {
        prefix = &prefix[..end];
        if let Some(occurrence) = occurrences.get(&crate::ids::occurrence(prefix)) {
            if world && sole(placements.of(&occurrence.prototype)).is_none() {
                return None;
            }
            candidates.push(occurrence.prototype.clone());
        }
    }
    if world {
        candidates.clear();
    }
    candidates.push(crate::ids::stage());
    candidates.into_iter().find_map(|component| {
        let [first, second] = bodies;
        let routes = [route(&component, first)?, route(&component, second)?];
        Some((component, routes))
    })
}
