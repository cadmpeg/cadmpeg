// SPDX-License-Identifier: Apache-2.0
//! Writes the physical records as `UsdPhysics` schemas (spec §16).
//!
//! The layer's mass unit is the kilogram and its length unit the millimetre.
//! Rigid bodies, articulation roots, and mass properties of occurrences go
//! on the occurrences' prims; colliders and mass properties of bodies go on
//! the bodies' geometry prims. Physical materials and joints are prims of a
//! `Physics` scope. A joint's bodies are rigid bodies: an occurrence that a
//! joint connects and that no rigid body names applies `PhysicsRigidBodyAPI`.

mod chain;
mod coupling;
mod primitive;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::construction::FrameAxis as DesignAxis;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::joint::{bounds_reversed, turn_within};
use cadmpeg_ir::design::ops::shared::{
    Alignment, AxisLimits, Bounds, DriveAxis, DriveMode, Joint, JointDrive, JointKind, JointMotion,
};
use cadmpeg_ir::ids::{
    BodyId, ColliderId, MassPropertiesId, OccurrenceId, PhysicalMaterialId, PhysicsSceneId,
    ProductDefinitionId,
};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::physics::solver::SolverTarget;
use cadmpeg_ir::physics::{ColliderShape, MassProperties, PhysicsTarget};
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::queries::joint_sides::{JointSides, ROTATION_TOLERANCE};
use cadmpeg_ir::queries::joint_trees::joint_trees;
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use super::text::{api_schemas, finite_floats_or_left_out, float, floats, quoted, Names};
use super::Writer;
use crate::schema::physics::STILL;
use cadmpeg_ir::math::normalize_zero;
use chain::Chain;
use coupling::Couplings;

pub(super) const PHYSICS: &str = "Physics";
const MESH_COLLISION: &str = "PhysicsMeshCollisionAPI";

fn density_scale(length: f64) -> f64 {
    length.powi(3)
}

pub(super) type PrimPhysics = (Vec<String>, Vec<String>);

#[derive(Debug, Clone, Copy, Default)]
struct Velocity {
    linear: Option<[f64; 3]>,
    angular: Option<[f64; 3]>,
}

impl Velocity {
    /// The velocity in the coordinates that `above` places its own in.
    fn placed(self, above: Transform) -> Self {
        let turned = |[x, y, z]: [f64; 3], scale: f64| {
            // A turned velocity past the range stays stated, so that the
            // writer leaves the attribute out and records it.
            above
                .apply_vector(Vector3::new(x, y, z))
                .map_or([f64::INFINITY; 3], |vector| {
                    let vector = vector.get();
                    [vector.x, vector.y, vector.z].map(|value| value / scale)
                })
        };
        let scale = above
            .similarity(f64::INFINITY)
            .map(|above| above.scale.get());
        Self {
            linear: self.linear.map(|linear| turned(linear, 1.0)),
            angular: self
                .angular
                .zip(scale)
                .map(|(angular, scale)| turned(angular, scale)),
        }
    }

    fn lines(self, turn: Option<f64>) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(linear) = self.linear {
            lines.push(format!(
                "vector3f physics:velocity = {}",
                finite_floats_or_left_out(&super::turned(turn, linear).map(normalize_zero))
            ));
        }
        if let Some(angular) = self.angular {
            lines.push(format!(
                "vector3f physics:angularVelocity = {}",
                finite_floats_or_left_out(&super::turned(turn, angular).map(normalize_zero))
            ));
        }
        lines
    }
}

#[derive(Debug, Clone)]
pub(super) struct Primitive {
    pub(super) prim: primitive::PrimitivePrim,
    pub(super) physics: PrimPhysics,
}

pub(super) struct Plan {
    occurrences: BTreeMap<OccurrenceId, PrimPhysics>,
    bodies: BTreeMap<BodyId, PrimPhysics>,
    occurrence_velocities: BTreeMap<OccurrenceId, Velocity>,
    body_velocities: BTreeMap<BodyId, Velocity>,
    colliders: BTreeMap<BodyId, PrimPhysics>,
    /// What only the mesh prims of a body state of its collider.
    approximations: BTreeMap<BodyId, PrimPhysics>,
    /// Approximations targeting an occurrence or a definition placed on it.
    occurrence_approximations: BTreeMap<OccurrenceId, (PrimPhysics, Vec<ColliderId>)>,
    /// Second, conflicting collider approximations dropped for the same target.
    pub(super) dropped_approximations: BTreeSet<ColliderId>,
    materials: BTreeMap<PhysicalMaterialId, String>,
    primitives: BTreeMap<ColliderId, Primitive>,
    occurrence_primitives: BTreeMap<OccurrenceId, Vec<ColliderId>>,
    definition_primitives: BTreeMap<ProductDefinitionId, Vec<ColliderId>>,
    written_primitives: BTreeSet<ColliderId>,
    unshaped_primitives: Vec<ColliderId>,
    pub(super) unwritten_inertias: Vec<MassPropertiesId>,
    /// The schemas on a definition that has no prim, by definition.
    pub(super) unplaced: BTreeMap<ProductDefinitionId, BTreeSet<String>>,
    pub(super) joints: Vec<Feature>,
    /// The joints whose sides resolve.
    attached: BTreeMap<FeatureId, Attached>,
    /// The occurrences that move as rigid bodies.
    rigid: BTreeSet<OccurrenceId>,
    /// The joints that are not in the tree of an articulation.
    outside: BTreeSet<FeatureId>,
    /// The joints of an articulation whose first connector is on the component
    /// that the joint holds.
    child_first: BTreeSet<FeatureId>,
    /// The joints that are written as chains.
    chained: BTreeSet<FeatureId>,
    couplings: Couplings,
    joint_settings: BTreeMap<String, PrimPhysics>,
    material_settings: BTreeMap<PhysicalMaterialId, PrimPhysics>,
    scene_settings: BTreeMap<PhysicsSceneId, PrimPhysics>,
    pub(super) unwritten_settings: usize,
    pub(super) unwritten_properties: usize,
    has_placeholders: bool,
    scope: String,
}

/// The sides of a joint.
struct Attached {
    /// The component, `None` for the world, and the frame of each side.
    sides: [(Option<OccurrenceId>, Transform); 2],
    /// The place of the second frame in the first, in millimetres of the
    /// document, where the document places both.
    apart: Option<Transform>,
    /// The place of each component in the document.
    places: [Option<Transform>; 2],
    /// The scale of each component where it stands.
    scales: [f64; 2],
}

/// `frame`, in the coordinates of a component that stands at `scale`, moved by
/// `step`, whose lengths are those of the document.
fn stepped(frame: Transform, step: Transform, scale: f64) -> Option<Transform> {
    let mut rows = step.affine_rows();
    for row in &mut rows {
        row[3] /= scale;
    }
    frame.compose(Transform::affine(rows)?).ok()
}

/// `frame`, in the coordinates that `place` puts in the document, moved by
/// `aside` in the document.
fn aside_in(frame: Transform, aside: Vector3, place: Transform) -> Option<Transform> {
    let inward = place.try_inverse_affine().ok()?;
    let Vector3 { x, y, z } = inward.apply_vector(aside)?.get();
    let mut rows = frame.affine_rows();
    for (row, value) in rows.iter_mut().zip([x, y, z]) {
        row[3] += value;
    }
    Transform::affine(rows)
}

/// The rotation of `transform`, which can also scale uniformly. `None` where
/// it shears, mirrors or scales unequally.
fn quaternion(transform: &Transform) -> Option<[f64; 4]> {
    let (rotation, _scale) = transform.scaled_rigid(ROTATION_TOLERANCE)?;
    Some(rotation.quaternion())
}

/// `mass` with what it leaves out from `general`. A stated density holds
/// before a material.
fn filled(mass: &MassProperties, general: &MassProperties) -> MassProperties {
    let dense = mass.density.is_some() || mass.material.is_some();
    MassProperties {
        mass: mass.mass.or(general.mass),
        density: if dense { mass.density } else { general.density },
        center_of_mass: mass.center_of_mass.or(general.center_of_mass),
        inertia: mass.inertia.clone().or_else(|| general.inertia.clone()),
        material: if dense {
            &mass.material
        } else {
            &general.material
        }
        .clone(),
        ..mass.clone()
    }
}

fn mass_lines(
    mass: &MassProperties,
    density: Option<PositiveReal>,
    length: f64,
    unwritten: &mut Vec<MassPropertiesId>,
    unwritten_properties: &mut usize,
) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(value) = mass.mass {
        lines.push(format!("float physics:mass = {}", float(value.get())));
    }
    if let Some(value) = density {
        match finite_float(value.get() * density_scale(length)) {
            Some(text) => lines.push(format!("float physics:density = {text}")),
            None => *unwritten_properties += 1,
        }
    }
    if let Some(point) = mass.center_of_mass {
        let point = point.get();
        match finite_floats([point.x, point.y, point.z].map(|value| value / length)) {
            Some(text) => lines.push(format!("point3f physics:centerOfMass = {text}")),
            None => *unwritten_properties += 1,
        }
    }
    let Some(inertia) = &mass.inertia else {
        return lines;
    };
    let axes = match &inertia.axes {
        Some(axes) => quaternion(axes),
        None => Some([1.0, 0.0, 0.0, 0.0]),
    };
    if let Some(axes) = axes {
        match finite_floats(
            inertia
                .moments
                .map(|moment| moment.get() / (length * length)),
        ) {
            Some(text) => lines.push(format!("float3 physics:diagonalInertia = {text}")),
            None => *unwritten_properties += 1,
        }
        lines.push(format!(
            "quatf physics:principalAxes = {}",
            floats(&axes.map(normalize_zero))
        ));
    } else {
        unwritten.push(mass.id.clone());
    }
    lines
}

type GenericAxisBounds = (&'static str, [Option<f64>; 2]);

impl Plan {
    /// The component that `joint` moves, with its frame: where it can be either
    /// one, the one that `other` does not move against.
    fn moving(&self, joint: &FeatureId, other: &FeatureId) -> Option<(&OccurrenceId, &Transform)> {
        let [first, second] = &self.attached.get(joint)?.sides;
        let base = |side: &&(Option<OccurrenceId>, Transform)| {
            let other = self.attached.get(other);
            other.is_some_and(|other| other.sides.iter().any(|(on, _)| *on == side.0))
        };
        let sides = if self.child_first.contains(joint) {
            [first, second]
        } else {
            [second, first]
        };
        let mut held = sides
            .into_iter()
            .filter(|(component, _)| component.is_some());
        let only = held.clone().find(|side| !base(side));
        let (component, frame) = only.or_else(|| held.next())?;
        Some((component.as_ref()?, frame))
    }

    pub(super) fn is_empty(&self) -> bool {
        self.occurrences.is_empty()
            && self.bodies.is_empty()
            && self.colliders.is_empty()
            && self.materials.is_empty()
            && self.primitives.is_empty()
    }

    pub(super) fn has_placeholders(&self) -> bool {
        self.has_placeholders
    }

    /// `root` is the occurrence that the writer makes for the root definition.
    pub(super) fn new(ir: &CadIr, length: f64, root: Option<&Occurrence>) -> Self {
        let model = &ir.model;
        let mut occurrences: BTreeMap<OccurrenceId, PrimPhysics> = BTreeMap::new();
        let mut bodies: BTreeMap<BodyId, PrimPhysics> = BTreeMap::new();
        let mut colliders: BTreeMap<BodyId, PrimPhysics> = BTreeMap::new();
        let mut occurrence_velocities: BTreeMap<OccurrenceId, Velocity> = BTreeMap::new();
        let mut body_velocities: BTreeMap<BodyId, Velocity> = BTreeMap::new();
        let mut names = Names::default();
        let materials: BTreeMap<PhysicalMaterialId, String> = model
            .physical_materials
            .iter()
            .map(|material| {
                let name = names.unique(material.name.as_deref().unwrap_or("Material"));
                (material.id.clone(), name)
            })
            .collect();
        let mut by_definition: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for o in model.occurrences.iter().chain(root) {
            by_definition.entry(&o.prototype).or_default().push(&o.id);
        }
        let prototypes: BTreeMap<_, _> = model
            .occurrences
            .iter()
            .chain(root)
            .map(|placed| (&placed.id, &placed.prototype))
            .collect();
        let collider_targets: BTreeMap<_, _> = model
            .colliders
            .iter()
            .rev()
            .map(|c| (&c.id, &c.target.entity))
            .collect();
        let roots: BTreeMap<_, _> = model
            .articulations
            .iter()
            .rev()
            .map(|a| (&a.id, a))
            .collect();
        let mut unplaced: BTreeMap<ProductDefinitionId, BTreeSet<String>> = BTreeMap::new();
        let mut add = |target: &PhysicsTarget, schema: &str, lines: Vec<String>| {
            let collision = matches!(schema, "PhysicsCollisionAPI" | "MaterialBindingAPI")
                || crate::schema::physx::holder(crate::schema::physx::split(schema).0)
                    == Some(crate::schema::physx::Holder::Collision);
            let entry = match target {
                PhysicsTarget::Occurrence { occurrence } => {
                    occurrences.entry(occurrence.clone()).or_default()
                }
                PhysicsTarget::Body { body } if collision => {
                    colliders.entry(body.clone()).or_default()
                }
                PhysicsTarget::Body { body } => bodies.entry(body.clone()).or_default(),
                PhysicsTarget::Definition { definition } => {
                    let Some(placed) = by_definition.get(definition) else {
                        let schemas = unplaced.entry(definition.clone()).or_default();
                        schemas.insert(schema.to_owned());
                        return;
                    };
                    for &occurrence in placed {
                        let entry = occurrences.entry(occurrence.clone()).or_default();
                        entry.0.push(api_schemas(&[schema]));
                        entry.1.extend(lines.iter().cloned());
                    }
                    return;
                }
            };
            entry.0.push(api_schemas(&[schema]));
            entry.1.extend(lines);
        };
        let mut joints: Vec<_> = ir
            .design
            .features
            .iter()
            .filter(|feature| {
                feature.unstated.is_none()
                    && matches!(feature.definition.operation, FeatureOperation::Joint(_))
            })
            .cloned()
            .collect();
        joints.sort_by(|a, b| a.id.cmp(&b.id));
        let mut unwritten_properties = 0;
        let mut rigid: BTreeSet<OccurrenceId> = BTreeSet::new();
        for body in &model.rigid_bodies {
            match &body.target.entity {
                PhysicsTarget::Occurrence { occurrence } => {
                    rigid.insert(occurrence.clone());
                }
                PhysicsTarget::Definition { definition } => {
                    let placed = by_definition.get(definition).into_iter().flatten();
                    rigid.extend(placed.map(|&occurrence| occurrence.clone()));
                }
                PhysicsTarget::Body { .. } => {}
            }
            let mut lines = Vec::new();
            if body.kinematic {
                lines.push("bool physics:kinematicEnabled = 1".to_owned());
            }
            if !body.enabled {
                lines.push("bool physics:rigidBodyEnabled = 0".to_owned());
            }
            let velocity = Velocity {
                linear: body.linear_velocity.and_then(|velocity| {
                    let velocity = velocity.get();
                    let scaled = [velocity.x, velocity.y, velocity.z].map(|value| value / length);
                    if scaled.iter().all(|value| value.is_finite()) {
                        Some(scaled)
                    } else {
                        unwritten_properties += 1;
                        None
                    }
                }),
                angular: body.angular_velocity.and_then(|velocity| {
                    let velocity = velocity.get();
                    let degrees = [velocity.x, velocity.y, velocity.z].map(f64::to_degrees);
                    if degrees.iter().all(|value| value.is_finite()) {
                        Some(degrees)
                    } else {
                        unwritten_properties += 1;
                        None
                    }
                }),
            };
            if velocity.linear.is_some() || velocity.angular.is_some() {
                match &body.target.entity {
                    PhysicsTarget::Occurrence { occurrence } => {
                        occurrence_velocities.insert(occurrence.clone(), velocity);
                    }
                    PhysicsTarget::Body { body } => {
                        body_velocities.insert(body.clone(), velocity);
                    }
                    PhysicsTarget::Definition { definition } => {
                        for &occurrence in by_definition.get(definition).into_iter().flatten() {
                            occurrence_velocities.insert(occurrence.clone(), velocity);
                        }
                    }
                }
            }
            if body.starts_asleep {
                lines.push("bool physics:startsAsleep = 1".to_owned());
            }
            add(&body.target.entity, "PhysicsRigidBodyAPI", lines);
        }
        let resolved = std::cell::LazyCell::new(|| JointSides::new(ir));
        let mut attached = BTreeMap::new();
        let mut couplings = Couplings::new(ir, length);
        for feature in &joints {
            let FeatureOperation::Joint(joint) = &feature.definition.operation else {
                continue;
            };
            if joint_type(joint).is_none() && couplings.prim(&feature.id).is_none() {
                continue;
            }
            let Some(pair) = resolved.of(feature, joint) else {
                continue;
            };
            let place = |id: &OccurrenceId| resolved.placement(Some(id));
            if joint.meeting(place).is_none() {
                continue;
            }
            let places = pair.map(|side| resolved.placement(side.component));
            let sides = Attached {
                apart: resolved.apart(&pair),
                places,
                scales: places.map(|placed| {
                    let rigid = placed.and_then(|placed| placed.scaled_rigid(ROTATION_TOLERANCE));
                    rigid.map_or(1.0, |(_, scale)| scale.get())
                }),
                sides: pair.map(|side| (side.component.cloned(), side.frame)),
            };
            let components = pair.map(|side| side.component.cloned());
            attached.insert(feature.id.clone(), sides);
            for occurrence in components.into_iter().flatten() {
                if rigid.insert(occurrence.clone()) {
                    add(
                        &PhysicsTarget::Occurrence { occurrence },
                        "PhysicsRigidBodyAPI",
                        Vec::new(),
                    );
                }
            }
        }
        let mut joint_settings: BTreeMap<String, PrimPhysics> = BTreeMap::new();
        for articulation in &model.articulations {
            let schema = "PhysicsArticulationRootAPI";
            if let Some(joint) = &articulation.joint {
                let entry = joint_settings.entry(joint.as_str().to_owned()).or_default();
                entry.0.push(api_schemas(&[schema]));
            } else {
                add(&articulation.root.entity, schema, Vec::new());
            }
        }
        let mut trees = Vec::new();
        let mut outside = BTreeSet::new();
        if !model.articulations.is_empty() {
            trees = joint_trees(ir);
            // A distance joint holds no body in place, so no tree has it.
            let distances = joints.iter().filter(|feature| {
                matches!(&feature.definition.operation, FeatureOperation::Joint(joint)
                    if matches!(joint.kind, JointKind::Distance { .. }))
            });
            outside.extend(distances.map(|feature| feature.id.clone()));
        }
        let mut child_first = BTreeSet::new();
        for tree in &trees {
            outside.extend(tree.closing.iter().map(|feature| feature.id.clone()));
            child_first.extend(
                tree.joints
                    .iter()
                    .filter(|held| held.child_side == 0)
                    .map(|held| held.feature.id.clone()),
            );
        }
        let with_settings: BTreeSet<_> = model
            .solver_settings
            .iter()
            .filter_map(|settings| match &settings.target.entity {
                SolverTarget::Joint { joint } => Some(joint),
                _ => None,
            })
            .collect();
        let chained = chain::chained(ir, &trees, |joint| {
            let placed = attached
                .get(joint)
                .is_some_and(|sides| sides.apart.is_some());
            placed && !with_settings.contains(joint)
        });
        let mut filtered: BTreeMap<OccurrenceId, BTreeSet<OccurrenceId>> = BTreeMap::new();
        for joint in &chained {
            if let [(Some(first), _), (Some(second), _)] = &attached[joint].sides {
                let others = filtered.entry(second.clone()).or_default();
                others.insert(first.clone());
            }
        }
        for (occurrence, others) in filtered {
            add(
                &PhysicsTarget::Occurrence { occurrence },
                crate::schema::physics::FILTERED_PAIRS_API,
                vec![chain::filter_line(&others)],
            );
        }
        let mut unwritten_inertias = Vec::new();
        let material_records: BTreeMap<_, _> = model
            .physical_materials
            .iter()
            .map(|material| (&material.id, material))
            .collect();
        let mut lines = |mass: &MassProperties| {
            let material = mass
                .material
                .as_ref()
                .and_then(|id| material_records.get(id).copied());
            let density = cadmpeg_ir::physics::effective_density(mass, material);
            mass_lines(
                mass,
                density,
                length,
                &mut unwritten_inertias,
                &mut unwritten_properties,
            )
        };
        let of_definition: BTreeMap<_, _> = model
            .mass_properties
            .iter()
            .rev()
            .filter_map(|mass| match &mass.target.entity {
                PhysicsTarget::Definition { definition } => Some((definition, mass)),
                _ => None,
            })
            .collect();
        let mut of_occurrence = BTreeSet::new();
        for mass in &model.mass_properties {
            if let PhysicsTarget::Occurrence { occurrence } = &mass.target.entity {
                of_occurrence.insert(occurrence);
                // A prim has one mass schema: what the occurrence leaves out
                // is what its definition states.
                let prototype = prototypes.get(occurrence);
                let general = prototype.and_then(|prototype| of_definition.get(prototype));
                let mass = general.map_or_else(|| mass.clone(), |general| filled(mass, general));
                add(
                    &PhysicsTarget::Occurrence {
                        occurrence: occurrence.clone(),
                    },
                    "PhysicsMassAPI",
                    lines(&mass),
                );
            }
        }
        for mass in &model.mass_properties {
            match &mass.target.entity {
                PhysicsTarget::Occurrence { .. } => {}
                PhysicsTarget::Definition { definition }
                    if by_definition.contains_key(definition) =>
                {
                    let lines = lines(mass);
                    for &occurrence in &by_definition[definition] {
                        if !of_occurrence.contains(occurrence) {
                            let occurrence = occurrence.clone();
                            add(
                                &PhysicsTarget::Occurrence { occurrence },
                                "PhysicsMassAPI",
                                lines.clone(),
                            );
                        }
                    }
                }
                target => add(target, "PhysicsMassAPI", lines(mass)),
            }
        }
        let scope_path = String::new();
        let mut primitives: BTreeMap<ColliderId, Primitive> = BTreeMap::new();
        let mut occurrence_primitives: BTreeMap<OccurrenceId, Vec<ColliderId>> = BTreeMap::new();
        let mut definition_primitives: BTreeMap<ProductDefinitionId, Vec<ColliderId>> =
            BTreeMap::new();
        let mut unshaped_primitives = Vec::new();
        let mut approximations: BTreeMap<BodyId, PrimPhysics> = BTreeMap::new();
        let mut occurrence_approximations: BTreeMap<OccurrenceId, (PrimPhysics, Vec<ColliderId>)> =
            BTreeMap::new();
        let mut dropped_approximations: BTreeSet<ColliderId> = BTreeSet::new();
        for collider in &model.colliders {
            let approximation = match &collider.shape {
                ColliderShape::Exact => None,
                ColliderShape::ConvexHull => Some("convexHull"),
                ColliderShape::ConvexDecomposition => Some("convexDecomposition"),
                ColliderShape::BoundingBox => Some("boundingCube"),
                ColliderShape::BoundingSphere => Some("boundingSphere"),
                ColliderShape::Simplified => Some("meshSimplification"),
                ColliderShape::Native { name } => Some(name.as_str()),
                ColliderShape::Capsule { .. }
                | ColliderShape::Sphere { .. }
                | ColliderShape::Cuboid { .. } => {
                    let Some(prim) = primitive::prim(&collider.shape, length) else {
                        unshaped_primitives.push(collider.id.clone());
                        continue;
                    };
                    let mut physics: PrimPhysics =
                        (vec![api_schemas(&["PhysicsCollisionAPI"])], Vec::new());
                    if !collider.enabled {
                        physics
                            .1
                            .push("bool physics:collisionEnabled = 0".to_owned());
                    }
                    if let Some(material) =
                        collider.material.as_ref().and_then(|id| materials.get(id))
                    {
                        physics.0.push(api_schemas(&["MaterialBindingAPI"]));
                        physics.1.push(format!(
                            "rel material:binding:physics = <{scope_path}/{PHYSICS}/{material}>"
                        ));
                    }
                    match &collider.target.entity {
                        PhysicsTarget::Occurrence { occurrence } => occurrence_primitives
                            .entry(occurrence.clone())
                            .or_default()
                            .push(collider.id.clone()),
                        PhysicsTarget::Definition { definition } => definition_primitives
                            .entry(definition.clone())
                            .or_default()
                            .push(collider.id.clone()),
                        PhysicsTarget::Body { .. } => {}
                    }
                    primitives.insert(collider.id.clone(), Primitive { prim, physics });
                    continue;
                }
            };
            let mut lines = Vec::new();
            if !collider.enabled {
                lines.push("bool physics:collisionEnabled = 0".to_owned());
            }
            add(&collider.target.entity, "PhysicsCollisionAPI", lines);
            if let Some(approximation) = approximation {
                let stated = (
                    vec![api_schemas(&[MESH_COLLISION])],
                    vec![format!(
                        "uniform token physics:approximation = {}",
                        quoted(approximation)
                    )],
                );
                let mut record = |occurrence: &OccurrenceId| {
                    let entry = occurrence_approximations
                        .entry(occurrence.clone())
                        .or_default();
                    if entry.0 .0.is_empty() {
                        entry.0 = stated.clone();
                        entry.1.push(collider.id.clone());
                    } else if entry.0 == stated {
                        entry.1.push(collider.id.clone());
                    } else {
                        dropped_approximations.insert(collider.id.clone());
                    }
                };
                match &collider.target.entity {
                    PhysicsTarget::Body { body } => match approximations.entry(body.clone()) {
                        std::collections::btree_map::Entry::Vacant(entry) => {
                            entry.insert(stated);
                        }
                        std::collections::btree_map::Entry::Occupied(entry) => {
                            if entry.get() != &stated {
                                dropped_approximations.insert(collider.id.clone());
                            }
                        }
                    },
                    PhysicsTarget::Occurrence { occurrence } => record(occurrence),
                    PhysicsTarget::Definition { definition } => match by_definition.get(definition)
                    {
                        Some(placed) => placed.iter().for_each(|&occ| record(occ)),
                        None => add(&collider.target.entity, MESH_COLLISION, Vec::new()),
                    },
                }
            }
            if let Some(material) = collider.material.as_ref().and_then(|id| materials.get(id)) {
                add(
                    &collider.target.entity,
                    "MaterialBindingAPI",
                    vec![format!(
                        "rel material:binding:physics = <{scope_path}/{PHYSICS}/{material}>"
                    )],
                );
            }
        }
        let mut material_settings: BTreeMap<PhysicalMaterialId, PrimPhysics> = BTreeMap::new();
        let mut scene_settings: BTreeMap<PhysicsSceneId, PrimPhysics> = BTreeMap::new();
        let mut unwritten_settings = 0;
        let tree_of: BTreeMap<_, _> = trees
            .iter()
            .enumerate()
            .flat_map(|(index, tree)| {
                tree.joints
                    .iter()
                    .map(move |held| (&held.feature.id, index))
            })
            .collect();
        if !attached.is_empty() {
            couplings.put_beside(ir, &resolved, |joint| child_first.contains(joint));
            couplings.follow(
                ir,
                length,
                &resolved,
                |joint| attached.contains_key(joint),
                |first, second| {
                    model.articulations.is_empty()
                        || tree_of
                            .get(first)
                            .is_some_and(|tree| tree_of.get(second) == Some(tree))
                },
            );
        }
        for settings in model.solver_settings.iter().chain(&couplings.mimics) {
            if super::physx::settings_holder(settings).is_none() {
                unwritten_settings += settings.values.len().max(1);
                continue;
            }
            let (schema, lines, unwritten) = super::physx::lines(settings, length);
            unwritten_settings += unwritten;
            let onto = |entry: &mut PrimPhysics| {
                entry.0.push(schema.clone());
                entry.1.extend(lines.iter().cloned());
            };
            let physics_target = match &settings.target.entity {
                SolverTarget::Occurrence { occurrence } => Some(PhysicsTarget::Occurrence {
                    occurrence: occurrence.clone(),
                }),
                SolverTarget::Definition { definition } => Some(PhysicsTarget::Definition {
                    definition: definition.clone(),
                }),
                SolverTarget::Body { body } => Some(PhysicsTarget::Body { body: body.clone() }),
                SolverTarget::Collider { collider } if primitives.contains_key(collider) => {
                    if let Some(primitive) = primitives.get_mut(collider) {
                        onto(&mut primitive.physics);
                    }
                    None
                }
                SolverTarget::Collider { collider } => {
                    collider_targets.get(collider).copied().cloned()
                }
                SolverTarget::Articulation { articulation } => {
                    let articulation = roots.get(articulation);
                    match articulation.and_then(|articulation| articulation.joint.as_ref()) {
                        Some(joint) => {
                            onto(joint_settings.entry(joint.as_str().to_owned()).or_default());
                            None
                        }
                        None => articulation.map(|articulation| articulation.root.entity.clone()),
                    }
                }
                SolverTarget::Joint { joint } => {
                    onto(joint_settings.entry(joint.as_str().to_owned()).or_default());
                    None
                }
                SolverTarget::PhysicalMaterial { material } => {
                    onto(material_settings.entry(material.clone()).or_default());
                    None
                }
                SolverTarget::Scene { scene } => {
                    onto(scene_settings.entry(scene.clone()).or_default());
                    None
                }
            };
            if let Some(target) = physics_target {
                add(&target, &settings.schema, lines);
            }
        }
        let any_mark = |lines: &[String]| lines.iter().any(|l| l.contains(super::physx::MARK));
        let has_placeholders = occurrences.values().any(|(_, lines)| any_mark(lines))
            || bodies.values().any(|(_, lines)| any_mark(lines))
            || colliders.values().any(|(_, lines)| any_mark(lines))
            || primitives
                .values()
                .any(|primitive| any_mark(&primitive.physics.1))
            || joint_settings.values().any(|(_, lines)| any_mark(lines))
            || material_settings.values().any(|(_, lines)| any_mark(lines))
            || scene_settings.values().any(|(_, lines)| any_mark(lines));
        Self {
            occurrences,
            bodies,
            occurrence_velocities,
            body_velocities,
            colliders,
            approximations,
            occurrence_approximations,
            dropped_approximations,
            materials,
            primitives,
            occurrence_primitives,
            definition_primitives,
            written_primitives: BTreeSet::new(),
            unshaped_primitives,
            unwritten_inertias,
            unplaced,
            joints,
            attached,
            rigid,
            outside,
            child_first,
            chained,
            couplings,
            joint_settings,
            material_settings,
            scene_settings,
            unwritten_settings,
            unwritten_properties,
            has_placeholders,
            scope: String::new(),
        }
    }

    pub(super) fn set_parent(&mut self, parent: &str) {
        let old = format!("<{}/{PHYSICS}/", self.scope);
        let new = format!("<{parent}/{PHYSICS}/");
        for (_, lines) in self
            .occurrences
            .values_mut()
            .chain(self.bodies.values_mut())
            .chain(self.colliders.values_mut())
            .chain(
                self.primitives
                    .values_mut()
                    .map(|primitive| &mut primitive.physics),
            )
            .chain(self.joint_settings.values_mut())
            .chain(self.material_settings.values_mut())
            .chain(self.scene_settings.values_mut())
        {
            for line in lines.iter_mut() {
                if line.contains(&old) {
                    *line = line.replace(&old, &new);
                }
            }
        }
        parent.clone_into(&mut self.scope);
    }

    /// The physics of the occurrence `id`, whose prim is in the coordinates
    /// that `above` places in those of the stage before `turn`.
    pub(super) fn occurrence(
        &self,
        id: &OccurrenceId,
        above: Option<Transform>,
        turn: Option<f64>,
        unwritten_properties: &mut usize,
    ) -> PrimPhysics {
        let mut physics = self.occurrences.get(id).cloned().unwrap_or_default();
        if let Some(velocity) = self.occurrence_velocities.get(id) {
            let placed = above.map_or(*velocity, |above| velocity.placed(above));
            // A placement that is no similarity turns no angular velocity.
            if velocity.angular.is_some() && placed.angular.is_none() {
                *unwritten_properties += 1;
            }
            let velocity = placed;
            physics.1.extend(velocity.lines(turn));
        }
        physics
    }

    /// Whether the occurrence `id` moves as a rigid body.
    pub(super) fn is_rigid(&self, id: &OccurrenceId) -> bool {
        self.rigid.contains(id)
    }

    pub(super) fn body(&self, id: &BodyId, turn: Option<f64>) -> PrimPhysics {
        let mut physics = self.bodies.get(id).cloned().unwrap_or_default();
        if let Some(velocity) = self.body_velocities.get(id) {
            physics.1.extend(velocity.lines(turn));
        }
        physics
    }

    pub(super) fn has_occurrence(
        &self,
        id: &OccurrenceId,
        prototype: &ProductDefinitionId,
    ) -> bool {
        self.occurrences.contains_key(id)
            || self.occurrence_velocities.contains_key(id)
            || self.occurrence_approximations.contains_key(id)
            || self.has_primitives(Some(id), Some(prototype))
    }

    pub(super) fn occurrence_approximation(
        &self,
        id: &OccurrenceId,
    ) -> Option<&(PrimPhysics, Vec<ColliderId>)> {
        self.occurrence_approximations.get(id)
    }

    pub(super) fn has_primitives(
        &self,
        occurrence: Option<&OccurrenceId>,
        definition: Option<&ProductDefinitionId>,
    ) -> bool {
        occurrence.is_some_and(|id| self.occurrence_primitives.contains_key(id))
            || definition.is_some_and(|id| self.definition_primitives.contains_key(id))
    }

    pub(super) fn primitives(
        &mut self,
        occurrence: Option<&OccurrenceId>,
        definition: Option<&ProductDefinitionId>,
    ) -> Vec<Primitive> {
        let ids: Vec<ColliderId> = occurrence
            .and_then(|id| self.occurrence_primitives.get(id))
            .into_iter()
            .chain(definition.and_then(|id| self.definition_primitives.get(id)))
            .flatten()
            .cloned()
            .collect();
        let mut out = Vec::new();
        for id in ids {
            if let Some(primitive) = self.primitives.get(&id) {
                out.push(primitive.clone());
                self.written_primitives.insert(id);
            }
        }
        out
    }

    pub(super) fn unwritten_primitives(&self) -> Vec<&ColliderId> {
        let mut out: Vec<&ColliderId> = self
            .primitives
            .keys()
            .filter(|id| !self.written_primitives.contains(*id))
            .chain(&self.unshaped_primitives)
            .collect();
        out.sort();
        out
    }

    /// The bodies that a rigid body, a mass or a velocity acts on.
    pub(super) fn body_targets(&self) -> impl Iterator<Item = &BodyId> {
        self.bodies.keys()
    }

    pub(super) fn collider_targets(&self) -> impl Iterator<Item = &BodyId> {
        self.colliders.keys()
    }

    pub(super) fn collider(&self, id: &BodyId) -> PrimPhysics {
        self.colliders.get(id).cloned().unwrap_or_default()
    }

    pub(super) fn approximation(&self, id: &BodyId) -> Option<&PrimPhysics> {
        self.approximations.get(id)
    }
}

fn forced_generic(joint: &Joint) -> bool {
    joint
        .native_options
        .get("usd:jointType")
        .and_then(cadmpeg_ir::design::options::NativeOption::literal_text)
        == Some("PhysicsJoint")
}

fn joint_type(joint: &Joint) -> Option<&'static str> {
    let generic = match &joint.kind {
        JointKind::Motion { motion, limits, .. } => {
            forced_generic(joint)
                || matches!(
                    motion,
                    JointMotion::Planar { .. } | JointMotion::PinSlot { .. }
                )
                || matches!(motion, JointMotion::Native(name) if matches!(name.as_str(), "usd:PhysicsJoint" | "PhysicsJoint"))
                || matches!(motion, JointMotion::Ball) && !limits.is_empty()
        }
        _ => false,
    };
    Some(match &joint.kind {
        JointKind::Motion { axes: Some(_), .. } => return None,
        JointKind::Motion { .. } if generic => "PhysicsJoint",
        JointKind::Motion { motion, .. } => match motion {
            JointMotion::Rigid => "PhysicsFixedJoint",
            JointMotion::Revolute { .. } => "PhysicsRevoluteJoint",
            JointMotion::Slider { .. } => "PhysicsPrismaticJoint",
            JointMotion::Cylindrical { .. } => "PhysicsJoint",
            JointMotion::Ball => "PhysicsSphericalJoint",
            _ => return None,
        },
        JointKind::Distance { .. } => "PhysicsDistanceJoint",
        _ => return None,
    })
}

fn generic_limits(joint: &Joint, scale: f64) -> Option<Vec<GenericAxisBounds>> {
    const LOCKED: [Option<f64>; 2] = [Some(1.0), Some(-1.0)];
    let JointKind::Motion { motion, limits, .. } = &joint.kind else {
        return None;
    };
    let mut result = Vec::new();
    for freedom in DriveAxis::ALL {
        let name = crate::joint::instance(freedom);
        let free = motion.leaves(freedom);
        if free == Some(false) {
            result.push((name, LOCKED));
            continue;
        }
        let bound = limits
            .iter()
            .filter(|entry| entry.freedom() == freedom)
            .find_map(|entry| match entry {
                AxisLimits::Rotation { limits, .. } => {
                    Some(literals(limits.as_ref()?, |angle| angle.get().to_degrees()))
                }
                AxisLimits::Translation { limits, .. } => {
                    Some(literals(limits.as_ref()?, |length| length.get() / scale))
                }
            });
        if free.is_none() && bound == Some([Some(0.0); 2]) {
            result.push((name, LOCKED));
        } else if free.is_some() || bound.iter().flatten().any(Option::is_some) {
            // Newton locks a degree of freedom with no limit schema.
            result.push((name, bound.unwrap_or_default()));
        }
    }
    Some(result)
}

/// The coordinates that a joint has where the document places its components,
/// each with its instance name, in degrees or millimetres. `apart` is the
/// place of the second written frame in the first. A rotation is left out
/// where the joint leaves more than one.
fn positions(
    joint: &Joint,
    joint_type: &str,
    generic: bool,
    apart: &Transform,
) -> Vec<(&'static str, f64)> {
    let JointKind::Motion { motion, .. } = &joint.kind else {
        return Vec::new();
    };
    let z = DesignAxis::Z;
    let freedoms: Vec<DriveAxis> = if generic {
        let free = |freedom: &DriveAxis| motion.leaves(*freedom) == Some(true);
        DriveAxis::ALL.into_iter().filter(free).collect()
    } else {
        let [turn, slide] = [
            DriveAxis::Rotation { axis: z },
            DriveAxis::Translation { axis: z },
        ];
        match motion {
            JointMotion::Revolute { .. } => vec![turn],
            JointMotion::Slider { .. } => vec![slide],
            JointMotion::Cylindrical { .. } => vec![slide, turn],
            _ => Vec::new(),
        }
    };
    let turns = freedoms
        .iter()
        .filter(|freedom| matches!(freedom, DriveAxis::Rotation { .. }));
    let one_turn = turns.count() < 2;
    freedoms
        .into_iter()
        .filter_map(|freedom| {
            let coordinate = freedom.coordinate(apart);
            let instance = match (joint_type, freedom) {
                ("PhysicsRevoluteJoint", _) => "angular",
                ("PhysicsPrismaticJoint", _) => "linear",
                _ => crate::joint::instance(freedom),
            };
            match freedom {
                DriveAxis::Rotation { .. } => {
                    one_turn.then_some((instance, coordinate.to_degrees()))
                }
                DriveAxis::Translation { .. } => Some((instance, coordinate)),
            }
        })
        .collect()
}

fn literals<Q>(bounds: &Bounds<Q>, value: impl Fn(&Q) -> f64) -> [Option<f64>; 2] {
    [&bounds.min, &bounds.max].map(|bound| match bound {
        Some(Dimension::Literal(bound)) => Some(value(bound)),
        _ => None,
    })
}

fn finite_float(value: f64) -> Option<String> {
    value.is_finite().then(|| float(normalize_zero(value)))
}

fn finite_floats<const N: usize>(values: [f64; N]) -> Option<String> {
    values
        .iter()
        .all(|value| value.is_finite())
        .then(|| floats(&values.map(normalize_zero)))
}

impl Writer<'_> {
    fn emit_joint_float(&mut self, line_prefix: &str, value: f64) {
        match finite_float(value) {
            Some(text) => self.out.line(&format!("{line_prefix}{text}")),
            None => self.unwritten.joint_properties += 1,
        }
    }

    /// Writes `drive` of a prim whose zero is at the coordinate `zero`.
    fn drive_lines(&mut self, instance: &str, drive: &JointDrive, zero: f64) {
        let factors =
            crate::joint::DriveFactors::for_axis(drive.axis, self.millimetres_per_unit, 1.0);
        let name = |field: &str| format!("drive:{instance}:physics:{field}");
        if drive.mode == DriveMode::Acceleration {
            self.out.line(&format!(
                "uniform token {} = \"acceleration\"",
                name("type")
            ));
        }
        for (field, value, factor) in [
            (
                "targetPosition",
                drive
                    .target_position
                    .map(cadmpeg_ir::scalar::FiniteReal::get)
                    // A spring without a target pulls to zero.
                    .or((zero != 0.0 && drive.stiffness.is_some()).then_some(0.0))
                    .map(|position| position - zero),
                factors.position,
            ),
            (
                "targetVelocity",
                drive
                    .target_velocity
                    .map(cadmpeg_ir::scalar::FiniteReal::get),
                factors.position,
            ),
            (
                "stiffness",
                drive
                    .stiffness
                    .map(cadmpeg_ir::scalar::NonNegativeReal::get),
                factors.response,
            ),
            (
                "damping",
                drive.damping.map(cadmpeg_ir::scalar::NonNegativeReal::get),
                factors.response,
            ),
            (
                "maxForce",
                drive
                    .max_force
                    .map(cadmpeg_ir::scalar::NonNegativeReal::get),
                factors.limit,
            ),
        ] {
            if let Some(value) = value {
                self.emit_joint_float(&format!("float {} = ", name(field)), value / factor);
            }
        }
    }

    fn frame_lines(&mut self, side: usize, frame: &Transform) {
        let [r0, r1, r2] = frame.affine_rows();
        match finite_floats([r0[3], r1[3], r2[3]].map(|value| value / self.millimetres_per_unit)) {
            Some(text) => self
                .out
                .line(&format!("point3f physics:localPos{side} = {text}")),
            None => self.unwritten.joint_properties += 1,
        }
        let Some(rotation) = quaternion(frame) else {
            self.unwritten.joint_properties += 1;
            return;
        };
        self.out.line(&format!(
            "quatf physics:localRot{side} = {}",
            floats(&rotation.map(normalize_zero))
        ));
    }

    pub(super) fn joint(&mut self, feature: &Feature, names: &mut Names) -> bool {
        let FeatureOperation::Joint(joint) = &feature.definition.operation else {
            return false;
        };
        let coupling = self.physics.couplings.prim(&feature.id).cloned();
        let Some(joint_type) = joint_type(joint).or(coupling.as_ref().map(|prim| prim.kind)) else {
            return self.physics.couplings.holds(&feature.id);
        };
        let generic = joint_type == "PhysicsJoint"
            && !matches!(
                &joint.kind,
                JointKind::Motion {
                    motion: JointMotion::Cylindrical { .. },
                    ..
                }
            )
            || forced_generic(joint);
        let axis = match &joint.kind {
            JointKind::Motion {
                motion:
                    JointMotion::Revolute { axis }
                    | JointMotion::Slider { axis }
                    | JointMotion::Cylindrical { axis },
                ..
            } if !generic => *axis,
            _ => DesignAxis::Z,
        };
        let Some(meeting) = joint.meeting(|id| self.occurrences.get(id)?.transform) else {
            return false;
        };
        let turn = crate::joint::alignment(axis);
        let steps = [meeting.first, meeting.second].map(|step| step.compose(turn));
        let [Ok(first), Ok(second)] = steps else {
            return false;
        };
        let Some(attached) = self.physics.attached.get(&feature.id) else {
            return false;
        };
        let mut apart = attached.apart.and_then(|apart| {
            let first = first.try_inverse_affine().ok()?;
            first.compose(apart).ok()?.compose(second).ok()
        });
        let mut sides = Vec::new();
        let mut scales = attached.scales;
        let mut places = attached.places;
        let aside = self.physics.couplings.aside(&feature.id);
        for ((((component, frame), step), scale), place) in attached
            .sides
            .iter()
            .zip([first, second])
            .zip(scales)
            .zip(places)
        {
            let Some(mut frame) = stepped(*frame, step, scale) else {
                return false;
            };
            if let Some(aside) = aside {
                let Some(moved) = place.and_then(|place| aside_in(frame, aside, place)) else {
                    return false;
                };
                frame = moved;
            }
            let body = match component {
                Some(id) => match self.paths.get(id) {
                    Some(path) => Some(path.clone()),
                    None => return false,
                },
                None => {
                    // The world is outside the prim that turns the model.
                    if let Some(turn) = self.turn {
                        let Ok(turned) = super::turn_transform(turn).compose(frame) else {
                            return false;
                        };
                        frame = turned;
                    }
                    None
                }
            };
            sides.push((body, frame));
        }
        if sides.iter().all(|(body, _)| body.is_none()) {
            return false;
        }
        let child_first = self.physics.child_first.contains(&feature.id);
        if child_first {
            // The frames of a joint that is not generic have the axis of its
            // motion along z.
            let half_turn = crate::joint::half_turn(match &joint.kind {
                JointKind::Motion {
                    motion:
                        JointMotion::Revolute { axis }
                        | JointMotion::Slider { axis }
                        | JointMotion::Cylindrical { axis }
                        | JointMotion::Planar { axis },
                    ..
                } if generic => *axis,
                _ => DesignAxis::Z,
            });
            for (_, frame) in &mut sides {
                let Ok(turned) = frame.compose(half_turn) else {
                    return false;
                };
                *frame = turned;
            }
            apart = apart.and_then(|apart| {
                let back = apart.try_inverse_affine().ok()?;
                half_turn.compose(back).ok()?.compose(half_turn).ok()
            });
        }
        let on = |side: usize, member: &FeatureId| {
            let component = &attached.sides[side].0;
            let member = self.physics.attached.get(member);
            member.is_some_and(|member| member.sides.iter().any(|(on, _)| on == component))
        };
        let coupled_last = coupling
            .as_ref()
            .is_some_and(|prim| !on(0, &prim.members[0]) && on(1, &prim.members[0]));
        if child_first
            || coupled_last
            || (joint_type == "PhysicsFixedJoint" && sides[1].0.is_none())
        {
            sides.swap(0, 1);
            scales.swap(0, 1);
            places.swap(0, 1);
        }
        // PhysX couples nothing where a body is not on the joint of its side.
        for (side, prim) in coupling.iter().flat_map(|prim| [(0, prim), (1, prim)]) {
            let [own, other] = [&prim.members[side], &prim.members[1 - side]];
            if on(if coupled_last { 1 - side } else { side }, own) {
                continue;
            }
            let Some((component, frame)) = self.physics.moving(own, other) else {
                return false;
            };
            let Some(path) = self.paths.get(component) else {
                return false;
            };
            sides[side] = (Some(path.clone()), *frame);
            apart = None;
        }
        // The coordinate that is the zero of the prim, and its value in the
        // units of the limits.
        let zero = self.physics.couplings.zero(&feature.id);
        let turns = joint_type == "PhysicsRevoluteJoint";
        let shown_zero = if turns {
            zero.to_degrees()
        } else {
            zero / self.millimetres_per_unit
        };
        if zero != 0.0 {
            let step = coupling::moved(zero, turns);
            let Some(frame) = step.and_then(|step| stepped(sides[0].1, step, scales[0])) else {
                return false;
            };
            sides[0].1 = frame;
        }
        let name = names.unique(feature.name.as_deref().unwrap_or("Joint"));
        let sense_unwritten = match &joint.alignment {
            None => false,
            Some(Alignment::Aligned | Alignment::Opposed) => {
                !matches!(joint.kind, JointKind::Motion { .. })
            }
            Some(Alignment::Nearest | Alignment::Native(_)) => true,
        };
        self.unwritten.joint_properties +=
            usize::from(sense_unwritten) + meeting.free_offsets + joint.source_settings.len();
        let mut applied = Vec::new();
        let mut drives = Vec::new();
        let mut angular = [None, None];
        let mut linear = [None, None];
        if let JointKind::Motion {
            limits,
            drives: stated,
            ..
        } = &joint.kind
        {
            let mut seen_angular = false;
            let mut seen_linear = false;
            for limit in limits {
                match limit {
                    AxisLimits::Rotation {
                        axis: limited,
                        limits: bounds,
                        rest,
                    } => {
                        if generic
                            || (matches!(joint_type, "PhysicsRevoluteJoint" | "PhysicsJoint")
                                && *limited == axis
                                && !seen_angular)
                        {
                            self.unwritten.joint_properties += usize::from(rest.is_some());
                            if let Some(bounds) = bounds {
                                let mut values = [None, None];
                                for (slot, bound) in
                                    values.iter_mut().zip([&bounds.min, &bounds.max])
                                {
                                    match bound {
                                        Some(Dimension::Literal(value)) => {
                                            *slot = Some(value.get().to_degrees());
                                        }
                                        Some(_) => self.unwritten.joint_properties += 1,
                                        None => {}
                                    }
                                }
                                if !generic {
                                    if matches!(values, [Some(min), Some(max)] if bounds_reversed(&min, &max))
                                    {
                                        self.unwritten.joint_properties += 1;
                                        values = [None, None];
                                    }
                                    angular = values;
                                    seen_angular = values.iter().any(Option::is_some);
                                }
                            }
                        } else {
                            self.unwritten.joint_properties += 1;
                        }
                    }
                    AxisLimits::Translation {
                        axis: limited,
                        limits: bounds,
                        rest,
                    } => {
                        if generic
                            || (matches!(joint_type, "PhysicsPrismaticJoint" | "PhysicsJoint")
                                && *limited == axis
                                && !seen_linear)
                        {
                            self.unwritten.joint_properties += usize::from(rest.is_some());
                            if let Some(bounds) = bounds {
                                let mut values = [None, None];
                                for (slot, bound) in
                                    values.iter_mut().zip([&bounds.min, &bounds.max])
                                {
                                    match bound {
                                        Some(Dimension::Literal(value)) => {
                                            *slot = Some(value.get() / self.millimetres_per_unit);
                                        }
                                        Some(_) => self.unwritten.joint_properties += 1,
                                        None => {}
                                    }
                                }
                                if !generic {
                                    if matches!(values, [Some(min), Some(max)] if bounds_reversed(&min, &max))
                                    {
                                        self.unwritten.joint_properties += 1;
                                        values = [None, None];
                                    }
                                    linear = values;
                                    seen_linear = values.iter().any(Option::is_some);
                                }
                            }
                        } else {
                            self.unwritten.joint_properties += 1;
                        }
                    }
                }
            }
            let index = |axis| match axis {
                DesignAxis::X => 0,
                DesignAxis::Y => 1,
                DesignAxis::Z => 2,
            };
            let turned = |source| {
                [DesignAxis::X, DesignAxis::Y, DesignAxis::Z][(index(source) + 5 - index(axis)) % 3]
            };
            for drive in stated {
                let instance = match (joint_type, &drive.axis) {
                    ("PhysicsRevoluteJoint", DriveAxis::Rotation { axis: source })
                        if turned(*source) == DesignAxis::Z =>
                    {
                        "angular".to_owned()
                    }
                    ("PhysicsPrismaticJoint", DriveAxis::Translation { axis: source })
                        if turned(*source) == DesignAxis::Z =>
                    {
                        "linear".to_owned()
                    }
                    ("PhysicsJoint", DriveAxis::Rotation { axis: source }) => {
                        let axis = turned(*source);
                        crate::joint::instance(DriveAxis::Rotation { axis }).to_owned()
                    }
                    ("PhysicsJoint", DriveAxis::Translation { axis: source }) => {
                        let axis = turned(*source);
                        crate::joint::instance(DriveAxis::Translation { axis }).to_owned()
                    }
                    _ => {
                        self.unwritten.joint_drives += 1;
                        continue;
                    }
                };
                applied.push(format!("PhysicsDriveAPI:{instance}"));
                drives.push((instance, drive.clone()));
            }
        }
        if let Some(value) = &feature.suppressed {
            if !matches!(value, Dimension::Literal(_)) {
                self.unwritten.joint_properties += 1;
            }
        }
        let generic_limits = generic
            .then(|| generic_limits(joint, self.millimetres_per_unit))
            .flatten();
        let limit_axes: &[&str] = if joint_type == "PhysicsJoint" && !generic {
            &["transX", "transY", "rotX", "rotY"]
        } else {
            &[]
        };
        let free_limits: Vec<GenericAxisBounds> = if !generic && joint_type == "PhysicsJoint" {
            vec![("rotZ", angular), ("transZ", linear)]
        } else {
            Vec::new()
        };
        for axis in limit_axes
            .iter()
            .copied()
            .chain(free_limits.iter().map(|(axis, _)| *axis))
            .chain(generic_limits.iter().flatten().map(|(axis, _)| *axis))
        {
            applied.push(format!("PhysicsLimitAPI:{axis}"));
        }
        let (settings_schemas, settings_lines) = self
            .physics
            .joint_settings
            .get(feature.id.as_str())
            .cloned()
            .unwrap_or_default();
        let positions: Vec<(&'static str, f64)> = apart
            .map(|apart| positions(joint, joint_type, generic, &apart))
            .unwrap_or_default()
            .into_iter()
            .map(|(instance, position)| match instance {
                "transX" | "transY" | "transZ" | "linear" => (instance, position),
                _ => {
                    let bounds = generic_limits.iter().flatten().chain(&free_limits);
                    let bounds = bounds
                        .filter(|(axis, _)| *axis == instance)
                        .map(|(_, bounds)| *bounds);
                    let bounds = bounds.chain((instance == "angular").then_some(angular));
                    let bounds = bounds.last().unwrap_or_default();
                    (instance, turn_within(position, bounds, 360.0))
                }
            })
            .map(|(instance, position)| {
                let zero = if turns { shown_zero } else { zero };
                (instance, position - zero)
            })
            .filter(|(_, position)| position.abs() > STILL)
            .map(|(instance, position)| match instance {
                "transX" | "transY" | "transZ" | "linear" => {
                    (instance, position / self.millimetres_per_unit)
                }
                _ => (instance, position),
            })
            .filter(|(instance, _)| {
                let schema = format!("PhysicsJointStateAPI:{instance}");
                !settings_schemas
                    .iter()
                    .any(|stated| stated.contains(&schema))
            })
            .collect();
        let first_place = places[0].filter(|_| self.physics.chained.contains(&feature.id));
        if let Some(place) = first_place {
            self.unwritten.joint_properties += joint.native_options.len();
            let Ok(sides) = sides.try_into() else {
                return false;
            };
            let limits = generic_limits.into_iter().flatten().chain(free_limits);
            let chain = Chain {
                id: &feature.id,
                source_name: feature.name.as_deref(),
                name,
                joint,
                sides,
                place,
                limits: limits.collect(),
                positions,
                drives,
            };
            return self.chain(&chain, names);
        }
        applied.extend(
            positions
                .iter()
                .map(|(instance, _)| format!("PhysicsJointStateAPI:{instance}")),
        );
        let mut metadata = if applied.is_empty() {
            Vec::new()
        } else {
            vec![api_schemas(&applied)]
        };
        metadata.extend(settings_schemas);
        metadata.extend(super::display_name(feature.name.as_deref(), &name));
        self.prim_head(&format!("def {joint_type}"), &name, &metadata);
        self.out.open();
        self.target_paths.insert(
            super::physx::joint_placeholder(feature.id.as_str()),
            self.out.path(),
        );
        let path = self.out.path();
        self.scene.hold_prim(feature.id.as_str(), &path);
        for line in &settings_lines {
            self.out.line(line);
        }
        for (side, (body, frame)) in sides.iter().enumerate() {
            if let Some(body) = body {
                self.out.line(&format!("rel physics:body{side} = <{body}>"));
            }
            self.frame_lines(side, frame);
        }
        if feature.is_suppressed() {
            self.out.line("bool physics:jointEnabled = 0");
        }
        {
            use cadmpeg_ir::design::options::NativeOption;
            for (key, value) in &joint.native_options {
                if key.as_str() == "usd:jointType" && joint_type == "PhysicsJoint" {
                    continue;
                }
                let line = match (key.as_str(), value) {
                    ("usd:physics:axis", NativeOption::Text(Dimension::Literal(value)))
                        if joint_type == "PhysicsSphericalJoint"
                            && matches!(value.as_str(), "X" | "Y" | "Z") =>
                    {
                        Some(format!(
                            "uniform token physics:axis = \"{}\"",
                            value.as_str()
                        ))
                    }
                    (
                        "usd:physics:collisionEnabled",
                        NativeOption::Bool(Dimension::Literal(value)),
                    ) => Some(format!(
                        "bool physics:collisionEnabled = {}",
                        u8::from(*value)
                    )),
                    (name, value) => {
                        let scalar = match (name, value) {
                            (
                                "usd:physics:breakForce" | "usd:physics:breakTorque",
                                NativeOption::Real(Dimension::Literal(v)),
                            ) => Some(v.get()),
                            (
                                "usd:physics:coneAngle0Limit" | "usd:physics:coneAngle1Limit",
                                NativeOption::Angle(Dimension::Literal(v)),
                            ) if joint_type == "PhysicsSphericalJoint" => Some(v.get()),
                            _ => None,
                        };
                        scalar.zip(name.strip_prefix("usd:")).and_then(|(v, name)| {
                            crate::joint::real_option_factor(name, self.millimetres_per_unit, 1.0)
                                .and_then(|factor| crate::joint::to_scene(v, factor))
                                .map(|scene| {
                                    format!("float {name} = {}", float(normalize_zero(scene)))
                                })
                        })
                    }
                };
                if let Some(line) = line {
                    self.out.line(&line);
                } else {
                    self.unwritten.joint_properties += 1;
                }
            }
        }
        let outside = matches!(joint.kind, JointKind::Coupling { .. })
            || self.physics.outside.contains(&feature.id);
        if let Some(outside) = outside.then_some(true).or(joint.outside_articulation) {
            self.out.line(&format!(
                "bool physics:excludeFromArticulation = {}",
                u8::from(outside)
            ));
        }
        if let Some(prim) = &coupling {
            self.coupling_lines(prim);
        }
        let axis_limits = if joint_type == "PhysicsRevoluteJoint" {
            angular
        } else {
            linear
        };
        let distance = match &joint.kind {
            JointKind::Distance { distance, limits } => match distance {
                Some(Dimension::Literal(value)) if value.get() >= 0.0 => {
                    self.unwritten.joint_properties += usize::from(limits.is_some());
                    [Some(value.get()), Some(value.get())]
                }
                Some(_) => {
                    self.unwritten.joint_properties += 1 + usize::from(limits.is_some());
                    [None, None]
                }
                None => {
                    let mut values = [None, None];
                    if let Some(bounds) = limits {
                        for (slot, bound) in values.iter_mut().zip([&bounds.min, &bounds.max]) {
                            match bound {
                                Some(Dimension::Literal(value)) if value.get() >= 0.0 => {
                                    *slot = Some(value.get());
                                }
                                Some(_) => self.unwritten.joint_properties += 1,
                                None => {}
                            }
                        }
                    }
                    values
                }
            },
            _ => [None, None],
        };
        if matches!(joint_type, "PhysicsRevoluteJoint" | "PhysicsPrismaticJoint") {
            self.out.line("uniform token physics:axis = \"Z\"");
            for (bound, limit) in ["lower", "upper"].into_iter().zip(axis_limits) {
                if let Some(limit) = limit {
                    let name = format!("float physics:{bound}Limit = ");
                    self.emit_joint_float(&name, limit - shown_zero);
                }
            }
        }
        for (name, value) in ["physics:minDistance", "physics:maxDistance"]
            .into_iter()
            .zip(distance)
        {
            if let Some(value) = value {
                self.emit_joint_float(
                    &format!("float {name} = "),
                    value / self.millimetres_per_unit,
                );
            }
        }
        for axis in limit_axes {
            // A low limit above the high limit locks the degree of freedom.
            self.out
                .line(&format!("float limit:{axis}:physics:low = 1"));
            self.out
                .line(&format!("float limit:{axis}:physics:high = -1"));
        }
        for (axis, [low, high]) in free_limits.iter().chain(generic_limits.iter().flatten()) {
            if let Some(low) = low {
                self.emit_joint_float(&format!("float limit:{axis}:physics:low = "), *low);
            }
            if let Some(high) = high {
                self.emit_joint_float(&format!("float limit:{axis}:physics:high = "), *high);
            }
        }
        for (instance, position) in positions {
            self.emit_joint_float(
                &format!("float state:{instance}:physics:position = "),
                position,
            );
        }
        for (instance, drive) in &drives {
            self.drive_lines(instance, drive, zero);
        }
        self.out.close();
        true
    }

    pub(super) fn joints(&mut self, names: &mut Names) {
        let model = &self.ir.model;
        if model.physical_materials.is_empty()
            && self.physics.joints.is_empty()
            && model.physics_scenes.is_empty()
        {
            return;
        }
        names.reserve(PHYSICS);
        self.prim_head("def Scope", PHYSICS, &[]);
        self.out.open();
        let mut children = Names::default();
        for scene in &model.physics_scenes {
            let name = children.unique(scene.name.as_deref().unwrap_or("PhysicsScene"));
            let (settings_schemas, settings_lines) = self
                .physics
                .scene_settings
                .get(&scene.id)
                .cloned()
                .unwrap_or_default();
            let mut metadata = settings_schemas;
            metadata.extend(super::display_name(scene.name.as_deref(), &name));
            self.prim_head("def PhysicsScene", &name, &metadata);
            self.out.open();
            if let Some(direction) = scene.gravity_direction {
                let direction = cadmpeg_ir::math::Vector3::from(direction);
                self.out.line(&format!(
                    "vector3f physics:gravityDirection = {}",
                    floats(
                        &super::turned(self.turn, [direction.x, direction.y, direction.z])
                            .map(normalize_zero)
                    )
                ));
            }
            if let Some(magnitude) = scene.gravity_magnitude {
                match finite_float(magnitude.get() / self.millimetres_per_unit) {
                    Some(text) => self
                        .out
                        .line(&format!("float physics:gravityMagnitude = {text}")),
                    None => self.unwritten.physics_properties += 1,
                }
            }
            for line in &settings_lines {
                self.out.line(line);
            }
            self.out.close();
        }
        for material in &model.physical_materials {
            let name = self
                .physics
                .materials
                .get(&material.id)
                .cloned()
                .unwrap_or_else(|| "Material".to_owned());
            children.reserve(&name);
            let (settings_schemas, settings_lines) = self
                .physics
                .material_settings
                .get(&material.id)
                .cloned()
                .unwrap_or_default();
            let mut metadata = vec![api_schemas(&["PhysicsMaterialAPI"])];
            if material.data.is_some() {
                metadata.push(api_schemas(&[crate::design::MATERIAL_DATA_API]));
            }
            metadata.extend(settings_schemas);
            metadata.extend(super::display_name(material.name.as_deref(), &name));
            self.prim_head("def Material", &name, &metadata);
            self.out.open();
            let path = self.out.path();
            self.scene
                .hold(material.id.as_str(), &path, crate::design::MATERIAL, None);
            for line in &settings_lines {
                self.out.line(line);
            }
            for (field, value) in [
                (
                    "density",
                    material
                        .density
                        .map(|value| value.get() * density_scale(self.millimetres_per_unit)),
                ),
                (
                    "staticFriction",
                    material
                        .static_friction
                        .map(cadmpeg_ir::scalar::NonNegativeReal::get),
                ),
                (
                    "dynamicFriction",
                    material
                        .dynamic_friction
                        .map(cadmpeg_ir::scalar::NonNegativeReal::get),
                ),
                (
                    "restitution",
                    material
                        .restitution
                        .map(cadmpeg_ir::scalar::NonNegativeReal::get),
                ),
            ] {
                if let Some(value) = value {
                    match finite_float(value) {
                        Some(text) => self.out.line(&format!("float physics:{field} = {text}")),
                        None => self.unwritten.physics_properties += 1,
                    }
                }
            }
            if let Some(data) = &material.data {
                self.material_data(data);
            }
            self.out.close();
        }
        for feature in std::mem::take(&mut self.physics.joints) {
            if !self.joint(&feature, &mut children) {
                self.unwritten.joints += 1;
            }
        }
        self.tendons(&mut children);
        self.out.close();
    }
}

#[cfg(test)]
mod tests;
