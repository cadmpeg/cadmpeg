// SPDX-License-Identifier: Apache-2.0
//! Every record a design record names by a typed id is in the document
//! (part 10: every reference of a neutral record resolves).

use std::collections::{BTreeMap, HashSet};

use super::records::DesignRecords;
use crate::design::walk::{Named, Reference};
use crate::report::check::{Check, Finding};
use crate::report::Severity;
use crate::schema::ArenaRecord;

/// The records a reference can name that [`DesignRecords`] does not look up.
pub(super) struct Resolver<'a, 'v> {
    records: &'v DesignRecords<'a>,
    appearances: HashSet<&'a str>,
    assets: HashSet<&'a str>,
    materials: HashSet<&'a str>,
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

    /// The references of `references` that name no record.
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

/// Whether `message` holds `id` as a word of its own.
fn names(message: &str, id: &str) -> bool {
    message.match_indices(id).any(|(at, _)| {
        message[at + id.len()..]
            .chars()
            .next()
            .is_none_or(|next| next.is_whitespace() || ",;:.)".contains(next))
    })
}

/// Reports each dangling reference, once per record and target, unless an
/// Error of a rule on the same record already names the target.
pub(super) fn report<'a>(dangling: Vec<(&'a str, Reference<'a>)>, findings: &mut Vec<Finding>) {
    if dangling.is_empty() {
        return;
    }
    let mut named: BTreeMap<&str, Vec<&str>> = dangling
        .iter()
        .map(|(record, _)| (*record, Vec::new()))
        .collect();
    for finding in findings.iter() {
        if finding.check != Check::Design || finding.severity != Severity::Error {
            continue;
        }
        if let Some(messages) = finding
            .entity
            .as_deref()
            .and_then(|entity| named.get_mut(entity))
        {
            messages.push(&finding.message);
        }
    }
    let mut seen = HashSet::new();
    let dangling: Vec<_> = dangling
        .into_iter()
        .filter(|(record, reference)| {
            (*record == reference.id
                || !named[record]
                    .iter()
                    .any(|message| names(message, reference.id)))
                && seen.insert((*record, reference.kind, reference.id))
        })
        .collect();
    for (record, Reference { kind, id }) in dangling {
        super::error(
            findings,
            record,
            crate::rule!(
                "design.reference-names-no-record",
                "the record names {} {id}, which the document does not hold",
                label(kind)
            ),
        );
    }
}

#[cfg(test)]
mod tests;
