// SPDX-License-Identifier: Apache-2.0
//! The ordered feature tree of a document (`docs/formats/solidedge.md` §4),
//! projected as one timeline of features that state their operation family
//! and no operands.

pub(crate) mod part_copy;
mod unlisted;

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::container::DocStreams;
use cadmpeg_core::collections::insert_consistent;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::container::{Folder, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::report::loss::LossNote;

use crate::feature_list::{
    carrier_candidates, charge_legacy_operands, construction_function, container_id, feature_id,
    function_name, function_span, group_carrier, holds_assumed_class, native, Kind, Listed,
    CONSTRUCTION_CLASS, EXTRUDE_FUNCTION, GROUP_CLASS, INTERSECTION_FUNCTION, PART_CLASS,
    SHEET_CUTOUT_FUNCTION,
};
use crate::layout::{
    construction_object, folder_object, function_object, group_feature_object, navigator_prefix,
    part_owner_bodies,
};
use crate::loss::SolidEdgeLossCode;
use crate::part_groups;
use crate::parts_lite::DesignEntries;
use crate::psm::{Cluster, Object, TypeTable};

const FOLDER_CLASS: &str = "CLSID_JMFeatureGroup";
const OWNER_CLASS: &str = "CLSID_JMPartOwner";

/// The navigator's class GUID in the GUID byte order of the type table:
/// the first three groups little-endian.
const NAVIGATOR_GUID: [u8; 16] = [
    0x50, 0x6D, 0xF6, 0x44, 0xD1, 0x4D, 0xCE, 0x11, 0xBF, 0x4E, 0x08, 0x00, 0x36, 0x01, 0xC7, 0x2A,
];
const BLOCK_BEFORE_NAME: usize = 147;
const BLOCK_AFTER_NAME: usize = 68;
const NAVIGATOR_NAME: &[u8] = b"JMFeatureNavigatorPartModified\0";
const SOLVER_NAME: &[u8] = b"SEPartSolveFunction\0";
const BLOCK_BEFORE_SOLVER: usize = 115;
const WORDS_BEFORE_SECTIONS: usize = 8;
const BASE_PLANES: usize = 3;
const SECTIONS_MAX: usize = 3;
const DIRECT_EDIT_FUNCTION: &str = "SEDirectEditFeatureAssocFunc";
const REGION_PROFILE_CLASS: &str = "CLSID_SERegionProfile";
const PROFILE_SET_CLASS: &str = "CLSID_JProfileSet";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Navigator {
    Absent,
    Unread,
    Features {
        last: u32,
        listed: Vec<Listed>,
        /// What the sections hold beside the listed features (§4.1).
        sections: SectionList,
        /// Length of an unread trailing block after the final word (§4.1).
        unread_tail: Option<usize>,
    },
}

/// The state-word bit of a part function that states it suppressed (§4.3).
const SUPPRESSED_BIT: u32 = 0x10;
/// The state-word bit of a part function that Solid Edge did not apply (§4.3).
const NOT_APPLIED_BIT: u32 = 0x08;
/// The stream that names the feature-tree items (§4.3).
const NAMES_STREAM: &str = "PartsLiteData";
const NAME_UNITS_MAX: usize = 256;

/// The length of the opaque block after the final state word (§4.1).
const OPAQUE_TAIL: usize = 32;
const PROFILE_SET_TAIL: usize = 8;
const PROFILE_SET_TAIL_WITH_WORD: usize = 12;

/// One counted section of the navigator (§4.1).
struct Section {
    kind: u32,
    owner: u32,
    last: u32,
    entries: Vec<(u32, u32)>,
}

mod section_kind {
    pub(super) const FLAT: u32 = 0;
    pub(super) const ORDERED: u32 = 1;
    pub(super) const SYNCHRONOUS: u32 = 2;
}

struct Entries {
    sections: Vec<Section>,
    /// Length of an unread trailing block after the final word (§4.1).
    unread_tail: Option<usize>,
    /// Duplicated profile-set identifier in an 8- or 12-byte tail.
    tail_profile_set: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SectionList {
    last: u32,
    objects: Vec<u32>,
    apart: Vec<u32>,
    flat: usize,
    empty_synchronous: bool,
    built: Option<usize>,
    /// The objects that an entry names again. The first entry stays.
    repeated: Vec<u32>,
}

#[cfg(test)]
pub(crate) fn navigator(cluster: &Cluster<'_>, types: &TypeTable) -> Navigator {
    read_navigator(cluster, types).0
}

fn read_navigator(
    cluster: &Cluster<'_>,
    types: &TypeTable,
) -> (Navigator, bool, Option<&'static str>) {
    let mut candidates = false;
    let mut damaged = false;
    for object in cluster.objects() {
        candidates |= types.class_name(object.form, object.flags) == Some("Feature Navigator View");
        if object
            .bytes
            .get(navigator_prefix::GUID..navigator_prefix::GUID + NAVIGATOR_GUID.len())
            != Some(&NAVIGATOR_GUID[..])
        {
            continue;
        }
        if !names_navigator(object.bytes) {
            continue;
        }
        damaged = true;
        if let Some(entries) = entries(object.bytes) {
            if !valid_entries(cluster, types, &entries) {
                continue;
            }
            let unread_tail = entries.unread_tail;
            let sections = section_list(cluster, types, entries.sections);
            let nav = Navigator::Features {
                last: sections.last,
                listed: listed(cluster, types, &sections.objects),
                sections,
                unread_tail,
            };
            return (nav, false, None);
        }
    }
    if damaged && !types.has_legacy_feature_storage() {
        return (Navigator::Unread, false, None);
    }
    let chain_err = match chain_order(cluster, types) {
        Ok(order) => {
            let groups = part_groups::placed(cluster, types, &order);
            let last = match owner_last_feature(cluster, types) {
                Some(0) => groups.last_feature(order.last().copied().unwrap_or(0)),
                Some(last) => groups.last_feature(last),
                None => 0,
            };
            return (
                Navigator::Features {
                    last,
                    listed: listed_chain(cluster, types, &order, &groups),
                    sections: SectionList {
                        apart: groups.replaced(cluster, types),
                        ..SectionList::default()
                    },
                    unread_tail: None,
                },
                true,
                None,
            );
        }
        Err(reason) => reason,
    };
    let nav = if candidates || damaged {
        Navigator::Unread
    } else {
        Navigator::Absent
    };
    (nav, false, Some(chain_err))
}

/// The last built feature that the part owner states, or 0 where no feature is
/// rolled back (§4.3).
fn owner_last_feature(cluster: &Cluster<'_>, types: &TypeTable) -> Option<u32> {
    use crate::layout::part_owner_rollback;
    const NAME: &[u8] = b"JMTransmigrateAssocFunction\0";
    let mut stated = cluster
        .objects()
        .filter(|object| types.class_name(object.form, object.flags) == Some("CLSID_JMPartOwner"))
        .filter_map(|object| {
            let at = object
                .bytes
                .windows(NAME.len())
                .position(|window| window == NAME)?;
            let word = |after: usize| {
                View::u32_le_at(
                    object.bytes,
                    at.checked_add(NAME.len())?.checked_add(after)?,
                )
            };
            (word(part_owner_rollback::MARKER)? == 16
                && word(part_owner_rollback::FLAGS)? == 0x8000_0000)
                .then(|| word(part_owner_rollback::LAST_FEATURE))?
        });
    let last = stated.next()?;
    stated.next().is_none().then_some(last)
}

/// The features of a predecessor chain: a folder entry for each pattern group
/// of `groups` immediately before its first member, and each mirror group in
/// place of the parts that it created (§4.2).
fn listed_chain(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    order: &[u32],
    groups: &part_groups::Placed,
) -> Vec<Listed> {
    let heads: BTreeMap<u32, (u32, &Vec<u32>)> = groups
        .folders
        .iter()
        .filter_map(|(&group, members)| Some((*members.first()?, (group, members))))
        .collect();
    let mut chain = Vec::new();
    for entry in listed(cluster, types, &groups.replace_copies(order)) {
        if let Some(&(group, members)) = heads.get(&entry.object) {
            chain.push(Listed {
                object: group,
                kind: Kind::Folder(Some(members.clone())),
                suppressed: None,
            });
        }
        chain.push(entry);
    }
    chain
}

pub(crate) fn chain_order(
    cluster: &Cluster<'_>,
    types: &TypeTable,
) -> Result<Vec<u32>, &'static str> {
    let mut predecessors = BTreeMap::new();
    let mut carriers = BTreeMap::new();
    for group in cluster
        .objects()
        .filter(|object| types.class_name(object.form, object.flags) == Some(GROUP_CLASS))
    {
        let candidates = carrier_candidates(cluster, types, &group);
        if candidates.len() > 1 {
            return Err("a group names more than one carrier");
        }
        let Some(carrier) = candidates.into_iter().next() else {
            continue;
        };
        if carriers.insert(carrier, group.id).is_some() {
            return Err("two groups name the same carrier");
        }
    }
    for object in cluster
        .objects()
        .filter(|object| types.class_name(object.form, object.flags) == Some(PART_CLASS))
    {
        let (_, end) = function_span(&object).ok_or("a part function does not read")?;
        let previous = View::u32_le_at(
            object.bytes,
            end.checked_add(crate::layout::feature_predecessor::PREVIOUS)
                .ok_or("the predecessor offset overflows")?,
        )
        .ok_or("a part has no predecessor slot")?;
        predecessors.insert(object.id, previous);
    }
    if predecessors.is_empty() {
        predecessors.extend(constructions(cluster, types).map(|object| {
            (
                object.id,
                construction_predecessor(object.bytes).unwrap_or(0),
            )
        }));
    }
    follow_constructions(cluster, types, &mut predecessors);
    let group_to_carrier: BTreeMap<u32, u32> = carriers
        .iter()
        .map(|(&carrier, &group)| (group, carrier))
        .collect();
    for previous in predecessors.values_mut() {
        if let Some(&carrier) = group_to_carrier.get(previous) {
            *previous = carrier;
        }
    }
    let mut order = placed_chain(&predecessors, &carriers)?;
    order.extend(surface_after(cluster, types, &order));
    Ok(order)
}

fn constructions<'c, 'a>(
    cluster: &'c Cluster<'a>,
    types: &'c TypeTable,
) -> impl Iterator<Item = Object<'a>> + 'c {
    cluster.objects().filter(move |object| {
        types.class_name(object.form, object.flags) == Some(CONSTRUCTION_CLASS)
    })
}

fn surface_after(cluster: &Cluster<'_>, types: &TypeTable, order: &[u32]) -> Option<u32> {
    let last = order.last()?;
    let mut surfaces = constructions(cluster, types)
        .filter(|object| !order.contains(&object.id))
        .filter(|object| {
            crate::construction_features::loft_surface_part(object.bytes) == Some(*last)
        })
        .map(|object| object.id);
    let surface = surfaces.next()?;
    surfaces.next().is_none().then_some(surface)
}

/// Add each construction object that a predecessor link reaches to
/// `predecessors`. A construction object with no readable predecessor slot
/// starts the chain (§4.2).
fn follow_constructions(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    predecessors: &mut BTreeMap<u32, u32>,
) {
    let mut pending: Vec<u32> = predecessors.values().copied().collect();
    while let Some(id) = pending.pop() {
        if predecessors.contains_key(&id) {
            continue;
        }
        let Some(object) = cluster.object_of_class(types, id, CONSTRUCTION_CLASS) else {
            continue;
        };
        let previous = construction_predecessor(object.bytes).unwrap_or(0);
        predecessors.insert(id, previous);
        pending.push(previous);
    }
}

/// The predecessor of a construction object: the slot after its function name
/// (§4.2).
fn construction_predecessor(bytes: &[u8]) -> Option<u32> {
    let (_, end) = construction_function(bytes)?;
    View::u32_le_at(
        bytes,
        end.checked_add(crate::layout::feature_predecessor::PREVIOUS)?,
    )
}

fn chain_assumption(cluster: &Cluster<'_>, types: &TypeTable, listed: &[Listed]) -> String {
    let mut text =
        "feature order uses the predecessor chain and unique mirror or pattern carriers".to_owned();
    if listed
        .iter()
        .any(|entry| matches!(entry.kind, Kind::Construction(_)))
    {
        text.push_str(
            "; the chain passes through construction objects, whose predecessor is read after \
             their function name; one with no readable predecessor starts the chain",
        );
    }
    if listed
        .iter()
        .skip(1)
        .filter_map(|entry| cluster.object(entry.object))
        .any(|object| {
            types.class_name(object.form, object.flags) == Some(CONSTRUCTION_CLASS)
                && crate::construction_features::loft_surface_part(object.bytes).is_some()
        })
    {
        text.push_str("; one lofted construction surface with no predecessor follows the last feature, which its part slot names");
    }
    let grouped = listed
        .iter()
        .filter(|entry| matches!(entry.kind, Kind::Folder(_)))
        .count();
    if grouped > 0 {
        let note = format!(
            "; {grouped} pattern group(s) with no carrier list parts of the chain and are stated \
             as folders over those parts, which keep their own operands"
        );
        text.push_str(&note);
    }
    let mut placed: BTreeSet<u32> = listed.iter().map(|entry| entry.object).collect();
    let mirrors: Vec<Object<'_>> = listed
        .iter()
        .filter(|entry| entry.kind == Kind::Group)
        .filter_map(|entry| cluster.object(entry.object))
        .filter(|group| {
            group_carrier(cluster, types, group).is_none()
                && part_groups::mirror_group(group.bytes).is_some()
        })
        .collect();
    if !mirrors.is_empty() {
        let note = format!(
            "; {} mirror group(s) with no carrier stand in place of the parts that they created",
            mirrors.len()
        );
        text.push_str(&note);
    }
    placed.extend(
        mirrors
            .iter()
            .filter_map(|group| part_groups::result_group(cluster, types, group)),
    );
    let unplaced = cluster
        .objects()
        .filter(|object| {
            matches!(
                types.class_name(object.form, object.flags),
                Some(GROUP_CLASS | CONSTRUCTION_CLASS)
            ) && !placed.contains(&object.id)
        })
        .count();
    if unplaced > 0 {
        let note = format!(
            "; {unplaced} group or construction object(s) have no place in the chain and are not \
             stated"
        );
        text.push_str(&note);
    }
    text
}

fn placed_chain(
    predecessors: &BTreeMap<u32, u32>,
    carriers: &BTreeMap<u32, u32>,
) -> Result<Vec<u32>, &'static str> {
    if carriers.keys().any(|id| !predecessors.contains_key(id)) {
        return Err("a carrier is absent from the predecessor chain");
    }
    ordered_chain(predecessors).map(|order| {
        order
            .into_iter()
            .map(|id| carriers.get(&id).copied().unwrap_or(id))
            .collect()
    })
}

fn ordered_chain(predecessors: &BTreeMap<u32, u32>) -> Result<Vec<u32>, &'static str> {
    if predecessors.is_empty() {
        return Err("the cluster has no part functions");
    }
    if predecessors.contains_key(&0) {
        return Err("a part uses the null object identifier");
    }
    let mut successors = BTreeMap::new();
    for (&object, &previous) in predecessors {
        if previous != 0 && !predecessors.contains_key(&previous) {
            return Err("a predecessor target is absent from the part chain");
        }
        if successors.insert(previous, object).is_some() {
            return Err(if previous == 0 {
                "the chain has more than one root"
            } else {
                "the predecessor chain branches"
            });
        }
    }
    if !successors.contains_key(&0) {
        return Err("the predecessor chain has no root");
    }
    let mut order = Vec::new();
    let mut current = 0;
    while let Some(&next) = successors.get(&current) {
        if order.len() == predecessors.len() {
            return Err("the predecessor chain contains a cycle");
        }
        order.push(next);
        current = next;
    }
    if order.len() != predecessors.len() {
        return Err("the predecessor chain has a disconnected cycle");
    }
    Ok(order)
}

fn is_template_owner(object: &Object<'_>) -> bool {
    const SYNC_COORSYS: &[u8] = b"SYNC_COORSYS\0";
    const SECTION_VIEWS: &[u8] = b"SECTIONVIEWMANAGER\0";
    let Some(end) = View::u32_le_at(object.bytes, 12)
        .and_then(|value| usize::try_from(value).ok())
        .and_then(|length| 16usize.checked_add(length))
    else {
        return false;
    };
    matches!(
        object.bytes.get(16..end),
        Some(SYNC_COORSYS | SECTION_VIEWS)
    )
}

pub(crate) fn has_feature_objects(cluster: &Cluster<'_>, types: &TypeTable) -> bool {
    cluster
        .objects()
        .any(|object| match types.class_name(object.form, object.flags) {
            Some(PART_CLASS | GROUP_CLASS | "PartObject") => true,
            Some(OWNER_CLASS | "JMPartOwner") => !is_template_owner(&object),
            _ => false,
        })
}

/// The next little-endian `u32` of `bytes` at `*at`, advancing past it.
fn word(bytes: &[u8], at: &mut usize) -> Option<u32> {
    let value = View::u32_le_at(bytes, *at)?;
    *at = at.checked_add(4)?;
    Some(value)
}

fn skip_list(bytes: &[u8], at: &mut usize) -> Option<()> {
    *at = crate::counted_span(bytes, *at, 4)?.1;
    Some(())
}

/// Whether the part navigator name stands at its grammar position (§4.1).
/// An object with the navigator GUID and another name, such as an
/// assembly's, is not a part navigator.
fn names_navigator(bytes: &[u8]) -> bool {
    let mut at = navigator_prefix::GUID + NAVIGATOR_GUID.len();
    skip_list(bytes, &mut at)
        .and_then(|()| skip_list(bytes, &mut at))
        .and_then(|()| cadmpeg_core::bytes::take_at(bytes, &mut at, BLOCK_BEFORE_NAME).map(|_| ()))
        .and_then(|()| word(bytes, &mut at))
        .is_some_and(|length| {
            usize::try_from(length).is_ok_and(|length| length == NAVIGATOR_NAME.len())
                && cadmpeg_core::bytes::take_at(bytes, &mut at, NAVIGATOR_NAME.len())
                    == Some(NAVIGATOR_NAME)
        })
}

/// The offset of the section count, after the counted lists and names (§4.1).
fn sections_offset(bytes: &[u8]) -> Option<usize> {
    let mut at = navigator_prefix::GUID.checked_add(NAVIGATOR_GUID.len())?;
    skip_list(bytes, &mut at)?;
    skip_list(bytes, &mut at)?;
    cadmpeg_core::bytes::take_at(bytes, &mut at, BLOCK_BEFORE_NAME)?;
    if !counted_name(bytes, &mut at, NAVIGATOR_NAME) {
        return None;
    }
    let mut solver = at.checked_add(BLOCK_BEFORE_SOLVER)?;
    if counted_name(bytes, &mut solver, SOLVER_NAME) {
        at = solver;
    }
    cadmpeg_core::bytes::take_at(bytes, &mut at, BLOCK_AFTER_NAME)?;
    cadmpeg_core::bytes::take_at(bytes, &mut at, WORDS_BEFORE_SECTIONS)?;
    Some(at)
}

fn counted_name(bytes: &[u8], at: &mut usize, name: &[u8]) -> bool {
    let mut end = *at;
    let counted = word(bytes, &mut end)
        .and_then(|length| usize::try_from(length).ok())
        .is_some_and(|length| length == name.len())
        && bytes
            .get(end..)
            .is_some_and(|bytes| bytes.starts_with(name));
    if counted {
        *at = end + name.len();
    }
    counted
}

fn sections(bytes: &[u8], mut at: usize, count: usize) -> Option<Entries> {
    let mut sections = Vec::new();
    for _ in 0..count {
        let kind = word(bytes, &mut at)?;
        let owner = word(bytes, &mut at)?;
        let last = word(bytes, &mut at)?;
        let (rows, end) = crate::counted_span(bytes, at, 8)?;
        at = end;
        let entries = rows
            .chunks_exact(8)
            .map(|row| {
                Some((
                    View::u32_le_at(row, 0).filter(|&link| link <= 1)?,
                    View::u32_le_at(row, 4)?,
                ))
            })
            .collect::<Option<Vec<_>>>()?;
        sections.push(Section {
            kind,
            owner,
            last,
            entries,
        });
    }
    word(bytes, &mut at)?;
    let tail = bytes.len().checked_sub(at)?;
    let (unread_tail, tail_profile_set) = match tail {
        0 | 4 => (None, None),
        PROFILE_SET_TAIL | PROFILE_SET_TAIL_WITH_WORD => {
            let first = View::u32_le_at(bytes, at)?;
            let second = View::u32_le_at(bytes, at.checked_add(4)?)?;
            if first == 0 || first != second {
                return None;
            }
            (Some(tail), Some(first))
        }
        OPAQUE_TAIL => (Some(OPAQUE_TAIL), None),
        _ => return None,
    };
    Some(Entries {
        sections,
        unread_tail,
        tail_profile_set,
    })
}

fn valid_entries(cluster: &Cluster<'_>, types: &TypeTable, entries: &Entries) -> bool {
    if entries.tail_profile_set.is_some_and(|profile_set| {
        cluster
            .object_of_class(types, profile_set, PROFILE_SET_CLASS)
            .is_none()
    }) {
        return false;
    }
    let [section] = entries.sections.as_slice() else {
        return true;
    };
    section
        .entries
        .iter()
        .enumerate()
        .filter(|(_, &(link, _))| link != 0)
        .all(|(index, &(_, id))| {
            index >= BASE_PLANES
                && cluster.object(id).is_some_and(|object| {
                    match types.class_name(object.form, object.flags) {
                        Some(REGION_PROFILE_CLASS) => true,
                        Some(PART_CLASS) => {
                            function_name(&object).as_deref() == Some(DIRECT_EDIT_FUNCTION)
                        }
                        _ => false,
                    }
                })
        })
}

/// The sections of the navigator (§4.1). A section count that does not agree
/// with the object leaves the first section alone.
fn entries(bytes: &[u8]) -> Option<Entries> {
    let mut at = sections_offset(bytes)?;
    let count = usize::try_from(word(bytes, &mut at)?).ok()?;
    let read = (2..=SECTIONS_MAX)
        .contains(&count)
        .then(|| sections(bytes, at, count))
        .flatten()
        .filter(|read| {
            let mut kinds = BTreeSet::new();
            read.sections.iter().all(|section| {
                matches!(
                    section.kind,
                    section_kind::FLAT | section_kind::ORDERED | section_kind::SYNCHRONOUS
                ) && kinds.insert(section.kind)
            })
        })
        .or_else(|| sections(bytes, at, 1))?;
    read.sections
        .iter()
        .any(|section| section.entries.len() >= BASE_PLANES)
        .then_some(read)
}

/// Whether the section owner `owner` holds no body entry (§4.1).
fn owns_no_body(cluster: &Cluster<'_>, types: &TypeTable, owner: u32) -> bool {
    cluster
        .object_of_class(types, owner, OWNER_CLASS)
        .and_then(|object| View::u32_le_at(object.bytes, part_owner_bodies::ENTRY_COUNT))
        == Some(0)
}

fn section_list(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    mut sections: Vec<Section>,
) -> SectionList {
    let mut list = SectionList::default();
    let mut skipped = Vec::new();
    let mut seen = BTreeSet::new();
    let mut planes = BASE_PLANES;
    if let [section] = sections.as_mut_slice() {
        list.last = section.last;
        for (link, object) in section.entries.drain(..) {
            if planes > 0 {
                planes -= 1;
            } else if link != 0
                && cluster
                    .object_of_class(types, object, REGION_PROFILE_CLASS)
                    .is_some()
            {
                skipped.push((object, list.objects.len()));
                list.apart.push(object);
            } else if seen.insert(object) {
                list.objects.push(object);
            } else {
                skipped.push((object, list.objects.len()));
                list.repeated.push(object);
            }
        }
    } else {
        sections.sort_by_key(|section| section.kind != section_kind::SYNCHRONOUS);
        for section in sections {
            if section.kind == section_kind::FLAT {
                list.apart
                    .extend(section.entries.iter().map(|(_, object)| *object));
                list.flat += section.entries.len();
                continue;
            }
            let empty = section.kind == section_kind::SYNCHRONOUS
                && owns_no_body(cluster, types, section.owner);
            if section.last != 0 {
                list.last = section.last;
            }
            for (link, object) in section.entries {
                let direct_edit = || {
                    cluster
                        .object(object)
                        .and_then(|found| function_name(&found))
                        .is_some_and(|name| name == DIRECT_EDIT_FUNCTION)
                };
                if planes > 0 {
                    planes -= 1;
                } else if link != 0 {
                    skipped.push((object, list.objects.len()));
                    list.apart.push(object);
                } else if empty && direct_edit() {
                    skipped.push((object, list.objects.len()));
                    list.apart.push(object);
                    list.empty_synchronous = true;
                } else if seen.insert(object) {
                    list.objects.push(object);
                } else {
                    skipped.push((object, list.objects.len()));
                    list.repeated.push(object);
                }
            }
        }
    }
    list.built = skipped
        .into_iter()
        .find(|&(object, _)| object == list.last)
        .map(|(_, built)| built);
    list
}

fn unread_form(cluster: &Cluster<'_>) -> String {
    for object in cluster.objects() {
        let bytes = object.bytes;
        if !names_navigator(bytes) {
            continue;
        }
        if entries(bytes).is_some() {
            return "unresolved or duplicate entry form".to_owned();
        }
        if let Some(at) = sections_offset(bytes) {
            return format!(
                "unsupported entry form at object offset {at}, object length {}",
                bytes.len()
            );
        }
    }
    "unresolved or duplicate entry form".to_owned()
}

/// What the state word of a part function states about its result (§4.3).
#[derive(Clone, Copy, PartialEq, Eq)]
enum PartState {
    Applied,
    Suppressed,
    NotApplied,
}

impl PartState {
    /// Whether the feature has no part in the body.
    fn is_inactive(self) -> bool {
        self != Self::Applied
    }
}

/// The state of the `CLSID_JMPart` object `object`.
fn part_state(object: &Object<'_>) -> Option<PartState> {
    let state = View::u32_le_at(object.bytes, function_object::STATE)?;
    Some(if state & SUPPRESSED_BIT != 0 {
        PartState::Suppressed
    } else if state & NOT_APPLIED_BIT != 0 {
        PartState::NotApplied
    } else {
        PartState::Applied
    })
}

/// Charges the listed part functions that Solid Edge did not apply (§4.3).
fn charge_not_applied(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    losses: &mut Vec<LossNote>,
) {
    let count = listed
        .iter()
        .filter_map(|entry| cluster.object(entry.object))
        .filter(|object| {
            types.class_name(object.form, object.flags) == Some(PART_CLASS)
                && part_state(object) == Some(PartState::NotApplied)
        })
        .count();
    if count > 0 {
        losses.push(SolidEdgeLossCode::FeatureNotAppliedAssumed.note(format!(
            "the state word of {count} feature(s) is read as a feature that Solid Edge did not \
             apply; each is stated as suppressed"
        )));
    }
}

fn listed(cluster: &Cluster<'_>, types: &TypeTable, entries: &[u32]) -> Vec<Listed> {
    let mut features = Vec::new();
    for &id in entries {
        let Some((object, class)) = cluster.object(id).and_then(|object| {
            types
                .class_name(object.form, object.flags)
                .map(|class| (object, class))
        }) else {
            features.push(Listed {
                object: id,
                kind: Kind::Unreadable,
                suppressed: None,
            });
            continue;
        };
        let kind = match class {
            PART_CLASS => Kind::Function(function_name(&object)),
            CONSTRUCTION_CLASS => {
                Kind::Construction(construction_function(object.bytes).map(|(name, _)| name))
            }
            GROUP_CLASS => Kind::Group,
            FOLDER_CLASS => Kind::Folder(folder_members(&object)),
            other => Kind::Other(other.to_owned()),
        };
        let suppressed = match class {
            PART_CLASS => part_state(&object).map(PartState::is_inactive),
            CONSTRUCTION_CLASS => View::u32_le_at(object.bytes, construction_object::STATE)
                .map(|state| state & SUPPRESSED_BIT != 0),
            GROUP_CLASS => View::u32_le_at(object.bytes, group_feature_object::SUPPRESSED)
                .and_then(|state| match state {
                    0 => Some(false),
                    1 => Some(true),
                    _ => None,
                }),
            _ => None,
        };
        features.push(Listed {
            object: id,
            kind,
            suppressed,
        });
    }
    features
}

/// The member object identifiers of a `CLSID_JMFeatureGroup` object (§4.3): a
/// `u32` count and that many pairs of the `u32` value 1 and an identifier.
fn folder_members(object: &Object<'_>) -> Option<Vec<u32>> {
    let bytes = object.bytes;
    crate::counted_span(bytes, folder_object::MEMBER_COUNT, 8)?
        .0
        .chunks_exact(8)
        .map(|pair| {
            (View::u32_le_at(pair, 0)? == 1)
                .then(|| View::u32_le_at(pair, 4))
                .flatten()
        })
        .collect()
}

fn function_family(function: &str) -> Option<OperationFamily> {
    Some(match function {
        "JMProtrusionFunction" | "JMCutoutFunction" | SHEET_CUTOUT_FUNCTION => {
            OperationFamily::Extrude
        }
        "JMRevolvedProtrusionFunction" | "JMRevolvedCutoutFunction" => OperationFamily::Revolve,
        "JMMultiSweepProtrusionFunction" | "JMMultiSweepCutoutFunction" => OperationFamily::Sweep,
        "JMHelixProtrusionFunction" | "JMHelixCutoutFunction" => OperationFamily::HelicalSweep,
        "JMLoftedProtrusionFunction" | "JMLoftedCutoutFunction" => OperationFamily::Loft,
        "JMScaleBodyFunction" => OperationFamily::TransformBodies,
        "JMMultibodyBooleanFunction" => OperationFamily::Combine,
        "JMRibAssocFunction" => OperationFamily::Rib,
        "JMAddDraftAssocFuntionEx" => OperationFamily::Draft,
        "SEMoveFaceAssocFunction" => OperationFamily::MoveFaces,
        "JMHoleFunction" => OperationFamily::Hole,
        "JMThreadFunction" => OperationFamily::Thread,
        "JMRoundFunction" => OperationFamily::Fillet,
        "JMChamferFunction" => OperationFamily::Chamfer,
        "JMThinwallAssocFunctionNew" => OperationFamily::Shell,
        "JMBaseTabFunction"
        | "JMTabFunction"
        | "JMInsertBendFunction"
        | "JMFlangeFunction"
        | "JMMultiFlangeFunction"
        | "JMBaseContourFlangeFunction"
        | crate::sketches::LOFTED_FLANGE_FUNCTION
        | "JMContourFlangeFunction"
        | "JMHemAssocFunction"
        | "JMUnfoldFunction"
        | "JMRefoldFunction" => OperationFamily::SheetMetal,
        _ => return None,
    })
}

fn operation(kind: &Kind) -> Option<(FeatureOperation, Option<String>)> {
    let family = match kind {
        Kind::Group => Some(OperationFamily::Pattern),
        Kind::Other(class) if class == "CLSID_JProfile" => Some(OperationFamily::Sketch),
        Kind::Function(Some(function)) => function_family(function),
        Kind::Other(class)
            if class == "ReferencePlaneObject" || class == crate::feature_list::CSYS_CLASS =>
        {
            Some(OperationFamily::Datum)
        }
        Kind::Construction(Some(function)) if function == EXTRUDE_FUNCTION => {
            Some(OperationFamily::Extrude)
        }
        Kind::Construction(Some(function))
            if function == crate::feature_list::LOFT_SURFACE_FUNCTION =>
        {
            Some(OperationFamily::Loft)
        }
        Kind::Construction(Some(function)) if function == INTERSECTION_FUNCTION => {
            Some(OperationFamily::Curve)
        }
        Kind::Construction(Some(function))
            if function == crate::spatial_sketch::CURVE_BY_TABLE_FUNCTION
                || function == "SEDerivedCurveAssocFunction" =>
        {
            Some(OperationFamily::Curve)
        }
        Kind::Construction(Some(function)) if function == "SEFaceOffsetAssocFunction" => {
            Some(OperationFamily::Offset)
        }
        Kind::Construction(Some(function)) if function == "JMCopySurfaceAssocFunc" => {
            Some(OperationFamily::Extract)
        }
        Kind::Construction(Some(function))
            if function == crate::spatial_sketch::SKETCH_3D_FUNCTION =>
        {
            Some(OperationFamily::SpatialSketch)
        }
        Kind::Function(None) | Kind::Construction(_) | Kind::Other(_) => None,
        Kind::Folder(_) | Kind::Unreadable => return None,
    };
    if let Some(family) = family {
        return Some((FeatureOperation::unresolved(family), None));
    }
    let name = match kind {
        Kind::Function(Some(function)) => function.as_str(),
        Kind::Function(None) => PART_CLASS,
        Kind::Construction(_) => CONSTRUCTION_CLASS,
        Kind::Other(class) => class.as_str(),
        Kind::Group | Kind::Folder(_) | Kind::Unreadable => return None,
    };
    Some((native(name, BTreeMap::new())?, Some(name.to_owned())))
}

struct Timeline {
    features: Vec<Feature>,
    folders: Vec<Folder>,
    objects: Vec<u32>,
}

fn folder_run(members: &[u32], index: &BTreeMap<u32, u32>, name: Option<String>) -> Option<Folder> {
    let mut first = None;
    let mut previous: Option<u32> = None;
    for member in members {
        let at = *index.get(member)?;
        if let Some(previous) = previous {
            if previous.checked_add(1)? != at {
                return None;
            }
        } else {
            first = Some(at);
        }
        previous = Some(at);
    }
    Some(Folder {
        name,
        ..Folder::new(first?, previous?)
    })
}

fn timeline(
    listed: &[Listed],
    names: &BTreeMap<u32, String>,
    losses: &mut Vec<LossNote>,
) -> Option<Timeline> {
    let mut features = Vec::new();
    let mut objects = Vec::new();
    let mut index = BTreeMap::new();
    let mut unread_state = 0_usize;
    for entry in listed
        .iter()
        .filter(|entry| !matches!(entry.kind, Kind::Folder(_)))
    {
        if entry.kind == Kind::Unreadable {
            losses.push(SolidEdgeLossCode::FeatureStorageUnread.note(format!(
                "listed feature object {:#x} does not read; it is not stated",
                entry.object
            )));
            continue;
        }
        let (operation, unmapped) = operation(&entry.kind)?;
        if let Some(name) = unmapped.filter(|name| {
            !matches!(
                name.as_str(),
                "JMPartCopyFunction" | "JMCloseCornerAssocFunction"
            ) && !crate::stored_body::is_handled(&entry.kind)
        }) {
            losses.push(SolidEdgeLossCode::FeatureKindUnknown.note(format!(
                "feature object {:#x} is of kind {name}, which has no operation family; it is \
                 stated as a native operation",
                entry.object
            )));
        }
        if entry.suppressed.is_none() {
            unread_state += 1;
        }
        objects.push(entry.object);
        index.insert(entry.object, u32::try_from(features.len()).ok()?);
        features.push(Feature {
            suppressed: entry.suppressed.map(Dimension::Literal),
            ..Feature::new(feature_id(entry.object), FeatureDefinition::new(operation))
        });
    }
    let mut folders: Vec<Folder> = Vec::new();
    let mut unnamed_folder = false;
    for entry in listed {
        let Kind::Folder(members) = &entry.kind else {
            continue;
        };
        let name = names.get(&entry.object).cloned();
        unnamed_folder |= name.is_none();
        match members
            .as_deref()
            .and_then(|members| folder_run(members, &index, name))
        {
            Some(folder) if folders.iter().any(|stated| stated.crosses(&folder)) => {
                losses.push(SolidEdgeLossCode::FeatureFolderUnread.note(format!(
                    "folder object {:#x} overlaps an earlier folder without nesting; it is not \
                     stated",
                    entry.object
                )));
            }
            Some(folder) => folders.push(folder),
            None => losses.push(SolidEdgeLossCode::FeatureFolderUnread.note(format!(
                "folder object {:#x} does not list a run of consecutive features; it is not stated",
                entry.object
            ))),
        }
    }
    if unnamed_folder {
        losses.push(
            SolidEdgeLossCode::FeatureFolderNameUnread
                .note("the name of a feature-tree folder is not stated by the document"),
        );
    }
    if unread_state > 0 {
        losses.push(SolidEdgeLossCode::FeatureSuppressionUnread.note(format!(
            "the suppressed state of {unread_state} feature(s) is not read"
        )));
    }
    Some(Timeline {
        features,
        folders,
        objects,
    })
}

/// The names of the feature-tree items that the `PartsLiteData` stream states
/// for the objects `wanted` (§4.3). A record is a `u32` count `n`, `n` UTF-16LE
/// code units ending with a zero unit, and the `u32` identifier of the item's
/// object. An object that two records name differently has no name.
fn item_names(bytes: &[u8], wanted: &BTreeSet<u32>) -> BTreeMap<u32, String> {
    let mut names = HashMap::new();
    for at in 0..bytes.len() {
        let Some((text, end)) = crate::counted_span(bytes, at, 2)
            .filter(|(text, _)| (2..=NAME_UNITS_MAX).contains(&(text.len() / 2)))
        else {
            continue;
        };
        let Some(id) = View::u32_le_at(bytes, end).filter(|id| wanted.contains(id)) else {
            continue;
        };
        let Some(name) = cadmpeg_core::decode::utf16le(text)
            .and_then(|text| text.strip_suffix('\0').map(str::to_owned))
        else {
            continue;
        };
        if name.chars().any(char::is_control) {
            continue;
        }
        insert_consistent(&mut names, id, name);
    }
    names
        .into_iter()
        .filter_map(|(id, name)| Some((id, name?)))
        .collect()
}

fn object_positions(objects: &[u32]) -> BTreeMap<u32, usize> {
    objects
        .iter()
        .enumerate()
        .rev()
        .map(|(index, &id)| (id, index))
        .collect()
}

fn members_built(
    built: usize,
    positions: &BTreeMap<u32, usize>,
    listed: &[Listed],
    members: usize,
) -> usize {
    listed
        .iter()
        .skip(built)
        .find_map(|entry| positions.get(&entry.object).copied())
        .unwrap_or(members)
}

fn members_through(
    last: u32,
    positions: &BTreeMap<u32, usize>,
    listed: &[Listed],
    members: usize,
    losses: &mut Vec<LossNote>,
) -> Option<usize> {
    if let Some(at) = positions.get(&last) {
        return Some(at + 1);
    }
    if let Some((at, entry)) = listed
        .iter()
        .enumerate()
        .find(|(_, entry)| entry.object == last)
    {
        match &entry.kind {
            Kind::Folder(folder_members) => {
                if let Some(last_pos) = folder_members
                    .as_deref()
                    .into_iter()
                    .flatten()
                    .filter_map(|member| positions.get(member).copied())
                    .max()
                {
                    return Some(last_pos + 1);
                }
                return Some(members_built(at + 1, positions, listed, members));
            }
            Kind::Unreadable => {
                losses.push(SolidEdgeLossCode::FeatureRollbackUnread.note(format!(
                    "the navigator's last feature {last:#x} was not decoded; rollback uses the next decoded feature in navigator order"
                )));
                return Some(members_built(at + 1, positions, listed, members));
            }
            _ => {}
        }
    }
    losses.push(SolidEdgeLossCode::FeatureRollbackUnread.note(format!(
        "the navigator's last feature {last:#x} is not a decoded feature; the timeline \
         states no rollback position"
    )));
    None
}

/// Give each current state of the document the bodies of the root
/// definition: the stored bodies are the state at the rollback position. The
/// other bodies of the root scope are unproduced (§5.5 of CADIR).
pub(crate) fn state_current_bodies(ir: &mut CadIr) {
    let Some(root) = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
    else {
        return;
    };
    let definition = root.id.clone();
    let bodies = root.bodies.clone();
    for current in ir
        .design
        .scopes
        .iter_mut()
        .flat_map(|scope| &mut scope.current)
    {
        current.bodies.clone_from(&bodies);
    }
    let scopes = &ir.design.scopes;
    let Some(index) = scopes
        .iter()
        .position(|scope| scope.definition == definition)
    else {
        return;
    };
    let mut unproduced = ir.unproduced_bodies(&scopes[index]);
    if scopes[index].unstated.is_some() {
        for body in &bodies {
            unproduced.remove(body);
        }
    }
    ir.design.scopes[index].unproduced = unproduced;
    ir.separate_unproduced_bodies();
}

fn charge_assembly_copy_reading(ir: &CadIr, losses: &mut Vec<LossNote>) {
    for feature in &ir.design.features {
        let FeatureOperation::MirrorComponents(mirror) = &feature.definition.operation else {
            continue;
        };
        if mirror
            .source_settings
            .contains_key(&cadmpeg_ir::codec_name!(
                "solidedge:inferred-result-objects"
            ))
        {
            losses.push(SolidEdgeLossCode::AssemblyCopyAssumed.note(format!(
                "assembly mirror {} infers the reversal of a result from the seed and result placements, because its external reference does not read",
                feature.id,
            )));
        }
        if mirror
            .source_settings
            .contains_key(&cadmpeg_ir::codec_name!(
                "solidedge:unstated-pivot-result-objects"
            ))
            || mirror
                .source_settings
                .contains_key(&cadmpeg_ir::codec_name!("solidedge:native-seed-objects"))
            || mirror
                .source_settings
                .contains_key(&cadmpeg_ir::codec_name!("solidedge:native-result-objects"))
        {
            losses.push(SolidEdgeLossCode::AssemblyCopyOperandsPending.note(format!(
                "assembly mirror {} leaves a reversal pivot, linked seed identifiers or unread results native",
                feature.id,
            )));
        }
    }
}

fn assembly_copies(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    definition: &ProductDefinitionId,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let already_projected: BTreeSet<FeatureId> =
        ir.design.features.iter().map(|f| f.id.clone()).collect();
    let listed: Vec<_> = cluster
        .objects()
        .filter(|object| {
            types.class_name(object.form, object.flags) == Some("CLSID_JAssemblyCopyFeature")
                && !already_projected.contains(&feature_id(object.id))
        })
        .map(|object| Listed {
            object: object.id,
            kind: Kind::Other("CLSID_JAssemblyCopyFeature".into()),
            suppressed: None,
        })
        .collect();
    let Some(Timeline { mut features, .. }) = timeline(&listed, &BTreeMap::new(), losses) else {
        return;
    };
    if features.is_empty() {
        return;
    }
    let objects = listed
        .iter()
        .map(|entry| (feature_id(entry.object), entry.object))
        .collect::<BTreeMap<_, _>>();
    for feature in &mut features {
        let Some(object) = objects.get(&feature.id).and_then(|&id| cluster.object(id)) else {
            continue;
        };
        let Some((name, reference, plane)) = copy_header(object.bytes) else {
            feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
            losses.push(
                SolidEdgeLossCode::AssemblyCopyHeaderUnread.note(
                    "an assembly copy header does not read; its name and links are not stated",
                ),
            );
            continue;
        };
        feature.name = Some(name);
        if let FeatureOperation::Native { native_options, .. } = &mut feature.definition.operation {
            for (key, value) in [
                ("copy-reference-object", reference),
                ("mirror-plane-object", plane),
            ] {
                if let Some(key) = CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), key) {
                    native_options.insert(
                        key,
                        NativeOption::Integer(Dimension::Literal(i64::from(value))),
                    );
                }
            }
        }
    }
    let id = ContainerId::from(cadmpeg_ir::ids::Identity::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "container"),
        cadmpeg_ir::identity_key!("assembly-copies"),
    ));
    ir.add_scope_group(definition, id, features);
    losses.push(SolidEdgeLossCode::AssemblyCopyOperandsPending.note("assembly copy definitions retain native object links; source selection and reversal are not decoded"));
}

fn copy_header(bytes: &[u8]) -> Option<(String, u32, u32)> {
    use crate::layout::{assembly_copy_header as header, assembly_copy_links as links};
    let (name, end) = crate::counted_utf16(bytes, header::NAME_UNITS)?;
    Some((
        name,
        View::u32_le_at(bytes, end.checked_add(links::REFERENCE)?)?,
        View::u32_le_at(bytes, end.checked_add(links::PLANE)?)?,
    ))
}

pub(super) fn dummy_fast_carrier(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    group: &Object<'_>,
) -> Option<u32> {
    let crate::patterns::DummyFastPattern::Slots { carrier, .. } =
        crate::patterns::dummy_fast_pattern(group)
    else {
        return None;
    };
    cluster
        .object_of_class(types, carrier, PART_CLASS)
        .map(|_| carrier)
}

/// Expand each listed `JMUserDefinedPatternFunction` multi-hole group whose
/// child `JMHoleFunction` parts are all distinct, unlisted, and reachable along
/// the predecessor chain into a `Kind::Folder` followed by its child hole
/// entries (§8.3). Returns the updated rollback target and feature list.
fn expand_hole_groups(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    mut last: u32,
    mut built: Option<usize>,
    mut listed: Vec<Listed>,
) -> (u32, Option<usize>, Vec<Listed>) {
    let mut listed_ids: BTreeSet<u32> = listed.iter().map(|entry| entry.object).collect();
    let mut chain: BTreeSet<u32> = listed_ids.clone();
    for entry in &listed {
        if entry.kind != Kind::Group {
            continue;
        }
        if let Some(group) = cluster.object(entry.object) {
            if let Some(carrier) = dummy_fast_carrier(cluster, types, &group) {
                chain.insert(carrier);
            }
        }
    }
    let mut expanded_members: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    loop {
        let mut changed = false;
        let built_at_pass = built;
        let mut next = Vec::with_capacity(listed.len());
        for (orig_idx, entry) in listed.into_iter().enumerate() {
            if entry.kind != Kind::Group {
                next.push(entry);
                continue;
            }
            let Some(group) = cluster.object(entry.object) else {
                next.push(entry);
                continue;
            };
            let Some(hole_ids) =
                crate::patterns::user_defined_hole_group_parts(cluster, types, &group)
            else {
                next.push(entry);
                continue;
            };
            let mut distinct = BTreeSet::new();
            let mut parts_map = BTreeMap::new();
            let ready = hole_ids.iter().all(|&hole_id| {
                !listed_ids.contains(&hole_id)
                    && distinct.insert(hole_id)
                    && cluster
                        .object(hole_id)
                        .and_then(|part| unlisted::predecessor(&part))
                        .is_some_and(|prev| {
                            parts_map.insert(hole_id, prev);
                            true
                        })
            });
            if !ready || unlisted::reachable_atomic(&parts_map, &chain).is_none() {
                next.push(entry);
                continue;
            }
            changed = true;
            if last == entry.object {
                last = *hole_ids.last().unwrap_or(&entry.object);
            }
            if let (Some(limit), Some(current)) = (built_at_pass, built) {
                if orig_idx < limit {
                    built = current.checked_add(hole_ids.len());
                }
            }
            listed_ids.extend(hole_ids.iter().copied());
            chain.extend(hole_ids.iter().copied());
            expanded_members.insert(entry.object, hole_ids.clone());
            next.push(Listed {
                object: entry.object,
                kind: Kind::Folder(Some(hole_ids.clone())),
                suppressed: None,
            });
            for hole_id in hole_ids {
                let suppressed = if entry.suppressed == Some(true) {
                    Some(true)
                } else {
                    cluster
                        .object(hole_id)
                        .and_then(|part| part_state(&part))
                        .map(PartState::is_inactive)
                };
                next.push(Listed {
                    object: hole_id,
                    kind: Kind::Function(Some(crate::patterns::HOLE_FUNCTION.to_owned())),
                    suppressed,
                });
            }
        }
        listed = next;
        if !changed {
            break;
        }
    }
    if !expanded_members.is_empty() {
        for entry in &mut listed {
            if let Kind::Folder(Some(members)) = &mut entry.kind {
                if !expanded_members.contains_key(&entry.object) {
                    loop {
                        if !members.iter().any(|id| expanded_members.contains_key(id)) {
                            break;
                        }
                        let mut seen = BTreeSet::new();
                        let mut rewritten = Vec::with_capacity(members.len());
                        for id in members.drain(..) {
                            if let Some(children) = expanded_members.get(&id) {
                                if seen.insert(id) {
                                    rewritten.extend(children.iter().copied());
                                }
                            } else {
                                rewritten.push(id);
                            }
                        }
                        *members = rewritten;
                        if !seen.is_empty() && members.iter().any(|id| seen.contains(id)) {
                            break;
                        }
                    }
                }
            }
        }
    }
    (last, built, listed)
}

pub(crate) fn project<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &DocStreams<'_, 'a>,
    psm: (&Cluster<'a>, &TypeTable),
    definition: &ProductDefinitionId,
    stored: &crate::brep::StoredBodies,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<crate::face_names::ProducerLinks, CodecError> {
    let (cluster, types) = psm;
    charge_assembly_copy_reading(ir, losses);
    if types.finite_relations() > 0 {
        losses.push(SolidEdgeLossCode::FeatureTypeRelationUnread.note(format!(
            "{} type declaration(s) store a finite relation word; the class relationship it \
             selects is not read",
            types.finite_relations()
        )));
    }
    let (nav, chain_used, chain_err) = read_navigator(cluster, types);
    let (last, listed, apart, built) = match nav {
        Navigator::Features {
            last,
            listed,
            sections,
            unread_tail,
        } => {
            if sections.flat > 0 {
                losses.push(SolidEdgeLossCode::FeatureFlatSectionUnread.note(format!(
                    "the feature navigator has a flat-pattern section of {} entries; the flat \
                     pattern is not transferred",
                    sections.flat
                )));
            }
            if sections.empty_synchronous {
                losses.push(SolidEdgeLossCode::FeatureSynchronousEmptyAssumed.note(
                    "the owner of the synchronous section holds no body entry; the section is \
                     read as empty and its direct-edit feature is not stated",
                ));
            }
            if let Some(first) = sections.repeated.first() {
                losses.push(SolidEdgeLossCode::FeatureStorageUnread.note(format!(
                    "the feature navigator repeats {} entry or entries, the first of object \
                     {first:#x}; the first entry of each object is kept",
                    sections.repeated.len()
                )));
            }
            if let Some(tail) = unread_tail {
                losses.push(SolidEdgeLossCode::FeatureNavigatorTailUnread.note(format!(
                    "the feature navigator ends with a {tail}-byte block that is not read; \
                     the feature order is transferred"
                )));
            }
            let (last, built, listed) =
                expand_hole_groups(cluster, types, last, sections.built, listed);
            (last, listed, sections.apart, built)
        }
        Navigator::Absent => {
            assembly_copies(cluster, types, definition, ir, losses);
            if has_feature_objects(cluster, types) {
                losses.push(SolidEdgeLossCode::FeatureNavigatorAbsent.note(
                    "the document has feature objects and no part feature navigator; the feature \
                     order is not transferred",
                ));
            }
            return Ok(crate::face_names::ProducerLinks::default());
        }
        Navigator::Unread => {
            losses.push(SolidEdgeLossCode::FeatureStorageUnread.note(format!(
                "the feature navigator does not parse ({}); the feature order is not transferred",
                if types.has_legacy_feature_storage() {
                    chain_err
                        .unwrap_or("the listed chain does not read")
                        .to_owned()
                } else {
                    unread_form(cluster)
                },
            )));
            return Ok(crate::face_names::ProducerLinks::default());
        }
    };
    if chain_used {
        losses.push(
            SolidEdgeLossCode::FeatureChainAssumed.note(chain_assumption(cluster, types, &listed)),
        );
    }
    if types.has_legacy_feature_storage() || holds_assumed_class(cluster, types, |_| true) {
        charge_legacy_operands(losses);
    }
    unlisted::charge(cluster, types, &listed, &apart, stored.design, losses);
    charge_not_applied(cluster, types, &listed, losses);
    let mut notes = Vec::new();
    let wanted: BTreeSet<u32> = listed
        .iter()
        .filter(|entry| matches!(entry.kind, Kind::Folder(_)))
        .map(|entry| entry.object)
        .collect();
    let mut names = BTreeMap::new();
    let mut design_entries = DesignEntries::Absent;
    if let Some(entry) = snapshot.stream(NAMES_STREAM) {
        match snapshot.open_bounded(ctx, entry)? {
            Ok(stream) => {
                if !wanted.is_empty() {
                    names = item_names(stream.window(), &wanted);
                }
                design_entries = crate::parts_lite::design_entries(stream.window());
            }
            Err(reason) => {
                losses.push(
                    SolidEdgeLossCode::FeatureStorageUnread
                        .note(format!("{reason}; no folder name is read")),
                );
                design_entries = DesignEntries::Unproved;
            }
        }
    }
    let Some(Timeline {
        features,
        folders,
        objects,
    }) = timeline(&listed, &names, &mut notes)
    else {
        losses.push(
            SolidEdgeLossCode::FeatureStorageUnread.note(
                "a listed feature has no readable kind; the feature order is not transferred",
            ),
        );
        return Ok(crate::face_names::ProducerLinks::default());
    };
    losses.extend(notes);
    if features.is_empty() {
        if !listed.is_empty() {
            losses.push(
                SolidEdgeLossCode::FeatureStorageUnread
                    .note("the navigator lists items, but the listed items state no feature"),
            );
        }
        return Ok(crate::face_names::ProducerLinks::default());
    }
    let members: Vec<Member> = features
        .iter()
        .map(|feature| Member::Feature(feature.id.clone()))
        .collect();
    let positions = object_positions(&objects);
    let built = match built {
        Some(built) => Some(members_built(built, &positions, &listed, members.len())),
        None => members_through(last, &positions, &listed, members.len(), losses),
    };
    let id = container_id();
    let (rollback, at) = Rollback::built_through(&id, &members, built);
    let targets_at_end = matches!(rollback, Some(Rollback::End));
    ir.add_scope_timeline(definition, id, features, folders, rollback);
    ir.scope_entry(definition)
        .current
        .push(CurrentState::new(at, EvaluationStatus::Current));
    let later = crate::sketches::project(ctx, cluster, types, &listed, ir, losses)?;
    part_copy::project(ctx, snapshot, cluster, types, &listed, ir, losses)?;
    crate::stored_body::project(cluster, types, &listed, &stored.keys, ir, losses);
    let mut axes = crate::axis_source::AxisSources::new(ctx, cluster, types, &listed);
    crate::extents::project(cluster, types, &listed, &stored.keys, &mut axes, ir, losses);
    crate::sweeps::project(cluster, types, &listed, ir, losses);
    crate::helix::project(cluster, types, &listed, &mut axes, ir, losses);
    crate::sketches::note_unread_proxies(&later.unused_proxies, axes.proxies(), losses);
    crate::sheet_metal::project_base_tabs(cluster, types, &listed, ir, losses);
    crate::sheet_metal::project_tabs(cluster, types, &listed, ir, losses);
    crate::sheet_metal::project_insert_bends(cluster, types, &listed, ir, losses);
    crate::sheet_metal::flange::project(cluster, types, &listed, ir, losses);
    crate::sheet_metal::hem::project(cluster, types, &listed, ir, losses);
    let sheet_variables = crate::sheet_metal::document_variables(ctx, snapshot, losses)?;
    crate::sheet_metal::contour::project(cluster, types, &listed, &sheet_variables, ir, losses);
    crate::sheet_metal::attached_contour::project(
        cluster,
        types,
        &listed,
        &sheet_variables,
        ir,
        losses,
    );
    crate::sheet_metal::unfold::project(cluster, types, &listed, ir, losses);
    crate::sheet_metal::corner::project(cluster, types, &listed, ir, losses);
    crate::sheet_metal::lofted::project(cluster, types, &listed, ir, losses);
    crate::lofts::project(cluster, types, &listed, ir, losses);
    crate::extents::create_first_body(&listed, ir);
    crate::dressup::project(cluster, types, &listed, ir, losses);
    crate::dressup::hole_diameters::charge_unstated(
        cluster,
        types,
        &listed,
        &later.hole_diameters,
        ir,
        losses,
    );
    crate::thread::project(cluster, types, &listed, ir, losses);
    crate::draft_move::project(cluster, types, &listed, ir, losses);
    crate::construction_features::project(cluster, types, &listed, ir, losses);
    crate::spatial_sketch::project(ctx, cluster, types, &listed, ir, losses)?;
    crate::reference_planes::project(cluster, types, &listed, ir, losses);
    crate::coord_system::project(cluster, types, &listed, ir, losses);
    crate::combine::project(cluster, types, &listed, ir, losses);
    crate::scale::project(cluster, types, &listed, &stored.keys, ir, losses);
    let mut producer_links = crate::patterns::project(cluster, types, &listed, ir, losses);
    if targets_at_end && crate::face_names::sole_stored_body_owner(ir).is_some() {
        for object in cluster.objects() {
            if types.class_name(object.form, object.flags) == Some("CLSID_JFaceSet") {
                producer_links.insert_face_set(object.id);
            }
        }
    }
    crate::sketches::name_untyped_profiles(cluster, types, &listed, ir);
    if targets_at_end {
        let records = crate::body_records::body_records(cluster, types).unwrap_or_default();
        part_copy::state_bodies(&listed, &records, &stored.keys, ir, losses);
        let constructions = crate::body_records::recorded_bodies(
            cluster,
            types,
            crate::body_records::KIND_CONSTRUCTION,
        )
        .unwrap_or_default();
        crate::construction_features::state_result_bodies(
            &listed,
            &constructions,
            &stored.keys,
            ir,
            losses,
        );
        let one_design_body = match design_entries {
            DesignEntries::Sole => true,
            DesignEntries::Absent => stored.sole,
            DesignEntries::Unproved => false,
        };
        let record = crate::body_records::sole_design_body(cluster, types);
        crate::body_targets::project(
            &listed,
            record.as_ref(),
            &records,
            one_design_body,
            ir,
            losses,
        );
        if !one_design_body {
            crate::body_targets::recorded::project(cluster, types, &listed, ir, losses);
        } else if crate::body_records::older::stores_no_record(cluster, types) {
            crate::body_targets::unrecorded::project(&listed, ir, losses);
        }
    }
    let pending = ir
        .design
        .features
        .iter()
        .filter(|feature| {
            matches!(
                feature.definition.operation,
                FeatureOperation::Unresolved { .. } | FeatureOperation::Native { .. }
            )
        })
        .count();
    if pending > 0 {
        losses.push(SolidEdgeLossCode::FeatureOperandsPending.note(format!(
            "the operands of {pending} feature(s) are not decoded; each states its operation \
             family only"
        )));
    }
    Ok(producer_links)
}

#[cfg(test)]
mod tests;
