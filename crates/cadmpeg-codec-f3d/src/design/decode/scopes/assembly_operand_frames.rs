// SPDX-License-Identifier: Apache-2.0
//! Exact assembly operand frames, including as-built frames.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::layout::assembly_compact_wide_limit_owner_run as limit_run;
use crate::layout::assembly_compact_wide_scope as compact_wide;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::bytes::{empty_prologue_end, zeros_in};
use cadmpeg_f3d_native::records::identity::located_references_at;

use super::legacy_operand_paths::exact_legacy_class_388_scope;
use super::shared_frames::marked_record_reference;
use super::shared_frames::rigid_transform_at;
use crate::design::assembly::{AssemblyOperandFrameVariant, AssemblyScopeGeneration};
use crate::layout::assembly_class_388_266_scope_968 as class_388_assemble;
use crate::layout::assembly_operand_path_locator as path_locator;
use crate::layout::assembly_wide_operand_path_locator as wide_locator;
use crate::layout::assembly_wide_scope as wide_scope;
use cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyOperandFrame;
use cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyOperandPath;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;

pub(super) fn exact_assembly_operand_frames(
    bytes: &[u8],
    scope: &DesignParameterScope,
    generation: AssemblyScopeGeneration,
) -> Option<[DesignAssemblyOperandFrame; 2]> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let frame_variant = generation.operand_frame_variant()?;
    let frame_offsets = frame_variant.frame_offsets();
    let prologue_end = match frame_variant {
        AssemblyOperandFrameVariant::Compact | AssemblyOperandFrameVariant::CompactWide => {
            compact_wide::OPERAND_FLAG
        }
        AssemblyOperandFrameVariant::Standard
        | AssemblyOperandFrameVariant::VariableReference
        | AssemblyOperandFrameVariant::LegacyClass383
        | AssemblyOperandFrameVariant::Axial
        | AssemblyOperandFrameVariant::LegacyClass388
        | AssemblyOperandFrameVariant::Wide => wide_scope::FRAME_SENSE,
    };
    if usize::try_from(scope.paired_byte_offset()).ok()?
        != start.checked_add(usize::try_from(scope.frame_length()).ok()?)?
        || empty_prologue_end(bytes, start)? != start.checked_add(prologue_end)?
    {
        return None;
    }
    match frame_variant {
        AssemblyOperandFrameVariant::LegacyClass388 => {
            exact_legacy_class_388_scope(bytes, scope)?;
            if bytes.get(start.checked_add(prologue_end)?) != Some(&1)
                || bytes.get(
                    start.checked_add(26)?
                        ..start.checked_add(class_388_assemble::FIRST_OPERAND_REFERENCE)?,
                )? != [0; 2]
                || bytes.get(start.checked_add(39)?) != Some(&0)
                || bytes.get(
                    start.checked_add(168)?.checked_add(11)?
                        ..start.checked_add(class_388_assemble::SECOND_OPERAND_TRANSFORM)?,
                )? != [0; 1]
            {
                return None;
            }
        }
        AssemblyOperandFrameVariant::Standard
        | AssemblyOperandFrameVariant::VariableReference
        | AssemblyOperandFrameVariant::LegacyClass383 => {
            if !matches!(bytes.get(start.checked_add(prologue_end)?), Some(0 | 1))
                || bytes.get(start.checked_add(26)?..start.checked_add(28)?)? != [0; 2]
                || bytes.get(start.checked_add(33)?..start.checked_add(40)?)? != [0; 7]
                || bytes.get(start.checked_add(173)?..start.checked_add(180)?)? != [0; 7]
                || frame_variant != AssemblyOperandFrameVariant::VariableReference
                    && bytes.get(start.checked_add(308)?..start.checked_add(312)?)? != [0; 4]
            {
                return None;
            }
        }
        AssemblyOperandFrameVariant::CompactWide => {
            if !matches!(
                bytes.get(start.checked_add(compact_wide::OPERAND_FLAG)?),
                Some(0 | 1)
            ) || bytes.get(
                start.checked_add(compact_wide::ZERO_RUN_22)?
                    ..start.checked_add(compact_wide::FIRST_OPERAND_REFERENCE)?,
            )? != [0; compact_wide::FIRST_OPERAND_REFERENCE - compact_wide::ZERO_RUN_22]
                || bytes.get(start.checked_add(43)?..start.checked_add(50)?)? != [0; 7]
                || bytes.get(start.checked_add(265)?..start.checked_add(272)?)? != [0; 7]
            {
                return None;
            }
            // The limit-owner run: the 850-byte scope names its two limit owners,
            // owner-local ordinals 4 and 5, and the other forms store count 0.
            let limit_owners = generation.limit_owner_count();
            let run = start.checked_add(526)?;
            let (stored, _) = located_references_at(
                bytes,
                run.checked_add(limit_run::LIMIT_OWNER_COUNT)?,
                false,
            )?;
            if stored.len() != limit_owners
                || !scope
                    .reference_members()
                    .values()
                    .skip(4)
                    .take(limit_owners)
                    .eq(stored.iter().map(|owner| &owner.value))
            {
                return None;
            }
        }
        AssemblyOperandFrameVariant::Wide => {
            if !matches!(
                bytes.get(start.checked_add(wide_scope::FRAME_SENSE)?),
                Some(0 | 1)
            ) || !zeros_in(
                bytes,
                start.checked_add(wide_scope::ZERO_RUN_26)?..start.checked_add(frame_offsets[0])?,
            ) || bytes.get(start.checked_add(48)?..start.checked_add(55)?)? != [0; 7]
                || bytes.get(start.checked_add(270)?..start.checked_add(277)?)? != [0; 7]
            {
                return None;
            }
        }
        AssemblyOperandFrameVariant::Compact => {
            let compact_flags =
                bytes.get(start.checked_add(prologue_end)?..start.checked_add(24)?)?;
            if (compact_flags != [0; 3] && compact_flags != [1, 0, 0])
                || bytes.get(start.checked_add(29)?..start.checked_add(36)?)? != [0; 7]
                || bytes.get(start.checked_add(169)?..start.checked_add(176)?)? != [0; 7]
                || bytes.get(start.checked_add(304)?..start.checked_add(308)?)? != [0; 4]
            {
                return None;
            }
        }
        AssemblyOperandFrameVariant::Axial => {
            if !matches!(bytes.get(start.checked_add(prologue_end)?), Some(0 | 1))
                || bytes.get(start.checked_add(26)?..start.checked_add(28)?)? != [0; 2]
                || bytes.get(start.checked_add(33)?..start.checked_add(39)?)? != [0; 6]
                || bytes.get(start.checked_add(172)?..start.checked_add(178)?)? != [0; 6]
                || bytes.get(start.checked_add(306)?..start.checked_add(310)?)? != [0; 4]
            {
                return None;
            }
        }
    }
    let frame = |reference_at: usize, transform_at: usize| {
        let reference_record_index = marked_record_reference(bytes, reference_at)?;
        let transform = rigid_transform_at(bytes, transform_at)?;
        Some(DesignAssemblyOperandFrame {
            reference_record_index,
            reference_offset: u64_from_index(reference_at.checked_add(1)?),
            transform,
            transform_offset: u64_from_index(transform_at),
        })
    };
    let first = frame(
        start.checked_add(frame_offsets[0])?,
        start.checked_add(frame_offsets[1])?,
    )?;
    let second = frame(
        start.checked_add(frame_offsets[2])?,
        start.checked_add(frame_offsets[3])?,
    )?;
    (first.reference_record_index != second.reference_record_index).then_some([first, second])
}

pub(super) fn exact_as_built_operand_frames(
    bytes: &[u8],
    paths: &[DesignAssemblyOperandPath; 2],
    scope: &DesignParameterScope,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Option<[DesignAssemblyOperandFrame; 2]> {
    let frames = paths
        .each_ref()
        .map(|path| exact_as_built_operand_frame(bytes, path, scope, stream_types));
    let [Some(first), Some(second)] = frames else {
        return None;
    };
    (first.reference_record_index != second.reference_record_index).then_some([first, second])
}

pub(super) fn exact_as_built_operand_frame(
    bytes: &[u8],
    path: &DesignAssemblyOperandPath,
    scope: &DesignParameterScope,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Option<DesignAssemblyOperandFrame> {
    let locator_at = usize::try_from(path.link().locator_byte_offset).ok()?;
    let length = usize::try_from(
        path.byte_offset()
            .checked_sub(path.link().locator_byte_offset)?,
    )
    .ok()?;
    let wide = crate::design::assembly::wide_as_built_scope(scope);
    let registered = stream_types.get(u64::from(path.link().locator_record_index));
    let group_layout = if crate::design::assembly::compact_placement_as_built_scope(scope) {
        Some(
            crate::design::assembly::RigidGroupLocatorLayout::admit_compact_as_built(
                registered, length,
            )?,
        )
    } else if crate::design::assembly::wide_as_built_scope(scope) {
        Some(crate::design::assembly::RigidGroupLocatorLayout::admit_assemble(registered, length)?)
    } else if crate::design::assembly::rigid_as_built_scope(scope) {
        Some(crate::design::assembly::RigidGroupLocatorLayout::admit(
            registered, length,
        )?)
    } else {
        None
    };
    let (reference_at, transform_at, transform, reference_record_index) =
        if let Some(layout) = group_layout {
            if bytes.get(locator_at.checked_add(layout.identity_flag)?)?
                != &u8::from(layout.transform.is_none())
            {
                return None;
            }
            let (reference_at, reference_record_index) = if layout.null_construction {
                (
                    locator_at
                        .checked_add(crate::layout::indexed_design_record_header::RECORD_INDEX)?,
                    path.link().locator_record_index,
                )
            } else {
                let at = locator_at.checked_add(layout.construction_reference)?;
                (
                    at.checked_add(1)?,
                    cadmpeg_f3d_native::bytes::local_reference_target(bytes, at, layout.typed)?,
                )
            };
            let (transform_at, transform) = match layout.transform {
                Some(transform) => {
                    let at = locator_at.checked_add(transform)?;
                    (at, rigid_transform_at(bytes, at)?)
                }
                None => (
                    locator_at.checked_add(layout.identity_flag)?,
                    cadmpeg_ir::transform::Transform::identity()
                        .rows()
                        .try_into()
                        .ok()?,
                ),
            };
            (
                reference_at,
                transform_at,
                transform,
                reference_record_index,
            )
        } else if wide {
            if !matches!(length, 97 | 225) {
                return None;
            }
            let (reference, flag, matrix) = (
                wide_locator::NONZERO_RECORD_REFERENCE,
                wide_locator::IDENTITY_FLAG,
                wide_locator::TRANSFORM,
            );
            let reference_at = locator_at.checked_add(reference)?;
            let flag_at = locator_at.checked_add(flag)?;
            let transform_at = locator_at.checked_add(matrix)?;
            let (transform_at, transform) = match bytes.get(flag_at)? {
                0 => (transform_at, rigid_transform_at(bytes, transform_at)?),
                1 => (
                    flag_at,
                    cadmpeg_ir::transform::Transform::identity()
                        .rows()
                        .try_into()
                        .ok()?,
                ),
                _ => return None,
            };
            (
                reference_at.checked_add(1)?,
                transform_at,
                transform,
                cadmpeg_f3d_native::bytes::local_reference_target(bytes, reference_at, false)?,
            )
        } else {
            let reference_at = locator_at.checked_add(path_locator::NONZERO_RECORD_REFERENCE)?;
            let transform_at = locator_at.checked_add(path_locator::TRANSFORM)?;
            (
                reference_at.checked_add(1)?,
                transform_at,
                rigid_transform_at(bytes, transform_at)?,
                marked_record_reference(bytes, reference_at)?,
            )
        };
    Some(DesignAssemblyOperandFrame {
        reference_record_index,
        reference_offset: u64::try_from(reference_at).ok()?,
        transform,
        transform_offset: u64::try_from(transform_at).ok()?,
    })
}
