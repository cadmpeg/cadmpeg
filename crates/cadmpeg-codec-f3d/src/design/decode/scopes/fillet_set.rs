// SPDX-License-Identifier: Apache-2.0
//! Fillet set lists named by the prefix of a parameter-owned `Fillet` scope.

use super::shared_frames::distinct_marked_references;
use super::shared_frames::marked_record_reference;
use super::shared_frames::MARKED_REFERENCE_LEN;
use crate::bytes::lp_ascii_filtered_view;
use crate::design::design_feature_family;
use crate::design::DesignFeatureFamily;
use crate::ids::native_stream;
use crate::layout::fillet_scope_prologue as prologue;
use crate::layout::fillet_set_asymmetric as asymmetric;
use crate::layout::fillet_set_compact_constant as compact;
use crate::layout::fillet_set_current_flags as flags;
use crate::layout::fillet_set_short_constant as short;
use crate::metastream::{next_indexed_record_offset, IndexedRecordOffsets};
use crate::records::feature::fillet_set::{
    DesignFilletMidpointOwners, DesignFilletSet, DesignFilletSetLaw, DesignFilletSetList,
    DesignFilletSetListForm,
};
use crate::records::feature::scope::DesignParameterScope;
use crate::records::parameters::DesignParameter;
use crate::records::parameters::DesignParameterOwner;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::fillet::{DesignFilletRadiusGroup, DesignFilletRadiusLaw};
use cadmpeg_core::decode::View;

const INDEXED_HEADER_LEN: usize = 11;
const ENTITY_GUID_CODE_UNITS: u32 = 36;
/// Offset from the rolling-ball corner byte of the zero byte of the current
/// flag run. The byte after it is a flag whose meaning is open.
const CURRENT_FLAG_RUN_ZERO: usize = 1;
/// Offset from the corner byte of the nine padding bytes of the current run.
const CURRENT_FLAG_RUN_PADDING: usize = 3;
const CURRENT_FLAG_RUN_LEN: usize = 12;
const COMPACT_FLAG_RUN_HEAD: [u8; 2] = [1, 1];
const COMPACT_FLAG_RUN_LEN: usize = 11;
const PADDING_LEN: usize = 4;

/// What a fillet set list holds beside the settings it states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FilletSetNotes {
    /// The third byte of the compact flag run, or a padding byte of the
    /// current flag run or of a current set frame, is nonzero.
    pub(super) padding_assumed: bool,
    /// The flag of the current flag run whose meaning is open is zero.
    pub(super) run_flag_clear: bool,
}

/// The prefix of a `Fillet` scope, up to the entity GUID.
pub(super) struct FilletScopePrefix {
    pub(super) set_references: Vec<u32>,
    pub(super) compatibility: u32,
    rolling_ball: u8,
    pub(super) form: DesignFilletSetListForm,
    /// What the flag run holds beside the settings.
    pub(super) notes: FilletSetNotes,
    /// Groups of the reference table of the scope, one for each set.
    pub(super) group_references: Vec<u32>,
}

/// The prefix of `scope` when each of its sets names one group.
pub(super) fn fillet_scope_prefix(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Option<FilletScopePrefix> {
    if design_feature_family(&scope.kind()) != Some(DesignFeatureFamily::Fillet) {
        return None;
    }
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let end = start.checked_add(usize::try_from(scope.frame_length()).ok()?)?;
    let frame = bytes.get(start..end)?;
    if frame.get(prologue::ZERO_RUN_9..prologue::PROLOGUE_BYTE)? != [0; 9] {
        return None;
    }
    let mut cursor = match *frame.get(prologue::PROLOGUE_BYTE)? {
        0 => prologue::LEN,
        1 if View::u32_le_at(frame, prologue::LEN)? == 0 => prologue::LEN + 4,
        _ => return None,
    };
    let count = View::u32_le_at(frame, cursor)?;
    cursor += 4;
    let set_references = distinct_marked_references(frame, &mut cursor, count)?;
    let compatibility = View::u32_le_at(frame, cursor)?;
    cursor += 4;
    let rolling_ball = *frame.get(cursor)?;
    let current_run = frame.get(cursor..cursor + CURRENT_FLAG_RUN_LEN)?;
    let mut run_flag_clear = false;
    let (form, padding_assumed) = if matches!(rolling_ball, 0 | 1)
        && current_run[CURRENT_FLAG_RUN_ZERO] == 0
        && matches!(current_run[CURRENT_FLAG_RUN_ZERO + 1], 0 | 1)
    {
        run_flag_clear = current_run[CURRENT_FLAG_RUN_ZERO + 1] == 0;
        let padding = &current_run[CURRENT_FLAG_RUN_PADDING..];
        cursor += CURRENT_FLAG_RUN_LEN;
        (
            DesignFilletSetListForm::Current,
            padding.iter().any(|byte| *byte != 0),
        )
    } else if frame
        .get(cursor..cursor + COMPACT_FLAG_RUN_LEN)?
        .starts_with(&COMPACT_FLAG_RUN_HEAD)
    {
        let reserved = *frame.get(cursor + COMPACT_FLAG_RUN_HEAD.len())?;
        cursor += COMPACT_FLAG_RUN_LEN;
        (DesignFilletSetListForm::Compact, reserved != 0)
    } else {
        return None;
    };
    if View::u32_le_at(frame, cursor)? != count {
        return None;
    }
    cursor += 4;
    let group_references = distinct_marked_references(frame, &mut cursor, count)?;
    if View::u32_le_at(frame, cursor)? != ENTITY_GUID_CODE_UNITS {
        return None;
    }
    group_references
        .iter()
        .all(|group| {
            scope
                .reference_members()
                .values()
                .any(|member| member == group)
        })
        .then_some(FilletScopePrefix {
            set_references,
            compatibility,
            rolling_ball,
            form,
            notes: FilletSetNotes {
                padding_assumed,
                run_flag_clear,
            },
            group_references,
        })
}

/// The fillet set list of `scope`, admitted when the prefix, every set frame,
/// and every owner reference match their forms.
pub(super) fn fillet_set_list(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    parameters: &[DesignParameter],
    parameter_owners: &[DesignParameterOwner],
) -> Option<(DesignFilletSetList, FilletSetNotes)> {
    let FilletScopePrefix {
        set_references,
        compatibility,
        rolling_ball,
        form,
        mut notes,
        group_references,
    } = fillet_scope_prefix(bytes, scope)?;
    let count = u32::try_from(set_references.len()).ok()?;
    if compatibility > 1 || (compatibility == 1 && count != 1) {
        return None;
    }
    let mut sets = Vec::new();
    let mut ordinals = Vec::new();
    for (list_ordinal, (set_record_index, group_record_index)) in
        (0..count).zip(set_references.into_iter().zip(group_references))
    {
        let (set, ordinal, set_padding) = fillet_set(
            bytes,
            records,
            (set_record_index, count),
            (form == DesignFilletSetListForm::Compact).then_some(list_ordinal),
            scope,
            parameters,
            parameter_owners,
        )?;
        if set.group_record_index != group_record_index
            || (compatibility == 1) != set.has_implicit_ordinal()
        {
            return None;
        }
        notes.padding_assumed |= set_padding;
        sets.push(set);
        ordinals.push(ordinal);
    }
    if !ordinals_are_a_permutation(&ordinals) {
        return None;
    }
    Some((
        DesignFilletSetList {
            form,
            rolling_ball_corner: rolling_ball == 1,
            sets,
        },
        notes,
    ))
}

/// A set with a stored ordinal, as its frame stores it.
struct StoredSet {
    len: usize,
    group_record_index: u32,
    law: DesignFilletSetLaw,
    tangency_weight_owner_record_index: u32,
    tangent_chain: bool,
    curvature_continuity: bool,
    ordinal: u32,
    /// Whether padding whose meaning is open holds a nonzero byte.
    padding_holds_bytes: bool,
}

/// A nullable reference of a current set frame.
#[derive(Clone, Copy)]
enum Nullable {
    Absent,
    Record(u32),
}

impl Nullable {
    fn record(self) -> Option<u32> {
        match self {
            Self::Absent => None,
            Self::Record(record) => Some(record),
        }
    }
}

/// Reads the members of a current set frame in stored order.
struct Members<'a>(View<'a>);

impl Members<'_> {
    fn zeros(&mut self, len: usize) -> Option<()> {
        self.0
            .take(len)?
            .iter()
            .all(|byte| *byte == 0)
            .then_some(())
    }

    /// A marked reference, or the zero byte of an absent one.
    fn reference(&mut self) -> Option<Nullable> {
        match self.0.u8()? {
            0 => return Some(Nullable::Absent),
            1 => {}
            _ => return None,
        }
        let target = self.0.u32_le()?;
        self.zeros(MARKED_REFERENCE_LEN - 5)?;
        Some(Nullable::Record(target))
    }

    fn run(&mut self) -> Option<Vec<u32>> {
        let stored = self.0.u32_le()?;
        let count = self
            .0
            .counted(u64::from(stored), MARKED_REFERENCE_LEN)?
            .get();
        (0..count).map(|_| self.reference()?.record()).collect()
    }

    /// Whether four padding bytes hold a value.
    fn padding(&mut self) -> Option<bool> {
        Some(self.0.take(PADDING_LEN)?.iter().any(|byte| *byte != 0))
    }
}

fn current_set(bytes: &[u8], start: usize) -> Option<StoredSet> {
    let mut view = View::over_retained(bytes);
    view.seek(start)?;
    let head = view.take(flags::LEN)?;
    if head[flags::ZERO_RUN_10..flags::TWO_OFFSETS] != [0; 10] || head[flags::ZERO_BYTE] != 0 {
        return None;
    }
    let flag = |at: usize| match head[at] {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    };
    let two_offsets = flag(flags::TWO_OFFSETS)?;
    let chordal = flag(flags::CHORDAL)?;
    let constant = flag(flags::CONSTANT)?;
    let reversed = flag(flags::OFFSET_REVERSAL)?;
    let curvature_continuity = flag(flags::CURVATURE_CONTINUITY)?;
    let tangent_chain = flag(flags::TANGENT_CHAIN)?;
    let mut members = Members(view);
    let chord = members.reference()?.record();
    let group_record_index = members.reference()?.record()?;
    members.zeros(1)?;
    let offsets = [members.reference()?.record(), members.reference()?.record()];
    members.zeros(4)?;
    let positions = members.run()?;
    members.zeros(4)?;
    let radii = members.run()?;
    members.zeros(4)?;
    let radius = members.reference()?.record();
    let mut padding_holds_bytes = members.padding()?;
    let ordinal = members.0.u32_le()?;
    let tangency_weight_owner_record_index = members.reference()?.record()?;
    padding_holds_bytes |= members.padding()?;
    let law = match (
        [two_offsets, chordal, constant],
        chord,
        offsets,
        radii.as_slice(),
        radius,
    ) {
        ([false, false, true], None, [None, None], [], Some(radius_owner_record_index)) => {
            DesignFilletSetLaw::Constant {
                radius_owner_record_index,
            }
        }
        ([false, true, false], Some(chord_length_owner_record_index), [None, None], [], None) => {
            DesignFilletSetLaw::Chordal {
                chord_length_owner_record_index,
            }
        }
        ([true, false, false], None, [Some(one), Some(two)], [], None) => {
            DesignFilletSetLaw::Asymmetric {
                offset_one_owner_record_index: one,
                offset_two_owner_record_index: two,
                reversed,
            }
        }
        ([false, false, false], None, [None, None], [first, last, middle @ ..], None)
            if middle.len() == positions.len() =>
        {
            DesignFilletSetLaw::Variable {
                start_radius_owner_record_index: *first,
                end_radius_owner_record_index: *last,
                middle: middle
                    .iter()
                    .zip(&positions)
                    .map(|(radius, position)| DesignFilletMidpointOwners {
                        radius_owner_record_index: *radius,
                        position_owner_record_index: *position,
                    })
                    .collect(),
            }
        }
        _ => return None,
    };
    let variable = matches!(law, DesignFilletSetLaw::Variable { .. });
    if (reversed && !two_offsets) || (!variable && !positions.is_empty()) {
        return None;
    }
    let end = members.0.position();
    lp_ascii_filtered_view(bytes, end, 3..=3, u8::is_ascii_digit)?;
    Some(StoredSet {
        len: end.checked_sub(start)?,
        group_record_index,
        law,
        tangency_weight_owner_record_index,
        tangent_chain,
        curvature_continuity,
        ordinal,
        padding_holds_bytes,
    })
}

/// Whether the owners of a set are distinct and each owns a parameter of the
/// kind that its place in the set requires.
fn owners_hold(
    law: &DesignFilletSetLaw,
    weight: Option<u32>,
    scope: &DesignParameterScope,
    parameters: &[DesignParameter],
    parameter_owners: &[DesignParameterOwner],
) -> bool {
    let mut named = std::collections::HashSet::new();
    law.owner_roles()
        .chain(weight.map(|owner| (owner, "TangencyWeight")))
        .all(|(owner, kind)| {
            named.insert(owner)
                && owned_source_kind(scope, owner, parameters, parameter_owners) == Some(kind)
        })
}

/// The compact constant form, with its stored ordinal. The fields that the
/// writer leaves unset can hold any bytes.
fn compact_constant_set(bytes: &[u8], start: usize) -> Option<StoredSet> {
    let end = start.checked_add(compact::LEN)?;
    let frame = bytes.get(start..end)?;
    lp_ascii_filtered_view(bytes, end, 3..=3, u8::is_ascii_digit)?;
    let fields = [
        (0, INDEXED_HEADER_LEN),
        (compact::FORM_MARKER, 1),
        (compact::FLAG, 1),
        (compact::EDGE_GROUP_REFERENCE, MARKED_REFERENCE_LEN),
        (compact::RADIUS_OWNER_REFERENCE, MARKED_REFERENCE_LEN),
        (compact::RADIUS_OWNER_PADDING, PADDING_LEN),
        (compact::SET_ORDINAL, 4),
        (
            compact::TANGENCY_WEIGHT_OWNER_REFERENCE,
            MARKED_REFERENCE_LEN,
        ),
        (compact::TANGENCY_WEIGHT_OWNER_PADDING, PADDING_LEN),
    ];
    if frame[compact::FORM_MARKER] != 1
        || frame.iter().enumerate().any(|(at, byte)| {
            *byte != 0
                && !fields
                    .iter()
                    .any(|(field, width)| (*field..field + width).contains(&at))
        })
    {
        return None;
    }
    let tangent_chain = match frame[compact::FLAG] {
        0 => false,
        1 => true,
        _ => return None,
    };
    Some(StoredSet {
        len: compact::LEN,
        group_record_index: marked_record_reference(frame, compact::EDGE_GROUP_REFERENCE)?,
        law: DesignFilletSetLaw::Constant {
            radius_owner_record_index: marked_record_reference(
                frame,
                compact::RADIUS_OWNER_REFERENCE,
            )?,
        },
        tangency_weight_owner_record_index: marked_record_reference(
            frame,
            compact::TANGENCY_WEIGHT_OWNER_REFERENCE,
        )?,
        tangent_chain,
        curvature_continuity: false,
        ordinal: View::u32_le_at(frame, compact::SET_ORDINAL)?,
        padding_holds_bytes: false,
    })
}

/// Whether `ordinals` holds each of `0..ordinals.len()` exactly once and is
/// not empty.
pub(super) fn ordinals_are_a_permutation(ordinals: &[u32]) -> bool {
    let mut seen = vec![false; ordinals.len()];
    !ordinals.is_empty()
        && ordinals.iter().all(|ordinal| {
            usize::try_from(*ordinal)
                .ok()
                .and_then(|at| seen.get_mut(at))
                .is_some_and(|slot| !std::mem::replace(slot, true))
        })
}

/// The fillet set record `record_index` of a prefix list of `count` sets,
/// admitted in exactly one form, with its stored set ordinal.
fn fillet_set(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    (record_index, count): (u32, u32),
    compact_ordinal: Option<u32>,
    scope: &DesignParameterScope,
    parameters: &[DesignParameter],
    parameter_owners: &[DesignParameterOwner],
) -> Option<(DesignFilletSet, u32, bool)> {
    let [start] = records.offsets(record_index) else {
        return None;
    };
    let start = *start;
    let stored = [
        current_set(bytes, start).map(|set| (Some(set.curvature_continuity), set)),
        compact_constant_set(bytes, start).map(|set| (None, set)),
    ]
    .into_iter()
    .flatten()
    .filter(|(_, set)| {
        set.ordinal < count
            && owners_hold(
                &set.law,
                Some(set.tangency_weight_owner_record_index),
                scope,
                parameters,
                parameter_owners,
            )
    })
    .filter_map(|(curvature_continuity, set)| {
        Some((
            DesignFilletSet {
                record_index,
                byte_offset: u64::try_from(start).ok()?,
                frame_length: u64::try_from(set.len).ok()?,
                group_record_index: set.group_record_index,
                law: set.law,
                tangency_weight_owner_record_index: Some(set.tangency_weight_owner_record_index),
                tangent_chain: Some(set.tangent_chain),
                curvature_continuity,
            },
            set.ordinal,
            set.padding_holds_bytes,
        ))
    });
    let unweighted = (count == 1)
        .then(|| {
            unweighted_offsets_set(
                bytes,
                start,
                record_index,
                scope,
                parameters,
                parameter_owners,
            )
        })
        .flatten()
        .map(|set| (set, 0, false));
    let short = compact_ordinal.into_iter().filter_map(|ordinal| {
        short_constant_set(
            bytes,
            start,
            record_index,
            scope,
            parameters,
            parameter_owners,
        )
        .map(|set| (set, ordinal, false))
    });
    let mut matches = stored.chain(unweighted).chain(short);
    let set = matches.next()?;
    matches.next().is_none().then_some(set)
}

fn short_constant_set(
    bytes: &[u8],
    start: usize,
    record_index: u32,
    scope: &DesignParameterScope,
    parameters: &[DesignParameter],
    parameter_owners: &[DesignParameterOwner],
) -> Option<DesignFilletSet> {
    let end = start.checked_add(short::LEN)?;
    let frame = bytes.get(start..end)?;
    let zero_runs = [
        short::ZERO_RUN_AT_11..short::FORM_MARKER,
        short::ZERO_RUN_AT_23..short::EDGE_GROUP_REFERENCE,
        short::ZERO_RUN_AT_37..short::RADIUS_OWNER_REFERENCE,
        short::ZERO_RUN_AT_68..short::LEN,
    ];
    if frame[short::FORM_MARKER] != short::FORM_MARKER_VALUE
        || zero_runs
            .into_iter()
            .any(|range| frame[range].iter().any(|&byte| byte != 0))
    {
        return None;
    }
    let group_record_index = marked_record_reference(frame, short::EDGE_GROUP_REFERENCE)?;
    let (_, next_index_at) = lp_ascii_filtered_view(bytes, end, 3..=3, u8::is_ascii_digit)?;
    if View::u32_le_at(bytes, next_index_at) != Some(group_record_index) {
        return None;
    }
    let radius_owner_record_index = marked_record_reference(frame, short::RADIUS_OWNER_REFERENCE)?;
    if owned_source_kind(
        scope,
        radius_owner_record_index,
        parameters,
        parameter_owners,
    ) != Some("Radius")
    {
        return None;
    }
    Some(DesignFilletSet {
        record_index,
        byte_offset: u64::try_from(start).ok()?,
        frame_length: u64::try_from(short::LEN).ok()?,
        group_record_index,
        law: DesignFilletSetLaw::Constant {
            radius_owner_record_index,
        },
        tangency_weight_owner_record_index: None,
        tangent_chain: None,
        curvature_continuity: None,
    })
}

/// The two-offset form without a tangency weight.
fn unweighted_offsets_set(
    bytes: &[u8],
    start: usize,
    record_index: u32,
    scope: &DesignParameterScope,
    parameters: &[DesignParameter],
    owners: &[DesignParameterOwner],
) -> Option<DesignFilletSet> {
    let window_end = start
        .checked_add(asymmetric::LEN + INDEXED_HEADER_LEN)?
        .min(bytes.len());
    let window = bytes.get(start..window_end)?;
    if next_indexed_record_offset(window, INDEXED_HEADER_LEN)? != asymmetric::LEN {
        return None;
    }
    let (group_record_index, law) = asymmetric_set(&window[..asymmetric::LEN])?;
    owners_hold(&law, None, scope, parameters, owners).then_some(DesignFilletSet {
        record_index,
        byte_offset: u64::try_from(start).ok()?,
        frame_length: u64::try_from(asymmetric::LEN).ok()?,
        group_record_index,
        law,
        tangency_weight_owner_record_index: None,
        tangent_chain: None,
        curvature_continuity: None,
    })
}

fn asymmetric_set(frame: &[u8]) -> Option<(u32, DesignFilletSetLaw)> {
    use asymmetric as layout;
    let zero_runs = [
        (layout::ZERO_RUN_10_AT_11, layout::FORM_MARKER),
        (layout::ZERO_RUN_5_AT_22, layout::COMPATIBILITY_WORD),
        (layout::ZERO_RUN_19_AT_53, layout::EDGE_GROUP_REFERENCE),
        (layout::ZERO_RUN_1_AT_83, layout::FIRST_CONTROL_WORD),
        (layout::ZERO_RUN_5_AT_88, layout::SECOND_CONTROL_WORD),
    ];
    if frame.get(layout::FORM_MARKER) != Some(&layout::FORM_MARKER_VALUE)
        || View::u32_le_at(frame, layout::COMPATIBILITY_WORD)? != layout::COMPATIBILITY_WORD_VALUE
        || View::u32_le_at(frame, layout::FIRST_CONTROL_WORD)? != layout::FIRST_CONTROL_WORD_VALUE
        || View::u32_le_at(frame, layout::SECOND_CONTROL_WORD)? != layout::SECOND_CONTROL_WORD_VALUE
        || !zero_runs
            .iter()
            .all(|&(start, end)| frame[start..end].iter().all(|&byte| byte == 0))
    {
        return None;
    }
    Some((
        marked_record_reference(frame, layout::EDGE_GROUP_REFERENCE)?,
        DesignFilletSetLaw::Asymmetric {
            offset_one_owner_record_index: marked_record_reference(
                frame,
                layout::OFFSET_ONE_OWNER_REFERENCE,
            )?,
            offset_two_owner_record_index: marked_record_reference(
                frame,
                layout::OFFSET_TWO_OWNER_REFERENCE,
            )?,
            reversed: false,
        },
    ))
}

/// Source kind of the one Design parameter that owner `owner_record_index`
/// of `scope` references and that references the owner back.
fn owned_source_kind<'a>(
    scope: &DesignParameterScope,
    owner_record_index: u32,
    parameters: &'a [DesignParameter],
    parameter_owners: &[DesignParameterOwner],
) -> Option<&'a str> {
    let stream = native_stream(&scope.id)?;
    let mut owners = parameter_owners.iter().filter(|owner| {
        native_stream(owner.id()) == Some(stream)
            && owner.scope_record_index() == scope.record_index
            && owner.record_index() == owner_record_index
    });
    let owner = owners.next()?;
    if owners.next().is_some() {
        return None;
    }
    let mut owned = parameters.iter().filter(|parameter| {
        native_stream(&parameter.id) == Some(stream)
            && parameter.record_index == owner.parameter_record_index()
            && parameter.owner_record_index() == Some(owner.record_index())
    });
    let parameter = owned.next()?;
    owned.next().is_none().then(|| parameter.source_kind_str())
}

/// Whether radius group `group` uses the parameters that the owners of `set`
/// reference; `owned_parameter` maps an owner record to its parameter record.
pub(crate) fn fillet_set_matches_radius_group(
    set: &DesignFilletSet,
    group: &DesignFilletRadiusGroup,
    owned_parameter: impl Fn(u32) -> Option<u32>,
) -> bool {
    let law = match (&set.law, &group.law) {
        (
            DesignFilletSetLaw::Constant {
                radius_owner_record_index,
            },
            DesignFilletRadiusLaw::Constant {
                radius_parameter_record_index,
            },
        ) => owned_parameter(*radius_owner_record_index) == Some(*radius_parameter_record_index),
        (
            DesignFilletSetLaw::Chordal {
                chord_length_owner_record_index,
            },
            DesignFilletRadiusLaw::Chordal {
                chord_length_parameter_record_index,
            },
        ) => {
            owned_parameter(*chord_length_owner_record_index)
                == Some(*chord_length_parameter_record_index)
        }
        (
            DesignFilletSetLaw::Asymmetric {
                offset_one_owner_record_index,
                offset_two_owner_record_index,
                reversed: _,
            },
            DesignFilletRadiusLaw::Asymmetric {
                offset_one_parameter_record_index,
                offset_two_parameter_record_index,
            },
        ) => {
            owned_parameter(*offset_one_owner_record_index)
                == Some(*offset_one_parameter_record_index)
                && owned_parameter(*offset_two_owner_record_index)
                    == Some(*offset_two_parameter_record_index)
        }
        (
            DesignFilletSetLaw::Variable {
                start_radius_owner_record_index,
                end_radius_owner_record_index,
                middle,
            },
            DesignFilletRadiusLaw::Variable {
                start_radius_parameter_record_index,
                end_radius_parameter_record_index,
                middle: assigned_middle,
            },
        ) => {
            owned_parameter(*start_radius_owner_record_index)
                == Some(*start_radius_parameter_record_index)
                && owned_parameter(*end_radius_owner_record_index)
                    == Some(*end_radius_parameter_record_index)
                && middle.len() == assigned_middle.len()
                && middle.iter().zip(assigned_middle).all(|(owners, row)| {
                    owned_parameter(owners.radius_owner_record_index)
                        == Some(row.radius_parameter_record_index)
                        && owned_parameter(owners.position_owner_record_index)
                            == Some(row.parameter_record_index)
                })
        }
        _ => false,
    };
    law && match set.tangency_weight_owner_record_index {
        Some(owner) => owned_parameter(owner)
            .is_some_and(|record| group.tangency_weight_parameter_record_index == Some(record)),
        None => group.tangency_weight_parameter_record_index.is_none(),
    }
}

/// Construction-operand groups decoded for each scope, keyed by stream, scope
/// record, and group record.
pub(crate) type DecodedGroupKeys = std::collections::HashSet<(String, u32, u32)>;

/// Keys of `groups` before any group retention pass.
pub(crate) fn decoded_group_keys(groups: &[DesignConstructionOperandGroup]) -> DecodedGroupKeys {
    groups
        .iter()
        .filter_map(|group| {
            Some((
                native_stream(&group.id)?.to_owned(),
                group.scope_record_index,
                group.record_index,
            ))
        })
        .collect()
}

/// Clear each fillet set list that names an edge group outside the decoded
/// construction-operand groups of its scope, or whose owners disagree with the
/// radius group that the indexed-owner path assigns to the same edge group.
/// Returns the scopes cleared for disagreement with a radius group.
pub(crate) fn retain_consistent_fillet_sets(
    scopes: &mut [DesignParameterScope],
    decoded_groups: &DecodedGroupKeys,
    radius_groups: &[DesignFilletRadiusGroup],
    parameter_owners: &[DesignParameterOwner],
) -> Vec<String> {
    let mut conflicts = Vec::new();
    for scope in scopes {
        let Some(sets) = scope.fillet_sets() else {
            continue;
        };
        let stream = native_stream(&scope.id);
        let owned_parameter = |owner_record_index: u32| {
            let mut owners = parameter_owners.iter().filter(|owner| {
                native_stream(owner.id()) == stream
                    && owner.scope_record_index() == scope.record_index
                    && owner.record_index() == owner_record_index
            });
            let owner = owners.next()?;
            owners
                .next()
                .is_none()
                .then(|| owner.parameter_record_index())
        };
        let grouped = sets.sets.iter().all(|set| {
            stream.is_some_and(|stream| {
                decoded_groups.contains(&(
                    stream.to_owned(),
                    scope.record_index,
                    set.group_record_index,
                ))
            })
        });
        let agreeing = sets.sets.iter().all(|set| {
            radius_groups
                .iter()
                .filter(|group| {
                    native_stream(&group.id) == stream
                        && group.scope_record_index == scope.record_index
                        && group.group_record_index == set.group_record_index
                })
                .all(|group| fillet_set_matches_radius_group(set, group, owned_parameter))
        });
        if agreeing && (grouped || sets.supports_set_law_projection()) {
            continue;
        }
        if grouped {
            conflicts.push(scope.id.clone());
        }
        if let crate::records::feature::scope::DesignScopePayloadMut::Fillet(slot) =
            scope.payload_mut()
        {
            slot.sets = None;
        }
    }
    conflicts
}

/// The loss that names the Fillet scopes whose set lists were dropped for
/// disagreeing with their radius groups.
pub(crate) fn fillet_set_conflict_loss(
    conflicts: &[String],
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    (!conflicts.is_empty()).then(|| {
        crate::loss::F3dLossCode::FeatureFilletSetConflict.note(format!(
            "{} Fillet scope(s) store set records whose owners differ from the radius groups paired by owner order; the radius groups are kept and the set lists are dropped: {}.",
            conflicts.len(),
            conflicts.join(", ")
        ))
    })
}
