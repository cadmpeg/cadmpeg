// SPDX-License-Identifier: Apache-2.0
//! Writes the physical records as `UsdPhysics` schemas (spec §16).
//!
//! The layer's mass unit is the kilogram and its length unit the millimetre.
//! Rigid bodies, articulation roots, and mass properties of occurrences go
//! on the occurrences' prims; colliders and mass properties of bodies go on
//! the bodies' geometry prims. Physical materials and joints are prims of a
//! `Physics` scope. A joint's bodies are rigid bodies: an occurrence that a
//! joint connects and that no rigid body names applies `PhysicsRigidBodyAPI`.

mod primitive;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::construction::FrameAxis as DesignAxis;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ops::shared::{
    AxisLimits, Coupling, DriveAxis, DriveMode, Joint, JointKind, JointMotion,
};
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::ids::{
    BodyId, ColliderId, OccurrenceId, PhysicalMaterialId, PhysicsSceneId, ProductDefinitionId,
};
use cadmpeg_ir::physics::solver::SolverTarget;
use cadmpeg_ir::physics::{ColliderShape, MassProperties, PhysicsTarget};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use super::text::{float, floats, quoted, Names};
use super::Writer;

/// Name of the scope that holds physical materials and joints.
pub(super) const PHYSICS: &str = "Physics";
/// Scene-unit density per kilogram per cubic millimetre, for `length`
/// millimetres per scene unit.
fn density_scale(length: f64) -> f64 {
    length.powi(3)
}

/// The schemas and properties of one prim.
pub(super) type PrimPhysics = (Vec<String>, Vec<String>);

/// The initial velocities of a rigid body: linear in scene units per
/// second and angular in degrees per second, in the coordinates of the
/// model.
#[derive(Debug, Clone, Copy, Default)]
struct Velocity {
    linear: Option<[f64; 3]>,
    angular: Option<[f64; 3]>,
}

impl Velocity {
    /// The velocity attributes of a prim whose transform turns its parent
    /// space by `turn` from the model's.
    fn lines(self, turn: Option<f64>) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(linear) = self.linear {
            lines.push(format!(
                "vector3f physics:velocity = {}",
                floats(&super::turned(turn, linear))
            ));
        }
        if let Some(angular) = self.angular {
            lines.push(format!(
                "vector3f physics:angularVelocity = {}",
                floats(&super::turned(turn, angular))
            ));
        }
        lines
    }
}

/// A primitive collider to write as a child prim of its target's prim.
#[derive(Debug, Clone)]
pub(super) struct Primitive {
    pub(super) prim: primitive::PrimitivePrim,
    /// The collision schemas and properties of the prim.
    pub(super) physics: PrimPhysics,
}

/// The physics schemas the writer applies to occurrence and body prims.
pub(super) struct Plan {
    occurrences: BTreeMap<OccurrenceId, PrimPhysics>,
    bodies: BTreeMap<BodyId, PrimPhysics>,
    /// The initial velocities of the rigid bodies on occurrence and body
    /// prims.
    occurrence_velocities: BTreeMap<OccurrenceId, Velocity>,
    body_velocities: BTreeMap<BodyId, Velocity>,
    /// The collision schemas of each body.
    colliders: BTreeMap<BodyId, PrimPhysics>,
    /// Material names in the `Physics` scope.
    materials: BTreeMap<PhysicalMaterialId, String>,
    /// The primitive colliders, and the ones of each occurrence and
    /// definition target.
    primitives: BTreeMap<ColliderId, Primitive>,
    occurrence_primitives: BTreeMap<OccurrenceId, Vec<ColliderId>>,
    definition_primitives: BTreeMap<ProductDefinitionId, Vec<ColliderId>>,
    /// The primitive colliders written so far.
    written_primitives: BTreeSet<ColliderId>,
    /// The primitive colliders with no prim shape.
    unshaped_primitives: Vec<ColliderId>,
    /// The joints to write, each with the name of its prim.
    pub(super) joints: Vec<Feature>,
    /// The solver settings of each joint, by the id of its design joint
    /// feature, and of each physical material and scene.
    joint_settings: BTreeMap<String, PrimPhysics>,
    material_settings: BTreeMap<PhysicalMaterialId, PrimPhysics>,
    scene_settings: BTreeMap<PhysicsSceneId, PrimPhysics>,
    /// Solver properties with no prim or attribute to write.
    pub(super) unwritten_settings: usize,
    /// Whether any planned physics property contains a `PhysX` target
    /// placeholder requiring a whole-layer rewrite pass.
    has_placeholders: bool,
    /// The path of the `Physics` scope.
    scope: String,
}

fn schemas(names: &[&str]) -> String {
    format!(
        "prepend apiSchemas = [{}]",
        names
            .iter()
            .map(|name| quoted(name))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// The `(real, i, j, k)` rotation of a transform's linear part.
fn quaternion(transform: &Transform) -> [f64; 4] {
    let [r0, r1, r2] = transform.affine_rows();
    let rotation = [
        [r0[0], r0[1], r0[2]],
        [r1[0], r1[1], r1[2]],
        [r2[0], r2[1], r2[2]],
    ];
    let element = |row: usize, column: usize| rotation[row][column];
    let trace = element(0, 0) + element(1, 1) + element(2, 2);
    // Each branch divides by the largest of the four squared components.
    let components = if trace > 0.0 {
        let root = (trace + 1.0).sqrt() * 2.0;
        [
            0.25 * root,
            (element(2, 1) - element(1, 2)) / root,
            (element(0, 2) - element(2, 0)) / root,
            (element(1, 0) - element(0, 1)) / root,
        ]
    } else if element(0, 0) > element(1, 1) && element(0, 0) > element(2, 2) {
        let root = (1.0 + element(0, 0) - element(1, 1) - element(2, 2)).sqrt() * 2.0;
        [
            (element(2, 1) - element(1, 2)) / root,
            0.25 * root,
            (element(0, 1) + element(1, 0)) / root,
            (element(0, 2) + element(2, 0)) / root,
        ]
    } else if element(1, 1) > element(2, 2) {
        let root = (1.0 + element(1, 1) - element(0, 0) - element(2, 2)).sqrt() * 2.0;
        [
            (element(0, 2) - element(2, 0)) / root,
            (element(0, 1) + element(1, 0)) / root,
            0.25 * root,
            (element(1, 2) + element(2, 1)) / root,
        ]
    } else {
        let root = (1.0 + element(2, 2) - element(0, 0) - element(1, 1)).sqrt() * 2.0;
        [
            (element(1, 0) - element(0, 1)) / root,
            (element(0, 2) + element(2, 0)) / root,
            (element(1, 2) + element(2, 1)) / root,
            0.25 * root,
        ]
    };
    let norm = components
        .iter()
        .map(|value| value * value)
        .sum::<f64>()
        .sqrt();
    components.map(|value| value / norm)
}

fn mass_lines(mass: &MassProperties, length: f64) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(value) = mass.mass {
        lines.push(format!("float physics:mass = {}", float(value.get())));
    }
    if let Some(value) = mass.density {
        lines.push(format!(
            "float physics:density = {}",
            float(value.get() * density_scale(length))
        ));
    }
    if let Some(point) = mass.center_of_mass {
        let point = point.get();
        lines.push(format!(
            "point3f physics:centerOfMass = {}",
            floats(&[point.x, point.y, point.z].map(|value| value / length))
        ));
    }
    if let Some(inertia) = &mass.inertia {
        lines.push(format!(
            "float3 physics:diagonalInertia = {}",
            floats(
                &inertia
                    .moments
                    .map(|moment| moment.get() / (length * length))
            )
        ));
        let axes = inertia
            .axes
            .as_ref()
            .map_or([1.0, 0.0, 0.0, 0.0], quaternion);
        lines.push(format!("quatf physics:principalAxes = {}", floats(&axes)));
    }
    lines
}

type GenericAxisBounds = (&'static str, [Option<f64>; 2]);

impl Plan {
    /// Whether the layer has a `Physics` scope or physics schemas.
    pub(super) fn is_empty(&self) -> bool {
        self.occurrences.is_empty()
            && self.bodies.is_empty()
            && self.colliders.is_empty()
            && self.materials.is_empty()
            && self.primitives.is_empty()
    }

    /// Whether any planned physics property holds a relationship-target
    /// placeholder.
    pub(super) fn has_placeholders(&self) -> bool {
        self.has_placeholders
    }

    /// The plan of `ir`, in scene units of `length` millimetres.
    pub(super) fn new(ir: &CadIr, length: f64) -> Self {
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
        for o in &model.occurrences {
            by_definition.entry(&o.prototype).or_default().push(&o.id);
        }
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
            .map(|a| (&a.id, &a.root.entity))
            .collect();
        let mut add = |target: &PhysicsTarget, schema: &str, lines: Vec<String>| {
            let collision = matches!(
                schema,
                "PhysicsCollisionAPI" | "PhysicsMeshCollisionAPI" | "MaterialBindingAPI"
            ) || crate::schema::physx::holder(
                crate::schema::physx::split(schema).0,
            ) == Some(crate::schema::physx::Holder::Collision);
            let entry = match target {
                PhysicsTarget::Occurrence { occurrence } => {
                    occurrences.entry(occurrence.clone()).or_default()
                }
                PhysicsTarget::Body { body } if collision => {
                    colliders.entry(body.clone()).or_default()
                }
                PhysicsTarget::Body { body } => bodies.entry(body.clone()).or_default(),
                PhysicsTarget::Definition { definition } => {
                    for &occurrence in by_definition.get(definition).into_iter().flatten() {
                        let entry = occurrences.entry(occurrence.clone()).or_default();
                        entry.0.push(schemas(&[schema]));
                        entry.1.extend(lines.iter().cloned());
                    }
                    return;
                }
            };
            entry.0.push(schemas(&[schema]));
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
        let mut rigid: BTreeSet<OccurrenceId> = BTreeSet::new();
        for body in &model.rigid_bodies {
            if let PhysicsTarget::Occurrence { occurrence } = &body.target.entity {
                rigid.insert(occurrence.clone());
            }
            let mut lines = Vec::new();
            if body.kinematic {
                lines.push("bool physics:kinematicEnabled = 1".to_owned());
            }
            if !body.enabled {
                lines.push("bool physics:rigidBodyEnabled = 0".to_owned());
            }
            let velocity = Velocity {
                linear: body.linear_velocity.map(|velocity| {
                    let velocity = velocity.get();
                    [velocity.x, velocity.y, velocity.z].map(|value| value / length)
                }),
                angular: body.angular_velocity.map(|velocity| {
                    let velocity = velocity.get();
                    [velocity.x, velocity.y, velocity.z].map(f64::to_degrees)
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
        for feature in &joints {
            let FeatureOperation::Joint(joint) = &feature.definition.operation else {
                continue;
            };
            if joint_type(joint).is_none() {
                continue;
            }
            let (Ok(first), Ok(second)) = (
                crate::joint::side(&joint.connectors[0]),
                crate::joint::side(&joint.connectors[1]),
            ) else {
                continue;
            };
            if first.0.is_none() && second.0.is_none() {
                continue;
            }
            for occurrence in [first.0, second.0].into_iter().flatten() {
                if rigid.insert(occurrence.clone()) {
                    add(
                        &PhysicsTarget::Occurrence { occurrence },
                        "PhysicsRigidBodyAPI",
                        Vec::new(),
                    );
                }
            }
        }
        for articulation in &model.articulations {
            add(
                &articulation.root.entity,
                "PhysicsArticulationRootAPI",
                Vec::new(),
            );
        }
        for mass in &model.mass_properties {
            add(
                &mass.target.entity,
                "PhysicsMassAPI",
                mass_lines(mass, length),
            );
        }
        let scope_path = String::new();
        let mut primitives: BTreeMap<ColliderId, Primitive> = BTreeMap::new();
        let mut occurrence_primitives: BTreeMap<OccurrenceId, Vec<ColliderId>> = BTreeMap::new();
        let mut definition_primitives: BTreeMap<ProductDefinitionId, Vec<ColliderId>> =
            BTreeMap::new();
        let mut unshaped_primitives = Vec::new();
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
                        (vec![schemas(&["PhysicsCollisionAPI"])], Vec::new());
                    if !collider.enabled {
                        physics
                            .1
                            .push("bool physics:collisionEnabled = 0".to_owned());
                    }
                    if let Some(material) =
                        collider.material.as_ref().and_then(|id| materials.get(id))
                    {
                        physics.0.push(schemas(&["MaterialBindingAPI"]));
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
                add(
                    &collider.target.entity,
                    "PhysicsMeshCollisionAPI",
                    vec![format!(
                        "uniform token physics:approximation = {}",
                        quoted(approximation)
                    )],
                );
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
        let mut joint_settings: BTreeMap<String, PrimPhysics> = BTreeMap::new();
        let mut material_settings: BTreeMap<PhysicalMaterialId, PrimPhysics> = BTreeMap::new();
        let mut scene_settings: BTreeMap<PhysicsSceneId, PrimPhysics> = BTreeMap::new();
        let mut unwritten_settings = 0;
        for settings in &model.solver_settings {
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
                    roots.get(articulation).copied().cloned()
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
            materials,
            primitives,
            occurrence_primitives,
            definition_primitives,
            written_primitives: BTreeSet::new(),
            unshaped_primitives,
            joints,
            joint_settings,
            material_settings,
            scene_settings,
            unwritten_settings,
            has_placeholders,
            scope: String::new(),
        }
    }

    /// Sets the path of the prim that holds the `Physics` scope: empty for
    /// the layer root.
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

    /// The physics of the prim of occurrence `id`, whose transform turns
    /// its parent space by `turn`.
    pub(super) fn occurrence(&self, id: &OccurrenceId, turn: Option<f64>) -> PrimPhysics {
        let mut physics = self.occurrences.get(id).cloned().unwrap_or_default();
        if let Some(velocity) = self.occurrence_velocities.get(id) {
            physics.1.extend(velocity.lines(turn));
        }
        physics
    }

    /// The physics of the prim of body `id`, whose transform turns its
    /// parent space by `turn`.
    pub(super) fn body(&self, id: &BodyId, turn: Option<f64>) -> PrimPhysics {
        let mut physics = self.bodies.get(id).cloned().unwrap_or_default();
        if let Some(velocity) = self.body_velocities.get(id) {
            physics.1.extend(velocity.lines(turn));
        }
        physics
    }

    /// Whether occurrence `occurrence` or its definition `definition` has
    /// primitive colliders to write as child prims.
    pub(super) fn has_primitives(
        &self,
        occurrence: Option<&OccurrenceId>,
        definition: Option<&ProductDefinitionId>,
    ) -> bool {
        occurrence.is_some_and(|id| self.occurrence_primitives.contains_key(id))
            || definition.is_some_and(|id| self.definition_primitives.contains_key(id))
    }

    /// The primitive colliders of occurrence `occurrence` and of definition
    /// `definition`, which are then written.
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

    /// The primitive colliders that no written prim holds.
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

    /// The collision schemas of body `id`, for the prim of its collision
    /// geometry.
    pub(super) fn collider(&self, id: &BodyId) -> PrimPhysics {
        self.colliders.get(id).cloned().unwrap_or_default()
    }
}

/// The USD joint type of a design joint.
fn joint_type(joint: &Joint) -> Option<&'static str> {
    let generic = match &joint.kind {
        JointKind::Motion { motion, limits, .. } => {
            matches!(joint.native_options.get("usd:jointType"),
                Some(cadmpeg_ir::design::options::NativeOption::Text(Dimension::Literal(name))) if name.as_str() == "PhysicsJoint")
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
        JointKind::Coupling {
            coupling,
            joints: Some(selection),
        } => {
            let Picks::Named(members) = &selection.picks else {
                return None;
            };
            if members.as_slice().len() != 2
                || !members
                    .as_slice()
                    .iter()
                    .all(|pick| matches!(pick.target, PickTarget::Feature(_)))
            {
                return None;
            }
            match coupling {
                Coupling::Gear { .. } => "PhysxPhysicsGearJoint",
                Coupling::RackPinion { .. } => "PhysxPhysicsRackAndPinionJoint",
                _ => return None,
            }
        }
        _ => return None,
    })
}

fn generic_limits(joint: &Joint, scale: f64) -> Option<Vec<GenericAxisBounds>> {
    let JointKind::Motion { motion, limits, .. } = &joint.kind else {
        return None;
    };
    let axes = [DesignAxis::X, DesignAxis::Y, DesignAxis::Z];
    let names = ["transX", "transY", "transZ", "rotX", "rotY", "rotZ"];
    let mut result = Vec::new();
    for i in 0..6 {
        let axis = axes[i % 3];
        let rotational = i >= 3;
        let free = match motion {
            JointMotion::Rigid => false,
            JointMotion::Revolute { axis: a } => rotational && *a == axis,
            JointMotion::Slider { axis: a } => !rotational && *a == axis,
            JointMotion::Cylindrical { axis: a } => *a == axis,
            JointMotion::Planar { axis: a } => {
                if rotational {
                    *a == axis
                } else {
                    *a != axis
                }
            }
            JointMotion::Ball => rotational,
            JointMotion::PinSlot { axis: a, slide } => {
                if rotational {
                    *a == axis
                } else {
                    *slide == axis
                }
            }
            JointMotion::Native(_) => true,
        };
        if !free {
            result.push((names[i], [Some(1.0), Some(-1.0)]));
            continue;
        }
        let bound = limits.iter().find_map(|entry| match entry {
            AxisLimits::Rotation {
                axis: a,
                limits: Some(bounds),
                ..
            } if rotational && *a == axis => {
                let get = |v: &Option<Dimension<cadmpeg_ir::scalar::Angle>>| match v {
                    Some(Dimension::Literal(v)) => Some(v.get().to_degrees()),
                    _ => None,
                };
                Some([get(&bounds.min), get(&bounds.max)])
            }
            AxisLimits::Translation {
                axis: a,
                limits: Some(bounds),
                ..
            } if !rotational && *a == axis => {
                let get = |v: &Option<Dimension<cadmpeg_ir::scalar::Length>>| match v {
                    Some(Dimension::Literal(v)) => Some(v.get() / scale),
                    _ => None,
                };
                Some([get(&bounds.min), get(&bounds.max)])
            }
            _ => None,
        });
        if let Some(mut bound) = bound {
            if matches!(motion, JointMotion::Native(_)) && bound == [Some(0.0), Some(0.0)] {
                bound = [Some(1.0), Some(-1.0)];
            }
            if bound.iter().any(Option::is_some) {
                result.push((names[i], bound));
            }
        }
    }
    Some(result)
}

fn axis_letter(axis: DesignAxis) -> &'static str {
    match axis {
        DesignAxis::X => "X",
        DesignAxis::Y => "Y",
        DesignAxis::Z => "Z",
    }
}

fn joint_float(value: f64) -> String {
    float(super::canonical_zero(value))
}

impl Writer<'_, '_> {
    fn frame_lines(&mut self, side: usize, frame: &Transform) {
        let [r0, r1, r2] = frame.affine_rows();
        self.out.line(&format!(
            "point3f physics:localPos{side} = {}",
            floats(
                &[r0[3], r1[3], r2[3]]
                    .map(|value| super::canonical_zero(value / self.millimetres_per_unit))
            )
        ));
        self.out.line(&format!(
            "quatf physics:localRot{side} = {}",
            floats(&quaternion(frame).map(super::canonical_zero))
        ));
    }

    /// Writes one joint prim, or returns `false` when it has no `UsdPhysics`
    /// form.
    pub(super) fn joint(&mut self, feature: &Feature, names: &mut Names) -> bool {
        let FeatureOperation::Joint(joint) = &feature.definition.operation else {
            return false;
        };
        let Some(joint_type) = joint_type(joint) else {
            return false;
        };
        let generic = joint_type == "PhysicsJoint"
            && !matches!(
                &joint.kind,
                JointKind::Motion {
                    motion: JointMotion::Cylindrical { .. },
                    ..
                }
            )
            || matches!(joint.native_options.get("usd:jointType"),
            Some(cadmpeg_ir::design::options::NativeOption::Text(Dimension::Literal(name))) if name.as_str() == "PhysicsJoint");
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
        let Some(turn) = Transform::affine(crate::joint::alignment(axis)) else {
            return false;
        };
        let mut sides = Vec::new();
        for connector in &joint.connectors {
            let Ok((body, frame)) = crate::joint::side(connector) else {
                return false;
            };
            let Ok(frame) = frame.compose(turn) else {
                return false;
            };
            let body = match body {
                Some(id) => match self.paths.get(&id) {
                    Some(path) => Some(path.clone()),
                    None => return false,
                },
                None => None,
            };
            sides.push((body, frame));
        }
        if sides.iter().all(|(body, _)| body.is_none()) {
            return false;
        }
        if joint_type == "PhysicsFixedJoint" && sides[1].0.is_none() {
            sides.swap(0, 1);
        }
        let name = names.unique(feature.name.as_deref().unwrap_or("Joint"));
        self.unwritten.joint_properties +=
            usize::from(joint.alignment.is_some()) + joint.source_settings.len();
        let mut applied = Vec::new();
        let mut drives = Vec::new();
        let mut angular = [None, None];
        let mut linear = [None, None];
        if let JointKind::Motion {
            offset,
            limits,
            drives: stated,
            ..
        } = &joint.kind
        {
            self.unwritten.joint_properties += [
                offset.x.is_some(),
                offset.y.is_some(),
                offset.z.is_some(),
                offset.angle.is_some(),
            ]
            .into_iter()
            .filter(|value| *value)
            .count();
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
                                    if matches!(values, [Some(min), Some(max)] if min > max) {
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
                                    if matches!(values, [Some(min), Some(max)] if min > max) {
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
                        format!("rot{}", axis_letter(turned(*source)))
                    }
                    ("PhysicsJoint", DriveAxis::Translation { axis: source }) => {
                        format!("trans{}", axis_letter(turned(*source)))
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
        let free_limits: Vec<(&str, [Option<f64>; 2])> = if !generic && joint_type == "PhysicsJoint"
        {
            [("rotZ", angular), ("transZ", linear)]
                .into_iter()
                .filter(|(_, bounds)| bounds.iter().any(Option::is_some))
                .collect()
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
        let mut metadata = if applied.is_empty() {
            Vec::new()
        } else {
            vec![format!(
                "prepend apiSchemas = [{}]",
                applied
                    .iter()
                    .map(|name| quoted(name))
                    .collect::<Vec<_>>()
                    .join(", ")
            )]
        };
        metadata.extend(settings_schemas);
        self.prim_head(&format!("def {joint_type}"), &name, &metadata);
        self.out.open();
        self.target_paths.insert(
            super::physx::joint_placeholder(feature.id.as_str()),
            self.out.path(),
        );
        for line in &settings_lines {
            self.out.line(line);
        }
        for (side, (body, frame)) in sides.iter().enumerate() {
            if let Some(body) = body {
                self.out.line(&format!("rel physics:body{side} = <{body}>"));
            }
            self.frame_lines(side, frame);
        }
        if matches!(feature.suppressed, Some(Dimension::Literal(true))) {
            self.out.line("bool physics:jointEnabled = 0");
        }
        {
            use cadmpeg_ir::design::options::NativeOption;
            for (key, value) in &joint.native_options {
                if key.as_str() == "usd:jointType" && joint_type == "PhysicsJoint" {
                    continue;
                }
                let line = match (key.as_str(), value) {
                    ("usd:physics:breakForce", NativeOption::Real(Dimension::Literal(value))) => {
                        Some(format!(
                            "float physics:breakForce = {}",
                            joint_float(value.get() / self.millimetres_per_unit)
                        ))
                    }
                    ("usd:physics:breakTorque", NativeOption::Real(Dimension::Literal(value))) => {
                        Some(format!(
                            "float physics:breakTorque = {}",
                            joint_float(value.get() / self.millimetres_per_unit.powi(2))
                        ))
                    }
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
                        "usd:physics:coneAngle0Limit" | "usd:physics:coneAngle1Limit",
                        NativeOption::Angle(Dimension::Literal(value)),
                    ) if joint_type == "PhysicsSphericalJoint" => Some(format!(
                        "float {} = {}",
                        &key.as_str()[4..],
                        joint_float(value.get().to_degrees())
                    )),
                    (
                        "usd:physics:collisionEnabled" | "usd:physics:excludeFromArticulation",
                        NativeOption::Bool(Dimension::Literal(value)),
                    ) => Some(format!(
                        "bool {} = {}",
                        &key.as_str()[4..],
                        u8::from(*value)
                    )),
                    _ => None,
                };
                if let Some(line) = line {
                    self.out.line(&line);
                } else {
                    self.unwritten.joint_properties += 1;
                }
            }
        }
        self.coupling_lines(joint);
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
            if let Some(lower) = axis_limits[0] {
                self.out.line(&format!(
                    "float physics:lowerLimit = {}",
                    joint_float(lower)
                ));
            }
            if let Some(upper) = axis_limits[1] {
                self.out.line(&format!(
                    "float physics:upperLimit = {}",
                    joint_float(upper)
                ));
            }
        }
        for (name, value) in ["physics:minDistance", "physics:maxDistance"]
            .into_iter()
            .zip(distance)
        {
            if let Some(value) = value {
                self.out.line(&format!(
                    "float {name} = {}",
                    joint_float(value / self.millimetres_per_unit)
                ));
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
                self.out.line(&format!(
                    "float limit:{axis}:physics:low = {}",
                    joint_float(*low)
                ));
            }
            if let Some(high) = high {
                self.out.line(&format!(
                    "float limit:{axis}:physics:high = {}",
                    joint_float(*high)
                ));
            }
        }
        for (instance, drive) in drives {
            let rotation = matches!(drive.axis, DriveAxis::Rotation { .. });
            let degrees = 180.0 / std::f64::consts::PI;
            // See the reader for the inverse factors.
            let millimetres = self.millimetres_per_unit;
            let (position, response, force) = if rotation {
                (
                    degrees,
                    1.0 / (millimetres * millimetres * degrees),
                    1.0 / (millimetres * millimetres),
                )
            } else {
                (1.0 / millimetres, 1.0, 1.0 / millimetres)
            };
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
                        .map(cadmpeg_ir::scalar::FiniteReal::get),
                    position,
                ),
                (
                    "targetVelocity",
                    drive
                        .target_velocity
                        .map(cadmpeg_ir::scalar::FiniteReal::get),
                    position,
                ),
                (
                    "stiffness",
                    drive
                        .stiffness
                        .map(cadmpeg_ir::scalar::NonNegativeReal::get),
                    response,
                ),
                (
                    "damping",
                    drive.damping.map(cadmpeg_ir::scalar::NonNegativeReal::get),
                    response,
                ),
                (
                    "maxForce",
                    drive
                        .max_force
                        .map(cadmpeg_ir::scalar::NonNegativeReal::get),
                    force,
                ),
            ] {
                if let Some(value) = value {
                    self.out.line(&format!(
                        "float {} = {}",
                        name(field),
                        joint_float(value * factor)
                    ));
                }
            }
        }
        self.out.close();
        true
    }

    /// Writes the ratio and the coupled joints of a gear or rack-and-pinion
    /// joint. A gear stated by its pitch radii has the ratio of the radii.
    fn coupling_lines(&mut self, joint: &Joint) {
        let JointKind::Coupling {
            coupling,
            joints: Some(selection),
        } = &joint.kind
        else {
            return;
        };
        let Picks::Named(coupled) = &selection.picks else {
            return;
        };
        let mut literal_ratio =
            |value: &Option<Dimension<cadmpeg_ir::scalar::FiniteReal>>| match value {
                Some(Dimension::Literal(value)) => Some(value.get()),
                None => None,
                Some(_) => {
                    self.unwritten.joint_properties += 1;
                    None
                }
            };
        let (ratio, names) = match coupling {
            Coupling::Gear { ratio, radii } => {
                let ratio = literal_ratio(ratio);
                let mut radius = |value: &Option<Dimension<cadmpeg_ir::scalar::Length>>| match value
                {
                    Some(Dimension::Literal(value)) => Some(value.get()),
                    Some(_) => {
                        self.unwritten.joint_properties += 1;
                        None
                    }
                    None => None,
                };
                let first = radius(&radii[0]);
                let second = radius(&radii[1]);
                let ratio = ratio
                    .map(|value| if value == 0.0 { 0.0 } else { -value })
                    .or_else(|| {
                        let (first, second) = (first?, second?);
                        (second != 0.0).then(|| (first / second).abs())
                    });
                (
                    ratio,
                    ["physics:gearRatio", "physics:hinge0", "physics:hinge1"],
                )
            }
            Coupling::RackPinion {
                ratio,
                pitch_radius,
            } => {
                let ratio = literal_ratio(ratio).map(|value| {
                    if value == 0.0 {
                        0.0
                    } else {
                        (value * self.millimetres_per_unit).to_degrees()
                    }
                });
                if pitch_radius
                    .as_ref()
                    .is_some_and(|value| !matches!(value, Dimension::Literal(_)))
                {
                    self.unwritten.joint_properties += 1;
                }
                (
                    ratio,
                    ["physics:ratio", "physics:hinge", "physics:prismatic"],
                )
            }
            _ => return,
        };
        self.out.line("bool physics:excludeFromArticulation = 1");
        match ratio {
            Some(ratio) => self
                .out
                .line(&format!("float {} = {}", names[0], joint_float(ratio))),
            None => self.unwritten.joint_properties += 1,
        }
        for (name, pick) in names[1..].iter().zip(coupled.as_slice()) {
            if let PickTarget::Feature(feature) = &pick.target {
                let key = super::physx::joint_placeholder(feature.as_str());
                self.out.line(&format!("rel {name} = <{key}>"));
            }
        }
    }

    /// Writes the `Physics` scope with the physical materials and joints.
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
            self.prim_head("def PhysicsScene", &name, &settings_schemas);
            self.out.open();
            if let Some(direction) = scene.gravity_direction {
                let direction = cadmpeg_ir::math::Vector3::from(direction);
                self.out.line(&format!(
                    "vector3f physics:gravityDirection = {}",
                    floats(&super::turned(
                        self.turn,
                        [direction.x, direction.y, direction.z]
                    ))
                ));
            }
            if let Some(magnitude) = scene.gravity_magnitude {
                self.out.line(&format!(
                    "float physics:gravityMagnitude = {}",
                    float(magnitude.get() / self.millimetres_per_unit)
                ));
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
            let mut metadata = vec!["prepend apiSchemas = [\"PhysicsMaterialAPI\"]".to_owned()];
            metadata.extend(settings_schemas);
            self.prim_head("def Material", &name, &metadata);
            self.out.open();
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
                    self.out
                        .line(&format!("float physics:{field} = {}", float(value)));
                }
            }
            self.out.close();
        }
        for feature in std::mem::take(&mut self.physics.joints) {
            if !self.joint(&feature, &mut children) {
                self.unwritten.joints += 1;
            }
        }
        self.out.close();
    }
}

#[cfg(test)]
mod tests;
