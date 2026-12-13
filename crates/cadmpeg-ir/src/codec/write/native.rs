// SPDX-License-Identifier: Apache-2.0
//! Per-arena native dispositions declared by every write path (§3.4, Rule W3).
//!
//! A backend states what its payload does with each native arena of the
//! document, with record overrides inside mixed arenas. The sealed wrapper
//! charges `export:native.records-omitted` for every record the declaration
//! drops, so a namespace the backend never reads is reported too.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use cadmpeg_core::decode::u64_from_index;

use crate::document::CadIr;
use crate::report::loss::LossNote;
use crate::NativeRecord;

use super::loss::ExportLossCode;

/// The arena that holds given-up parts' stubs, which incur no omission loss.
pub(super) const UNKNOWNS_ARENA: &str = "unknowns";

/// What one write path does with one native record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeDisposition {
    /// The payload re-emits the record.
    Written,
    /// The payload states the record's content regenerated from neutral
    /// records.
    Regenerated,
    /// The payload does not state the record.
    Dropped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Declared {
    disposition: NativeDisposition,
    reason: Option<Arc<str>>,
}

impl Declared {
    const fn new(disposition: NativeDisposition) -> Self {
        Self {
            disposition,
            reason: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct NamespaceDeclaration {
    disposition: Option<Declared>,
    arenas: BTreeMap<String, Declared>,
    records: HashMap<String, Declared>,
}

/// What one write path does with each native arena of the document.
///
/// A record takes its own override, else its arena's declaration, else its
/// namespace's, else the declaration of every namespace, which is
/// [`NativeDisposition::Dropped`] unless the payload is built with
/// [`Self::written`]. A drop declared without a reason takes the reason of
/// that last declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeDispositions {
    every: Declared,
    namespaces: BTreeMap<String, NamespaceDeclaration>,
}

impl NativeDispositions {
    /// A payload that states no native record but those declared; the loss
    /// gives `reason` after the name of each arena left undeclared.
    #[must_use]
    pub fn dropped(reason: &str) -> Self {
        Self {
            every: Declared {
                disposition: NativeDisposition::Dropped,
                reason: Some(Arc::from(reason)),
            },
            namespaces: BTreeMap::new(),
        }
    }

    /// A payload that writes every native record of every namespace.
    #[must_use]
    pub fn written() -> Self {
        Self {
            every: Declared::new(NativeDisposition::Written),
            namespaces: BTreeMap::new(),
        }
    }

    fn entry(&mut self, namespace: &str) -> &mut NamespaceDeclaration {
        self.namespaces.entry(namespace.to_owned()).or_default()
    }

    /// Declares every arena of `namespace`.
    pub fn namespace(&mut self, namespace: &str, disposition: NativeDisposition) -> &mut Self {
        self.entry(namespace).disposition = Some(Declared::new(disposition));
        self
    }

    /// Declares one arena of `namespace`.
    pub fn arena(
        &mut self,
        namespace: &str,
        arena: &str,
        disposition: NativeDisposition,
    ) -> &mut Self {
        self.entry(namespace)
            .arenas
            .insert(arena.to_owned(), Declared::new(disposition));
        self
    }

    /// Drops one arena of `namespace`; the loss gives `reason` after the
    /// arena's name.
    pub fn drop_arena(&mut self, namespace: &str, arena: &str, reason: &str) -> &mut Self {
        self.entry(namespace).arenas.insert(
            arena.to_owned(),
            Declared {
                disposition: NativeDisposition::Dropped,
                reason: Some(Arc::from(reason)),
            },
        );
        self
    }

    /// Drops the records `ids` of `namespace`; the loss gives `reason` after
    /// the name of the arena that holds them. A record override is always a
    /// drop: a writer that keeps some records of an arena declares the arena
    /// `Written` or `Regenerated` and drops the complement.
    pub fn drop_records<I, S>(&mut self, namespace: &str, reason: &str, ids: I) -> &mut Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let reason: Arc<str> = Arc::from(reason);
        let declaration = self.entry(namespace);
        for id in ids {
            declaration.records.insert(
                id.into(),
                Declared {
                    disposition: NativeDisposition::Dropped,
                    reason: Some(Arc::clone(&reason)),
                },
            );
        }
        self
    }

    /// The declaration that holds for the records of `arena` in `namespace`
    /// that have no override.
    fn arena_declaration(&self, namespace: &str, arena: &str) -> &Declared {
        self.namespaces
            .get(namespace)
            .and_then(|declaration| {
                declaration
                    .arenas
                    .get(arena)
                    .or(declaration.disposition.as_ref())
            })
            .unwrap_or(&self.every)
    }

    fn resolve<'a>(&'a self, declared: &'a Declared) -> (NativeDisposition, Option<&'a str>) {
        let reason = declared.reason.as_deref().or(self.every.reason.as_deref());
        (declared.disposition, reason)
    }

    /// The declaration that holds for record `id` of `arena` in `namespace`.
    fn declared(
        &self,
        namespace: &str,
        arena: &str,
        id: &str,
    ) -> (NativeDisposition, Option<&str>) {
        let declared = self
            .namespaces
            .get(namespace)
            .and_then(|declaration| declaration.records.get(id))
            .unwrap_or_else(|| self.arena_declaration(namespace, arena));
        self.resolve(declared)
    }

    /// Whether the declaration drops every record of `arena` in `namespace`
    /// at arena, namespace or default level, and no record of `records` has
    /// an override.
    fn drops_whole_arena(&self, namespace: &str, arena: &str, records: &[NativeRecord]) -> bool {
        self.arena_declaration(namespace, arena).disposition == NativeDisposition::Dropped
            && self.namespaces.get(namespace).is_none_or(|declaration| {
                declaration.records.is_empty()
                    || !records
                        .iter()
                        .any(|record| declaration.records.contains_key(record.id()))
            })
    }

    /// What the payload does with record `id` of `arena` in `namespace`.
    #[must_use]
    pub fn disposition(&self, namespace: &str, arena: &str, id: &str) -> NativeDisposition {
        self.declared(namespace, arena, id).0
    }

    /// One `export:native.records-omitted` loss per nonempty dropped arena
    /// of `ir`, which states the count of dropped records in its message and
    /// its `count`. Where the declaration drops the whole arena and
    /// overrides no record of it, the message gives the reason of the drop,
    /// if any, and no id. Otherwise it lists each dropped id once: where the
    /// drops of the arena have one reason, every id follows the reason,
    /// sorted; where they have several, each reason follows with the ids it
    /// covers, sorted. `format` is the format's name as its write's losses
    /// spell it. The `unknowns` arena is never charged.
    pub(super) fn omission_losses(&self, ir: &CadIr, format: &str) -> Vec<LossNote> {
        let mut losses = Vec::new();
        for (namespace, arenas) in &ir.native.0 {
            let namespace = namespace.as_str();
            for (arena, records) in arenas.arenas() {
                let arena = arena.as_str();
                if records.is_empty() || arena == UNKNOWNS_ARENA {
                    continue;
                }
                let place = |count: usize| {
                    format!(
                        "the {format} write omits {count} native record(s) of `{namespace}` arena `{arena}`"
                    )
                };
                if self.drops_whole_arena(namespace, arena, records) {
                    let (_, reason) = self.resolve(self.arena_declaration(namespace, arena));
                    let place = place(records.len());
                    let message = match reason {
                        Some(reason) => format!("{place} {reason}"),
                        None => place,
                    };
                    losses.push(
                        ExportLossCode::NativeRecordsOmitted
                            .note(message)
                            .with_count(u64_from_index(records.len())),
                    );
                    continue;
                }
                let mut dropped: BTreeMap<Option<&str>, BTreeSet<&str>> = BTreeMap::new();
                for record in records {
                    let (disposition, reason) = self.declared(namespace, arena, record.id());
                    if disposition == NativeDisposition::Dropped {
                        dropped.entry(reason).or_default().insert(record.id());
                    }
                }
                if dropped.is_empty() {
                    continue;
                }
                let count = dropped.values().map(BTreeSet::len).sum::<usize>();
                let place = place(count);
                let list =
                    |ids: &BTreeSet<&str>| ids.iter().copied().collect::<Vec<_>>().join(", ");
                let message = match dropped.iter().collect::<Vec<_>>().as_slice() {
                    [(Some(reason), ids)] => format!("{place} {reason}: {}", list(ids)),
                    [(None, ids)] => format!("{place}: {}", list(ids)),
                    groups => {
                        let reasons = groups
                            .iter()
                            .map(|(reason, ids)| {
                                format!(
                                    "{}: {}",
                                    reason.unwrap_or("for no stated reason"),
                                    list(ids)
                                )
                            })
                            .collect::<Vec<_>>()
                            .join("; ");
                        format!("{place}: {reasons}")
                    }
                };
                losses.push(
                    ExportLossCode::NativeRecordsOmitted
                        .note(message)
                        .with_count(u64_from_index(count)),
                );
            }
        }
        losses
    }
}

#[cfg(test)]
mod tests;
