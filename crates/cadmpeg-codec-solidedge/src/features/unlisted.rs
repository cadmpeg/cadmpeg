// SPDX-License-Identifier: Apache-2.0
//! Feature objects and bodies that the feature list does not account for
//! (`docs/formats/solidedge.md` §4.1).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::View;
use cadmpeg_ir::report::loss::LossNote;

use super::{dummy_fast_carrier, OWNER_CLASS};
use crate::feature_list::{
    carrier_candidates, construction_function, function_name, function_span, Kind, Listed,
    CONSTRUCTION_CLASS, GROUP_CLASS, PART_CLASS,
};
use crate::layout::{
    feature_predecessor, part_owner_body_entry, procedure_owner, section_view_owner,
};
use crate::loss::SolidEdgeLossCode;
use crate::patterns::{mirror_copy_entries, smart_pattern_operands, smart_pattern_result_parts};
use crate::psm::{Cluster, Object, TypeTable};

/// The object that the predecessor slot of `part` names (§4.2).
pub(super) fn predecessor(part: &Object<'_>) -> Option<u32> {
    let (_, end) = function_span(part)?;
    View::u32_le_at(part.bytes, end.checked_add(feature_predecessor::PREVIOUS)?)
}

struct AtomicGroup {
    groups: Vec<u32>,
    parts: BTreeMap<u32, u32>,
}

pub(super) fn reachable_atomic(
    named: &BTreeMap<u32, u32>,
    chain: &BTreeSet<u32>,
) -> Option<BTreeSet<u32>> {
    if named.is_empty() {
        return None;
    }
    let mut by_prev: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    let mut reached = BTreeSet::new();
    let mut queue = Vec::new();
    for (&id, &prev) in named {
        if chain.contains(&prev) {
            if reached.insert(id) {
                queue.push(id);
            }
        } else {
            by_prev.entry(prev).or_default().push(id);
        }
    }
    while let Some(id) = queue.pop() {
        if let Some(nexts) = by_prev.remove(&id) {
            for next in nexts {
                if reached.insert(next) {
                    queue.push(next);
                }
            }
        }
    }
    (reached.len() == named.len()).then_some(reached)
}

fn copy_predecessor(types: &TypeTable, object: &Object<'_>) -> Option<u32> {
    let (_, end) = match types.class_name(object.form, object.flags)? {
        PART_CLASS => function_span(object)?,
        CONSTRUCTION_CLASS => construction_function(object.bytes)?,
        _ => return None,
    };
    View::u32_le_at(
        object.bytes,
        end.checked_add(feature_predecessor::PREVIOUS)?,
    )
}

/// Read the result parts of a mirror copy group (§8.2, §8.3): its copy list
/// and each unlisted `CLSID_JMPart` or `CLSID_JMConstruction` it names with
/// its predecessor.
fn mirror_candidates(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed_ids: &BTreeSet<u32>,
    group: &Object<'_>,
) -> Option<(u32, BTreeMap<u32, u32>)> {
    let (result_id, entries) = mirror_copy_entries(cluster, types, listed_ids, group)?;
    let mut named = BTreeMap::new();
    for (_, copy_id) in entries {
        let obj = cluster.object_of_classes(types, copy_id, &[PART_CLASS, CONSTRUCTION_CLASS])?;
        named.insert(obj.id, copy_predecessor(types, &obj)?);
    }
    Some((result_id, named))
}

/// Read the result groups and parts of a smart pattern group (§8.3).
fn smart_pattern_candidates(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    group: &Object<'_>,
) -> Option<AtomicGroup> {
    let smart = smart_pattern_operands(group)?;
    let results = smart.results?;
    let mut parts = BTreeMap::new();
    for id in results.iter().copied().collect::<BTreeSet<u32>>() {
        for part_id in smart_pattern_result_parts(cluster, types, id, smart.seeds.len())? {
            let part = cluster.object_of_class(types, part_id, PART_CLASS)?;
            parts.insert(part.id, predecessor(&part)?);
        }
    }
    Some(AtomicGroup {
        groups: results,
        parts,
    })
}

/// The objects that `owner` lists in the entry table that starts at `count_at`
/// and `block` (§4.1), when its counted name is `name`. An entry that does not
/// name `owner` and repeat its object leaves the table unread.
fn held(
    owner: &Object<'_>,
    (length_at, length): (usize, u32),
    (name_at, name): (usize, &[u8]),
    (count_at, block): (usize, usize),
) -> Option<Vec<u32>> {
    let bytes = owner.bytes;
    if View::u32_le_at(bytes, length_at) != Some(length) || !bytes.get(name_at..)?.starts_with(name)
    {
        return None;
    }
    let (rows, _) = crate::body_records::owner_entries(bytes, count_at, block)?;
    rows.chunks_exact(part_owner_body_entry::LEN)
        .map(|entry| {
            let feature = View::u32_le_at(entry, part_owner_body_entry::FEATURE_OBJECT)?;
            let parent = View::u32_le_at(entry, part_owner_body_entry::OWNER_OBJECT)?;
            let repeat = View::u32_le_at(entry, part_owner_body_entry::FEATURE_OBJECT_REPEAT)?;
            (parent == owner.id && repeat == feature).then_some(feature)
        })
        .collect()
}

/// The parts that a section view owner holds (§4.1). `None` where `owner` is
/// another owner object or its entries do not read.
fn section_views(owner: &Object<'_>) -> Option<Vec<u32>> {
    use section_view_owner as view;
    held(
        owner,
        (view::NAME_LENGTH, view::NAME_LENGTH_VALUE),
        (view::NAME, &view::NAME_VALUE),
        (view::ENTRY_COUNT, view::LEN),
    )
}

/// The objects that a `PROCEDURE` part owner holds (§4.1).
fn procedure_entries(owner: &Object<'_>) -> Option<Vec<u32>> {
    use procedure_owner as procedure;
    if owner.bytes.get(procedure::FORM) != Some(&procedure::FORM_VALUE) {
        return None;
    }
    held(
        owner,
        (procedure::NAME_LENGTH, procedure::NAME_LENGTH_VALUE),
        (procedure::NAME, &procedure::NAME_VALUE),
        (procedure::ENTRY_COUNT, procedure::LEN),
    )
}

fn unlisted(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    apart: &[u32],
) -> (BTreeMap<String, Option<usize>>, Option<usize>) {
    let mut known: BTreeSet<u32> = apart.iter().copied().collect();
    known.extend(
        cluster
            .objects()
            .filter(|object| types.class_name(object.form, object.flags) == Some(OWNER_CLASS))
            .filter_map(|object| section_views(&object))
            .flatten(),
    );
    let procedural: BTreeSet<u32> = cluster
        .objects()
        .filter(|object| types.class_name(object.form, object.flags) == Some(OWNER_CLASS))
        .filter_map(|object| procedure_entries(&object))
        .flatten()
        .collect();
    let listed_ids: BTreeSet<u32> = listed.iter().map(|entry| entry.object).collect();
    let mut chain: BTreeSet<u32> = listed_ids.clone();
    let mut mirror_by_prev: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    let mut atomic_groups = Vec::new();
    for entry in listed {
        known.insert(entry.object);
        if entry.kind != Kind::Group {
            continue;
        }
        let Some(group) = cluster.object(entry.object) else {
            continue;
        };
        known.extend(carrier_candidates(cluster, types, &group));
        if let Some(carrier) = dummy_fast_carrier(cluster, types, &group) {
            known.insert(carrier);
            chain.insert(carrier);
        }
        if let Some((result_group, parts)) = mirror_candidates(cluster, types, &listed_ids, &group)
        {
            known.insert(result_group);
            for (part_id, prev) in parts {
                mirror_by_prev.entry(prev).or_default().push(part_id);
            }
        } else if let Some(atomic) = smart_pattern_candidates(cluster, types, &group) {
            atomic_groups.push(atomic);
        }
    }
    let mut atomics_by_prev: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (index, atomic) in atomic_groups.iter().enumerate() {
        for &prev in atomic.parts.values() {
            if !atomic.parts.contains_key(&prev) {
                atomics_by_prev.entry(prev).or_default().push(index);
            }
        }
    }
    let mut accepted: Vec<bool> = atomic_groups.iter().map(|_| false).collect();
    let mut frontier: Vec<u32> = chain.iter().copied().collect();
    while let Some(id) = frontier.pop() {
        if let Some(nexts) = mirror_by_prev.remove(&id) {
            for next in nexts {
                if chain.insert(next) {
                    known.insert(next);
                    frontier.push(next);
                }
            }
        }
        if let Some(indices) = atomics_by_prev.remove(&id) {
            for index in indices {
                if accepted.get(index).copied().unwrap_or(true) {
                    continue;
                }
                let Some(atomic) = atomic_groups.get(index) else {
                    continue;
                };
                if let Some(reached) = reachable_atomic(&atomic.parts, &chain) {
                    if let Some(slot) = accepted.get_mut(index) {
                        *slot = true;
                    }
                    known.extend(atomic.groups.iter().copied());
                    for part_id in reached {
                        if chain.insert(part_id) {
                            known.insert(part_id);
                            frontier.push(part_id);
                        }
                    }
                }
            }
        }
    }
    let mut kinds: BTreeMap<String, Option<usize>> = BTreeMap::new();
    let mut procedural_count: Option<usize> = Some(0);
    for object in cluster
        .objects()
        .filter(|object| !known.contains(&object.id))
    {
        let kind = match types.class_name(object.form, object.flags) {
            Some(PART_CLASS) => function_name(&object).unwrap_or_else(|| PART_CLASS.to_owned()),
            Some(GROUP_CLASS) => GROUP_CLASS.to_owned(),
            _ => continue,
        };
        if procedural.contains(&object.id) {
            procedural_count = procedural_count.and_then(|count| count.checked_add(1));
        }
        let entry = kinds.entry(kind).or_insert(Some(0));
        *entry = entry.and_then(|count| count.checked_add(1));
    }
    (kinds, procedural_count)
}

pub(super) fn charge(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    apart: &[u32],
    design_bodies: usize,
    losses: &mut Vec<LossNote>,
) {
    let (omitted, procedural_count) = unlisted(cluster, types, listed, apart);
    if !omitted.is_empty() {
        let kinds = omitted
            .iter()
            .map(|(kind, count)| match count {
                Some(count) => format!("{count} {kind}"),
                None => format!("more than usize::MAX {kind}"),
            })
            .collect::<Vec<_>>()
            .join(", ");
        let owner_note = match procedural_count {
            Some(0) => String::new(),
            Some(count) => {
                format!("; {count} object(s) are held by a PROCEDURE part owner")
            }
            None => "; more than usize::MAX objects are held by a PROCEDURE part owner".to_owned(),
        };
        losses.push(SolidEdgeLossCode::FeatureUnlisted.note(format!(
            "the feature list omits feature objects that the document stores ({kinds}){owner_note}; \
             they are not stated"
        )));
    }
    if design_bodies > 0 && !crate::body_targets::can_change_body(listed) {
        losses.push(SolidEdgeLossCode::FeatureBodySourceUnread.note(format!(
            "the document stores {design_bodies} design body(ies) and no active listed feature \
             that can create a body; the source of the geometry is not stated"
        )));
    }
}
