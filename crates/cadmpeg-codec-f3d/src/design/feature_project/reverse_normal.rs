// SPDX-License-Identifier: Apache-2.0

use super::native_stream;
use crate::records::entity_header::{DesignFeatureTimeline, SegmentType};
use crate::records::feature::path_features::pipe::BODY_GUID;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::topology::construction::DesignConstructionOperandGroup;

const WHOLE_BODY_VERSION: u32 = 1;

/// The members of `group` that the type table does not register as whole-body
/// records.
pub(crate) fn unverified_bodies(
    scope: &DesignParameterScope,
    group: &DesignConstructionOperandGroup,
    design_types: &[SegmentType],
) -> Vec<u32> {
    record_types(scope, group_members(group), design_types)
        .into_iter()
        .filter(|(_, whole_body)| *whole_body != Some(true))
        .map(|(member, _)| member)
        .collect()
}

/// The members of `group` that the type table registers under a type or a
/// version other than those of the whole-body record.
pub(crate) fn foreign_bodies(
    scope: &DesignParameterScope,
    group: &DesignConstructionOperandGroup,
    design_types: &[SegmentType],
) -> Vec<u32> {
    foreign_records(scope, group_members(group), design_types)
}

/// The records of `members` that the type table registers under a type or a
/// version other than those of the whole-body record.
pub(crate) fn foreign_records(
    scope: &DesignParameterScope,
    members: impl IntoIterator<Item = u32>,
    design_types: &[SegmentType],
) -> Vec<u32> {
    record_types(scope, members, design_types)
        .into_iter()
        .filter(|(_, whole_body)| *whole_body == Some(false))
        .map(|(member, _)| member)
        .collect()
}

fn group_members(group: &DesignConstructionOperandGroup) -> impl Iterator<Item = u32> + '_ {
    group.members().iter().map(|member| member.value)
}

/// Each record of `members` with whether the type table registers it as a
/// whole-body record, or `None` where the table does not register it.
fn record_types(
    scope: &DesignParameterScope,
    members: impl IntoIterator<Item = u32>,
    design_types: &[SegmentType],
) -> Vec<(u32, Option<bool>)> {
    let types = native_stream(&scope.id)
        .and_then(|stream| stream.strip_prefix("f3d:"))
        .and_then(crate::ids::decode_identity_key_component)
        .map(|entry| crate::design::decode::meta::stream_types_by_entity(design_types, &entry))
        .unwrap_or_default();
    members
        .into_iter()
        .map(|member| {
            let whole_body = types.get(&u64::from(member)).map(|(guid, version)| {
                guid.eq_ignore_ascii_case(BODY_GUID) && *version == WHOLE_BODY_VERSION
            });
            (member, whole_body)
        })
        .collect()
}

/// The link GUID that a scope shares with the other scopes of one linked
/// timeline item.
pub(super) fn timeline_link(scope: &DesignParameterScope) -> Option<&str> {
    scope
        .reverse_normal_operation()?
        .link
        .as_ref()
        .map(|link| link.value.as_str())
}

/// The linked scopes that are not timeline items, by link GUID, in record
/// order.
pub(super) fn linked_scopes_outside<'a>(
    scopes: &[&'a DesignParameterScope],
    items: &[u64],
) -> std::collections::HashMap<&'a str, Vec<u64>> {
    let items = items
        .iter()
        .copied()
        .collect::<std::collections::HashSet<_>>();
    let mut linked = std::collections::HashMap::<&str, Vec<u64>>::new();
    for scope in scopes {
        let record = u64::from(scope.record_index);
        if let Some(link) = timeline_link(scope).filter(|_| !items.contains(&record)) {
            linked.entry(link).or_default().push(record);
        }
    }
    for records in linked.values_mut() {
        records.sort_unstable();
    }
    linked
}

/// The link GUIDs that more than one timeline item carries. Such a GUID
/// names no single item, so its other linked scopes take no position.
pub(super) fn shared_timeline_links<'a>(
    scopes_by_record: &std::collections::HashMap<u32, &'a DesignParameterScope>,
    items: &[u64],
) -> std::collections::HashSet<&'a str> {
    let mut seen = std::collections::HashSet::new();
    let mut shared = std::collections::HashSet::new();
    for item in items {
        let Some(link) = u32::try_from(*item)
            .ok()
            .and_then(|record| scopes_by_record.get(&record))
            .and_then(|scope| timeline_link(scope))
        else {
            continue;
        };
        if !seen.insert(link) {
            shared.insert(link);
        }
    }
    shared
}

/// A linked Reverse Normal scope that takes no timeline position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnplacedLinkedScope {
    pub(crate) scope_id: String,
    pub(crate) link: String,
    /// Another scope with the same link takes a position, so several timeline
    /// items carry the link.
    pub(crate) shared: bool,
}

/// The linked Reverse Normal scopes without an authored ordinal, in scope
/// order.
pub(crate) fn unplaced_linked_scopes<'a>(
    scopes: &'a [DesignParameterScope],
    ordinals: &std::collections::HashMap<(&'a str, u32), u64>,
) -> Vec<UnplacedLinkedScope> {
    let stream_of = |scope: &'a DesignParameterScope| {
        native_stream(&scope.id).unwrap_or(crate::ids::DEFAULT_STREAM)
    };
    let placed_links = scopes
        .iter()
        .filter(|scope| ordinals.contains_key(&(stream_of(scope), scope.record_index)))
        .filter_map(|scope| Some((stream_of(scope), timeline_link(scope)?)))
        .collect::<std::collections::HashSet<_>>();
    scopes
        .iter()
        .filter(|scope| !ordinals.contains_key(&(stream_of(scope), scope.record_index)))
        .filter_map(|scope| {
            let link = timeline_link(scope)?;
            Some(UnplacedLinkedScope {
                scope_id: scope.id.clone(),
                link: link.to_owned(),
                shared: placed_links.contains(&(stream_of(scope), link)),
            })
        })
        .collect()
}

/// A placed linked Reverse Normal scope that the timeline does not name and
/// that shares its timeline item with another such scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecordOrderedLinkedScope {
    pub(crate) scope_id: String,
    pub(crate) link: String,
}

/// The linked scopes that take their timeline position by record order, in
/// scope order: the placed linked scopes that are not timeline items, where
/// a timeline item carries their link and two or more of them share it.
pub(crate) fn record_ordered_linked_scopes<'a>(
    scopes: &'a [DesignParameterScope],
    timelines: &[DesignFeatureTimeline],
    ordinals: &std::collections::HashMap<(&'a str, u32), u64>,
) -> Vec<RecordOrderedLinkedScope> {
    let stream_of = |id: &'a str| native_stream(id).unwrap_or(crate::ids::DEFAULT_STREAM);
    let items = timelines
        .iter()
        .flat_map(|timeline| {
            let stream = native_stream(timeline.id()).unwrap_or(crate::ids::DEFAULT_STREAM);
            timeline
                .frame()
                .items()
                .iter()
                .map(move |item| (stream, item.value))
        })
        .collect::<std::collections::HashSet<_>>();
    let is_item = |scope: &'a DesignParameterScope| {
        items.contains(&(stream_of(&scope.id), u64::from(scope.record_index)))
    };
    let item_links = scopes
        .iter()
        .filter(|scope| is_item(scope))
        .filter_map(|scope| Some((stream_of(&scope.id), timeline_link(scope)?)))
        .collect::<std::collections::HashSet<_>>();
    let follower = |scope: &'a DesignParameterScope| {
        let key = (stream_of(&scope.id), timeline_link(scope)?);
        (ordinals.contains_key(&(key.0, scope.record_index))
            && !is_item(scope)
            && item_links.contains(&key))
        .then_some(key)
    };
    let mut followers = std::collections::HashMap::<_, usize>::new();
    for key in scopes.iter().filter_map(follower) {
        *followers.entry(key).or_default() += 1;
    }
    scopes
        .iter()
        .filter_map(|scope| {
            let key = follower(scope)?;
            (followers.get(&key).copied().unwrap_or_default() > 1).then(|| {
                RecordOrderedLinkedScope {
                    scope_id: scope.id.clone(),
                    link: key.1.to_owned(),
                }
            })
        })
        .collect()
}
