// SPDX-License-Identifier: Apache-2.0
//! Decode exact carrier-owned assembly operand paths.

use cadmpeg_core::decode::index_from_u32;

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

use crate::layout::assembly_class_307_264_joint_origin_scope as class_307_joint_origin;

use super::legacy_operand_paths::ASSEMBLY_MARKED_REFERENCE_LEN;
use super::shared_frames::exact_record_frame;
use super::shared_frames::exact_same_segment_record_reference;
use super::shared_frames::identity_guid_pair;
use super::shared_frames::marked_record_reference;
use super::shared_frames::rigid_transform_at;
use crate::design::decode::text::{fixed_guid_end, fixed_utf16_ascii_eq};
use crate::layout::assembly_class_363_264_frame_360_child as class_363_child;
use crate::layout::assembly_class_363_264_frame_360_leading as class_363_leading;
use crate::layout::assembly_class_363_264_frame_363_carrier as class_363_carrier;
use crate::layout::assembly_class_363_264_frame_386_terminal as class_363_terminal;
use crate::layout::assembly_class_363_264_frame_388_identity as class_363_identity;
use crate::layout::assembly_class_363_264_frame_388_identity_extended as class_363_identity_extended;
use crate::layout::assembly_class_363_264_frame_388_identity_reduced_490 as class_363_identity_reduced_490;
use crate::layout::assembly_class_363_264_frame_388_identity_reduced_501 as class_363_identity_reduced_501;
use crate::layout::assembly_class_363_264_frame_388_identity_short as class_363_identity_short;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyOperandFrame;
use cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyOperandPath;
use cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyOperandPathLink;
use cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyOperandQualifier;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;

pub(super) fn exact_variable_reference_operand_qualifiers(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    frames: &[DesignAssemblyOperandFrame; 2],
) -> Result<Option<[DesignAssemblyOperandQualifier; 2]>, CodecError> {
    let mut qualifiers = [None, None];
    for (qualifier, frame) in qualifiers.iter_mut().zip(frames) {
        *qualifier = exact_class_363_operand_path(bytes, records, scope, frame)?
            .map(|path| DesignAssemblyOperandQualifier::OccurrencePath { path })
            .or_else(|| exact_class_307_joint_origin(bytes, records, frame));
    }
    let [Some(first), Some(second)] = qualifiers else {
        return Ok(None);
    };
    Ok(Some([first, second]))
}

fn exact_class_363_operand_path(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    frame: &DesignAssemblyOperandFrame,
) -> Result<Option<DesignAssemblyOperandPath>, CodecError> {
    (|| {
        let (carrier_at, carrier_paired_at) = exact_record_frame(
            bytes,
            records,
            frame.reference_record_index,
            ["363", "264"],
            class_363_carrier::LEN,
        )?;
        let leading_record_index = marked_record_reference(
            bytes,
            carrier_at.checked_add(class_363_carrier::LEADING_REFERENCE)?,
        )?;
        let terminal_record_index = marked_record_reference(
            bytes,
            carrier_at.checked_add(class_363_carrier::TERMINAL_REFERENCE)?,
        )?;
        let leading = exact_class_363_node_frame(bytes, records, scope, leading_record_index)?;
        let (terminal_at, terminal_paired_at) = exact_record_frame(
            bytes,
            records,
            terminal_record_index,
            ["386", "264"],
            class_363_terminal::LEN,
        )?;
        let leading_identity_record_index = marked_record_reference(
            bytes,
            leading
                .start
                .checked_add(class_363_leading::IDENTITY_REFERENCE)?,
        )?;
        let terminal_identity_record_index = marked_record_reference(
            bytes,
            terminal_at.checked_add(class_363_terminal::IDENTITY_REFERENCE)?,
        )?;
        let leading_identity =
            exact_class_363_identity_frame(bytes, records, leading_identity_record_index)?;
        let terminal_identity =
            exact_class_363_identity_frame(bytes, records, terminal_identity_record_index)?;
        let scope_backlinks = [
            leading,
            CarrierFrame {
                start: terminal_at,
                scope_reference: class_363_terminal::SCOPE_REFERENCE,
            },
            leading_identity,
            terminal_identity,
            CarrierFrame {
                start: carrier_at,
                scope_reference: class_363_carrier::SCOPE_REFERENCE,
            },
        ];
        if carrier_paired_at != carrier_at.checked_add(class_363_carrier::LEN)?
            || terminal_paired_at != terminal_at.checked_add(class_363_terminal::LEN)?
            || leading_record_index == terminal_record_index
            || leading_identity_record_index == terminal_identity_record_index
            || rigid_transform_at(bytes, carrier_at.checked_add(class_363_carrier::TRANSFORM)?)?
                != frame.transform
            || marked_record_reference(
                bytes,
                carrier_at.checked_add(class_363_carrier::REPEATED_LEADING_REFERENCE)?,
            ) != Some(leading_record_index)
            || marked_record_reference(
                bytes,
                carrier_at.checked_add(class_363_carrier::REPEATED_TERMINAL_REFERENCE)?,
            ) != Some(terminal_record_index)
            || scope_backlinks.iter().any(|frame| {
                frame
                    .start
                    .checked_add(frame.scope_reference)
                    .and_then(|at| marked_record_reference(bytes, at))
                    != Some(scope.record_index)
            })
        {
            return None;
        }
        for ordinal in 0..4 {
            let owner_record_index = marked_record_reference(
                bytes,
                carrier_at.checked_add(
                    class_363_carrier::PLACEMENT_OWNER_REFERENCES
                        .checked_add(ordinal * ASSEMBLY_MARKED_REFERENCE_LEN)?,
                )?,
            )?;
            if !scope
                .reference_members()
                .values()
                .any(|value| value == &owner_record_index)
            {
                return None;
            }
        }
        let (occurrence_guid, identity_guid, occurrence_guid_offset, identity_guid_offset) =
            match exact_class_363_identity_guids(bytes, leading_identity.start) {
                Ok(Some(value)) => value,
                Ok(None) => return None,
                Err(error) => return Some(Err(error)),
            };
        let (terminal_occurrence_guid, terminal_identity_guid, _, _) =
            match exact_class_363_identity_guids(bytes, terminal_identity.start) {
                Ok(Some(value)) => value,
                Ok(None) => return None,
                Err(error) => return Some(Err(error)),
            };
        if occurrence_guid != terminal_occurrence_guid || identity_guid != terminal_identity_guid {
            return None;
        }
        let (scope_record_index, locator_scope_reference_offset) =
            exact_same_segment_record_reference(
                bytes,
                carrier_at.checked_add(class_363_carrier::SCOPE_REFERENCE)?,
            )?;
        if scope_record_index != scope.record_index {
            return None;
        }
        let (_, wrapper_reference_offset) = exact_same_segment_record_reference(
            bytes,
            leading
                .start
                .checked_add(class_363_leading::IDENTITY_REFERENCE)?,
        )?;
        DesignAssemblyOperandPath::try_new(
            DesignAssemblyOperandPathLink {
                locator_reference_offset: frame.reference_offset,
                locator_record_index: frame.reference_record_index,
                locator_class_tag: "363".to_owned().try_into().ok()?,
                locator_byte_offset: u64::try_from(carrier_at).ok()?,
                locator_scope_reference_offset,
                wrapper_record_index: leading_identity_record_index,
                wrapper_reference_offset,
                wrapper_class_tag: "388".to_owned().try_into().ok()?,
                wrapper_byte_offset: u64::try_from(leading_identity.start).ok()?,
                path_reference_offset: occurrence_guid_offset,
            },
            terminal_record_index,
            "386".to_owned().try_into().ok()?,
            u64::try_from(terminal_at).ok()?,
            vec![cadmpeg_f3d_native::records::identity::Located {
                value: occurrence_guid.into(),
                offset: occurrence_guid_offset,
            }],
            vec![cadmpeg_f3d_native::records::identity::Located {
                value: identity_guid,
                offset: identity_guid_offset,
            }],
        )
        .ok()
        .map(Ok)
    })()
    .transpose()
}

fn exact_class_307_joint_origin(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    frame: &DesignAssemblyOperandFrame,
) -> Option<DesignAssemblyOperandQualifier> {
    let (start, paired_at) = exact_record_frame(
        bytes,
        records,
        frame.reference_record_index,
        ["307", "264"],
        class_307_joint_origin::LEN,
    )?;
    let identity_end = fixed_guid_end(
        bytes,
        start.checked_add(class_307_joint_origin::IDENTITY_GUID)?,
    )?;
    let kind_end = fixed_utf16_ascii_eq(
        bytes,
        start.checked_add(class_307_joint_origin::KIND_CODE_UNIT_COUNT)?,
        "JointOrigin",
    )?;
    if paired_at != start.checked_add(class_307_joint_origin::LEN)?
        || marked_record_reference(
            bytes,
            start.checked_add(class_307_joint_origin::FIRST_REFERENCE)?,
        )
        .is_none()
        || marked_record_reference(
            bytes,
            start.checked_add(class_307_joint_origin::SECOND_REFERENCE)?,
        )
        .is_none()
        || identity_end != start.checked_add(class_307_joint_origin::IDENTITY_SEPARATOR)?
        || kind_end != start.checked_add(class_307_joint_origin::FEATURE_ORDINAL)?
        || View::u32_le_at(
            bytes,
            start.checked_add(class_307_joint_origin::REFERENCE_COUNT)?,
        )? != class_307_joint_origin::REFERENCE_COUNT_VALUE
        || bytes.get(
            start.checked_add(class_307_joint_origin::REFERENCE_TRAILER)?
                ..start
                    .checked_add(class_307_joint_origin::REFERENCE_TRAILER)?
                    .checked_add(class_307_joint_origin::REFERENCE_TRAILER_VALUE.len())?,
        )? != class_307_joint_origin::REFERENCE_TRAILER_VALUE
    {
        return None;
    }
    for ordinal in 0..index_from_u32(class_307_joint_origin::REFERENCE_COUNT_VALUE) {
        marked_record_reference(
            bytes,
            start
                .checked_add(class_307_joint_origin::REFERENCE_ENTRIES)?
                .checked_add(ordinal.checked_mul(ASSEMBLY_MARKED_REFERENCE_LEN)?)?,
        )?;
    }
    Some(DesignAssemblyOperandQualifier::JointOrigin {
        scope_record_index: frame.reference_record_index,
        class_tag: "307".to_owned().try_into().ok()?,
        byte_offset: u64::try_from(start).ok()?,
        paired_class_tag: "264".to_owned().try_into().ok()?,
        paired_byte_offset: u64::try_from(paired_at).ok()?,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CarrierFrame {
    start: usize,
    scope_reference: usize,
}

fn exact_class_363_identity_frame(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_index: u32,
) -> Option<CarrierFrame> {
    for (frame_length, scope_reference) in [
        (
            class_363_identity_reduced_490::LEN,
            class_363_identity_reduced_490::SCOPE_REFERENCE,
        ),
        (
            class_363_identity_reduced_501::LEN,
            class_363_identity_reduced_501::SCOPE_REFERENCE,
        ),
    ] {
        if let Some((start, _paired_at)) =
            exact_record_frame(bytes, records, record_index, ["388", "264"], frame_length)
        {
            return Some(CarrierFrame {
                start,
                scope_reference,
            });
        }
    }
    if let Some((start, _paired_at)) = exact_record_frame(
        bytes,
        records,
        record_index,
        ["388", "264"],
        class_363_identity_short::LEN,
    ) {
        return Some(CarrierFrame {
            start,
            scope_reference: class_363_identity_short::SCOPE_REFERENCE,
        });
    }
    if let Some((start, _paired_at)) = exact_record_frame(
        bytes,
        records,
        record_index,
        ["388", "264"],
        class_363_identity::LEN,
    ) {
        return Some(CarrierFrame {
            start,
            scope_reference: class_363_identity::SCOPE_REFERENCE,
        });
    }
    let (start, _paired_at) = exact_record_frame(
        bytes,
        records,
        record_index,
        ["388", "264"],
        class_363_identity_extended::LEN,
    )?;
    Some(CarrierFrame {
        start,
        scope_reference: class_363_identity_extended::SCOPE_REFERENCE,
    })
}

fn exact_class_363_node_frame(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    record_index: u32,
) -> Option<CarrierFrame> {
    if let Some((start, _paired_at)) = exact_record_frame(
        bytes,
        records,
        record_index,
        ["360", "264"],
        class_363_leading::LEN,
    ) {
        return Some(CarrierFrame {
            start,
            scope_reference: class_363_leading::SCOPE_REFERENCE,
        });
    }
    let (start, _paired_at) = exact_record_frame(
        bytes,
        records,
        record_index,
        ["360", "264"],
        class_363_child::LEN,
    )?;
    let leading_record_index = marked_record_reference(
        bytes,
        start.checked_add(class_363_child::LEADING_REFERENCE)?,
    )?;
    // discarded-value: the leading record's frame is checked, not read; ? states the refusal
    let _ = exact_record_frame(
        bytes,
        records,
        leading_record_index,
        ["360", "264"],
        class_363_leading::LEN,
    )?;
    if !scope
        .reference_members()
        .values()
        .any(|value| value == &leading_record_index)
    {
        return None;
    }
    Some(CarrierFrame {
        start,
        scope_reference: class_363_child::SCOPE_REFERENCE,
    })
}

fn exact_class_363_identity_guids(
    bytes: &[u8],
    start: usize,
) -> Result<
    Option<(
        cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText,
        cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText,
        u64,
        u64,
    )>,
    CodecError,
> {
    identity_guid_pair(
        bytes,
        start,
        class_363_identity::OCCURRENCE_GUID,
        class_363_identity::COMPONENT_IDENTITY_GUID,
    )
}
