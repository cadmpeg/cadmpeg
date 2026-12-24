// SPDX-License-Identifier: Apache-2.0
//! Chamfer set lists named by the prefix of a parameter-owned `Chamfer` scope.

use super::shared_frames::{distinct_marked_references, Members};
use crate::design::design_feature_family;
use crate::design::DesignFeatureFamily;
use crate::ids::native_stream;
use crate::layout::chamfer_scope_prologue as prologue;
use crate::layout::chamfer_set_head as head;
use crate::metastream::IndexedRecordOffsets;
use crate::records::entity_header::SegmentType;
use crate::records::feature::chamfer_set::{
    ChamferSetLayout, DesignChamferCornerType, DesignChamferSet, DesignChamferSetList,
    DesignChamferSetSpec,
};
use crate::records::feature::scope::DesignParameterScope;
use crate::records::parameters::DesignParameterOwner;
use cadmpeg_core::decode::View;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::HashMap;

const ENTRY_LEN: usize = 10;
const ENTITY_GUID_CODE_UNITS: u32 = 36;
/// The set class.
const SET_TYPE_GUID: &str = "0D383DB2-A6E5-48C7-82D5-ED3DD0C275C5";
/// The item base type of the scope and set classes.
const ITEM_BASE_TYPE_GUID: &str = "A0A15D26-1F3B-4120-A3F1-9CDDA189AB74";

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

/// The type-table versions that select the layouts of a chamfer set list.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct ChamferVersions {
    /// Version of the scope class.
    pub(super) scope: Option<u32>,
    /// Version of the set class.
    pub(super) set: Option<u32>,
    /// Version of the item base type.
    pub(super) item: Option<u32>,
}

impl ChamferVersions {
    /// The versions in the type rows of one segment, without the scope class.
    pub(super) fn from_rows(rows: &HashMap<u32, &SegmentType>) -> Self {
        let version = |guid: &str| {
            let mut versions = rows
                .values()
                .filter(|row| row.type_guid.as_str().eq_ignore_ascii_case(guid))
                .map(|row| row.version);
            let first = versions.next()?;
            versions.all(|version| version == first).then_some(first)
        };
        Self {
            scope: None,
            set: version(SET_TYPE_GUID),
            item: version(ITEM_BASE_TYPE_GUID),
        }
    }

    /// These versions with the version of the class of `scope`.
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

    /// The layout of a list of these versions, where it is known.
    fn layout(self) -> Option<ListLayout> {
        let versions = (self.scope?, self.set?, self.item?);
        LIST_LAYOUTS
            .iter()
            .find(|(known, _)| *known == versions)
            .map(|(_, layout)| *layout)
    }
}

impl std::fmt::Display for ChamferVersions {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let stated =
            |version: Option<u32>| version.map_or("none".to_owned(), |version| version.to_string());
        write!(
            out,
            "scope class version {}, set class version {} and item base version {}",
            stated(self.scope),
            stated(self.set),
            stated(self.item)
        )
    }
}

/// The layout of a set list.
#[derive(Clone, Copy)]
struct ListLayout {
    /// The number of zero bytes before the flag byte of the prefix.
    zero_bytes: usize,
    set: ChamferSetLayout,
}

impl ListLayout {
    /// Whether `f3d.md` states the layout. The other layouts are assumed.
    fn is_stated(self) -> bool {
        self.zero_bytes == 1 && self.set == ChamferSetLayout::STATED
    }
}

/// The known layouts by the versions of the scope class, the set class and the
/// item base type.
const LIST_LAYOUTS: [((u32, u32, u32), ListLayout); 4] = [
    (
        (3, 2, 2),
        ListLayout {
            zero_bytes: 1,
            set: ChamferSetLayout::STATED,
        },
    ),
    (
        (2, 2, 2),
        ListLayout {
            zero_bytes: 0,
            set: ChamferSetLayout::STATED,
        },
    ),
    (
        (2, 2, 1),
        ListLayout {
            zero_bytes: 0,
            set: ChamferSetLayout::WITHOUT_ITEM_BYTE,
        },
    ),
    (
        (2, 0, 1),
        ListLayout {
            zero_bytes: 0,
            set: ChamferSetLayout::WITHOUT_BOTH_BYTES,
        },
    ),
];

/// The one value of `values`.
fn only<T>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let value = values.next()?;
    values.next().is_none().then_some(value)
}

/// The set list that the prefix of `scope` names, when the prefix and every set
/// record have the layout of their versions, or when one other layout fits them.
/// A reading by an assumed layout adds a loss.
pub(super) fn chamfer_set_list(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    versions: ChamferVersions,
    losses: &mut Vec<LossNote>,
) -> Option<DesignChamferSetList> {
    if design_feature_family(&scope.kind()) != Some(DesignFeatureFamily::Chamfer) {
        return None;
    }
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let end = start.checked_add(usize::try_from(scope.frame_length()).ok()?)?;
    let frame = bytes.get(start..end)?;
    let known = versions.layout().and_then(|layout| {
        set_list(
            bytes,
            records,
            scope,
            frame,
            layout.zero_bytes,
            &[layout.set],
        )
    });
    let fits_versions = known.is_some();
    let list = match known {
        Some(list) => list,
        None => only([0, 1].into_iter().filter_map(|zero_bytes| {
            set_list(
                bytes,
                records,
                scope,
                frame,
                zero_bytes,
                &ChamferSetLayout::ALL,
            )
        }))?,
    };
    losses.extend(layout_assumptions(scope, versions, fits_versions, &list));
    Some(list)
}

/// The loss for the parts of `list` that are read by an assumed layout.
fn layout_assumptions(
    scope: &DesignParameterScope,
    versions: ChamferVersions,
    fits_versions: bool,
    list: &DesignChamferSetList,
) -> Option<LossNote> {
    let mut assumed: Vec<std::borrow::Cow<'static, str>> = Vec::new();
    let any = |test: fn(&DesignChamferSet) -> bool| list.sets.iter().any(test);
    let equal =
        |set: &DesignChamferSet| matches!(set.spec, DesignChamferSetSpec::EqualDistance { .. });
    let both_groups = |set: &DesignChamferSet| {
        set.group_record_index.is_some() && set.face_group_record_index.is_some()
    };
    let layout = versions.layout();
    match layout.filter(|_| fits_versions) {
        Some(layout) => {
            if !layout.is_stated() {
                assumed.push(
                    format!("{versions} select the layout that fits the list").into(),
                );
            }
            if !layout.set.item_byte
                && list.sets.iter().any(|set| !equal(set) || both_groups(set))
            {
                assumed.push("a set with two distances, an angle, or two groups omits the byte after its set number as other sets of base version 1 do".into());
            }
        }
        None => assumed.push("the registered class versions do not select a known layout that fits the list, whose prefix and sets are each read by the one layout that fits them".into()),
    }
    if list.sets.iter().any(|set| !equal(set) && both_groups(set)) {
        assumed.push("a set with two distances or an angle stores its face group where an equal-distance set does (DR-1125)".into());
    }
    if any(|set| set.rolled_back || set.no_result && set.entry_count != 0) {
        assumed.push("the rolled-back flag, or the no-result flag of a set with entries, does not change the set".into());
    }
    if any(|set| set.group_record_index.is_none()) {
        assumed
            .push("the group of a set without its first group reference is the face group".into());
    }
    if !list.flag {
        assumed.push("the clear flag byte before the entry count does not change the list".into());
    }
    if layout.is_some_and(|layout| layout.zero_bytes == 0) && list.entry_keys.is_empty() {
        assumed.push("the sets of a list without entries have the set number zero".into());
    }
    (!assumed.is_empty()).then(|| {
        crate::loss::F3dLossCode::FeatureChamferSetLayoutAssumed.note(format!(
            "Chamfer {}: {} (DR-460).",
            scope.id,
            assumed.join("; ")
        ))
    })
}

/// The set list of a prefix that stores `zero_bytes` zero bytes before its flag
/// byte.
fn set_list(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    frame: &[u8],
    zero_bytes: usize,
    layouts: &[ChamferSetLayout],
) -> Option<DesignChamferSetList> {
    if frame.get(prologue::ZERO_RUN_9..prologue::PROLOGUE_BYTE)? != [0; 9] {
        return None;
    }
    let mut cursor = match *frame.get(prologue::PROLOGUE_BYTE)? {
        0 => prologue::LEN,
        1 if View::u32_le_at(frame, prologue::LEN)? == 0 => prologue::LEN + 4,
        _ => return None,
    };
    let corner_type = match View::u32_le_at(frame, cursor)? {
        1 => DesignChamferCornerType::Chamfer,
        2 => DesignChamferCornerType::Miter,
        3 => DesignChamferCornerType::Blend,
        _ => return None,
    };
    cursor += 4;
    if frame
        .get(cursor..cursor + zero_bytes)?
        .iter()
        .any(|byte| *byte != 0)
    {
        return None;
    }
    cursor += zero_bytes;
    let flag = match *frame.get(cursor)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    cursor += 1;
    let entry_count = View::u32_le_at(frame, cursor)?;
    cursor += 4;
    if usize::try_from(entry_count).ok()? > frame.len() / ENTRY_LEN {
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
    let set_entry_counts = if entry_sets.is_empty() {
        None
    } else {
        Some(set_entry_counts(&entry_sets, count)?)
    };
    let mut sets = Vec::new();
    let mut groups = group_references.into_iter();
    for (ordinal, set_record_index) in set_references.into_iter().enumerate() {
        let (set_number, entries) = match &set_entry_counts {
            Some(counts) => (
                u32::try_from(ordinal).ok()?.checked_add(1)?,
                *counts.get(ordinal)?,
            ),
            None => (0, 0),
        };
        let set = only(layouts.iter().filter_map(|layout| {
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

/// Entries per set, in set-number order, when every entry names a set from
/// one to `set_count` and every set has at least one entry.
pub(super) fn set_entry_counts(entry_sets: &[u32], set_count: u32) -> Option<Vec<u32>> {
    let count = usize::try_from(set_count).ok()?;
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

/// The chamfer set record `record_index` with 1-based `set_number` and
/// `entry_count` prefix entries, or with `set_number` zero for an empty entry
/// run, when its frame has `layout`.
fn chamfer_set(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    (record_index, set_number, entry_count): (u32, u32, u32),
    scope: &DesignParameterScope,
    layout: ChamferSetLayout,
) -> Option<DesignChamferSet> {
    let (start, end) = only(records.frames(record_index))?;
    let mut view = View::over_retained(bytes).child(start, end)?;
    view.seek(start.checked_add(head::ZERO_RUN_10)?)?;
    let mut members = Members(view);
    members.zeros(head::TANGENT_CHAIN - head::ZERO_RUN_10)?;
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
    if members.0.u32_le()? != set_number || (layout.item_byte && members.0.u8()? != 1) {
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
            conflicts.join(", ")
        ))
    })
}
