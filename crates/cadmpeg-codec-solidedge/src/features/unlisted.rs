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
    user_defined_hole_group_parts,
};
use crate::psm::{Cluster, Object, TypeTable};

/// The entries that one byte of the block before the entry table covers (§4.1).
const ENTRIES_PER_BLOCK_BYTE: usize = 8;

/// The object that the predecessor slot of `part` names (§4.2).
fn predecessor(part: &Object<'_>) -> Option<u32> {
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

/// The parts of `named` that follow an object of `chain` or another such part
/// in the predecessor chain. `named` maps each part to its predecessor.
fn following(named: &BTreeMap<u32, u32>, chain: &mut BTreeSet<u32>) -> BTreeSet<u32> {
    let mut found = BTreeSet::new();
    let mut remaining: BTreeMap<u32, u32> = named.clone();
    while let Some(id) = remaining
        .iter()
        .find(|(_, previous)| chain.contains(previous))
        .map(|(id, _)| *id)
    {
        remaining.remove(&id);
        chain.insert(id);
        found.insert(id);
    }
    found
}

/// An atomic group of child/result parts: either all belong to the predecessor
/// chain (together with any result groups), or none do.
struct AtomicGroup {
    groups: Vec<u32>,
    parts: BTreeMap<u32, u32>,
}

/// Read the result parts of a mirror copy group (§8.3): its copy list and each
/// unlisted `CLSID_JMPart` it names with its predecessor.
fn mirror_candidates(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    group: &Object<'_>,
) -> Option<(u32, BTreeMap<u32, u32>)> {
    let (_, result_id) = mirror_copy_operands(group)?;
    let result = of_class(cluster, types, result_id, GROUP_CLASS)?;
    let named = (0..result.bytes.len())
        .filter_map(|at| {
            let id = View::u32_le_at(result.bytes, at)?;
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

/// Read the child hole parts of a listed multi-hole group (§8.3).
fn hole_group_candidates(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    group: &Object<'_>,
) -> Option<AtomicGroup> {
    let hole_ids = user_defined_hole_group_parts(cluster, types, group)?;
    let mut parts = BTreeMap::new();
    for hole_id in hole_ids {
        let part = of_class(cluster, types, hole_id, PART_CLASS)?;
        parts.insert(part.id, predecessor(&part)?);
    }
    Some(AtomicGroup {
        groups: Vec::new(),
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
    let mut chain: BTreeSet<u32> = listed.iter().map(|entry| entry.object).collect();
    let mut mirror_parts = BTreeMap::new();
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
        if let Some((carrier, _)) = dummy_fast_pattern(&group) {
            if of_class(cluster, types, carrier, PART_CLASS).is_some() {
                known.insert(carrier);
                chain.insert(carrier);
            }
        }
        if let Some((result_group, parts)) = mirror_candidates(cluster, types, &group) {
            known.insert(result_group);
            mirror_parts.extend(parts);
        } else if let Some(atomic) = smart_pattern_candidates(cluster, types, &group)
            .or_else(|| hole_group_candidates(cluster, types, &group))
        {
            atomic_groups.push(atomic);
        }
    }
    let mut accepted: Vec<bool> = atomic_groups.iter().map(|_| false).collect();
    loop {
        let before = chain.len();
        known.extend(following(&mirror_parts, &mut chain));
        for (index, atomic) in atomic_groups.iter().enumerate() {
            if accepted[index] {
                continue;
            }
            let mut trial = chain.clone();
            let reached = following(&atomic.parts, &mut trial);
            if reached.len() == atomic.parts.len() {
                accepted[index] = true;
                chain = trial;
                known.extend(atomic.groups.iter().copied());
                known.extend(reached);
            }
        }
        if chain.len() == before {
            break;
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
