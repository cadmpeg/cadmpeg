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
    feature_predecessor, mirror_group, part_owner_body_entry, result_group, section_view_owner,
};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, Object, TypeTable};

/// The entries that one byte of the block before the entry table covers (§4.1).
const ENTRIES_PER_BLOCK_BYTE: usize = 8;

/// The object that the predecessor slot of `part` names (§4.2).
fn predecessor(part: &Object<'_>) -> Option<u32> {
    let (_, end) = function_span(part)?;
    View::u32_le_at(part.bytes, end.checked_add(feature_predecessor::PREVIOUS)?)
}

/// The objects that hold the results of the listed group `group` (§8.3): its
/// result group, and each part that the result group names and that follows a
/// seed or another result in the predecessor chain.
fn results(cluster: &Cluster<'_>, types: &TypeTable, group: &Object<'_>) -> Option<BTreeSet<u32>> {
    let of_class = |id: u32, class: &str| {
        cluster
            .object(id)
            .filter(|object| types.class_name(object.form, object.flags) == Some(class))
    };
    let count = usize::try_from(View::u32_le_at(group.bytes, mirror_group::SEED_COUNT)?).ok()?;
    let seeds_size = count.checked_mul(4)?;
    let seeds = group
        .bytes
        .get(mirror_group::FIRST_SEED..mirror_group::FIRST_SEED.checked_add(seeds_size)?)?;
    let mut chain: BTreeSet<u32> = (0..count)
        .filter_map(|index| View::u32_le_at(seeds, index * 4))
        .collect();
    let result = of_class(
        View::u32_le_at(
            group.bytes,
            result_group::IDENTIFIER.checked_add(seeds_size)?,
        )?,
        GROUP_CLASS,
    )?;
    let mut named: BTreeMap<u32, u32> = (0..result.bytes.len())
        .filter_map(|at| {
            let part = of_class(View::u32_le_at(result.bytes, at)?, PART_CLASS)?;
            Some((part.id, predecessor(&part)?))
        })
        .collect();
    let mut found = BTreeSet::from([result.id]);
    while let Some(id) = named
        .iter()
        .find(|(_, previous)| chain.contains(previous))
        .map(|(id, _)| *id)
    {
        named.remove(&id);
        chain.insert(id);
        found.insert(id);
    }
    Some(found)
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

/// The number of feature objects of each kind that neither `listed` nor
/// `apart` holds. A group states its carrier part and its results.
fn unlisted(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    apart: &[u32],
) -> BTreeMap<String, usize> {
    let mut known: BTreeSet<u32> = apart.iter().copied().collect();
    known.extend(
        cluster
            .objects()
            .filter(|object| types.class_name(object.form, object.flags) == Some(OWNER_CLASS))
            .filter_map(|object| section_views(&object))
            .flatten(),
    );
    for entry in listed {
        known.insert(entry.object);
        if entry.kind != Kind::Group {
            continue;
        }
        if let Some(group) = cluster.object(entry.object) {
            known.extend(carrier_candidates(cluster, types, &group));
            known.extend(results(cluster, types, &group).unwrap_or_default());
        }
    }
    let mut kinds = BTreeMap::new();
    for object in cluster
        .objects()
        .filter(|object| !known.contains(&object.id))
    {
        let kind = match types.class_name(object.form, object.flags) {
            Some(PART_CLASS) => function_name(&object).unwrap_or_else(|| PART_CLASS.to_owned()),
            Some(GROUP_CLASS) => GROUP_CLASS.to_owned(),
            _ => continue,
        };
        *kinds.entry(kind).or_insert(0) += 1;
    }
    kinds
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
    let omitted = unlisted(cluster, types, listed, apart);
    if !omitted.is_empty() {
        let kinds = omitted
            .iter()
            .map(|(kind, count)| format!("{count} {kind}"))
            .collect::<Vec<_>>()
            .join(", ");
        losses.push(SolidEdgeLossCode::FeatureUnlisted.note(format!(
            "the feature list omits feature objects that the document stores ({kinds}); they are \
             not stated"
        )));
    }
    if design_bodies > 0 && !crate::body_targets::can_change_body(listed) {
        losses.push(SolidEdgeLossCode::FeatureBodySourceUnread.note(format!(
            "the document stores {design_bodies} design body(ies) and no active listed feature \
             that can create a body; the source of the geometry is not stated"
        )));
    }
}
