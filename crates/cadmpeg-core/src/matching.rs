// SPDX-License-Identifier: Apache-2.0
//! Matchings of items with partners, where no two items take one partner.

use std::collections::btree_map::{BTreeMap, Entry};
use std::collections::VecDeque;
use std::convert::Infallible;

use crate::graph::cycles;

/// A partner for each item, and no partner for two.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Matching<K> {
    partners: Vec<K>,
    owners: BTreeMap<K, usize>,
}

/// A matching that gives a partner to each item below `items`, or `None`
/// where there is none. `choices` gives the partners that an item can take.
pub fn complete<K: Copy + Ord, T: IntoIterator<Item = K>>(
    items: usize,
    choices: impl Fn(usize) -> T,
) -> Option<Matching<K>> {
    let Ok(matching) = complete_within(items, choices, || Ok::<(), Infallible>(()));
    matching
}

/// As [`complete`], where `charge` counts each choice that the search looks
/// at. For each item, the search looks at each choice at most once.
///
/// # Errors
///
/// The error of `charge`, which ends the search.
pub fn complete_within<K, T, E>(
    items: usize,
    choices: impl Fn(usize) -> T,
    mut charge: impl FnMut() -> Result<(), E>,
) -> Result<Option<Matching<K>>, E>
where
    K: Copy + Ord,
    T: IntoIterator<Item = K>,
{
    let mut partners = Vec::<K>::with_capacity(items);
    let mut owners = BTreeMap::<K, usize>::new();
    // The item from which the search reached each partner.
    let mut reached = BTreeMap::<K, usize>::new();
    let mut pending = VecDeque::new();
    for root in 0..items {
        reached.clear();
        pending.clear();
        pending.push_back(root);
        let mut free = None;
        'search: while let Some(item) = pending.pop_front() {
            for partner in choices(item) {
                charge()?;
                let Entry::Vacant(entry) = reached.entry(partner) else {
                    continue;
                };
                entry.insert(item);
                if let Some(&owner) = owners.get(&partner) {
                    pending.push_back(owner);
                } else {
                    free = Some(partner);
                    break 'search;
                }
            }
        }
        let Some(mut partner) = free else {
            return Ok(None);
        };
        // Each item on the way to the free partner takes the next partner of
        // the way and leaves its own to the item before it.
        while let Some(&item) = reached.get(&partner) {
            owners.insert(partner, item);
            let Some(held) = partners.get_mut(item) else {
                partners.push(partner);
                break;
            };
            partner = std::mem::replace(held, partner);
        }
    }
    Ok(Some(Matching { partners, owners }))
}

impl<K: Copy + Ord> Matching<K> {
    /// The partner of each item.
    #[must_use]
    pub fn into_partners(self) -> Vec<K> {
        self.partners
    }

    /// Whether this is the only matching that gives each item a partner from
    /// `choices`, the choices that it was made from.
    pub fn is_only<T: IntoIterator<Item = K>>(&self, choices: impl Fn(usize) -> T) -> bool {
        // Two matchings differ by an item that takes a free partner, or by
        // items that pass their partners on in a ring.
        let items = self.partners.len();
        let all_owned = |item| {
            choices(item)
                .into_iter()
                .all(|partner| self.owners.contains_key(&partner))
        };
        (0..items).all(all_owned)
            && cycles(items, |item| {
                choices(item)
                    .into_iter()
                    .filter_map(|partner| self.owners.get(&partner).copied())
                    .filter(move |&owner| owner != item)
            })
            .sets
            .is_empty()
    }

    /// For each item, the partners from `choices` that some matching gives it,
    /// in the order of `choices`, the choices that this matching was made from.
    pub fn possible<T: IntoIterator<Item = K>>(&self, choices: impl Fn(usize) -> T) -> Vec<Vec<K>> {
        // An item can take a free partner, and the partner of another item that
        // reaches a free partner or the first item over the choices. The node
        // `free` stands for all free partners. Its edges to the items close
        // each way to a free partner into a ring.
        let free = self.partners.len();
        let owner = |partner| self.owners.get(&partner).copied().unwrap_or(free);
        let rings = cycles(free + 1, |node| {
            let items = (node == free).then_some(0..free);
            let owners = (node != free).then(|| {
                let others = choices(node).into_iter().map(owner);
                others.filter(move |&owner| owner != node)
            });
            items
                .into_iter()
                .flatten()
                .chain(owners.into_iter().flatten())
        });
        let mut ring_of = BTreeMap::new();
        for (ring, nodes) in rings.sets.into_iter().enumerate() {
            ring_of.extend(nodes.into_iter().map(|node| (node, ring)));
        }
        let can_take = |item, partner| {
            let owner = owner(partner);
            let ring = ring_of.get(&owner);
            owner == item || owner == free || ring.is_some() && ring == ring_of.get(&item)
        };
        (0..free)
            .map(|item| {
                let partners = choices(item).into_iter();
                partners
                    .filter(|&partner| can_take(item, partner))
                    .collect()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
