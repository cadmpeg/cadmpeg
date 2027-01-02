// SPDX-License-Identifier: Apache-2.0
//! The timeline record that owns a `Derived Base Feature` scope.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::component_item::can_change_bodies;
use super::scope::DesignParameterScope;
use crate::records::bodies::DesignBodyBinding;
use crate::records::entity_header::DesignFeatureTimeline;
use crate::records::identity::Located;
use cadmpeg_core::decode::u64_from_index;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// The stored records that place the scopes of a design in its timelines.
#[derive(Debug, Clone, Copy)]
pub struct OrderRecords<'a> {
    pub timelines: &'a [DesignFeatureTimeline],
    pub bodies: &'a [DesignBodyBinding],
}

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

/// The timeline item that a derived base scope names as its owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NamedOwner {
    /// The scope is a candidate for the group of this owner.
    Grouped(u32),
    /// The scope names this owner and is no candidate for its group: it has the
    /// run form, it is a source pair without both history states, or it has no
    /// result body.
    Ungrouped(u32),
}

impl NamedOwner {
    pub fn record_index(self) -> u32 {
        let (Self::Grouped(owner) | Self::Ungrouped(owner)) = self;
        owner
    }
}

/// The owner that `scope` names. `None` only where it names none.
pub fn named_owner(scope: &DesignParameterScope) -> Option<NamedOwner> {
    if let Some(owner) = &scope.derived_base_owner {
        return Some(NamedOwner::Grouped(owner.record_index.value));
    }
    if let Some(run) = &scope.derived_base_run {
        return Some(NamedOwner::Ungrouped(run.owner.value));
    }
    if let Some(owner) = scope.derived_base_bodiless_owner {
        return Some(NamedOwner::Ungrouped(owner.value));
    }
    let source = scope.derived_base_source.as_ref()?;
    let owner = u32::try_from(source.owner_record.value).ok()?;
    let stated = scope.history_state_id().is_some() && scope.previous_history_state_id().is_some();
    Some(if stated {
        NamedOwner::Grouped(owner)
    } else {
        NamedOwner::Ungrouped(owner)
    })
}

pub fn derived_base_owners<'a>(
    scopes: impl IntoIterator<Item = &'a DesignParameterScope>,
) -> HashSet<(&'a str, u32)> {
    scopes
        .into_iter()
        .filter_map(|scope| {
            crate::ids::native_stream(&scope.id)
                .zip(named_owner(scope).map(NamedOwner::record_index))
        })
        .collect()
}

/// Whether `scope` is a derived base that names no result body and changes no
/// history state.
pub fn can_state_no_bodies(scope: &super::scope::DesignParameterScope) -> bool {
    is_derived_base(scope)
        && scope.derived_base_source.is_none()
        && scope.derived_base_run.is_none()
        && scope
            .derived_base_owner
            .is_none_or(|owner| owner.result_body.is_none())
        && !super::component_item::can_change_bodies(scope)
}

/// Whether `owner` is the owner reference of a frame without a result body that
/// starts at `byte_offset` and whose kind is at `kind_offset`.
pub fn bodiless_frame_holds(owner: Located<u32>, byte_offset: u64, kind_offset: u64) -> bool {
    use crate::layout::derived_base_zero_body_owner as bodiless;

    let at = |offset: usize| byte_offset.checked_add(u64_from_index(offset));
    owner.value != 0
        && at(bodiless::RECORD_INDEX) == Some(owner.offset)
        && at(bodiless::LEN).is_some_and(|end| end <= kind_offset)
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
        const DOUBLE_BODY_REFERENCE_LEN: usize = 2 * BODY_REFERENCE_LEN;
        const COMPANION_OWNER_OFFSET: usize = mirror::LEN + companion::OWNER_REFERENCE;
        const RESULT_BODY_END: usize = mirror::RESULT_BODY_REFERENCE + 1;

        let Some(shift) = byte_offset
            .checked_add(u64_from_index(
                crate::layout::derived_base_owner_reference::RECORD_INDEX,
            ))
            .and_then(|first| self.record_index.offset.checked_sub(first))
        else {
            return false;
        };
        let in_run = shift == 0
            || (shift.is_multiple_of(u64_from_index(DOUBLE_BODY_REFERENCE_LEN))
                && self.record_index.offset < self.repeat_offset);
        let in_frame = in_run
            && paired_byte_offset.checked_sub(u64_from_index(REPEAT_FROM_END))
                == Some(self.repeat_offset);
        let in_companion = shift == 0
            && self.record_index.value != 0
            && byte_offset.checked_add(u64_from_index(mirror::PAIRED_HEADER))
                == Some(paired_byte_offset)
            && byte_offset.checked_add(u64_from_index(COMPANION_OWNER_OFFSET))
                == Some(self.repeat_offset);
        match self.result_body {
            Some(body) => {
                in_companion
                    && body.value != 0
                    && byte_offset.checked_add(u64_from_index(RESULT_BODY_END)) == Some(body.offset)
            }
            None => in_frame || in_companion,
        }
    }
}

/// The body run of a mirror-derived frame, where neither the owner nor the
/// source pair of its scope names the result body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignDerivedBaseRun {
    /// Record index of the timeline owner that follows the run.
    pub owner: Located<u32>,
    /// The saved result bodies, the second half of the run.
    pub results: Vec<Located<u32>>,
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

pub fn derived_base_results(scope: &DesignParameterScope) -> Vec<u64> {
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

pub fn is_derived_base(scope: &DesignParameterScope) -> bool {
    is_derived_base_kind(scope.kind_name())
}

pub fn is_derived_base_kind(kind: &str) -> bool {
    matches!(kind, FAMILY | "DerivedBaseFeature")
}

/// Whether the Design body map states that only a history holds a body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HistoryHold {
    Only,
    NotOnly,
    NotKnown,
}

fn history_holds<'s>(
    wanted: &HashSet<(&'s str, u64)>,
    bodies: &'s [DesignBodyBinding],
) -> HashMap<(&'s str, u64), HistoryHold> {
    let mut holds = HashMap::new();
    if wanted.is_empty() {
        return holds;
    }
    for binding in bodies {
        let Some(stream) = crate::ids::native_stream(binding.id()) else {
            continue;
        };
        let body = (stream, binding.entity_suffix);
        if !wanted.contains(&body) {
            continue;
        }
        let hold = if binding.history_only {
            HistoryHold::Only
        } else {
            HistoryHold::NotOnly
        };
        holds
            .entry(body)
            .and_modify(|held| {
                if *held != hold {
                    *held = HistoryHold::NotKnown;
                }
            })
            .or_insert(hold);
    }
    holds
}

/// The scopes of one derive operation, by record index, and the other scopes
/// that name its owner.
#[derive(Debug, Default)]
pub struct DerivedBaseGroup<'a> {
    pub scopes: Vec<&'a DesignParameterScope>,
    pub left_out: Vec<LeftOut>,
}

#[derive(Debug, Clone, Copy)]
pub struct LeftOut {
    pub record_index: u32,
    pub result_body: u64,
    pub reason: LeftOutReason,
}

/// Why a source-pair scope has no part in the operation of its owner
/// (f3d-open-items.md DR-122).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftOutReason {
    /// The body map states more than a history for its result body.
    BodyNotOnlyInHistory,
    /// An assumption: the body map does not state what holds its result body.
    BodyHoldNotKnown,
    /// An assumption: another scope repeats the owner reference.
    BesideRepeatedOwner,
}

impl DerivedBaseGroup<'_> {
    fn is_of_source_pairs(&self) -> bool {
        self.scopes.len() > 1
            && self
                .scopes
                .iter()
                .all(|scope| scope.derived_base_owner.is_none())
    }

    fn leave_out(
        &mut self,
        reason: impl Fn(&DesignParameterScope, &DesignDerivedBaseSource) -> Option<LeftOutReason>,
    ) {
        let left_out = &mut self.left_out;
        self.scopes.retain(|scope| {
            let Some(source) = &scope.derived_base_source else {
                return true;
            };
            let Some(reason) = reason(scope, source) else {
                return true;
            };
            left_out.push(LeftOut {
                record_index: scope.record_index,
                result_body: source.result_body.value,
                reason,
            });
            false
        });
    }
}

pub fn derived_base_groups<'a>(
    scopes: impl IntoIterator<Item = &'a DesignParameterScope>,
    bodies: &[DesignBodyBinding],
) -> HashMap<(&'a str, u32), DerivedBaseGroup<'a>> {
    let mut groups = HashMap::<_, DerivedBaseGroup<'_>>::new();
    let mut ungrouped = Vec::new();
    for scope in scopes.into_iter().filter(|scope| is_derived_base(scope)) {
        let stream = crate::ids::native_stream(&scope.id).unwrap_or(crate::ids::DEFAULT_STREAM);
        match named_owner(scope) {
            Some(NamedOwner::Grouped(owner)) => groups
                .entry((stream, owner))
                .or_default()
                .scopes
                .push(scope),
            named => ungrouped.push((stream, named.map(NamedOwner::record_index), scope)),
        }
    }
    let wanted = groups
        .iter()
        .filter(|(_, group)| group.is_of_source_pairs())
        .flat_map(|(&(stream, _), group)| {
            group
                .scopes
                .iter()
                .filter_map(|scope| scope.derived_base_source.as_ref())
                .map(move |source| (stream, source.result_body.value))
        })
        .collect::<HashSet<_>>();
    let holds = history_holds(&wanted, bodies);
    groups.retain(|&(stream, owner), group| {
        group.scopes.sort_by_key(|scope| scope.record_index);
        if group.is_of_source_pairs() {
            group.leave_out(|_, source| {
                match holds.get(&(stream, source.result_body.value)) {
                    Some(HistoryHold::Only) => None,
                    // A document that omits the body map keeps the snapshot,
                    // which is made only of a body that a history alone holds.
                    None if source.snapshot.is_some() => None,
                    Some(HistoryHold::NotOnly) => Some(LeftOutReason::BodyNotOnlyInHistory),
                    None | Some(HistoryHold::NotKnown) => Some(LeftOutReason::BodyHoldNotKnown),
                }
            });
        } else if group.scopes.len() > 1 {
            group.leave_out(|scope, _| {
                scope
                    .derived_base_owner
                    .is_none()
                    .then_some(LeftOutReason::BesideRepeatedOwner)
            });
        }
        let group = group.scopes.as_slice();
        let chained = group.windows(2).all(|pair| {
            pair[0].history_state_id().is_some()
                && pair[1].previous_history_state_id() == pair[0].history_state_id()
        });
        let (Some(first), Some(last)) = (group.first(), group.last()) else {
            return false;
        };
        let adjoined = ungrouped.iter().any(|&(other_stream, named, other)| {
            other_stream == stream
                && named.is_none_or(|named| named == owner)
                && can_change_bodies(other)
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
    scope: &DesignParameterScope,
    scopes: &'a [DesignParameterScope],
    bodies: &[DesignBodyBinding],
) -> Option<Vec<&'a DesignParameterScope>> {
    let Some(NamedOwner::Grouped(owner)) = named_owner(scope) else {
        return None;
    };
    let stream = crate::ids::native_stream(&scope.id).unwrap_or(crate::ids::DEFAULT_STREAM);
    derived_base_groups(scopes, bodies)
        .remove(&(stream, owner))
        .map(|group| group.scopes)
}

pub fn take_owner_positions<'a, S1: ::std::hash::BuildHasher, S2: ::std::hash::BuildHasher>(
    stream: &'a str,
    scopes: &[&'a DesignParameterScope],
    bodies: &[DesignBodyBinding],
    item_ordinals: &HashMap<u64, u64, S1>,
    ordinals: &mut HashMap<(&'a str, u32), u64, S2>,
) {
    let claimed = ordinals.values().copied().collect::<HashSet<_>>();
    for ((_, owner), group) in derived_base_groups(scopes.iter().copied(), bodies) {
        let group = group.scopes;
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
    scope: &DesignParameterScope,
    scopes: &'a [DesignParameterScope],
    bodies: &[DesignBodyBinding],
    ordinals: &HashMap<(&str, u32), u64, S1>,
    timeline_items: &HashSet<(&str, u64), S2>,
) -> Option<Vec<&'a DesignParameterScope>> {
    let group = derived_base_group(scope, scopes, bodies)?;
    let stream = crate::ids::native_stream(&scope.id).unwrap_or(crate::ids::DEFAULT_STREAM);
    let (first, rest) = group.split_first()?;
    let owner = named_owner(scope)?.record_index();
    (first.record_index == scope.record_index
        && timeline_items.contains(&(stream, u64::from(owner)))
        && ordinals.contains_key(&(stream, scope.record_index))
        && !timeline_items.contains(&(stream, u64::from(scope.record_index)))
        && rest
            .iter()
            .all(|member| !ordinals.contains_key(&(stream, member.record_index))))
    .then_some(group)
}

pub fn timeline_items(timelines: &[DesignFeatureTimeline]) -> HashSet<(&str, u64)> {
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
    scopes: &'a [DesignParameterScope],
    records: OrderRecords<'_>,
) -> HashMap<(&'a str, u32), &'a DesignParameterScope> {
    let items = timeline_items(records.timelines);
    derived_base_groups(scopes, records.bodies)
        .into_iter()
        .map(|(owner, group)| (owner, group.scopes))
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
    group: &[&DesignParameterScope],
    history_index: usize,
    state_outputs: &HashMap<(usize, i64), Option<Vec<i64>>, S>,
    outputs: Vec<i64>,
) -> Vec<i64> {
    let known: HashSet<i64> = outputs.iter().copied().collect();
    let mut placed = HashSet::new();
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
