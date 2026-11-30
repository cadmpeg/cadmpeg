// SPDX-License-Identifier: Apache-2.0
//! Scope and linkage (§2.1, §2.2): the scope invariants, the identities of the
//! design records, and their native links.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use super::records::DesignRecords;
use crate::design::feature::{FeatureOperation, StoredOrigin};
use crate::document::{CadIr, ScopeViolation};
use crate::ids::Identity;
use crate::index::ModelIndex;
use crate::report::check::{Check, Finding};
use crate::report::Severity;
use crate::schema::ArenaRecord;

/// Part 10's scope rules (§2.1): one Error per [`ScopeViolation`].
pub(super) fn check_scope(ir: &CadIr, findings: &mut Vec<Finding>) {
    use crate::validate::record_finding;
    for violation in ir.scope_violations() {
        match violation {
            ScopeViolation::Unmet { .. } => record_finding(
                findings,
                Check::Design,
                Severity::Error,
                None,
                crate::rule!(
                    "design.scope-holds-class-without-required-class",
                    "{violation}"
                ),
            ),
            ScopeViolation::Populated { .. } => record_finding(
                findings,
                Check::Design,
                Severity::Error,
                None,
                crate::rule!("design.scope-excluded-arena-holds-records", "{violation}"),
            ),
            ScopeViolation::Referenced { .. } => record_finding(
                findings,
                Check::Design,
                Severity::Error,
                None,
                crate::rule!(
                    "design.scope-excluded-class-referenced-another-arena",
                    "{violation}"
                ),
            ),
        }
    }
}

pub(super) fn check_linkage(
    index: &DesignRecords<'_>,
    ids: &ModelIndex<'_>,
    findings: &mut Vec<Finding>,
) {
    let ir = index.ir;
    check_scope(ir, findings);
    check_identities(ir, ids, findings);
    check_native_refs(index, ids, findings);
}

/// The class home of a record whose identity [`check_identities`] visits.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Home {
    Model,
    Design,
    Process,
}

macro_rules! visit_identities {
    (@arena $ir:ident, $visit:ident, $field:ident, model, []) => {
        for record in &$ir.model.$field {
            $visit(
                Home::Model,
                crate::document::arena_label!($field, model),
                ArenaRecord::record_identity(record),
            );
        }
    };
    (@arena $ir:ident, $visit:ident, scopes, design, [$($attribute:meta),*]) => {};
    (@arena $ir:ident, $visit:ident, $field:ident, design, [$($attribute:meta),*]) => {
        for record in &$ir.design.$field {
            $visit(
                Home::Design,
                crate::document::arena_label!($field, design),
                ArenaRecord::record_identity(record),
            );
        }
    };
    (@arena $ir:ident, $visit:ident, $field:ident, process, [$($attribute:meta),*]) => {
        for record in &$ir.process.$field {
            $visit(
                Home::Process,
                crate::document::arena_label!($field, process),
                ArenaRecord::record_identity(record),
            );
        }
    };
    (@arena $ir:ident, $visit:ident, $field:ident, $home:ident, [$($attribute:meta),*]) => {};
    ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
        /// Visit the home, arena label, and identity of every record of the
        /// arenas outside `Topology` that the CADIR wire carries: the model
        /// arenas first, then the design and process arenas. A design
        /// scope's identity is the definition whose design it is, so the
        /// scopes are not visited.
        fn visit_identities<'a>(ir: &'a CadIr, mut visit: impl FnMut(Home, &'static str, &'a str)) {
            $(visit_identities!(@arena ir, visit, $field, $home, [$($attribute),*]);)*
        }
    };
}
crate::document::every_arena_registry!(visit_identities);

/// No two records of different arenas outside `Topology` share an id
/// (§2.2). Two model records that share one are the identity rules'
/// finding. A design id is not the id of a native record, and a design
/// scope that holds `@` begins with the key of a component file.
pub(super) fn check_identities(ir: &CadIr, ids: &ModelIndex<'_>, findings: &mut Vec<Finding>) {
    let file_keys = crate::validate::products::decode_set::file_keys(ir);
    let mut qualified: BTreeSet<String> = findings
        .iter()
        .filter(|finding| finding.rule.as_str() == "products.entity-id-scope-key-names-no-file")
        .filter_map(|finding| finding.entity.clone())
        .collect();
    let mut seen: BTreeMap<&str, (Home, &'static str)> = BTreeMap::new();
    visit_identities(ir, |home, arena, id| {
        if home == Home::Design {
            if qualified.insert(id.to_owned()) {
                crate::validate::products::decode_set::check_qualified_scope(
                    &file_keys, id, findings,
                );
            }
            if ids.native_record_owns(id) {
                super::error(
                    findings,
                    id,
                    crate::rule!(
                        "design.record-id-shared-native-record",
                        "{arena} record id is also the id of a native record"
                    ),
                );
            }
        }
        let (first_home, first) = match seen.entry(id) {
            Entry::Vacant(entry) => {
                entry.insert((home, arena));
                return;
            }
            Entry::Occupied(entry) => *entry.get(),
        };
        match (first_home, home) {
            (Home::Model, Home::Model) => {}
            (Home::Design, Home::Design) => super::error(
                findings,
                id,
                crate::rule!(
                    "design.record-id-not-unique-among-design",
                    "{arena} record id is not unique among the design records"
                ),
            ),
            _ => super::error(
                findings,
                id,
                crate::rule!(
                    "design.record-id-shared-another-arena",
                    "{arena} record id is also the id of a {first} record"
                ),
            ),
        }
    });
}

/// Every `native_ref` of a design record names a native record of the
/// document (part 10, Scope and linkage). That of a current state, a planar
/// sketch entity, and an evaluation also holds where the document has no
/// native namespace of its format (`keyed`).
fn check_native_refs(index: &DesignRecords<'_>, ids: &ModelIndex<'_>, findings: &mut Vec<Finding>) {
    let ir = index.ir;
    let owns = |target: &str| ids.native_record_owns(target);
    let keyed =
        |target: &str| crate::validate::annotations_native::native_link_resolves(ir, owns, target);
    let mut check =
        |owner: &str, native_ref: Option<&Identity>, resolves: &dyn Fn(&str) -> bool| {
            let Some(target) = native_ref else { return };
            if !resolves(target.as_str()) {
                super::error(
                    findings,
                    owner,
                    crate::rule!(
                        "design.native-ref-does-not-resolve",
                        "native_ref `{target}` does not resolve"
                    ),
                );
            }
        };
    let design = &ir.design;
    for scope in &design.scopes {
        for current in &scope.current {
            check(
                scope.definition.as_str(),
                current.native_ref.as_ref(),
                &keyed,
            );
        }
    }
    for feature in &design.features {
        check(feature.id.as_str(), feature.native_ref.as_ref(), &owns);
    }
    for (holder, _, definition) in index.feature_definitions() {
        let link = match &definition.operation {
            FeatureOperation::Stored {
                origin: StoredOrigin::Linked(link),
                ..
            } => Some(&**link),
            FeatureOperation::Datum(datum) => datum.link.as_ref(),
            _ => None,
        };
        if let Some(link) = link {
            check(holder, link.native_ref.as_ref(), &owns);
        }
    }
    for sketch in &design.sketches {
        check(sketch.id.as_str(), sketch.native_ref.as_ref(), &owns);
    }
    for entity in &design.sketch_entities {
        check(entity.id.as_str(), entity.native_ref.as_ref(), &keyed);
    }
    for constraint in &design.sketch_constraints {
        check(
            constraint.id.as_str(),
            constraint.native_ref.as_ref(),
            &owns,
        );
    }
    for sketch in &design.spatial_sketches {
        check(sketch.id.as_str(), sketch.native_ref.as_ref(), &owns);
    }
    for entity in &design.spatial_sketch_entities {
        check(entity.id.as_str(), entity.native_ref.as_ref(), &owns);
    }
    for constraint in &design.spatial_sketch_constraints {
        check(
            constraint.id.as_str(),
            constraint.native_ref.as_ref(),
            &owns,
        );
    }
    for parameter in &design.parameters {
        check(parameter.id.as_str(), parameter.native_ref.as_ref(), &owns);
    }
    for spreadsheet in &design.spreadsheets {
        check(
            spreadsheet.id.as_str(),
            spreadsheet.native_ref.as_ref(),
            &owns,
        );
    }
    for rule in &design.sheet_metal_rules {
        check(rule.id.as_str(), rule.native_ref.as_ref(), &owns);
    }
    for configuration in &design.configurations {
        check(
            configuration.id.as_str(),
            configuration.native_ref.as_ref(),
            &owns,
        );
    }
    for arrangement in &design.arrangements {
        check(
            arrangement.id.as_str(),
            arrangement.native_ref.as_ref(),
            &owns,
        );
    }
    for evaluation in &design.evaluations {
        check(
            evaluation.id.as_str(),
            evaluation.native_ref.as_ref(),
            &keyed,
        );
    }
}

#[cfg(test)]
mod tests;
