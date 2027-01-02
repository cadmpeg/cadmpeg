// SPDX-License-Identifier: Apache-2.0
//! Transactions that copy only the identities selected for editing.

use super::{AnnotationBuilder, AnnotationKey, Annotations};
use crate::provenance::Exactness;
use std::collections::BTreeSet;

/// A sparse copy of selected annotation identities.
/// The base remains borrowed and unchanged until preparation succeeds.
#[derive(Debug)]
pub struct SparseAnnotationTransaction<'base> {
    base: &'base Annotations,
    changes: Annotations,
    selected: BTreeSet<String>,
}

/// An admitted annotation replacement with no remaining fallible application work.
#[derive(Debug)]
pub struct PreparedAnnotationDelta {
    changes: Annotations,
    selected: BTreeSet<String>,
}

impl Annotations {
    /// Start a transaction without scanning or copying the existing tables.
    pub fn sparse_transaction(&self) -> SparseAnnotationTransaction<'_> {
        SparseAnnotationTransaction {
            base: self,
            changes: Annotations::default(),
            selected: BTreeSet::new(),
        }
    }
    /// Prepare owned complete replacements without copying the prior tables.
    /// Entries absent from `changes` remain unchanged.
    pub fn prepare_overlay(&self, changes: Annotations) -> PreparedAnnotationDelta {
        let mut transaction = self.sparse_transaction();
        for id in changes.provenance.keys().chain(changes.exactness.keys()) {
            transaction.selected.insert(id.as_str().to_owned());
        }
        transaction.changes = changes;
        transaction.prepare()
    }
}

impl<'base> SparseAnnotationTransaction<'base> {
    /// Borrow the unchanged base tables.
    pub fn base(&self) -> &'base Annotations {
        self.base
    }

    /// Read only the selected candidate annotations.
    pub fn annotations(&self) -> &Annotations {
        &self.changes
    }

    fn edit<T>(&mut self, id: &str, apply: impl FnOnce(&mut Annotations) -> T) -> T {
        if self.selected.insert(id.to_owned()) {
            copy_identity(self.base, &mut self.changes, id);
        }
        apply(&mut self.changes)
    }

    fn build<T>(
        &mut self,
        key: impl Into<AnnotationKey>,
        apply: impl FnOnce(&mut AnnotationBuilder, &AnnotationKey) -> T,
    ) -> T {
        let key = key.into();
        self.edit(key.as_str(), |annotations| {
            let mut builder = AnnotationBuilder::resume(std::mem::take(annotations));
            let result = apply(&mut builder, &key);
            *annotations = builder.build();
            result
        })
    }

    #[doc(hidden)]
    pub fn select(&mut self, id: &str) {
        self.edit(id, |_| ());
    }

    #[doc(hidden)]
    pub fn selected(&self, id: &str) -> bool {
        self.selected.contains(id)
    }

    /// Set a field override without copying other entity annotations.
    pub fn field_exactness(
        &mut self,
        key: impl Into<AnnotationKey>,
        field: &str,
        exactness: Exactness,
    ) -> Result<(), super::AnnotationFieldError> {
        self.build(key, |builder, key| {
            builder.field_exactness(key, field, exactness).map(|_| ())
        })
    }

    /// Mark one field derived without copying other entity annotations.
    pub fn derived_field(&mut self, key: impl Into<AnnotationKey>, field: super::FieldName) {
        self.build(key, |builder, key| {
            builder.derived_field(key, field);
        });
    }

    /// Replace provenance for one selected identity.
    pub fn note(
        &mut self,
        key: impl Into<AnnotationKey>,
        stream: &super::StreamHandle,
        offset: u64,
        tag: Option<&str>,
    ) {
        self.build(key, |builder, key| {
            builder.note(key, stream, offset, tag);
        });
    }

    /// Remove both annotation entries at one selected identity.
    pub fn remove_entity(&mut self, id: &str) {
        self.edit(id, |annotations| annotations.remove_record(id));
    }

    /// Set exactness while preserving existing field overrides at the selected identity.
    pub fn exactness(&mut self, key: impl Into<AnnotationKey>, exactness: Exactness) {
        self.build(key, |builder, key| {
            builder.exactness(key, exactness);
        });
    }

    /// Finish the transaction before either table changes.
    pub fn prepare(self) -> PreparedAnnotationDelta {
        PreparedAnnotationDelta {
            changes: self.changes,
            selected: self.selected,
        }
    }
}

impl PreparedAnnotationDelta {
    /// Apply the admitted replacements and deletions without rebuilding either table.
    /// The destination must be the unchanged base used for preparation. Moving
    /// the base is permitted; intervening annotation edits are not.
    pub fn apply(mut self, annotations: &mut Annotations) {
        for id in self.selected {
            if let Some((key, value)) = self.changes.provenance.remove_entry(id.as_str()) {
                annotations.provenance.insert(key, value);
            } else {
                annotations.provenance.remove(id.as_str());
            }
            if let Some((key, value)) = self.changes.exactness.remove_entry(id.as_str()) {
                annotations.exactness.insert(key, value);
            } else {
                annotations.exactness.remove(id.as_str());
            }
        }
    }
}

fn copy_identity(base: &Annotations, changes: &mut Annotations, id: &str) {
    if let Some((key, source)) = base.provenance.get_key_value(id) {
        changes.provenance.insert(key.clone(), source.clone());
    }
    if let Some((key, note)) = base.exactness.get_key_value(id) {
        changes.exactness.insert(key.clone(), note.clone());
    }
}

#[cfg(test)]
mod tests;
