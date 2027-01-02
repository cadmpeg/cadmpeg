// SPDX-License-Identifier: Apache-2.0
//! Exact work-plane, work-axis and joint-origin frames.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::u64_from_index;

use super::shared_frames::{marked_record_reference, rigid_transform_at};
use crate::layout::joint_origin_legacy_class_337_266_frame as joint_origin_class_337_266;
use crate::layout::work_plane_direct_352_matrix_frame as work_plane_direct_352;
use crate::layout::work_plane_direct_363_matrix_frame as work_plane_direct_363;
use crate::layout::work_plane_direct_374_matrix_frame as work_plane_direct_374;
use crate::layout::work_plane_legacy_321_opaque_matrix_frame as work_plane_321_opaque;
use crate::layout::work_plane_legacy_325_matrix_frame as work_plane_325;
use crate::layout::work_plane_legacy_337_matrix_frame as work_plane_337;
use crate::layout::work_plane_legacy_class_256_matrix_frame as work_plane_class_256;
use crate::layout::work_plane_legacy_class_290_matrix_frame as work_plane_class_290;
use crate::layout::work_plane_legacy_class_322_332_matrix_frame as work_plane_class_322_332;
use crate::layout::work_plane_legacy_class_337_325_matrix_frame as work_plane_class_337_325;
use crate::layout::work_plane_legacy_class_400_matrix_frame as work_plane_legacy;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::records::feature::scope;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::work_geometry::joint_origin::{
    DesignJointOriginCarrierEvidence, DirectJointOriginCarrier,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ScopePlacementFrame {
    pub(super) transform: cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix,
    pub(super) transform_offset: u64,
    pub(super) reference: Option<(u32, u64)>,
}

pub(super) fn exact_work_plane_frame(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
) -> Option<(ScopePlacementFrame, [u8; 2])> {
    let mut candidate = None;
    for record_index in scope.reference_members().values() {
        for (start, paired) in records.frames(*record_index) {
            let slice = |base: usize, from: usize, to: usize| {
                bytes.get(base.checked_add(from)?..base.checked_add(to)?)
            };
            let at = |offset: usize| start.checked_add(offset);
            let frame_length = paired.checked_sub(start)?;
            let (matrix_at, reference, inferred_axes) = match frame_length {
                work_plane_legacy::LEN
                    if slice(start, 4, 7) == Some(b"400")
                        && slice(paired, 4, 7) == Some(b"262")
                        && slice(start, 11, work_plane_legacy::MATRIX)
                            == Some(&[0u8; work_plane_legacy::MATRIX - 11][..]) =>
                {
                    (at(work_plane_legacy::MATRIX)?, None, [0, 0])
                }
                work_plane_class_290::LEN
                    if slice(start, 4, 7) == Some(b"290")
                        && slice(paired, 4, 7) == Some(b"262")
                        && slice(start, 11, work_plane_class_290::PREFIX_MARKER)
                            == Some(&[0u8; work_plane_class_290::PREFIX_MARKER - 11][..])
                        && slice(
                            start,
                            work_plane_class_290::PREFIX_MARKER,
                            work_plane_class_290::MATRIX,
                        ) == Some(&[1, 1, 0, 0][..]) =>
                {
                    (at(work_plane_class_290::MATRIX)?, None, [1, 1])
                }
                work_plane_325::LEN
                    if matches!(
                        (slice(start, 4, 7), slice(paired, 4, 7)),
                        (Some(b"320"), Some(b"258"))
                            | (Some(b"380"), Some(b"262"))
                            | (Some(b"308" | b"431"), Some(b"257"))
                            | (Some(b"364"), Some(b"263"))
                    ) && slice(start, 11, work_plane_325::MATRIX)
                        == Some(&[0u8; work_plane_325::MATRIX - 11][..]) =>
                {
                    (at(work_plane_325::MATRIX)?, None, [0, 0])
                }
                work_plane_class_256::LEN
                    if slice(start, 4, 7) == Some(b"256")
                        && slice(paired, 4, 7) == Some(b"262")
                        && slice(start, 11, work_plane_class_256::OPAQUE_U16)
                            == Some(&[0u8; work_plane_class_256::OPAQUE_U16 - 11][..])
                        && slice(
                            start,
                            work_plane_class_256::ZERO_PAIR,
                            work_plane_class_256::MATRIX,
                        ) == Some(
                            &[0u8; work_plane_class_256::MATRIX - work_plane_class_256::ZERO_PAIR]
                                [..],
                        ) =>
                {
                    (
                        at(work_plane_class_256::MATRIX)?,
                        None,
                        View::u16_le_at(bytes, at(work_plane_class_256::OPAQUE_U16)?)?
                            .to_le_bytes(),
                    )
                }
                work_plane_class_337_325::LEN
                    if slice(start, 4, 7) == Some(b"337")
                        && slice(paired, 4, 7) == Some(b"266")
                        && slice(start, 11, work_plane_class_337_325::OPAQUE_U16)
                            == Some(&[0u8; work_plane_class_337_325::OPAQUE_U16 - 11][..])
                        && slice(
                            start,
                            work_plane_class_337_325::ZERO_PAIR,
                            work_plane_class_337_325::MATRIX,
                        ) == Some(
                            &[0u8; work_plane_class_337_325::MATRIX
                                - work_plane_class_337_325::ZERO_PAIR][..],
                        ) =>
                {
                    (
                        at(work_plane_class_337_325::MATRIX)?,
                        None,
                        View::u16_le_at(bytes, at(work_plane_class_337_325::OPAQUE_U16)?)?
                            .to_le_bytes(),
                    )
                }
                work_plane_class_322_332::LEN
                    if slice(start, 4, 7) == Some(b"322")
                        && slice(paired, 4, 7) == Some(b"261")
                        && slice(start, 11, work_plane_class_322_332::MATRIX)
                            == Some(&[0u8; work_plane_class_322_332::MATRIX - 11][..]) =>
                {
                    (at(work_plane_class_322_332::MATRIX)?, None, [0, 0])
                }
                321 if slice(start, 11, 49) == Some(&[0u8; 38][..]) => {
                    (at(49_usize)?, None, [0, 0])
                }
                work_plane_321_opaque::LEN
                    if matches!(
                        (slice(start, 4, 7), slice(paired, 4, 7)),
                        (Some(b"341"), Some(b"261")) | (Some(b"346"), Some(b"262"))
                    ) && slice(start, 11, work_plane_321_opaque::OPAQUE_U16)
                        == Some(&[0u8; work_plane_321_opaque::OPAQUE_U16 - 11][..])
                        && slice(
                            start,
                            work_plane_321_opaque::ZERO_PAIR,
                            work_plane_321_opaque::MATRIX,
                        ) == Some(
                            &[0u8; work_plane_321_opaque::MATRIX
                                - work_plane_321_opaque::ZERO_PAIR][..],
                        ) =>
                {
                    (
                        at(work_plane_321_opaque::MATRIX)?,
                        None,
                        View::u16_le_at(bytes, at(work_plane_321_opaque::OPAQUE_U16)?)?
                            .to_le_bytes(),
                    )
                }
                321 if slice(start, 4, 7) == Some(b"364")
                    && slice(paired, 4, 7) == Some(b"264")
                    && slice(start, 11, 46) == Some(&[0u8; 35][..])
                    && slice(start, 46, 49) == Some(&[1, 0, 0][..]) =>
                {
                    (at(49_usize)?, None, [0, 1])
                }
                321 if slice(start, 4, 7) == Some(b"364")
                    && slice(paired, 4, 7) == Some(b"264")
                    && slice(start, 11, 45) == Some(&[0u8; 34][..])
                    && slice(start, 45, 49) == Some(&[0xcc, 0xcd, 0, 0][..]) =>
                {
                    (at(49_usize)?, None, [0xcc, 0xcd])
                }
                326 if matches!(
                    (slice(start, 4, 7), slice(paired, 4, 7)),
                    (Some(b"279"), Some(b"266"))
                        | (Some(b"409"), Some(b"258"))
                        | (Some(b"450"), Some(b"259"))
                ) && slice(start, 11, 50) == Some(&[0u8; 39][..]) =>
                {
                    (at(50_usize)?, None, [0, 0])
                }
                work_plane_337::LEN
                    if matches!(
                        (slice(start, 4, 7), slice(paired, 4, 7)),
                        (Some(b"350" | b"409"), Some(b"258"))
                    ) && slice(start, 11, work_plane_337::MATRIX)
                        == Some(&[0u8; work_plane_337::MATRIX - 11][..]) =>
                {
                    (at(work_plane_337::MATRIX)?, None, [0, 0])
                }
                work_plane_direct_352::LEN
                | work_plane_direct_363::LEN
                | work_plane_direct_374::LEN
                    if bytes.get(start.checked_add(work_plane_direct_352::MARKER)?)
                        == Some(&work_plane_direct_352::MARKER_VALUE)
                        && slice(
                            start,
                            work_plane_direct_352::ZERO_RUN,
                            work_plane_direct_352::OPAQUE_U16,
                        ) == Some(
                            &[0u8; work_plane_direct_352::OPAQUE_U16
                                - work_plane_direct_352::ZERO_RUN][..],
                        )
                        && slice(
                            start,
                            work_plane_direct_352::ZERO_PAIR,
                            work_plane_direct_352::MATRIX,
                        ) == Some(
                            &[0u8; work_plane_direct_352::MATRIX
                                - work_plane_direct_352::ZERO_PAIR][..],
                        ) =>
                {
                    (
                        at(work_plane_direct_352::MATRIX)?,
                        None,
                        View::u16_le_at(bytes, at(work_plane_direct_352::OPAQUE_U16)?)?
                            .to_le_bytes(),
                    )
                }
                362 | 373
                    if slice(start, 55, 58) == Some(&[1, 0, 1][..])
                        && slice(start, 62, 76) == Some(&[0u8; 14][..]) =>
                {
                    let ref_at = at(58_usize)?;
                    (
                        at(76_usize)?,
                        Some((View::u32_le_at(bytes, ref_at)?, u64_from_index(ref_at))),
                        [0, 0],
                    )
                }
                _ => continue,
            };
            let Some(transform) = rigid_transform_at(bytes, matrix_at) else {
                continue;
            };
            if candidate
                .replace((
                    ScopePlacementFrame {
                        transform,
                        transform_offset: u64_from_index(matrix_at),
                        reference,
                    },
                    inferred_axes,
                ))
                .is_some()
            {
                return None;
            }
        }
    }
    candidate
}

pub(super) fn direct_joint_origin_frame(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Option<(ScopePlacementFrame, DesignJointOriginCarrierEvidence)> {
    use crate::layout::joint_origin_direct_carrier_369 as common;

    let (record_index, start) = DirectJointOriginCarrier::location(scope)?;
    let start = usize::try_from(start).ok()?;
    let carrier = records
        .frames(record_index)
        .filter(|(at, _)| *at == start)
        .filter_map(|(at, end)| end.checked_sub(at))
        .flat_map(|length| DirectJointOriginCarrier::for_scope(scope, length))
        .find(|carrier| carrier.has_registered_types(scope, |id| types.get(id)))?;
    let mut view = View::over_retained(bytes);
    view.seek(start)?;
    let frame = view.take(carrier.length)?;
    if !carrier.admits_inputs(frame) {
        return None;
    }
    let prefix = &frame[common::ZERO_PREFIX..carrier.prefix_end()];
    let scope_backlink = frame[carrier.scope_backlink..].try_into().ok()?;
    let reference = carrier.construction_index(prefix, scope_backlink, scope.record_index)?;
    if records.offsets(reference).is_empty() {
        return None;
    }
    Some((
        ScopePlacementFrame {
            transform: if carrier.is_identity {
                cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix::IDENTITY
            } else {
                rigid_transform_at(frame, carrier.matrix)?
            },
            transform_offset: u64_from_index(start.checked_add(carrier.matrix)?),
            reference: Some((
                reference,
                u64_from_index(
                    start
                        .checked_add(carrier.construction_reference)?
                        .checked_add(1_usize)?,
                ),
            )),
        },
        DesignJointOriginCarrierEvidence {
            frame_length: u64_from_index(carrier.length),
            prefix: prefix.to_vec().into(),
            scope_backlink: (*scope_backlink).into(),
        },
    ))
}

pub(super) fn exact_joint_origin_frame(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
) -> Option<ScopePlacementFrame> {
    if scope.kind() != scope::DesignFeatureKind::JointOrigin
        || matches!(scope.frame_length(), 300 | 322 | 344)
    {
        return None;
    }
    let mut candidate = None;
    for record_index in scope.reference_members().values() {
        for (start, paired) in records.frames(*record_index) {
            let slice = |base: usize, from: usize, to: usize| {
                bytes.get(base.checked_add(from)?..base.checked_add(to)?)
            };
            if paired.checked_sub(start)? == joint_origin_class_337_266::LEN
                && slice(start, 4, 7) == Some(b"337")
                && slice(paired, 4, 7) == Some(b"266")
                && slice(start, 11, joint_origin_class_337_266::MATRIX_PREFIX)
                    == Some(&[0; joint_origin_class_337_266::MATRIX_PREFIX - 11][..])
                && slice(
                    start,
                    joint_origin_class_337_266::MATRIX_PREFIX,
                    joint_origin_class_337_266::MATRIX,
                ) == Some(&joint_origin_class_337_266::MATRIX_PREFIX_VALUE)
            {
                let matrix_at = start.checked_add(joint_origin_class_337_266::MATRIX)?;
                if let Some(transform) = rigid_transform_at(bytes, matrix_at) {
                    if candidate
                        .replace(ScopePlacementFrame {
                            transform,
                            transform_offset: u64_from_index(matrix_at),
                            reference: None,
                        })
                        .is_some()
                    {
                        return None;
                    }
                }
                continue;
            }
            if paired.checked_sub(start)? == 385
                && slice(start, 4, 7) == Some(b"364")
                && slice(paired, 4, 7) == Some(b"264")
                && slice(start, 11, 45) == Some(&[0; 34])
                && slice(start, 45, 49) == Some(&[1, 1, 0, 0])
            {
                let matrix_at = start.checked_add(49_usize)?;
                if let Some(transform) = rigid_transform_at(bytes, matrix_at) {
                    if candidate
                        .replace(ScopePlacementFrame {
                            transform,
                            transform_offset: u64_from_index(matrix_at),
                            reference: None,
                        })
                        .is_some()
                    {
                        return None;
                    }
                }
                continue;
            }
            if !matches!(paired.checked_sub(start)?, 336 | 347)
                || slice(start, 11, 45)? != [0; 34]
                || slice(start, 50, 60)? != [0; 10]
            {
                continue;
            }
            let Some(reference) = marked_record_reference(bytes, start.checked_add(45_usize)?)
            else {
                continue;
            };
            let matrix_at = start.checked_add(60_usize)?;
            let Some(transform) = rigid_transform_at(bytes, matrix_at) else {
                continue;
            };
            if candidate
                .replace(ScopePlacementFrame {
                    transform,
                    transform_offset: u64_from_index(matrix_at),
                    reference: Some((reference, u64_from_index(start.checked_add(46_usize)?))),
                })
                .is_some()
            {
                return None;
            }
        }
    }
    candidate
}
