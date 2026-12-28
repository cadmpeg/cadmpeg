// SPDX-License-Identifier: Apache-2.0
//! Fillet set lists named by the prefix of a parameter-owned `Fillet` scope.

use super::shared_frames::{
    marked_record_reference, treatment_scope_prologue, Members, MARKED_REFERENCE_LEN, UNSET_LEN,
};
use super::sheet_metal_rule::local;
use crate::design::decode::meta::StreamTypes;
use crate::design::DesignFeatureFamily;
use crate::layout::fillet_set_asymmetric as asymmetric;
use crate::layout::fillet_set_compact_constant as compact;
use crate::layout::fillet_set_current_flags as flags;
use crate::layout::fillet_set_short_constant as short;
use crate::metastream::{next_indexed_record_offset, IndexedRecordOffsets};
use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::bytes::lp_ascii_filtered_view;
use cadmpeg_f3d_native::bytes::zeros_in;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::fillet_set::{
    DesignFilletMidpointOwners, DesignFilletSet, DesignFilletSetLaw, DesignFilletSetList,
    DesignFilletSetListForm,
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

const SET_TYPE_GUID: &str = "4A557CE2-375C-4F69-AA76-2403109F1491";
/// Scope type version that stores the compact flag run.
const COMPACT_SCOPE_VERSION: u32 = 2;
/// Set type version with a compact constant layout that the specification gives.
const COMPACT_SET_VERSION: u32 = 9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FilletSetNotes {
    pub(super) padding_assumed: bool,
    pub(super) run_flag_clear: bool,
    /// The list has a set version or a corner byte whose reading is assumed.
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
    cursor = view.position();
    let compatibility = View::u32_le_at(frame, cursor)?;
    cursor += 4;
    let rolling_ball = *frame.get(cursor)?;
    let flag = |at: usize| match frame.get(cursor + at)? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    };
    flag(0)?;
    let compact = types
        .get(u64::from(scope.record_index))
        .is_some_and(|(_, version)| version == COMPACT_SCOPE_VERSION)
        || frame.get(cursor..cursor + 2) == Some(&[1, 1]);
    let (form, run_flag, reserved, run_len) = if compact {
        (
            DesignFilletSetListForm::Compact,
            flag(COMPACT_FLAG_RUN_FLAG)?,
            COMPACT_FLAG_RUN_RESERVED,
            COMPACT_FLAG_RUN_LEN,
        )
    } else {
        if frame.get(cursor + CURRENT_FLAG_RUN_ZERO) != Some(&0) {
            return None;
        }
        (
            DesignFilletSetListForm::Current,
            flag(CURRENT_FLAG_RUN_ZERO + 1)?,
            CURRENT_FLAG_RUN_RESERVED,
            CURRENT_FLAG_RUN_LEN,
        )
    };
    let padding_assumed = *frame.get(cursor + reserved)? != 0;
    cursor += run_len;
    view.seek(cursor)?;
    let group_references = distinct_references(&mut view, types)?;
    if group_references.len() != set_references.len() || view.u32_le()? != ENTITY_GUID_CODE_UNITS {
        return None;
    }
    group_references
        .iter()
        .all(|group| scope.names_record(*group))
        .then_some(FilletScopePrefix {
            set_references,
            compatibility,
            rolling_ball,
            form,
            notes: FilletSetNotes {
                padding_assumed,
                run_flag_clear: !run_flag,
                earlier_form_assumed: compact && rolling_ball == 0,
            },
            group_references,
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
    if compatibility > 1 || (compatibility == 1 && count != 1) {
        return None;
    }
    let mut sets = Vec::new();
    let mut ordinals = Vec::new();
    for (set_record_index, group_record_index) in set_references.into_iter().zip(group_references) {
        notes.earlier_form_assumed |= set_version(types, set_record_index)
            .is_some_and(|version| version < COMPACT_SET_VERSION);
        let (set, ordinal) = fillet_set(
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

struct StoredSet {
    len: usize,
    group_record_index: u32,
    law: DesignFilletSetLaw,
    tangency_weight_owner_record_index: Option<u32>,
    tangent_chain: bool,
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

/// The type version of a fillet-set record.
fn set_version(types: &StreamTypes<'_>, record_index: u32) -> Option<u32> {
    types
        .get(u64::from(record_index))
        .filter(|(guid, _)| guid.eq_ignore_ascii_case(SET_TYPE_GUID))
        .map(|(_, version)| version)
}

/// Layout of a constant set whose type version precedes the current form.
/// Offsets are relative to the indexed header, and `gap` is the zero run
/// between the edge-group reference and the `Radius` owner reference.
struct EarlierConstant {
    tangent_chain: usize,
    edge_group: usize,
    gap: usize,
    unset_fields: bool,
    weight: bool,
}

impl EarlierConstant {
    const FORM_MARKER: usize = 22;

    const fn of_version(version: u32) -> Option<Self> {
        const SHORT_GAP: usize = short::RADIUS_OWNER_REFERENCE - short::ZERO_RUN_AT_37;
        let (tangent_chain, edge_group, gap) = match version {
            3 => (23, 25, 17),
            4 | 6 => (short::FLAG, short::EDGE_GROUP_REFERENCE, SHORT_GAP),
            7 => (short::FLAG, short::EDGE_GROUP_REFERENCE, SHORT_GAP + 1),
            COMPACT_SET_VERSION => (
                compact::FLAG,
                compact::EDGE_GROUP_REFERENCE,
                compact::RADIUS_OWNER_REFERENCE
                    - compact::EDGE_GROUP_REFERENCE
                    - MARKED_REFERENCE_LEN,
            ),
            _ => return None,
        };
        Some(Self {
            tangent_chain,
            edge_group,
            gap,
            unset_fields: version > 3,
            weight: version > 4,
        })
    }

    fn read(&self, bytes: &[u8], start: usize, types: &StreamTypes<'_>) -> Option<StoredSet> {
        let mut view = View::over_retained(bytes);
        view.seek(start)?;
        let head = view.take(self.edge_group)?;
        let tangent_chain = head[self.tangent_chain];
        let named = [Self::FORM_MARKER, self.tangent_chain];
        if head[Self::FORM_MARKER] != 1
            || tangent_chain > 1
            || (INDEXED_HEADER_LEN..head.len()).any(|at| head[at] != 0 && !named.contains(&at))
        {
            return None;
        }
        let group_record_index = local(&mut view, types, None)?.value;
        let mut members = Members(view);
        members.zeros(self.gap)?;
        let radius_owner_record_index = local(&mut members.0, types, None)?.value;
        if self.unset_fields {
            members.unset()?;
        }
        let ordinal = members.0.u32_le()?;
        let tangency_weight_owner_record_index = if self.weight {
            Some(local(&mut members.0, types, None)?.value)
        } else {
            None
        };
        if self.unset_fields {
            members.unset()?;
        }
        let end = members.0.position();
        lp_ascii_filtered_view(bytes, end, 3..=3, u8::is_ascii_digit)?;
        Some(StoredSet {
            len: end.checked_sub(start)?,
            group_record_index,
            law: DesignFilletSetLaw::Constant {
                radius_owner_record_index,
            },
            tangency_weight_owner_record_index,
            tangent_chain: tangent_chain == 1,
            curvature_continuity: None,
            ordinal,
        })
    }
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
) -> Option<(DesignFilletSet, u32)> {
    let [start] = records.offsets(record_index) else {
        return None;
    };
    let start = *start;
    let stored = match set_version(types, record_index).and_then(EarlierConstant::of_version) {
        Some(layout) => layout.read(bytes, start, types),
        None => current_set(bytes, start),
    }
    .filter(|set| {
        set.ordinal < count
            && owners_hold(
                &set.law,
                set.tangency_weight_owner_record_index,
                scope,
                parameters,
                parameter_owners,
            )
    })
    .and_then(|set| {
        Some((
            DesignFilletSet {
                record_index,
                byte_offset: u64::try_from(start).ok()?,
                frame_length: u64::try_from(set.len).ok()?,
                group_record_index: set.group_record_index,
                law: set.law,
                tangency_weight_owner_record_index: set.tangency_weight_owner_record_index,
                tangent_chain: Some(set.tangent_chain),
                curvature_continuity: set.curvature_continuity,
            },
            set.ordinal,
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
        .map(|set| (set, 0));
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
            "{} Fillet scope(s) store set records whose owners differ from the radius groups paired by owner order; the sets are kept, and each radius group takes the parameters of its set: {}.",
            conflicts.len(),
            conflicts.join(", ")
        ))
    })
}
