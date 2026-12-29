// SPDX-License-Identifier: Apache-2.0
//! References of the physical records and the primitive shapes of colliders.

use std::collections::BTreeSet;

use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::index::identities::BorrowedIdentities;
use cadmpeg_ir::physics::material_data::MaterialData;
use cadmpeg_ir::physics::solver::SolverTarget;
use cadmpeg_ir::physics::{ColliderShape, PhysicsTarget};
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;

use super::record_finding;

struct Arenas<'ir> {
    bodies: BorrowedIdentities<'ir, ()>,
    occurrences: BorrowedIdentities<'ir, ()>,
    definitions: BorrowedIdentities<'ir, ()>,
    materials: BorrowedIdentities<'ir, ()>,
    colliders: BorrowedIdentities<'ir, ()>,
    articulations: BorrowedIdentities<'ir, ()>,
    scenes: BorrowedIdentities<'ir, ()>,
    joints: BorrowedIdentities<'ir, ()>,
}

impl<'ir> Arenas<'ir> {
    fn new(ir: &'ir CadIr) -> Self {
        let model = &ir.model;
        Self {
            bodies: BorrowedIdentities::build(|add| {
                for body in &ir.geometry.bodies {
                    add(body.id.as_str(), ());
                }
            }),
            occurrences: BorrowedIdentities::build(|add| {
                for occurrence in &model.occurrences {
                    add(occurrence.id.as_str(), ());
                }
            }),
            definitions: BorrowedIdentities::build(|add| {
                for definition in &model.product_definitions {
                    add(definition.id.as_str(), ());
                }
            }),
            materials: BorrowedIdentities::build(|add| {
                for material in &model.physical_materials {
                    add(material.id.as_str(), ());
                }
            }),
            colliders: BorrowedIdentities::build(|add| {
                for collider in &model.colliders {
                    add(collider.id.as_str(), ());
                }
            }),
            articulations: BorrowedIdentities::build(|add| {
                for articulation in &model.articulations {
                    add(articulation.id.as_str(), ());
                }
            }),
            scenes: BorrowedIdentities::build(|add| {
                for scene in &model.physics_scenes {
                    add(scene.id.as_str(), ());
                }
            }),
            joints: BorrowedIdentities::build(|add| {
                for feature in &ir.design.features {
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
            PhysicsTarget::Body { body } => ("body", body.as_str(), &self.bodies),
            PhysicsTarget::Occurrence { occurrence } => {
                ("occurrence", occurrence.as_str(), &self.occurrences)
            }
            PhysicsTarget::Definition { definition } => {
                ("product definition", definition.as_str(), &self.definitions)
            }
        };
        (!present.contains(id)).then(|| (kind, id.to_owned()))
    }

    fn missing_solver_target(&self, target: &SolverTarget) -> Option<(&'static str, String)> {
        let (kind, id, present) = match target {
            SolverTarget::Scene { scene } => ("physics scene", scene.as_str(), &self.scenes),
            SolverTarget::Occurrence { occurrence } => {
                ("occurrence", occurrence.as_str(), &self.occurrences)
            }
            SolverTarget::Definition { definition } => {
                ("product definition", definition.as_str(), &self.definitions)
            }
            SolverTarget::Body { body } => ("body", body.as_str(), &self.bodies),
            SolverTarget::Collider { collider } => ("collider", collider.as_str(), &self.colliders),
            SolverTarget::Joint { joint } => ("joint feature", joint.as_str(), &self.joints),
            SolverTarget::PhysicalMaterial { material } => {
                ("physical material", material.as_str(), &self.materials)
            }
            SolverTarget::Articulation { articulation } => {
                ("articulation", articulation.as_str(), &self.articulations)
            }
        };
        (!present.contains(id)).then(|| (kind, id.to_owned()))
    }
}

fn missing(findings: &mut Vec<Finding>, owner: &str, (kind, target): (&'static str, String)) {
    record_finding(
        findings,
        Check::ReferentialIntegrity,
        Severity::Error,
        Some(owner),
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

pub(super) fn check_physics(ir: &CadIr, findings: &mut Vec<Finding>) {
    let model = &ir.model;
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
    let arenas = Arenas::new(ir);
    let material = |id: Option<&cadmpeg_ir::ids::PhysicalMaterialId>| {
        id.filter(|id| !arenas.materials.contains(id.as_str()))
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
        if let Some(gap) = arenas.missing(&record.root.entity) {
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
