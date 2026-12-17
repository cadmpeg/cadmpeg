// SPDX-License-Identifier: Apache-2.0
//! Validation of borrowed annotations and native product links.

use std::collections::{HashMap, HashSet};

use crate::annotations::{AnnotationKey, AnnotationTarget, ExactnessNote};
use crate::document::CadIr;
use crate::index::identities::{BorrowedIdentities, IdentitySet};
use crate::index::FastBuildHasher;
use crate::native::view::{NativeEntity, NativeView};
use crate::report::{
    check::{Check, Finding},
    Severity,
};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

/// Keep only field matches, in the order of the note's field paths. Native
/// fields are read in reporting order, and only if no model record projected.
enum Candidate<'ir> {
    Native(NativeEntity<'ir>),
    Model(Vec<bool>),
}

struct Requested<'a, 'ir> {
    note: &'a ExactnessNote,
    candidate: Option<Candidate<'ir>>,
}

impl Requested<'_, '_> {
    fn include(&mut self, value: &serde_json::Value) {
        let paths = self.note.fields().keys();
        if let Some(Candidate::Model(matches)) = &mut self.candidate {
            // A design scope and its definition share an id. A field of
            // either satisfies the annotation.
            for (found, path) in matches.iter_mut().zip(paths) {
                *found = *found || field_path_resolves(value, path.as_str());
            }
        } else {
            let matches = paths
                .map(|path| field_path_resolves(value, path.as_str()))
                .collect();
            self.candidate = Some(Candidate::Model(matches));
        }
    }
}

macro_rules! define_entity_projection {
    ($( $field:ident: $element:ty, $class:ident, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?; )*) => {
        /// Project one record at a time in arena order so the depth
        /// account sees the same requests regardless of field matches.
        fn entity_projection(
            ctx: &DecodeContext<'_>,
            ir: &CadIr,
            wanted: &mut BorrowedIdentities<'_, Requested<'_, '_>>,
        ) -> Result<(), CodecError> {
            $(for entity in &ir.$home.$field {
                let id = crate::schema::ArenaRecord::record_identity(entity);
                if let Some(request) = wanted.get_mut(id) {
                    let value = match crate::schema::structural::project(ctx, entity, "annotated entity projection") {
                        Ok(value) => value,
                        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                        Err(_) => continue,
                    };
                    request.include(&value);
                }
            })*
            Ok(())
        }
    };
}
crate::document::classified_arena_registry!(define_entity_projection);

/// The records that annotation keys name outside `all_ids`: the records of
/// the design and process arenas, built when a key first names an entity
/// outside `all_ids`, and the records of the deltas of the evaluations and
/// process states that have content, with the field-path matches of each
/// delta record that an exactness key with field overrides names, or `None`
/// where it could not be serialized.
struct Unindexed<'ir> {
    ir: &'ir CadIr,
    records: std::cell::OnceCell<HashSet<&'ir str, FastBuildHasher>>,
    ids: HashMap<&'ir str, HashSet<&'ir str, FastBuildHasher>, FastBuildHasher>,
    resolved: HashMap<(&'ir str, &'ir str), Option<Vec<bool>>, FastBuildHasher>,
}

impl<'ir> Unindexed<'ir> {
    /// Indexes the deltas of `ir` where a key of `annotations` names a
    /// delta record.
    fn of(
        ctx: &DecodeContext<'_>,
        ir: &'ir CadIr,
        annotations: &crate::Annotations,
    ) -> Result<Self, CodecError> {
        let mut unindexed = Self {
            ir,
            records: std::cell::OnceCell::new(),
            ids: HashMap::default(),
            resolved: HashMap::default(),
        };
        if !annotations
            .provenance
            .keys()
            .chain(annotations.exactness().keys())
            .any(|key| matches!(key.target(), AnnotationTarget::Delta { .. }))
        {
            return Ok(unindexed);
        }
        unindexed.ids = crate::annotations::delta_records_map(ir);
        let wanted = annotations
            .exactness()
            .iter()
            .filter_map(|(key, note)| match key.target() {
                AnnotationTarget::Delta { qualifier, record } if !note.fields().is_empty() => {
                    Some(((qualifier, record), note))
                }
                _ => None,
            })
            .collect::<HashMap<_, _, FastBuildHasher>>();
        if !wanted.is_empty() {
            let delta_list: Vec<(&'ir str, &'ir crate::document::Topology)> =
                crate::annotations::deltas(ir).collect();
            let project_delta =
                |c: &DecodeContext<'_>,
                 qualifier: &'ir str,
                 records: &'ir crate::document::Topology| {
                    let mut entries = Vec::new();
                    records.visit_projected_records(
                        c,
                        |record| wanted.contains_key(&(qualifier, record)),
                        |record, value| {
                            let matches = match value {
                                Ok(value) => {
                                    let note = wanted[&(qualifier, record)];
                                    Some(
                                        note.fields()
                                            .keys()
                                            .map(|path| field_path_resolves(&value, path.as_str()))
                                            .collect::<Vec<bool>>(),
                                    )
                                }
                                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                                Err(_) => None,
                            };
                            entries.push((record, matches));
                            Ok(())
                        },
                    )?;
                    Ok::<_, CodecError>(entries)
                };
            let committed = if delta_list.len() >= 4 {
                ctx.fork_prefix(
                    cadmpeg_core::parallelism().min(4),
                    &delta_list,
                    |fork_ctx, &(qualifier, records)| {
                        project_delta(fork_ctx, qualifier, records).ok()
                    },
                )
            } else {
                Vec::new()
            };
            let done = committed.len();
            for ((qualifier, _), entries) in delta_list.iter().zip(committed) {
                for (record, matches) in entries {
                    unindexed
                        .resolved
                        .entry((*qualifier, record))
                        .or_insert(matches);
                }
            }
            for &(qualifier, records) in &delta_list[done..] {
                for (record, matches) in project_delta(ctx, qualifier, records)? {
                    unindexed
                        .resolved
                        .entry((qualifier, record))
                        .or_insert(matches);
                }
            }
        }
        Ok(unindexed)
    }

    /// Whether `key` names a top-level entity of `all_ids`, a design or
    /// process record, or a record of a delta.
    fn resolves(&self, key: &AnnotationKey, all_ids: &dyn IdentitySet) -> bool {
        match key.target() {
            AnnotationTarget::Entity(id) => {
                all_ids.contains(id)
                    || self
                        .records
                        .get_or_init(|| crate::annotations::design_and_process_records_set(self.ir))
                        .contains(id)
            }
            AnnotationTarget::Delta { qualifier, record } => self
                .ids
                .get(qualifier)
                .is_some_and(|records| records.contains(record)),
        }
    }
}

pub(super) fn check_annotations(
    ctx: &DecodeContext<'_>,
    view: NativeView<'_>,
    annotations: &crate::Annotations,
    all_ids: &dyn IdentitySet,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let mut has_wanted = false;
    let mut wanted = BorrowedIdentities::build(|add| {
        for (key, note) in annotations.exactness() {
            if let (AnnotationTarget::Entity(id), false) = (key.target(), note.fields().is_empty())
            {
                has_wanted = true;
                add(
                    id,
                    Requested {
                        note,
                        candidate: None,
                    },
                );
            }
        }
    });
    if has_wanted {
        view.for_each(|_, _, records| {
            for record in records.records() {
                if let Some(request) = wanted.get_mut(record.id()) {
                    request.candidate.get_or_insert(Candidate::Native(record));
                }
            }
        });
        entity_projection(ctx, view.ir, &mut wanted)?;
    }
    let mut unindexed = Unindexed::of(ctx, view.ir, annotations)?;
    for key in annotations.provenance.keys() {
        if !unindexed.resolves(key, all_ids) {
            super::record_finding(
                findings,
                Check::Annotations,
                Severity::Error,
                Some(key.as_str()),
                crate::rule!(
                    "annotations_native.provenance-key-does-not-resolve-entity",
                    "provenance key does not resolve to an entity"
                ),
            );
        }
    }
    for (key, note) in annotations.exactness() {
        let id = key.as_str();
        if !unindexed.resolves(key, all_ids) {
            super::record_finding(
                findings,
                Check::Annotations,
                Severity::Error,
                Some(id),
                crate::rule!(
                    "annotations_native.exactness-key-does-not-resolve-entity",
                    "exactness key does not resolve to an entity"
                ),
            );
            continue;
        }
        if note.fields().is_empty() {
            continue;
        }
        let candidate = match key.target() {
            AnnotationTarget::Entity(id) => wanted
                .get_mut(id)
                .and_then(|request| request.candidate.take()),
            AnnotationTarget::Delta { qualifier, record } => unindexed
                .resolved
                .remove(&(qualifier, record))
                .flatten()
                .map(Candidate::Model),
        };
        let Some(candidate) = candidate else {
            super::record_finding(
                findings,
                Check::Annotations,
                Severity::Warning,
                Some(id),
                crate::rule!(
                    "annotations_native.entity-could-not-serialized-validate-exactness",
                    "entity could not be serialized to validate its exactness field paths"
                ),
            );
            continue;
        };
        let paths = note.fields().keys();
        let matches = match candidate {
            Candidate::Model(matches) => matches,
            Candidate::Native(NativeEntity::Product(product)) => {
                let fields = product.fields()?;
                paths
                    .map(|path| native_field_path_resolves(&fields, path.as_str()))
                    .collect()
            }
            Candidate::Native(NativeEntity::Source(source)) => paths
                .map(|path| source_field_path_resolves(source, path.as_str()))
                .collect(),
        };
        for (path, resolves) in note.fields().keys().zip(matches) {
            if !resolves {
                super::record_finding(
                    findings,
                    Check::Annotations,
                    Severity::Warning,
                    Some(id),
                    crate::rule!(
                        "annotations_native.exactness-field-path-does-not-resolve",
                        "exactness field path `{path}` does not resolve"
                    ),
                );
            }
        }
    }
    Ok(())
}

/// Whether `path` names a member of a native record, given the record's
/// codec-owned fields.
fn native_field_path_resolves(
    fields: &serde_json::Map<String, serde_json::Value>,
    path: &str,
) -> bool {
    let mut components = path.split('.');
    let Some(first) = components.next() else {
        return false;
    };
    if first == "id" {
        return components.next().is_none();
    }

    let Some(mut value) = fields.get(first) else {
        return false;
    };
    for component in components {
        value = match value {
            serde_json::Value::Object(object) => {
                let mut next = None;
                for (key, child) in object {
                    if key == component {
                        next = Some(child);
                        break;
                    }
                }
                let Some(child) = next else {
                    return false;
                };
                child
            }
            serde_json::Value::Array(array) => {
                let Some(child) = component
                    .parse::<usize>()
                    .ok()
                    .and_then(|index| array.get(index))
                else {
                    return false;
                };
                child
            }
            _ => return false,
        };
    }
    true
}

fn source_field_path_resolves(record: &crate::unknown::UnknownRecord, path: &str) -> bool {
    if path == "id" {
        return true;
    }
    if record.links().is_empty() {
        return false;
    }
    if path == "links" {
        return true;
    }
    path.strip_prefix("links.")
        .and_then(|index| index.parse::<usize>().ok())
        .is_some_and(|index| index < record.links().len())
}

fn field_path_resolves(mut value: &serde_json::Value, path: &str) -> bool {
    for component in path.split('.') {
        let next = match value {
            serde_json::Value::Object(object) => object.get(component),
            serde_json::Value::Array(array) => component
                .parse::<usize>()
                .ok()
                .and_then(|index| array.get(index)),
            _ => None,
        };
        let Some(next) = next else {
            return false;
        };
        value = next;
    }
    true
}

pub(super) fn check_native_links(
    view: NativeView<'_>,
    all_ids: &crate::index::ModelIndex<'_>,
    findings: &mut Vec<Finding>,
) {
    // `unknowns` has a shared identity-link contract. Other arenas own their
    // field shapes; only an array made entirely of strings follows the generic
    // identity-link convention.
    view.for_each(|_, arena, records| {
        for entity in records.records() {
            let NativeEntity::Product(record) = entity else {
                for target in entity.links() {
                    if !all_ids.contains(&target, crate::index::StandardIndex) {
                        super::record_finding(
                            findings,
                            Check::NativeLinks,
                            Severity::Error,
                            Some(entity.id()),
                            crate::rule!(
                                "annotations_native.native-record-link-does-not-resolve",
                                "native-record link `{target}` does not resolve"
                            ),
                        );
                    }
                }
                continue;
            };

            let Some(value) = record.field("links") else {
                continue;
            };

            if arena != "unknowns"
                && !value
                    .as_array()
                    .is_some_and(|links| links.iter().all(serde_json::Value::is_string))
            {
                continue;
            }
            let serde_json::Value::Array(links) = value else {
                super::record_finding(
                    findings,
                    Check::NativeLinks,
                    Severity::Error,
                    Some(record.id()),
                    crate::rule!(
                        "annotations_native.native-record-links-must-array-identities",
                        "{}",
                        "native-record links must be an array of identities"
                    ),
                );
                continue;
            };
            for (index, link) in links.iter().enumerate() {
                let Some(target) = link.as_str() else {
                    super::record_finding(
                        findings,
                        Check::NativeLinks,
                        Severity::Error,
                        Some(record.id()),
                        crate::rule!(
                            "annotations_native.native-record-link-must-identity-string",
                            "native-record link {index} must be an identity string"
                        ),
                    );
                    continue;
                };
                check_native_record_link(all_ids, arena, record.id(), target, findings);
            }
        }
    });
}

/// A native record's link resolves, and to a native record: native records
/// carry no reference into the neutral model (§2.1 Linkage, part 10). A
/// given-up part's `unknowns` stub links its innermost containing record,
/// which may be neutral (§3.3).
fn check_native_record_link(
    all_ids: &crate::index::ModelIndex<'_>,
    arena: &str,
    record: &str,
    target: &str,
    findings: &mut Vec<Finding>,
) {
    if !all_ids.contains(target, crate::index::StandardIndex) {
        super::record_finding(
            findings,
            Check::NativeLinks,
            Severity::Error,
            Some(record),
            crate::rule!(
                "annotations_native.native-record-link-does-not-resolve",
                "native-record link `{target}` does not resolve"
            ),
        );
    } else if arena != "unknowns" && !all_ids.native_record_owns(target) {
        super::record_finding(
            findings,
            Check::NativeLinks,
            Severity::Error,
            Some(record),
            crate::rule!(
                "annotations_native.native-record-link-names-neutral-record",
                "native-record link `{target}` names a neutral record; a native record references no record of the neutral model"
            ),
        );
    }
}

#[cfg(test)]
mod tests;
