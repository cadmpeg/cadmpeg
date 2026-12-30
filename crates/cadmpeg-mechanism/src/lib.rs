// SPDX-License-Identifier: Apache-2.0
//! Derives the physical records of a [`CadIr`] that a simulation needs.
//!
//! [`complete`] adds, for each part of the document that states none, a rigid
//! body, its mass properties, and a collider for each of its bodies. It adds a
//! rigid joint for each grounded part and for each pair of parts that the
//! source holds together, an articulation for each group of parts that joints
//! connect, and one physics scene. It changes no record that the document
//! holds.

mod loss;
mod mass;
mod parts;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId};
use cadmpeg_ir::design::ops::shared::{
    Alignment, Joint, JointConnector, JointKind, JointMotion, JointOffset,
};
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_ir::ids::{
    ArticulationId, ColliderId, Identity, IdentityKey, OccurrenceId, PhysicsSceneId,
    ProductDefinitionId, RigidBodyId,
};
use cadmpeg_ir::physics::{
    Articulation, Collider, ColliderShape, PhysicsScene, PhysicsTarget, RigidBody,
};
use cadmpeg_ir::queries::joint_trees::{applied_motion, joint_trees};
use cadmpeg_ir::queries::placed::EnumerationFailure;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_measure::{Density, MeasureError};

use loss::MechanismLossCode;
use parts::{Assembly, Part};

/// The density of a body that states none: 1000 kg/m³, which `UsdPhysics`
/// also gives a body without a mass and a density.
const ASSUMED_DENSITY: f64 = 1000.0;

/// Why the records of a document cannot be derived.
#[derive(Debug)]
pub enum MechanismError {
    /// The assembly does not resolve to placed components.
    Placement(EnumerationFailure),
    /// The bodies cannot be measured.
    Measure(MeasureError),
}

impl std::fmt::Display for MechanismError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Placement(failure) => {
                f.write_str(failure.refusal.message())?;
                match &failure.entity {
                    Some(entity) => write!(f, ": {entity}"),
                    None => Ok(()),
                }
            }
            Self::Measure(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for MechanismError {}

/// Adds the physical records that a simulation of `ir` needs, and reports what
/// they assume. `density` is that of a body that states none.
///
/// # Errors
///
/// Refuses an assembly whose placements do not resolve, and a measurement that
/// exceeds the limits of `ctx`.
pub fn complete(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    density: Option<Density>,
) -> Result<Vec<LossNote>, MechanismError> {
    let assembly = Assembly::of(ir).map_err(MechanismError::Placement)?;
    let mut losses = Vec::new();
    let named = |ids: &BTreeSet<OccurrenceId>| {
        let ids: Vec<&str> = ids.iter().map(OccurrenceId::as_str).collect();
        ids.join(", ")
    };
    if !assembly.nested.is_empty() {
        losses.push(MechanismLossCode::ComponentNested.note(format!(
            "the outer component moves as one body, and the joints of the components inside it do not move them: {}",
            named(&assembly.nested)
        )));
    }
    if !assembly.repeated.is_empty() {
        losses.push(MechanismLossCode::ComponentRepeated.note(format!(
            "the joints of a component with more than one placement hold none of them: {}",
            named(&assembly.repeated)
        )));
    }
    let root = parts::root(ir).cloned();
    let targets: Vec<Option<PhysicsTarget>> = assembly
        .parts
        .iter()
        .map(|part| target(&assembly, part, root.as_ref()))
        .collect();
    let masses = mass::of(ctx, ir, &assembly, &targets, density, &mut losses)?;
    add_joints(ir, &assembly, root.as_ref(), &mut losses);
    add_bodies(ir, &targets);
    ir.model.mass_properties.extend(masses);
    add_colliders(ir, &assembly);
    add_articulations(ir);
    if ir.model.physics_scenes.is_empty() {
        ir.model
            .physics_scenes
            .push(PhysicsScene::new(PhysicsSceneId::compose(
                &cadmpeg_ir::identity_namespace!("mechanism", "model", "physics-scene"),
                cadmpeg_ir::identity_key!("scene"),
            )));
    }
    ir.finalize();
    Ok(losses)
}

/// The record that moves with `part`: `None` for the fixed world.
fn target(
    assembly: &Assembly,
    part: &Part,
    root: Option<&ProductDefinitionId>,
) -> Option<PhysicsTarget> {
    if assembly.is_world(part) {
        return None;
    }
    Some(match part.chain.last() {
        Some(occurrence) => PhysicsTarget::Occurrence {
            occurrence: occurrence.clone(),
        },
        None => PhysicsTarget::Definition {
            definition: root?.clone(),
        },
    })
}

fn key(target: &PhysicsTarget) -> IdentityKey {
    IdentityKey::encode_segment(match target {
        PhysicsTarget::Body { body } => body.as_str(),
        PhysicsTarget::Occurrence { occurrence } => occurrence.as_str(),
        PhysicsTarget::Definition { definition } => definition.as_str(),
    })
}

fn add_bodies(ir: &mut CadIr, targets: &[Option<PhysicsTarget>]) {
    let stated: Vec<PhysicsTarget> = ir
        .model
        .rigid_bodies
        .iter()
        .map(|body| body.target.entity.clone())
        .collect();
    for target in targets.iter().flatten() {
        if stated.contains(target) {
            continue;
        }
        let id = RigidBodyId::compose(
            &cadmpeg_ir::identity_namespace!("mechanism", "model", "rigid-body"),
            key(target),
        );
        ir.model.rigid_bodies.push(RigidBody::new(
            id,
            target.clone().into(),
            false,
            true,
            false,
        ));
    }
}

/// Gives each placed body without a collider the convex hull of its geometry,
/// the one mesh shape that every rigid-body solver collides in motion.
fn add_colliders(ir: &mut CadIr, assembly: &Assembly) {
    let mut stated = BTreeSet::new();
    let mut covered = BTreeSet::new();
    for collider in &ir.model.colliders {
        match &collider.target.entity {
            PhysicsTarget::Body { body } => {
                stated.insert(body.clone());
            }
            PhysicsTarget::Occurrence { occurrence } => {
                covered.insert(occurrence.clone());
            }
            PhysicsTarget::Definition { definition } => covered.extend(
                ir.model
                    .occurrences
                    .iter()
                    .filter(|occurrence| occurrence.prototype == *definition)
                    .map(|occurrence| occurrence.id.clone()),
            ),
        }
    }
    let materials: BTreeMap<_, _> = ir
        .model
        .mass_properties
        .iter()
        .filter_map(|mass| match &mass.target.entity {
            PhysicsTarget::Body { body } => Some((body.clone(), mass.material.clone()?)),
            _ => None,
        })
        .collect();
    for part in &assembly.parts {
        if part.chain.iter().any(|step| covered.contains(step)) {
            continue;
        }
        for (body, _) in &part.bodies {
            if !stated.insert(body.clone()) {
                continue;
            }
            let target = PhysicsTarget::Body { body: body.clone() };
            let id = ColliderId::compose(
                &cadmpeg_ir::identity_namespace!("mechanism", "model", "collider"),
                key(&target),
            );
            ir.model.colliders.push(Collider {
                material: materials.get(body).cloned(),
                ..Collider::new(id, target.into(), ColliderShape::ConvexHull, true)
            });
        }
    }
}

/// Adds a rigid joint for each grounded part and each pair of tied parts,
/// where no rigid joint of the source holds the same two.
fn add_joints(
    ir: &mut CadIr,
    assembly: &Assembly,
    root: Option<&ProductDefinitionId>,
    losses: &mut Vec<LossNote>,
) {
    let mut held = BTreeSet::new();
    for feature in &ir.design.features {
        let Some((joint, JointMotion::Rigid)) = applied_motion(feature) else {
            continue;
        };
        let last = |connector: &JointConnector| {
            connector
                .component_path()
                .and_then(|path| path.last_occurrence_id().cloned())
        };
        let [first, second] = [0, 1].map(|side| last(&joint.connectors[side]));
        held.insert([first.clone(), second.clone()]);
        held.insert([second, first]);
    }
    let grounded = assembly.grounded.iter().map(|part| [None, Some(*part)]);
    let tied = assembly.tied.iter().map(|pair| pair.map(Some));
    let mut bent = BTreeSet::new();
    let mut joints = Vec::new();
    for [first, second] in grounded.chain(tied) {
        let first = first.map(|index| &assembly.parts[index]);
        let Some(second) = second.map(|index| &assembly.parts[index]) else {
            continue;
        };
        let pair =
            [first, Some(second)].map(|part| part.and_then(|part| part.chain.last().cloned()));
        if held.contains(&pair) {
            continue;
        }
        let Some(frame) = between(first, second) else {
            bent.extend(pair.into_iter().flatten());
            continue;
        };
        let connector = |part: Option<&Part>, frame| {
            let path = part.map(|part| part.chain.iter().cloned().collect());
            JointConnector::on_component(path, Anchor::Current, frame)
        };
        let joint = Joint {
            alignment: Some(Alignment::Aligned),
            ..Joint::new(
                [
                    connector(first, frame),
                    connector(Some(second), Transform::identity()),
                ],
                JointKind::Motion {
                    motion: JointMotion::Rigid,
                    axes: None,
                    offset: JointOffset::new(),
                    limits: Vec::new(),
                    drives: Vec::new(),
                },
            )
        };
        let text = |id: &Option<OccurrenceId>| id.as_ref().map_or("", |id| id.as_str()).to_owned();
        let id = FeatureId::compose(
            &cadmpeg_ir::identity_namespace!("mechanism", "model", "joint"),
            IdentityKey::encode_segment(&text(&pair[0]))
                .colon(IdentityKey::encode_segment(&text(&pair[1]))),
        );
        joints.push(Feature {
            suppressed: Some(Dimension::Literal(false)),
            ..Feature::new(
                id,
                FeatureDefinition::new(FeatureOperation::Joint(Box::new(joint))),
            )
        });
        held.insert(pair);
    }
    if let (Some(root), false) = (root, joints.is_empty()) {
        let group = ContainerId::from(Identity::compose(
            &cadmpeg_ir::identity_namespace!("mechanism", "model", "container"),
            cadmpeg_ir::identity_key!("joints"),
        ));
        ir.add_scope_group(root, group, joints);
    }
    if !bent.is_empty() {
        let bent: Vec<&str> = bent.iter().map(OccurrenceId::as_str).collect();
        losses.push(MechanismLossCode::PlacementNotRigid.note(format!(
            "no rigid joint holds a component whose placement mirrors or shears it: {}",
            bent.join(", ")
        )));
    }
}

/// The place of `second` in the coordinates of `first`, or of the document.
fn between(first: Option<&Part>, second: &Part) -> Option<Transform> {
    let frame = match first {
        Some(first) => first
            .placement
            .try_inverse_affine()
            .ok()?
            .compose(second.placement)
            .ok()?,
        None => second.placement,
    };
    frame.scaled_rigid(RIGID_TOLERANCE).map(|_| frame)
}

/// The largest deviation from a rotation in a placement that a source states
/// with six digits.
const RIGID_TOLERANCE: f64 = 1e-5;

fn add_articulations(ir: &mut CadIr) {
    if !ir.model.articulations.is_empty() {
        return;
    }
    let articulations: Vec<Articulation> = joint_trees(ir)
        .iter()
        .map(|tree| {
            let target = PhysicsTarget::Occurrence {
                occurrence: tree.base.clone(),
            };
            Articulation {
                id: ArticulationId::compose(
                    &cadmpeg_ir::identity_namespace!("mechanism", "model", "articulation"),
                    key(&target),
                ),
                root: target.into(),
                joint: tree
                    .joints
                    .first()
                    .filter(|joint| joint.parent.is_none())
                    .map(|joint| joint.feature.id.clone()),
            }
        })
        .collect();
    ir.model.articulations = articulations;
}

#[cfg(test)]
mod integration_tests;
