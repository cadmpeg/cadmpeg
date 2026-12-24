// SPDX-License-Identifier: Apache-2.0
//! Joint motion: the freedom entries of a joint's motion record and the limit
//! lanes of its joint record.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{bounded_len, u64_from_index, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::bytes::{typed_local_reference_target, TYPED_LOCAL_REFERENCE_LEN};
use crate::container::ContainerScan;
use crate::design::assembly::{
    compact_placement_as_built_scope, rigid_as_built_scope, scope_joint_motions, separate_joint,
};
use crate::design::{design_feature_family, DesignFeatureFamily};
use crate::layout::assembly_freedom_entry as entry;
use crate::layout::assembly_motion_parent_entry as parent_entry;
use crate::layout::assembly_motion_parent_run as parents;
use crate::loss::F3dLossCode;
use crate::records::entity_header::SegmentType;
use crate::records::feature::joint_motion::{
    DesignJointActivation, DesignJointFreedomWord, DesignJointInstance, DesignJointLimitLanes,
    DesignJointMotion, DesignJointRest,
};
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::scope_joint::ScopeJoint;
use crate::records::identity::Located;
use cadmpeg_core::container::ContainerRole;

use super::scopes::shared_frames::marked_record_reference;
use crate::metastream::IndexedRecordOffsets;

pub(in crate::design::decode) mod entries;

/// A freedom entry of a free joint before its word: byte `1`, f64 `0`, and
/// f64 π. The u32 word, `1` or `3`, and the u32 code follow; a word-`1` entry
/// then stores an f64.
const FREEDOM_ENTRY_PREFIX: [u8; 17] = [
    1, 0, 0, 0, 0, 0, 0, 0, 0, 0x18, 0x2d, 0x44, 0x54, 0xfb, 0x21, 0x09, 0x40,
];
/// [`FREEDOM_ENTRY_PREFIX`] with the lock byte of a locked joint.
const LOCKED_FREEDOM_ENTRY_PREFIX: [u8; 17] = {
    let mut prefix = FREEDOM_ENTRY_PREFIX;
    prefix[entry::LOCKED] = 1;
    prefix
};
/// The bytes of a marked same-segment reference without an inline type.
const PLAIN_REFERENCE_LEN: usize = 11;
/// The word of a freedom entry whose joint is not driven to a value.
const UNDRIVEN_WORD: u32 = 3;
/// A word-`1` freedom entry whose second f64 is `0` rather than π.
const ZERO_LANE_FREEDOM_ENTRY_PREFIX: [u8; 17] =
    [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
/// The words a freedom entry stores before its code.
const FREEDOM_ENTRY_WORDS: [u32; 2] = [1, 3];
/// One freedom entry: its code with its word, and its lock byte.
#[derive(Debug, Clone, PartialEq)]
struct FreedomEntry {
    code: Located<u32>,
    word: DesignJointFreedomWord,
    locked: Located<bool>,
}
/// The freedom entries of one record.
type FreedomEntries = Vec<FreedomEntry>;

/// A record holding freedom entries.
struct EntryRecord {
    start: usize,
    index: u32,
    entries: FreedomEntries,
    source: EntrySource,
}

/// How the freedom entries of a record were found.
#[derive(Clone, Copy, PartialEq)]
enum EntrySource {
    /// By the grammar of a registered motion record, which names `joint` and
    /// states `activation`. `unparented` marks a record without a joint among
    /// its parents, whose base level names `joint`, `external` one that names a
    /// joint of another document, and `state_unread` one whose state is not
    /// read.
    Grammar {
        joint: Option<u32>,
        unparented: bool,
        external: bool,
        activation: Option<DesignJointActivation>,
        state_unread: bool,
    },
    /// By a search for the bytes of an entry.
    Search,
}
/// Offset of the joint reference in a current-generation motion record.
const MOTION_JOINT_REFERENCE: usize = 24;
/// Offsets after the joint record's self-reference marker.
const LIMIT_FLAGS_AFTER_SELF_REFERENCE: usize = 11;
const LIMIT_VALUES_AFTER_SELF_REFERENCE: usize = 23;
/// The rest flag follows the two limit flags; the rest value follows the
/// minimum.
const REST_FLAG_AFTER_SELF_REFERENCE: usize = 13;
const REST_VALUE_AFTER_SELF_REFERENCE: usize = 39;
/// A joint record's freedom lane stores its u32 code after the rest value.
const LANE_CODE_AFTER_SELF_REFERENCE: usize = 47;
/// The largest freedom code a lane stores.
const MAXIMUM_LANE_CODE: u32 = 8;

pub(crate) const JOINT_TYPE_GUID: &str = "7F5A0426-1D2A-4DC4-9F06-58631F69D2F5";
const MOTION_TYPE_GUID: &str = "8C188F11-5D1B-4E1C-8E87-AF7214CA3C83";
const OCCURRENCE_TYPE_GUID: &str = "CE2913AA-CFE0-4F04-9102-24424ED3BCFA";

/// The type version of the joint record before `scope`.
pub(crate) fn joint_record_version(
    scope: &DesignParameterScope,
    types: &[SegmentType],
) -> Option<u32> {
    let joint = u64::from(scope.record_index.checked_sub(1)?);
    let entry = crate::ids::native_stream(&scope.id)?
        .strip_prefix("f3d:")
        .and_then(crate::ids::decode_identity_key_component)?;
    types
        .iter()
        .find(|row| {
            row.type_guid.as_str().eq_ignore_ascii_case(JOINT_TYPE_GUID)
                && row.entities.values().any(|entity| *entity == joint)
                && crate::ids::native_stream(row.id())
                    .is_some_and(|stream| super::meta::meta_scope_matches_bulk(stream, &entry))
        })
        .map(|row| row.version)
}

/// The joint motions of a design, and the motion records that are not read
/// whole.
#[derive(Debug, Default)]
pub(crate) struct JointMotions {
    pub(crate) motions: Vec<DesignJointMotion>,
    /// The records of freedom entries that bind no joint record.
    pub(crate) unbound: Vec<SkippedMotion>,
    /// The registered motion records that do not follow the member grammar.
    pub(crate) ungrammatical: Vec<SkippedMotion>,
    /// The registered motion records that bind no joint and that no other
    /// record replaces.
    pub(crate) unnamed: Vec<SkippedMotion>,
    /// The registered motion records that store a state, a limit or a freedom
    /// value for a joint of another document.
    pub(crate) external: Vec<SkippedMotion>,
}

/// A motion record that is not read whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SkippedMotion {
    /// The native scope of its stream.
    pub(crate) stream: String,
    pub(crate) record_index: u32,
}

#[derive(Default)]
struct AsBuiltJoints<'a> {
    types: crate::design::decode::meta::StreamTypes<'a>,
    joints: HashSet<u32>,
    /// The scope of each joint record that an `Assemble` scope states at
    /// another index than the one before it.
    separate: HashMap<u32, u32>,
}

/// Decode the motion of every joint whose motion record carries freedom
/// entries, in every Design `BulkStream`.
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
        let stream = crate::ids::native_scope(&entry.name);
        let assemble_scopes: HashMap<u32, bool> = scopes
            .iter()
            .filter(|scope| crate::ids::native_stream(&scope.id) == Some(stream.as_str()))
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
                crate::ids::native_stream(&scope.id) == Some(stream.as_str())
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
                .filter(|scope| crate::ids::native_stream(&scope.id) == Some(stream.as_str()))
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

/// The loss of the registered motion records whose freedoms are read by a
/// search for the bytes of an entry.
pub(crate) fn motion_record_loss(ungrammatical: &[SkippedMotion]) -> Option<LossNote> {
    (!ungrammatical.is_empty()).then(|| {
        F3dLossCode::AssemblyJointMotionRecordAssumed.note(format!(
            "{} joint motion record(s) do not follow the member grammar; the freedoms, and the joint kind, are those of the entries found by their bytes, and a freedom that is driven or limited can be missing: {}",
            ungrammatical.len(),
            ungrammatical
                .iter()
                .map(|record| format!("{}#{}", record.stream, record.record_index))
                .collect::<Vec<_>>()
                .join(", ")
        ))
    })
}

/// The loss of the registered motion records without a joint among their
/// parents whose base level names no joint, or one for which they store
/// different values.
pub(crate) fn unnamed_motion_loss(unnamed: &[SkippedMotion]) -> Option<LossNote> {
    (!unnamed.is_empty()).then(|| {
        F3dLossCode::AssemblyJointMotionRecordUnbound.note(format!(
            "{} joint motion record(s) have no joint among their parents, and their base level names no joint that is read, or one for which such records store different freedoms or states; their freedoms, suppression, lock, and light bulb are not read: {}",
            unnamed.len(),
            unnamed
                .iter()
                .map(|record| format!("{}#{}", record.stream, record.record_index))
                .collect::<Vec<_>>()
                .join(", ")
        ))
    })
}

/// The loss of the registered motion records that store a state, a limit or a
/// freedom value for a joint of another document.
pub(crate) fn external_motion_loss(external: &[SkippedMotion]) -> Option<LossNote> {
    (!external.is_empty()).then(|| {
        F3dLossCode::AssemblyJointMotionRecordUnbound.note(format!(
            "{} joint motion record(s) store a limit, a freedom value, a lock, a suppression, a light bulb that is off, or an unknown state for a joint of another document; the values of these records are not read: {}",
            external.len(),
            external
                .iter()
                .map(|record| format!("{}#{}", record.stream, record.record_index))
                .collect::<Vec<_>>()
                .join(", ")
        ))
    })
}

/// The loss of the joint scopes that bind no motion record and take the
/// motion of their joint kind, in the streams where records of freedom
/// entries bind no joint record. A scope is named where a joint of `joints`
/// projects it.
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
        F3dLossCode::AssemblyJointMotionAssumedRigid.note(format!(
            "{} joint scope(s) bind no motion record and take the motion of their joint kind, rigid for a fixed joint, where {} record(s) of freedom entries of their stream bind no joint record: {}; {}",
            unmoved.len(),
            records.len(),
            unmoved.join(", "),
            records.join(", ")
        ))
    })
}

/// The scopes of `stream` that hold a joint alignment and no rigid-group
/// layout, and that no motion of `motions` binds.
fn scopes_without_motion<'s>(
    scopes: &'s [DesignParameterScope],
    stream: &str,
    motions: &[DesignJointMotion],
) -> Vec<&'s str> {
    scopes
        .iter()
        .filter(|scope| {
            crate::ids::native_stream(&scope.id) == Some(stream)
                && scope.assembly_alignment().is_some()
                && !rigid_as_built_scope(scope)
                && scope_joint_motions(scope, stream, motions).is_empty()
        })
        .map(|scope| scope.id.as_str())
        .collect()
}

/// The motions of one stream.
struct StreamMotions {
    motions: Vec<DesignJointMotion>,
    /// The index of each record of π freedom entries that binds no joint record.
    unbound: Vec<u32>,
    /// The index of each registered motion record outside the member grammar.
    ungrammatical: Vec<u32>,
    /// The index of each registered motion record that binds no joint and that
    /// no other record replaces.
    unnamed: Vec<u32>,
    /// The index of each registered motion record that stores a state, a
    /// limit or a freedom value for a joint of another document.
    external: Vec<u32>,
}

/// The motions of one stream. `assemble_scopes` names the decoded
/// scopes of the stream and whether each is an `Assemble` scope.
fn decode_stream(
    bytes: &[u8],
    entry_name: &str,
    records: &IndexedRecordOffsets,
    assemble_scopes: &HashMap<u32, bool>,
    as_built: &AsBuiltJoints<'_>,
) -> StreamMotions {
    // A record ends at the next indexed header of any record.
    let record_end = |start: usize| records.next_offset(start + 1).unwrap_or(bytes.len());
    let (mut by_record, ungrammatical) = registered_records(bytes, records, &record_end, as_built);
    let (unnamed, external) = take_unnamed(&mut by_record);
    // A registered record is read by its grammar and is not searched.
    let registered: crate::history_records::fast_map::FastSet<usize> =
        by_record.iter().map(|record| record.start).collect();
    // Freedom entries of the other records, grouped by the record that holds
    // them.
    let mut starts = memchr::memmem::find_iter(bytes, &FREEDOM_ENTRY_PREFIX)
        .chain(memchr::memmem::find_iter(
            bytes,
            &LOCKED_FREEDOM_ENTRY_PREFIX,
        ))
        .map(|at| (at, false))
        .chain(
            memchr::memmem::find_iter(bytes, &ZERO_LANE_FREEDOM_ENTRY_PREFIX).map(|at| (at, true)),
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
        // An entry lies inside the record that holds it.
        let Some(record) = bytes.get(..record_end(record_start)) else {
            continue;
        };
        let word_at = at + FREEDOM_ENTRY_PREFIX.len();
        let code_at = word_at + 4;
        let (Some(word), Some(code)) = (
            View::u32_le_at(record, word_at),
            View::u32_le_at(record, code_at),
        ) else {
            continue;
        };
        if !FREEDOM_ENTRY_WORDS.contains(&word) || (zero_second_value && word != 1) {
            continue;
        }
        let value = match word {
            1 => match crate::bytes::f64s_at::<1>(record, code_at + 4) {
                Some([value]) if value.is_finite() => Some(value),
                _ => continue,
            },
            _ => None,
        };
        let located = Located {
            value: code,
            offset: u64_from_index(code_at),
        };
        let entry = FreedomEntry {
            code: located,
            word: DesignJointFreedomWord {
                word,
                maximum: zero_second_value.then_some(0.0),
                value,
                expression: None,
            },
            locked: Located {
                value: bytes.get(at + entry::LOCKED) == Some(&1),
                offset: u64_from_index(at + entry::LOCKED),
            },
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
    // Records of π entries that bind no joint, with their extents: a partner
    // of a bound motion record is not one of them.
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
        // A record found by its bytes that holds π entries stores no zero-lane
        // entry, and none of its locked entries is read.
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
            // The base level names the joint of a compact `As-built` scope too.
            joint.filter(|joint| unparented || !as_built.joints.contains(joint))
        });
        // The state of the record belongs to the joint of an `Assemble` or
        // `As-built` scope.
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
            // A partner record repeats the entries and names a scope.
            let partner = marked_record_reference(bytes, motion.start + MOTION_JOINT_REFERENCE)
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
        let lanes = freedom_lanes(
            bytes,
            joint_start,
            record_end(joint_start),
            joint_index,
            &freedoms,
        );
        // Only a freedom has limits.
        let limits = if freedoms.is_empty() {
            None
        } else {
            joint_limits(bytes, joint_start, record_end(joint_start), joint_index)
        };
        out.push(DesignJointMotion {
            id: crate::ids::native_scoped_id(entry_name, "design-joint-motion", motion_start),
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
    // A partner record repeats the entries of a motion record: two marked
    // references to one `Assemble` scope precede its reference to that
    // record, wherever the references stand.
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
    // A joint record with no motion record states its freedoms in lanes. A
    // scope whose stated joint record is withheld takes the record before it.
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
        let joint_end = record_end(joint_start);
        let Some((lanes, lanes_malformed)) =
            joint_lanes(bytes, joint_start, joint_end, joint_index)
        else {
            continue;
        };
        if lanes.is_empty() && !lanes_malformed {
            continue;
        }
        let (freedoms, lanes) = lanes
            .into_iter()
            .map(|lane| (lane.code, Some(lane.limits)))
            .unzip();
        out.push(DesignJointMotion {
            id: crate::ids::native_scoped_id(entry_name, "design-joint-motion", joint_start),
            joint_record_index: joint_index,
            joint_byte_offset: u64_from_index(joint_start),
            motion_record_index: joint_index,
            motion_byte_offset: u64_from_index(joint_start),
            freedoms,
            lanes,
            entry_words: Vec::new(),
            lanes_malformed,
            instances: Vec::new(),
            limits: joint_limits(bytes, joint_start, joint_end, joint_index),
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

/// The freedom codes and the state that a motion record stores.
type StoredValues = (Vec<u32>, Option<(Option<bool>, bool, bool)>);

/// The lock, the suppression, and the light bulb of `activation`.
fn state_values(activation: Option<DesignJointActivation>) -> Option<(Option<bool>, bool, bool)> {
    activation.map(|activation| {
        (
            activation.locked.map(|lock| lock.value),
            activation.suppressed.value,
            activation.light_bulb.value,
        )
    })
}

/// Settle the joint of each registered record without a joint among its
/// parents. Such a record binds no joint where a record with a joint parent
/// names the same one, or where the records without one store different codes or
/// states for it. Give the index of each record that is left without a joint
/// and has no record with a joint parent in its place, and then of each record
/// that stores a state, a limit or a freedom value for a joint of another
/// document.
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

/// Keep the first of several motion records that name one joint and store the
/// same freedom codes. A joint inside a component that several occurrences
/// place has one motion record for each of them. The kept motion states an
/// activation only where every record stores the same one, and holds the entry
/// words of each record that differ from its own.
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
    let mut index = 0;
    motions.retain(|_| {
        index += 1;
        !dropped.contains(&(index - 1))
    });
}

/// The registered motion records of a stream, in record order, and the index of
/// each registered record that does not follow the grammar, which is left to the
/// search for its entries.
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
        let Ok(index) = u32::try_from(*entity) else {
            continue;
        };
        let Some(&start) = records.offsets(index).first() else {
            continue;
        };
        let motion =
            entries::registered_motion(bytes, start, record_end(start), *version, |target| {
                as_built.types.get(&target).map(|(guid, _)| *guid)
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

/// One freedom lane of a joint record that stores its freedoms itself.
struct JointLane {
    code: Located<u32>,
    limits: DesignJointLimitLanes,
}

/// The freedom lanes of a joint record, in record order: each lane is u32 `1`,
/// the marked self-reference, the three limit and rest flags eleven bytes
/// after it, the maximum, minimum and rest values twenty-three bytes after
/// it, and the u32 freedom code forty-seven bytes after it. In a record where
/// a self-reference opens a lane, a self-reference that does not open a
/// complete, valid lane is skipped and marks the record malformed; the lanes
/// that read are kept. `None` when the record is out of bounds.
fn joint_lanes(
    bytes: &[u8],
    joint_start: usize,
    joint_end: usize,
    joint_index: u32,
) -> Option<(Vec<JointLane>, bool)> {
    let bytes = bytes.get(..joint_end)?;
    let window = bytes.get(joint_start + 11..)?;
    let mut needle = [0u8; 5];
    needle[0] = 1;
    needle[1..].copy_from_slice(&joint_index.to_le_bytes());
    let mut lanes = Vec::new();
    let (mut opened, mut malformed) = (false, false);
    for (at, typed) in memchr::memmem::find_iter(window, &needle)
        .filter_map(|at| Some((at, self_reference(window, at, joint_index)?)))
    {
        let marker = joint_start + 11 + at;
        let opens = marker
            .checked_sub(4)
            .and_then(|at| View::u32_le_at(bytes, at))
            .is_some_and(|word| word == 1);
        opened |= opens;
        match joint_lane(bytes, marker + typed).filter(|_| opens) {
            Some(lane) => lanes.push(lane),
            None => malformed = true,
        }
    }
    // A record none of whose self-references opens a lane states no lanes.
    Some((lanes, opened && malformed))
}

/// The lane of the joint record that states the limits of each of `freedoms`,
/// matched by its code: the one self-reference after u32 `1` whose code is
/// that of the freedom. `None` where no such lane reads or its limit flags or
/// values are refused. Empty when no self-reference opens a lane.
fn freedom_lanes(
    bytes: &[u8],
    joint_start: usize,
    joint_end: usize,
    joint_index: u32,
    freedoms: &[Located<u32>],
) -> Vec<Option<DesignJointLimitLanes>> {
    let first = joint_start + 11;
    let Some((bytes, window)) = bytes
        .get(..joint_end)
        .and_then(|bytes| Some((bytes, bytes.get(first..)?)))
    else {
        return Vec::new();
    };
    let mut needle = [0u8; 5];
    needle[0] = 1;
    needle[1..].copy_from_slice(&joint_index.to_le_bytes());
    let opened = memchr::memmem::find_iter(window, &needle)
        .filter_map(|at| Some((first + at, self_reference(window, at, joint_index)?)))
        .filter(|(marker, _)| View::u32_le_at(bytes, marker - 4) == Some(1))
        .map(|(marker, typed)| {
            let marker = marker + typed;
            (
                View::u32_le_at(bytes, marker + LANE_CODE_AFTER_SELF_REFERENCE),
                marker,
            )
        })
        .collect::<Vec<_>>();
    if opened.is_empty() {
        return Vec::new();
    }
    freedoms
        .iter()
        .map(|freedom| {
            let mut stored = opened
                .iter()
                .filter(|(code, _)| *code == Some(freedom.value));
            match (stored.next(), stored.next()) {
                (Some((_, marker)), None) => limits_at(bytes, *marker),
                _ => None,
            }
        })
        .collect()
}

/// The lane whose self-reference ends eleven bytes after `marker`, when its flags are
/// `0` or `1`, its values are finite, its code is at most
/// [`MAXIMUM_LANE_CODE`], and it lies within `bytes`.
fn joint_lane(bytes: &[u8], marker: usize) -> Option<JointLane> {
    let flags = bytes.get(
        marker + LIMIT_FLAGS_AFTER_SELF_REFERENCE..marker + REST_FLAG_AFTER_SELF_REFERENCE + 1,
    )?;
    if flags.iter().any(|flag| *flag > 1) {
        return None;
    }
    let values = crate::bytes::f64s_at::<3>(bytes, marker + LIMIT_VALUES_AFTER_SELF_REFERENCE)?;
    if values.iter().any(|value| !value.is_finite()) {
        return None;
    }
    let code_at = marker + LANE_CODE_AFTER_SELF_REFERENCE;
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

/// A record holding freedom entries: its header offset, end, and index.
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
    let is_type = |index, guid: &str, version| {
        as_built
            .types
            .get(&u64::from(index))
            .is_some_and(|(actual, v)| *v == version && actual.eq_ignore_ascii_case(guid))
    };
    let &(guid, version) = as_built.types.get(&u64::from(motion.index))?;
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
    let run_end = parents::FIRST_REFERENCE + count * parent_entry::LEN;
    let minimum_code = u64_from_index(motion.start + run_end + FREEDOM_ENTRY_PREFIX.len() + 4);
    if freedoms.iter().any(|entry| {
        let width = if entry.word.value.is_some() { 12 } else { 4 };
        entry.code.offset < minimum_code || entry.code.offset + width > u64_from_index(motion.end)
    }) {
        return None;
    }
    let mut entries = record
        .get(parents::FIRST_REFERENCE..run_end)?
        .chunks_exact(parent_entry::LEN);
    let joint = marked_record_reference(entries.next_back()?, parent_entry::REFERENCE)?;
    (as_built.joints.contains(&joint)
        && is_type(joint, JOINT_TYPE_GUID, version + 2)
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
    if let Some(joint) = marked_record_reference(bytes, motion.start + MOTION_JOINT_REFERENCE) {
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
    let Some(window) = bytes.get(start + 11..end) else {
        return false;
    };
    memchr::memmem::find_iter(window, &needle)
        .any(|at| marked_record_reference(window, at) == Some(target))
}

/// Whether the record in `start..end` is a partner of the motion record
/// `target`: a marked reference to `target` is preceded by two marked
/// references to the same `Assemble` scope.
fn partner_of(
    bytes: &[u8],
    start: usize,
    end: usize,
    target: u32,
    assemble_scopes: &HashMap<u32, bool>,
) -> bool {
    const REFERENCE_LEN: usize = 11;
    let Some(record) = bytes.get(..end) else {
        return false;
    };
    let mut needle = [0u8; 5];
    needle[0] = 1;
    needle[1..].copy_from_slice(&target.to_le_bytes());
    let first = start + 11;
    let Some(window) = record.get(first..) else {
        return false;
    };
    memchr::memmem::find_iter(window, &needle).any(|at| {
        let at = first + at;
        if marked_record_reference(record, at) != Some(target) || at < first + 2 * REFERENCE_LEN {
            return false;
        }
        marked_record_reference(record, at - REFERENCE_LEN).is_some_and(|scope| {
            assemble_scopes.get(&scope) == Some(&true)
                && marked_record_reference(record, at - 2 * REFERENCE_LEN) == Some(scope)
        })
    })
}

/// The limit lanes after the joint record's first self-reference.
fn joint_limits(
    bytes: &[u8],
    joint_start: usize,
    joint_end: usize,
    joint_index: u32,
) -> Option<DesignJointLimitLanes> {
    let bytes = bytes.get(..joint_end)?;
    let window = bytes.get(joint_start + 11..)?;
    let mut needle = [0u8; 5];
    needle[0] = 1;
    needle[1..].copy_from_slice(&joint_index.to_le_bytes());
    let marker = memchr::memmem::find_iter(window, &needle)
        .find_map(|at| Some(at + self_reference(window, at, joint_index)?))?;
    limits_at(bytes, joint_start + 11 + marker)
}

/// The bytes that the reference to `joint_index` at `at` is longer than the
/// plain reference: zero, or the inline type of a typed one. The lane fields
/// follow the reference.
fn self_reference(window: &[u8], at: usize, joint_index: u32) -> Option<usize> {
    if marked_record_reference(window, at) == Some(joint_index) {
        return Some(0);
    }
    (typed_local_reference_target(window, at) == Some(joint_index))
        .then_some(TYPED_LOCAL_REFERENCE_LEN - PLAIN_REFERENCE_LEN)
}

/// The limit lanes after the self-reference that ends eleven bytes after
/// `marker`, in the joint record that ends `bytes`.
fn limits_at(bytes: &[u8], marker: usize) -> Option<DesignJointLimitLanes> {
    let flags_at = marker + LIMIT_FLAGS_AFTER_SELF_REFERENCE;
    let mut fields = View::over_retained(bytes);
    fields.seek(flags_at)?;
    let (first_flag, second_flag) = (fields.u8()?, fields.u8()?);
    if first_flag > 1 || second_flag > 1 {
        return None;
    }
    let values_at = marker + LIMIT_VALUES_AFTER_SELF_REFERENCE;
    let [maximum, minimum] = crate::bytes::f64s_at::<2>(bytes, values_at)?;
    if !maximum.is_finite() || !minimum.is_finite() {
        return None;
    }
    let rest_value_at = marker + REST_VALUE_AFTER_SELF_REFERENCE;
    let stored_rest = fields
        .seek(marker + REST_FLAG_AFTER_SELF_REFERENCE)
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
