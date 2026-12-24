// SPDX-License-Identifier: Apache-2.0
//! Chamfer set lists named by the prefix of a parameter-owned `Chamfer` scope.

use super::shared_frames::distinct_marked_references;
use super::shared_frames::marked_record_reference;
use super::shared_frames::MARKED_REFERENCE_LEN;
use crate::bytes::{take_reference, Reference};
use crate::design::design_feature_family;
use crate::design::DesignFeatureFamily;
use crate::ids::native_stream;
use crate::layout::chamfer_scope_prologue as prologue;
use crate::layout::chamfer_set_compact_equal as compact;
use crate::layout::chamfer_set_distance_angle as distance_angle;
use crate::layout::chamfer_set_equal as equal;
use crate::layout::chamfer_set_equal_face_group as equal_face_group;
use crate::layout::chamfer_set_two_distances as two_distances;
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::chamfer_set::{
    DesignChamferCornerType, DesignChamferSet, DesignChamferSetList, DesignChamferSetListForm,
    DesignChamferSetSpec, DesignChamferSpecification,
};
use crate::records::feature::scope::DesignParameterScope;
use crate::records::parameters::DesignParameterOwner;
use cadmpeg_core::decode::View;

const INDEXED_HEADER_LEN: usize = 11;
const ENTRY_LEN: usize = 10;
const ENTITY_GUID_CODE_UNITS: u32 = 36;

/// Source kinds of an equal-distance or distance-angle distance.
pub(crate) const DISTANCE_KINDS: &[&str] = &["Distance", "leftDistance"];
/// Source kinds of a two-distance first distance.
pub(crate) const FIRST_DISTANCE_KINDS: &[&str] = &["Distance 1", "leftDistance"];
/// Source kinds of a two-distance second distance.
pub(crate) const SECOND_DISTANCE_KINDS: &[&str] = &["Distance 2", "rightDistance"];

/// Whether a two-distance pair of source kinds belongs to one namespace.
pub(crate) fn two_distance_kinds_pair(first: &str, second: &str) -> bool {
    matches!(
        (first, second),
        ("Distance 1", "Distance 2") | ("leftDistance", "rightDistance")
    )
}
/// Source kinds of a distance-angle angle.
pub(crate) const ANGLE_KINDS: &[&str] = &["Angle", "Rotate Angle", "rotateAngle"];

/// The frame of a Chamfer scope and the offset of the word after its prologue.
fn chamfer_prefix<'a>(bytes: &'a [u8], scope: &DesignParameterScope) -> Option<(&'a [u8], usize)> {
    if design_feature_family(&scope.kind()) != Some(DesignFeatureFamily::Chamfer) {
        return None;
    }
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let end = start.checked_add(usize::try_from(scope.frame_length()).ok()?)?;
    let frame = bytes.get(start..end)?;
    if frame.get(prologue::ZERO_RUN_9..prologue::PROLOGUE_BYTE)? != [0; 9] {
        return None;
    }
    let cursor = match *frame.get(prologue::PROLOGUE_BYTE)? {
        0 => prologue::LEN,
        1 if View::u32_le_at(frame, prologue::LEN)? == 0 => prologue::LEN + 4,
        _ => return None,
    };
    Some((frame, cursor))
}

pub(super) fn chamfer_set_list(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
) -> Option<DesignChamferSetList> {
    let (frame, cursor) = chamfer_prefix(bytes, scope)?;
    let corner_type = match View::u32_le_at(frame, cursor)? {
        1 => DesignChamferCornerType::Chamfer,
        2 => DesignChamferCornerType::Miter,
        3 => DesignChamferCornerType::Blend,
        _ => return None,
    };
    let marker = cursor + 4;
    [
        (DesignChamferSetListForm::Current, &[0, 1][..]),
        (DesignChamferSetListForm::Compact, &[1][..]),
        (DesignChamferSetListForm::CompactZero, &[0][..]),
    ]
    .into_iter()
    .find_map(|(form, run)| {
        if !frame.get(marker..)?.starts_with(run) {
            return None;
        }
        let (entry_keys, sets) = set_run(bytes, records, scope, (frame, marker + run.len()))?;
        Some(DesignChamferSetList {
            form,
            corner_type,
            entry_keys,
            sets,
        })
    })
}

/// The entry keys and the sets of the run at `cursor`, which starts with the
/// entry count.
fn set_run(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    (frame, mut cursor): (&[u8], usize),
) -> Option<(Vec<u64>, Vec<DesignChamferSet>)> {
    let entry_count = View::u32_le_at(frame, cursor)?;
    cursor += 4;
    if entry_count == 0 || usize::try_from(entry_count).ok()? > frame.len() / ENTRY_LEN {
        return None;
    }
    let mut entry_sets = Vec::new();
    let mut entry_keys = Vec::new();
    let mut previous_key = 0;
    for _ in 0..entry_count {
        let [set_number, 0] = *frame.get(cursor + 8..cursor + ENTRY_LEN)? else {
            return None;
        };
        let key = View::u64_le_at(frame, cursor)?;
        if key <= previous_key || set_number == 0 {
            return None;
        }
        previous_key = key;
        entry_keys.push(key);
        entry_sets.push(u32::from(set_number));
        cursor += ENTRY_LEN;
    }
    let count = View::u32_le_at(frame, cursor)?;
    cursor += 4;
    let set_references = distinct_marked_references(frame, &mut cursor, count)?;
    let group_count = View::u32_le_at(frame, cursor)?;
    cursor += 4;
    let group_references = distinct_marked_references(frame, &mut cursor, group_count)?;
    if View::u32_le_at(frame, cursor)? != ENTITY_GUID_CODE_UNITS {
        return None;
    }
    let set_entry_counts = set_entry_counts(&entry_sets, count)?;
    let mut sets = Vec::new();
    let mut groups = group_references.into_iter();
    for ((set_number, entries), set_record_index) in
        set_entry_counts.into_iter().zip(set_references)
    {
        let set = chamfer_set(
            bytes,
            records,
            (set_record_index, set_number, entries),
            scope,
        )?;
        if groups.next() != Some(set.group_record_index)
            || set
                .face_group_record_index
                .is_some_and(|face_group| groups.next() != Some(face_group))
        {
            return None;
        }
        sets.push(set);
    }
    if sets.is_empty() || groups.next().is_some() {
        return None;
    }
    Some((entry_keys, sets))
}

/// The number of each set and its entry count, in increasing set-number
/// order, when the entries name exactly `set_count` sets.
pub(super) fn set_entry_counts(entry_sets: &[u32], set_count: u32) -> Option<Vec<(u32, u32)>> {
    let mut counts = std::collections::BTreeMap::new();
    for &number in entry_sets {
        if number == 0 {
            return None;
        }
        let slot = counts.entry(number).or_insert(0_u32);
        *slot = slot.checked_add(1)?;
    }
    (u32::try_from(counts.len()).ok()? == set_count).then(|| counts.into_iter().collect())
}

/// The specification that the prefix of a Chamfer scope stores in place of a
/// set list: its kind, three nullable owner references, and its groups.
pub(super) fn chamfer_specification(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Option<DesignChamferSpecification> {
    let (frame, mut cursor) = chamfer_prefix(bytes, scope)?;
    let kind = View::u32_le_at(frame, cursor)?;
    if *frame.get(cursor + 4)? != 1 {
        return None;
    }
    cursor += 5;
    let mut owner = || match take_reference(frame, &mut cursor)? {
        Reference::Null => Some(None),
        reference => u32::try_from(reference.into_local()?.0).ok().map(Some),
    };
    let spec = match (kind, [owner()?, owner()?, owner()?]) {
        (1, [Some(distance_owner_record_index), None, None]) => {
            DesignChamferSetSpec::EqualDistance {
                distance_owner_record_index,
            }
        }
        (2, [Some(first_owner_record_index), Some(second_owner_record_index), None]) => {
            DesignChamferSetSpec::TwoDistances {
                first_owner_record_index,
                second_owner_record_index,
            }
        }
        (3, [Some(distance_owner_record_index), None, Some(angle_owner_record_index)]) => {
            DesignChamferSetSpec::DistanceAngle {
                distance_owner_record_index,
                angle_owner_record_index,
            }
        }
        _ => return None,
    };
    let group_count = View::u32_le_at(frame, cursor)?;
    cursor += 4;
    if group_count == 0 || usize::try_from(group_count).ok()? > frame.len() / MARKED_REFERENCE_LEN {
        return None;
    }
    let mut group_record_indices = Vec::new();
    for _ in 0..group_count {
        let (group, _) = take_reference(frame, &mut cursor)?.into_local()?;
        group_record_indices.push(u32::try_from(group).ok()?);
    }
    if View::u32_le_at(frame, cursor)? != ENTITY_GUID_CODE_UNITS
        || !names_scope_groups(scope, &group_record_indices)
    {
        return None;
    }
    Some(DesignChamferSpecification {
        spec,
        group_record_indices,
    })
}

/// Whether `groups` are distinct members of the reference table of `scope`.
pub(crate) fn names_scope_groups(scope: &DesignParameterScope, groups: &[u32]) -> bool {
    let mut seen = std::collections::HashSet::new();
    groups.iter().all(|group| {
        seen.insert(group)
            && scope
                .reference_members()
                .values()
                .any(|member| member == group)
    })
}

/// Dimensional specification a set form stores.
#[derive(Clone, Copy)]
enum SpecForm {
    EqualDistance,
    TwoDistances,
    DistanceAngle,
}

/// Byte layout of one chamfer set form.
struct SetForm {
    len: usize,
    tangent_chain: usize,
    distance_reversed: Option<usize>,
    spec: SpecForm,
    owners: [usize; 2],
    owner_count: usize,
    kind: (usize, u32),
    group: usize,
    face_group: Option<usize>,
    set_number: usize,
    one_byte: Option<usize>,
    auxiliary: usize,
    scope: usize,
}

const SET_FORMS: [SetForm; 5] = [
    SetForm {
        len: equal::LEN,
        tangent_chain: equal::TANGENT_CHAIN,
        distance_reversed: None,
        spec: SpecForm::EqualDistance,
        owners: [equal::DISTANCE_OWNER_REFERENCE, 0],
        owner_count: 1,
        kind: (equal::SPEC_KIND, equal::SPEC_KIND_VALUE),
        group: equal::EDGE_GROUP_REFERENCE,
        face_group: None,
        set_number: equal::SET_NUMBER,
        one_byte: Some(equal::FIXED_BYTE),
        auxiliary: equal::AUXILIARY_REFERENCE,
        scope: equal::SCOPE_REFERENCE,
    },
    SetForm {
        len: equal_face_group::LEN,
        tangent_chain: equal_face_group::TANGENT_CHAIN,
        distance_reversed: None,
        spec: SpecForm::EqualDistance,
        owners: [equal_face_group::DISTANCE_OWNER_REFERENCE, 0],
        owner_count: 1,
        kind: (
            equal_face_group::SPEC_KIND,
            equal_face_group::SPEC_KIND_VALUE,
        ),
        group: equal_face_group::EDGE_GROUP_REFERENCE,
        face_group: Some(equal_face_group::FACE_GROUP_REFERENCE),
        set_number: equal_face_group::SET_NUMBER,
        one_byte: Some(equal_face_group::FIXED_BYTE),
        auxiliary: equal_face_group::AUXILIARY_REFERENCE,
        scope: equal_face_group::SCOPE_REFERENCE,
    },
    SetForm {
        len: two_distances::LEN,
        tangent_chain: two_distances::TANGENT_CHAIN,
        distance_reversed: Some(two_distances::DISTANCE_REVERSED),
        spec: SpecForm::TwoDistances,
        owners: [
            two_distances::FIRST_DISTANCE_OWNER_REFERENCE,
            two_distances::SECOND_DISTANCE_OWNER_REFERENCE,
        ],
        owner_count: 2,
        kind: (two_distances::SPEC_KIND, two_distances::SPEC_KIND_VALUE),
        group: two_distances::EDGE_GROUP_REFERENCE,
        face_group: None,
        set_number: two_distances::SET_NUMBER,
        one_byte: Some(two_distances::FIXED_BYTE),
        auxiliary: two_distances::AUXILIARY_REFERENCE,
        scope: two_distances::SCOPE_REFERENCE,
    },
    SetForm {
        len: distance_angle::LEN,
        tangent_chain: distance_angle::TANGENT_CHAIN,
        distance_reversed: Some(distance_angle::DISTANCE_REVERSED),
        spec: SpecForm::DistanceAngle,
        owners: [
            distance_angle::DISTANCE_OWNER_REFERENCE,
            distance_angle::ANGLE_OWNER_REFERENCE,
        ],
        owner_count: 2,
        kind: (distance_angle::SPEC_KIND, distance_angle::SPEC_KIND_VALUE),
        group: distance_angle::EDGE_GROUP_REFERENCE,
        face_group: None,
        set_number: distance_angle::SET_NUMBER,
        one_byte: Some(distance_angle::FIXED_BYTE),
        auxiliary: distance_angle::AUXILIARY_REFERENCE,
        scope: distance_angle::SCOPE_REFERENCE,
    },
    SetForm {
        len: compact::LEN,
        tangent_chain: compact::TANGENT_CHAIN,
        distance_reversed: None,
        spec: SpecForm::EqualDistance,
        owners: [compact::DISTANCE_OWNER_REFERENCE, 0],
        owner_count: 1,
        kind: (compact::SPEC_KIND, compact::SPEC_KIND_VALUE),
        group: compact::EDGE_GROUP_REFERENCE,
        face_group: None,
        set_number: compact::SET_NUMBER,
        one_byte: None,
        auxiliary: compact::AUXILIARY_REFERENCE,
        scope: compact::SCOPE_REFERENCE,
    },
];

impl SetForm {
    /// Whether every byte outside the named fields of `frame` is zero.
    fn unnamed_bytes_are_zero(&self, frame: &[u8]) -> bool {
        let mut fields = vec![
            (0, INDEXED_HEADER_LEN),
            (self.tangent_chain, 1),
            (self.kind.0, 4),
            (self.group, MARKED_REFERENCE_LEN),
            (self.set_number, 4),
            (self.auxiliary, MARKED_REFERENCE_LEN),
            (self.scope, MARKED_REFERENCE_LEN),
        ];
        fields.extend(
            self.owners
                .iter()
                .take(self.owner_count)
                .map(|at| (*at, MARKED_REFERENCE_LEN)),
        );
        fields.extend(self.face_group.map(|at| (at, MARKED_REFERENCE_LEN)));
        fields.extend(self.one_byte.map(|at| (at, 1)));
        fields.extend(self.distance_reversed.map(|at| (at, 1)));
        frame.iter().enumerate().all(|(at, byte)| {
            *byte == 0
                || fields
                    .iter()
                    .any(|(start, width)| (*start..start + width).contains(&at))
        })
    }
}

/// The chamfer set record `record_index` with 1-based `set_number` and
/// `entry_count` prefix entries, admitted in exactly one form.
fn chamfer_set(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    (record_index, set_number, entry_count): (u32, u32, u32),
    scope: &DesignParameterScope,
) -> Option<DesignChamferSet> {
    let mut frames = records.frames(record_index);
    let (start, end) = frames.next()?;
    if frames.next().is_some() {
        return None;
    }
    let frame = bytes.get(start..end)?;
    let mut matches = SET_FORMS.iter().filter_map(|form| {
        if frame.len() != form.len
            || !matches!(frame.get(form.tangent_chain), Some(0 | 1))
            || form
                .distance_reversed
                .is_some_and(|at| !matches!(frame.get(at), Some(0 | 1)))
            || View::u32_le_at(frame, form.kind.0)? != form.kind.1
            || View::u32_le_at(frame, form.set_number)? != set_number
            || form.one_byte.is_some_and(|at| frame.get(at) != Some(&1))
            || marked_record_reference(frame, form.scope)? != scope.record_index
            || !form.unnamed_bytes_are_zero(frame)
        {
            return None;
        }
        let owner = |slot| marked_record_reference(frame, form.owners[slot]);
        let spec = match form.spec {
            SpecForm::EqualDistance => DesignChamferSetSpec::EqualDistance {
                distance_owner_record_index: owner(0)?,
            },
            SpecForm::TwoDistances => DesignChamferSetSpec::TwoDistances {
                first_owner_record_index: owner(0)?,
                second_owner_record_index: owner(1)?,
            },
            SpecForm::DistanceAngle => DesignChamferSetSpec::DistanceAngle {
                distance_owner_record_index: owner(0)?,
                angle_owner_record_index: owner(1)?,
            },
        };
        Some(DesignChamferSet {
            record_index,
            byte_offset: u64::try_from(start).ok()?,
            frame_length: u64::try_from(form.len).ok()?,
            group_record_index: marked_record_reference(frame, form.group)?,
            face_group_record_index: match form.face_group {
                Some(at) => Some(marked_record_reference(frame, at)?),
                None => None,
            },
            spec,
            auxiliary_record_index: marked_record_reference(frame, form.auxiliary)?,
            entry_count,
            tangent_chain: frame.get(form.tangent_chain) == Some(&1),
            distance_reversed: form
                .distance_reversed
                .is_some_and(|at| frame.get(at) == Some(&1)),
        })
    });
    let set = matches.next()?;
    matches.next().is_none().then_some(set)
}

/// Owners of one set's specification in slot order: the distance or first
/// distance, then the second distance or angle.
pub(crate) fn spec_owners(spec: DesignChamferSetSpec) -> [Option<u32>; 2] {
    match spec {
        DesignChamferSetSpec::EqualDistance {
            distance_owner_record_index,
        } => [Some(distance_owner_record_index), None],
        DesignChamferSetSpec::TwoDistances {
            first_owner_record_index,
            second_owner_record_index,
        } => [
            Some(first_owner_record_index),
            Some(second_owner_record_index),
        ],
        DesignChamferSetSpec::DistanceAngle {
            distance_owner_record_index,
            angle_owner_record_index,
        } => [
            Some(distance_owner_record_index),
            Some(angle_owner_record_index),
        ],
    }
}

/// Whether the sets of `list`, taken in the reference-table order of their
/// edge groups, name owners in increasing owner-local order in each slot, so
/// that they assign the same specification to each group as owner order does.
pub(crate) fn agrees_with_owner_order(
    scope: &DesignParameterScope,
    list: &DesignChamferSetList,
    parameter_owners: &[DesignParameterOwner],
) -> Option<bool> {
    let stream = native_stream(&scope.id);
    let local_ordinal = |owner_record_index: u32| {
        let mut owners = parameter_owners.iter().filter(|owner| {
            native_stream(owner.id()) == stream
                && owner.scope_record_index() == scope.record_index
                && owner.record_index() == owner_record_index
        });
        let owner = owners.next()?;
        owners.next().is_none().then(|| owner.local_ordinal())
    };
    let mut ordered = Vec::new();
    for set in &list.sets {
        let position = scope
            .reference_members()
            .values()
            .position(|member| *member == set.group_record_index)?;
        ordered.push((position, spec_owners(set.spec)));
    }
    ordered.sort_by_key(|(position, _)| *position);
    for slot in 0..2 {
        let mut previous = None;
        for (_, owners) in &ordered {
            if let Some(owner) = owners[slot] {
                let ordinal = local_ordinal(owner)?;
                if previous.is_some_and(|previous| ordinal <= previous) {
                    return Some(false);
                }
                previous = Some(ordinal);
            }
        }
    }
    Some(true)
}

pub(crate) fn chamfer_set_conflicts(
    scopes: &[DesignParameterScope],
    parameter_owners: &[DesignParameterOwner],
) -> Vec<String> {
    scopes
        .iter()
        .filter(|scope| {
            scope.chamfer_sets().is_some_and(|sets| {
                agrees_with_owner_order(scope, sets, parameter_owners) == Some(false)
            })
        })
        .map(|scope| scope.id.clone())
        .collect()
}

pub(crate) fn chamfer_set_conflict_loss(
    conflicts: &[String],
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    (!conflicts.is_empty()).then(|| {
        crate::loss::F3dLossCode::FeatureChamferSetConflict.note(format!(
            "{} Chamfer scope(s) pair edge groups and specifications in another order than owner-local order; their explicit set references are retained: {}.",
            conflicts.len(),
            conflicts.join(", ")
        ))
    })
}
