// SPDX-License-Identifier: Apache-2.0
//! Exact draft operation scopes.

use super::shared_frames::exact_fixed_scalar;
use super::shared_frames::marked_record_reference;
use super::shared_frames::MARKED_REFERENCE_LEN;
use crate::bytes::{
    local_reference_target, typed_local_reference_target, TYPED_LOCAL_REFERENCE_LEN,
};
use crate::design::decode::text::relaxed_guid_end;
use crate::design::design_feature_family;
use crate::design::DesignFeatureFamily;
use crate::ids::native_stream;
use crate::layout::draft_operation_prefix as prefix;
use crate::layout::draft_parting_group_suffix as suffix;
use crate::layout::draft_parting_prefix as parting_prefix;
use crate::layout::draft_version_2_prefix as version_2;
use crate::layout::draft_version_4_prefix as version_4;
use crate::loss::F3dLossCode;
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::direct_face::DesignDraftFlags;
use crate::records::feature::direct_face::DesignDraftOperation;
use crate::records::feature::direct_face::DesignDraftParting;
use crate::records::feature::direct_face::DesignDraftTwoSided;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::identity::Located;
use crate::records::parameters::DesignParameterOwner;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::decode::View;
use cadmpeg_ir::scalar::FiniteReal;

const MODE_SINGLE_ANGLE: u32 = 1;

/// The type versions of a `Draft` scope whose prologue names one anchor group
/// and no parting tool.
#[derive(Clone, Copy, PartialEq, Eq)]
enum NeutralPrologue {
    Version2,
    Version4,
}

impl NeutralPrologue {
    fn of(type_version: Option<u32>) -> Option<Self> {
        match type_version? {
            2 => Some(Self::Version2),
            4 => Some(Self::Version4),
            _ => None,
        }
    }
}

pub(super) fn exact_draft_operation_with_owners(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    type_version: Option<u32>,
    parameter_owners: &[DesignParameterOwner],
) -> Option<DesignDraftOperation> {
    // The frame is variable-length and carries six or more references, so no
    // frame length or reference count identifies the record. The ordered
    // reference table is in record-index order, so the two scalar lanes hold no
    // fixed position in it either: they sort before the operand groups in one
    // document and after them in another. The lanes are identified by their own
    // properties instead. They are the only scope-owned fixed scalars among the
    // references, and their local ordinals order them.
    if design_feature_family(&scope.kind()) != Some(DesignFeatureFamily::Draft)
        || scope.reference_members().len() < 6
    {
        return None;
    }
    let scope_stream = native_stream(&scope.id);
    let mut lanes = scope
        .reference_members()
        .values()
        .filter_map(|record_index| {
            if let Some(scalar) = exact_fixed_scalar(bytes, records, *record_index) {
                return (scalar.owner_record_index == Some(scope.record_index)).then_some((
                    *record_index,
                    u32::from(scalar.ordinal),
                    scalar.value,
                    scalar.value_offset,
                ));
            }
            let mut owners = parameter_owners.iter().filter(|owner| {
                owner.record_index() == *record_index
                    && owner.scope_record_index() == scope.record_index
                    && scope_stream.is_none_or(|stream| native_stream(owner.id()) == Some(stream))
            });
            let owner = owners.next()?;
            if owners.next().is_some() {
                return None;
            }
            Some((
                *record_index,
                owner.local_ordinal(),
                owner.evaluated_value(),
                owner.evaluated_value_offset(),
            ))
        });
    let (Some(mut first), Some(mut second), None) = (lanes.next(), lanes.next(), lanes.next())
    else {
        return None;
    };
    if first.1 > second.1 {
        std::mem::swap(&mut first, &mut second);
    }
    let (angle_record_index, angle_ordinal, angle, angle_offset) = first;
    let (opposite_angle_record_index, opposite_ordinal, opposite, opposite_offset) = second;
    if angle_ordinal != 0 || opposite_ordinal != 1 {
        return None;
    }
    let prologue = NeutralPrologue::of(type_version);
    let flags = draft_flags(
        bytes,
        scope,
        prologue,
        [angle_record_index, opposite_angle_record_index],
    )
    .ok()?;
    let ignores_opposite = prologue.is_some() && flags.is_some();
    let opposite_angle = match flags.and_then(|flags| flags.two_sided) {
        _ if flags.is_some_and(|flags| flags.parting.is_some()) => Some(opposite),
        None if ignores_opposite || opposite.get() == 0.0 => None,
        Some(DesignDraftTwoSided::TwoAngles) => Some(opposite),
        Some(DesignDraftTwoSided::Symmetric) if opposite == angle => Some(opposite),
        _ => return None,
    };
    Some(DesignDraftOperation {
        angle: cadmpeg_ir::scalar::Angle::from_assigned_real(angle),
        angle_record_index,
        angle_offset,
        opposite_angle_record_index,
        opposite_angle_offset: opposite_offset,
        opposite_angle: opposite_angle.map(cadmpeg_ir::scalar::Angle::from_assigned_real),
        flags,
    })
}

fn draft_flags(
    bytes: &[u8],
    scope: &DesignParameterScope,
    prologue: Option<NeutralPrologue>,
    lanes: [u32; 2],
) -> Result<Option<DesignDraftFlags>, ()> {
    let [angle_record_index, opposite_angle_record_index] = lanes;
    let start = usize::try_from(scope.byte_offset()).map_err(|_| ())?;
    let length = usize::try_from(scope.frame_length()).map_err(|_| ())?;
    let end = start.checked_add(length).ok_or(())?.min(bytes.len());
    let frame = bytes.get(start..end).ok_or(())?;
    let property_block = match frame.get(prefix::PROPERTY_PRESENCE) {
        Some(0) => 0,
        Some(1) if View::u32_le_at(frame, prefix::PROPERTY_PRESENCE + 1) == Some(0) => 4,
        _ => return Ok(None),
    };
    if frame.get(prefix::ZERO_RUN_9..prefix::PROPERTY_PRESENCE) != Some(&[0; 9]) {
        return Ok(None);
    }
    let frame = frame.get(property_block..).ok_or(())?;
    if let Some(prologue) = prologue {
        return Ok(neutral_flags(frame, scope, prologue, lanes));
    }
    let Some(form @ 1..=3) = View::u32_le_at(frame, prefix::ANCHOR_KIND) else {
        return Ok(None);
    };
    let names_lanes = View::u32_le_at(frame, prefix::FORM).is_some_and(|direction| {
        direction == prefix::FORM_VALUE
            || (form == DesignDraftParting::MOVING_LINE && matches!(direction, 1 | 2))
    }) && marked_record_reference(frame, prefix::ANGLE_REFERENCE)
        == Some(angle_record_index)
        && marked_record_reference(frame, prefix::OPPOSITE_ANGLE_REFERENCE)
            == Some(opposite_angle_record_index);
    if !names_lanes {
        return Ok(None);
    }
    let flag = |offset| match frame.get(offset) {
        Some(0) => Some(false),
        Some(1) => Some(true),
        _ => None,
    };
    let mode = View::u32_le_at(frame, prefix::MODE).ok_or(())?;
    if form != 1 {
        return Ok(
            parting_groups(frame, property_block, scope, form, mode).and_then(|parting| {
                Some(DesignDraftFlags {
                    flipped: flag(prefix::FLIPPED)?,
                    tangent_chain: flag(prefix::TANGENT_CHAIN)?,
                    two_sided: None,
                    parting: Some(parting),
                })
            }),
        );
    }
    let flipped = flag(prefix::FLIPPED).ok_or(())?;
    let tangent_chain = flag(prefix::TANGENT_CHAIN).ok_or(())?;
    let two_sided = match mode {
        MODE_SINGLE_ANGLE => None,
        mode => Some(DesignDraftTwoSided::try_from(mode).map_err(|_| ())?),
    };
    Ok(Some(DesignDraftFlags {
        flipped,
        tangent_chain,
        two_sided,
        parting: None,
    }))
}

/// The flags of a prologue of type version 2 or 4. `frame` starts so that it
/// holds each field at its offset without a property block.
fn neutral_flags(
    frame: &[u8],
    scope: &DesignParameterScope,
    prologue: NeutralPrologue,
    lanes: [u32; 2],
) -> Option<DesignDraftFlags> {
    let flag = |offset| match frame.get(offset) {
        Some(0) => Some(false),
        Some(1) => Some(true),
        _ => None,
    };
    let zeros = |at: usize, count: usize| {
        frame
            .get(at..at + count)
            .is_some_and(|run| run.iter().all(|byte| *byte == 0))
    };
    let (flipped, tangent_at, mode_at, lanes_at, [before_anchor, after_anchor]) = match prologue {
        NeutralPrologue::Version2 => (
            flag(version_2::FLIPPED)?,
            version_2::TANGENT_CHAIN,
            version_2::MODE,
            version_2::LEN,
            [1, 0],
        ),
        NeutralPrologue::Version4
            if zeros(version_4::ZERO_BYTE, 1)
                && View::u32_le_at(frame, version_4::CONSTANT_ONE) == Some(1)
                && zeros(version_4::ZERO_RUN_2, 2) =>
        {
            (
                false,
                version_4::TANGENT_CHAIN,
                version_4::MODE,
                version_4::LEN,
                [2, 1],
            )
        }
        NeutralPrologue::Version4 => return None,
    };
    let tangent_chain = flag(tangent_at)?;
    let two_sided = match View::u32_le_at(frame, mode_at)? {
        MODE_SINGLE_ANGLE => None,
        mode => Some(DesignDraftTwoSided::try_from(mode).ok()?),
    };
    let typed = typed_local_reference_target(frame, lanes_at).is_some();
    let width = if typed {
        TYPED_LOCAL_REFERENCE_LEN
    } else {
        MARKED_REFERENCE_LEN
    };
    let reference = |at| local_reference_target(frame, at, typed);
    let zeros_at = lanes_at + 2 * width + 2 * size_of::<f64>();
    let anchor_at = zeros_at + before_anchor;
    let one_at = anchor_at + width + after_anchor;
    let anchor = reference(anchor_at)?;
    let faces = reference(one_at + size_of::<u32>())?;
    let owned = |record: u32| {
        scope
            .reference_members()
            .values()
            .any(|member| *member == record)
    };
    (lanes.map(Some) == [reference(lanes_at), reference(lanes_at + width)]
        && zeros(zeros_at, before_anchor)
        && zeros(anchor_at + width, after_anchor)
        && View::u32_le_at(frame, one_at) == Some(1)
        && anchor != faces
        && owned(anchor)
        && owned(faces))
    .then_some(DesignDraftFlags {
        flipped,
        tangent_chain,
        two_sided,
        parting: None,
    })
}

/// The loss of a `Draft` of type version 2 or 4 that sets a control whose
/// meaning is taken from the later versions.
pub(super) fn earlier_draft_control_loss(
    scope: &DesignParameterScope,
    type_version: Option<u32>,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    NeutralPrologue::of(type_version)?;
    let version = type_version?;
    let flags = scope.draft_operation()?.flags?;
    (flags.flipped || flags.two_sided.is_some()).then(|| {
        F3dLossCode::DraftEarlierControlAssumed.note(format!(
            "Draft scope {} has a scope type of version {version}; its flipped Boolean and its mode are read as in version 5 (DR-4996).",
            scope.id
        ))
    })
}

/// The parting controls of `frame`, which starts `property_block` bytes after
/// the scope and so holds each prologue field at its offset without a block.
fn parting_groups(
    frame: &[u8],
    property_block: usize,
    scope: &DesignParameterScope,
    form: u32,
    mode: u32,
) -> Option<DesignDraftParting> {
    let count_at = usize::try_from(
        scope
            .reference_count_offset()
            .checked_sub(scope.byte_offset())?,
    )
    .ok()?;
    let bytes = frame.get(..count_at.checked_sub(property_block)?)?;
    let prefix_scalars = [
        FiniteReal::new(View::f64_le_at(bytes, parting_prefix::FIRST_SCALAR)?)?,
        FiniteReal::new(View::f64_le_at(bytes, parting_prefix::SECOND_SCALAR)?)?,
    ];
    let boundary_flag = match *bytes.get(parting_prefix::BOUNDARY_FLAG)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let reference = |offset| {
        let value = marked_record_reference(bytes, offset)?;
        (value != 0
            && scope
                .reference_members()
                .values()
                .any(|member| *member == value))
        .then_some(Located {
            value,
            offset: scope
                .byte_offset()
                .checked_add(u64_from_index(property_block.checked_add(offset)?))?,
        })
    };
    // A reference to record 0 is no reference, so u32 one here is the word that
    // a later form stores before the marker.
    let word_at = parting_prefix::FIXED_EDGES_PRESENT;
    let fixed_edges_at = if View::u32_le_at(bytes, word_at)? == 1 {
        word_at.checked_add(size_of::<u32>())?
    } else {
        word_at
    };
    let (fixed_edges, group_at) = match *bytes.get(fixed_edges_at)? {
        0 => (None, fixed_edges_at.checked_add(1)?),
        1 => (
            Some(reference(fixed_edges_at)?),
            fixed_edges_at.checked_add(MARKED_REFERENCE_LEN)?,
        ),
        _ => return None,
    };
    let pull = reference(group_at.checked_add(suffix::PULL_REFERENCE)?)?;
    let tool = reference(group_at.checked_add(suffix::TOOL_REFERENCE)?)?;
    let faces = reference(group_at.checked_add(suffix::FACES_REFERENCE)?)?;
    if View::u32_le_at(bytes, group_at.checked_add(suffix::CONSTANT_ONE)?) != Some(1)
        || pull.value == tool.value
        || pull.value == faces.value
        || tool.value == faces.value
        || fixed_edges
            .is_some_and(|fixed| [pull.value, tool.value, faces.value].contains(&fixed.value))
    {
        return None;
    }
    Some(DesignDraftParting {
        form,
        moving_direction: (form == DesignDraftParting::MOVING_LINE)
            .then(|| View::u32_le_at(bytes, prefix::FORM))
            .flatten(),
        mode,
        prefix_scalars,
        boundary_flag,
        fixed_edges,
        pull,
        tool,
        faces,
    })
}

pub(super) fn contains_consecutive_guid_pair(bytes: &[u8]) -> bool {
    (0..bytes.len()).any(|at| {
        relaxed_guid_end(bytes, at)
            .is_some_and(|after_first| relaxed_guid_end(bytes, after_first).is_some())
    })
}
