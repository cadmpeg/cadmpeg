// SPDX-License-Identifier: Apache-2.0
//! The Errors of a validation that name what an output carries.

use std::collections::{HashMap, HashSet};

use super::{record_invalid, rule_invalid, ArenaCoverage, CadirEncoder, EncoderBackend};
use crate::codec::FormatId;
use crate::document::CadIr;
use crate::index::FastBuildHasher;
use crate::native::view::NativeView;
use crate::report::check::{Finding, ValidationReport};
use crate::report::loss::LossNote;
use crate::report::Severity;
use crate::schema::{ArenaRecord, EntityKind};

/// The `export:record.invalid` losses of an output of `format` that carries the
/// arenas of `coverage` (§3.4, Refusals): one for each Error of `report`, a
/// validation of `ir`, that [`ExportPlan::carried_errors`] gives. The loss has
/// the kind of the record's arena where the finding names a record of one.
///
/// [`ExportPlan::carried_errors`]: super::ExportPlan::carried_errors
#[must_use]
pub fn invalid_records(
    ir: &CadIr,
    report: &ValidationReport,
    coverage: &ArenaCoverage,
    format: FormatId,
) -> Vec<LossNote> {
    carried(ir, report, coverage, format)
        .into_iter()
        .map(|(finding, kind)| {
            let message = match finding.entity.as_deref() {
                Some(entity) => format!("{entity}: {} ({})", finding.message, finding.rule),
                None => format!("{}: {}", finding.rule, finding.message),
            };
            match kind {
                Some(kind) => record_invalid(kind, message),
                None => rule_invalid(message),
            }
        })
        .collect()
}

/// The findings of [`super::ExportPlan::carried_errors`], each with the kind
/// of the first neutral record it names.
pub(super) fn carried<'r>(
    ir: &CadIr,
    report: &'r ValidationReport,
    coverage: &ArenaCoverage,
    format: FormatId,
) -> Vec<(&'r Finding, Option<EntityKind>)> {
    let errors: Vec<&Finding> = report
        .findings
        .iter()
        .filter(|finding| finding.severity >= Severity::Error)
        .collect();
    if errors.is_empty() {
        return Vec::new();
    }
    let locator = FindingLocator::new(ir, errors.iter().copied());
    errors
        .into_iter()
        .filter_map(|finding| {
            let Some(locations) = locator.scope(finding) else {
                return Some((finding, None));
            };
            locations
                .iter()
                .any(|location| match location {
                    EntityLocation::Model(kind) => coverage.carries(*kind),
                    EntityLocation::Native(namespace) => {
                        *coverage == ArenaCoverage::Complete
                            || format == CadirEncoder::FORMAT
                            || *namespace == format.as_str()
                    }
                })
                .then(|| {
                    let kind = locations.iter().find_map(|location| match location {
                        EntityLocation::Model(kind) => Some(*kind),
                        EntityLocation::Native(_) => None,
                    });
                    (finding, kind)
                })
        })
        .collect()
}

/// Where a document holds one identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntityLocation<'ir> {
    /// A neutral arena of this kind, of any home.
    Model(EntityKind),
    /// A source-native namespace, keyed by its codec id.
    Native(&'ir str),
}

/// Document locations of the identities a set of findings names.
struct FindingLocator<'ir, 'r> {
    locations: HashMap<&'r str, Vec<EntityLocation<'ir>>, FastBuildHasher>,
}

impl<'ir, 'r> FindingLocator<'ir, 'r> {
    /// Indexes the identities named by `findings` in one pass over `ir`.
    fn new(ir: &'ir CadIr, findings: impl IntoIterator<Item = &'r Finding>) -> Self {
        let wanted: HashSet<&'r str, FastBuildHasher> = findings
            .into_iter()
            .flat_map(|finding| {
                finding
                    .entity
                    .as_deref()
                    .into_iter()
                    .chain(finding.related.iter().map(String::as_str))
            })
            .collect();
        let mut locations: HashMap<&'r str, Vec<EntityLocation<'ir>>, FastBuildHasher> =
            HashMap::default();
        let mut record = |identity: &str, location| {
            if let Some(&identity) = wanted.get(identity) {
                let entries = locations.entry(identity).or_default();
                if !entries.contains(&location) {
                    entries.push(location);
                }
            }
        };

        macro_rules! walk_model {
            ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
                $(
                    for entity in &ir.$home.$field {
                        record(entity.record_identity(), EntityLocation::Model(arena_kind(&ir.$home.$field)));
                    }
                )*
            };
        }
        crate::document::every_arena_registry!(walk_model);

        NativeView::new(ir, None).for_each(|format, _, arena| {
            for entity in arena.records() {
                record(entity.id(), EntityLocation::Native(format));
            }
        });
        Self { locations }
    }

    /// Every location of the entity of a finding supplied to `new` and of its
    /// related ids, or `None` when the finding names no entity or its entity
    /// resolves nowhere in the document.
    fn scope(&self, finding: &'r Finding) -> Option<Vec<EntityLocation<'ir>>> {
        let locations = finding
            .entity
            .as_deref()
            .and_then(|id| self.locations.get(id))?;
        let mut locations = locations.clone();
        for identity in &finding.related {
            if let Some(entries) = self.locations.get(identity.as_str()) {
                for &location in entries {
                    if !locations.contains(&location) {
                        locations.push(location);
                    }
                }
            }
        }
        Some(locations)
    }
}

fn arena_kind<T: ArenaRecord>(_: &[T]) -> EntityKind {
    T::KIND
}

#[cfg(test)]
mod tests;
