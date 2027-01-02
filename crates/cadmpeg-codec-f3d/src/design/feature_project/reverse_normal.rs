// SPDX-License-Identifier: Apache-2.0

use super::native_stream;
use cadmpeg_f3d_native::records::entity_header::SegmentType;
use cadmpeg_f3d_native::records::feature::derived_base::OrderRecords;
use cadmpeg_f3d_native::records::feature::path_features::pipe::BODY_GUID;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;

const WHOLE_BODY_VERSION: u32 = 1;

pub(crate) fn unverified_bodies(
    scope: &DesignParameterScope,
    group: &DesignConstructionOperandGroup,
    design_types: &[SegmentType],
) -> Vec<u32> {
    filter_records(scope, group_members(group), design_types, |whole_body| {
        whole_body != Some(true)
    })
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
    filter_records(scope, members, design_types, |whole_body| {
        whole_body == Some(false)
    })
}

fn group_members(group: &DesignConstructionOperandGroup) -> impl Iterator<Item = u32> + '_ {
    group.members().iter().map(|member| member.value)
}

fn filter_records(
    scope: &DesignParameterScope,
    members: impl IntoIterator<Item = u32>,
    design_types: &[SegmentType],
    keep: impl Fn(Option<bool>) -> bool,
) -> Vec<u32> {
    let types = native_stream(&scope.id)
        .and_then(cadmpeg_f3d_native::ids::stream_entry_name)
        .map(|entry| crate::design::decode::meta::stream_types_by_entity(design_types, &entry))
        .unwrap_or_default();
    members
        .into_iter()
        .filter(|member| {
            let whole_body = types
                .contains_key(u64::from(*member))
                .then(|| types.version_of(*member, BODY_GUID) == Some(WHOLE_BODY_VERSION));
            keep(whole_body)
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

/// The timeline links that exactly one of `items` has.
pub(super) fn unique_timeline_links<'a>(
    scopes_by_record: &std::collections::HashMap<u32, &'a DesignParameterScope>,
    items: &[u64],
) -> std::collections::HashSet<&'a str> {
    cadmpeg_core::decode::unique_keys(items.iter().filter_map(|item| {
        let record = u32::try_from(*item).ok()?;
        timeline_link(scopes_by_record.get(&record)?)
    }))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnplacedLinkedScope {
    pub(crate) scope_id: String,
    pub(crate) link: String,
    pub(crate) shared: bool,
}

pub(crate) fn unplaced_linked_scopes<'a>(
    scopes: &'a [DesignParameterScope],
    records: OrderRecords<'_>,
) -> Vec<UnplacedLinkedScope> {
    let order = crate::design::features::ordinals(scopes, records);
    let ordinals = &order.positions;
    let unread = |stream: &str| {
        order
            .unread_streams
            .iter()
            .any(|(candidate, _)| *candidate == stream)
    };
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
        .filter(|scope| !unread(stream_of(scope)))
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

#[cfg(test)]
mod tests {
    use crate::test_support::reverse_normal::{linked, timeline};

    const LINK: &str = "11111111-2222-3333-4444-555555555555";

    #[test]
    fn a_stream_without_an_authored_order_keeps_the_unplaced_links_of_the_others() {
        let mut unordered = linked(60, None);
        unordered.id = "f3d:Other/BulkStream.dat:design-parameter-scope#60".into();
        let mut duplicate = unordered.clone();
        duplicate.id = "f3d:Other/BulkStream.dat:design-parameter-scope#61".into();
        let scopes = vec![
            linked(40, Some(LINK)),
            linked(41, Some(LINK)),
            linked(42, Some(LINK)),
            unordered,
            duplicate,
        ];

        let unplaced = super::unplaced_linked_scopes(
            &scopes,
            crate::design::test_support::order_of(&[timeline(&[40, 41])]),
        );

        assert_eq!(
            unplaced,
            [super::UnplacedLinkedScope {
                scope_id: scopes[2].id.clone(),
                link: LINK.to_owned(),
                shared: true,
            }]
        );
    }
}
