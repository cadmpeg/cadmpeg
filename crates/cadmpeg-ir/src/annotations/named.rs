// SPDX-License-Identifier: Apache-2.0
//! The records of a document that annotation keys name (§3.2), and the
//! removal of the annotations of records that leave a document.

use std::collections::{BTreeSet, HashMap, HashSet};

use super::{AnnotationKey, AnnotationTarget, Annotations};
use crate::brep::Topology;
use crate::document::{ArenaHome, CadIr};
use crate::identity_hash::FastBuildHasher;
use crate::native::NativeRecord;

#[doc(hidden)]
pub fn deltas(ir: &CadIr) -> impl Iterator<Item = (&str, &Topology)> {
    crate::document::stored_deltas(ir).map(|(_, id, delta)| (id, &delta.records))
}

pub(crate) fn delta_records(ir: &CadIr) -> BTreeSet<(&str, &str)> {
    deltas(ir)
        .flat_map(|(qualifier, records)| {
            records
                .identities()
                .into_iter()
                .map(move |record| (qualifier, record))
        })
        .collect()
}

#[doc(hidden)]
pub fn delta_records_map(
    ir: &CadIr,
) -> HashMap<&str, HashSet<&str, FastBuildHasher>, FastBuildHasher> {
    let mut map: HashMap<&str, HashSet<&str, FastBuildHasher>, FastBuildHasher> =
        HashMap::default();
    for (qualifier, records) in deltas(ir) {
        let ids = records.identities();
        let set = map.entry(qualifier).or_insert_with(|| {
            HashSet::with_capacity_and_hasher(ids.len(), FastBuildHasher::default())
        });
        set.extend(ids);
    }
    map
}

#[doc(hidden)]
pub fn design_and_process_records_set(ir: &CadIr) -> HashSet<&str, FastBuildHasher> {
    ir.arenas()
        .record_ids()
        .into_iter()
        .filter(|(arena, _)| matches!(arena.home(), ArenaHome::Design | ArenaHome::Process))
        .flat_map(|(_, (_, ids))| ids)
        .collect()
}

fn entities(ir: &CadIr) -> impl Iterator<Item = &str> {
    let arenas = ir
        .arenas()
        .record_ids()
        .into_iter()
        .flat_map(|(_, (_, ids))| ids);
    let native = ir
        .native
        .0
        .values()
        .flat_map(|namespace| namespace.arenas().values())
        .flatten()
        .map(NativeRecord::id);
    arenas.chain(native)
}

struct Named<'ir> {
    entities: BTreeSet<&'ir str>,
    deltas: BTreeSet<(&'ir str, &'ir str)>,
}

impl<'ir> Named<'ir> {
    fn of(ir: &'ir CadIr) -> Self {
        Self {
            entities: entities(ir).collect(),
            deltas: delta_records(ir),
        }
    }
}

#[doc(hidden)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Removed {
    entities: BTreeSet<String>,
    deltas: BTreeSet<(String, String)>,
    stood_in: BTreeSet<String>,
}

impl Removed {
    pub(crate) fn before(ir: &CadIr) -> Self {
        let named = Named::of(ir);
        Self::of_records(
            named.entities.into_iter().map(str::to_owned),
            named
                .deltas
                .into_iter()
                .map(|(qualifier, record)| (qualifier.to_owned(), record.to_owned())),
        )
    }

    pub(crate) fn of_records(
        entities: impl IntoIterator<Item = String>,
        deltas: impl IntoIterator<Item = (String, String)>,
    ) -> Self {
        Self {
            entities: entities.into_iter().collect(),
            deltas: deltas.into_iter().collect(),
            stood_in: BTreeSet::new(),
        }
    }

    pub(crate) fn and_stood_in(mut self, stood_in: BTreeSet<String>) -> Self {
        self.stood_in.extend(stood_in);
        self
    }

    pub(crate) fn after(self, ir: &CadIr) -> Self {
        if self.is_empty() {
            return self;
        }
        self.left(&Named::of(ir))
    }

    fn left(mut self, named: &Named<'_>) -> Self {
        self.entities
            .retain(|id| !named.entities.contains(id.as_str()));
        self.deltas.retain(|(qualifier, record)| {
            !named
                .deltas
                .contains(&(qualifier.as_str(), record.as_str()))
        });
        self
    }

    fn is_empty(&self) -> bool {
        self.entities.is_empty() && self.deltas.is_empty() && self.stood_in.is_empty()
    }

    pub(crate) fn names(&self, key: &AnnotationKey) -> bool {
        match key.target() {
            AnnotationTarget::Entity(id) => {
                self.entities.contains(id) || self.stood_in.contains(id)
            }
            AnnotationTarget::Delta { qualifier, record } => {
                self.entities.contains(qualifier)
                    || self
                        .deltas
                        .contains(&(qualifier.to_owned(), record.to_owned()))
            }
        }
    }
}

impl Annotations {
    pub(crate) fn is_empty(&self) -> bool {
        self.provenance.is_empty() && self.exactness.is_empty()
    }

    pub(crate) fn remove(&mut self, removed: &Removed) {
        self.provenance.retain(|key, _| !removed.names(key));
        self.exactness.retain(|key, _| !removed.names(key));
    }

    /// Removes the annotations of the entity `id`.
    pub fn remove_record(&mut self, id: &str) {
        self.provenance.remove(id);
        self.exactness.remove(id);
    }

    /// Removes the annotations of each entity whose id is in `dropped`.
    pub fn remove_records_batch(&mut self, dropped: &HashSet<&str, FastBuildHasher>) {
        if dropped.is_empty() {
            return;
        }
        let max_len = self.provenance.len().max(self.exactness.len());
        if dropped.len() <= 32
            || dropped
                .len()
                .checked_mul(32)
                .is_some_and(|scaled| scaled < max_len)
        {
            for &id in dropped {
                self.remove_record(id);
            }
            return;
        }
        self.provenance
            .retain(|key, _| !dropped.contains(key.as_str()));
        self.exactness
            .retain(|key, _| !dropped.contains(key.as_str()));
    }

    /// Retains each key whose [`AnnotationKey::owner`] is a record of `ir`
    /// (a record of an arena or a native record) or a record `retained`
    /// keeps. The annotations of each record a decoder dropped leave with it
    /// (§3.3).
    pub fn retain_records_of(&mut self, ir: &CadIr, mut retained: impl FnMut(&str) -> bool) {
        let mut named: Option<HashSet<&str, FastBuildHasher>> = None;
        self.retain_entities(|owner| {
            retained(owner)
                || named
                    .get_or_insert_with(|| entities(ir).collect())
                    .contains(owner)
        });
    }
}
