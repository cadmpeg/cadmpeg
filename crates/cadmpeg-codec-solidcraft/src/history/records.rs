// SPDX-License-Identifier: Apache-2.0
//! What the decoders of the records of a design scope share.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::expr::{Expression, Neutral};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::selection::OccurrencePath;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use serde_json::Value;

use super::expr::{Kind, Scope};
use super::{bind, make, names, SketchUse};

/// The parts of the design that a record names.
pub(super) struct Records<'a> {
    /// The definition of the scope.
    pub(super) root: ProductDefinitionId,
    pub(super) scope: &'a Scope,
    pub(super) faces: names::FaceCatalog<'a>,
    pub(super) sketches: &'a BTreeMap<u64, SketchUse>,
    pub(super) bodies: &'a bind::BodyNames,
    pub(super) occurrences: BTreeSet<OccurrenceId>,
}

impl Records<'_> {
    pub(super) fn feature(&self, id: u64) -> Option<FeatureId> {
        self.faces
            .order
            .contains_key(&id)
            .then(|| make::feature_id(&id.to_string()))
    }

    pub(super) fn parameter(&self, name: &Value) -> Option<(ParameterId, Kind)> {
        let name = name.as_str().filter(|name| self.scope.knows(name))?;
        let (_, kind) = self.scope.parameter_value(name)?;
        Some((make::parameter_id(name), kind))
    }

    /// The expression `text` of a value of `kind`.
    pub(super) fn expression(&self, text: &str, kind: Kind) -> Expression {
        self.scope.neutral(text, kind).map_or_else(
            || self.source(text),
            |node| Expression::Neutral(Neutral(node)),
        )
    }

    /// The expression `text` in the source's own terms.
    pub(super) fn source(&self, text: &str) -> Expression {
        super::source_expression(text, &self.scope.references(text).into_iter().collect())
    }

    /// The path of the occurrences that `path` lists, outermost first.
    pub(super) fn path(&self, path: &Value) -> Option<OccurrencePath> {
        path.as_array()?
            .iter()
            .map(|step| {
                let id = make::occurrence_id(&step.as_u64()?.to_string());
                self.occurrences.contains(&id).then_some(id)
            })
            .collect()
    }
}

/// The records of one kind that a document states.
#[derive(Debug)]
pub(super) struct Decoded<T> {
    /// Each record with the names of its fields that no native option holds.
    pub(super) records: Vec<(T, Vec<String>)>,
    /// What has no neutral form.
    pub(super) dropped: Vec<String>,
    /// The sections that hold such content.
    pub(super) unread_sections: BTreeSet<&'static str>,
}

impl<T> Default for Decoded<T> {
    fn default() -> Self {
        Self {
            records: Vec::new(),
            dropped: Vec::new(),
            unread_sections: BTreeSet::new(),
        }
    }
}

impl<T> Decoded<T> {
    /// Notes that `what` of `section` has no neutral form.
    pub(super) fn unread(&mut self, section: &'static str, what: impl Into<String>) {
        self.dropped.push(what.into());
        self.unread_sections.insert(section);
    }

    /// Keeps `read`, or notes that `what` of `section` has no neutral form.
    pub(super) fn keep(
        &mut self,
        section: &'static str,
        what: String,
        read: Option<(T, Vec<String>)>,
    ) {
        match read {
            Some((record, omitted)) => {
                if !omitted.is_empty() {
                    self.unread_sections.insert(section);
                }
                self.records.push((record, omitted));
            }
            None => self.unread(section, what),
        }
    }
}
