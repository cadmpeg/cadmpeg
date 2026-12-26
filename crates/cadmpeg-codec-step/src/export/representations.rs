// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;
use std::hash::Hash;

use super::Builder;
use crate::writer::{refs, string, Ref};

/// The representations that hold what a usage names. ISO 10303-43
/// `item_identified_representation_usage` UR1 and UR2 admit an item and a
/// definition once in a representation, so a repeat goes to a further one.
pub(super) struct Uses<K>(HashMap<K, usize>);

impl<K> Default for Uses<K> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<K: Eq + Hash> Uses<K> {
    /// The number of the representation that takes a usage of `ends`.
    pub(super) fn further<const N: usize>(&mut self, ends: [K; N]) -> usize {
        let index = self.next(&ends);
        self.0.extend(ends.map(|end| (end, index + 1)));
        index
    }

    /// As [`Self::further`], or `None`, which uses nothing, where `most`
    /// representations do not take it.
    pub(super) fn place<const N: usize>(&mut self, ends: [K; N], most: usize) -> Option<usize> {
        (self.next(&ends) < most).then(|| self.further(ends))
    }

    fn next(&self, ends: &[K]) -> usize {
        let used = ends.iter().filter_map(|end| self.0.get(end).copied());
        used.max().unwrap_or(0)
    }
}

impl Builder<'_> {
    /// Says which items of `representation` the shape aspect `aspect` is.
    pub(super) fn emit_item_usage(&mut self, aspect: Ref, representation: Ref, items: &[Ref]) {
        match items {
            [item] => self.emitter.emit(
                "GEOMETRIC_ITEM_SPECIFIC_USAGE",
                &format!("'','',{aspect},{representation},{item}"),
            ),
            _ => self.emitter.emit(
                "ITEM_IDENTIFIED_REPRESENTATION_USAGE",
                &format!(
                    "'','',{aspect},{representation},SET_REPRESENTATION_ITEM({})",
                    refs(items)
                ),
            ),
        };
    }

    pub(super) fn emit_shape_representation(
        &mut self,
        name: &str,
        items: Vec<Ref>,
        placements: Vec<Ref>,
        context: Ref,
    ) -> Ref {
        let written = items.clone();
        let representation = self.emit_partitioned_representation(name, items, placements, context);
        for item in written {
            if let Some((_, shape)) = self.item_representations.get_mut(&item) {
                *shape = representation;
            }
        }
        representation
    }

    fn emit_partitioned_representation(
        &mut self,
        name: &str,
        items: Vec<Ref>,
        placements: Vec<Ref>,
        context: Ref,
    ) -> Ref {
        let (sets, items): (Vec<_>, Vec<_>) = items
            .into_iter()
            .partition(|item| self.surface_set_items.contains(item));
        if sets.is_empty() {
            return self.emit_topology_representation(name, items, placements, context);
        }
        let representation = self.emitter.emit(
            "GEOMETRICALLY_BOUNDED_SURFACE_SHAPE_REPRESENTATION",
            &format!("{},{},{context}", string(name), refs(&sets)),
        );
        self.hold(&sets, representation);
        let sets = representation;
        // `representation.items` is SET [1:?]: with nothing left beside the
        // sets, the bounded-surface representation is the representation
        // itself (a legal `map_usage` of a body placement's map).
        if items.is_empty() && placements.is_empty() {
            return sets;
        }
        let representation = self.emit_topology_representation(name, items, placements, context);
        self.emitter.emit(
            "SHAPE_REPRESENTATION_RELATIONSHIP",
            &format!("'','',{representation},{sets}"),
        );
        representation
    }

    fn emit_topology_representation(
        &mut self,
        name: &str,
        items: Vec<Ref>,
        placements: Vec<Ref>,
        context: Ref,
    ) -> Ref {
        let (mut solids, mut other): (Vec<_>, Vec<_>) = items
            .into_iter()
            .partition(|item| self.advanced_brep_items.contains(item));
        if solids.is_empty() {
            let held = other.clone();
            other.extend(placements);
            let representation = self.emitter.emit(
                "SHAPE_REPRESENTATION",
                &format!("{},{},{context}", string(name), refs(&other)),
            );
            self.hold(&held, representation);
            return representation;
        }
        let held = solids.clone();
        solids.extend(placements);
        let representation = self.emitter.emit(
            "ADVANCED_BREP_SHAPE_REPRESENTATION",
            &format!("{},{},{context}", string(name), refs(&solids)),
        );
        self.hold(&held, representation);
        if !other.is_empty() {
            let related = self.emitter.emit(
                "SHAPE_REPRESENTATION",
                &format!("{},{},{context}", string(name), refs(&other)),
            );
            self.hold(&other, related);
            self.emitter.emit(
                "SHAPE_REPRESENTATION_RELATIONSHIP",
                &format!("'','',{representation},{related}"),
            );
        }
        representation
    }

    fn hold(&mut self, items: &[Ref], representation: Ref) {
        for item in items {
            self.item_representations
                .insert(*item, (representation, representation));
        }
    }
}
