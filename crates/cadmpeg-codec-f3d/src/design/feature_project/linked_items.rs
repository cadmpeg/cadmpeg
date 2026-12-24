// SPDX-License-Identifier: Apache-2.0
//! The linked scopes of a timeline item that repeat its operation in other
//! components (f3d.md, Linked-scope table).

use std::collections::HashMap;

use crate::design::{design_feature_family, DesignFeatureFamily};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

/// The records of the scopes that the document links to `item` and that are
/// features of their own, in stored order: each scope of the kind of the item
/// that changes a body, and where the item stores no history state, each scope
/// of the kind of the item.
pub(super) fn followers(
    item: &DesignParameterScope,
    scopes_by_record: &HashMap<u32, &DesignParameterScope>,
) -> Vec<u32> {
    if places_linked_scopes_itself(&item.kind()) {
        return Vec::new();
    }
    let without_result = item.history_state_id().is_none() && edits_bodies(&item.kind());
    item.linked_scopes
        .iter()
        .filter(|record| **record != item.record_index)
        .filter_map(|record| scopes_by_record.get(record))
        .filter(|scope| scope.kind() == item.kind())
        .filter(|scope| without_result || changes_history(scope))
        .map(|scope| scope.record_index)
        .collect()
}

/// Whether the reader of `kind` places the linked scopes of its item.
fn places_linked_scopes_itself(kind: &DesignFeatureKind) -> bool {
    matches!(
        kind,
        DesignFeatureKind::ReverseNormal
            | DesignFeatureKind::BaseFeature
            | DesignFeatureKind::DerivedInstance
            | DesignFeatureKind::CopyPasteBodies
            | DesignFeatureKind::CopyPaste
            | DesignFeatureKind::ComponentInsert
    )
}

fn edits_bodies(kind: &DesignFeatureKind) -> bool {
    design_feature_family(kind).is_some_and(|family| {
        !matches!(
            family,
            DesignFeatureFamily::Sketch | DesignFeatureFamily::Assemble
        )
    })
}

fn changes_history(scope: &DesignParameterScope) -> bool {
    scope
        .history_state_id()
        .is_some_and(|state| scope.previous_history_state_id() != Some(state))
}
