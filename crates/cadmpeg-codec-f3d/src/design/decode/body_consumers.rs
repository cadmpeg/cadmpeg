// SPDX-License-Identifier: Apache-2.0
//! Bodies that a `Combine`, Remove, `MeshTessellate`, `SurfaceStitch`,
//! `Extrude`, solid primitive, Coil, or `Pipe` scope names as consumed.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use super::body_reference_tails::{for_each_selection, is_selection_type};
use super::component_items::CreatingItems;
use crate::bytes::{take_reference, TYPED_LOCAL_REFERENCE_LEN};
use crate::container::ContainerScan;
use crate::design::decode::meta::FEATURE_TIMELINE_TYPE_GUID;
use crate::design::decode::scopes::base_feature::{
    BODY_TO_COMPONENT_TYPE_GUID, PASTE_BODIES_TYPE_GUID,
};
use crate::design::decode::text::fixed_guid_end;
use crate::layout::body_consumer_browser_node_prefix as node_prefix;
use crate::layout::current_extrude_operation_fields as operation_fields;
use crate::layout::sketch_extrude_boolean_scope_frame as boolean_frame;
use crate::loss::F3dLossCode;
use crate::metastream::{primary_record_frames, MetaStream, PrimaryRecordFrame};
use crate::records::bodies::DesignBodyBinding;
use crate::records::feature::combine::DesignCombineBodyNode;
use crate::records::feature::scope::{DesignParameterScope, DesignScopePayloadMut};

pub(crate) const COMBINE_TYPE_GUID: &str = "2A94257F-2020-4B19-9A68-103A2672F1B7";
pub(crate) const REMOVE_BODY_TYPE_GUID: &str = "4A782808-FBDD-4351-A10A-F7AE5693D330";
pub(crate) const MESH_TESSELLATE_TYPE_GUID: &str = "86133A9B-B604-4283-B9BA-C5D365F72763";
pub(crate) const SURFACE_STITCH_TYPE_GUID: &str = "16722593-7399-4963-9EB3-656FE1949577";
pub(crate) const EXTRUDE_TYPE_GUID: &str = "DD405BC2-D673-44F0-8833-5CB2A1C186C7";
const EXTRUDE_TYPE_VERSION: u32 = 8;
/// The `BoxPrimitive`, `CylinderPrimitive`, `SpherePrimitive`,
/// `TorusPrimitive`, `CoilPrimitive`, and `Pipe` scopes, which name the bodies
/// that they consume in their consumed-node run alone.
const RUN_CONSUMER_TYPE_GUIDS: [&str; 6] = [
    "F193B033-8CB7-4CC9-B18E-D1E06A07D72E",
    "6AA4C36C-52A2-48D2-A062-69FE123B84D1",
    "04A353F2-AA37-4163-9D4D-A07A7AA9AFA5",
    "13BE0EF0-467B-4F5A-BFFB-E0976171B678",
    "DB2E4EDC-ADC2-4220-8A0C-011B6FE41C4F",
    "73615646-8752-4EE6-AD02-0B90804B7CD7",
];
pub(super) const OPERAND_GROUP_TYPE_GUID: &str = "2CA5A1CD-C99B-4C9B-91AF-57989148E841";
const BOUNDARY_FILL_TYPE_GUID: &str = "49004167-470D-4892-B50E-5C589B1486D2";
/// The paste and body-to-component objects, each of which owns a `Base
/// Feature` scope.
const BODY_PLACEMENT_TYPE_GUIDS: [&str; 2] = [PASTE_BODIES_TYPE_GUID, BODY_TO_COMPONENT_TYPE_GUID];
const BASE_FEATURE_TYPE_GUID: &str = "D7015B81-AB4D-4C89-BED7-AA4411E1964A";
const LOCAL_REFERENCE_LEN: usize = 11;
/// The zero bytes between the counted GUID of a scope and its counted
/// ordered-reference table, and those before a table of inline-typed
/// references.
const TABLE_ZERO_RUN: usize = 3;
const TYPED_TABLE_ZERO_RUN: usize = 1;

/// The Design entity suffix of each body whose hidden browser node a
/// consuming scope selects, with the entity ids of the scopes that select it
/// and of the timeline items that own these scopes, link them, or create their
/// components.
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

/// Record on each `Extrude` scope the bodies whose hidden browser nodes it
/// names as consumed and whose body-map pairs name it as a consumer. Give the
/// loss of each history-only body whose consumer is assumed.
pub(crate) fn mark_join_consumed_bodies(
    scan: &ContainerScan,
    bindings: &[DesignBodyBinding],
    scopes: &mut [DesignParameterScope],
) -> Result<Vec<LossNote>, CodecError> {
    let mut losses = Vec::new();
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
        let mut assumed = BTreeMap::<u64, BTreeMap<u64, Option<u64>>>::new();
        for consumed in consumed_nodes(root, &meta, listed)? {
            if !consumers
                .get(&consumed.entity)
                .is_some_and(|scopes| scopes.contains(&consumed.scope))
            {
                continue;
            }
            if consumed.assumed {
                assumed
                    .entry(consumed.entity)
                    .or_default()
                    .insert(consumed.scope, consumed.item);
            }
            let (true, Some(node)) = (consumed.extrude, consumed.node) else {
                continue;
            };
            let nodes = by_scope.entry(consumed.scope).or_default();
            if !nodes.contains(&node) {
                nodes.push(node);
            }
        }
        losses.extend(
            assumed
                .iter()
                .map(|(entity, scopes)| assumed_end(&entry.name, *entity, scopes)),
        );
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
    Ok(losses)
}

/// The loss of the body `entity` that is assumed to end at the first of
/// `scopes`, each with the item at which it stands.
fn assumed_end(stream: &str, entity: u64, scopes: &BTreeMap<u64, Option<u64>>) -> LossNote {
    let scopes = scopes
        .iter()
        .map(|(scope, item)| match item {
            Some(item) => format!("{scope} (at timeline item {item})"),
            None => scope.to_string(),
        })
        .collect::<Vec<_>>()
        .join(", ");
    F3dLossCode::ConsumedBodyEndAssumed.note(format!(
        "Design body {entity} in {stream}: the consumed-body run of scope(s) {scopes} omits the body, and no other timeline item is known to consume it. The body is assumed to end at the first of these scopes in timeline order (DR-4445A)."
    ))
}

/// One hidden browser node that a consuming scope selects.
#[derive(Clone, Copy)]
struct ConsumedNode {
    /// Entity of the consuming scope.
    scope: u64,
    /// Whether the consuming scope is an `Extrude`.
    extrude: bool,
    /// Record of the browser node.
    record: u64,
    /// Design entity suffix of the body.
    entity: u64,
    node: Option<DesignCombineBodyNode>,
    /// The timeline item at which a scope stands that no timeline lists, no
    /// other scope owns, and a component of a PCB item holds: the item to
    /// which the document links the scope, or else the PCB item.
    item: Option<u64>,
    /// Whether the scope stands at a timeline item, its consumed-node run
    /// omits the node, and it consumes the body because no other timeline item
    /// is known to.
    assumed: bool,
}

/// The hidden browser nodes that consuming scopes name. An `Extrude`, a
/// `SurfaceStitch`, or a scope of [`RUN_CONSUMER_TYPE_GUIDS`] names them in its
/// consumed-node run. A join `Extrude` of type version `8` names its hidden
/// participants too when another participant that it names stores hidden flag
/// `0` or is `listed` in a Body container. A `Combine`, a `SurfaceStitch`, or a
/// join whose runs read ends a named body that its consumed-node run omits only
/// where no other scope that stands at a timeline item ends the body: a
/// timeline lists the scope, or the item that links it or creates its
/// component. A linked scope that repeats its item stands as an item of its own.
/// Each `RemoveBody` scope consumes for the item that owns it too, and each
/// other scope for the item that links it or creates its component. A
/// `SurfaceStitch` that made no body ends only a body that no other timeline
/// item ends.
fn consumed_nodes(
    root: View<'_>,
    meta: &MetaStream,
    listed: impl Fn(u64) -> bool,
) -> Result<Vec<ConsumedNode>, CodecError> {
    let mut consumers = entities_of(meta, |guid| {
        [
            COMBINE_TYPE_GUID,
            REMOVE_BODY_TYPE_GUID,
            MESH_TESSELLATE_TYPE_GUID,
            SURFACE_STITCH_TYPE_GUID,
        ]
        .iter()
        .any(|consumer| consumer.eq_ignore_ascii_case(guid))
    });
    let stitches = entities_of(meta, |guid| {
        SURFACE_STITCH_TYPE_GUID.eq_ignore_ascii_case(guid)
    });
    let extrudes: Vec<(u64, u32)> = meta
        .types
        .iter()
        .filter(|kind| {
            kind.type_guid
                .as_str()
                .eq_ignore_ascii_case(EXTRUDE_TYPE_GUID)
        })
        .flat_map(|kind| kind.entities.values().map(|entity| (*entity, kind.version)))
        .collect();
    let run_consumers = entities_of(meta, |guid| {
        RUN_CONSUMER_TYPE_GUIDS
            .iter()
            .any(|consumer| consumer.eq_ignore_ascii_case(guid))
    });
    if consumers.is_empty() && extrudes.is_empty() && run_consumers.is_empty() {
        return Ok(Vec::new());
    }
    let frames: HashMap<_, _> = primary_record_frames(meta, root.remaining())?
        .into_iter()
        .map(|frame| (frame.entity_id, frame))
        .collect();
    let bytes = root.window();
    let nodes = entities_of(meta, |guid| {
        crate::records::presentation::BROWSER_NODE_TYPE_GUID.eq_ignore_ascii_case(guid)
    });
    let groups = entities_of(meta, |guid| {
        OPERAND_GROUP_TYPE_GUID.eq_ignore_ascii_case(guid)
    });
    let mut timeline = timeline_records(bytes, meta, &frames);
    let repeating = repeating_scopes(bytes, meta, &timeline)?;
    timeline.extend(repeating);
    let creating = CreatingItems::read(bytes, meta, &frames);
    let linking = if creating.is_empty() {
        HashMap::new()
    } else {
        linking_items(bytes, meta, &timeline)?
    };
    let item_of = |scope: u64| {
        let frame = frames.get(&scope).filter(|_| !timeline.contains(&scope))?;
        let item = creating.of_scope(bytes, *frame)?;
        Some(linking.get(&scope).copied().unwrap_or(item)).filter(|item| timeline.contains(item))
    };
    let mut consumed = Vec::new();
    let mut joins = HashSet::new();
    let mut runs = HashMap::<u64, Vec<u64>>::new();
    let run_of = |scope: &u64| {
        let frame = frames.get(scope)?;
        body_runs(bytes.get(frame.start..frame.member_end)?, &nodes, &groups)
    };
    let idle = idle_stitches(root, meta, &frames, &stitches, |scope| {
        run_of(&scope).map(|runs| runs.created)
    })?;
    let extrudes = extrudes
        .into_iter()
        .map(|(scope, version)| (scope, Some(version)));
    let others = run_consumers.into_iter().chain(stitches);
    for (scope, version) in extrudes.chain(others.map(|scope| (scope, None))) {
        let Some(frame) = frames.get(&scope) else {
            continue;
        };
        if version == Some(EXTRUDE_TYPE_VERSION) && is_join_extrude(bytes, *frame) {
            joins.insert(scope);
        }
        let Some(BodyRuns { consumed: run, .. }) = run_of(&scope) else {
            continue;
        };
        for node in run.iter().copied() {
            let Some(references) = frames
                .get(&node)
                .and_then(|node| node_references(bytes, *node))
                .filter(|references| references.hidden)
            else {
                continue;
            };
            consumed.push(ConsumedNode {
                scope,
                extrude: version.is_some(),
                record: node,
                entity: references.entity,
                node: browser_node(node, references.entity, references.creating_scope),
                item: item_of(scope),
                assumed: false,
            });
        }
        runs.insert(scope, run);
    }
    consumers.extend(joins.iter().copied());
    if consumers.is_empty() {
        return Ok(with_creating_items(consumed));
    }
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
                        extrude: joins.contains(&scope),
                        record: *node,
                        entity: references.entity,
                        node: browser_node(*node, references.entity, references.creating_scope),
                        item: item_of(scope),
                        assumed: false,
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
    let combines = entities_of(meta, |guid| COMBINE_TYPE_GUID.eq_ignore_ascii_case(guid));
    runs.extend(
        combines
            .iter()
            .filter_map(|combine| Some((*combine, run_of(combine)?.consumed))),
    );
    let (kept, ended): (Vec<_>, Vec<_>) = named
        .into_iter()
        .filter(|(hidden, named)| {
            *hidden && (!named.extrude || merging_joins.contains(&named.scope))
        })
        .map(|(_, named)| named)
        .partition(|named| {
            runs.get(&named.scope)
                .is_some_and(|run| !run.contains(&named.record))
        });
    consumed.extend(ended);
    let items = removal_items(bytes, meta, &frames, &timeline);
    // A removal scope with an owner stands where its owner stands.
    for named in &mut consumed {
        named.item = named.item.filter(|_| !items.contains_key(&named.scope));
    }
    let item_of_owner = |owner: u64| linking.get(&owner).copied().or_else(|| item_of(owner));
    let owned = consumed
        .iter()
        .flat_map(|named| {
            items
                .get(&named.scope)
                .into_iter()
                .flatten()
                .map(move |item| ConsumedNode {
                    scope: *item,
                    extrude: false,
                    item: item_of_owner(*item),
                    ..*named
                })
        })
        .collect::<Vec<_>>();
    consumed.extend(owned);
    let stands = |named: &ConsumedNode| timeline.contains(&named.scope) || named.item.is_some();
    let unclaimed: Vec<_> = kept
        .iter()
        .filter(|omitted| {
            let combines = kept
                .iter()
                .filter(|other| omitted.extrude && !other.extrude);
            !consumed.iter().chain(combines).any(|other| {
                other.entity == omitted.entity
                    && other.scope != omitted.scope
                    && stands(other)
                    && !idle.contains(&other.scope)
            })
        })
        .map(|omitted| ConsumedNode {
            assumed: stands(omitted)
                && !consumed
                    .iter()
                    .any(|other| other.entity == omitted.entity && other.scope == omitted.scope),
            ..*omitted
        })
        .collect();
    consumed.extend(unclaimed);
    let ended: HashSet<u64> = consumed
        .iter()
        .filter(|other| stands(other) && !idle.contains(&other.scope))
        .map(|other| other.entity)
        .collect();
    consumed.retain(|named| !idle.contains(&named.scope) || !ended.contains(&named.entity));
    Ok(with_creating_items(consumed))
}

/// The `RemoveBody` scopes that no timeline lists and whose owner stands at a
/// timeline item of its own ([`removal_items`]), or is linked to one.
pub(super) fn removals_of_listed_items(
    bytes: &[u8],
    meta: &MetaStream,
) -> Result<HashSet<u64>, CodecError> {
    let frames = primary_record_frames(meta, bytes.len())?
        .into_iter()
        .map(|frame| (frame.entity_id, frame))
        .collect();
    let timeline = timeline_records(bytes, meta, &frames);
    let linking = linking_items(bytes, meta, &timeline)?;
    Ok(removal_items(bytes, meta, &frames, &timeline)
        .into_iter()
        .filter(|(_, owners)| {
            owners
                .iter()
                .any(|owner| timeline.contains(owner) || linking.contains_key(owner))
        })
        .map(|(removal, _)| removal)
        .collect())
}

/// The item of the `timeline` to which the document links each scope that is
/// none of its items.
fn linking_items(
    bytes: &[u8],
    meta: &MetaStream,
    timeline: &HashSet<u64>,
) -> Result<HashMap<u64, u64>, CodecError> {
    Ok(super::scope_tables::segment_linked_scopes(meta, bytes)?
        .into_iter()
        .map(|(item, linked)| (u64::from(item), linked))
        .filter(|(item, _)| timeline.contains(item))
        .flat_map(|(item, linked)| {
            linked
                .into_iter()
                .map(move |scope| (u64::from(scope), item))
        })
        .filter(|(scope, _)| !timeline.contains(scope))
        .collect())
}

/// The records that the timelines of the stream list.
fn timeline_records(
    bytes: &[u8],
    meta: &MetaStream,
    frames: &HashMap<u64, PrimaryRecordFrame>,
) -> HashSet<u64> {
    entities_of(meta, |guid| {
        FEATURE_TIMELINE_TYPE_GUID.eq_ignore_ascii_case(guid)
    })
    .into_iter()
    .flat_map(|record| named_records(bytes, frames, record))
    .collect()
}

/// `consumed`, and each node again for the item at which its scope stands.
fn with_creating_items(mut consumed: Vec<ConsumedNode>) -> Vec<ConsumedNode> {
    let created = consumed
        .iter()
        .filter_map(|named| {
            Some(ConsumedNode {
                scope: named.item?,
                extrude: false,
                item: None,
                assumed: false,
                ..*named
            })
        })
        .collect::<Vec<_>>();
    consumed.extend(created);
    consumed
}

/// The `stitches` that made no body: a suppressed, rolled-back, or failed
/// `SurfaceStitch` keeps its body runs, and no body map pairs the bodies of its
/// `created` nodes.
fn idle_stitches(
    root: View<'_>,
    meta: &MetaStream,
    frames: &HashMap<u64, PrimaryRecordFrame>,
    stitches: &HashSet<u64>,
    created: impl Fn(u64) -> Option<Vec<u64>>,
) -> Result<HashSet<u64>, CodecError> {
    let made: Vec<(u64, Vec<u64>)> = stitches
        .iter()
        .filter_map(|scope| {
            let bodies = created(*scope)?
                .iter()
                .map(|node| Some(node_references(root.window(), *frames.get(node)?)?.entity))
                .collect::<Option<Vec<_>>>()?;
            (!bodies.is_empty()).then_some((*scope, bodies))
        })
        .collect();
    if made.is_empty() {
        return Ok(HashSet::new());
    }
    let mapped = super::body::mapped_entities(root.window(), meta)?;
    Ok(made
        .into_iter()
        .filter(|(_, bodies)| !bodies.iter().any(|body| mapped.contains(body)))
        .map(|(scope, _)| scope)
        .collect())
}

/// The scopes that the document links to an item of the `timeline` of their own
/// type. Each repeats the operation of the item in another component.
fn repeating_scopes(
    bytes: &[u8],
    meta: &MetaStream,
    timeline: &HashSet<u64>,
) -> Result<Vec<u64>, CodecError> {
    let type_of = |record: u64| {
        meta.types
            .iter()
            .find(|kind| kind.entities.values().any(|entity| *entity == record))
            .map(|kind| kind.type_guid.as_str())
    };
    let mut repeating = Vec::new();
    for (item, linked) in super::scope_tables::segment_linked_scopes(meta, bytes)? {
        let item = u64::from(item);
        if !timeline.contains(&item) {
            continue;
        }
        let kind = type_of(item);
        repeating.extend(
            linked
                .into_iter()
                .map(u64::from)
                .filter(|scope| kind.is_some() && type_of(*scope) == kind),
        );
    }
    Ok(repeating)
}

/// The records that `record` names by a same-segment reference.
fn named_records(
    bytes: &[u8],
    frames: &HashMap<u64, PrimaryRecordFrame>,
    record: u64,
) -> HashSet<u64> {
    frames
        .get(&record)
        .and_then(|frame| bytes.get(frame.start..frame.member_end))
        .map(|record| {
            (0..record.len())
                .filter_map(|mut at| Some(take_reference(record, &mut at)?.into_local()?.0))
                .collect()
        })
        .unwrap_or_default()
}

/// The item that owns each `RemoveBody` scope that is not in the
/// `timeline`: the one `Combine`, Boundary Fill, `SurfaceStitch`, paste, or
/// body-to-component record that names the scope by a same-segment reference. A
/// scope that several of these records name has no owner. A paste or
/// body-to-component object stands in the timeline as the `Base Feature` scope
/// that it owns, which is given too.
fn removal_items(
    bytes: &[u8],
    meta: &MetaStream,
    frames: &HashMap<u64, PrimaryRecordFrame>,
    timeline: &HashSet<u64>,
) -> HashMap<u64, BTreeSet<u64>> {
    let of = |types: &[&str]| {
        entities_of(meta, |guid| {
            types.iter().any(|kind| kind.eq_ignore_ascii_case(guid))
        })
    };
    let mut removals = of(&[REMOVE_BODY_TYPE_GUID]);
    removals.retain(|removal| !timeline.contains(removal));
    if removals.is_empty() {
        return HashMap::new();
    }
    let placements = of(&BODY_PLACEMENT_TYPE_GUIDS);
    let base_features = of(&[BASE_FEATURE_TYPE_GUID]);
    let items = of(&[
        COMBINE_TYPE_GUID,
        BOUNDARY_FILL_TYPE_GUID,
        SURFACE_STITCH_TYPE_GUID,
    ]);
    let mut owners = HashMap::<u64, Vec<BTreeSet<u64>>>::new();
    for item in items.union(&placements) {
        let named = named_records(bytes, frames, *item);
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

/// The browser nodes of the bodies that a scope creates and consumes.
struct BodyRuns {
    created: Vec<u64>,
    consumed: Vec<u64>,
}

/// The body runs of an `Extrude`, `Combine`, or `SurfaceStitch` scope or a
/// scope of [`RUN_CONSUMER_TYPE_GUIDS`]. Three counted runs end where the
/// counted GUID of the scope starts: the created browser `nodes`, the consumed
/// browser `nodes`, and the body-operand `groups`. The ordered-reference table
/// of the scope follows the GUID. `None` unless exactly one counted GUID of the
/// scope stands between three such runs and a table.
fn body_runs(record: &[u8], nodes: &HashSet<u64>, groups: &HashSet<u64>) -> Option<BodyRuns> {
    let mut runs = record
        .windows(size_of::<u32>())
        .enumerate()
        .filter(|(_, count)| *count == 36_u32.to_le_bytes())
        .filter_map(|(guid_at, _)| {
            let guid_end = fixed_guid_end(record, guid_at)?;
            if !reference_table_follows(record, guid_end) {
                return None;
            }
            let (_, groups_at) = reference_run_before(record, guid_at, groups)?;
            let (consumed, consumed_at) = reference_run_before(record, groups_at, nodes)?;
            let (created, _) = reference_run_before(record, consumed_at, nodes)?;
            Some(BodyRuns { created, consumed })
        });
    runs.next().filter(|_| runs.next().is_none())
}

/// Whether the counted ordered-reference table of a scope follows the counted
/// GUID that ends at `guid_end`.
fn reference_table_follows(record: &[u8], guid_end: usize) -> bool {
    [TABLE_ZERO_RUN, TYPED_TABLE_ZERO_RUN]
        .into_iter()
        .any(|zeros| {
            let Some(count_at) = guid_end.checked_add(zeros) else {
                return false;
            };
            let gap = record.get(guid_end..count_at);
            let Some(count) = View::u32_le_at(record, count_at) else {
                return false;
            };
            let mut cursor = count_at + size_of::<u32>();
            count != 0
                && gap.is_some_and(|gap| gap.iter().all(|byte| *byte == 0))
                && (0..count).all(|_| {
                    take_reference(record, &mut cursor)
                        .and_then(crate::bytes::Reference::into_local)
                        .is_some_and(|(_, inline)| zeros == TABLE_ZERO_RUN || inline.is_some())
                })
        })
}

/// The counted run of local references to `members` that ends at `end`, and
/// the offset of its count.
fn reference_run_before(
    record: &[u8],
    end: usize,
    members: &HashSet<u64>,
) -> Option<(Vec<u64>, usize)> {
    let mut run = Vec::new();
    let mut start = end;
    while let Some((target, at)) = [LOCAL_REFERENCE_LEN, TYPED_LOCAL_REFERENCE_LEN]
        .into_iter()
        .find_map(|length| {
            let at = start.checked_sub(length)?;
            let mut cursor = at;
            let (target, _) = take_reference(record, &mut cursor)?.into_local()?;
            (cursor == start && members.contains(&target)).then_some((target, at))
        })
    {
        run.push(target);
        start = at;
    }
    let count_at = start.checked_sub(size_of::<u32>())?;
    let count = View::u32_le_at(record, count_at)?;
    if usize::try_from(count).ok()? != run.len() {
        return None;
    }
    run.reverse();
    Some((run, count_at))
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
/// with a local reference to it, in the plain or the inline-typed spelling.
fn owner(bytes: &[u8], frame: PrimaryRecordFrame, owners: &HashSet<u64>) -> Option<u64> {
    [LOCAL_REFERENCE_LEN, TYPED_LOCAL_REFERENCE_LEN]
        .into_iter()
        .find_map(|width| {
            let mut cursor = frame
                .member_end
                .checked_sub(width)
                .filter(|start| *start >= frame.start)?;
            let (owner, _) = take_reference(bytes, &mut cursor)?.into_local()?;
            (cursor == frame.member_end && owners.contains(&owner)).then_some(owner)
        })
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
