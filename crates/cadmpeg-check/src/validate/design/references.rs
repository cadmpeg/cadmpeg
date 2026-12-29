// SPDX-License-Identifier: Apache-2.0
//! Every record a design record names by a typed id is in the document
//! (part 10: every reference of a neutral record resolves).

use std::collections::HashSet;

use crate::validate::OwnerFindings;
use cadmpeg_ir::design::walk::{Named, Reference};
use cadmpeg_ir::queries::design::DesignRecords;
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::schema::ArenaRecord;

pub(super) struct Resolver<'a, 'v> {
    records: &'v DesignRecords<'a>,
    appearances: HashSet<&'a str>,
    assets: HashSet<&'a str>,
    materials: HashSet<&'a str>,
    motion_studies: HashSet<&'a str>,
    programs: HashSet<&'a str>,
    rules: HashSet<&'a str>,
    spreadsheets: HashSet<&'a str>,
    tessellations: HashSet<&'a str>,
}

fn ids<T: ArenaRecord>(records: &[T]) -> HashSet<&str> {
    records.iter().map(ArenaRecord::record_identity).collect()
}

impl<'a, 'v> Resolver<'a, 'v> {
    pub(super) fn new(records: &'v DesignRecords<'a>) -> Self {
        let (design, model) = (&records.ir.design, &records.ir.model);
        Self {
            records,
            appearances: ids(&model.appearances),
            assets: ids(&model.assets),
            materials: ids(&model.physical_materials),
            motion_studies: ids(&design.motion_studies),
            programs: ids(&design.programs),
            rules: ids(&design.sheet_metal_rules),
            spreadsheets: ids(&design.spreadsheets),
            tessellations: ids(&model.tessellations),
        }
    }

    fn holds(&self, Reference { kind, id }: Reference<'_>) -> bool {
        let records = self.records;
        match kind {
            Named::Appearance => self.appearances.contains(id),
            Named::Arrangement => records.arrangements.contains_key(id),
            Named::Asset => self.assets.contains(id),
            Named::Configuration => records.configurations.contains_key(id),
            Named::Container => records.containers.contains_key(id),
            Named::Definition => records.definitions.contains_key(id),
            Named::Feature => records.features.contains_key(id),
            Named::Material => self.materials.contains(id),
            Named::MotionStudy => self.motion_studies.contains(id),
            Named::Occurrence => records.occurrences.contains_key(id),
            Named::Parameter => records.parameters.contains_key(id),
            Named::Program => self.programs.contains(id),
            Named::Rule => self.rules.contains(id),
            Named::Scope => records.scopes.contains_key(id),
            Named::Sketch => records.sketches.contains_key(id),
            Named::SpatialSketch => records.spatial_sketches.contains_key(id),
            Named::Spreadsheet => self.spreadsheets.contains(id),
            Named::Tessellation => self.tessellations.contains(id),
        }
    }

    pub(super) fn dangling(&self, references: Vec<Reference<'a>>) -> Vec<Reference<'a>> {
        references
            .into_iter()
            .filter(|reference| !self.holds(*reference))
            .collect()
    }
}

fn label(kind: Named) -> &'static str {
    match kind {
        Named::Appearance => "appearance",
        Named::Arrangement => "arrangement",
        Named::Asset => "asset",
        Named::Configuration => "configuration",
        Named::Container => "container",
        Named::Definition => "product definition",
        Named::Feature => "feature",
        Named::Material => "material",
        Named::MotionStudy => "motion study",
        Named::Occurrence => "occurrence",
        Named::Parameter => "parameter",
        Named::Program => "parameter program",
        Named::Rule => "sheet-metal rule",
        Named::Scope => "the design scope of product definition",
        Named::Sketch => "sketch",
        Named::SpatialSketch => "spatial sketch",
        Named::Spreadsheet => "spreadsheet",
        Named::Tessellation => "tessellation",
    }
}

const MISSING_REFERENCE_RULES: &[&str] = &[
    "design.active-arrangement-no-arrangement-scope",
    "design.arrangement-names-no-configuration-scope",
    "design.arrangement-reference-names-no-arrangement-prototype",
    "design.arrangement-scope-no-design-scope",
    "design.configuration-parent-no-configuration-design",
    "design.configuration-reference-names-no-configuration-prototype",
    "design.configuration-scope-no-design-scope",
    "design.container-lists-no-record-design",
    "design.dimension-binds-no-parameter-design",
    "design.evaluation-evaluates-tool-body-no-feature",
    "design.evaluation-names-no-configuration-scope",
    "design.evaluation-scope-no-design-scope",
    "design.expression-references-no-parameter-design",
    "design.expression-references-parameter-no-product-definition",
    "design.feature-component-names-no-definition-scope",
    "design.feature-driven-names-no-feature-design",
    "design.feature-sketch-operation-names-no-sketch",
    "design.feature-spreadsheet-no-spreadsheet-design",
    "design.material-target-picks-no-definition-scope",
    "design.meshkind-section-names-sketch-no-sketch",
    "design.names-no-definition-owns",
    "design.names-no-occurrence-model",
    "design.nested-arrangement-no-arrangement-path-prototype",
    "design.no-feature-design",
    "design.occurrence-overrides-no-parameter-prototype-scope",
    "design.override-names-no-definition-scope-spans",
    "design.override-names-no-feature-design",
    "design.override-names-no-occurrence-model",
    "design.override-names-no-parameter-design",
    "design.override-names-prototype-no-product-definition",
    "design.parameter-assigned-no-program-design",
    "design.parameter-owner-no-container-design",
    "design.parameter-owner-no-container-scope",
    "design.parameter-owner-no-feature-design",
    "design.parameter-owner-no-feature-scope",
    "design.program-owner-no-feature-design",
    "design.program-owner-no-feature-scope",
    "design.record-names-sketch-no-sketch",
    "design.rollback-names-no-member-container",
    "design.scope-active-configuration-no-configuration-scope",
    "design.scope-names-active-configuration-no-configurations",
    "design.scope-root-no-container-design",
    "design.scope-states-design-no-occurrence-model",
    "design.sheet-metal-rule-no-rule-feature",
    "design.sketch-owner-no-feature-design",
    "design.spreadsheet-cell-parameter-no-parameter-owned",
    "design.spreadsheet-named-no-feature-spreadsheet-operation",
    "design.stored-feature-names-no-tessellation-model",
    "design.template-parameter-no-parameter-instance-scope",
];

fn is_prior_missing_reference(finding: &Finding) -> bool {
    finding.check == Check::Design
        && finding.severity == Severity::Error
        && MISSING_REFERENCE_RULES
            .binary_search(&finding.rule.as_str())
            .is_ok()
}

pub(super) fn report<'a>(dangling: Vec<(&'a str, Reference<'a>)>, findings: &mut Vec<Finding>) {
    if dangling.is_empty() {
        return;
    }
    let mut owned = OwnerFindings::default();
    let mut seen = HashSet::new();
    let dangling: Vec<_> = dangling
        .into_iter()
        .filter(|(record, reference)| {
            (*record == reference.id
                || !owned.names(findings, record, reference.id, is_prior_missing_reference))
                && seen.insert((*record, reference.kind, reference.id))
        })
        .collect();
    for (record, Reference { kind, id }) in dangling {
        super::error(
            findings,
            record,
            cadmpeg_ir::rule!(
                "design.reference-names-no-record",
                "the record names {} {id}, which the document does not hold",
                label(kind)
            ),
        );
    }
}

#[cfg(test)]
mod tests;
