// SPDX-License-Identifier: Apache-2.0
//! The linked scopes of a timeline item that repeat its operation in other
//! components (f3d.md, Linked-scope table).

use std::collections::{BTreeMap, HashMap, HashSet};

use super::scope_order::ScopeOrder;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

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

/// The linked scope that states the operation of `item` in place of the scope
/// of `item`: the item stores no state, and this scope of its kind is the one
/// linked scope that stores one.
pub(super) fn operation(
    item: &DesignParameterScope,
    scopes_by_record: &HashMap<u32, &DesignParameterScope>,
) -> Option<u32> {
    let kind = item.kind();
    if item.tail_flags.is_none()
        || item.history_state_id().is_some()
        || item.previous_history_state_id().is_some()
        || !edits_bodies(&kind)
        || places_linked_scopes_itself(&kind)
    {
        return None;
    }
    let linked = item
        .linked_scopes
        .iter()
        .filter(|record| **record != item.record_index)
        .map(|record| scopes_by_record.get(record).copied())
        .collect::<Option<Vec<_>>>()?;
    let mut stored = linked
        .into_iter()
        .filter(|scope| scope.history_state_id().is_some());
    let scope = stored.next().filter(|_| stored.next().is_none())?;
    let changes_state = scope.previous_history_state_id() != scope.history_state_id();
    let has_result = scope.tail_flags.is_none_or(|flags| !flags.no_result);
    (scope.kind() == kind && changes_state && has_result).then_some(scope.record_index)
}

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

pub(crate) fn release_parts<'a, 'h>(
    order: &mut ScopeOrder<'a>,
    scopes: &'a [DesignParameterScope],
    history_of: impl Fn(&str) -> Option<&'h str>,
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
        if let (Some(history), Some(position)) = (history_of(&scope.id), order.positions.get(&key))
        {
            changes
                .entry((stream, item, history))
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
