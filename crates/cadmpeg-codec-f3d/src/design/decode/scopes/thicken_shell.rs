// SPDX-License-Identifier: Apache-2.0
//! Exact thicken and shell scope frames.

use super::shared_frames::exact_fixed_scalar;
use crate::design::decode::text::fixed_guid_end;
use crate::design::design_feature_family;
use crate::design::DesignFeatureFamily;
use crate::layout::shell_shifted_wall_slot_scope_prefix as shell_shifted;
use crate::layout::shell_wall_slot_scope_prefix as shell_slots;
use crate::layout::thicken_scope_prologue as thicken;
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::direct_face;
use crate::records::feature::direct_face::DesignDirectFaceOperation;
use crate::records::feature::direct_face::DesignThickenOperation;
use crate::records::feature::scope::DesignParameterScope;
use cadmpeg_core::decode::View;
use cadmpeg_ir::report::loss::LossNote;

const WALL_SLOT_LEN: usize = 11;
const MARKED_REFERENCE_LEN: usize = 11;
const U32_LEN: usize = 4;
const TABLE_ZERO_RUN: usize = 3;
const TYPED_TABLE_ZERO_RUN: usize = 1;
const SHELL_ZERO_RUN: usize = 4;

struct ThickenFrame<'a> {
    groups: &'a [u8],
    identities: &'a [u8],
    typed: bool,
    thickness_record_index: u32,
    flags: [u8; 2],
    boolean: Option<crate::records::feature::direct_face::DesignThickenBoolean>,
    prologue_flag: Option<(usize, u8)>,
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
    if let Some((at, 1)) = frame.prologue_flag {
        losses.push(crate::loss::F3dLossCode::FeatureThickenFlagsAssumed.note(format!(
            "Thicken scope {} assumes prologue flag byte 01 at byte {at} preserves its decoded result, symmetry, tangent chain and signed thickness (DR-313).",
            scope.id
        )));
    }
    Ok(Some(DesignThickenOperation {
        signed_thickness: scalar.as_ref().map(|value| value.value),
        thickness_record_index: frame.thickness_record_index,
        thickness_offset: scalar.map(|value| value.value_offset),
        symmetric: frame.flags[0] == 1,
        tangent_chain: frame.flags[1] == 1,
        group_record_indices,
        identity_record_indices,
        boolean: frame.boolean,
    }))
}

fn thicken_frame<'a>(bytes: &'a [u8], scope: &DesignParameterScope) -> Option<ThickenFrame<'a>> {
    use crate::records::feature::direct_face::{
        DesignThickenBoolean, DesignThickenBooleanOperation,
    };

    if design_feature_family(&scope.kind()) != Some(DesignFeatureFamily::Thicken) {
        return None;
    }
    let prefix_end = usize::try_from(scope.reference_count_offset()).ok()?;
    let bytes = bytes.get(..prefix_end)?;
    let start = usize::try_from(scope.byte_offset()).ok()?;
    zero_run_end(
        bytes,
        start.checked_add(thicken::ZERO_RUN_9)?,
        thicken::PROLOGUE_MARKER - thicken::ZERO_RUN_9,
    )?;
    let prologue_end = match bytes.get(start.checked_add(thicken::PROLOGUE_MARKER)?)? {
        0 => start.checked_add(thicken::LEN)?,
        1 if View::u32_le_at(bytes, start.checked_add(thicken::LEN)?)? == 0 => {
            start.checked_add(thicken::LEN)?.checked_add(U32_LEN)?
        }
        _ => return None,
    };
    let (operation_at, prologue_flag) = if matches!(View::u32_le_at(bytes, prologue_end)?, 1..=4) {
        (prologue_end, None)
    } else {
        let flag = *bytes.get(prologue_end)?;
        if flag > 1 {
            return None;
        }
        (prologue_end.checked_add(1)?, Some((prologue_end, flag)))
    };
    let operation = View::u32_le_at(bytes, operation_at)?;
    if !matches!(operation, 1..=4) {
        return None;
    }
    let mut cursor = operation_at.checked_add(U32_LEN)?;
    if View::u32_le_at(bytes, cursor)? == 0 {
        return None;
    }
    let typed =
        crate::bytes::typed_local_reference_target(bytes, cursor.checked_add(U32_LEN)?).is_some();
    let width = thicken_reference_width(typed);
    let groups = counted_thicken_references(bytes, &mut cursor, typed)?;
    let flags_end = cursor.checked_add(2)?;
    let flags = [*bytes.get(cursor)?, *bytes.get(cursor.checked_add(1)?)?];
    if flags.iter().any(|flag| *flag > 1) {
        return None;
    }
    let thickness_record_index = crate::bytes::local_reference_target(bytes, flags_end, typed)?;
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
    let first_group = crate::bytes::local_reference_target(groups, 0, typed)?;
    if first_group == thickness_record_index || remaining.next().copied() != Some(first_group) {
        return None;
    }
    for chunk in groups.chunks_exact(width).skip(1) {
        let group = crate::bytes::local_reference_target(chunk, 0, typed)?;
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
        4 if runs[2].is_empty() => None,
        1..=3 if runs[2].len() == width => {
            let target = crate::bytes::local_reference_target(runs[2], 0, typed)?;
            if target == thickness_record_index || !operands().any(|reference| *reference == target)
            {
                return None;
            }
            Some(DesignThickenBoolean {
                operation: match operation {
                    1 => DesignThickenBooleanOperation::Join,
                    2 => DesignThickenBooleanOperation::Cut,
                    _ => DesignThickenBooleanOperation::Intersect,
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
        prologue_flag,
    })
}

fn thicken_reference_width(typed: bool) -> usize {
    if typed {
        crate::bytes::TYPED_LOCAL_REFERENCE_LEN
    } else {
        MARKED_REFERENCE_LEN
    }
}

fn counted_thicken_references<'a>(
    bytes: &'a [u8],
    cursor: &mut usize,
    typed: bool,
) -> Option<&'a [u8]> {
    let mut view = View::over_retained(bytes.get(*cursor..)?);
    let count = view.u32_le()?;
    let width = thicken_reference_width(typed);
    let count = view.counted(u64::from(count), width)?.get();
    let window = view.take(count.checked_mul(width)?)?;
    if window
        .chunks_exact(width)
        .any(|chunk| crate::bytes::local_reference_target(chunk, 0, typed).is_none())
    {
        return None;
    }
    *cursor = cursor.checked_add(view.position())?;
    Some(window)
}

fn thicken_reference_runs(bytes: &[u8], mut cursor: usize, typed: bool) -> Option<[&[u8]; 3]> {
    let mut runs = [&[][..]; 3];
    for run in &mut runs {
        *run = counted_thicken_references(bytes, &mut cursor, typed)?;
    }
    let table_at = zero_run_end(bytes, fixed_guid_end(bytes, cursor)?, TABLE_ZERO_RUN)?;
    (table_at == bytes.len()).then_some(runs)
}

fn materialize_thicken_references(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    bytes: &[u8],
    typed: bool,
) -> Result<Option<Vec<u32>>, cadmpeg_core::CodecError> {
    let width = thicken_reference_width(typed);
    if !bytes.len().is_multiple_of(width) {
        return Ok(None);
    }
    let Some(count) = View::over_retained(bytes).counted(
        cadmpeg_core::decode::u64_from_index(bytes.len() / width),
        width,
    ) else {
        return Ok(None);
    };
    let mut values = ctx.alloc_filled_bounded(count, 0u32, "F3D Thicken references")?;
    for (value, chunk) in values.iter_mut().zip(bytes.chunks_exact(width)) {
        let Some(reference) = crate::bytes::local_reference_target(chunk, 0, typed) else {
            return Ok(None);
        };
        *value = reference;
    }
    Ok(Some(values))
}

/// Prefix of a `Shell` scope that stores its walls in optional slots.
#[derive(Clone, Copy)]
struct WallSlotPrefix {
    /// The head byte is `1`, and the fields lie four bytes later.
    shifted: bool,
    /// The corner Boolean follows the tangent-chain Boolean.
    cornered: bool,
}

/// Fields of a prefix before its wall slots.
struct WallSlotFlags {
    /// The Boolean after the head byte of a shifted prefix.
    head_flag: Option<bool>,
    /// Offset of the Boolean from the primary header.
    chain_offset: usize,
    chain: bool,
    rounded_corners: Option<bool>,
}

impl WallSlotPrefix {
    const ALL: [Self; 4] = [
        Self {
            shifted: false,
            cornered: true,
        },
        Self {
            shifted: false,
            cornered: false,
        },
        Self {
            shifted: true,
            cornered: true,
        },
        Self {
            shifted: true,
            cornered: false,
        },
    ];

    /// The fields of the prefix and the end of the prefix.
    fn read(self, bytes: &[u8], start: usize) -> Option<(WallSlotFlags, usize)> {
        let at = |offset: usize| start.checked_add(offset);
        let zero = |from: usize, to: usize| zero_run_end(bytes, at(from)?, to.checked_sub(from)?);
        let flag = |offset: usize| match bytes.get(at(offset)?)? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        };
        let mut head_flag = None;
        let (chain_offset, corners_offset) = if self.shifted {
            zero(shell_shifted::ZERO_RUN_9, shell_shifted::HEAD)?;
            if *bytes.get(at(shell_shifted::HEAD)?)? != shell_shifted::HEAD_VALUE {
                return None;
            }
            head_flag = Some(flag(shell_shifted::HEAD_FLAG)?);
            zero(shell_shifted::ZERO_RUN_3, shell_shifted::OPTION_FLAG)?;
            (
                shell_shifted::OPTION_FLAG,
                shell_shifted::SECOND_OPTION_FLAG,
            )
        } else {
            zero(shell_slots::ZERO_RUN_10, shell_slots::TANGENT_CHAIN)?;
            (shell_slots::TANGENT_CHAIN, shell_slots::ROUNDED_CORNERS)
        };
        let rounded_corners = if self.cornered {
            Some(flag(corners_offset)?)
        } else {
            None
        };
        let slots = at(corners_offset)?.checked_add(usize::from(self.cornered))?;
        Some((
            WallSlotFlags {
                head_flag,
                chain_offset,
                chain: flag(chain_offset)?,
                rounded_corners,
            },
            slots,
        ))
    }

    /// Admitted zero runs between the slots and the auxiliary-reference count.
    fn gaps(self) -> &'static [usize] {
        if self.cornered {
            &[SHELL_ZERO_RUN]
        } else {
            &[0, SHELL_ZERO_RUN]
        }
    }
}

struct WallSlotFrame {
    flags: WallSlotFlags,
    inside: Option<(u32, usize)>,
    outside: Option<(u32, usize)>,
    group: u32,
    auxiliary: Vec<u32>,
}

fn reference_len(typed: bool) -> usize {
    if typed {
        crate::bytes::TYPED_LOCAL_REFERENCE_LEN
    } else {
        WALL_SLOT_LEN
    }
}

fn wall_slot(bytes: &[u8], at: usize, typed: bool) -> Option<(Option<(u32, usize)>, usize)> {
    match bytes.get(at)? {
        0 => Some((None, at.checked_add(1)?)),
        1 => Some((
            Some((crate::bytes::local_reference_target(bytes, at, typed)?, at)),
            at.checked_add(reference_len(typed))?,
        )),
        _ => None,
    }
}

fn zero_run_end(bytes: &[u8], at: usize, len: usize) -> Option<usize> {
    let end = at.checked_add(len)?;
    bytes
        .get(at..end)?
        .iter()
        .all(|byte| *byte == 0)
        .then_some(end)
}

/// The counted auxiliary references at `at` and the end of the zero run that
/// closes them.
fn auxiliary_references(bytes: &[u8], at: usize, typed: bool) -> Option<(Vec<u32>, usize)> {
    let count = usize::try_from(View::u32_le_at(bytes, at)?).ok()?;
    let first = at.checked_add(U32_LEN)?;
    let end = first.checked_add(count.checked_mul(reference_len(typed))?)?;
    let references = bytes
        .get(first..end)?
        .chunks_exact(reference_len(typed))
        .map(|entry| crate::bytes::local_reference_target(entry, 0, typed))
        .collect::<Option<Vec<_>>>()?;
    Some((references, zero_run_end(bytes, end, SHELL_ZERO_RUN)?))
}

/// The one group that `at` counts, when its GUID and a zero run end at the
/// reference table.
fn wall_slot_group(bytes: &[u8], at: usize, table_at: usize, typed: bool) -> Option<u32> {
    if View::u32_le_at(bytes, at)? != 1 {
        return None;
    }
    let group_at = at.checked_add(U32_LEN)?;
    let group = crate::bytes::local_reference_target(bytes, group_at, typed)?;
    let guid_end = fixed_guid_end(bytes, group_at.checked_add(reference_len(typed))?)?;
    let run = table_at.checked_sub(guid_end)?;
    if run != TABLE_ZERO_RUN && !(typed && run == TYPED_TABLE_ZERO_RUN) {
        return None;
    }
    zero_run_end(bytes, guid_end, run)?;
    Some(group)
}

fn wall_slot_frame(
    bytes: &[u8],
    scope: &DesignParameterScope,
    prefix: WallSlotPrefix,
    typed: bool,
) -> Option<WallSlotFrame> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let table_at = usize::try_from(scope.reference_count_offset()).ok()?;
    let bytes = bytes.get(..table_at)?;
    let (flags, cursor) = prefix.read(bytes, start)?;
    let (inside, cursor) = wall_slot(bytes, cursor, typed)?;
    let (outside, cursor) = wall_slot(bytes, cursor, typed)?;
    let (auxiliary, group) = prefix.gaps().iter().find_map(|&gap| {
        let count_at = zero_run_end(bytes, cursor, gap)?;
        let (auxiliary, group_count_at) = auxiliary_references(bytes, count_at, typed)?;
        let group = wall_slot_group(bytes, group_count_at, table_at, typed)?;
        Some((auxiliary, group))
    })?;
    Some(WallSlotFrame {
        flags,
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
    losses: &mut Vec<LossNote>,
) -> Option<DesignDirectFaceOperation> {
    let mut frames = [false, true]
        .into_iter()
        .flat_map(|typed| {
            WallSlotPrefix::ALL
                .into_iter()
                .map(move |prefix| (prefix, typed))
        })
        .filter_map(|(prefix, typed)| wall_slot_frame(bytes, scope, prefix, typed));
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
    let fits = !walls.is_empty()
        && (frame.flags.rounded_corners.is_some() || walls.len() == 1)
        && table.len() >= walls.len() + 2;
    let in_order = frame.flags.rounded_corners.is_some() && frame.flags.head_flag.is_none();
    let listed = if in_order {
        table.first() == Some(&frame.group)
            && walls
                .iter()
                .rev()
                .map(|(record, _)| record)
                .eq(table.iter().rev().take(walls.len()))
    } else {
        table.contains(&frame.group)
            && walls
                .iter()
                .all(|(record, _)| *record != frame.group && table.contains(record))
            && frame.inside.map(|(record, _)| record) != frame.outside.map(|(record, _)| record)
    };
    if !fits || !listed {
        return None;
    }
    let wall = |record: u32| {
        let scalar = exact_fixed_scalar(bytes, records, record)?;
        Some((
            cadmpeg_ir::scalar::PositiveReal::new(scalar.value.get())?,
            record,
            scalar.value_offset,
        ))
    };
    let (first_record, first_at) = walls.first().copied()?;
    let (thickness, thickness_record_index, thickness_offset) = wall(first_record)?;
    let both = match (frame.inside, frame.outside) {
        (Some(_), Some((record, _))) => {
            let (thickness, thickness_record_index, thickness_offset) = wall(record)?;
            Some(direct_face::DesignShellOutsideWall {
                thickness,
                thickness_record_index,
                thickness_offset,
            })
        }
        _ => None,
    };
    let outward_offset = u64::try_from(first_at).ok()?;
    let WallSlotFlags {
        head_flag,
        chain_offset,
        chain,
        rounded_corners,
    } = frame.flags;
    let stored_at = |offset: usize| scope.byte_offset().checked_add(u64::try_from(offset).ok()?);
    let head = match head_flag {
        None => None,
        Some(value) => Some(direct_face::DesignShellPrefixFlag {
            value,
            offset: stored_at(shell_shifted::HEAD_FLAG)?,
        }),
    };
    let head_note = head.as_ref().map_or_else(String::new, |flag| {
        format!(
            " The prefix also stores Boolean {} at primary-header offset {} (DR-625).",
            u8::from(flag.value),
            shell_shifted::HEAD_FLAG
        )
    });
    let (wall_slots, prefix_flag) = if let Some(rounded_corners) = rounded_corners {
        if head.is_some() {
            losses.push(crate::loss::F3dLossCode::FeatureShellPrefixFlagAssumed.note(format!(
                "Shell scope {} stores byte {} at primary-header offset {chain_offset} and byte {} at offset {} of its shifted cornered prefix; their positions select the tangent chain and the corner type (DR-625).{head_note}",
                scope.id,
                u8::from(chain),
                u8::from(rounded_corners),
                shell_shifted::SECOND_OPTION_FLAG,
            )));
            if rounded_corners {
                losses.push(crate::loss::F3dLossCode::FeatureShellSlotOrderAssumed.note(format!(
                    "Shell scope {} stores byte 1 at primary-header offset {} of its shifted cornered prefix; its wall slots are read inside first (DR-625).",
                    scope.id,
                    shell_shifted::SECOND_OPTION_FLAG,
                )));
            }
        }
        let slots = direct_face::DesignShellWallSlots {
            tangent_chain: chain,
            rounded_corners,
            outside: both,
        };
        (Some(slots), head)
    } else {
        let offset = stored_at(chain_offset)?;
        losses.push(crate::loss::F3dLossCode::FeatureShellPrefixFlagAssumed.note(format!(
            "Shell scope {} stores Boolean {} at byte {offset} (primary-header offset {chain_offset} of its compact prefix); the Shell option this Boolean selects is unresolved (DR-315), and the present wall slot sets the wall direction.{head_note}",
            scope.id,
            u8::from(chain),
        )));
        let flag = direct_face::DesignShellPrefixFlag {
            value: chain,
            offset,
        };
        (None, Some(head.unwrap_or(flag)))
    };
    Some(DesignDirectFaceOperation::Shell(
        direct_face::DesignShellOperation {
            thickness,
            thickness_record_index,
            thickness_offset,
            outward: frame.inside.is_none(),
            outward_offset,
            wall_slots,
            prefix_flag,
            auxiliary_references: frame.auxiliary,
        },
    ))
}
