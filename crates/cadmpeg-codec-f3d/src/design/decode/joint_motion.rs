// SPDX-License-Identifier: Apache-2.0
//! Joint motion: the freedom entries of a joint's motion record and the limit
//! lanes of its joint record.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{bounded_len, u64_from_index, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::container::ContainerScan;
use crate::design::assembly::{
    compact_placement_as_built_scope, rigid_as_built_scope, scope_joint_motions, separate_joint,
};
use crate::design::{design_feature_family, DesignFeatureFamily};
use crate::layout::assembly_freedom_entry as entry;
use crate::layout::assembly_motion_parent_entry as parent_entry;
use crate::layout::assembly_motion_parent_run as parents;
use crate::loss::F3dLossCode;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_f3d_native::bytes::{typed_local_reference_target, TYPED_LOCAL_REFERENCE_LEN};
use cadmpeg_f3d_native::records::entity_header::SegmentType;
use cadmpeg_f3d_native::records::feature::joint_motion::{
    DesignJointActivation, DesignJointFreedomWord, DesignJointInstance, DesignJointLimitLanes,
    DesignJointMotion, DesignJointRest,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::scope_joint::ScopeJoint;
use cadmpeg_f3d_native::records::identity::Located;

use super::scopes::shared_frames::marked_record_reference;
use crate::metastream::IndexedRecordOffsets;

pub(in crate::design::decode) mod entries;

/// A freedom entry of a free joint before its word: byte `1`, f64 `0`, and
/// f64 π. The u32 word, `1` or `3`, and the u32 code follow; a word-`1` entry
/// then stores an f64.
const FREEDOM_ENTRY_PREFIX: [u8; 17] = [
    1, 0, 0, 0, 0, 0, 0, 0, 0, 0x18, 0x2d, 0x44, 0x54, 0xfb, 0x21, 0x09, 0x40,
];
const LOCKED_FREEDOM_ENTRY_PREFIX: [u8; 17] = {
    let mut prefix = FREEDOM_ENTRY_PREFIX;
    prefix[entry::LOCKED] = 1;
    prefix
};
const PLAIN_REFERENCE_LEN: usize = 11;
const UNDRIVEN_WORD: u32 = 3;
const ZERO_LANE_FREEDOM_ENTRY_PREFIX: [u8; 17] =
    [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
const FREEDOM_ENTRY_WORDS: [u32; 2] = [1, 3];
#[derive(Debug, Clone, PartialEq)]
struct FreedomEntry {
    code: Located<u32>,
    word: DesignJointFreedomWord,
    locked: Located<bool>,
}
type FreedomEntries = Vec<FreedomEntry>;

struct EntryRecord {
    start: usize,
    index: u32,
    entries: FreedomEntries,
    source: EntrySource,
}

#[derive(Clone, Copy, PartialEq)]
enum EntrySource {
    Grammar {
        joint: Option<u32>,
        unparented: bool,
        external: bool,
        activation: Option<DesignJointActivation>,
        state_unread: bool,
    },
    Search,
}
const MOTION_JOINT_REFERENCE: usize = 24;
const LIMIT_FLAGS_AFTER_SELF_REFERENCE: usize = 11;
const LIMIT_VALUES_AFTER_SELF_REFERENCE: usize = 23;
const REST_FLAG_AFTER_SELF_REFERENCE: usize = 13;
const REST_VALUE_AFTER_SELF_REFERENCE: usize = 39;
const LANE_CODE_AFTER_SELF_REFERENCE: usize = 47;
const MAXIMUM_LANE_CODE: u32 = 8;

pub(crate) const JOINT_TYPE_GUID: &str = "7F5A0426-1D2A-4DC4-9F06-58631F69D2F5";
const MOTION_TYPE_GUID: &str = "8C188F11-5D1B-4E1C-8E87-AF7214CA3C83";
const OCCURRENCE_TYPE_GUID: &str = "CE2913AA-CFE0-4F04-9102-24424ED3BCFA";

pub(crate) fn joint_record_version(
    scope: &DesignParameterScope,
    types: &[SegmentType],
) -> Option<u32> {
    let joint = scope.record_index.checked_sub(1)?;
    super::meta::scope_record_version(types, scope, joint, JOINT_TYPE_GUID)
}

#[derive(Debug, Default)]
pub(crate) struct JointMotions {
    pub(crate) motions: Vec<DesignJointMotion>,
    pub(crate) unbound: Vec<SkippedMotion>,
    pub(crate) ungrammatical: Vec<SkippedMotion>,
    pub(crate) unnamed: Vec<SkippedMotion>,
    pub(crate) external: Vec<SkippedMotion>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SkippedMotion {
    pub(crate) stream: String,
    pub(crate) record_index: u32,
}

#[derive(Default)]
struct AsBuiltJoints<'a> {
    types: crate::design::decode::meta::StreamTypes<'a>,
    joints: HashSet<u32>,
    separate: HashMap<u32, u32>,
}

pub(crate) fn decode_joint_motions(
    scan: &ContainerScan<'_>,
    scopes: &[DesignParameterScope],
    types: &[SegmentType],
) -> Result<JointMotions, CodecError> {
    let mut out = JointMotions::default();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let bytes = scan.entry_bytes(&entry.name)?;
        let stream = cadmpeg_f3d_native::ids::native_scope(&entry.name);
        let assemble_scopes: HashMap<u32, bool> = scopes
            .iter()
            .filter(|scope| {
                cadmpeg_f3d_native::ids::native_stream(&scope.id) == Some(stream.as_str())
            })
            .map(|scope| {
                (
                    scope.record_index,
                    design_feature_family(&scope.kind()) == Some(DesignFeatureFamily::Assemble),
                )
            })
            .collect();
        let joints: HashSet<_> = scopes
            .iter()
            .filter(|scope| {
                cadmpeg_f3d_native::ids::native_stream(&scope.id) == Some(stream.as_str())
                    && compact_placement_as_built_scope(scope)
                    && scope
                        .assembly_alignment()
                        .is_some_and(|alignment| alignment.operand_path_refs().is_some())
            })
            .filter_map(|scope| scope.record_index.checked_sub(1))
            .collect();
        let as_built = AsBuiltJoints {
            types: super::meta::stream_types_by_entity(types, &entry.name),
            joints,
            separate: scopes
                .iter()
                .filter(|scope| {
                    cadmpeg_f3d_native::ids::native_stream(&scope.id) == Some(stream.as_str())
                })
                .filter_map(|scope| {
                    Some((separate_joint::reference(scope)?.value, scope.record_index))
                })
                .collect(),
        };
        let records = scan.design_record_offsets(&entry.name)?;
        let decoded = decode_stream(bytes, &entry.name, &records, &assemble_scopes, &as_built);
        let skipped = |records: Vec<u32>| {
            records.into_iter().map(|record_index| SkippedMotion {
                stream: stream.clone(),
                record_index,
            })
        };
        out.unbound.extend(skipped(decoded.unbound));
        out.ungrammatical.extend(skipped(decoded.ungrammatical));
        out.unnamed.extend(skipped(decoded.unnamed));
        out.external.extend(skipped(decoded.external));
        out.motions.extend(decoded.motions);
    }
    out.motions.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

fn skipped_loss(records: &[SkippedMotion], code: F3dLossCode, what: &str) -> Option<LossNote> {
    if records.is_empty() {
        return None;
    }
    let named = records.iter().fold(
        crate::loss::named_records::NamedRecords::default(),
        |mut acc, record| {
            acc.push(&format!("{}#{}", record.stream, record.record_index));
            acc
        },
    );
    Some(code.note(format!(
        "{} joint motion record(s) {what}: {named}",
        records.len(),
    )))
}

pub(crate) fn motion_record_loss(ungrammatical: &[SkippedMotion]) -> Option<LossNote> {
    skipped_loss(
        ungrammatical,
        F3dLossCode::AssemblyJointMotionRecordAssumed,
        "do not follow the member grammar; the freedoms, and the joint kind, are those of the entries found by their bytes, and a freedom that is driven or limited can be missing",
    )
}

pub(crate) fn unnamed_motion_loss(unnamed: &[SkippedMotion]) -> Option<LossNote> {
    skipped_loss(
        unnamed,
        F3dLossCode::AssemblyJointMotionRecordUnbound,
        "have no joint among their parents, and their base level names no joint that is read, or one for which such records store different freedoms or states; their freedoms, suppression, lock, and light bulb are not read",
    )
}

pub(crate) fn external_motion_loss(external: &[SkippedMotion]) -> Option<LossNote> {
    skipped_loss(
        external,
        F3dLossCode::AssemblyJointMotionRecordUnbound,
        "store a limit, a freedom value, a lock, a suppression, a light bulb that is off, or an unknown state for a joint of another document; the values of these records are not read",
    )
}

pub(crate) fn assumed_motion_loss(
    scopes: &[DesignParameterScope],
    motions: &[DesignJointMotion],
    unbound: &[SkippedMotion],
    joints: &[ScopeJoint],
) -> Option<LossNote> {
    let projected: HashSet<&str> = joints.iter().map(|joint| joint.scope.as_str()).collect();
    let mut streams: Vec<&str> = Vec::new();
    for record in unbound {
        if !streams.contains(&record.stream.as_str()) {
            streams.push(&record.stream);
        }
    }
    let mut unmoved = Vec::new();
    let mut records = Vec::new();
    for stream in streams {
        let named = unmoved.len();
        unmoved.extend(
            scopes_without_motion(scopes, stream, motions)
                .into_iter()
                .filter(|scope| projected.contains(scope)),
        );
        if unmoved.len() > named {
            records.extend(
                unbound
                    .iter()
                    .filter(|record| record.stream == stream)
                    .map(|record| format!("{stream}#{}", record.record_index)),
            );
        }
    }
    (!unmoved.is_empty()).then(|| {
        let mut named_scopes = crate::loss::named_records::NamedRecords::default();
        for scope in &unmoved {
            named_scopes.push(scope);
        }
        let mut named_records = crate::loss::named_records::NamedRecords::default();
        for record in &records {
            named_records.push(record);
        }
        F3dLossCode::AssemblyJointMotionAssumedRigid.note(format!(
            "{} joint scope(s) bind no motion record and take the motion of their joint kind, rigid for a fixed joint, where {} record(s) of freedom entries of their stream bind no joint record: {named_scopes}; {named_records}",
            unmoved.len(),
            records.len(),
        ))
    })
}

fn scopes_without_motion<'s>(
    scopes: &'s [DesignParameterScope],
    stream: &str,
    motions: &[DesignJointMotion],
) -> Vec<&'s str> {
    scopes
        .iter()
        .filter(|scope| {
            cadmpeg_f3d_native::ids::native_stream(&scope.id) == Some(stream)
                && scope.assembly_alignment().is_some()
                && !rigid_as_built_scope(scope)
                && scope_joint_motions(scope, stream, motions).is_empty()
        })
        .map(|scope| scope.id.as_str())
        .collect()
}

struct StreamMotions {
    motions: Vec<DesignJointMotion>,
    unbound: Vec<u32>,
    ungrammatical: Vec<u32>,
    unnamed: Vec<u32>,
    external: Vec<u32>,
}

static FREEDOM_ENTRY_FINDER: std::sync::LazyLock<memchr::memmem::Finder<'static>> =
    std::sync::LazyLock::new(|| memchr::memmem::Finder::new(&FREEDOM_ENTRY_PREFIX));
static LOCKED_FREEDOM_ENTRY_FINDER: std::sync::LazyLock<memchr::memmem::Finder<'static>> =
    std::sync::LazyLock::new(|| memchr::memmem::Finder::new(&LOCKED_FREEDOM_ENTRY_PREFIX));
static ZERO_LANE_FREEDOM_ENTRY_FINDER: std::sync::LazyLock<memchr::memmem::Finder<'static>> =
    std::sync::LazyLock::new(|| memchr::memmem::Finder::new(&ZERO_LANE_FREEDOM_ENTRY_PREFIX));

fn find_short_needle(haystack: &[u8], needle: [u8; 5]) -> impl Iterator<Item = usize> + '_ {
    let pivot = needle
        .iter()
        .enumerate()
        .skip(1)
        .find(|&(_, &b)| b != 0)
        .map_or(0_usize, |(idx, _)| idx);
    let anchor = needle[pivot];
    let tail = needle
        .len()
        .checked_sub(1)
        .and_then(|last| last.checked_sub(pivot));
    let mut pos = 0_usize;
    std::iter::from_fn(move || {
        let tail = tail?;
        while let Some(end) = pos.checked_add(needle.len()) {
            if end > haystack.len() {
                break;
            }
            let window_start = pos.checked_add(pivot)?;
            let window_end = haystack.len().checked_sub(tail)?;
            let rel = memchr::memchr(anchor, haystack.get(window_start..window_end)?)?;
            let at = pos.checked_add(rel)?;
            let match_end = at.checked_add(needle.len())?;
            if haystack.get(at..match_end) == Some(&needle[..]) {
                pos = match_end;
                return Some(at);
            }
            pos = at.checked_add(1)?;
        }
        None
    })
}

fn decode_stream(
    bytes: &[u8],
    entry_name: &str,
    records: &IndexedRecordOffsets,
    assemble_scopes: &HashMap<u32, bool>,
    as_built: &AsBuiltJoints<'_>,
) -> StreamMotions {
    let record_end = |start: usize| {
        start
            .checked_add(1)
            .and_then(|next| records.next_offset(next))
            .unwrap_or(bytes.len())
    };
    let (mut by_record, ungrammatical) = registered_records(bytes, records, &record_end, as_built);
    let (unnamed, external) = take_unnamed(&mut by_record);
    let registered: cadmpeg_f3d_native::history_records::fast_map::FastSet<usize> =
        by_record.iter().map(|record| record.start).collect();
    let mut starts = FREEDOM_ENTRY_FINDER
        .find_iter(bytes)
        .chain(LOCKED_FREEDOM_ENTRY_FINDER.find_iter(bytes))
        .map(|at| (at, false))
        .chain(
            ZERO_LANE_FREEDOM_ENTRY_FINDER
                .find_iter(bytes)
                .map(|at| (at, true)),
        )
        .collect::<Vec<_>>();
    starts.sort_unstable();
    for (at, zero_second_value) in starts {
        let headers = records.headers();
        let position = headers.partition_point(|header| header.offset <= at);
        let Some(header) = position.checked_sub(1).and_then(|i| headers.get(i)) else {
            continue;
        };
        let (record_start, record_index) = (header.offset, header.record_index);
        if registered.contains(&record_start) {
            continue;
        }
        let Some(record) = bytes.get(..record_end(record_start)) else {
            continue;
        };
        let mut view = View::over_retained(record);
        let Some(entry) = at
            .checked_add(entry::LOCKED)
            .and_then(|offset| view.seek(offset))
            .and_then(|()| entries::freedom_entry(&mut view, None))
            .filter(|entry| {
                FREEDOM_ENTRY_WORDS.contains(&entry.word.word)
                    && (!zero_second_value || entry.word.word == 1)
            })
        else {
            continue;
        };
        match by_record.last_mut() {
            Some(record) if record.start == record_start => record.entries.push(entry),
            _ => by_record.push(EntryRecord {
                start: record_start,
                index: record_index,
                entries: vec![entry],
                source: EntrySource::Search,
            }),
        }
    }
    by_record.sort_by_key(|record| record.start);
    let mut out = Vec::new();
    let mut unbound = Vec::new();
    for record in by_record {
        let EntryRecord {
            start: motion_start,
            index: motion_index,
            entries,
            source,
        } = record;
        let searched = source == EntrySource::Search;
        let motion = MotionRecord {
            start: motion_start,
            end: record_end(motion_start),
            index: motion_index,
        };
        let full = !searched || entries.iter().any(|entry| entry.word.maximum.is_none());
        let entries = entries
            .into_iter()
            .filter(|entry| {
                !searched || !(entry.locked.value || full && entry.word.maximum.is_some())
            })
            .collect::<FreedomEntries>();
        if searched && entries.is_empty() {
            continue;
        }
        let joint = as_built_motion_joint(bytes, &motion, &entries, as_built).or_else(|| {
            let (joint, unparented) = match source {
                EntrySource::Grammar {
                    joint, unparented, ..
                } => (joint, unparented),
                EntrySource::Search => (
                    motion_joint(bytes, records, &record_end, assemble_scopes, &motion),
                    false,
                ),
            };
            joint.filter(|joint| unparented || !as_built.joints.contains(joint))
        });
        let activation = match source {
            EntrySource::Grammar { activation, .. } => activation,
            EntrySource::Search => None,
        }
        .filter(|_| {
            joint
                .and_then(|joint| {
                    let separate = as_built.separate.get(&joint).copied();
                    separate.or_else(|| joint.checked_add(1))
                })
                .is_some_and(|scope| assemble_scopes.get(&scope) == Some(&true))
        });
        let Some(joint_index) = joint else {
            let partner = motion
                .start
                .checked_add(MOTION_JOINT_REFERENCE)
                .and_then(|at| marked_record_reference(bytes, at))
                .is_some_and(|scope| assemble_scopes.contains_key(&scope));
            if full && !partner && !entries.is_empty() {
                unbound.push((motion_start, motion.end, motion_index));
            }
            continue;
        };
        let Some(&joint_start) = records.offsets(joint_index).first() else {
            continue;
        };
        let (freedoms, words): (Vec<_>, Vec<_>) = entries
            .into_iter()
            .map(|entry| (entry.code, entry.word))
            .unzip();
        let usual = words.iter().all(|entry| {
            entry.word == UNDRIVEN_WORD && entry.maximum.is_none() && entry.expression.is_none()
        });
        let joint = JointRecord::read(bytes, joint_start, record_end(joint_start), joint_index);
        let lanes = joint.freedom_lanes(&freedoms);
        let limits = if freedoms.is_empty() {
            None
        } else {
            joint.first_limits()
        };
        out.push(DesignJointMotion {
            id: cadmpeg_f3d_native::ids::native_scoped_id(
                entry_name,
                "design-joint-motion",
                motion_start,
            ),
            activation,
            joint_record_index: joint_index,
            joint_byte_offset: u64_from_index(joint_start),
            motion_record_index: motion_index,
            motion_byte_offset: u64_from_index(motion_start),
            freedoms,
            entry_words: if usual { Vec::new() } else { words },
            lanes,
            lanes_malformed: false,
            instances: Vec::new(),
            limits,
        });
    }
    merge_instances(&mut out);
    let unbound: Vec<u32> = unbound
        .into_iter()
        .filter(|&(start, end, _)| {
            !out.iter().any(|bound| {
                partner_of(
                    bytes,
                    start,
                    end,
                    bound.motion_record_index,
                    assemble_scopes,
                )
            })
        })
        .map(|(_, _, index)| index)
        .collect();
    let covered: HashSet<u32> = out.iter().map(|motion| motion.joint_record_index).collect();
    let mut joints: Vec<u32> = assemble_scopes
        .iter()
        .filter(|&(_, &assemble)| assemble)
        .filter_map(|(&scope, _)| scope.checked_sub(1))
        .chain(as_built.separate.keys().copied())
        .filter(|joint| !covered.contains(joint) && !as_built.joints.contains(joint))
        .collect();
    joints.sort_unstable();
    for joint_index in joints {
        let Some(&joint_start) = records.offsets(joint_index).first() else {
            continue;
        };
        let joint = JointRecord::read(bytes, joint_start, record_end(joint_start), joint_index);
        let (lanes, lanes_malformed) = joint.lanes();
        if lanes.is_empty() && !lanes_malformed {
            continue;
        }
        let (freedoms, lanes) = lanes
            .into_iter()
            .map(|lane| (lane.code, Some(lane.limits)))
            .unzip();
        out.push(DesignJointMotion {
            id: cadmpeg_f3d_native::ids::native_scoped_id(
                entry_name,
                "design-joint-motion",
                joint_start,
            ),
            joint_record_index: joint_index,
            joint_byte_offset: u64_from_index(joint_start),
            motion_record_index: joint_index,
            motion_byte_offset: u64_from_index(joint_start),
            freedoms,
            lanes,
            entry_words: Vec::new(),
            lanes_malformed,
            instances: Vec::new(),
            limits: joint.first_limits(),
            activation: None,
        });
    }
    StreamMotions {
        motions: out,
        unbound,
        ungrammatical,
        unnamed,
        external,
    }
}

type StoredValues = (Vec<u32>, Option<(Option<bool>, bool, bool)>);

fn state_values(activation: Option<DesignJointActivation>) -> Option<(Option<bool>, bool, bool)> {
    activation.map(|activation| {
        (
            activation.locked.map(|lock| lock.value),
            activation.suppressed.value,
            activation.light_bulb.value,
        )
    })
}

fn take_unnamed(records: &mut [EntryRecord]) -> (Vec<u32>, Vec<u32>) {
    let mut parented: HashSet<u32> = HashSet::new();
    let mut copies: HashMap<u32, (StoredValues, bool)> = HashMap::new();
    for record in records.iter() {
        let EntrySource::Grammar {
            joint: Some(joint),
            unparented,
            activation,
            ..
        } = record.source
        else {
            continue;
        };
        if !unparented {
            parented.insert(joint);
            continue;
        }
        let codes = record.entries.iter().map(|entry| entry.code.value);
        let values: StoredValues = (codes.collect(), state_values(activation));
        copies
            .entry(joint)
            .and_modify(|(first, agree)| *agree &= *first == values)
            .or_insert((values, true));
    }
    let mut unnamed = Vec::new();
    let mut outside = Vec::new();
    for record in records {
        let EntrySource::Grammar {
            joint,
            unparented: true,
            external,
            activation,
            state_unread,
        } = &mut record.source
        else {
            continue;
        };
        let replaced = joint.is_some_and(|named| parented.contains(&named));
        *joint =
            joint.filter(|named| !replaced && copies.get(named).is_some_and(|(_, agree)| *agree));
        if *external {
            let stated = record.entries.iter().any(|entry| {
                entry.locked.value || entry.word.value.is_some() || entry.word.maximum.is_some()
            }) || *state_unread
                || activation
                    .is_some_and(|state| state.suppressed.value || !state.light_bulb.value);
            if stated {
                outside.push(record.index);
            }
        } else if joint.is_none() && !replaced {
            unnamed.push(record.index);
        }
    }
    (unnamed, outside)
}

fn merge_instances(motions: &mut Vec<DesignJointMotion>) {
    let codes = |motion: &DesignJointMotion| {
        motion
            .freedoms
            .iter()
            .map(|code| code.value)
            .collect::<Vec<_>>()
    };
    let state = |motion: &DesignJointMotion| state_values(motion.activation);
    let mut by_joint: HashMap<u32, Vec<usize>> = HashMap::new();
    for (index, motion) in motions.iter().enumerate() {
        by_joint
            .entry(motion.joint_record_index)
            .or_default()
            .push(index);
    }
    let mut dropped = HashSet::new();
    for group in by_joint.into_values() {
        let [first, rest @ ..] = group.as_slice() else {
            continue;
        };
        if rest.is_empty()
            || rest
                .iter()
                .any(|index| codes(&motions[*index]) != codes(&motions[*first]))
        {
            continue;
        }
        if rest
            .iter()
            .any(|index| state(&motions[*index]) != state(&motions[*first]))
        {
            motions[*first].activation = None;
        }
        let instances = rest
            .iter()
            .map(|index| &motions[*index])
            .filter(|motion| motion.entry_words != motions[*first].entry_words)
            .map(|motion| DesignJointInstance {
                motion_record_index: motion.motion_record_index,
                motion_byte_offset: motion.motion_byte_offset,
                entry_words: motion.entry_words.clone(),
            })
            .collect();
        motions[*first].instances = instances;
        dropped.extend(rest.iter().copied());
    }
    let kept = std::mem::take(motions)
        .into_iter()
        .enumerate()
        .filter_map(|(index, motion)| (!dropped.contains(&index)).then_some(motion))
        .collect();
    *motions = kept;
}

fn registered_records(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_end: &dyn Fn(usize) -> usize,
    as_built: &AsBuiltJoints<'_>,
) -> (Vec<EntryRecord>, Vec<u32>) {
    let mut registered = Vec::new();
    let mut ungrammatical = Vec::new();
    for (entity, (_, version)) in as_built
        .types
        .iter()
        .filter(|(_, (guid, _))| guid.eq_ignore_ascii_case(MOTION_TYPE_GUID))
    {
        let Ok(index) = u32::try_from(entity) else {
            continue;
        };
        let Some(&start) = records.offsets(index).first() else {
            continue;
        };
        let motion =
            entries::registered_motion(bytes, start, record_end(start), version, |target| {
                as_built.types.get(target).map(|(guid, _)| guid)
            });
        match motion {
            None => ungrammatical.push(index),
            Some(motion) => registered.push(EntryRecord {
                start,
                index,
                entries: motion.entries,
                source: EntrySource::Grammar {
                    joint: motion.joint,
                    unparented: motion.unparented,
                    external: motion.external,
                    activation: motion.activation,
                    state_unread: motion.state_unread,
                },
            }),
        }
    }
    registered.sort_by_key(|record| record.start);
    ungrammatical.sort_unstable();
    (registered, ungrammatical)
}

struct JointLane {
    code: Located<u32>,
    limits: DesignJointLimitLanes,
}

struct SelfReference {
    marker: usize,
    /// Whether u32 `1` precedes the reference: only such a reference opens a
    /// freedom lane.
    opens: bool,
}

/// A joint record and its self-references, in record order. A lane is u32 `1`,
/// the marked self-reference, the three limit and rest flags eleven bytes
/// after it, the maximum, minimum and rest values twenty-three bytes after
/// it, and the u32 freedom code forty-seven bytes after it.
struct JointRecord<'a> {
    bytes: &'a [u8],
    references: Vec<SelfReference>,
}

impl<'a> JointRecord<'a> {
    fn read(stream: &'a [u8], start: usize, end: usize, index: u32) -> Self {
        let bytes = stream.get(..end).unwrap_or_default();
        let Some(first) = start.checked_add(11) else {
            return Self {
                bytes,
                references: Vec::new(),
            };
        };
        let window = bytes.get(first..).unwrap_or_default();
        let mut needle = [0u8; 5];
        needle[0] = 1;
        needle[1..].copy_from_slice(&index.to_le_bytes());
        let references = find_short_needle(window, needle)
            .filter_map(|at| {
                let target_at = first.checked_add(at)?;
                Some(SelfReference {
                    marker: target_at.checked_add(self_reference(window, at, index)?)?,
                    opens: target_at
                        .checked_sub(4)
                        .and_then(|word_at| View::u32_le_at(bytes, word_at))
                        == Some(1),
                })
            })
            .collect();
        Self { bytes, references }
    }

    fn lanes(&self) -> (Vec<JointLane>, bool) {
        let lanes = self
            .references
            .iter()
            .filter(|reference| reference.opens)
            .filter_map(|reference| joint_lane(self.bytes, reference.marker))
            .collect::<Vec<_>>();
        let opened = self.references.iter().any(|reference| reference.opens);
        let malformed = opened && lanes.len() < self.references.len();
        (lanes, malformed)
    }

    fn freedom_lanes(&self, freedoms: &[Located<u32>]) -> Vec<Option<DesignJointLimitLanes>> {
        if !self.references.iter().any(|reference| reference.opens) {
            return Vec::new();
        }
        freedoms
            .iter()
            .map(|freedom| {
                let mut stored = self.references.iter().filter(|reference| {
                    reference.opens
                        && reference
                            .marker
                            .checked_add(LANE_CODE_AFTER_SELF_REFERENCE)
                            .and_then(|at| View::u32_le_at(self.bytes, at))
                            == Some(freedom.value)
                });
                match (stored.next(), stored.next()) {
                    (Some(reference), None) => limits_at(self.bytes, reference.marker),
                    _ => None,
                }
            })
            .collect()
    }

    fn first_limits(&self) -> Option<DesignJointLimitLanes> {
        let reference = self
            .references
            .iter()
            .find(|reference| reference.opens)
            .or(self.references.first())?;
        limits_at(self.bytes, reference.marker)
    }
}

fn joint_lane(bytes: &[u8], marker: usize) -> Option<JointLane> {
    const REST_FLAG_END_AFTER_SELF_REFERENCE: usize = REST_FLAG_AFTER_SELF_REFERENCE + 1;
    let flags = bytes.get(
        marker.checked_add(LIMIT_FLAGS_AFTER_SELF_REFERENCE)?
            ..marker.checked_add(REST_FLAG_END_AFTER_SELF_REFERENCE)?,
    )?;
    if flags.iter().any(|flag| *flag > 1) {
        return None;
    }
    let values = cadmpeg_f3d_native::bytes::f64s_at::<3>(
        bytes,
        marker.checked_add(LIMIT_VALUES_AFTER_SELF_REFERENCE)?,
    )?;
    if values.iter().any(|value| !value.is_finite()) {
        return None;
    }
    let code_at = marker.checked_add(LANE_CODE_AFTER_SELF_REFERENCE)?;
    let code = View::u32_le_at(bytes, code_at)?;
    if code > MAXIMUM_LANE_CODE {
        return None;
    }
    Some(JointLane {
        code: Located {
            value: code,
            offset: u64_from_index(code_at),
        },
        limits: limits_at(bytes, marker)?,
    })
}

struct MotionRecord {
    start: usize,
    end: usize,
    index: u32,
}

fn as_built_motion_joint(
    bytes: &[u8],
    motion: &MotionRecord,
    freedoms: &FreedomEntries,
    as_built: &AsBuiltJoints<'_>,
) -> Option<u32> {
    const MIN_CODE_DELTA: usize = FREEDOM_ENTRY_PREFIX.len() + 4;
    let is_type = |index, guid: &str, version| {
        as_built
            .types
            .get(u64::from(index))
            .is_some_and(|(actual, v)| v == version && actual.eq_ignore_ascii_case(guid))
    };
    let (guid, version) = as_built.types.get(u64::from(motion.index))?;
    if !guid.eq_ignore_ascii_case(MOTION_TYPE_GUID) || !matches!(version, 2 | 3) {
        return None;
    }
    let record = bytes.get(motion.start..motion.end)?;
    let count = bounded_len(
        u64::from(View::u32_le_at(record, parents::COUNT)?),
        parent_entry::LEN,
        record.len().checked_sub(parents::FIRST_REFERENCE)?,
    )?;
    if !(1..=3).contains(&count) {
        return None;
    }
    let run_end = parents::FIRST_REFERENCE.checked_add(count.checked_mul(parent_entry::LEN)?)?;
    let minimum_code = u64_from_index(
        motion
            .start
            .checked_add(run_end)?
            .checked_add(MIN_CODE_DELTA)?,
    );
    if freedoms.iter().any(|entry| {
        let width = if entry.word.value.is_some() {
            12_u64
        } else {
            4_u64
        };
        entry.code.offset < minimum_code
            || entry
                .code
                .offset
                .checked_add(width)
                .is_none_or(|end| end > u64_from_index(motion.end))
    }) {
        return None;
    }
    let mut entries = record
        .get(parents::FIRST_REFERENCE..run_end)?
        .chunks_exact(parent_entry::LEN);
    let joint = marked_record_reference(entries.next_back()?, parent_entry::REFERENCE)?;
    (as_built.joints.contains(&joint)
        && version
            .checked_add(2)
            .is_some_and(|expected| is_type(joint, JOINT_TYPE_GUID, expected))
        && entries.all(|entry| {
            marked_record_reference(entry, parent_entry::REFERENCE)
                .is_some_and(|parent| is_type(parent, OCCURRENCE_TYPE_GUID, 2))
        }))
    .then_some(joint)
}

/// The joint record a motion record belongs to.
///
/// Current generation: the marked reference at offset 24 names joint record
/// `J`, and record `J + 1` references `J`; when that record is a decoded scope
/// it is an `Assemble` scope. Older generation: the motion record is `J + 1`
/// and references `J`.
fn motion_joint(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_end: &dyn Fn(usize) -> usize,
    assemble_scopes: &HashMap<u32, bool>,
    motion: &MotionRecord,
) -> Option<u32> {
    let references = |index: u32, target: u32| {
        records
            .offsets(index)
            .first()
            .is_some_and(|&start| contains_reference(bytes, start, record_end(start), target))
    };
    if let Some(joint) = motion
        .start
        .checked_add(MOTION_JOINT_REFERENCE)
        .and_then(|at| marked_record_reference(bytes, at))
    {
        let scope = joint.checked_add(1)?;
        if joint != motion.index
            && assemble_scopes.get(&scope).copied().unwrap_or(true)
            && !records.offsets(joint).is_empty()
            && references(scope, joint)
        {
            return Some(joint);
        }
    }
    let joint = motion.index.checked_sub(1)?;
    (!records.offsets(joint).is_empty()
        && !assemble_scopes.contains_key(&motion.index)
        && contains_reference(bytes, motion.start, motion.end, joint))
    .then_some(joint)
}

/// Whether the bytes in `start..end` (after the eleven-byte header) hold a
/// marked same-segment reference to `target`.
fn contains_reference(bytes: &[u8], start: usize, end: usize, target: u32) -> bool {
    let mut needle = [0u8; 5];
    needle[0] = 1;
    needle[1..].copy_from_slice(&target.to_le_bytes());
    let Some(first) = start.checked_add(11) else {
        return false;
    };
    let Some(window) = bytes.get(first..end) else {
        return false;
    };
    find_short_needle(window, needle).any(|at| marked_record_reference(window, at) == Some(target))
}

fn partner_of(
    bytes: &[u8],
    start: usize,
    end: usize,
    target: u32,
    assemble_scopes: &HashMap<u32, bool>,
) -> bool {
    const REFERENCE_LEN: usize = 11;
    const TWO_REFERENCES_LEN: usize = 2 * REFERENCE_LEN;
    let Some(record) = bytes.get(..end) else {
        return false;
    };
    let mut needle = [0u8; 5];
    needle[0] = 1;
    needle[1..].copy_from_slice(&target.to_le_bytes());
    let Some(first) = start.checked_add(11) else {
        return false;
    };
    let Some(window) = record.get(first..) else {
        return false;
    };
    let Some(min_at) = first.checked_add(TWO_REFERENCES_LEN) else {
        return false;
    };
    find_short_needle(window, needle).any(|at| {
        let Some(at) = first.checked_add(at) else {
            return false;
        };
        if marked_record_reference(record, at) != Some(target) || at < min_at {
            return false;
        }
        at.checked_sub(REFERENCE_LEN)
            .and_then(|scope_at| marked_record_reference(record, scope_at))
            .is_some_and(|scope| {
                assemble_scopes.get(&scope) == Some(&true)
                    && at
                        .checked_sub(TWO_REFERENCES_LEN)
                        .and_then(|prev_at| marked_record_reference(record, prev_at))
                        == Some(scope)
            })
    })
}

fn self_reference(window: &[u8], at: usize, joint_index: u32) -> Option<usize> {
    const TYPED_EXTRA_LEN: usize = TYPED_LOCAL_REFERENCE_LEN - PLAIN_REFERENCE_LEN;
    if marked_record_reference(window, at) == Some(joint_index) {
        return Some(0);
    }
    (typed_local_reference_target(window, at) == Some(joint_index)).then_some(TYPED_EXTRA_LEN)
}

fn limits_at(bytes: &[u8], marker: usize) -> Option<DesignJointLimitLanes> {
    let flags_at = marker.checked_add(LIMIT_FLAGS_AFTER_SELF_REFERENCE)?;
    let mut fields = View::over_retained(bytes);
    fields.seek(flags_at)?;
    let (first_flag, second_flag) = (fields.u8()?, fields.u8()?);
    if first_flag > 1 || second_flag > 1 {
        return None;
    }
    let values_at = marker.checked_add(LIMIT_VALUES_AFTER_SELF_REFERENCE)?;
    let [maximum, minimum] = cadmpeg_f3d_native::bytes::f64s_at::<2>(bytes, values_at)?;
    if !maximum.is_finite() || !minimum.is_finite() {
        return None;
    }
    let rest_value_at = marker.checked_add(REST_VALUE_AFTER_SELF_REFERENCE)?;
    let stored_rest = marker
        .checked_add(REST_FLAG_AFTER_SELF_REFERENCE)
        .and_then(|at| fields.seek(at))
        .and_then(|()| fields.u8())
        .zip(View::f64_le_at(bytes, rest_value_at))
        .filter(|(flag, value)| *flag <= 1 && value.is_finite());
    let rest_malformed = stored_rest.is_none();
    let rest = stored_rest.and_then(|(flag, value)| {
        (flag != 0 || value.to_bits() != 0).then_some(DesignJointRest { flag, value })
    });
    Some(DesignJointLimitLanes {
        flags_offset: u64_from_index(flags_at),
        first_flag,
        second_flag,
        maximum,
        minimum,
        values_offset: u64_from_index(values_at),
        rest,
        rest_malformed,
    })
}

#[cfg(test)]
mod tests;
