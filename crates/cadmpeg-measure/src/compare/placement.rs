// SPDX-License-Identifier: Apache-2.0
//! Whether a document's model-space bodies are its instances.
//!
//! The placement is trivial when the document has no occurrences, or when
//! every occurrence places a definition the document holds at a transform
//! that is the identity, every product definition that lists bodies, other
//! than a root definition, is the prototype of exactly one occurrence, and no
//! body is listed by two definitions. Then each body is placed once, as in
//! model space.

use std::collections::BTreeSet;

use cadmpeg_ir::products::Storage;
use cadmpeg_ir::CadIr;

use super::PlacementClass;
use crate::tolerance::COMPARE_OCCURRENCE_LINEAR_DEVIATION;

/// The placement class of a document.
pub(super) fn class(ir: &CadIr) -> PlacementClass {
    if trivial(ir) {
        PlacementClass::Trivial
    } else {
        PlacementClass::Occurrences
    }
}

fn trivial(ir: &CadIr) -> bool {
    let model = &ir.model;
    if model.occurrences.is_empty() {
        return true;
    }
    let linear = ir.tolerances.linear.get();
    let mut counts: crate::FastMap<&str, usize> = model
        .product_definitions
        .iter()
        .filter(|d| !matches!(d.storage, Storage::External(_)))
        .map(|d| (d.id.as_str(), 0))
        .collect();
    for occurrence in &model.occurrences {
        if let Some(count) = counts.get_mut(occurrence.prototype.as_str()) {
            *count += 1;
        } else {
            return false;
        }
        let transform = occurrence.transform.unwrap_or_default();
        for (row, coefficients) in transform.affine_rows().iter().enumerate() {
            for (column, coefficient) in coefficients.iter().take(3).enumerate() {
                let identity = if row == column { 1.0 } else { 0.0 };
                if (coefficient - identity).abs() > COMPARE_OCCURRENCE_LINEAR_DEVIATION {
                    return false;
                }
            }
            if coefficients[3].abs() > linear {
                return false;
            }
        }
    }
    let mut listed = BTreeSet::new();
    for definition in &model.product_definitions {
        if definition.bodies.is_empty() {
            continue;
        }
        let instances = counts
            .get(definition.id.as_str())
            .copied()
            .unwrap_or_default();
        if instances != usize::from(!definition.is_root()) {
            return false;
        }
        for body in &definition.bodies {
            if !listed.insert(body.as_str()) {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests;
