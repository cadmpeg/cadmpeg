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

    fn missing_joint(&self, joint: &str) -> Option<(&'static str, String)> {
        (!self.joints.contains(joint)).then(|| ("joint feature", joint.to_owned()))
    }
}

fn missing(findings: &mut Vec<Finding>, owner: &str, (kind, target): (&'static str, String)) {
    crate::validate::record_error(
        findings,
        Check::ReferentialIntegrity,
        owner,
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
    for record in &model.colliders {
        if let Some(defect) = primitive_defect(&record.shape) {
            record_finding(
                findings,
                Check::GeometricConsistency,
                Severity::Error,
                Some(record.id.as_str()),
                cadmpeg_ir::rule!(
                    "physics.collider-primitive-invalid",
                    "the primitive collider shape {defect}"
                ),
            );
        }
    }
    for record in &model.articulations {
        if let Some(gap) = record
            .joint
            .as_deref()
            .and_then(|joint| arenas.missing_joint(joint.as_str()))
        {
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
            if let SolverTarget::Joint { joint } = &target.entity {
                if let Some(gap) = arenas.missing_joint(joint.as_str()) {
                    missing(findings, owner, gap);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
