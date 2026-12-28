// SPDX-License-Identifier: Apache-2.0
//! The timeline record that owns a `Derived Base Feature` scope.

use crate::records::identity::Located;
use cadmpeg_core::decode::u64_from_index;
use serde::{Deserialize, Serialize};

cadmpeg_core::named_optional_field!(deserialize_snapshot, DesignDerivedBaseSnapshot, "snapshot");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignDerivedBaseSource {
    pub parameter_body: Located<u64>,
    pub result_body: Located<u64>,
    pub owner_record: Located<u64>,
    pub source_body: Located<u64>,
    pub result_repeat_offset: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_snapshot"
    )]
    pub snapshot: Option<DesignDerivedBaseSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignDerivedBaseSnapshot {
    pub body_slot: i64,
}

impl DesignDerivedBaseSource {
    pub fn frame_holds(&self, start: u64, end: u64) -> bool {
        use crate::layout::derived_base_source_pair_prefix as prefix;
        use cadmpeg_core::decode::u64_from_index;
        [
            (self.parameter_body.offset, prefix::PARAMETER_BODY_RECORD),
            (self.result_body.offset, prefix::RESULT_BODY_RECORD),
            (self.owner_record.offset, prefix::OWNER_RECORD),
            (self.source_body.offset, prefix::SOURCE_RECORD),
            (self.result_repeat_offset, prefix::REPEAT_RECORD),
        ]
        .into_iter()
        .all(|(actual, relative)| start.checked_add(u64_from_index(relative)) == Some(actual))
            && start
                .checked_add(u64_from_index(prefix::LEN))
                .is_some_and(|prefix_end| prefix_end <= end)
            && self
                .snapshot
                .as_ref()
                .is_none_or(|snapshot| snapshot.body_slot >= 0)
    }
}

pub fn derived_base_owner(scope: &super::scope::DesignParameterScope) -> Option<u32> {
    scope
        .derived_base_owner
        .map(|owner| owner.record_index.value)
        .or_else(|| {
            let source = scope.derived_base_source.as_ref()?;
            let stated =
                scope.history_state_id().is_some() && scope.previous_history_state_id().is_some();
            (source.snapshot.is_some() || stated)
                .then(|| u32::try_from(source.owner_record.value).ok())
                .flatten()
        })
}

/// The owner that the scope states. A derive that is only assumed to own the
/// scope gives way to the item that creates the component of the scope.
pub fn named_owner(scope: &super::scope::DesignParameterScope) -> Option<u32> {
    if let Some(owner) = &scope.derived_base_owner {
        return Some(owner.record_index.value);
    }
    if let Some(run) = &scope.derived_base_run {
        return (!run.owner_assumed || scope.component_item.is_none()).then_some(run.owner.value);
    }
    let source = scope.derived_base_source.as_ref()?;
    u32::try_from(source.owner_record.value).ok()
}

/// Whether only the reference after its body run names the owner of the scope.
pub fn owner_is_assumed(scope: &super::scope::DesignParameterScope) -> bool {
    scope
        .derived_base_run
        .as_ref()
        .is_some_and(|run| run.owner_assumed)
        && named_owner(scope).is_some()
}

/// The scopes that a scope in the timeline `items` links.
pub fn linked_scopes<'a, S: std::hash::BuildHasher>(
    scopes: &'a [super::scope::DesignParameterScope],
    items: &std::collections::HashSet<(&str, u64), S>,
) -> std::collections::HashSet<(&'a str, u64)> {
    let stream_of = |scope: &'a super::scope::DesignParameterScope| {
        crate::ids::native_stream(&scope.id).unwrap_or(crate::ids::DEFAULT_STREAM)
    };
    scopes
        .iter()
        .filter(|scope| items.contains(&(stream_of(scope), u64::from(scope.record_index))))
        .flat_map(|scope| {
            let stream = stream_of(scope);
            scope
                .linked_scopes
                .iter()
                .map(move |linked| (stream, u64::from(*linked)))
        })
        .collect()
}

/// The saved result bodies of the scopes that name each owner and belong to no
/// other item of `timelines`. `None` where no result body of one of them is read.
pub fn owned_results<'a>(
    scopes: &'a [super::scope::DesignParameterScope],
    timelines: &[crate::records::entity_header::DesignFeatureTimeline],
) -> std::collections::HashMap<(&'a str, u32), Option<Vec<u64>>> {
    let items = timeline_items(timelines);
    let linked = linked_scopes(scopes, &items);
    let mut owned = std::collections::HashMap::<_, Option<Vec<u64>>>::new();
    for scope in scopes {
        let Some(key) = crate::ids::native_stream(&scope.id).zip(named_owner(scope)) else {
            continue;
        };
        let own = (key.0, u64::from(scope.record_index));
        if items.contains(&own) || linked.contains(&own) {
            continue;
        }
        let results = derived_base_results(scope);
        let held = owned.entry(key).or_insert_with(|| Some(Vec::new()));
        match held {
            Some(held) if !results.is_empty() => held.extend(results),
            _ => *held = None,
        }
    }
    owned
}

fn current_source_pair(scope: &super::scope::DesignParameterScope) -> bool {
    scope.derived_base_owner.is_none()
        && scope
            .derived_base_source
            .as_ref()
            .is_some_and(|source| source.snapshot.is_none())
}

pub fn partly_captured_owners<'a>(
    scopes: impl IntoIterator<Item = &'a super::scope::DesignParameterScope>,
) -> std::collections::HashSet<(&'a str, u32)> {
    let mut found = std::collections::HashMap::<_, [bool; 2]>::new();
    for scope in scopes.into_iter().filter(|scope| is_derived_base(scope)) {
        let Some(source) = scope.derived_base_source.as_ref() else {
            continue;
        };
        let Ok(owner) = u32::try_from(source.owner_record.value) else {
            continue;
        };
        let stream = crate::ids::native_stream(&scope.id).unwrap_or(crate::ids::DEFAULT_STREAM);
        found.entry((stream, owner)).or_default()[usize::from(source.snapshot.is_some())] = true;
    }
    found
        .into_iter()
        .filter(|(_, forms)| *forms == [true; 2])
        .map(|(owner, _)| owner)
        .collect()
}

/// A timeline owner confirmed by the repeated owner reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignDerivedBaseOwner {
    /// Owner record index, at the offset of its first reference.
    pub record_index: Located<u32>,
    /// Byte offset of the repeated reference.
    pub repeat_offset: u64,
    /// Saved result body named by the mirror-derived scope.
    #[serde(
        default,
        deserialize_with = "deserialize_result_body",
        skip_serializing_if = "Option::is_none"
    )]
    pub result_body: Option<Located<u32>>,
}

cadmpeg_core::named_optional_field!(deserialize_result_body, Located<u32>, "result_body");

impl DesignDerivedBaseOwner {
    pub fn frame_holds(&self, byte_offset: u64, paired_byte_offset: u64) -> bool {
        use crate::layout::{
            derived_base_mirror_companion as companion, derived_base_mirror_scope as mirror,
        };

        let Some(shift) = byte_offset
            .checked_add(u64_from_index(
                crate::layout::derived_base_owner_reference::RECORD_INDEX,
            ))
            .and_then(|first| self.record_index.offset.checked_sub(first))
        else {
            return false;
        };
        let in_run = shift == 0
            || (shift.is_multiple_of(u64_from_index(2 * BODY_REFERENCE_LEN))
                && self.record_index.offset < self.repeat_offset);
        let in_frame = in_run
            && paired_byte_offset.checked_sub(u64_from_index(REPEAT_FROM_END))
                == Some(self.repeat_offset);
        let in_companion = shift == 0
            && self.record_index.value != 0
            && byte_offset.checked_add(u64_from_index(mirror::PAIRED_HEADER))
                == Some(paired_byte_offset)
            && byte_offset.checked_add(u64_from_index(mirror::LEN + companion::OWNER_REFERENCE))
                == Some(self.repeat_offset);
        match self.result_body {
            Some(body) => {
                in_companion
                    && body.value != 0
                    && byte_offset.checked_add(u64_from_index(mirror::RESULT_BODY_REFERENCE + 1))
                        == Some(body.offset)
            }
            None => in_frame || in_companion,
        }
    }
}

/// The body run of a frame that names a component mirror or a derive record as
/// its owner, where neither the repeated owner nor the source pair of its scope
/// names the result body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignDerivedBaseRun {
    /// Record index of the timeline owner that follows the run.
    pub owner: Located<u32>,
    /// The saved result bodies, the second half of the run.
    pub results: Vec<Located<u32>>,
    /// The owner is a derive record, and the scope does not repeat it (DR-122).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub owner_assumed: bool,
}

const BODY_ELEMENT: u64 = 15;

const TYPED: u64 = 40;

impl DesignDerivedBaseRun {
    pub fn frame_holds(&self, byte_offset: u64, end: u64) -> bool {
        use crate::layout::derived_base_source_pair_prefix as prefix;

        let fill = |from: u64, to: u64, elements: u64| {
            elements
                .checked_mul(BODY_ELEMENT)
                .and_then(|plain| to.checked_sub(from)?.checked_sub(plain))
                .is_some_and(|rest| rest.is_multiple_of(TYPED) && rest / TYPED <= elements)
        };
        let Some(start) = byte_offset.checked_add(u64_from_index(prefix::PARAMETER_BODY_RECORD))
        else {
            return false;
        };
        let Some(run_end) = self.owner.offset.checked_sub(5) else {
            return false;
        };
        let Some(first) = self.results.first() else {
            return false;
        };
        let ends = self
            .results
            .iter()
            .skip(1)
            .map(|body| body.offset)
            .chain([run_end]);
        self.owner.value != 0
            && self.owner.offset < end
            && fill(start, first.offset, u64_from_index(self.results.len()))
            && self
                .results
                .iter()
                .zip(ends)
                .all(|(body, end)| body.value != 0 && fill(body.offset, end, 1))
    }
}

pub fn derived_base_results(scope: &super::scope::DesignParameterScope) -> Vec<u64> {
    if let Some(run) = &scope.derived_base_run {
        return run
            .results
            .iter()
            .map(|body| u64::from(body.value))
            .collect();
    }
    scope
        .derived_base_owner
        .and_then(|owner| owner.result_body)
        .map(|body| u64::from(body.value))
        .or_else(|| Some(scope.derived_base_source.as_ref()?.result_body.value))
        .into_iter()
        .collect()
}

pub const REPEAT_FROM_END: usize = 12;

pub const BODY_REFERENCE_LEN: usize =
    crate::layout::derived_base_mirror_scope::RESULT_BODY_REFERENCE
        - crate::layout::derived_base_mirror_scope::FIRST_BODY_REFERENCE;

pub const TYPE_GUID: &str = "B1E5B971-C007-48C9-8FF5-F4CCD91F87A4";

pub const CONTEXT_TYPE_GUID: &str = "428956BD-1956-4BAF-A4F8-D01D0C465FF1";

pub const FAMILY: &str = "Derived Base Feature";

pub fn is_derived_base(scope: &super::scope::DesignParameterScope) -> bool {
    is_derived_base_kind(scope.kind_name())
}

pub fn is_derived_base_kind(kind: &str) -> bool {
    matches!(kind, FAMILY | "DerivedBaseFeature")
}

pub fn derived_base_groups<'a>(
    scopes: impl IntoIterator<Item = &'a super::scope::DesignParameterScope>,
) -> std::collections::HashMap<(&'a str, u32), Vec<&'a super::scope::DesignParameterScope>> {
    let mut groups = std::collections::HashMap::<_, Vec<_>>::new();
    let mut ownerless = Vec::new();
    for scope in scopes.into_iter().filter(|scope| is_derived_base(scope)) {
        let stream = crate::ids::native_stream(&scope.id).unwrap_or(crate::ids::DEFAULT_STREAM);
        let Some(owner) = derived_base_owner(scope) else {
            ownerless.push((stream, scope));
            continue;
        };
        groups.entry((stream, owner)).or_default().push(scope);
    }
    for group in groups.values_mut().filter(|group| group.len() > 1) {
        group.retain(|scope| !current_source_pair(scope));
    }
    groups.retain(|&(stream, _), group| {
        group.sort_by_key(|scope| scope.record_index);
        let chained = group.windows(2).all(|pair| {
            pair[0].history_state_id().is_some()
                && pair[1].previous_history_state_id() == pair[0].history_state_id()
        });
        let (Some(first), Some(last)) = (group.first(), group.last()) else {
            return false;
        };
        let adjoined = ownerless.iter().any(|&(other_stream, other)| {
            other_stream == stream
                && ((other.previous_history_state_id().is_some()
                    && other.previous_history_state_id() == last.history_state_id())
                    || (other.history_state_id().is_some()
                        && other.history_state_id() == first.previous_history_state_id()))
        });
        chained && !adjoined
    });
    groups
}

pub fn derived_base_group<'a>(
    scope: &super::scope::DesignParameterScope,
    scopes: &'a [super::scope::DesignParameterScope],
) -> Option<Vec<&'a super::scope::DesignParameterScope>> {
    let owner = derived_base_owner(scope)?;
    let stream = crate::ids::native_stream(&scope.id).unwrap_or(crate::ids::DEFAULT_STREAM);
    derived_base_groups(scopes).remove(&(stream, owner))
}

pub fn take_owner_positions<'a, S1: ::std::hash::BuildHasher, S2: ::std::hash::BuildHasher>(
    stream: &'a str,
    scopes: &[&'a super::scope::DesignParameterScope],
    item_ordinals: &std::collections::HashMap<u64, u64, S1>,
    ordinals: &mut std::collections::HashMap<(&'a str, u32), u64, S2>,
) {
    let claimed = ordinals
        .values()
        .copied()
        .collect::<std::collections::HashSet<_>>();
    for ((_, owner), group) in derived_base_groups(scopes.iter().copied()) {
        let (Some(ordinal), Some(first)) =
            (item_ordinals.get(&u64::from(owner)).copied(), group.first())
        else {
            continue;
        };
        if scopes.iter().any(|scope| scope.record_index == owner)
            || (group.len() != 1
                && group
                    .iter()
                    .any(|scope| scope.derived_base_source.is_some()))
            || claimed.contains(&ordinal)
            || group
                .iter()
                .any(|scope| ordinals.contains_key(&(stream, scope.record_index)))
        {
            continue;
        }
        // discarded-value: no scope of the group holds an ordinal yet.
        let _ = ordinals.insert((stream, first.record_index), ordinal);
    }
}

pub fn projected_derived_base_group<
    'a,
    S1: ::std::hash::BuildHasher,
    S2: ::std::hash::BuildHasher,
>(
    scope: &super::scope::DesignParameterScope,
    scopes: &'a [super::scope::DesignParameterScope],
    ordinals: &std::collections::HashMap<(&str, u32), u64, S1>,
    timeline_items: &std::collections::HashSet<(&str, u64), S2>,
) -> Option<Vec<&'a super::scope::DesignParameterScope>> {
    let group = derived_base_group(scope, scopes)?;
    let stream = crate::ids::native_stream(&scope.id).unwrap_or(crate::ids::DEFAULT_STREAM);
    let (first, rest) = group.split_first()?;
    let owner = derived_base_owner(scope)?;
    (first.record_index == scope.record_index
        && timeline_items.contains(&(stream, u64::from(owner)))
        && ordinals.contains_key(&(stream, scope.record_index))
        && !timeline_items.contains(&(stream, u64::from(scope.record_index)))
        && rest
            .iter()
            .all(|member| !ordinals.contains_key(&(stream, member.record_index))))
    .then_some(group)
}

pub fn timeline_items(
    timelines: &[crate::records::entity_header::DesignFeatureTimeline],
) -> std::collections::HashSet<(&str, u64)> {
    timelines
        .iter()
        .flat_map(|timeline| {
            let stream =
                crate::ids::native_stream(timeline.id()).unwrap_or(crate::ids::DEFAULT_STREAM);
            timeline
                .frame()
                .items()
                .iter()
                .map(move |item| (stream, item.value))
        })
        .collect()
}

pub fn derived_base_result_scopes<'a>(
    scopes: &'a [super::scope::DesignParameterScope],
    timelines: &[crate::records::entity_header::DesignFeatureTimeline],
) -> std::collections::HashMap<(&'a str, u32), &'a super::scope::DesignParameterScope> {
    let items = timeline_items(timelines);
    derived_base_groups(scopes)
        .into_iter()
        .filter(|((stream, owner), group)| {
            items.contains(&(*stream, u64::from(*owner)))
                && !group
                    .iter()
                    .any(|scope| items.contains(&(*stream, u64::from(scope.record_index))))
        })
        .filter_map(|((stream, _), group)| match group.as_slice() {
            [first, .., last] => Some(((stream, first.record_index), *last)),
            _ => None,
        })
        .collect()
}

pub fn derived_base_output_order<S: std::hash::BuildHasher>(
    group: &[&super::scope::DesignParameterScope],
    history_index: usize,
    state_outputs: &std::collections::HashMap<(usize, i64), Option<Vec<i64>>, S>,
    outputs: Vec<i64>,
) -> Vec<i64> {
    let known: std::collections::HashSet<i64> = outputs.iter().copied().collect();
    let mut placed = std::collections::HashSet::new();
    let mut ordered = Vec::new();
    for scope in group {
        let Some(Some(slots)) = scope
            .history_state_id()
            .and_then(|state| state_outputs.get(&(history_index, state)))
        else {
            continue;
        };
        for slot in slots {
            if known.contains(slot) && placed.insert(*slot) {
                ordered.push(*slot);
            }
        }
    }
    for slot in outputs {
        if placed.insert(slot) {
            ordered.push(slot);
        }
    }
    ordered
}

#[cfg(test)]
mod tests;
