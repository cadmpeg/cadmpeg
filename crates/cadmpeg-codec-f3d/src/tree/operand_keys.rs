// SPDX-License-Identifier: Apache-2.0
//! The native keys that name an occurrence below its parent, and the walk from
//! an occurrence down the keys of a joint operand.

use std::collections::{BTreeMap, HashMap};
use std::hash::Hash;

use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::products::Occurrence;

use crate::records::feature::assembly_features::DesignComponentOccurrence;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::xref::XrefReference;

/// The key that a component occurrence carrier stores, after its record id.
pub(crate) fn carrier_key(carrier: &DesignComponentOccurrence) -> (&str, &str) {
    (carrier.id.as_str(), carrier.occurrence_guid.as_str())
}

/// The key that the placement source of an external reference stores, after the
/// id of the reference.
pub(crate) fn reference_key(reference: &XrefReference) -> Option<(&str, &str)> {
    let source = reference.placement_source.as_ref()?;
    Some((
        reference.id.as_str(),
        source.occurrence_guid.as_ref()?.as_str(),
    ))
}

/// The key that the construction of a component insert stores, after the id of
/// its scope.
pub(crate) fn insert_key(scope: &DesignParameterScope) -> Option<(&str, &str)> {
    let construction = scope.component_insert_construction()?;
    Some((
        scope.id.as_str(),
        construction.occurrence_key.as_ref()?.value.as_str(),
    ))
}

/// The native occurrence key of each record that places an occurrence, by the
/// id of the record.
pub(crate) struct OperandKeys<'a>(BTreeMap<&'a str, &'a str>);

impl<'a> OperandKeys<'a> {
    pub(crate) fn new(
        carriers: &'a [DesignComponentOccurrence],
        references: &'a [XrefReference],
        scopes: &'a [DesignParameterScope],
    ) -> Self {
        Self(
            carriers
                .iter()
                .map(carrier_key)
                .chain(references.iter().filter_map(reference_key))
                .chain(scopes.iter().filter_map(insert_key))
                .collect(),
        )
    }

    fn native<'s>(&'s self, child: &Occurrence) -> Option<&'s str> {
        let record = child.native_ref.as_ref()?;
        self.0.get(record.as_str()).copied()
    }

    /// The children of each parent by their native keys and by their identity
    /// segments. Each item is a parent, what stands for its child, and the child.
    pub(crate) fn index<'c, P: Clone + Eq + Hash, C: Copy + Eq>(
        &self,
        children: impl IntoIterator<Item = (P, C, &'c Occurrence)>,
    ) -> KeyedChildren<P, C> {
        let mut index = KeyedChildren::new();
        for (parent, value, child) in children {
            let segment = super::identity_segment(&child.id);
            for key in std::iter::once(segment).chain(self.native(child)) {
                index.insert(parent.clone(), key, value);
            }
        }
        index
    }

    /// The children of each occurrence. `parents` gives each occurrence's parent.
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

/// What a key names below one parent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Named<C> {
    Child(C),
    /// Two children have the key.
    Shared,
}

/// What each key names below each parent, without regard to case.
#[derive(Clone)]
pub(crate) struct KeyedChildren<P, C>(HashMap<P, HashMap<String, Named<C>>>);

/// The child occurrences of each occurrence.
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

    /// What `key` names below `parent`; `None` where no child has the key.
    pub(crate) fn step(&self, parent: &P, key: &str) -> Option<Named<C>> {
        self.0.get(parent)?.get(&key.to_ascii_lowercase()).copied()
    }

    /// What `key` names below any parent; `None` where no child has the key.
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

/// Where the leading keys of an operand lead.
pub(crate) struct Descent<'o, 'k> {
    pub(crate) occurrence: &'o OccurrenceId,
    /// The count of the keys that each name one child.
    pub(crate) consumed: usize,
    /// The next key, where two children share it.
    pub(crate) ambiguous: Option<&'k str>,
}

impl<'o> KeyedOccurrences<'o> {
    /// Move from `start` to the child that each leading key names, while
    /// exactly one child has the key.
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
