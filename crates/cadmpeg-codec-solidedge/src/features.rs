// SPDX-License-Identifier: Apache-2.0
//! The ordered feature tree of a document (`docs/formats/solidedge.md` §4),
//! projected as one timeline of features that state their operation family
//! and no operands.

pub(crate) mod part_copy;
pub(crate) mod part_groups;
mod unlisted;

use std::collections::{BTreeMap, BTreeSet};

use crate::container::DocStreams;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::container::{Container, Folder, OrderedKind, Rollback, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::Storage;
use cadmpeg_ir::report::loss::LossNote;

use crate::construction_features::{EXTRUDE_FUNCTION, INTERSECTION_FUNCTION};
use crate::layout::{
    folder_object, function_object, group_feature_object, navigator_prefix, part_owner_bodies,
};
use crate::loss::SolidEdgeLossCode;
use crate::parts_lite::DesignEntries;
use crate::psm::{open_cluster_maps, Cluster, Object, TypeTable, TYPE_TABLE_STREAM};

/// The class of a feature stored as a part function.
const PART_CLASS: &str = "CLSID_JMPart";
/// The class of a feature stored as a mirror copy or pattern.
pub(crate) const GROUP_CLASS: &str = "CLSID_JMGroup";
/// The class of a feature-tree folder.
const FOLDER_CLASS: &str = "CLSID_JMFeatureGroup";
/// The class of a feature that creates a construction body.
const CONSTRUCTION_CLASS: &str = "CLSID_JMConstruction";
/// The class of the object that owns the part's features.
const OWNER_CLASS: &str = "CLSID_JMPartOwner";

/// The navigator's class GUID in the GUID byte order of the type table:
/// the first three groups little-endian.
const NAVIGATOR_GUID: [u8; 16] = [
    0x50, 0x6D, 0xF6, 0x44, 0xD1, 0x4D, 0xCE, 0x11, 0xBF, 0x4E, 0x08, 0x00, 0x36, 0x01, 0xC7, 0x2A,
];
/// The bytes of each constant block of the navigator, before and after the
/// navigator name.
const BLOCK_BEFORE_NAME: usize = 147;
const BLOCK_AFTER_NAME: usize = 68;
/// The navigator name with its length word's count: the name and one zero
/// byte.
const NAVIGATOR_NAME: &[u8] = b"JMFeatureNavigatorPartModified\0";
/// The name of the second function record of a navigator, with its zero byte, and
/// the bytes between the two names without the count word.
const SOLVER_NAME: &[u8] = b"SEPartSolveFunction\0";
const BLOCK_BEFORE_SOLVER: usize = 115;
/// The bytes before the section count.
const WORDS_BEFORE_SECTIONS: usize = 8;
/// The entries that are the three base reference planes.
const BASE_PLANES: usize = 3;
/// The most sections of a navigator: synchronous, ordered and flat pattern.
const SECTIONS_MAX: usize = 3;
/// The function of a cutout in a sheet-metal part, which the decoder reads as a
/// cutout by assumption (§6.1).
pub(crate) const SHEET_CUTOUT_FUNCTION: &str = "JMSheetMetalCutoutFunction";
/// The function of the feature that holds the synchronous edits.
const DIRECT_EDIT_FUNCTION: &str = "SEDirectEditFeatureAssocFunc";
/// The class of a derived sketch region listed with link word 1.
const REGION_PROFILE_CLASS: &str = "CLSID_SERegionProfile";
/// The class of a profile set named in a navigator tail.
const PROFILE_SET_CLASS: &str = "CLSID_JProfileSet";

/// The result of reading the feature navigator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Navigator {
    /// No cluster-0 object is a part feature navigator.
    Absent,
    /// A navigator object exists and does not parse, or names an object the
    /// cluster does not hold.
    Unread,
    /// The navigator's last-feature identifier and the features in
    /// feature-tree order.
    Features {
        last: u32,
        listed: Vec<Listed>,
        /// What the sections hold beside the listed features (§4.1).
        sections: SectionList,
        /// Length of an unread trailing block after the final word (§4.1).
        unread_tail: Option<usize>,
    },
}

/// One listed feature: its object and what its class states of its kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listed {
    pub(crate) object: u32,
    pub(crate) kind: Kind,
    /// Whether the feature is suppressed; `None` for a class that states no
    /// state word and for an unreadable one.
    pub(crate) suppressed: Option<bool>,
}

/// The state-word bit of a part function that states it suppressed (§4.3).
const SUPPRESSED_BIT: u32 = 0x10;
/// The stream that names the feature-tree items (§4.3).
const NAMES_STREAM: &str = "PartsLiteData";
/// The most name code units a name record can state, with its zero.
const NAME_UNITS_MAX: usize = 256;

/// The length of the opaque block after the final state word (§4.1).
const OPAQUE_TAIL: usize = 32;
/// The length of a navigator tail holding a duplicated profile-set identifier.
const PROFILE_SET_TAIL: usize = 8;
/// The length of that tail followed by one trailing word.
const PROFILE_SET_TAIL_WITH_WORD: usize = 12;

/// One counted section of the navigator (§4.1).
struct Section {
    kind: u32,
    owner: u32,
    last: u32,
    /// Each pair of a link word and an object identifier.
    entries: Vec<(u32, u32)>,
}

/// The kind words of a section.
mod section_kind {
    pub(super) const FLAT: u32 = 0;
    pub(super) const ORDERED: u32 = 1;
    pub(super) const SYNCHRONOUS: u32 = 2;
}

/// The sections of the navigator.
struct Entries {
    sections: Vec<Section>,
    /// Length of an unread trailing block after the final word (§4.1).
    unread_tail: Option<usize>,
    /// Duplicated profile-set identifier in an 8- or 12-byte tail.
    tail_profile_set: Option<u32>,
}

/// The feature list that the sections of a navigator state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SectionList {
    last: u32,
    objects: Vec<u32>,
    /// The section objects that are not items of the feature list. In a
    /// predecessor chain, the objects that a listed mirror group stands for.
    apart: Vec<u32>,
    /// The number of entries of the flat-pattern section.
    flat: usize,
    /// Whether the synchronous section states no body.
    empty_synchronous: bool,
    /// Where `last` names a section object that is not an item: the number of
    /// items before it in build order.
    built: Option<usize>,
}

/// What a feature object states of its kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A part function and its function name; `None` where the stored block
    /// does not read.
    Function(Option<String>),
    /// A construction object and its function name; `None` where the object
    /// does not hold exactly one.
    Construction(Option<String>),
    /// A mirror copy or pattern.
    Group,
    /// A feature-tree folder and its member object identifiers; `None` where
    /// the member list does not read.
    Folder(Option<Vec<u32>>),
    /// An object of another class.
    Other(String),
    /// A listed object that the cluster does not hold or whose class the
    /// type table does not name.
    Unreadable,
}

/// The navigator of `cluster`, with the kind of each feature it lists.
#[cfg(test)]
fn navigator(cluster: &Cluster<'_>, types: &TypeTable) -> Navigator {
    read_navigator(cluster, types).0
}

/// Read the navigator or predecessor chain of `cluster`, returning whether
/// the result came from the predecessor chain and any chain-order error when
/// unread.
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
                return (Navigator::Unread, false, None);
            }
            let unread_tail = entries.unread_tail;
            let sections = section_list(cluster, types, entries.sections);
            let nav =
                listed(cluster, types, &sections.objects).map_or(Navigator::Unread, |listed| {
                    Navigator::Features {
                        last: sections.last,
                        listed,
                        sections,
                        unread_tail,
                    }
                });
            return (nav, false, None);
        }
    }
    if damaged && !types.has_legacy_feature_storage() {
        return (Navigator::Unread, false, None);
    }
    let chain_err = match chain_order(cluster, types) {
        Ok(order) => {
            let groups = part_groups::placed(cluster, types, &order);
            if let Some(listed) = listed_chain(cluster, types, &order, &groups) {
                let last = match owner_last_feature(cluster, types) {
                    Some(0) => groups.last_feature(order.last().copied().unwrap_or(0)),
                    Some(last) => groups.last_feature(last),
                    None => 0,
                };
                return (
                    Navigator::Features {
                        last,
                        listed,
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
            None
        }
        Err(reason) => Some(reason),
    };
    let nav = if candidates || damaged {
        Navigator::Unread
    } else {
        Navigator::Absent
    };
    (nav, false, chain_err)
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
) -> Option<Vec<Listed>> {
    let heads: BTreeMap<u32, (u32, &Vec<u32>)> = groups
        .folders
        .iter()
        .filter_map(|(&group, members)| Some((*members.first()?, (group, members))))
        .collect();
    let mut chain = Vec::new();
    for entry in listed(cluster, types, &groups.replace_copies(order))? {
        if let Some(&(group, members)) = heads.get(&entry.object) {
            chain.push(Listed {
                object: group,
                kind: Kind::Folder(Some(members.clone())),
                suppressed: None,
            });
        }
        chain.push(entry);
    }
    Some(chain)
}

fn chain_order(cluster: &Cluster<'_>, types: &TypeTable) -> Result<Vec<u32>, &'static str> {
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
    placed_chain(&predecessors, &carriers)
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
        let Some(object) = cluster.object(id).filter(|object| {
            types.class_name(object.form, object.flags) == Some(CONSTRUCTION_CLASS)
        }) else {
            continue;
        };
        let previous = construction_predecessor(object.bytes).unwrap_or(0);
        predecessors.insert(id, previous);
        pending.push(previous);
    }
}

/// The counted `JM` function names of `bytes`, each without its zero byte and
/// with the offset after it (§4.2).
fn counted_names(bytes: &[u8]) -> impl Iterator<Item = (&[u8], usize)> {
    bytes
        .windows(2)
        .enumerate()
        .filter(|(_, window)| *window == b"JM")
        .filter_map(|(start, _)| {
            let count = View::u32_le_at(bytes, start.checked_sub(4)?)?;
            let end = start.checked_add(usize::try_from(count).ok()?)?;
            let (terminator, name) = bytes.get(start..end)?.split_last()?;
            (*terminator == 0 && name.iter().all(u8::is_ascii_alphanumeric)).then_some((name, end))
        })
}

/// The function name of a construction object and the offset after it,
/// including the zero byte: its only counted `JM` name (§4.2).
pub(crate) fn construction_function(bytes: &[u8]) -> Option<(String, usize)> {
    let mut names = counted_names(bytes);
    let (name, end) = names.next()?;
    if names.next().is_some() {
        return None;
    }
    Some((String::from_utf8(name.to_vec()).ok()?, end))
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

/// The assumptions of a feature order read from the predecessor chain.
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

const GROUP_CARRIER_SLOTS: [usize; 3] = [106, 107, 125];

pub(crate) fn group_carrier(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    group: &Object<'_>,
) -> Option<u32> {
    let mut candidates = carrier_candidates(cluster, types, group).into_iter();
    let first = candidates.next()?;
    candidates.next().is_none().then_some(first)
}

fn carrier_candidates(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    group: &Object<'_>,
) -> BTreeSet<u32> {
    GROUP_CARRIER_SLOTS
        .iter()
        .filter_map(|&at| {
            let id = View::u32_le_at(group.bytes, at)?;
            let part = cluster.object(id)?;
            if types.class_name(part.form, part.flags) != Some(PART_CLASS) {
                return None;
            }
            let (function, _) = function_span(&part)?;
            matches!(
                function.as_str(),
                "JMMirrorCopyFunction"
                    | "JMUserDefinedPatternFunction"
                    | "JMFastPatternFunction"
                    | "JMSmartPatternFunction"
                    | "JMFastMirrorFunction"
                    | "JMGroupDummyFastPatternFunction"
            )
            .then_some(id)
        })
        .collect()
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

/// Whether the cluster holds an object of a feature class.
pub(crate) fn has_feature_objects(cluster: &Cluster<'_>, types: &TypeTable) -> bool {
    cluster.objects().any(|object| {
        matches!(
            types.class_name(object.form, object.flags),
            Some(PART_CLASS | GROUP_CLASS | OWNER_CLASS | "PartObject" | "JMPartOwner")
        )
    })
}

/// The next little-endian `u32` of `bytes` at `*at`, advancing past it.
fn word(bytes: &[u8], at: &mut usize) -> Option<u32> {
    let value = View::u32_le_at(bytes, *at)?;
    *at = at.checked_add(4)?;
    Some(value)
}

/// Skip a `u32` count and that many `u32` identifiers.
fn skip_list(bytes: &[u8], at: &mut usize) -> Option<()> {
    let count = usize::try_from(word(bytes, at)?).ok()?;
    let size = count.checked_mul(4)?;
    if size > bytes.len().checked_sub(*at)? {
        return None;
    }
    *at = at.checked_add(size)?;
    Some(())
}

/// Skip `count` bytes.
fn skip(bytes: &[u8], at: &mut usize, count: usize) -> Option<()> {
    let end = at.checked_add(count)?;
    if end > bytes.len() {
        return None;
    }
    *at = end;
    Some(())
}

/// Whether the part navigator name stands at its grammar position (§4.1).
/// An object with the navigator GUID and another name, such as an
/// assembly's, is not a part navigator.
fn names_navigator(bytes: &[u8]) -> bool {
    let mut at = navigator_prefix::GUID + NAVIGATOR_GUID.len();
    skip_list(bytes, &mut at)
        .and_then(|()| skip_list(bytes, &mut at))
        .and_then(|()| skip(bytes, &mut at, BLOCK_BEFORE_NAME))
        .and_then(|()| word(bytes, &mut at))
        .is_some_and(|length| {
            usize::try_from(length).is_ok_and(|length| length == NAVIGATOR_NAME.len())
                && bytes.get(at..at + NAVIGATOR_NAME.len()) == Some(NAVIGATOR_NAME)
        })
}

/// The offset of the section count, after the counted lists and names (§4.1).
fn sections_offset(bytes: &[u8]) -> Option<usize> {
    let mut at = navigator_prefix::GUID.checked_add(NAVIGATOR_GUID.len())?;
    skip_list(bytes, &mut at)?;
    skip_list(bytes, &mut at)?;
    skip(bytes, &mut at, BLOCK_BEFORE_NAME)?;
    if !counted_name(bytes, &mut at, NAVIGATOR_NAME) {
        return None;
    }
    let mut solver = at.checked_add(BLOCK_BEFORE_SOLVER)?;
    if counted_name(bytes, &mut solver, SOLVER_NAME) {
        at = solver;
    }
    skip(bytes, &mut at, BLOCK_AFTER_NAME)?;
    skip(bytes, &mut at, WORDS_BEFORE_SECTIONS)?;
    Some(at)
}

/// Whether the counted name `name` stands at `*at`; advances past it.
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

/// `count` sections at `at` that end with the final word and an accepted tail.
fn sections(bytes: &[u8], mut at: usize, count: usize) -> Option<Entries> {
    let mut sections = Vec::new();
    for _ in 0..count {
        let kind = word(bytes, &mut at)?;
        let owner = word(bytes, &mut at)?;
        let last = word(bytes, &mut at)?;
        let length = usize::try_from(word(bytes, &mut at)?).ok()?;
        if length > bytes.len().checked_sub(at)? / 8 {
            return None;
        }
        let mut entries = Vec::new();
        for _ in 0..length {
            let link = word(bytes, &mut at)?;
            if link > 1 {
                return None;
            }
            entries.push((link, word(bytes, &mut at)?));
        }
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

/// Verify duplicated profile-set tails and single-section `link = 1` entries.
fn valid_entries(cluster: &Cluster<'_>, types: &TypeTable, entries: &Entries) -> bool {
    if entries.tail_profile_set.is_some_and(|profile_set| {
        cluster
            .object(profile_set)
            .and_then(|object| types.class_name(object.form, object.flags))
            != Some(PROFILE_SET_CLASS)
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
            // Each section has a known kind, and no kind occurs twice.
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
        .object(owner)
        .filter(|object| types.class_name(object.form, object.flags) == Some(OWNER_CLASS))
        .and_then(|object| View::u32_le_at(object.bytes, part_owner_bodies::ENTRY_COUNT))
        == Some(0)
}

/// The feature-tree items of the sections in build order: the synchronous
/// section, then the ordered section, without the base planes and the link
/// entries. The flat-pattern section stands apart.
fn section_list(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    mut sections: Vec<Section>,
) -> SectionList {
    let mut list = SectionList::default();
    // Each object apart from the items, with the number of items before it.
    let mut skipped = Vec::new();
    let mut planes = BASE_PLANES;
    if let [section] = sections.as_mut_slice() {
        list.last = section.last;
        for (link, object) in section.entries.drain(..) {
            if planes > 0 {
                planes -= 1;
            } else if link != 0
                && cluster.object(object).is_some_and(|found| {
                    types.class_name(found.form, found.flags) == Some(REGION_PROFILE_CLASS)
                })
            {
                skipped.push((object, list.objects.len()));
                list.apart.push(object);
            } else {
                list.objects.push(object);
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
                } else {
                    list.objects.push(object);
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

/// The kind of each listed object. An identifier listed twice makes the list
/// unreadable; an object that does not read is `Kind::Unreadable`.
fn listed(cluster: &Cluster<'_>, types: &TypeTable, entries: &[u32]) -> Option<Vec<Listed>> {
    let mut seen = BTreeSet::new();
    let mut features = Vec::new();
    for &id in entries {
        if !seen.insert(id) {
            return None;
        }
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
            PART_CLASS => View::u32_le_at(object.bytes, function_object::STATE)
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
    Some(features)
}

/// The member object identifiers of a `CLSID_JMFeatureGroup` object (§4.3): a
/// `u32` count and that many pairs of the `u32` value 1 and an identifier.
fn folder_members(object: &Object<'_>) -> Option<Vec<u32>> {
    let bytes = object.bytes;
    let count = usize::try_from(View::u32_le_at(bytes, folder_object::MEMBER_COUNT)?).ok()?;
    let mut at = folder_object::MEMBER_COUNT.checked_add(4)?;
    if count > bytes.len().checked_sub(at)? / 8 {
        return None;
    }
    let mut members = Vec::new();
    for _ in 0..count {
        if word(bytes, &mut at)? != 1 {
            return None;
        }
        members.push(word(bytes, &mut at)?);
    }
    Some(members)
}

/// The function name of a `CLSID_JMPart` object (§4.2): a counted block at
/// offset 132, then a counted ASCII name ending with one zero byte.
pub(crate) fn function_name(object: &Object<'_>) -> Option<String> {
    function_span(object).map(|(name, _)| name)
}

/// The function name of a `CLSID_JMPart` object and the object offset after
/// its counted name, including the zero byte (§4.2).
pub(crate) fn function_span(object: &Object<'_>) -> Option<(String, usize)> {
    let bytes = object.bytes;
    let block = usize::try_from(View::u32_le_at(bytes, function_object::BLOCK_COUNT)?).ok()?;
    let count_at = function_object::BLOCK_COUNT
        .checked_add(4)?
        .checked_add(block)?;
    let count = usize::try_from(View::u32_le_at(bytes, count_at)?).ok()?;
    let start = count_at.checked_add(4)?;
    let end = start.checked_add(count)?;
    let (terminator, name) = bytes.get(start..end)?.split_last()?;
    if *terminator != 0 || !name.is_ascii() {
        return None;
    }
    Some((String::from_utf8(name.to_vec()).ok()?, end))
}

/// Each `CLSID_JMPart` feature of `listed` whose function name `wanted`
/// admits: its object identifier, that name, the object and the offset after
/// the name.
pub(crate) fn part_functions<'c, 'a>(
    cluster: &'c Cluster<'a>,
    types: &'c TypeTable,
    listed: &'c [Listed],
    wanted: impl Fn(&str) -> bool + 'c,
) -> impl Iterator<Item = (u32, &'c str, Object<'a>, usize)> + 'c {
    listed.iter().filter_map(move |entry| {
        let Kind::Function(Some(function)) = &entry.kind else {
            return None;
        };
        if !wanted(function) {
            return None;
        }
        let object = cluster.object(entry.object)?;
        if types.class_name(object.form, object.flags) != Some(PART_CLASS) {
            return None;
        }
        let (_, end) = function_span(&object)?;
        Some((entry.object, function.as_str(), object, end))
    })
}

/// The operation family of a function name. The families are the decoder's
/// reading of each function: a protrusion and a cutout extrude, a thin wall
/// shells, and a base tab and a flange are sheet-metal features.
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
        | "JMHemAssocFunction"
        | "JMUnfoldFunction"
        | "JMRefoldFunction" => OperationFamily::SheetMetal,
        _ => return None,
    })
}

/// The operation of a listed feature, and the name that no family covers.
fn operation(kind: &Kind) -> Option<(FeatureOperation, Option<String>)> {
    let family = match kind {
        Kind::Group => Some(OperationFamily::Pattern),
        Kind::Other(class) if class == "CLSID_JProfile" => Some(OperationFamily::Sketch),
        Kind::Function(Some(function)) => function_family(function),
        Kind::Other(class)
            if class == "ReferencePlaneObject" || class == crate::coord_system::CSYS_CLASS =>
        {
            Some(OperationFamily::Datum)
        }
        Kind::Construction(Some(function)) if function == EXTRUDE_FUNCTION => {
            Some(OperationFamily::Extrude)
        }
        Kind::Construction(Some(function)) if function == INTERSECTION_FUNCTION => {
            Some(OperationFamily::Curve)
        }
        Kind::Construction(Some(function))
            if function == crate::spatial_sketch::CURVE_BY_TABLE_FUNCTION =>
        {
            Some(OperationFamily::Curve)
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
    let native = FeatureOperation::Native {
        kind: CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), name)?,
        marker: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    };
    Some((native, Some(name.to_owned())))
}

pub(crate) fn feature_id(object: u32) -> FeatureId {
    FeatureId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "feature"),
        object,
    )
}

/// Map each feature identifier in `features` to its slice index.
pub(crate) fn feature_indices(features: &[Feature]) -> BTreeMap<FeatureId, usize> {
    features
        .iter()
        .enumerate()
        .map(|(index, feature)| (feature.id.clone(), index))
        .collect()
}

pub(crate) fn container_id() -> ContainerId {
    ContainerId::from(cadmpeg_ir::ids::Identity::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "container"),
        cadmpeg_ir::identity_key!("timeline"),
    ))
}

/// The features of a timeline and the folders over them.
struct Timeline {
    features: Vec<Feature>,
    folders: Vec<Folder>,
    objects: Vec<u32>,
}

/// The index run of a folder's members among the timeline features: every
/// member is a timeline feature and the indices are consecutive ascending.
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
        first: first?,
        last: previous?,
    })
}

/// The features of `listed` in order, the folders over them, and a loss for
/// each kind no family covers, each folder that does not state a run of
/// features and each feature with no readable suppression state.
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
            name != "JMPartCopyFunction" && !crate::stored_body::is_handled(&entry.kind)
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
            id: feature_id(entry.object),
            name: None,
            suppressed: entry.suppressed.map(Dimension::Literal),
            definition: FeatureDefinition {
                operation,
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            unstated: None,
            native_ref: None,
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
    let mut names = BTreeMap::new();
    let mut conflicts = BTreeSet::new();
    for at in 0..bytes.len() {
        let Some(units) = View::u32_le_at(bytes, at)
            .and_then(|count| usize::try_from(count).ok())
            .filter(|units| (2..=NAME_UNITS_MAX).contains(units))
        else {
            continue;
        };
        let Some(name_at) = at.checked_add(4) else {
            continue;
        };
        let Some(text) = units
            .checked_mul(2)
            .and_then(|length| name_at.checked_add(length))
            .and_then(|end| bytes.get(name_at..end))
        else {
            continue;
        };
        let Some(id) = name_at
            .checked_add(text.len())
            .and_then(|end| View::u32_le_at(bytes, end))
            .filter(|id| wanted.contains(id))
        else {
            continue;
        };
        let Some(code_units) = (0..units)
            .map(|unit| View::u16_le_at(text, unit * 2))
            .collect::<Option<Vec<u16>>>()
        else {
            continue;
        };
        let Some((0, name)) = code_units.split_last().map(|(last, rest)| (*last, rest)) else {
            continue;
        };
        if name.contains(&0) {
            continue;
        }
        let Ok(name) = String::from_utf16(name) else {
            continue;
        };
        if name.chars().any(char::is_control) {
            continue;
        }
        match names.get(&id) {
            Some(known) if *known != name => {
                conflicts.insert(id);
            }
            _ => {
                names.insert(id, name);
            }
        }
    }
    for id in conflicts {
        names.remove(&id);
    }
    names
}

fn object_positions(objects: &[u32]) -> BTreeMap<u32, usize> {
    objects
        .iter()
        .enumerate()
        .rev()
        .map(|(index, &id)| (id, index))
        .collect()
}

/// The rollback position after the first `built` listed items: before the next
/// timeline member.
fn rollback_after(
    built: usize,
    positions: &BTreeMap<u32, usize>,
    listed: &[Listed],
    members: &[Member],
) -> Rollback {
    listed
        .iter()
        .skip(built)
        .find_map(|entry| positions.get(&entry.object).copied())
        .and_then(|next| members.get(next))
        .map_or(Rollback::End, |next| Rollback::Before(next.clone()))
}

/// The rollback position that the navigator's last-feature identifier states
/// over the timeline `members`. An unreadable listed object uses the next
/// decoded member and adds `feature.rollback-unread`. An absent identifier
/// states no position and adds the same loss.
fn rollback(
    last: u32,
    positions: &BTreeMap<u32, usize>,
    listed: &[Listed],
    members: &[Member],
    losses: &mut Vec<LossNote>,
) -> Option<Rollback> {
    match positions.get(&last).copied() {
        Some(at) => match at.checked_add(1).and_then(|next| members.get(next)) {
            Some(next) => Some(Rollback::Before(next.clone())),
            None => Some(Rollback::End),
        },
        None => {
            if let Some(at) = listed
                .iter()
                .position(|entry| entry.object == last && entry.kind == Kind::Unreadable)
            {
                losses.push(SolidEdgeLossCode::FeatureRollbackUnread.note(format!(
                    "the navigator's last feature {last:#x} was not decoded; rollback uses the next decoded feature in navigator order"
                )));
                return Some(
                    listed[at + 1..]
                        .iter()
                        .find_map(|entry| positions.get(&entry.object).copied())
                        .map_or(Rollback::End, |next| {
                            Rollback::Before(members[next].clone())
                        }),
                );
            }
            losses.push(SolidEdgeLossCode::FeatureRollbackUnread.note(format!(
                "the navigator's last feature {last:#x} is not a decoded feature; the timeline \
                 states no rollback position"
            )));
            None
        }
    }
}

/// The position of the document's current state: the timeline's rollback
/// position. A timeline with no rollback position has none.
fn current_position(
    container: &ContainerId,
    rollback: Option<&Rollback>,
    members: &[Member],
) -> Option<Position> {
    let end = match rollback? {
        Rollback::End => members.len(),
        Rollback::Before(next) => members.iter().position(|member| member == next)?,
    };
    Some(
        match end.checked_sub(1).and_then(|last| members.get(last)) {
            Some(member) => Position::After(member.clone()),
            None => Position::Start(container.clone()),
        },
    )
}

/// Give each current state of the document the bodies of the root
/// definition: the stored bodies are the state at the rollback position.
pub(crate) fn state_current_bodies(ir: &mut CadIr) {
    let Some(root) = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
    else {
        return;
    };
    let bodies = root.bodies.clone();
    let embedded = ir
        .model
        .product_definitions
        .iter()
        .filter(|definition| matches!(definition.storage, Storage::Embedded))
        .flat_map(|definition| &definition.bodies);
    let unproduced: Vec<_> = root
        .instance_bodies
        .iter()
        .flat_map(|instance| &instance.bodies)
        .chain(embedded)
        .cloned()
        .collect();
    for scope in &mut ir.design.scopes {
        // No listed feature of the assembly produces the body of an embedded
        // document.
        if scope.definition == root.id {
            scope.unproduced.extend(unproduced.iter().cloned());
        }
        for current in &mut scope.current {
            current.bodies.clone_from(&bodies);
        }
    }
}

/// Preserve assembly copy definitions independently of the part navigator.
fn assembly_copies(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    definition: &ProductDefinitionId,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let listed: Vec<_> = cluster
        .objects()
        .filter(|object| {
            types.class_name(object.form, object.flags) == Some("CLSID_JAssemblyCopyFeature")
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
    ir.design.containers.push(Container::Unordered {
        id: id.clone(),
        name: None,
        kind: UnorderedKind::Group,
        members: features
            .iter()
            .map(|feature| Member::Feature(feature.id.clone()))
            .collect(),
    });
    if let Some(scope) = ir
        .design
        .scopes
        .iter_mut()
        .find(|scope| &scope.definition == definition)
    {
        scope.roots.push(id);
    } else {
        ir.design.scopes.push(DesignScope {
            definition: definition.clone(),
            roots: vec![id],
            active_configuration: None,
            active_arrangements: BTreeSet::new(),
            occurrences: BTreeMap::new(),
            current: Vec::new(),
            unproduced: BTreeSet::new(),
            unstated: None,
        });
    }
    ir.design.features.extend(features);
    losses.push(SolidEdgeLossCode::AssemblyCopyOperandsPending.note("assembly copy definitions retain native object links; source selection and reversal are not decoded"));
}

fn copy_header(bytes: &[u8]) -> Option<(String, u32, u32)> {
    use crate::layout::{assembly_copy_header as header, assembly_copy_links as links};
    let count = usize::try_from(View::u32_le_at(bytes, header::NAME_UNITS)?).ok()?;
    let byte_len = count.checked_mul(2)?;
    let end = header::LEN.checked_add(byte_len)?;
    let raw = bytes.get(header::LEN..end)?;
    let units = raw
        .chunks_exact(2)
        .map(|chunk| View::u16_le_at(chunk, 0))
        .collect::<Option<Vec<_>>>()?;
    let name = String::from_utf16(&units).ok()?;
    Some((
        name,
        View::u32_le_at(bytes, end.checked_add(links::REFERENCE)?)?,
        View::u32_le_at(bytes, end.checked_add(links::PLANE)?)?,
    ))
}

/// Whether the cluster holds an object of an older operand class that the
/// decoder reads with an assumed layout, and `read` accepts that layout's class.
pub(crate) fn holds_assumed_class(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    read: impl Fn(&str) -> bool,
) -> bool {
    cluster.objects().any(|object| {
        types
            .assumed_class(object.form, object.flags)
            .is_some_and(&read)
    })
}

/// Charge `feature.legacy-operands-assumed` once for the document.
pub(crate) fn charge_legacy_operands(losses: &mut Vec<LossNote>) {
    let note = SolidEdgeLossCode::FeatureLegacyOperandsAssumed.note(
        "older class names use the corresponding profile, curve, axis, pattern, dimension, \
         hole-property and topology-proxy layouts, and the current suppression bit",
    );
    if losses.iter().all(|loss| loss.code != note.code) {
        losses.push(note);
    }
}

/// Carrier part identifier of a `JMGroupDummyFastPatternFunction` wrapper
/// when it names a `CLSID_JMPart` object in `cluster`.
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
        .object(carrier)
        .is_some_and(|part| types.class_name(part.form, part.flags) == Some(PART_CLASS))
        .then_some(carrier)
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
                    cluster.object(hole_id).and_then(|part| {
                        View::u32_le_at(part.bytes, function_object::STATE)
                            .map(|state| state & SUPPRESSED_BIT != 0)
                    })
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
                if !expanded_members.contains_key(&entry.object)
                    && members.iter().any(|id| expanded_members.contains_key(id))
                {
                    let mut rewritten = Vec::with_capacity(members.len());
                    for id in members.drain(..) {
                        if let Some(children) = expanded_members.get(&id) {
                            rewritten.extend(children.iter().copied());
                        } else {
                            rewritten.push(id);
                        }
                    }
                    *members = rewritten;
                }
            }
        }
    }
    (last, built, listed)
}

/// Read the feature order of the document and state it as one timeline on
/// `definition`. A stream that does not parse adds `feature.storage-unread`.
/// A document with feature objects and no navigator adds
/// `feature.navigator-absent`; one with no feature objects, such as an
/// assembly, adds nothing. Features state their family and no operands.
pub(crate) fn project<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &DocStreams<'_, 'a>,
    cluster: View<'a>,
    definition: &ProductDefinitionId,
    stored: &crate::brep::StoredBodies,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<crate::face_names::ProducerLinks, CodecError> {
    let Some(types_entry) = snapshot.stream(TYPE_TABLE_STREAM) else {
        losses.push(SolidEdgeLossCode::FeatureStorageUnread.note(
            "the PSM space map or type table is absent; the feature order is not transferred",
        ));
        return Ok(crate::face_names::ProducerLinks::default());
    };
    let maps = match open_cluster_maps(
        |path| snapshot.stream(path),
        |entry| snapshot.open(ctx, entry),
    )? {
        Ok(maps) => maps,
        Err(error) => {
            losses.push(SolidEdgeLossCode::FeatureStorageUnread.note(format!(
                "{}; the feature order is not transferred",
                error.message()
            )));
            return Ok(crate::face_names::ProducerLinks::default());
        }
    };
    let types = match snapshot.open(ctx, types_entry) {
        Ok(types) => types,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            losses.push(SolidEdgeLossCode::FeatureStorageUnread.note(format!(
                "the PSM space map or type table could not be read: {error}; the feature order \
                 is not transferred"
            )));
            return Ok(crate::face_names::ProducerLinks::default());
        }
    };
    let Some(types) = TypeTable::parse(types.window()) else {
        losses.push(SolidEdgeLossCode::FeatureStorageUnread.note(
            "the PSM space map or type table does not parse; the feature order is not transferred",
        ));
        return Ok(crate::face_names::ProducerLinks::default());
    };
    if types.finite_relations() > 0 {
        losses.push(SolidEdgeLossCode::FeatureTypeRelationUnread.note(format!(
            "{} type declaration(s) store a finite relation word; the class relationship it \
             selects is not read",
            types.finite_relations()
        )));
    }
    let Some(cluster) = Cluster::parse_many(cluster.window(), &maps) else {
        losses.push(SolidEdgeLossCode::FeatureStorageUnread.note(
            "the PSM cluster does not match its space map; the feature order is not transferred",
        ));
        return Ok(crate::face_names::ProducerLinks::default());
    };
    let (nav, chain_used, chain_err) = read_navigator(&cluster, &types);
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
            if let Some(tail) = unread_tail {
                losses.push(SolidEdgeLossCode::FeatureNavigatorTailUnread.note(format!(
                    "the feature navigator ends with a {tail}-byte block that is not read; \
                     the feature order is transferred"
                )));
            }
            let (last, built, listed) =
                expand_hole_groups(&cluster, &types, last, sections.built, listed);
            (last, listed, sections.apart, built)
        }
        Navigator::Absent => {
            assembly_copies(&cluster, &types, definition, ir, losses);
            if has_feature_objects(&cluster, &types) {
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
                    unread_form(&cluster)
                },
            )));
            return Ok(crate::face_names::ProducerLinks::default());
        }
    };
    if chain_used {
        losses.push(
            SolidEdgeLossCode::FeatureChainAssumed
                .note(chain_assumption(&cluster, &types, &listed)),
        );
    }
    if types.has_legacy_feature_storage() || holds_assumed_class(&cluster, &types, |_| true) {
        charge_legacy_operands(losses);
    }
    if listed.iter().any(
        |entry| matches!(&entry.kind, Kind::Function(Some(name)) if name == SHEET_CUTOUT_FUNCTION),
    ) {
        losses.push(SolidEdgeLossCode::FeatureSheetCutoutAssumed.note(
            "a sheet-metal cutout is read with the profile and extent slots of a cutout; the cut \
             runs along the profile normal and the other cutout options are not read",
        ));
    }
    unlisted::charge(&cluster, &types, &listed, &apart, stored.design, losses);
    let mut notes = Vec::new();
    let wanted: BTreeSet<u32> = listed
        .iter()
        .filter(|entry| matches!(entry.kind, Kind::Folder(_)))
        .map(|entry| entry.object)
        .collect();
    let mut names = BTreeMap::new();
    let mut design_entries = DesignEntries::Absent;
    if let Some(entry) = snapshot.stream(NAMES_STREAM) {
        match snapshot.open(ctx, entry) {
            Ok(stream) => {
                if !wanted.is_empty() {
                    names = item_names(stream.window(), &wanted);
                }
                design_entries = crate::parts_lite::design_entries(stream.window());
            }
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(_) => design_entries = DesignEntries::Unproved,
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
    let rollback = match built {
        Some(built) => Some(rollback_after(built, &positions, &listed, &members)),
        None => rollback(last, &positions, &listed, &members, losses),
    };
    let id = container_id();
    let current = current_position(&id, rollback.as_ref(), &members).map(|at| CurrentState {
        at,
        bodies: Vec::new(),
        poses: BTreeMap::new(),
        status: EvaluationStatus::Current,
        native_ref: None,
    });
    let unstated = current
        .is_none()
        .then_some(cadmpeg_ir::topology::Unstated::Members);
    let container = Container::Ordered {
        id: id.clone(),
        name: None,
        kind: OrderedKind::Timeline,
        members,
        folders,
        rollback,
        placement: None,
    };
    if let Some(scope) = ir
        .design
        .scopes
        .iter_mut()
        .find(|scope| scope.definition == *definition)
    {
        scope.roots.push(id);
        scope.current.extend(current);
        scope.unstated = unstated;
    } else {
        ir.design.scopes.push(DesignScope {
            definition: definition.clone(),
            roots: vec![id],
            active_configuration: None,
            active_arrangements: BTreeSet::new(),
            occurrences: BTreeMap::new(),
            current: current.into_iter().collect(),
            unproduced: BTreeSet::new(),
            unstated,
        });
    }
    let targets_at_end = matches!(
        container,
        Container::Ordered {
            rollback: Some(Rollback::End),
            ..
        }
    );
    ir.design.containers.push(container);
    ir.design.features.extend(features);
    crate::sketches::project(ctx, &cluster, &types, &listed, ir, losses)?;
    part_copy::project(ctx, snapshot, &cluster, &types, &listed, ir, losses)?;
    crate::stored_body::project(&cluster, &types, &listed, &stored.keys, ir, losses);
    crate::extents::project(&cluster, &types, &listed, &stored.keys, ir, losses);
    crate::sweeps::project(&cluster, &types, &listed, ir, losses);
    crate::helix::project(&cluster, &types, &listed, ir, losses);
    crate::sheet_metal::project_base_tabs(&cluster, &types, &listed, ir, losses);
    crate::sheet_metal::project_tabs(&cluster, &types, &listed, ir, losses);
    crate::sheet_metal::project_insert_bends(&cluster, &types, &listed, ir, losses);
    crate::sheet_metal::flange::project(&cluster, &types, &listed, ir, losses);
    crate::sheet_metal::hem::project(&cluster, &types, &listed, ir, losses);
    crate::sheet_metal::contour::project(&cluster, &types, &listed, ir, losses);
    crate::sheet_metal::unfold::project(&cluster, &types, &listed, ir, losses);
    crate::sheet_metal::corner::project(&cluster, &types, &listed, ir, losses);
    crate::lofts::project(&cluster, &types, &listed, ir, losses);
    crate::extents::create_first_body(&listed, ir);
    crate::dressup::project(&cluster, &types, &listed, ir, losses);
    crate::thread::project(&cluster, &types, &listed, ir, losses);
    crate::draft_move::project(&cluster, &types, &listed, ir, losses);
    crate::construction_features::project(&cluster, &types, &listed, ir, losses);
    crate::spatial_sketch::project(ctx, &cluster, &types, &listed, ir, losses)?;
    crate::reference_planes::project(&cluster, &types, &listed, ir, losses);
    crate::coord_system::project(&cluster, &types, &listed, ir, losses);
    crate::scale::project(&cluster, &types, &listed, &stored.keys, ir, losses);
    let mut producer_links = crate::patterns::project(&cluster, &types, &listed, ir, losses);
    if targets_at_end && crate::face_names::sole_stored_body_owner(ir).is_some() {
        for object in cluster.objects() {
            if types.class_name(object.form, object.flags) == Some("CLSID_JFaceSet") {
                producer_links.insert_face_set(object.id);
            }
        }
    }
    crate::sketches::name_untyped_profiles(&cluster, &types, &listed, ir);
    if targets_at_end {
        let one_design_body = match design_entries {
            DesignEntries::Sole => true,
            DesignEntries::Absent => stored.sole,
            DesignEntries::Unproved => false,
        };
        if one_design_body {
            let record = crate::body_records::sole_design_body(&cluster, &types);
            crate::body_targets::project(&listed, record.as_ref(), ir, losses);
            if crate::body_records::older::stores_no_record(&cluster, &types) {
                crate::body_targets::unrecorded::project(&listed, ir, losses);
            }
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
