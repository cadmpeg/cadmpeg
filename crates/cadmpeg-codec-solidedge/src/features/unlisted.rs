// SPDX-License-Identifier: Apache-2.0
//! Feature objects and bodies that the feature list does not account for
//! (`docs/formats/solidedge.md` §4.1).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::View;
use cadmpeg_ir::report::loss::LossNote;

use super::{
    carrier_candidates, function_name, function_span, Kind, Listed, GROUP_CLASS, OWNER_CLASS,
    PART_CLASS,
};
use crate::layout::{
    feature_predecessor, part_owner_body_entry, procedure_owner, section_view_owner,
};
use crate::loss::SolidEdgeLossCode;
use crate::patterns::{
    dummy_fast_pattern, mirror_copy_operands, smart_pattern_operands, smart_pattern_result_parts,
    DummyFastPattern,
};
use crate::psm::{Cluster, Object, TypeTable};

/// The entries that one byte of the block before the entry table covers (§4.1).
const ENTRIES_PER_BLOCK_BYTE: usize = 8;

/// The object that the predecessor slot of `part` names (§4.2).
pub(super) fn predecessor(part: &Object<'_>) -> Option<u32> {
    let (_, end) = function_span(part)?;
    View::u32_le_at(part.bytes, end.checked_add(feature_predecessor::PREVIOUS)?)
}

/// The object `id` where it is of the class `class`.
fn of_class<'a>(
    cluster: &Cluster<'a>,
    types: &TypeTable,
    id: u32,
    class: &str,
) -> Option<Object<'a>> {
    cluster
        .object(id)
        .filter(|object| types.class_name(object.form, object.flags) == Some(class))
}

/// An atomic group of child/result parts: either all belong to the predecessor
/// chain (together with any result groups), or none do.
struct AtomicGroup {
    groups: Vec<u32>,
    parts: BTreeMap<u32, u32>,
}

/// The parts of `named` reachable from `chain` along the predecessor chain,
/// computed with a local BFS without cloning `chain`.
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

/// Read the result parts of a mirror copy group (§8.3): its copy list and each
/// unlisted `CLSID_JMPart` it names with its predecessor.
fn mirror_candidates(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed_ids: &BTreeSet<u32>,
    group: &Object<'_>,
) -> Option<(u32, BTreeMap<u32, u32>)> {
    let (_, result_id) = mirror_copy_operands(group)?;
    let result = of_class(cluster, types, result_id, GROUP_CLASS)?;
    let named = (0..result.bytes.len())
        .filter_map(|at| {
            let id = View::u32_le_at(result.bytes, at)?;
            if listed_ids.contains(&id) {
                return None;
            }
            let part = of_class(cluster, types, id, PART_CLASS)?;
            Some((part.id, predecessor(&part)?))
        })
        .collect();
    Some((result.id, named))
}

/// Read the result groups and parts of a smart pattern group (§8.3).
fn smart_pattern_candidates(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    group: &Object<'_>,
) -> Option<AtomicGroup> {
    let smart = smart_pattern_operands(group)?;
    let mut parts = BTreeMap::new();
    for &id in &smart.results {
        for part_id in smart_pattern_result_parts(cluster, types, id, smart.seeds.len())? {
            let part = of_class(cluster, types, part_id, PART_CLASS)?;
            parts.insert(part.id, predecessor(&part)?);
        }
    }
    Some(AtomicGroup {
        groups: smart.results,
        parts,
    })
}

/// The parts that a section view owner holds (§4.1). `None` where `owner` is
/// another owner object or its entries do not fit.
fn section_views(owner: &Object<'_>) -> Option<Vec<u32>> {
    let name_end = section_view_owner::NAME.checked_add(section_view_owner::NAME_VALUE.len())?;
    if View::u32_le_at(owner.bytes, section_view_owner::NAME_LENGTH)
        != Some(section_view_owner::NAME_LENGTH_VALUE)
        || owner.bytes.get(section_view_owner::NAME..name_end)
            != Some(&section_view_owner::NAME_VALUE[..])
    {
        return None;
    }
    let count = View::u32_le_at(owner.bytes, section_view_owner::ENTRY_COUNT)?;
    let count = usize::try_from(count).ok()?;
    let start = section_view_owner::LEN.checked_add(count.div_ceil(ENTRIES_PER_BLOCK_BYTE))?;
    let end = start.checked_add(count.checked_mul(part_owner_body_entry::LEN)?)?;
    owner
        .bytes
        .get(start..end)?
        .chunks_exact(part_owner_body_entry::LEN)
        .map(|entry| View::u32_le_at(entry, part_owner_body_entry::FEATURE_OBJECT))
        .collect()
}

/// The objects that a `PROCEDURE` part owner holds (§4.1).
fn procedure_entries(owner: &Object<'_>) -> Option<Vec<u32>> {
    let name_end = procedure_owner::NAME.checked_add(procedure_owner::NAME_VALUE.len())?;
    if View::u32_le_at(owner.bytes, procedure_owner::NAME_LENGTH)
        != Some(procedure_owner::NAME_LENGTH_VALUE)
        || owner.bytes.get(procedure_owner::NAME..name_end)
            != Some(&procedure_owner::NAME_VALUE[..])
        || owner.bytes.get(procedure_owner::FORM).copied() != Some(procedure_owner::FORM_VALUE)
    {
        return None;
    }
    let count =
        usize::try_from(View::u32_le_at(owner.bytes, procedure_owner::ENTRY_COUNT)?).ok()?;
    let start = procedure_owner::LEN.checked_add(count.div_ceil(ENTRIES_PER_BLOCK_BYTE))?;
    let end = start.checked_add(count.checked_mul(part_owner_body_entry::LEN)?)?;
    owner
        .bytes
        .get(start..end)?
        .chunks_exact(part_owner_body_entry::LEN)
        .map(|entry| {
            let feature = View::u32_le_at(entry, part_owner_body_entry::FEATURE_OBJECT)?;
            let parent = View::u32_le_at(entry, part_owner_body_entry::OWNER_OBJECT)?;
            let repeat = View::u32_le_at(entry, part_owner_body_entry::FEATURE_OBJECT_REPEAT)?;
            (parent == owner.id && repeat == feature).then_some(feature)
        })
        .collect()
}

/// The number of feature objects of each kind that neither `listed` nor
/// `apart` holds, and how many of them are held directly by a `PROCEDURE`
/// owner. A group accounts for its carrier part, its results, and its child
/// hole parts along the predecessor chain.
fn unlisted(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    apart: &[u32],
) -> (BTreeMap<String, usize>, usize) {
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
        if let DummyFastPattern::Slots { carrier, .. } = dummy_fast_pattern(&group) {
            if of_class(cluster, types, carrier, PART_CLASS).is_some() {
                known.insert(carrier);
                chain.insert(carrier);
            }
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
    let mut accepted: Vec<bool> = vec![false; atomic_groups.len()];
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
                if accepted[index] {
                    continue;
                }
                let atomic = &atomic_groups[index];
                if let Some(reached) = reachable_atomic(&atomic.parts, &chain) {
                    accepted[index] = true;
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
    let mut kinds = BTreeMap::new();
    let mut procedural_count = 0_usize;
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
            procedural_count += 1;
        }
        *kinds.entry(kind).or_insert(0) += 1;
    }
    (kinds, procedural_count)
}

/// Charge the feature objects that the feature list omits, and the stored
/// design bodies that no active listed feature creates.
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
            .map(|(kind, count)| format!("{count} {kind}"))
            .collect::<Vec<_>>()
            .join(", ");
        let owner_note = if procedural_count > 0 {
            format!("; {procedural_count} object(s) are held by a PROCEDURE part owner")
        } else {
            String::new()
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
