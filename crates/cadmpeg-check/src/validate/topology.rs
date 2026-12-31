// SPDX-License-Identifier: Apache-2.0
//! Focused validation checks for topology.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;

mod composite;
pub(super) mod graphs;
pub(super) mod nested;
pub(super) mod procedural_owners;

pub(super) fn check_tolerances(ir: &CadIr, findings: &mut Vec<Finding>) {
    if ir.tolerances.linear.get() > 1.0e6 || ir.tolerances.angular.get() > std::f64::consts::TAU {
        super::record_finding(
            findings,
            Check::Tolerances,
            Severity::Warning,
            None,
            cadmpeg_ir::rule!(
                "topology.document-tolerance-outside-sane-canonical-range",
                "document tolerance is outside a sane canonical range"
            ),
        );
    }
}

pub(super) fn check_subdivision_schemes(
    geometry: &cadmpeg_ir::brep::Topology,
    findings: &mut Vec<Finding>,
) {
    for surface in &geometry.subds {
        if surface.scheme != cadmpeg_ir::subd::SubdScheme::CatmullClark {
            continue;
        }
        if surface
            .cage
            .faces()
            .iter()
            .any(|face| face.sides().iter().any(|side| side.edges.len() != 1))
        {
            super::record_finding(
                findings,
                Check::GeometricConsistency,
                Severity::Error,
                Some(surface.id.as_str()),
                cadmpeg_ir::rule!(
                    "topology.catmull-clark-face-side-holds-more",
                    "Catmull-Clark face side holds more than one edge"
                ),
            );
        }
        let mut intervals = surface
            .cage
            .edges()
            .iter()
            .filter_map(cadmpeg_ir::subd::SubdEdge::knot_interval);
        if let Some(first) = intervals.next() {
            if intervals.any(|interval| interval != first) {
                super::record_finding(
                    findings,
                    Check::GeometricConsistency,
                    Severity::Error,
                    Some(surface.id.as_str()),
                    cadmpeg_ir::rule!(
                        "topology.catmull-clark-cage-edges-state-different",
                        "Catmull-Clark cage edges state different knot intervals"
                    ),
                );
            }
        }
    }
}

pub(super) fn check_topology_tolerances(ir: &CadIr, findings: &mut Vec<Finding>) {
    for (id, tolerance) in ir
        .geometry
        .vertices
        .iter()
        .map(|entity| (entity.id.as_str(), entity.tolerance))
        .chain(
            ir.geometry
                .edges
                .iter()
                .map(|entity| (entity.id.as_str(), entity.tolerance)),
        )
        .chain(
            ir.geometry
                .faces
                .iter()
                .map(|entity| (entity.id.as_str(), entity.tolerance)),
        )
    {
        if tolerance.is_some_and(|value| value.get() > 1.0e6) {
            super::record_finding(
                findings,
                Check::Tolerances,
                Severity::Warning,
                Some(id),
                cadmpeg_ir::rule!(
                    "topology.topology-tolerance-outside-sane-canonical-range",
                    "topology tolerance is outside a sane canonical range"
                ),
            );
        }
    }
}

/// Validates topology references that are not typed entity IDs (composite
/// curve cycles and appearance-binding triangle-group source IDs). All typed
/// entity references live in [`super::referential_integrity`].
pub(super) fn check_non_entity_references(
    ir: &CadIr,
    ids: &ModelIndex<'_>,
    findings: &mut Vec<Finding>,
) {
    let mut triangle_groups: HashMap<&str, HashSet<&str, FastBuildHasher>, FastBuildHasher> =
        HashMap::default();
    for binding in &ir.model.appearance_bindings {
        if binding.target.state.is_some() {
            continue;
        }
        if let cadmpeg_ir::appearance::AppearanceTarget::TriangleGroup {
            tessellation,
            group,
        } = &binding.target.entity
        {
            if let Some(mesh) =
                ids.tessellations(tessellation.as_str(), cadmpeg_ir::index::StandardIndex)
            {
                let groups = triangle_groups
                    .entry(tessellation.as_str())
                    .or_insert_with(|| {
                        mesh.triangle_groups()
                            .iter()
                            .filter_map(|candidate| candidate.source_id.as_deref())
                            .collect()
                    });
                if !groups.contains(group.as_str()) {
                    let owner = format!("appearance-binding:{}", binding.appearance.as_str());
                    crate::validate::record_error(
                        findings,
                        Check::ReferentialIntegrity,
                        &owner,
                        cadmpeg_ir::rule!(
                            "topology.references-missing",
                            "references missing triangle group `{group}`"
                        ),
                    );
                }
            }
        }
    }
    composite::check(ir, findings);
}

#[cfg(test)]
mod tests;
