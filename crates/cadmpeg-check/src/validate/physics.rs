// SPDX-License-Identifier: Apache-2.0
//! References of the physical records and the primitive shapes of colliders.

use std::collections::BTreeSet;

use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::index::identities::BorrowedIdentities;
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::physics::material_data::MaterialData;
use cadmpeg_ir::physics::solver::SolverTarget;
use cadmpeg_ir::physics::{ColliderShape, PhysicsTarget};
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;

use super::record_finding;

struct Arenas<'ir, 'idx> {
    ids: &'idx ModelIndex<'ir>,
    joints: BorrowedIdentities<'ir, ()>,
}

impl<'ir, 'idx> Arenas<'ir, 'idx> {
    fn new(ids: &'idx ModelIndex<'ir>) -> Self {
        Self {
            ids,
            joints: BorrowedIdentities::build(|add| {
                for feature in &ids.ir().design.features {
                    if matches!(
                        feature.definition.operation,
                        FeatureOperation::Joint(_)
                            | FeatureOperation::Unresolved {
                                family: OperationFamily::Joint,
                                ..
                            }
                    ) {
                        add(feature.id.as_str(), ());
                    }
                }
            }),
        }
    }

    fn missing(&self, target: &PhysicsTarget) -> Option<(&'static str, String)> {
        let (kind, id, present) = match target {
            PhysicsTarget::Body { body } => (
                "body",
                body.as_str(),
                self.ids.bodies(body.as_str(), StandardIndex).is_some(),
            ),
            PhysicsTarget::Occurrence { occurrence } => (
                "occurrence",
                occurrence.as_str(),
                self.ids
                    .occurrences(occurrence.as_str(), StandardIndex)
                    .is_some(),
            ),
            PhysicsTarget::Definition { definition } => (
                "product definition",
                definition.as_str(),
                self.ids
                    .product_definitions(definition.as_str(), StandardIndex)
                    .is_some(),
            ),
        };
        (!present).then(|| (kind, id.to_owned()))
    }

    fn missing_solver_target(&self, target: &SolverTarget) -> Option<(&'static str, String)> {
        let (kind, id, present) = match target {
            SolverTarget::Scene { scene } => (
                "physics scene",
                scene.as_str(),
                self.ids
                    .physics_scenes(scene.as_str(), StandardIndex)
                    .is_some(),
            ),
            SolverTarget::Occurrence { occurrence } => (
                "occurrence",
                occurrence.as_str(),
                self.ids
                    .occurrences(occurrence.as_str(), StandardIndex)
                    .is_some(),
            ),
            SolverTarget::Definition { definition } => (
                "product definition",
                definition.as_str(),
                self.ids
                    .product_definitions(definition.as_str(), StandardIndex)
                    .is_some(),
            ),
            SolverTarget::Body { body } => (
                "body",
                body.as_str(),
                self.ids.bodies(body.as_str(), StandardIndex).is_some(),
            ),
            SolverTarget::Collider { collider } => (
                "collider",
                collider.as_str(),
                self.ids
                    .colliders(collider.as_str(), StandardIndex)
                    .is_some(),
            ),
            SolverTarget::Joint { joint } => (
                "joint feature",
                joint.as_str(),
                self.joints.contains(joint.as_str()),
            ),
            SolverTarget::PhysicalMaterial { material } => (
                "physical material",
                material.as_str(),
                self.ids
                    .physical_materials(material.as_str(), StandardIndex)
                    .is_some(),
            ),
            SolverTarget::Articulation { articulation } => (
                "articulation",
                articulation.as_str(),
                self.ids
                    .articulations(articulation.as_str(), StandardIndex)
                    .is_some(),
            ),
        };
        (!present).then(|| (kind, id.to_owned()))
    }
}

fn missing(findings: &mut Vec<Finding>, owner: &str, (kind, target): (&'static str, String)) {
    crate::validate::record_missing(
        findings,
        Check::ReferentialIntegrity,
        owner,
        &target,
        cadmpeg_ir::rule!(
            "physics.references-missing",
            "references missing {kind} `{target}`"
        ),
    );
}

fn primitive_defect(shape: &ColliderShape) -> Option<&'static str> {
    match shape {
        ColliderShape::Capsule { start, end, .. } if start.get() == end.get() => {
            Some("states a capsule whose axis ends coincide")
        }
        ColliderShape::Cuboid { placement, .. } if !placement.is_proper_rigid() => {
            Some("states a box placement that is not a proper rigid motion")
        }
        _ => None,
    }
}

fn material_data_defect(data: &MaterialData) -> Option<String> {
    let mut sources = BTreeSet::new();
    if let Some(source) = data
        .sources
        .iter()
        .find(|source| !sources.insert(&source.key))
    {
        return Some(format!("has two sources `{}`", source.key));
    }
    data.properties.iter().find_map(|property| {
        if let Some(source) = &property.source {
            if !sources.contains(source) {
                return Some(format!("cites source `{source}`, which it does not hold"));
            }
        }
        match property.conditions.thickness {
            [Some(least), Some(greatest)] if least.get() > greatest.get() => {
                return Some("states a property over a reversed thickness range".to_owned());
            }
            _ => {}
        }
        match property.conditions.temperature_range {
            Some([Some(least), Some(greatest)]) if least.get() > greatest.get() => {
                Some("states a property over a reversed temperature range".to_owned())
            }
            _ => None,
        }
    })
}

pub(super) fn check_physics(ids: &ModelIndex<'_>, findings: &mut Vec<Finding>) {
    let model = &ids.ir().model;
    for material in &model.physical_materials {
        if let Some(defect) = material.data.as_deref().and_then(material_data_defect) {
            record_finding(
                findings,
                Check::ReferentialIntegrity,
                Severity::Error,
                Some(material.id.as_str()),
                cadmpeg_ir::rule!(
                    "physics.material-data-invalid",
                    "the material data {defect}"
                ),
            );
        }
    }
    if model.mass_properties.is_empty()
        && model.rigid_bodies.is_empty()
        && model.colliders.is_empty()
        && model.articulations.is_empty()
        && model.solver_settings.is_empty()
    {
        return;
    }
    let arenas = Arenas::new(ids);
    let material = |id: Option<&cadmpeg_ir::ids::PhysicalMaterialId>| {
        id.filter(|id| ids.physical_materials(id.as_str(), StandardIndex).is_none())
            .map(|id| ("physical material", id.as_str().to_owned()))
    };
    for record in &model.mass_properties {
        let owner = record.id.as_str();
        for gap in [
            arenas.missing(&record.target.entity),
            material(record.material.as_ref()),
        ]
        .into_iter()
        .flatten()
        {
            missing(findings, owner, gap);
        }
    }
    for record in &model.rigid_bodies {
        if let Some(gap) = arenas.missing(&record.target.entity) {
            missing(findings, record.id.as_str(), gap);
        }
    }
    for record in &model.colliders {
        let owner = record.id.as_str();
        for gap in [
            arenas.missing(&record.target.entity),
            material(record.material.as_ref()),
        ]
        .into_iter()
        .flatten()
        {
            missing(findings, owner, gap);
        }
        if let Some(defect) = primitive_defect(&record.shape) {
            record_finding(
                findings,
                Check::GeometricConsistency,
                Severity::Error,
                Some(owner),
                cadmpeg_ir::rule!(
                    "physics.collider-primitive-invalid",
                    "the primitive collider shape {defect}"
                ),
            );
        }
    }
    for record in &model.articulations {
        let joint = record
            .joint
            .clone()
            .and_then(|joint| arenas.missing_solver_target(&SolverTarget::Joint { joint }));
        for gap in arenas.missing(&record.root.entity).into_iter().chain(joint) {
            missing(findings, record.id.as_str(), gap);
        }
    }
    for record in &model.solver_settings {
        let owner = record.id.as_str();
        let mut targets = vec![&record.target];
        for value in record.values.values() {
            if let cadmpeg_ir::physics::solver::SolverValue::Targets { targets: named } = value {
                targets.extend(named);
            }
        }
        for target in targets {
            if let Some(gap) = arenas.missing_solver_target(&target.entity) {
                missing(findings, owner, gap);
            }
        }
    }
}

#[cfg(test)]
mod tests;
