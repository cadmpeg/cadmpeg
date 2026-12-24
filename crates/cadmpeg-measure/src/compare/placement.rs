// SPDX-License-Identifier: Apache-2.0
//! Whether a document's model-space bodies are its instances.
//!
//! The placement is trivial when the document has no occurrences, or when
//! every occurrence places a definition the document holds and the instances
//! of the document ([`super::instances::world_instances`]) are each of its
//! bodies once, at the identity: as in model space.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::products::Storage;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use super::PlacementClass;
use crate::tolerance::COMPARE_OCCURRENCE_LINEAR_DEVIATION;

/// The placement class of a document whose instances are `placed`, `None`
/// where they do not enumerate.
pub(super) fn class(ir: &CadIr, placed: Option<&BTreeMap<&str, Vec<Transform>>>) -> PlacementClass {
    if ir.model.occurrences.is_empty() || holds_each_prototype(ir) && placed_once(ir, placed) {
        PlacementClass::Trivial
    } else {
        PlacementClass::Occurrences
    }
}

/// Whether the document holds the definition that each occurrence places.
fn holds_each_prototype(ir: &CadIr) -> bool {
    let local: BTreeSet<&str> = ir
        .model
        .product_definitions
        .iter()
        .filter(|definition| !matches!(definition.storage, Storage::External(_)))
        .map(|definition| definition.id.as_str())
        .collect();
    let mut occurrences = ir.model.occurrences.iter();
    occurrences.all(|occurrence| local.contains(occurrence.prototype.as_str()))
}

fn placed_once(ir: &CadIr, placed: Option<&BTreeMap<&str, Vec<Transform>>>) -> bool {
    let linear = ir.tolerances.linear.get();
    placed.is_some_and(|placed| {
        ir.geometry.bodies.iter().all(|body| {
            matches!(
                placed.get(body.id.as_str()).map(Vec::as_slice),
                Some([placement]) if placement.agrees_with(
                    Transform::identity(),
                    linear,
                    COMPARE_OCCURRENCE_LINEAR_DEVIATION,
                )
            )
        })
    })
}

#[cfg(test)]
mod tests;
