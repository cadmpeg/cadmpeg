// SPDX-License-Identifier: Apache-2.0
//! Every record a design record names by a typed id is in the document
//! (part 10: every reference of a neutral record resolves).

use std::collections::HashSet;

use crate::validate::OwnerFindings;
use cadmpeg_ir::design::walk::{Named, Reference};
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::queries::design::DesignRecords;
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::schema::ArenaRecord;

pub(super) struct Resolver<'a, 'v, 'idx> {
    records: &'v DesignRecords<'a>,
    ids: &'v ModelIndex<'idx>,
    motion_studies: HashSet<&'a str>,
    programs: HashSet<&'a str>,
    rules: HashSet<&'a str>,
    spreadsheets: HashSet<&'a str>,
}

fn ids<T: ArenaRecord>(records: &[T]) -> HashSet<&str> {
    records.iter().map(ArenaRecord::record_identity).collect()
}

impl<'a, 'v, 'idx> Resolver<'a, 'v, 'idx> {
    pub(super) fn new(records: &'v DesignRecords<'a>, model_ids: &'v ModelIndex<'idx>) -> Self {
        let design = &records.ir.design;
        Self {
            records,
            ids: model_ids,
            motion_studies: ids(&design.motion_studies),
            programs: ids(&design.programs),
            rules: ids(&design.sheet_metal_rules),
            spreadsheets: ids(&design.spreadsheets),
        }
    }

    fn holds(&self, Reference { kind, id }: Reference<'_>) -> bool {
        let records = self.records;
        match kind {
            Named::Appearance => self.ids.appearances(id, StandardIndex).is_some(),
            Named::Arrangement => records.arrangements.contains_key(id),
            Named::Asset => self.ids.assets(id, StandardIndex).is_some(),
            Named::Configuration => records.configurations.contains_key(id),
            Named::Container => records.containers.contains_key(id),
            Named::Definition => records.definitions.contains_key(id),
            Named::Feature => records.features.contains_key(id),
            Named::Material => self.ids.physical_materials(id, StandardIndex).is_some(),
            Named::MotionStudy => self.motion_studies.contains(id),
            Named::Occurrence => records.occurrences.contains_key(id),
            Named::Parameter => records.parameters.contains_key(id),
            Named::Program => self.programs.contains(id),
            Named::Rule => self.rules.contains(id),
            Named::Scope => records.scopes.contains_key(id),
            Named::Sketch => records.sketches.contains_key(id),
            Named::SpatialSketch => records.spatial_sketches.contains_key(id),
            Named::Spreadsheet => self.spreadsheets.contains(id),
            Named::Tessellation => self.ids.tessellations(id, StandardIndex).is_some(),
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

pub(super) fn report<'a>(dangling: Vec<(&'a str, Reference<'a>)>, findings: &mut Vec<Finding>) {
    if dangling.is_empty() {
        return;
    }
    let mut owned = OwnerFindings::of(Check::Design);
    let mut seen = HashSet::new();
    let dangling: Vec<_> = dangling
        .into_iter()
        .filter(|(record, reference)| {
            (*record == reference.id || !owned.names(findings, record, reference.id))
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
