// SPDX-License-Identifier: Apache-2.0
//! Bodies that a `Combine`, Remove, or join `Extrude` scope names as consumed.

use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

use super::body_reference_tails::{for_each_selection, is_selection_type};
use crate::bytes::take_reference;
use crate::container::ContainerScan;
use crate::design::decode::meta::FEATURE_TIMELINE_TYPE_GUID;
use crate::design::decode::scopes::base_feature::{
    BODY_TO_COMPONENT_TYPE_GUID, PASTE_BODIES_TYPE_GUID,
};
use crate::design::decode::text::fixed_guid_end;
use crate::layout::body_consumer_browser_node_prefix as node_prefix;
use crate::layout::current_extrude_operation_fields as operation_fields;
use crate::layout::sketch_extrude_boolean_scope_frame as boolean_frame;
use crate::metastream::{primary_record_frames, MetaStream, PrimaryRecordFrame};
use crate::records::bodies::DesignBodyBinding;
use crate::records::feature::combine::DesignCombineBodyNode;
use crate::records::feature::scope::{DesignParameterScope, DesignScopePayloadMut};

pub(crate) const COMBINE_TYPE_GUID: &str = "2A94257F-2020-4B19-9A68-103A2672F1B7";
pub(crate) const REMOVE_BODY_TYPE_GUID: &str = "4A782808-FBDD-4351-A10A-F7AE5693D330";
pub(crate) const EXTRUDE_TYPE_GUID: &str = "DD405BC2-D673-44F0-8833-5CB2A1C186C7";
const EXTRUDE_TYPE_VERSION: u32 = 8;
const BOUNDARY_FILL_TYPE_GUID: &str = "49004167-470D-4892-B50E-5C589B1486D2";
/// The paste and body-to-component objects, each of which owns a `Base
/// Feature` scope.
const BODY_PLACEMENT_TYPE_GUIDS: [&str; 2] = [PASTE_BODIES_TYPE_GUID, BODY_TO_COMPONENT_TYPE_GUID];
const BASE_FEATURE_TYPE_GUID: &str = "D7015B81-AB4D-4C89-BED7-AA4411E1964A";
const LOCAL_REFERENCE_LEN: usize = 11;

/// The Design entity suffix of each body whose hidden browser node a
/// consuming scope selects, with the entity ids of the scopes that select it
/// and of the timeline items that own these scopes.
pub(super) fn consumed_body_entities(
    root: View<'_>,
    meta: &MetaStream,
    listed: impl Fn(u64) -> bool,
) -> Result<HashMap<u64, BTreeSet<u64>>, CodecError> {
    let mut consumed = HashMap::<u64, BTreeSet<u64>>::new();
    for node in consumed_nodes(root, meta, listed)? {
        consumed.entry(node.entity).or_default().insert(node.scope);
    }
    Ok(consumed)
}

/// Record on each join `Extrude` scope the participant bodies whose hidden
/// browser nodes it selects and whose body-map pairs name it as a consumer.
pub(crate) fn mark_join_consumed_bodies(
    scan: &ContainerScan,
    bindings: &[DesignBodyBinding],
    scopes: &mut [DesignParameterScope],
) -> Result<(), CodecError> {
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let (Some(meta), Some(root)) = (
            super::meta::metadata_for_bulk_stream(scan, &entry.name)?,
            scan.entry_view(&entry.name),
        ) else {
            continue;
        };
        let stream = crate::ids::native_scope(&entry.name);
        let consumers: HashMap<u64, &[u64]> = bindings
            .iter()
            .filter(|binding| crate::ids::native_stream(binding.id()) == Some(stream.as_str()))
            .map(|binding| (binding.entity_suffix, binding.consumers.as_slice()))
            .collect();
        let mut by_scope = HashMap::<u64, Vec<DesignCombineBodyNode>>::new();
        let listed = |entity: u64| {
            bindings.iter().any(|binding| {
                binding.entity_suffix == entity
                    && crate::ids::native_stream(binding.id()) == Some(stream.as_str())
                    && (binding.component_owner.is_some() || binding.component_owner_unresolved)
            })
        };
        for consumed in consumed_nodes(root, &meta, listed)? {
            let (true, Some(node)) = (consumed.join, consumed.node) else {
                continue;
            };
            if !consumers
                .get(&consumed.entity)
                .is_some_and(|scopes| scopes.contains(&consumed.scope))
            {
                continue;
            }
            let nodes = by_scope.entry(consumed.scope).or_default();
            if !nodes.contains(&node) {
                nodes.push(node);
            }
        }
        if by_scope.is_empty() {
            continue;
        }
        for scope in scopes
            .iter_mut()
            .filter(|scope| crate::ids::native_stream(&scope.id) == Some(stream.as_str()))
        {
            let Some(mut nodes) = by_scope.remove(&u64::from(scope.record_index)) else {
                continue;
            };
            if let DesignScopePayloadMut::Extrude(extrude) = scope.payload_mut() {
                nodes.sort_by_key(|node| node.record_index);
                extrude
                    .get_or_insert_with(Default::default)
                    .join_consumed_bodies = Some(nodes);
            }
        }
    }
    Ok(())
}

/// One hidden browser node that a consuming scope selects.
struct ConsumedNode {
    /// Entity of the consuming scope.
    scope: u64,
    /// Whether the consuming scope is a join `Extrude`.
    join: bool,
    /// Design entity suffix of the body.
    entity: u64,
    node: Option<DesignCombineBodyNode>,
}

/// The hidden browser nodes that consuming scopes select. A join `Extrude`
/// consumes its hidden participants only when another participant that it
/// names stores hidden flag `0` or is `listed` in a Body container.
fn consumed_nodes(
    root: View<'_>,
    meta: &MetaStream,
    listed: impl Fn(u64) -> bool,
) -> Result<Vec<ConsumedNode>, CodecError> {
    let mut consumers = entities_of(meta, |guid| {
        [COMBINE_TYPE_GUID, REMOVE_BODY_TYPE_GUID]
            .iter()
            .any(|consumer| consumer.eq_ignore_ascii_case(guid))
    });
    let extrudes: HashSet<u64> = meta
        .types
        .iter()
        .filter(|kind| {
            kind.version == EXTRUDE_TYPE_VERSION
                && kind
                    .type_guid
                    .as_str()
                    .eq_ignore_ascii_case(EXTRUDE_TYPE_GUID)
        })
        .flat_map(|kind| kind.entities.values().copied())
        .collect();
    if consumers.is_empty() && extrudes.is_empty() {
        return Ok(Vec::new());
    }
    let frames: HashMap<_, _> = primary_record_frames(meta, root.remaining())?
        .into_iter()
        .map(|frame| (frame.entity_id, frame))
        .collect();
    let bytes = root.window();
    let joins: HashSet<u64> = extrudes
        .into_iter()
        .filter(|entity| {
            frames
                .get(entity)
                .is_some_and(|frame| is_join_extrude(bytes, *frame))
        })
        .collect();
    consumers.extend(joins.iter().copied());
    if consumers.is_empty() {
        return Ok(Vec::new());
    }
    let nodes = entities_of(meta, |guid| {
        crate::records::presentation::BROWSER_NODE_TYPE_GUID.eq_ignore_ascii_case(guid)
    });
    let mut named = Vec::new();
    for_each_selection(root, meta, &frames, is_selection_type, |frame, _, names| {
        let Some(scope) = owner(bytes, frame, &consumers) else {
            return;
        };
        for node in names {
            if !nodes.contains(node) {
                continue;
            }
            if let Some(references) = frames
                .get(node)
                .and_then(|node| node_references(bytes, *node))
            {
                named.push((
                    references.hidden,
                    ConsumedNode {
                        scope,
                        join: joins.contains(&scope),
                        entity: references.entity,
                        node: browser_node(*node, references.entity, references.creating_scope),
                    },
                ));
            }
        }
    });
    let merging_joins: HashSet<u64> = joins
        .iter()
        .copied()
        .filter(|join| {
            let participants = || named.iter().filter(|(_, named)| named.scope == *join);
            participants().any(|(hidden, kept)| {
                (!hidden || listed(kept.entity))
                    && participants()
                        .any(|(hidden, merged)| *hidden && merged.entity != kept.entity)
            })
        })
        .collect();
    let mut consumed = named
        .into_iter()
        .filter(|(hidden, named)| *hidden && (!named.join || merging_joins.contains(&named.scope)))
        .map(|(_, named)| named)
        .collect::<Vec<_>>();
    let items = removal_items(bytes, meta, &frames);
    let owned = consumed
        .iter()
        .flat_map(|named| {
            items
                .get(&named.scope)
                .into_iter()
                .flatten()
                .map(|item| ConsumedNode {
                    scope: *item,
                    join: false,
                    entity: named.entity,
                    node: named.node,
                })
        })
        .collect::<Vec<_>>();
    consumed.extend(owned);
    Ok(consumed)
}

/// The timeline item that owns each `RemoveBody` scope that no timeline
/// record lists: the one `Combine`, Boundary Fill, paste, or body-to-component
/// record that names the scope by a same-segment reference. A scope that
/// several of these records name has no owner. A paste or body-to-component
/// object stands in the timeline as the `Base Feature` scope that it owns,
/// which is given too.
fn removal_items(
    bytes: &[u8],
    meta: &MetaStream,
    frames: &HashMap<u64, PrimaryRecordFrame>,
) -> HashMap<u64, BTreeSet<u64>> {
    let of = |types: &[&str]| {
        entities_of(meta, |guid| {
            types.iter().any(|kind| kind.eq_ignore_ascii_case(guid))
        })
    };
    let named_by = |record: u64| {
        frames
            .get(&record)
            .and_then(|frame| bytes.get(frame.start..frame.member_end))
            .map(|record| {
                (0..record.len())
                    .filter_map(|mut at| Some(take_reference(record, &mut at)?.into_local()?.0))
                    .collect::<HashSet<_>>()
            })
            .unwrap_or_default()
    };
    let mut removals = of(&[REMOVE_BODY_TYPE_GUID]);
    if removals.is_empty() {
        return HashMap::new();
    }
    for timeline in of(&[FEATURE_TIMELINE_TYPE_GUID]) {
        let listed = named_by(timeline);
        removals.retain(|removal| !listed.contains(removal));
    }
    let placements = of(&BODY_PLACEMENT_TYPE_GUIDS);
    let base_features = of(&[BASE_FEATURE_TYPE_GUID]);
    let items = of(&[COMBINE_TYPE_GUID, BOUNDARY_FILL_TYPE_GUID]);
    let mut owners = HashMap::<u64, Vec<BTreeSet<u64>>>::new();
    for item in items.union(&placements) {
        let named = named_by(*item);
        let mut owner = BTreeSet::from([*item]);
        if placements.contains(item) {
            owner.extend(named.intersection(&base_features));
        }
        for removal in named.intersection(&removals) {
            owners.entry(*removal).or_default().push(owner.clone());
        }
    }
    owners
        .into_iter()
        .filter_map(|(removal, owners)| {
            let [owner]: [BTreeSet<u64>; 1] = owners.try_into().ok()?;
            Some((removal, owner))
        })
        .collect()
}

fn browser_node(
    record_index: u64,
    entity: u64,
    creating_scope: Option<u64>,
) -> Option<DesignCombineBodyNode> {
    Some(DesignCombineBodyNode {
        record_index: u32::try_from(record_index).ok()?,
        body_entity_suffix: u32::try_from(entity).ok()?,
        creating_scope_record_index: u32::try_from(creating_scope?).ok()?,
    })
}

/// A join or cut `Extrude` scope prologue whose result operation is join.
fn is_join_extrude(bytes: &[u8], frame: PrimaryRecordFrame) -> bool {
    let Some(record) = bytes.get(frame.start..frame.member_end) else {
        return false;
    };
    let zeros = |at: usize, len: usize| {
        record
            .get(at..at + len)
            .is_some_and(|run| run.iter().all(|byte| *byte == 0))
    };
    zeros(
        boolean_frame::ZERO_RUN_9,
        boolean_frame::FLAG - boolean_frame::ZERO_RUN_9,
    ) && record.get(boolean_frame::FLAG) == Some(&boolean_frame::FLAG_VALUE)
        && zeros(
            boolean_frame::ZERO_RUN_6,
            boolean_frame::PROLOGUE_BYTE - boolean_frame::ZERO_RUN_6,
        )
        && matches!(record.get(boolean_frame::PROLOGUE_BYTE), Some(0 | 1))
        && crate::design::decode::scopes::shared_frames::extrude_operation_at(
            record,
            boolean_frame::OPERATION_FIELDS + operation_fields::OPERATION,
        ) == Some(crate::records::feature::extrude::DesignExtrudeOperation::Join)
}

pub(super) fn entities_of(meta: &MetaStream, selected: impl Fn(&str) -> bool) -> HashSet<u64> {
    meta.types
        .iter()
        .filter(|kind| selected(kind.type_guid.as_str()))
        .flat_map(|kind| kind.entities.values().copied())
        .collect()
}

/// The scope among `owners` that owns a selection record: the record ends
/// with a local reference to it.
fn owner(bytes: &[u8], frame: PrimaryRecordFrame, owners: &HashSet<u64>) -> Option<u64> {
    let mut cursor = frame.member_end.checked_sub(LOCAL_REFERENCE_LEN)?;
    take_reference(bytes, &mut cursor)
        .and_then(crate::bytes::Reference::into_local)
        .map(|(owner, _)| owner)
        .filter(|owner| owners.contains(owner) && cursor == frame.member_end)
}

/// The references of a browser node: its hidden flag, its body entity, and
/// the creating scope that it names next.
pub(super) struct NodeReferences {
    hidden: bool,
    pub(super) entity: u64,
    pub(super) creating_scope: Option<u64>,
}

pub(super) fn node_references(bytes: &[u8], frame: PrimaryRecordFrame) -> Option<NodeReferences> {
    let record = bytes.get(frame.start..frame.member_end)?;
    let guid_end = fixed_guid_end(record, node_prefix::GUID_CODE_UNIT_COUNT)?;
    let mut cursor = guid_end.checked_add(2)?;
    let hidden = match record.get(guid_end..cursor)? {
        [hidden @ (0 | 1), 0 | 1] => *hidden == 1,
        _ => return None,
    };
    let entity = take_reference(record, &mut cursor)?.into_local()?.0;
    let creating_scope = take_reference(record, &mut cursor)
        .and_then(crate::bytes::Reference::into_local)
        .map(|(scope, _)| scope);
    Some(NodeReferences {
        hidden,
        entity,
        creating_scope,
    })
}

#[cfg(test)]
mod tests;
