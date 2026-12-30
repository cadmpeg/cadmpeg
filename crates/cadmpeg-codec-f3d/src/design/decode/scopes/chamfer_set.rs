// SPDX-License-Identifier: Apache-2.0
//! Chamfer set lists named by the prefix of a parameter-owned `Chamfer` scope.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::chamfer_specification::chamfer_specification;
use super::fixed_parameters::exact_fixed_chamfer_parameters;
use super::shared_frames::{
    distinct_marked_references, treatment_scope_prologue, zero_run_end, Members,
};
use crate::design::decode::scope_tables::{
    member_byte_of_version, single_version, SCOPE_MEMBER_TYPE,
};
use crate::design::DesignFeatureFamily;
use crate::layout::chamfer_set_head as head;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::records::entity_header::SegmentType;
use cadmpeg_f3d_native::records::feature::chamfer_set::{
    ChamferSetLayout, DesignChamferCornerType, DesignChamferScope, DesignChamferSet,
    DesignChamferSetList, DesignChamferSetSpec,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::parameters::DesignParameterOwner;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::HashMap;

const ENTRY_LEN: usize = 10;
const ENTITY_GUID_CODE_UNITS: u32 = 36;
const SET_TYPE_GUID: &str = "0D383DB2-A6E5-48C7-82D5-ED3DD0C275C5";

pub(crate) const DISTANCE_KINDS: &[&str] = &["Distance", "leftDistance"];
pub(crate) const FIRST_DISTANCE_KINDS: &[&str] = &["Distance 1", "leftDistance"];
pub(crate) const SECOND_DISTANCE_KINDS: &[&str] = &["Distance 2", "rightDistance"];

pub(crate) fn two_distance_kinds_pair(first: &str, second: &str) -> bool {
    matches!(
        (first, second),
        ("Distance 1", "Distance 2") | ("leftDistance", "rightDistance")
    )
}
pub(crate) const ANGLE_KINDS: &[&str] = &["Angle", "Rotate Angle", "rotateAngle"];

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct ChamferVersions {
    pub(super) scope: Option<u32>,
    pub(super) set: Option<u32>,
    pub(super) item: Option<u32>,
}

impl ChamferVersions {
    pub(super) fn from_rows(rows: &HashMap<u32, &SegmentType>) -> Self {
        let version = |guid: &str| {
            let rows = rows.values();
            single_version(rows.map(|row| (row.type_guid.as_str(), row.version)), guid)
        };
        Self {
            scope: None,
            set: version(SET_TYPE_GUID),
            item: version(SCOPE_MEMBER_TYPE),
        }
    }

    pub(super) fn of_scope(
        self,
        scope: &DesignParameterScope,
        rows: &HashMap<u32, &SegmentType>,
    ) -> Self {
        Self {
            scope: rows.get(&scope.class_tag.code()).map(|row| row.version),
            ..self
        }
    }

    fn layout(self) -> Option<ListLayout> {
        let (zero_bytes, reversal_byte) = match (self.scope?, self.set?) {
            (3, 2) => (1, true),
            (2, 2) => (0, true),
            (2, 0) => (0, false),
            _ => return None,
        };
        Some(ListLayout {
            zero_bytes,
            set: ChamferSetLayout {
                reversal_byte,
                item_byte: member_byte_of_version(self.item?)?,
            },
        })
    }
}

#[derive(Clone, Copy)]
struct ListLayout {
    zero_bytes: usize,
    set: ChamferSetLayout,
}

/// The statement of a Chamfer scope: its set list, or else the specification
/// that the forms without a set list store, and its fixed lanes.
pub(super) fn chamfer_statement(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    versions: ChamferVersions,
    parameter_owners: &[DesignParameterOwner],
    losses: &mut Vec<LossNote>,
) -> DesignChamferScope {
    let sets = chamfer_set_list(bytes, records, scope, versions, losses);
    let specification = match sets {
        Some(_) => None,
        None => chamfer_specification(bytes, scope, parameter_owners),
    };
    let specs = sets
        .iter()
        .flat_map(|list| list.sets.iter().map(|set| set.spec))
        .chain(specification.iter().map(|stated| stated.spec));
    let fixed = exact_fixed_chamfer_parameters(bytes, records, scope, parameter_owners, specs);
    if scope.kind() == DesignFeatureKind::Chamfer
        && sets.is_none()
        && specification.is_none()
        && fixed.is_none()
    {
        losses.push(crate::loss::F3dLossCode::FeatureChamferSetListUnread.note(format!(
            "Chamfer {} stores a set list that no known layout reads, or that more than one layout reads; its sets, corner type, and tangent chain are not decoded.",
            scope.id
        )));
    }
    DesignChamferScope {
        fixed,
        sets,
        specification,
    }
}

fn chamfer_set_list(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    versions: ChamferVersions,
    losses: &mut Vec<LossNote>,
) -> Option<DesignChamferSetList> {
    let prologue = treatment_scope_prologue(bytes, scope, DesignFeatureFamily::Chamfer)?;
    let known = versions.layout().and_then(|layout| {
        set_list(
            bytes,
            records,
            scope,
            prologue,
            layout.zero_bytes,
            &[layout.set],
        )
    });
    let fits_versions = known.is_some();
    let list = match known {
        Some(list) => list,
        None => sole([0, 1].into_iter().filter_map(|zero_bytes| {
            set_list(
                bytes,
                records,
                scope,
                prologue,
                zero_bytes,
                &ChamferSetLayout::ALL,
            )
        }))?,
    };
    losses.extend(layout_assumptions(scope, fits_versions, &list));
    Some(list)
}

fn is_equal_distance(set: &DesignChamferSet) -> bool {
    matches!(set.spec, DesignChamferSetSpec::EqualDistance { .. })
}

fn layout_assumptions(
    scope: &DesignParameterScope,
    fits_versions: bool,
    list: &DesignChamferSetList,
) -> Option<LossNote> {
    let mut assumed = Vec::new();
    let any = |test: fn(&DesignChamferSet) -> bool| list.sets.iter().any(test);
    if !fits_versions {
        assumed.push("the registered class versions do not select a known layout that fits the list, whose prefix and sets are each read by the one layout that fits them");
    }
    if any(|set| {
        !is_equal_distance(set)
            && set.group_record_index.is_some()
            && set.face_group_record_index.is_some()
    }) {
        assumed.push("a set with two distances or an angle stores its face group where an equal-distance set does (DR-1125)");
    }
    if any(|set| set.rolled_back || set.no_result && set.entry_count != 0) {
        assumed.push("the rolled-back flag, or the no-result flag of a set with entries, does not change the set");
    }
    if !list.flag {
        assumed.push("the clear flag byte before the entry count does not change the list");
    }
    (!assumed.is_empty()).then(|| {
        crate::loss::F3dLossCode::FeatureChamferSetLayoutAssumed.note(format!(
            "Chamfer {}: {} (DR-460).",
            scope.id,
            assumed.join("; ")
        ))
    })
}

fn set_list(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    (frame, mut cursor): (&[u8], usize),
    zero_bytes: usize,
    layouts: &[ChamferSetLayout],
) -> Option<DesignChamferSetList> {
    let corner_type = match View::u32_le_at(frame, cursor)? {
        1 => DesignChamferCornerType::Chamfer,
        2 => DesignChamferCornerType::Miter,
        3 => DesignChamferCornerType::Blend,
        _ => return None,
    };
    cursor = cursor.checked_add(4)?;
    cursor = zero_run_end(frame, cursor, zero_bytes)?;
    let flag = match *frame.get(cursor)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    cursor = cursor.checked_add(1)?;
    let entry_count = View::u32_le_at(frame, cursor)?;
    cursor = cursor.checked_add(4)?;
    if usize::try_from(entry_count).ok()? > frame.len().checked_div(ENTRY_LEN)? {
        return None;
    }
    let mut entry_sets = Vec::new();
    let mut entry_keys = Vec::new();
    let mut previous_key = 0;
    for _ in 0..entry_count {
        let [set_number, 0] = *frame.get(cursor.checked_add(8)?..cursor.checked_add(ENTRY_LEN)?)?
        else {
            return None;
        };
        let key = View::u64_le_at(frame, cursor)?;
        if key <= previous_key || set_number == 0 {
            return None;
        }
        previous_key = key;
        entry_keys.push(key);
        entry_sets.push(u32::from(set_number));
        cursor = cursor.checked_add(ENTRY_LEN)?;
    }
    let mut view = View::over_retained(frame);
    view.seek(cursor)?;
    let set_references = distinct_marked_references(&mut view)?;
    let group_references = distinct_marked_references(&mut view)?;
    if view.u32_le()? != ENTITY_GUID_CODE_UNITS {
        return None;
    }
    let set_entry_counts = if entry_sets.is_empty() {
        None
    } else {
        Some(set_entry_counts(&entry_sets, set_references.len())?)
    };
    let mut sets = Vec::new();
    let mut groups = group_references.into_iter();
    for (ordinal, set_record_index) in set_references.into_iter().enumerate() {
        let set_number = u32::try_from(ordinal).ok()?.checked_add(1)?;
        let entries = match &set_entry_counts {
            Some(counts) => *counts.get(ordinal)?,
            None => 0,
        };
        let set = sole(layouts.iter().filter_map(|layout| {
            chamfer_set(
                bytes,
                records,
                (set_record_index, set_number, entries),
                scope,
                *layout,
            )
        }))?;
        for group in [set.group_record_index, set.face_group_record_index]
            .into_iter()
            .flatten()
        {
            if groups.next() != Some(group) {
                return None;
            }
        }
        set.group()?;
        sets.push(set);
    }
    if sets.is_empty() || groups.next().is_some() {
        return None;
    }
    Some(DesignChamferSetList {
        corner_type,
        flag,
        entry_keys,
        sets,
    })
}

pub(super) fn set_entry_counts(entry_sets: &[u32], count: usize) -> Option<Vec<u32>> {
    if count > entry_sets.len() {
        return None;
    }
    let mut counts = Vec::new();
    counts.try_reserve_exact(count).ok()?;
    counts.resize(count, 0u32);
    for &number in entry_sets {
        let slot = counts.get_mut(usize::try_from(number.checked_sub(1)?).ok()?)?;
        *slot = slot.checked_add(1)?;
    }
    counts.iter().all(|count| *count > 0).then_some(counts)
}

fn chamfer_set(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    (record_index, set_number, entry_count): (u32, u32, u32),
    scope: &DesignParameterScope,
    layout: ChamferSetLayout,
) -> Option<DesignChamferSet> {
    let (start, end) = sole(records.frames(record_index))?;
    let mut view = View::over_retained(bytes).child(start, end)?;
    view.seek(start.checked_add(head::ZERO_RUN_10)?)?;
    let mut members = Members(view);
    members.zeros(head::TANGENT_CHAIN.checked_sub(head::ZERO_RUN_10)?)?;
    let tangent_chain = members.flag()?;
    let distance_reversed = if layout.reversal_byte {
        Some(members.flag()?)
    } else {
        None
    };
    let angle = members.reference()?.record();
    let first = members.reference()?.record()?;
    let second = members.reference()?.record();
    let spec = match (members.0.u32_le()?, angle, second) {
        (1, None, None) if distance_reversed != Some(true) => DesignChamferSetSpec::EqualDistance {
            distance_owner_record_index: first,
        },
        (2, None, Some(second)) => DesignChamferSetSpec::TwoDistances {
            first_owner_record_index: first,
            second_owner_record_index: second,
        },
        (3, Some(angle), None) => DesignChamferSetSpec::DistanceAngle {
            distance_owner_record_index: first,
            angle_owner_record_index: angle,
        },
        _ => return None,
    };
    let group_record_index = members.reference()?.record();
    let face_group_record_index = members.reference()?.record();
    members.zeros(1)?;
    let stored_number = members.0.u32_le()?;
    if stored_number != set_number && (stored_number != 0 || entry_count != 0) {
        return None;
    }
    if layout.item_byte && members.0.u8()? != 1 {
        return None;
    }
    let no_result = members.flag()?;
    let rolled_back = members.flag()?;
    let auxiliary_record_index = members.reference()?.record()?;
    members.zeros(1)?;
    if members.reference()?.record()? != scope.record_index || !members.0.is_empty() {
        return None;
    }
    Some(DesignChamferSet {
        record_index,
        byte_offset: u64::try_from(start).ok()?,
        frame_length: u64::try_from(end.checked_sub(start)?).ok()?,
        group_record_index,
        face_group_record_index,
        spec,
        auxiliary_record_index,
        entry_count,
        tangent_chain,
        distance_reversed,
        no_result,
        rolled_back,
    })
}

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

pub(crate) fn agrees_with_owner_order(
    scope: &DesignParameterScope,
    list: &DesignChamferSetList,
    parameter_owners: &[DesignParameterOwner],
) -> Option<bool> {
    let local_ordinal = |owner_record_index: u32| {
        scope
            .sole_owner_at(owner_record_index, parameter_owners)
            .map(DesignParameterOwner::local_ordinal)
    };
    let mut ordered = Vec::new();
    for set in &list.sets {
        let position = scope
            .reference_members()
            .values()
            .position(|member| Some(*member) == set.group())?;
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
            conflicts.iter().map(String::as_str).collect::<crate::loss::named_records::NamedRecords>()
        ))
    })
}
