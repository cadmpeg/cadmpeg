// SPDX-License-Identifier: Apache-2.0
//! Exact thicken and shell scope frames.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::shared_frames::extrude_operation_at;
use super::shared_frames::{exact_fixed_scalar, zero_run_end};
use crate::design::decode::text::fixed_guid_end;
use crate::design::design_feature_family;
use crate::design::DesignFeatureFamily;
use crate::layout::shell_scope_options as shell_options;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::bytes::{empty_prologue_end, local_reference_len, reference_run};
use cadmpeg_f3d_native::records::feature::direct_face;
use cadmpeg_f3d_native::records::feature::direct_face::DesignDirectFaceOperation;
use cadmpeg_f3d_native::records::feature::direct_face::DesignThickenOperation;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::identity::located_references;
use cadmpeg_ir::report::loss::LossNote;

const U32_LEN: usize = 4;
const TABLE_ZERO_RUN: usize = 3;
const TYPED_TABLE_ZERO_RUN: usize = 1;
const SLOT_ZERO_RUN: usize = 4;
const AUXILIARY_ZERO_RUN: usize = 4;

struct ThickenFrame<'a> {
    groups: &'a [u8],
    identities: &'a [u8],
    typed: bool,
    thickness_record_index: u32,
    flags: [u8; 2],
    boolean: Option<cadmpeg_f3d_native::records::feature::direct_face::DesignThickenBoolean>,
    rounded_corners: Option<bool>,
}

pub(super) fn exact_thicken_operation(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    losses: &mut Vec<LossNote>,
) -> Result<Option<DesignThickenOperation>, cadmpeg_core::CodecError> {
    let Some(frame) = thicken_frame(bytes, scope) else {
        return Ok(None);
    };
    let Some(group_record_indices) =
        materialize_thicken_references(ctx, frame.groups, frame.typed)?
    else {
        return Ok(None);
    };
    let Some(identity_record_indices) =
        materialize_thicken_references(ctx, frame.identities, frame.typed)?
    else {
        return Ok(None);
    };
    let scalar = exact_fixed_scalar(bytes, records, frame.thickness_record_index);
    if scalar.is_none() {
        losses.push(crate::loss::F3dLossCode::ThickenThicknessUnresolved.note(format!(
            "Thicken {} retains scalar reference {} as its unresolved signed thickness because its definition is missing, ambiguous or outside the scalar grammar.",
            scope.id, frame.thickness_record_index
        )));
    }
    Ok(Some(DesignThickenOperation {
        signed_thickness: scalar.as_ref().map(|value| value.value),
        thickness_record_index: frame.thickness_record_index,
        thickness_offset: scalar.map(|value| value.value_offset),
        symmetric: frame.flags[0] == 1,
        tangent_chain: frame.flags[1] == 1,
        rounded_corners: frame.rounded_corners,
        group_record_indices,
        identity_record_indices,
        boolean: frame.boolean,
    }))
}

fn thicken_frame<'a>(bytes: &'a [u8], scope: &DesignParameterScope) -> Option<ThickenFrame<'a>> {
    use cadmpeg_f3d_native::records::feature::direct_face::{
        DesignThickenBoolean, DesignThickenBooleanOperation,
    };

    if design_feature_family(&scope.kind()) != Some(DesignFeatureFamily::Thicken) {
        return None;
    }
    let prefix_end = usize::try_from(scope.reference_count_offset()).ok()?;
    let bytes = bytes.get(..prefix_end)?;
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let prologue_end = empty_prologue_end(bytes, start)?;
    let (operation_at, rounded_corners) = if extrude_operation_at(bytes, prologue_end).is_some() {
        (prologue_end, None)
    } else {
        let corner = *bytes.get(prologue_end)?;
        if corner > 1 {
            return None;
        }
        (prologue_end.checked_add(1)?, Some(corner == 1))
    };
    let operation = extrude_operation_at(bytes, operation_at)?;
    let mut cursor = operation_at.checked_add(U32_LEN)?;
    if View::u32_le_at(bytes, cursor)? == 0 {
        return None;
    }
    let typed = cadmpeg_f3d_native::bytes::typed_local_reference_target(
        bytes,
        cursor.checked_add(U32_LEN)?,
    )
    .is_some();
    let width = local_reference_len(typed);
    let mut view = View::over_retained(bytes);
    view.seek(cursor)?;
    let groups = reference_run(&mut view, typed)?;
    cursor = view.position();
    let flags_end = cursor.checked_add(2)?;
    let flags = [*bytes.get(cursor)?, *bytes.get(cursor.checked_add(1)?)?];
    if flags.iter().any(|flag| *flag > 1) {
        return None;
    }
    let thickness_record_index =
        cadmpeg_f3d_native::bytes::local_reference_target(bytes, flags_end, typed)?;
    cursor = flags_end.checked_add(width)?;
    let members = scope.reference_members();
    let scalar_first = members.values().next().copied() == Some(thickness_record_index);
    if !scalar_first && members.values().last().copied() != Some(thickness_record_index) {
        return None;
    }
    let operand_count = members.len().checked_sub(1)?;
    let operands = || {
        members
            .values()
            .skip(usize::from(scalar_first))
            .take(operand_count)
    };
    let mut remaining = operands();
    let first_group = cadmpeg_f3d_native::bytes::local_reference_target(groups, 0, typed)?;
    if first_group == thickness_record_index || remaining.next().copied() != Some(first_group) {
        return None;
    }
    for chunk in groups.chunks_exact(width).skip(1) {
        let group = cadmpeg_f3d_native::bytes::local_reference_target(chunk, 0, typed)?;
        if group == thickness_record_index {
            return None;
        }
        remaining.by_ref().find(|reference| **reference == group)?;
    }
    let runs = [Some(cursor), cursor.checked_add(U32_LEN)]
        .into_iter()
        .flatten()
        .filter(|at| *at == cursor || View::u32_le_at(bytes, cursor) == Some(0))
        .find_map(|at| thicken_reference_runs(bytes, at, typed))?;
    if !runs[1].is_empty() {
        return None;
    }
    let boolean = match operation {
        DesignExtrudeOperation::NewBody if runs[2].is_empty() => None,
        operation if runs[2].len() == width => {
            let target = cadmpeg_f3d_native::bytes::local_reference_target(runs[2], 0, typed)?;
            if target == thickness_record_index || !operands().any(|reference| *reference == target)
            {
                return None;
            }
            Some(DesignThickenBoolean {
                operation: match operation {
                    DesignExtrudeOperation::Join => DesignThickenBooleanOperation::Join,
                    DesignExtrudeOperation::Cut => DesignThickenBooleanOperation::Cut,
                    DesignExtrudeOperation::Intersect => DesignThickenBooleanOperation::Intersect,
                    DesignExtrudeOperation::NewBody => return None,
                },
                operation_offset: cadmpeg_core::decode::u64_from_index(operation_at),
                target_group_record_index: target,
            })
        }
        _ => return None,
    };
    Some(ThickenFrame {
        groups,
        identities: runs[0],
        typed,
        thickness_record_index,
        flags,
        boolean,
        rounded_corners,
    })
}

fn thicken_reference_runs(bytes: &[u8], cursor: usize, typed: bool) -> Option<[&[u8]; 3]> {
    let mut view = View::over_retained(bytes);
    view.seek(cursor)?;
    let mut runs = [&[][..]; 3];
    for run in &mut runs {
        *run = reference_run(&mut view, typed)?;
    }
    let table_at = zero_run_end(
        bytes,
        fixed_guid_end(bytes, view.position())?,
        TABLE_ZERO_RUN,
    )?;
    (table_at == bytes.len()).then_some(runs)
}

fn materialize_thicken_references(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    bytes: &[u8],
    typed: bool,
) -> Result<Option<Vec<u32>>, cadmpeg_core::CodecError> {
    let width = local_reference_len(typed);
    if !bytes.len().is_multiple_of(width) {
        return Ok(None);
    }
    let Some(element_count) = bytes.len().checked_div(width) else {
        return Ok(None);
    };
    let Some(count) = View::over_retained(bytes)
        .counted(cadmpeg_core::decode::u64_from_index(element_count), width)
    else {
        return Ok(None);
    };
    let mut values = ctx.alloc_filled_bounded(count, 0u32, "F3D Thicken references")?;
    for (value, chunk) in values.iter_mut().zip(bytes.chunks_exact(width)) {
        let Some(reference) = cadmpeg_f3d_native::bytes::local_reference_target(chunk, 0, typed)
        else {
            return Ok(None);
        };
        *value = reference;
    }
    Ok(Some(values))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ShellOptions {
    /// The tangent chain, of scope version 2.
    TangentChain,
    /// The tangent chain and the corner type, of scope version 3.
    TangentChainAndCorners,
}

impl ShellOptions {
    const ALL: [Self; 2] = [Self::TangentChain, Self::TangentChainAndCorners];

    fn len(self) -> usize {
        match self {
            Self::TangentChain => shell_options::ROUNDED_CORNERS,
            Self::TangentChainAndCorners => shell_options::LEN,
        }
    }

    fn admits_table_gap(self, gap: usize, typed: bool) -> bool {
        gap == TABLE_ZERO_RUN
            || (typed && gap == TYPED_TABLE_ZERO_RUN && self == Self::TangentChain)
    }
}

fn stored_bool(bytes: &[u8], at: usize) -> Option<bool> {
    match bytes.get(at)? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

struct WallSlotFrame {
    tangent_chain: bool,
    rounded_corners: Option<bool>,
    inside: Option<(u32, usize)>,
    outside: Option<(u32, usize)>,
    group: u32,
    auxiliary: Vec<u32>,
}

fn wall_slot(bytes: &[u8], at: usize, typed: bool) -> Option<(Option<(u32, usize)>, usize)> {
    match bytes.get(at)? {
        0 => Some((None, at.checked_add(1)?)),
        1 => Some((
            Some((
                cadmpeg_f3d_native::bytes::local_reference_target(bytes, at, typed)?,
                at,
            )),
            at.checked_add(local_reference_len(typed))?,
        )),
        _ => None,
    }
}

fn auxiliary_references(bytes: &[u8], count_at: usize, typed: bool) -> Option<(Vec<u32>, usize)> {
    let mut view = View::over_retained(bytes);
    view.seek(count_at)?;
    let references = located_references(&mut view, typed)?
        .into_iter()
        .map(|reference| reference.value)
        .collect();
    Some((
        references,
        zero_run_end(bytes, view.position(), AUXILIARY_ZERO_RUN)?,
    ))
}

fn wall_slot_frame(
    bytes: &[u8],
    scope: &DesignParameterScope,
    options: ShellOptions,
    typed: bool,
) -> Option<WallSlotFrame> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let options_at = empty_prologue_end(bytes, start)?;
    let tangent_chain = stored_bool(bytes, options_at)?;
    let rounded_corners = match options {
        ShellOptions::TangentChain => None,
        ShellOptions::TangentChainAndCorners => Some(stored_bool(
            bytes,
            options_at.checked_add(shell_options::ROUNDED_CORNERS)?,
        )?),
    };
    let (inside, cursor) = wall_slot(bytes, options_at.checked_add(options.len())?, typed)?;
    let (outside, cursor) = wall_slot(bytes, cursor, typed)?;
    let grouped = |count_at: usize| {
        let (auxiliary, end) = auxiliary_references(bytes, count_at, typed)?;
        (View::u32_le_at(bytes, end) == Some(1)).then_some((auxiliary, end))
    };
    let after_zero_run = || grouped(zero_run_end(bytes, cursor, SLOT_ZERO_RUN)?);
    let (auxiliary, group_count_at) = match options {
        ShellOptions::TangentChain => grouped(cursor).or_else(after_zero_run)?,
        ShellOptions::TangentChainAndCorners => after_zero_run()?,
    };
    let group_at = group_count_at.checked_add(U32_LEN)?;
    let group = cadmpeg_f3d_native::bytes::local_reference_target(bytes, group_at, typed)?;
    let guid_end = fixed_guid_end(bytes, group_at.checked_add(local_reference_len(typed))?)?;
    let table_at = usize::try_from(scope.reference_count_offset()).ok()?;
    let gap = table_at.checked_sub(guid_end)?;
    if !options.admits_table_gap(gap, typed) {
        return None;
    }
    zero_run_end(bytes, guid_end, gap)?;
    Some(WallSlotFrame {
        tangent_chain,
        rounded_corners,
        inside,
        outside,
        group,
        auxiliary,
    })
}

pub(super) fn exact_shell_wall_slots(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
) -> Option<DesignDirectFaceOperation> {
    let mut frames = [false, true]
        .into_iter()
        .flat_map(|typed| {
            ShellOptions::ALL
                .into_iter()
                .map(move |options| (options, typed))
        })
        .filter_map(|(options, typed)| wall_slot_frame(bytes, scope, options, typed));
    let (Some(frame), None) = (frames.next(), frames.next()) else {
        return None;
    };
    let table = scope
        .reference_members()
        .values()
        .copied()
        .collect::<Vec<_>>();
    let walls = [frame.inside, frame.outside]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let slots = walls.iter().map(|(record, _)| *record).collect::<Vec<_>>();
    let selected = match slots.as_slice() {
        [wall] => table
            .strip_suffix(&[*wall])
            .or_else(|| table.strip_prefix(&[*wall])),
        walls => table.strip_suffix(walls),
    };
    if selected?.len() < 2 || selected?.first() != Some(&frame.group) {
        return None;
    }
    let wall = |record: u32| {
        let read = exact_fixed_scalar(bytes, records, record).and_then(|scalar| {
            Some((
                cadmpeg_ir::scalar::PositiveReal::new(scalar.value.get())?,
                scalar.value_offset,
            ))
        });
        (read.map(|read| read.0), record, read.map(|read| read.1))
    };
    let (first_record, first_at) = walls.first().copied()?;
    let (thickness, thickness_record_index, thickness_offset) = wall(first_record);
    let outside = match (frame.inside, frame.outside) {
        (Some(_), Some((record, _))) => {
            let (thickness, thickness_record_index, thickness_offset) = wall(record);
            Some(direct_face::DesignShellOutsideWall {
                thickness,
                thickness_record_index,
                thickness_offset,
            })
        }
        _ => None,
    };
    let outward_offset = u64::try_from(first_at).ok()?;
    Some(DesignDirectFaceOperation::Shell(
        direct_face::DesignShellOperation {
            thickness,
            thickness_record_index,
            thickness_offset,
            outward: frame.inside.is_none(),
            outward_offset,
            tangent_chain: frame.tangent_chain,
            rounded_corners: frame.rounded_corners,
            outside,
            group_record_index: Some(frame.group),
            auxiliary_references: frame.auxiliary,
        },
    ))
}
