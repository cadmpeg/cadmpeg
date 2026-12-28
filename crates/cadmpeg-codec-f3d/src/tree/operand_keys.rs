// SPDX-License-Identifier: Apache-2.0
//! The native keys that name an occurrence below its parent, and the walk from
//! an occurrence down the keys of a joint operand.

use std::collections::{BTreeMap, HashMap};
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

/// The record that an occurrence of `scope` names, and the key of that
/// occurrence: the reference that the insert joins, or the scope. An insert
/// that joins no reference has no key when a reference has the same key. An
/// insert that agrees with several references has no occurrence and no key.
pub(crate) fn placed_insert_key<'a>(
    references: &'a [XrefReference],
    scope: &'a DesignParameterScope,
) -> Option<(&'a str, &'a str)> {
    let (id, key) = insert_key(scope)?;
    match crate::xref::component_insert_scope_reference(references, scope) {
        InsertReferenceMatch::One(reference) => {
            let own = reference_key(reference).map(|(_, own)| own);
            return Some((reference.id.as_str(), own.unwrap_or(key)));
        }
        InsertReferenceMatch::Ambiguous(_) => return None,
        InsertReferenceMatch::None => {}
    }
    let stream = cadmpeg_f3d_native::ids::native_stream(id)?;
    let referenced = references.iter().any(|reference| {
        reference
            .placement_source
            .as_ref()
            .is_some_and(|source| source.stream == stream)
            && reference_key(reference).is_some_and(|(_, own)| own.eq_ignore_ascii_case(key))
    });
    (!referenced).then_some((id, key))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyMode {
    NativeOnly,
    NativeAndSegment,
}

pub(crate) struct OperandKeys<'a>(BTreeMap<&'a str, (Option<&'a str>, &'a str)>);

impl<'a> OperandKeys<'a> {
    pub(crate) fn new(
        carriers: &'a [DesignComponentOccurrence],
        references: &'a [XrefReference],
        scopes: &'a [DesignParameterScope],
    ) -> Self {
        let carriers = carriers.iter().map(|carrier| {
            let (id, key) = carrier_key(carrier);
            (id, (cadmpeg_f3d_native::ids::native_stream(id), key))
        });
        let inserts = scopes.iter().filter_map(|scope| {
            let (id, key) = placed_insert_key(references, scope)?;
            Some((id, (cadmpeg_f3d_native::ids::native_stream(&scope.id), key)))
        });
        let references = references.iter().filter_map(|reference| {
            let (id, key) = reference_key(reference)?;
            let stream = reference.placement_source.as_ref()?.stream.as_str();
            Some((id, (Some(stream), key)))
        });
        Self(carriers.chain(inserts).chain(references).collect())
    }

    pub(crate) fn native_with_stream(
        &self,
        child: &Occurrence,
    ) -> Option<(Option<&'a str>, &'a str)> {
        let record = child.native_ref.as_ref()?;
        self.0.get(record.as_str()).copied()
    }

    fn native<'s>(&'s self, child: &Occurrence) -> Option<&'s str> {
        self.native_with_stream(child).map(|(_, key)| key)
    }

    pub(crate) fn index_with<'c, P: Clone + Eq + Hash, C: Copy + Eq>(
        &self,
        mode: KeyMode,
        children: impl IntoIterator<Item = (P, C, &'c Occurrence)>,
    ) -> KeyedChildren<P, C> {
        let mut index = KeyedChildren::new();
        for (parent, value, child) in children {
            let segment =
                (mode == KeyMode::NativeAndSegment).then(|| super::identity_segment(&child.id));
            for key in segment.into_iter().chain(self.native(child)) {
                index.insert(parent.clone(), key, value);
            }
        }
        index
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
                    descent.occurrence = child;
                    descent.consumed += 1;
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
