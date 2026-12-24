// SPDX-License-Identifier: Apache-2.0
//! The timeline record that owns a `Derived Base Feature` scope.

use crate::records::identity::Located;
use cadmpeg_core::decode::u64_from_index;
use serde::{Deserialize, Serialize};

cadmpeg_core::named_optional_field!(deserialize_snapshot, DesignDerivedBaseSnapshot, "snapshot");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignDerivedBaseSource {
    pub(crate) parameter_body: Located<u64>,
    pub(crate) result_body: Located<u64>,
    pub(crate) owner_record: Located<u64>,
    pub(crate) source_body: Located<u64>,
    pub(crate) result_repeat_offset: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_snapshot"
    )]
    pub(crate) snapshot: Option<DesignDerivedBaseSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignDerivedBaseSnapshot {
    pub(crate) body_slot: i64,
}

impl DesignDerivedBaseSource {
    pub(crate) fn frame_holds(&self, start: u64, end: u64) -> bool {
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

rewrite_native_record!(DesignDerivedBaseSource, []; {parameter_body, result_body, owner_record, source_body, result_repeat_offset, snapshot});
rewrite_native_record!(DesignDerivedBaseSnapshot, []; {body_slot});

/// The record of the timeline object that owns the derived base `scope`. A
/// source-pair scope names it where a history captures its result body, or
/// where the scope stores the states after and before it.
pub(crate) fn derived_base_owner(scope: &super::scope::DesignParameterScope) -> Option<u32> {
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

/// The record that the frame of `scope` names as its owner, also where the
/// scope stores no history state.
pub(crate) fn named_owner(scope: &super::scope::DesignParameterScope) -> Option<u32> {
    if let Some(owner) = &scope.derived_base_owner {
        return Some(owner.record_index.value);
    }
    if let Some(run) = &scope.derived_base_run {
        return Some(run.owner.value);
    }
    let source = scope.derived_base_source.as_ref()?;
    u32::try_from(source.owner_record.value).ok()
}

/// Whether `scope` names its owner only in its source pair, and no history
/// captures its result body.
fn current_source_pair(scope: &super::scope::DesignParameterScope) -> bool {
    scope.derived_base_owner.is_none()
        && scope
            .derived_base_source
            .as_ref()
            .is_some_and(|source| source.snapshot.is_none())
}

/// The owners, by stream and record index, of a source-pair scope that has a
/// captured result body and of another source-pair scope that has none.
pub(crate) fn partly_captured_owners<'a>(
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
pub(crate) struct DesignDerivedBaseOwner {
    /// Owner record index, at the offset of its first reference.
    pub(crate) record_index: Located<u32>,
    /// Byte offset of the repeated reference.
    pub(crate) repeat_offset: u64,
    /// Saved result body named by the mirror-derived scope.
    #[serde(
        default,
        deserialize_with = "deserialize_result_body",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) result_body: Option<Located<u32>>,
}

cadmpeg_core::named_optional_field!(deserialize_result_body, Located<u32>, "result_body");

impl DesignDerivedBaseOwner {
    /// Whether the references are at the positions of an admitted owner form.
    pub(crate) fn frame_holds(&self, byte_offset: u64, paired_byte_offset: u64) -> bool {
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

/// The body run of a mirror-derived frame, where neither the owner nor the
/// source pair of its scope names the result body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignDerivedBaseRun {
    /// Record index of the timeline owner that follows the run.
    pub(crate) owner: Located<u32>,
    /// The saved result bodies, the second half of the run.
    pub(crate) results: Vec<Located<u32>>,
}

/// The size of a body element with a plain local reference: the reference and
/// four zero bytes.
const BODY_ELEMENT: u64 = 15;

/// How much longer a typed local reference is than a plain one.
const TYPED: u64 = 40;

impl DesignDerivedBaseRun {
    /// Whether the references are at the positions of a run of plain and typed
    /// elements in the frame at `byte_offset`, before `end`.
    pub(crate) fn frame_holds(&self, byte_offset: u64, end: u64) -> bool {
        use crate::layout::derived_base_source_pair_prefix as prefix;

        // Whether `elements` plain or typed elements fill `from..to`.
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
        // The byte one and a zero u32 stand between the run and the owner.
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

rewrite_native_record!(DesignDerivedBaseRun, []; {owner, results});

/// The saved result bodies that the frame of the derived base `scope` names.
pub(crate) fn derived_base_results(scope: &super::scope::DesignParameterScope) -> Vec<u64> {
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

/// Distance from the end of a derived base frame to the repeated owner
/// reference.
pub(crate) const REPEAT_FROM_END: usize = 12;

/// The length of one body reference of a derived base frame.
pub(crate) const BODY_REFERENCE_LEN: usize =
    crate::layout::derived_base_mirror_scope::RESULT_BODY_REFERENCE
        - crate::layout::derived_base_mirror_scope::FIRST_BODY_REFERENCE;

/// The type GUID of a `Derived Base Feature` scope.
pub(crate) const TYPE_GUID: &str = "B1E5B971-C007-48C9-8FF5-F4CCD91F87A4";

/// The type GUID of the context of a derive.
pub(crate) const CONTEXT_TYPE_GUID: &str = "428956BD-1956-4BAF-A4F8-D01D0C465FF1";

/// The family a `Derived Base Feature` scope takes from its type GUID.
pub(crate) const FAMILY: &str = "Derived Base Feature";

/// Whether `scope` is a `Derived Base Feature` scope.
pub(crate) fn is_derived_base(scope: &super::scope::DesignParameterScope) -> bool {
    is_derived_base_kind(scope.kind_name())
}

/// Whether `kind` is a kind spelling of a `Derived Base Feature` scope.
pub(crate) fn is_derived_base_kind(kind: &str) -> bool {
    matches!(kind, FAMILY | "DerivedBaseFeature")
}

rewrite_native_record!(DesignDerivedBaseOwner, []; {record_index, repeat_offset, result_body});

/// The derived base scopes among `scopes` that name one owner, keyed by
/// stream and owner record index, in record-index order. A group holds only
/// when each scope after the first takes the history state of the scope
/// before it as its previous history state, and no derived base scope that
/// names no owner continues the group or precedes it. Of an owner of several
/// scopes, a source-pair scope with no captured result body is in no group.
pub(crate) fn derived_base_groups<'a>(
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

/// The holding derived base group among `scopes` that contains `scope`.
pub(crate) fn derived_base_group<'a>(
    scope: &super::scope::DesignParameterScope,
    scopes: &'a [super::scope::DesignParameterScope],
) -> Option<Vec<&'a super::scope::DesignParameterScope>> {
    let owner = derived_base_owner(scope)?;
    let stream = crate::ids::native_stream(&scope.id).unwrap_or(crate::ids::DEFAULT_STREAM);
    derived_base_groups(scopes).remove(&(stream, owner))
}

/// Gives the first scope of each derived base group of one stream the
/// timeline position of the group's owner in `ordinals`. A group takes the
/// position when its owner is a timeline item that forms no scope, the
/// position holds no other scope, and no scope of the group holds a position.
pub(crate) fn take_owner_positions<'a>(
    stream: &'a str,
    scopes: &[&'a super::scope::DesignParameterScope],
    item_ordinals: &std::collections::HashMap<u64, u64>,
    ordinals: &mut std::collections::HashMap<(&'a str, u32), u64>,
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

/// The derived base group that `scope` leads when the group took its
/// owner's timeline position: the owner is a timeline item of the stream,
/// the scope holds an ordinal and is no timeline item itself, and no other
/// scope of the group holds an ordinal.
pub(crate) fn projected_derived_base_group<'a>(
    scope: &super::scope::DesignParameterScope,
    scopes: &'a [super::scope::DesignParameterScope],
    ordinals: &std::collections::HashMap<(&str, u32), u64>,
    timeline_items: &std::collections::HashSet<(&str, u64)>,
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

/// The records of the items of `timelines`, by stream.
pub(crate) fn timeline_items(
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

/// The last scope of each derived base group of several scopes, keyed by the
/// stream and record index of its first scope. The group's owner is an item of
/// `timelines` and no scope of the group is one, so the state after the owner's
/// item is the state after the last scope.
pub(crate) fn derived_base_result_scopes<'a>(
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

/// `outputs` in the order of the scopes of a derived base group, each scope
/// contributing the outputs of its own history state.
pub(crate) fn derived_base_output_order<S: std::hash::BuildHasher>(
    group: &[&super::scope::DesignParameterScope],
    history_index: usize,
    state_outputs: &std::collections::HashMap<(usize, i64), Option<Vec<i64>>, S>,
    outputs: Vec<i64>,
) -> Vec<i64> {
    let mut ordered = Vec::new();
    for scope in group {
        let Some(Some(slots)) = scope
            .history_state_id()
            .and_then(|state| state_outputs.get(&(history_index, state)))
        else {
            continue;
        };
        for slot in slots {
            if outputs.contains(slot) && !ordered.contains(slot) {
                ordered.push(*slot);
            }
        }
    }
    for slot in outputs {
        if !ordered.contains(&slot) {
            ordered.push(slot);
        }
    }
    ordered
}

#[cfg(test)]
mod tests;
