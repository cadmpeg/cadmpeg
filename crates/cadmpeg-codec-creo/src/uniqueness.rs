// SPDX-License-Identifier: Apache-2.0
//! Unique lookups: the only item of an iterator, rows by identifier, and the
//! positions of identities.

use cadmpeg_core::decode::{insert_unique, unique_index};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub(crate) fn exactly_one<T>(mut iter: impl Iterator<Item = T>) -> Option<T> {
    let first = iter.next()?;
    iter.next().is_none().then_some(first)
}

/// The value that every item states, or nothing when two items differ.
pub(crate) fn all_equal<T: PartialEq>(mut iter: impl Iterator<Item = T>) -> Option<T> {
    let first = iter.next()?;
    iter.all(|item| item == first).then_some(first)
}

pub(crate) struct UniqueById<'a, T> {
    rows: HashMap<u32, Option<&'a T>>,
}

impl<'a, T> UniqueById<'a, T> {
    pub(crate) fn new(rows: impl IntoIterator<Item = &'a T>, id: impl Fn(&T) -> u32) -> Self {
        Self {
            rows: unique_index(rows.into_iter().map(|row| (id(row), row))),
        }
    }

    pub(crate) fn get(&self, id: u32) -> Option<&'a T> {
        self.rows.get(&id).copied().flatten()
    }

    pub(crate) fn contains(&self, id: u32) -> bool {
        self.rows.contains_key(&id)
    }
}

pub(crate) struct NumberedIdentityPositions {
    prefixes: Vec<&'static str>,
    positions: HashMap<u32, Option<usize>>,
}

impl NumberedIdentityPositions {
    pub(crate) fn new(
        ids: impl IntoIterator<Item = impl AsRef<str>>,
        prefix: &'static str,
    ) -> Self {
        Self::new_with_prefixes(ids, &[prefix])
    }

    pub(crate) fn new_with_prefixes(
        ids: impl IntoIterator<Item = impl AsRef<str>>,
        prefixes: &[&'static str],
    ) -> Self {
        let mut indexed = Self {
            prefixes: prefixes.to_vec(),
            positions: HashMap::new(),
        };
        for (position, id) in ids.into_iter().enumerate() {
            indexed.admit(id.as_ref(), position);
        }
        indexed
    }

    pub(crate) fn admit(&mut self, id: &str, position: usize) {
        let Some(number) = self
            .prefixes
            .iter()
            .find_map(|prefix| crate::identity::numbered_identity(id, prefix))
        else {
            return;
        };
        insert_unique(&mut self.positions, number, position);
    }

    pub(crate) fn contains(&self, number: u32) -> bool {
        self.positions.contains_key(&number)
    }

    pub(crate) fn unique(&self, number: u32) -> Option<usize> {
        self.positions.get(&number).copied().flatten()
    }
}

pub(crate) struct ExactIdPositions {
    first: BTreeMap<String, usize>,
    duplicates: BTreeSet<String>,
}

impl ExactIdPositions {
    pub(crate) fn new(ids: impl IntoIterator<Item = impl AsRef<str>>) -> Self {
        let mut indexed = Self {
            first: BTreeMap::new(),
            duplicates: BTreeSet::new(),
        };
        for (position, id) in ids.into_iter().enumerate() {
            indexed.admit(id.as_ref(), position);
        }
        indexed
    }

    pub(crate) fn admit(&mut self, id: &str, position: usize) {
        match self.first.entry(id.to_owned()) {
            std::collections::btree_map::Entry::Occupied(_) => {
                self.duplicates.insert(id.to_owned());
            }
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(position);
            }
        }
    }

    pub(crate) fn contains(&self, id: &str) -> bool {
        self.first.contains_key(id)
    }

    pub(crate) fn first(&self, id: &str) -> Option<usize> {
        self.first.get(id).copied()
    }

    pub(crate) fn unique(&self, id: &str) -> Option<usize> {
        if self.duplicates.contains(id) {
            None
        } else {
            self.first.get(id).copied()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{exactly_one, ExactIdPositions, NumberedIdentityPositions, UniqueById};

    #[test]
    fn unique_by_id_matches_the_per_identifier_scan() {
        let rows = [
            (3, 'a'),
            (1, 'b'),
            (3, 'c'),
            (0, 'd'),
            (7, 'e'),
            (3, 'f'),
            (7, 'g'),
        ];
        let index = UniqueById::new(&rows, |row| row.0);
        for id in 0..=8 {
            assert_eq!(
                index.get(id),
                exactly_one(rows.iter().filter(|row| row.0 == id)),
                "{id}"
            );
            assert_eq!(
                index.contains(id),
                rows.iter().any(|row| row.0 == id),
                "{id}"
            );
        }
    }

    #[test]
    fn numbered_identity_positions_match_the_prefix_scan() {
        let prefix = "creo:visibgeom:point#";
        let ids = [
            "creo:visibgeom:point#1",
            "creo:visibgeom:point#2",
            "creo:visibgeom:point#02",
            "creo:visibgeom:vertex#3",
            "creo:visibgeom:point#3",
            "creo:visibgeom:point#2",
            "creo:visibgeom:point#4",
            "creo:novisgeom:point#5",
            "creo:visibgeom:point#4294967295",
        ];
        let scanned = |ids: &[&str], number: u32| {
            (
                ids.iter()
                    .any(|id| crate::identity::matches_numbered_identity(id, prefix, number)),
                exactly_one(ids.iter().enumerate().filter_map(|(position, id)| {
                    crate::identity::matches_numbered_identity(id, prefix, number)
                        .then_some(position)
                })),
            )
        };
        let index = NumberedIdentityPositions::new(ids, prefix);
        for number in [0, 1, 2, 3, 4, 5, 6, u32::MAX] {
            assert_eq!(
                (index.contains(number), index.unique(number)),
                scanned(&ids, number),
                "{number}"
            );
        }

        let mut positions = NumberedIdentityPositions::new(ids.iter().take(3).copied(), prefix);
        for appended in 3..=ids.len() {
            let slice = &ids[..appended];
            for number in [0, 1, 2, 3, 4, 5, 6, u32::MAX] {
                assert_eq!(
                    (positions.contains(number), positions.unique(number)),
                    scanned(slice, number),
                    "{number} after {appended} ids"
                );
            }
            if appended < ids.len() {
                positions.admit(ids[appended], appended);
            }
        }
    }

    #[test]
    fn exact_id_positions_match_the_equality_scan() {
        let ids = [
            "creo:visibgeom:surface#1",
            "creo:visibgeom:surface#2",
            "creo:visibgeom:surface#02",
            "creo:novisgeom:surface#2",
            "creo:visibgeom:surface#2",
            "creo:actdatums:surface#4",
            "creo:visibgeom:pcurve#1:5",
            "creo:visibgeom:pcurve#1:5",
            "creo:visibgeom:curve#7",
        ];
        let scanned =
            |ids: &[&str], id: &str| {
                (
                    ids.contains(&id),
                    ids.iter().position(|candidate| *candidate == id),
                    exactly_one(ids.iter().enumerate().filter_map(|(position, candidate)| {
                        (*candidate == id).then_some(position)
                    })),
                )
            };
        let queries = [
            "creo:visibgeom:surface#1",
            "creo:visibgeom:surface#2",
            "creo:visibgeom:surface#02",
            "creo:novisgeom:surface#2",
            "creo:actdatums:surface#4",
            "creo:visibgeom:pcurve#1:5",
            "creo:visibgeom:curve#7",
            "creo:visibgeom:surface#3",
        ];
        let index = ExactIdPositions::new(ids);
        for id in queries {
            assert_eq!(
                (index.contains(id), index.first(id), index.unique(id)),
                scanned(&ids, id),
                "{id}"
            );
        }

        let mut positions = ExactIdPositions::new(ids.iter().take(3).copied());
        for appended in 3..=ids.len() {
            let slice = &ids[..appended];
            for id in queries {
                assert_eq!(
                    (
                        positions.contains(id),
                        positions.first(id),
                        positions.unique(id)
                    ),
                    scanned(slice, id),
                    "{id} after {appended} ids"
                );
            }
            if appended < ids.len() {
                positions.admit(ids[appended], appended);
            }
        }
    }
}
