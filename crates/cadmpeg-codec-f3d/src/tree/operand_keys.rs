// SPDX-License-Identifier: Apache-2.0
//! The native keys that name an occurrence below its parent, and the walk from
//! an occurrence down the keys of a joint operand.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::Hash;

use crate::xref::InsertReferenceMatch;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::products::Occurrence;

use cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrence;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::xref::XrefReference;

pub(crate) fn carrier_key(carrier: &DesignComponentOccurrence) -> (&str, &str) {
    (carrier.id.as_str(), carrier.occurrence_guid.as_str())
}

pub(crate) fn reference_key(reference: &XrefReference) -> Option<(&str, &str)> {
    let source = reference.placement_source.as_ref()?;
    Some((
        reference.id.as_str(),
        source.occurrence_guid.as_ref()?.as_str(),
    ))
}

pub(crate) fn insert_key(scope: &DesignParameterScope) -> Option<(&str, &str)> {
    Some((scope.id.as_str(), scope.component_insert_occurrence_key()?))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyMode {
    NativeOnly,
    NativeAndSegment,
}

/// The keys of the occurrences. An insert gives its key to its own occurrence or
/// to the reference that it joins. A key that yields names an occurrence only
/// while no other record of the document has it.
#[derive(Clone)]
pub(crate) struct OperandKeys<'a> {
    keys: BTreeMap<&'a str, (Option<&'a str>, &'a str)>,
    /// The records whose key an insert gives.
    inserted: BTreeSet<&'a str>,
    yielding: BTreeSet<&'a str>,
    /// The keys that the inserts give to linked members in place of their own.
    members: BTreeMap<&'a str, &'a str>,
}

fn document_key(stream: Option<&str>, key: &str) -> (String, String) {
    let document = stream.map_or("", cadmpeg_f3d_native::ids::document_prefix);
    (document.to_owned(), key.to_ascii_lowercase())
}

impl<'a> OperandKeys<'a> {
    pub(crate) fn new(
        carriers: &'a [DesignComponentOccurrence],
        references: &'a [XrefReference],
        scopes: &'a [DesignParameterScope],
    ) -> Self {
        let mut keys = carriers
            .iter()
            .map(|carrier| {
                let (id, key) = carrier_key(carrier);
                (id, (cadmpeg_f3d_native::ids::native_stream(id), key))
            })
            .collect::<BTreeMap<_, _>>();
        let mut referenced = BTreeSet::new();
        let mut by_carrier = HashMap::<_, Vec<&XrefReference>>::new();
        for reference in references {
            let Some(source) = &reference.placement_source else {
                continue;
            };
            by_carrier
                .entry((source.stream.as_str(), source.carrier_record_index))
                .or_default()
                .push(reference);
            if let Some((id, key)) = reference_key(reference) {
                let stream = Some(source.stream.as_str());
                referenced.insert(document_key(stream, key));
                keys.insert(id, (stream, key));
            }
        }
        let mut inserted = BTreeSet::new();
        let mut members = BTreeMap::new();
        let mut given = BTreeMap::<_, Vec<_>>::new();
        for scope in scopes {
            let Some((id, key)) = insert_key(scope) else {
                continue;
            };
            let stream = cadmpeg_f3d_native::ids::native_stream(id);
            let yields = scope.component_insert_key_yields();
            if !yields {
                keys.insert(id, (stream, key));
                inserted.insert(id);
            }
            let carrier = scope.component_insert_construction().map_or_else(
                || scope.component_insert_placement()?.carrier_record_index,
                |construction| Some(construction.carrier_record_index),
            );
            let placed = carrier
                .and_then(|carrier| {
                    let stream = stream.unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM);
                    by_carrier.get(&(stream, u64::from(carrier)))
                })
                .into_iter()
                .flatten()
                .copied();
            let record = match crate::xref::component_insert_scope_reference(placed, scope) {
                InsertReferenceMatch::One(reference) => {
                    if !yields {
                        members.insert(reference.id.as_str(), key);
                    }
                    if reference_key(reference).is_some() {
                        continue;
                    }
                    reference.id.as_str()
                }
                InsertReferenceMatch::None
                    if yields && !referenced.contains(&document_key(stream, key)) =>
                {
                    id
                }
                InsertReferenceMatch::None | InsertReferenceMatch::Ambiguous(_) => continue,
            };
            given.entry(record).or_default().push((stream, key));
        }
        let mut yielding = BTreeSet::new();
        for (record, stated) in given {
            let [first, rest @ ..] = stated.as_slice() else {
                continue;
            };
            if rest
                .iter()
                .all(|(_, key)| key.eq_ignore_ascii_case(first.1))
            {
                keys.insert(record, *first);
                inserted.insert(record);
                yielding.insert(record);
            }
        }
        Self {
            keys,
            inserted,
            yielding,
            members,
        }
    }

    /// These keys without each yielding key that another placed record of the
    /// same document has.
    pub(crate) fn among(mut self, occurrences: &[Occurrence]) -> Self {
        let mut owners = HashMap::<_, BTreeSet<&str>>::new();
        for occurrence in occurrences {
            let Some((id, (stream, key))) = occurrence
                .native_ref
                .as_ref()
                .and_then(|record| self.keys.get_key_value(record.as_str()))
            else {
                continue;
            };
            owners
                .entry(document_key(*stream, key))
                .or_default()
                .insert(*id);
        }
        for ids in owners.values().filter(|ids| ids.len() > 1) {
            for id in ids {
                if self.yielding.remove(id) {
                    self.inserted.remove(id);
                    self.keys.remove(id);
                }
            }
        }
        self
    }

    /// These keys without the keys that yield, or `None` where no key yields.
    pub(crate) fn settled(&self) -> Option<Self> {
        if self.yielding.is_empty() {
            return None;
        }
        let mut settled = self.clone();
        for record in std::mem::take(&mut settled.yielding) {
            settled.keys.remove(record);
            settled.inserted.remove(record);
        }
        Some(settled)
    }

    /// The key of the linked member that `record` places, when it does not yield.
    pub(crate) fn settled_member_key(&self, record: &str) -> Option<&'a str> {
        self.members
            .get(record)
            .copied()
            .or_else(|| self.key(record).filter(|_| !self.yielding.contains(record)))
    }

    pub(crate) fn key(&self, record: &str) -> Option<&'a str> {
        self.keys.get(record).map(|(_, key)| *key)
    }

    /// Whether an insert gives `record` its key.
    pub(crate) fn is_inserted(&self, record: &str) -> bool {
        self.inserted.contains(record)
    }

    pub(crate) fn native_with_stream(
        &self,
        child: &Occurrence,
    ) -> Option<(Option<&'a str>, &'a str)> {
        let record = child.native_ref.as_ref()?;
        self.keys.get(record.as_str()).copied()
    }

    fn native<'s>(&'s self, child: &Occurrence) -> Option<&'s str> {
        self.native_with_stream(child).map(|(_, key)| key)
    }

    pub(crate) fn index_with<'c, P: Clone + Eq + Hash, C: Copy + Eq>(
        &self,
        mode: KeyMode,
        children: impl IntoIterator<Item = (P, C, &'c Occurrence)>,
    ) -> KeyedChildren<P, C> {
        index_keys(mode, children, |child| self.native(child))
    }

    /// The index without the keys that yield.
    pub(crate) fn settled_index<'c, P: Clone + Eq + Hash, C: Copy + Eq>(
        &self,
        children: impl IntoIterator<Item = (P, C, &'c Occurrence)>,
    ) -> KeyedChildren<P, C> {
        index_keys(KeyMode::NativeAndSegment, children, |child| {
            let record = child.native_ref.as_ref()?.as_str();
            self.key(record).filter(|_| !self.yielding.contains(record))
        })
    }

    pub(crate) fn index<'c, P: Clone + Eq + Hash, C: Copy + Eq>(
        &self,
        children: impl IntoIterator<Item = (P, C, &'c Occurrence)>,
    ) -> KeyedChildren<P, C> {
        self.index_with(KeyMode::NativeAndSegment, children)
    }

    pub(crate) fn children<'o>(
        &self,
        occurrences: &'o [Occurrence],
        parents: &BTreeMap<OccurrenceId, OccurrenceId>,
    ) -> KeyedOccurrences<'o> {
        self.index(
            occurrences
                .iter()
                .filter_map(|child| Some((parents.get(&child.id)?.clone(), &child.id, child))),
        )
    }
}

fn index_keys<'k, 'c, P: Clone + Eq + Hash, C: Copy + Eq>(
    mode: KeyMode,
    children: impl IntoIterator<Item = (P, C, &'c Occurrence)>,
    native: impl Fn(&'c Occurrence) -> Option<&'k str>,
) -> KeyedChildren<P, C> {
    let mut index = KeyedChildren::new();
    for (parent, value, child) in children {
        if mode == KeyMode::NativeAndSegment {
            index.insert(parent.clone(), super::identity_segment(&child.id), value);
        }
        if let Some(key) = native(child) {
            index.insert(parent, key, value);
        }
    }
    index
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Named<C> {
    Child(C),
    Shared,
}

#[derive(Clone)]
pub(crate) struct KeyedChildren<P, C>(HashMap<P, HashMap<String, Named<C>>>);

pub(crate) type KeyedOccurrences<'o> = KeyedChildren<OccurrenceId, &'o OccurrenceId>;

impl<P: Eq + Hash, C: Copy + Eq> KeyedChildren<P, C> {
    pub(crate) fn new() -> Self {
        Self(HashMap::new())
    }

    pub(crate) fn insert(&mut self, parent: P, key: &str, child: C) {
        self.0
            .entry(parent)
            .or_default()
            .entry(key.to_ascii_lowercase())
            .and_modify(|named| {
                if *named != Named::Child(child) {
                    *named = Named::Shared;
                }
            })
            .or_insert(Named::Child(child));
    }

    pub(crate) fn step(&self, parent: &P, key: &str) -> Option<Named<C>> {
        self.0.get(parent)?.get(&key.to_ascii_lowercase()).copied()
    }

    pub(crate) fn anywhere(&self, key: &str) -> Option<Named<C>> {
        let key = key.to_ascii_lowercase();
        let mut named = self.0.values().filter_map(|children| children.get(&key));
        let first = named.next().copied()?;
        Some(if named.next().is_some() {
            Named::Shared
        } else {
            first
        })
    }

    pub(crate) fn has_children(&self, parent: &P) -> bool {
        self.0.contains_key(parent)
    }
}

pub(crate) struct Descent<'o, 'k> {
    pub(crate) occurrence: &'o OccurrenceId,
    pub(crate) consumed: usize,
    pub(crate) ambiguous: Option<&'k str>,
}

impl<'o> KeyedOccurrences<'o> {
    pub(crate) fn descend<'s, 'k>(
        &self,
        start: &'s OccurrenceId,
        keys: impl IntoIterator<Item = &'k String>,
    ) -> Descent<'s, 'k>
    where
        'o: 's,
    {
        let mut descent = Descent {
            occurrence: start,
            consumed: 0,
            ambiguous: None,
        };
        for key in keys {
            match self.step(descent.occurrence, key) {
                Some(Named::Child(child)) => {
                    let Some(next) = descent.consumed.checked_add(1) else {
                        descent.ambiguous = Some(key);
                        break;
                    };
                    descent.occurrence = child;
                    descent.consumed = next;
                }
                Some(Named::Shared) => {
                    descent.ambiguous = Some(key);
                    break;
                }
                None => break,
            }
        }
        descent
    }
}

#[cfg(test)]
mod tests;
