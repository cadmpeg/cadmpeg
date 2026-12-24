// SPDX-License-Identifier: Apache-2.0
//! The linked scopes of a timeline item that repeat its operation in other
//! components (f3d.md, Linked-scope table).

use std::collections::{BTreeMap, HashMap, HashSet};

use super::scope_order::ScopeOrder;
use crate::ids::native_stream;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

/// The records of the scopes that the document links to `item` and that are
/// features of their own, in stored order: each scope of the kind of the item
/// that changes a history state, and where neither the item nor a scope that it
/// links stores a history state, each scope of the kind of the item. The state
/// of a linked scope is that of an item without one, and the other linked
/// scopes are parts of the item then.
pub(super) fn followers(
    item: &DesignParameterScope,
    scopes_by_record: &HashMap<u32, &DesignParameterScope>,
) -> Vec<u32> {
    if places_linked_scopes_itself(&item.kind()) {
        return Vec::new();
    }
    let linked = item
        .linked_scopes
        .iter()
        .filter(|record| **record != item.record_index)
        .filter_map(|record| scopes_by_record.get(record).copied())
        .collect::<Vec<_>>();
    let stateless = linked
        .iter()
        .all(|scope| scope.history_state_id().is_none());
    let follows = |scope: &DesignParameterScope| match item.history_state_id() {
        Some(_) => scope
            .history_state_id()
            .is_some_and(|state| scope.previous_history_state_id() != Some(state)),
        None => stateless && edits_bodies(&item.kind()),
    };
    linked
        .into_iter()
        .filter(|scope| scope.kind() == item.kind() && follows(scope))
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
    !matches!(
        kind,
        DesignFeatureKind::Sketch
            | DesignFeatureKind::Assemble
            | DesignFeatureKind::AsBuilt
            | DesignFeatureKind::MotionLink
            | DesignFeatureKind::GeometricRelationship
            | DesignFeatureKind::JointOrigin
            | DesignFeatureKind::CoordinateSystem
            | DesignFeatureKind::WorkPlane
            | DesignFeatureKind::WorkAxis
            | DesignFeatureKind::WorkPoint
            | DesignFeatureKind::Canvas
            | DesignFeatureKind::Decal
            | DesignFeatureKind::Native(_)
    )
}

/// Take the linked scopes out of `order` that change one history with another
/// scope of their item where the preceding states do not follow the order. They
/// are parts of the item then. `histories` holds the ASM history of each scope
/// that binds one, by scope id.
pub(crate) fn release_parts<'a>(
    order: &mut ScopeOrder<'a>,
    scopes: &'a [DesignParameterScope],
    histories: &HashMap<String, String>,
) {
    if order.leaders.is_empty() {
        return;
    }
    let items = order
        .leaders
        .iter()
        .map(|((stream, _), item)| (*stream, *item))
        .collect::<HashSet<_>>();
    let mut changes = BTreeMap::<_, Vec<_>>::new();
    for scope in scopes {
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let key = (stream, scope.record_index);
        let item = match order.leaders.get(&key) {
            Some(item) => *item,
            None if items.contains(&key) => scope.record_index,
            None => continue,
        };
        if let (Some(history), Some(position)) =
            (histories.get(&scope.id), order.positions.get(&key))
        {
            changes
                .entry((stream, item, history.as_str()))
                .or_default()
                .push((*position, key, scope));
        }
    }
    for members in changes.values_mut() {
        members.sort_unstable_by_key(|(position, ..)| *position);
        let follows = members.windows(2).all(|pair| {
            let state = pair[0].2.history_state_id();
            state.is_some() && state <= pair[1].2.previous_history_state_id()
        });
        if follows {
            continue;
        }
        for (_, key, _) in &*members {
            if order.leaders.remove(key).is_some() {
                // discarded-value: a linked scope with an item has a position.
                let _ = order.positions.remove(key);
            }
        }
    }
}
