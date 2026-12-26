// SPDX-License-Identifier: Apache-2.0

use super::native_stream;
use cadmpeg_f3d_native::records::entity_header::SegmentType;
use cadmpeg_f3d_native::records::feature::path_features::pipe::BODY_GUID;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;

const WHOLE_BODY_VERSION: u32 = 1;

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

pub(crate) fn foreign_bodies(
    scope: &DesignParameterScope,
    group: &DesignConstructionOperandGroup,
    design_types: &[SegmentType],
) -> Vec<u32> {
    foreign_records(scope, group_members(group), design_types)
}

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

fn record_types(
    scope: &DesignParameterScope,
    members: impl IntoIterator<Item = u32>,
    design_types: &[SegmentType],
) -> Vec<(u32, Option<bool>)> {
    let types = native_stream(&scope.id)
        .and_then(|stream| stream.strip_prefix("f3d:"))
        .and_then(cadmpeg_f3d_native::ids::decode_identity_key_component)
        .map(|entry| crate::design::decode::meta::stream_types_by_entity(design_types, &entry))
        .unwrap_or_default();
    members
        .into_iter()
        .map(|member| {
            let whole_body = types.get(u64::from(member)).map(|(guid, version)| {
                guid.eq_ignore_ascii_case(BODY_GUID) && version == WHOLE_BODY_VERSION
            });
            (member, whole_body)
        })
        .collect()
}

pub(super) fn timeline_link(scope: &DesignParameterScope) -> Option<&str> {
    scope
        .reverse_normal_operation()?
        .link
        .as_ref()
        .map(|link| link.value.as_str())
}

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnplacedLinkedScope {
    pub(crate) scope_id: String,
    pub(crate) link: String,
    pub(crate) shared: bool,
}

pub(crate) fn unplaced_linked_scopes<'a>(
    scopes: &'a [DesignParameterScope],
    ordinals: &std::collections::HashMap<(&'a str, u32), u64>,
) -> Vec<UnplacedLinkedScope> {
    let stream_of = |scope: &'a DesignParameterScope| {
        native_stream(&scope.id).unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM)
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
