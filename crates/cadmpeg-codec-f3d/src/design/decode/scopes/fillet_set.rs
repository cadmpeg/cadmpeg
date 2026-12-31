// SPDX-License-Identifier: Apache-2.0
//! Fillet set lists named by the prefix of a parameter-owned `Fillet` scope.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::shared_frames::{
    marked_record_reference, treatment_scope_prologue, Members, MARKED_REFERENCE_LEN,
};
use super::sheet_metal_rule::local;
use crate::design::decode::meta::StreamTypes;
use crate::design::DesignFeatureFamily;
use crate::layout::fillet_set_asymmetric as asymmetric;
use crate::layout::fillet_set_current_flags as flags;
use crate::metastream::{next_indexed_record_offset, IndexedRecordOffsets};
use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::bytes::lp_ascii_filtered_view;
use cadmpeg_f3d_native::bytes::zeros_in;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::fillet_set::{
    DesignFilletMidpointOwners, DesignFilletSet, DesignFilletSetLaw, DesignFilletSetList,
    DesignFilletSetListForm, EarlierConstantLayout,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::parameters::DesignParameter;
use cadmpeg_f3d_native::records::parameters::DesignParameterOwner;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::fillet::DesignFilletRadiusGroup;

const INDEXED_HEADER_LEN: usize = 11;
const ENTITY_GUID_CODE_UNITS: u32 = 36;
const CURRENT_FLAG_RUN_ZERO: usize = 1;
const CURRENT_FLAG_RUN_RESERVED: usize = 3;
const CURRENT_FLAG_RUN_LEN: usize = 12;
const COMPACT_FLAG_RUN_FLAG: usize = 1;
const COMPACT_FLAG_RUN_RESERVED: usize = 2;
const COMPACT_FLAG_RUN_LEN: usize = 11;

/// Registered type of a `Fillet` scope.
pub(crate) const SCOPE_TYPE_GUID: &str = "A07D5F17-68CB-464D-9935-BF68E98A865F";
/// Registered type of the set records of a `Fillet` scope.
pub(crate) const SET_TYPE_GUID: &str = "4A557CE2-375C-4F69-AA76-2403109F1493";
/// Scope type version that stores the compact flag run.
const COMPACT_SCOPE_VERSION: u32 = 2;
/// Scope type version that stores the current flag run.
const CURRENT_SCOPE_VERSION: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FilletSetNotes {
    pub(super) padding_assumed: bool,
    pub(super) run_flag_clear: bool,
    /// The list has a form, an order or a corner byte whose reading is assumed.
    pub(super) earlier_form_assumed: bool,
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
    types: &StreamTypes<'_>,
) -> Option<FilletScopePrefix> {
    let (frame, mut cursor) = treatment_scope_prologue(bytes, scope, DesignFeatureFamily::Fillet)?;
    let mut view = View::over_retained(frame);
    view.seek(cursor)?;
    let set_references = distinct_references(&mut view, types)?;
    let set_list_len = view.position().checked_sub(cursor)?;
    cursor = view.position();
    let compatibility = View::u32_le_at(frame, cursor)?;
    cursor = cursor.checked_add(4)?;
    let rolling_ball = *frame.get(cursor)?;
    let compact_version =
        type_version(types, scope.record_index, SCOPE_TYPE_GUID) == Some(COMPACT_SCOPE_VERSION);
    let forms: &[DesignFilletSetListForm] = if compact_version {
        &[
            DesignFilletSetListForm::Compact,
            DesignFilletSetListForm::Current,
        ]
    } else if frame.get(cursor..cursor.checked_add(2)?) == Some(&[1, 1]) {
        &[DesignFilletSetListForm::Compact]
    } else {
        &[DesignFilletSetListForm::Current]
    };
    let (form, run) = forms
        .iter()
        .find_map(|form| Some((*form, flag_run(frame, cursor, *form, types)?)))?;
    let FlagRun {
        flag,
        padding_assumed,
        group_references,
        inline_types,
    } = run;
    if group_references.len() != set_references.len() {
        return None;
    }
    group_references
        .iter()
        .all(|group| scope.names_record(*group))
        .then_some(FilletScopePrefix {
            compatibility,
            rolling_ball,
            form,
            notes: FilletSetNotes {
                padding_assumed,
                run_flag_clear: !flag,
                earlier_form_assumed: inline_types
                    || set_list_len != plain_list_len(set_references.len())?
                    || match form {
                        DesignFilletSetListForm::Compact => rolling_ball == 0,
                        DesignFilletSetListForm::Current => states_another_type(
                            types,
                            scope.record_index,
                            (SCOPE_TYPE_GUID, CURRENT_SCOPE_VERSION),
                        ),
                    },
            },
            set_references,
            group_references,
        })
}

/// The length of a counted run of references without inline types.
fn plain_list_len(count: usize) -> Option<usize> {
    count.checked_mul(MARKED_REFERENCE_LEN)?.checked_add(4)
}

struct FlagRun {
    flag: bool,
    padding_assumed: bool,
    group_references: Vec<u32>,
    /// A reference of the group list has an inline type.
    inline_types: bool,
}

/// The flag run at `at` in `form`, when the group list and the entity GUID
/// follow it.
fn flag_run(
    frame: &[u8],
    at: usize,
    form: DesignFilletSetListForm,
    types: &StreamTypes<'_>,
) -> Option<FlagRun> {
    let flag = |place: usize| match frame.get(at.checked_add(place)?)? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    };
    flag(0)?;
    let (flag, reserved, len) = match form {
        DesignFilletSetListForm::Compact => (
            flag(COMPACT_FLAG_RUN_FLAG)?,
            COMPACT_FLAG_RUN_RESERVED,
            COMPACT_FLAG_RUN_LEN,
        ),
        DesignFilletSetListForm::Current => {
            if frame.get(at.checked_add(CURRENT_FLAG_RUN_ZERO)?) != Some(&0) {
                return None;
            }
            (
                flag(CURRENT_FLAG_RUN_ZERO + 1)?,
                CURRENT_FLAG_RUN_RESERVED,
                CURRENT_FLAG_RUN_LEN,
            )
        }
    };
    let padding_assumed = *frame.get(at.checked_add(reserved)?)? != 0;
    let mut view = View::over_retained(frame);
    let list_at = at.checked_add(len)?;
    view.seek(list_at)?;
    let group_references = distinct_references(&mut view, types)?;
    let inline_types =
        view.position() != list_at.checked_add(plain_list_len(group_references.len())?)?;
    (view.u32_le()? == ENTITY_GUID_CODE_UNITS).then_some(FlagRun {
        flag,
        padding_assumed,
        group_references,
        inline_types,
    })
}

/// The records that a counted run of references names, when it names none twice.
fn distinct_references(view: &mut View<'_>, types: &StreamTypes<'_>) -> Option<Vec<u32>> {
    let count = view.u32_le()?;
    let count = view.counted(u64::from(count), MARKED_REFERENCE_LEN)?.get();
    let mut seen = std::collections::HashSet::new();
    (0..count)
        .map(|_| {
            let record = local(view, types, None)?.value;
            seen.insert(record).then_some(record)
        })
        .collect()
}

/// The fillet set list of `scope`, admitted when the prefix, every set frame,
/// and every owner reference match their forms.
pub(super) fn fillet_set_list(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    parameters: &[DesignParameter],
    parameter_owners: &[DesignParameterOwner],
    types: &StreamTypes<'_>,
) -> Option<(DesignFilletSetList, FilletSetNotes)> {
    let FilletScopePrefix {
        set_references,
        compatibility,
        rolling_ball,
        form,
        mut notes,
        group_references,
    } = fillet_scope_prefix(bytes, scope, types)?;
    let count = u32::try_from(set_references.len()).ok()?;
    if count == 0 || compatibility > 1 || (compatibility == 1 && count != 1) {
        return None;
    }
    let is_plain_compact = form == DesignFilletSetListForm::Compact
        && !notes.earlier_form_assumed
        && !notes.run_flag_clear;
    notes.earlier_form_assumed |= form == DesignFilletSetListForm::Compact;
    let mut sets = Vec::new();
    let mut ordinals = Vec::new();
    for (set_record_index, group_record_index) in set_references.into_iter().zip(group_references) {
        let (set, ordinal, assumed) = fillet_set(
            bytes,
            records,
            (set_record_index, count),
            scope,
            parameters,
            parameter_owners,
            types,
        )?;
        if set.group_record_index != group_record_index
            || (compatibility == 1) != set.has_implicit_ordinal()
        {
            return None;
        }
        notes.earlier_form_assumed |= assumed;
        sets.push(set);
        ordinals.push(ordinal);
    }
    if !ordinals_are_a_permutation(&ordinals) {
        for ((place, ordinal), set) in (0..).zip(&mut ordinals).zip(&sets) {
            if *ordinal == 0 && set.is_unweighted_constant() {
                *ordinal = place;
            }
        }
        if !ordinals_are_a_permutation(&ordinals) {
            return None;
        }
        notes.earlier_form_assumed = true;
    }
    if !(is_plain_compact && short_sets_keep_their_form(&sets, &ordinals)) {
        for set in sets.iter_mut().filter(|set| set.is_short_constant()) {
            set.tangent_chain = Some(false);
        }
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

/// Whether each set beside a short constant set has the current form, the
/// form of version 9, or the short form, and the places of the short sets
/// complete the ordinals of the others.
fn short_sets_keep_their_form(sets: &[DesignFilletSet], ordinals: &[u32]) -> bool {
    let Some(compact) = EarlierConstantLayout::COMPACT.frame_length(0) else {
        return false;
    };
    let placed = (0..)
        .zip(sets)
        .zip(ordinals)
        .map(|((place, set), ordinal)| {
            if set.is_short_constant() {
                place
            } else {
                *ordinal
            }
        })
        .collect::<Vec<u32>>();
    ordinals_are_a_permutation(&placed)
        && sets.iter().all(|set| {
            set.is_short_constant()
                || set.curvature_continuity.is_some()
                || (matches!(set.law, DesignFilletSetLaw::Constant { .. })
                    && usize::try_from(set.frame_length) == Ok(compact))
        })
}

struct StoredSet {
    len: usize,
    group_record_index: u32,
    law: DesignFilletSetLaw,
    tangency_weight_owner_record_index: Option<u32>,
    tangent_chain: Option<bool>,
    curvature_continuity: Option<bool>,
    ordinal: u32,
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
    let tangent_chain = Some(flag(flags::TANGENT_CHAIN)?);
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
    members.unset()?;
    let ordinal = members.0.u32_le()?;
    let tangency_weight_owner_record_index = members.reference()?.record()?;
    members.unset()?;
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
        tangency_weight_owner_record_index: Some(tangency_weight_owner_record_index),
        tangent_chain,
        curvature_continuity: Some(curvature_continuity),
        ordinal,
    })
}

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

/// The type version of a record whose registered type is `guid`.
fn type_version(types: &StreamTypes<'_>, record_index: u32, guid: &str) -> Option<u32> {
    types
        .get(u64::from(record_index))
        .filter(|(registered, _)| registered.eq_ignore_ascii_case(guid))
        .map(|(_, version)| version)
}

/// Whether the type table gives a record another type or type version. A record
/// without a row states none.
fn states_another_type(
    types: &StreamTypes<'_>,
    record_index: u32,
    (guid, version): (&str, u32),
) -> bool {
    types
        .get(u64::from(record_index))
        .is_some_and(|(registered, stated)| {
            stated != version || !registered.eq_ignore_ascii_case(guid)
        })
}

/// The set at `start`, and whether its layout is assumed. The layout that the
/// type version names is tried first, then the current form, then the one
/// earlier layout that fits.
fn stored_set(
    bytes: &[u8],
    start: usize,
    record_index: u32,
    types: &StreamTypes<'_>,
) -> Option<(StoredSet, bool)> {
    let earlier = |layout: &EarlierConstantLayout| {
        Some((earlier_constant_set(layout, bytes, start, types)?, true))
    };
    type_version(types, record_index, SET_TYPE_GUID)
        .and_then(EarlierConstantLayout::of_version)
        .and_then(|layout| earlier(&layout))
        .or_else(|| {
            let current = (SET_TYPE_GUID, DesignFilletSet::CURRENT_FORM_VERSION);
            let assumed = states_another_type(types, record_index, current);
            Some((current_set(bytes, start)?, assumed))
        })
        .or_else(|| {
            let mut fits = EarlierConstantLayout::ALL.iter().filter_map(earlier);
            let set = fits.next()?;
            fits.next().is_none().then_some(set)
        })
}

fn earlier_constant_set(
    layout: &EarlierConstantLayout,
    bytes: &[u8],
    start: usize,
    types: &StreamTypes<'_>,
) -> Option<StoredSet> {
    let mut view = View::over_retained(bytes);
    view.seek(start)?;
    let head = view.take(layout.edge_group)?;
    let named = [EarlierConstantLayout::FORM_MARKER, layout.tangent_chain];
    let tangent_chain = head[layout.tangent_chain];
    if head[EarlierConstantLayout::FORM_MARKER] != 1
        || tangent_chain > 1
        || (INDEXED_HEADER_LEN..head.len()).any(|at| head[at] != 0 && !named.contains(&at))
    {
        return None;
    }
    let group_record_index = local(&mut view, types, None)?.value;
    let mut members = Members(view);
    members.zeros(
        layout
            .radius_owner
            .checked_sub(layout.edge_group)?
            .checked_sub(MARKED_REFERENCE_LEN)?,
    )?;
    let radius_owner_record_index = local(&mut members.0, types, None)?.value;
    if layout.unset_fields {
        members.unset()?;
    }
    let ordinal = members.0.u32_le()?;
    let tangency_weight_owner_record_index = if layout.weight {
        Some(local(&mut members.0, types, None)?.value)
    } else {
        None
    };
    if layout.unset_fields {
        members.unset()?;
    }
    let end = members.0.position();
    let (_, next_index_at) = lp_ascii_filtered_view(bytes, end, 3..=3, u8::is_ascii_digit)?;
    let len = end.checked_sub(start)?;
    let after_owner = start
        .checked_add(layout.radius_owner)?
        .checked_add(MARKED_REFERENCE_LEN)?;
    let is_short = layout.unset_fields
        && !layout.weight
        && Some(len) == layout.frame_length(0)
        && tangent_chain == 0
        && zeros_in(bytes, after_owner..end)
        && View::u32_le_at(bytes, next_index_at) == Some(group_record_index);
    Some(StoredSet {
        len,
        group_record_index,
        law: DesignFilletSetLaw::Constant {
            radius_owner_record_index,
        },
        tangency_weight_owner_record_index,
        tangent_chain: (!is_short).then_some(tangent_chain == 1),
        curvature_continuity: None,
        ordinal,
    })
}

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

fn fillet_set(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    (record_index, count): (u32, u32),
    scope: &DesignParameterScope,
    parameters: &[DesignParameter],
    parameter_owners: &[DesignParameterOwner],
    types: &StreamTypes<'_>,
) -> Option<(DesignFilletSet, u32, bool)> {
    let [start] = records.offsets(record_index) else {
        return None;
    };
    let start = *start;
    let stored = stored_set(bytes, start, record_index, types)
        .filter(|(set, _)| {
            set.ordinal < count
                && owners_hold(
                    &set.law,
                    set.tangency_weight_owner_record_index,
                    scope,
                    parameters,
                    parameter_owners,
                )
        })
        .and_then(|(set, assumed)| {
            Some((
                DesignFilletSet {
                    record_index,
                    byte_offset: u64::try_from(start).ok()?,
                    frame_length: u64::try_from(set.len).ok()?,
                    group_record_index: set.group_record_index,
                    law: set.law,
                    tangency_weight_owner_record_index: set.tangency_weight_owner_record_index,
                    tangent_chain: set.tangent_chain,
                    curvature_continuity: set.curvature_continuity,
                },
                set.ordinal,
                assumed,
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
        .map(|set| (set, 0, true));
    stored.or(unweighted)
}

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
            .all(|&(start, end)| zeros_in(frame, start..end))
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

fn owned_source_kind<'a>(
    scope: &DesignParameterScope,
    owner_record_index: u32,
    parameters: &'a [DesignParameter],
    parameter_owners: &[DesignParameterOwner],
) -> Option<&'a str> {
    let stream = native_stream(&scope.id)?;
    let owner = scope.sole_owner_at(owner_record_index, parameter_owners)?;
    let mut owned = parameters.iter().filter(|parameter| {
        native_stream(&parameter.id) == Some(stream)
            && parameter.record_index == owner.parameter_record_index()
            && parameter.owner_record_index() == Some(owner.record_index())
    });
    let parameter = owned.next()?;
    owned.next().is_none().then(|| parameter.source_kind_str())
}

pub(crate) fn fillet_set_matches_radius_group(
    set: &DesignFilletSet,
    group: &DesignFilletRadiusGroup,
    owned_parameter: impl Fn(u32) -> Option<u32>,
) -> bool {
    set.law.radius_law(&owned_parameter).as_ref() == Some(&group.law)
        && set.tangency_weight_owner_record_index.is_none_or(|owner| {
            owned_parameter(owner)
                .is_some_and(|record| group.tangency_weight_parameter_record_index == Some(record))
        })
}

pub(crate) type DecodedGroupKeys = std::collections::HashSet<(String, u32, u32)>;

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

pub(crate) fn settle_fillet_sets(
    scopes: &mut [DesignParameterScope],
    decoded_groups: &DecodedGroupKeys,
    radius_groups: &mut [DesignFilletRadiusGroup],
    parameter_owners: &[DesignParameterOwner],
) -> Vec<String> {
    let mut conflicts = Vec::new();
    for scope in scopes {
        let Some(sets) = scope.fillet_sets() else {
            continue;
        };
        let stream = native_stream(&scope.id);
        let grouped = sets.sets.iter().all(|set| {
            stream.is_some_and(|stream| {
                decoded_groups.contains(&(
                    stream.to_owned(),
                    scope.record_index,
                    set.group_record_index,
                ))
            })
        });
        if !grouped && !sets.supports_set_law_projection() {
            if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::Fillet(
                slot,
            ) = scope.payload_mut()
            {
                slot.sets = None;
            }
            continue;
        }
        let is_open = sets.treating_sets().is_empty();
        let owned_parameter = |owner_record_index: u32| {
            scope
                .sole_owner_at(owner_record_index, parameter_owners)
                .map(DesignParameterOwner::parameter_record_index)
        };
        let set_of = |group: &DesignFilletRadiusGroup| {
            sets.sets
                .iter()
                .find(|set| set.group_record_index == group.group_record_index)
        };
        let (mut edge_groups, mut face_groups) = radius_groups
            .iter_mut()
            .filter(|group| {
                native_stream(&group.id) == stream && group.scope_record_index == scope.record_index
            })
            .partition::<Vec<_>, _>(|group| set_of(group).is_some());
        let mut differs = false;
        for group in &mut edge_groups {
            let Some(set) = set_of(group) else {
                continue;
            };
            if fillet_set_matches_radius_group(set, group, owned_parameter) {
                continue;
            }
            differs = true;
            if is_open {
                continue;
            }
            let before = group.clone();
            if let Some(law) = set.law.radius_law(owned_parameter) {
                group.law = law;
            }
            if let Some(owner) = set.tangency_weight_owner_record_index {
                group.tangency_weight_parameter_record_index = owned_parameter(owner);
            }
            face_groups.retain_mut(|face_group| {
                let paired = face_group.law == before.law
                    && face_group.tangency_weight_parameter_record_index
                        == before.tangency_weight_parameter_record_index;
                if paired {
                    face_group.law = group.law.clone();
                    face_group.tangency_weight_parameter_record_index =
                        group.tangency_weight_parameter_record_index;
                }
                !paired
            });
        }
        if differs {
            conflicts.push(scope.id.clone());
        }
    }
    conflicts
}

pub(crate) fn fillet_set_conflict_loss(
    conflicts: &[String],
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    (!conflicts.is_empty()).then(|| {
        crate::loss::F3dLossCode::FeatureFilletSetConflict.note(format!(
            "{} Fillet scope(s) store set records whose owners differ from the radius groups paired by owner order; the sets are kept, and each radius group takes the parameters of its set, unless a constant set of the scope, other than a short one, names no tangency weight: {}.",
            conflicts.len(),
            conflicts.iter().collect::<crate::loss::named_records::NamedRecords>()
        ))
    })
}
