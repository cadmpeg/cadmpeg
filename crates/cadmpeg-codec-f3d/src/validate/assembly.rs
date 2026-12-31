// SPDX-License-Identifier: Apache-2.0
//! Validation of body recipe references, component instances, and assembly operands.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{design_stream, push_constant_finding, Ctx};
use crate::design;
use crate::layout::{
    assembly_class_307_264_joint_origin_scope as class_307_joint_origin,
    assembly_class_363_264_frame_363_carrier as class_363_carrier,
    assembly_class_363_264_frame_388_identity as class_363_identity,
    assembly_class_383_258_frame_359_identity as class_383_identity,
    assembly_class_383_258_frame_378_carrier as class_383_carrier,
    assembly_operand_path_locator as path_locator,
    assembly_variable_reference_operand_path_locator as variable_path_locator,
    combine_operand_list_operation_prefix as combine_lists,
};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::records::feature::combine::DesignCombineForm;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::{native, records};
use cadmpeg_ir::report::check::{Check, Finding};
use std::collections::HashSet;

pub(super) fn body_recipe_reference_table_is_admitted(
    scope: Option<&DesignParameterScope>,
    group: Option<&records::topology::construction::DesignConstructionOperandGroup>,
    operand: &records::topology::body_recipe::DesignBodyRecipeOperand,
) -> bool {
    if operand.has_legacy_cut_frame() {
        return operand.owner.group().is_some_and(|(group, _)| {
            scope.and_then(|scope| {
                scope.legacy_class_330_body_recipe_close(group, operand.record_index())
            }) == Some(operand.next_record_index())
        });
    }
    !operand.references().is_empty()
        || matches!(
            operand.owner,
            records::topology::body_recipe::DesignOperandOwner::ScopeReference { .. }
        ) && scope.is_some_and(|scope| {
            scope.kind() == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Combine
                && scope.combine_operation().is_some_and(|operation| {
                    operation
                        .tools
                        .iter()
                        .any(|tool| tool.record_index == operand.record_index())
                })
        })
        || boundary_fill_path_member_is_admitted(scope, group, operand)
}

fn boundary_fill_path_member_is_admitted(
    scope: Option<&DesignParameterScope>,
    group: Option<&records::topology::construction::DesignConstructionOperandGroup>,
    operand: &records::topology::body_recipe::DesignBodyRecipeOperand,
) -> bool {
    scope.is_some_and(|scope| {
        scope.kind() == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::BoundaryFill
    }) && group.is_some_and(|group| {
        group.role() == records::topology::extrude_selection::DesignOperandRole::ROLE_0X5
            && matches!(group.members(), [member] if member.value == operand.record_index())
            && group.frame.auxiliary_records.len() == 2
    })
}

/// Whether the frame of a `Combine` scope can store the prologue `form`. The
/// operand-list prologue has no frame length of its own.
pub(super) fn combine_form_frame_holds(
    scope: &DesignParameterScope,
    form: DesignCombineForm,
) -> bool {
    let unnamed = scope.combine_named_tail().is_none();
    let compact = unnamed
        && design::decode::scopes::parameter_scope::parameter_scope_payload_length(scope)
            == Some(314);
    let extended_reference = unnamed
        && scope.class_tag.as_str() == "329"
        && scope.paired_class_tag.as_str() == "261"
        && scope.canonical_name_frame_length() == Some(363);
    match form {
        DesignCombineForm::Standard => !compact && !extended_reference,
        DesignCombineForm::Compact => compact,
        DesignCombineForm::ExtendedReference => extended_reference,
        DesignCombineForm::OperandLists => true,
    }
}

pub(super) fn operand_list_combine_offsets_hold(
    scope_offset: u64,
    operation: &records::feature::combine::DesignCombineOperation,
) -> bool {
    const EMPTY_PROPERTY_BLOCK_LEN: u64 = 4;
    const COMPANION_REFERENCE_LEN: u64 = 11;
    const TYPED_COMPANION_REFERENCE_LEN: u64 = 51;
    let operation_at = u64_from_index(combine_lists::OPERATION);
    let Some(keep_tools_after_operation) = combine_lists::KEEP_TOOLS
        .checked_sub(combine_lists::OPERATION)
        .map(u64_from_index)
    else {
        return false;
    };
    let property_block = operation
        .operation_offset
        .checked_sub(scope_offset)
        .and_then(|relative| relative.checked_sub(operation_at));
    let companion_bytes = operation
        .keep_tools_offset
        .checked_sub(operation.operation_offset)
        .and_then(|distance| distance.checked_sub(keep_tools_after_operation));
    matches!(property_block, Some(0 | EMPTY_PROPERTY_BLOCK_LEN))
        && companion_bytes.is_some_and(|bytes| {
            (bytes == 0 || !operation.keep_tools)
                && (0..COMPANION_REFERENCE_LEN).any(|typed| {
                    typed
                        .checked_mul(TYPED_COMPANION_REFERENCE_LEN)
                        .and_then(|typed_bytes| bytes.checked_sub(typed_bytes))
                        .is_some_and(|remaining| remaining.is_multiple_of(COMPANION_REFERENCE_LEN))
                })
        })
}

pub(super) fn rigid_alignment_scalars_hold(
    alignment: &records::feature::assembly::DesignAssemblyAlignment,
    rigid_as_built: bool,
) -> bool {
    !rigid_as_built
        || !alignment.owners.is_empty()
        || (alignment.angle() == 0.0 && alignment.offset() == [0.0; 3])
}

pub(super) fn valid_component_insert_role(role: &str) -> bool {
    role.encode_utf16().count() <= 256
        && (cadmpeg_f3d_native::bytes::is_guid_relaxed(role)
            || role.starts_with("urn:")
            || (cadmpeg_f3d_native::bytes::is_guid_prefix(role)
                && role.as_bytes().get(36) == Some(&b'_')
                && role
                    .get(37..)
                    .is_some_and(|suffix| suffix.starts_with("urn:"))))
}

pub(super) fn rigid_group_members_link(
    scope: &records::feature::scope::DesignParameterScope,
    alignment: &records::feature::assembly::DesignAssemblyAlignment,
    rigid_as_built: bool,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
) -> bool {
    if rigid_as_built && alignment.form.is_some() {
        let Some(layout) = records::feature::scope_layout::RigidGroupLayout::for_scope(scope)
        else {
            return false;
        };
        Some(layout.members) == alignment.additional_members.len().checked_add(2)
            && alignment.additional_members.iter().enumerate().all(|(ordinal, member)| {
                let records::feature::assembly::DesignAssemblyOperandQualifier::OccurrencePath { path } = &member.qualifier else {
                    return false;
                };
                let Some(locator_offset) = ordinal.checked_add(2)
                    .and_then(|member| member.checked_mul(layout.stride))
                    .and_then(|offset| offset.checked_add(layout.first_reference)) else {
                    return false;
                };
                valid_assembly_operand_path_link(scope, path, locator_offset, stream_types)
                    && as_built_operand_frame_link(scope, path, &member.frame, stream_types)
            })
    } else {
        alignment.additional_members.is_empty()
    }
}

pub(super) fn as_built_operand_frame_link(
    scope: &records::feature::scope::DesignParameterScope,
    path: &records::feature::assembly::DesignAssemblyOperandPath,
    frame: &records::feature::assembly::DesignAssemblyOperandFrame,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
) -> bool {
    use crate::layout::assembly_wide_operand_path_locator as wide_locator;
    let locator = path.link().locator_byte_offset;
    let identity = frame.transform.rows() == cadmpeg_ir::transform::Transform::identity().rows();
    let length = path
        .byte_offset()
        .checked_sub(locator)
        .and_then(|length| usize::try_from(length).ok());
    if design::assembly::rigid_as_built_scope(scope)
        || design::assembly::compact_placement_as_built_scope(scope)
        || design::assembly::wide_as_built_scope(scope)
        || design::decode::scopes::assembly_v3::registered(scope, stream_types)
    {
        let Some(layout) = as_built_locator_layout(scope, path, stream_types) else {
            return false;
        };
        let reference = if layout.null_construction {
            crate::layout::indexed_design_record_header::RECORD_INDEX
        } else {
            let Some(reference) = layout.construction_reference.checked_add(1) else {
                return false;
            };
            reference
        };
        let transform = layout.transform.unwrap_or(layout.identity_flag);
        return locator.checked_add(u64_from_index(reference)) == Some(frame.reference_offset)
            && locator.checked_add(u64_from_index(transform)) == Some(frame.transform_offset)
            && (layout.transform.is_some() || identity)
            && frame.reference_record_index != 0
            && (!layout.null_construction
                || frame.reference_record_index == path.link().locator_record_index);
    }
    let (reference, flag, matrix) = if design::assembly::wide_as_built_scope(scope) {
        if !matches!(
            length,
            Some(
                crate::layout::assembly_wide_operand_path_identity_locator::LEN
                    | crate::layout::assembly_wide_operand_path_matrix_locator::LEN
            )
        ) {
            return false;
        }
        let Some(reference) = wide_locator::NONZERO_RECORD_REFERENCE.checked_add(1) else {
            return false;
        };
        (
            reference,
            Some(wide_locator::IDENTITY_FLAG),
            wide_locator::TRANSFORM,
        )
    } else {
        let Some(reference) = path_locator::NONZERO_RECORD_REFERENCE.checked_add(1) else {
            return false;
        };
        (reference, None, path_locator::TRANSFORM)
    };
    locator.checked_add(u64_from_index(reference)) == Some(frame.reference_offset)
        && (locator.checked_add(u64_from_index(matrix)) == Some(frame.transform_offset)
            || identity
                && flag.is_some_and(|flag| {
                    locator.checked_add(u64_from_index(flag)) == Some(frame.transform_offset)
                }))
        && frame.reference_record_index != 0
}

pub(super) fn as_built_locator_layout(
    scope: &records::feature::scope::DesignParameterScope,
    path: &records::feature::assembly::DesignAssemblyOperandPath,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Option<design::assembly::RigidGroupLocatorLayout> {
    let link = path.link();
    let registered = stream_types.get(u64::from(link.locator_record_index));
    let length = usize::try_from(path.byte_offset().checked_sub(link.locator_byte_offset)?).ok()?;
    if design::assembly::wide_as_built_scope(scope)
        || design::decode::scopes::assembly_v3::registered(scope, stream_types)
    {
        design::assembly::RigidGroupLocatorLayout::admit_assemble(registered, length)
    } else if design::assembly::compact_placement_as_built_scope(scope) {
        design::assembly::RigidGroupLocatorLayout::admit_compact_as_built(registered, length)
    } else {
        design::assembly::RigidGroupLocatorLayout::admit(registered, length)
    }
}

pub(super) fn valid_assembly_operand_path_link(
    scope: &records::feature::scope::DesignParameterScope,
    path: &records::feature::assembly::DesignAssemblyOperandPath,
    locator_marker_offset: usize,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
) -> bool {
    let link = &path.link();
    let Ok(locator_marker_offset) = u64::try_from(locator_marker_offset) else {
        return false;
    };
    let Some(locator_reference_offset) = scope
        .byte_offset()
        .checked_add(locator_marker_offset)
        .and_then(|offset| offset.checked_add(1))
    else {
        return false;
    };
    let compact_as_built = design::assembly::compact_placement_as_built_scope(scope);
    let operand_frame_variant =
        design::assembly::AssemblyScopeGeneration::for_scope(scope).operand_frame_variant();
    let variable_reference = operand_frame_variant
        == Some(design::assembly::AssemblyOperandFrameVariant::VariableReference);
    let wide = operand_frame_variant
        .is_some_and(design::assembly::AssemblyOperandFrameVariant::is_wide_family)
        || design::assembly::wide_as_built_scope(scope);
    let (locator_length, scope_backlink, wrapper_reference) = if compact_as_built
        || design::assembly::rigid_as_built_scope(scope)
        || design::assembly::wide_as_built_scope(scope)
        || design::decode::scopes::assembly_v3::registered(scope, stream_types)
    {
        let Some(layout) = as_built_locator_layout(scope, path, stream_types) else {
            return false;
        };
        if compact_as_built && !path.admitted_by_type() {
            return false;
        }
        let (length, backlink, wrapper, _, _) = layout.offsets();
        (length, backlink, wrapper)
    } else if wide {
        use crate::layout::assembly_wide_operand_path_identity_locator as identity;
        use crate::layout::assembly_wide_operand_path_matrix_locator as matrix;
        match path
            .byte_offset()
            .checked_sub(link.locator_byte_offset)
            .and_then(|length| usize::try_from(length).ok())
        {
            Some(identity::LEN) => (
                identity::LEN,
                identity::SCOPE_BACKLINK,
                identity::WRAPPER_REFERENCE,
            ),
            Some(matrix::LEN) => (
                matrix::LEN,
                matrix::SCOPE_BACKLINK,
                matrix::WRAPPER_REFERENCE,
            ),
            _ => return false,
        }
    } else if variable_reference {
        (
            variable_path_locator::LEN,
            variable_path_locator::SCOPE_BACKLINK,
            variable_path_locator::WRAPPER_REFERENCE,
        )
    } else {
        (
            path_locator::LEN,
            path_locator::SCOPE_BACKLINK,
            path_locator::WRAPPER_REFERENCE,
        )
    };
    let (Some(scope_backlink), Some(wrapper_reference)) = (
        scope_backlink.checked_add(1).map(u64_from_index),
        wrapper_reference.checked_add(1).map(u64_from_index),
    ) else {
        return false;
    };
    let locator_length = u64_from_index(locator_length);
    let Some(path_byte_offset) = link.locator_byte_offset.checked_add(locator_length) else {
        return false;
    };
    let Some(locator_scope_reference_offset) = link.locator_byte_offset.checked_add(scope_backlink)
    else {
        return false;
    };
    let Some(wrapper_reference_offset) = link.locator_byte_offset.checked_add(wrapper_reference)
    else {
        return false;
    };
    let Some(path_reference_offset) = link.wrapper_byte_offset.checked_add(27) else {
        return false;
    };
    link.locator_reference_offset == locator_reference_offset
        && link.locator_record_index.checked_add(1) == Some(path.record_index)
        && if design::decode::scopes::assembly_v3::registered(scope, stream_types) {
            typed_path_record_count(path, stream_types)
                .and_then(|count| link.locator_record_index.checked_add(1)?.checked_add(count))
                == Some(link.wrapper_record_index)
                || design::assembly::path_has_wrapper_gap(scope, path, stream_types)
        } else if variable_reference || wide || compact_as_built {
            link.locator_record_index
                .checked_add(2)
                .zip(link.locator_record_index.checked_add(65))
                .is_some_and(|(first, last)| (first..=last).contains(&link.wrapper_record_index))
        } else {
            link.locator_record_index.checked_add(2) == Some(link.wrapper_record_index)
        }
        && path.byte_offset() == path_byte_offset
        && link.locator_scope_reference_offset == locator_scope_reference_offset
        && link.wrapper_reference_offset == wrapper_reference_offset
        && link.wrapper_byte_offset > path.byte_offset()
        && link.path_reference_offset == path_reference_offset
}

fn typed_path_record_count(
    path: &records::feature::assembly::DesignAssemblyOperandPath,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Option<u32> {
    let identities = path.identity_guids().len();
    if identities <= 4 {
        return Some(1);
    }
    let count = u32::try_from(identities.checked_div(4)?).ok()?;
    (1..=count)
        .all(|ordinal| {
            path.link()
                .locator_record_index
                .checked_add(ordinal)
                .and_then(|index| stream_types.get(u64::from(index)))
                .is_some_and(|(guid, version)| {
                    version == crate::design::decode::occurrence_path::TYPED_OCCURRENCE_PATH_VERSION
                        && guid.eq_ignore_ascii_case(
                            records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID,
                        )
                })
        })
        .then_some(count)
}

pub(super) fn valid_class_363_operand_path_link(
    scope: &records::feature::scope::DesignParameterScope,
    frame: &records::feature::assembly::DesignAssemblyOperandFrame,
    path: &records::feature::assembly::DesignAssemblyOperandPath,
) -> bool {
    valid_fixed_operand_path_link(
        scope,
        frame,
        path,
        ("363", "388", "386"),
        class_363_carrier::SCOPE_REFERENCE,
        class_363_identity::OCCURRENCE_GUID,
    )
}

pub(super) fn valid_class_383_operand_path_link(
    scope: &records::feature::scope::DesignParameterScope,
    frame: &records::feature::assembly::DesignAssemblyOperandFrame,
    path: &records::feature::assembly::DesignAssemblyOperandPath,
) -> bool {
    valid_fixed_operand_path_link(
        scope,
        frame,
        path,
        ("378", "359", "359"),
        class_383_carrier::SCOPE_REFERENCE,
        class_383_identity::OCCURRENCE_GUID,
    )
}

fn valid_fixed_operand_path_link(
    scope: &records::feature::scope::DesignParameterScope,
    frame: &records::feature::assembly::DesignAssemblyOperandFrame,
    path: &records::feature::assembly::DesignAssemblyOperandPath,
    (locator_class, wrapper_class, path_class): (&str, &str, &str),
    scope_reference: usize,
    occurrence_guid: usize,
) -> bool {
    let link = &path.link();
    link.locator_class_tag.as_str() == locator_class
        && link.wrapper_class_tag.as_str() == wrapper_class
        && path.class_tag().as_str() == path_class
        && link.locator_record_index == frame.reference_record_index
        && link.locator_reference_offset == frame.reference_offset
        && scope_reference
            .checked_add(1)
            .and_then(|offset| link.locator_byte_offset.checked_add(u64_from_index(offset)))
            == Some(link.locator_scope_reference_offset)
        && occurrence_guid
            .checked_add(4)
            .and_then(|offset| link.wrapper_byte_offset.checked_add(u64_from_index(offset)))
            == Some(link.path_reference_offset)
        && link.wrapper_reference_offset < link.wrapper_byte_offset
        && link.locator_scope_reference_offset > link.locator_byte_offset
        && link.locator_reference_offset >= scope.byte_offset()
        && link.locator_reference_offset < scope.paired_byte_offset()
        && path.byte_offset() < link.locator_byte_offset
        && path.occurrence_guids()[0].offset == link.path_reference_offset
        && path.identity_guids()[0].offset > path.occurrence_guids()[0].offset
}

pub(super) fn valid_class_307_joint_origin_qualifier(
    native: &native::F3dNative,
    records_by_index: &FastMap<(&str, u32), &records::decal::DesignRecordHeader>,
    stream: &str,
    frame: &records::feature::assembly::DesignAssemblyOperandFrame,
    qualifier: &records::feature::assembly::DesignAssemblyOperandQualifier,
) -> bool {
    let records::feature::assembly::DesignAssemblyOperandQualifier::JointOrigin {
        scope_record_index,
        class_tag,
        byte_offset,
        paired_class_tag,
        paired_byte_offset,
    } = qualifier
    else {
        return false;
    };
    frame.reference_record_index == *scope_record_index
        && class_tag.as_str() == "307"
        && paired_class_tag.as_str() == "264"
        && byte_offset.checked_add(u64_from_index(class_307_joint_origin::LEN))
            == Some(*paired_byte_offset)
        && design_header_matches(
            records_by_index,
            stream,
            *scope_record_index,
            class_tag.as_str(),
            *byte_offset,
        )
        && native
            .design_parameter_scopes
            .iter()
            .filter(|target_scope| {
                design_stream(&target_scope.id) == stream
                    && target_scope.kind()
                        == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::JointOrigin
                    && target_scope.record_index == *scope_record_index
                    && target_scope.class_tag == *class_tag
                    && target_scope.byte_offset() == *byte_offset
                    && target_scope.paired_class_tag == *paired_class_tag
                    && target_scope.paired_byte_offset() == *paired_byte_offset
                    && target_scope.frame_length() == u64_from_index(class_307_joint_origin::LEN)
                    && target_scope
                        .joint_origin_transform()
                        .is_some_and(|stored| stored.agrees_with(frame.transform))
            })
            .count()
            == 1
}

pub(super) fn design_header_matches(
    records_by_index: &FastMap<(&str, u32), &records::decal::DesignRecordHeader>,
    stream: &str,
    record_index: u32,
    class_tag: &str,
    byte_offset: u64,
) -> bool {
    records_by_index
        .get(&(stream, record_index))
        .is_some_and(|header| {
            header.class_tag.as_str() == class_tag && header.byte_offset == byte_offset
        })
}

pub(super) fn valid_axial_selector_identity(
    records_by_index: &FastMap<(&str, u32), &records::decal::DesignRecordHeader>,
    stream: &str,
    scope: &records::feature::scope::DesignParameterScope,
    selector: &records::feature::assembly::DesignAssemblyAxialSelectorIdentity,
    limit: u64,
) -> bool {
    let Ok(external_end) = selector.reference_end() else {
        return false;
    };
    let Some(occurrence_role_end) =
        u64::try_from(selector.occurrence_role.as_str().encode_utf16().count())
            .ok()
            .and_then(|units| {
                units
                    .checked_mul(2)?
                    .checked_add(selector.occurrence_role_offset)
            })
    else {
        return false;
    };
    let selector_pair_is_referenced = scope
        .reference_members()
        .values()
        .zip(scope.reference_members().values().skip(1))
        .filter(|(first, second)| {
            [**first, **second] == [selector.axis_record_index, selector.selector_record_index]
        })
        .count()
        == 1;
    let selector_records_are_unique = [selector.axis_record_index, selector.selector_record_index]
        .iter()
        .all(|record_index| {
            scope
                .reference_members()
                .values()
                .filter(|member| *member == record_index)
                .count()
                == 1
        });

    design_header_matches(
        records_by_index,
        stream,
        selector.axis_record_index,
        selector.axis_class_tag.as_str(),
        selector.axis_byte_offset,
    ) && design_header_matches(
        records_by_index,
        stream,
        selector.selector_record_index,
        selector.selector_class_tag.as_str(),
        selector.selector_byte_offset,
    ) && selector.axis_record_index.checked_add(3) == Some(selector.selector_record_index)
        && selector.selector_record_index.checked_add(3) == Some(selector.nested_record_index)
        && selector.selector_record_index.checked_add(5) == Some(selector.role_record_index)
        && selector.axis_byte_offset < selector.axis_paired_byte_offset
        && selector.axis_paired_byte_offset < selector.selector_byte_offset
        && selector.selector_byte_offset < selector.selector_paired_byte_offset
        && external_end <= selector.selector_paired_byte_offset
        && selector.selector_paired_byte_offset < selector.role_byte_offset
        && occurrence_role_end <= limit
        && selector.selector_byte_offset.checked_add(23)
            == Some(selector.nested_record_index_offset)
        && selector.selector_byte_offset.checked_add(41)
            == Some(selector.selector.selector_asset_id_offset)
        && selector.role_byte_offset.checked_add(29) == Some(selector.occurrence_role_offset)
        && selector_pair_is_referenced
        && selector_records_are_unique
}

pub(super) fn valid_axial_assembly_targets(
    native: &native::F3dNative,
    records_by_index: &FastMap<(&str, u32), &records::decal::DesignRecordHeader>,
    stream: &str,
    scope: &records::feature::scope::DesignParameterScope,
    frames: &[records::feature::assembly::DesignAssemblyOperandFrame; 2],
    targets: &[&records::feature::assembly::DesignAssemblyAxialOperandTarget; 2],
) -> bool {
    targets
        .iter()
        .copied()
        .zip(frames)
        .all(|(target, frame)| match target {
            records::feature::assembly::DesignAssemblyAxialOperandTarget::ComponentInsertOccurrence {
                component_insert_scope_record_index,
                construction_record_index,
                construction_class_tag,
                construction_byte_offset,
                construction_transform_offset,
                axis_record_index_offsets,
                construction_paired_class_tag: _,
                construction_paired_byte_offset,
                selectors,
            } => {
                let selectors_ordered = selectors[0].axis_byte_offset
                    < selectors[0].selector_byte_offset
                    && selectors[0].selector_byte_offset < selectors[0].role_byte_offset
                    && selectors[0].role_byte_offset < selectors[1].axis_byte_offset
                    && selectors[1].axis_byte_offset < selectors[1].selector_byte_offset
                    && selectors[1].selector_byte_offset < selectors[1].role_byte_offset
                    && selectors[1].role_byte_offset < *construction_byte_offset;
                let component_scopes = native
                    .design_parameter_scopes
                    .iter()
                    .filter(|target_scope| {
                        design_stream(&target_scope.id) == stream
                            && target_scope.kind()
                                == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::ComponentInsert
                            && target_scope.record_index == *component_insert_scope_record_index
                            && target_scope.component_insert_construction().is_some_and(
                                |construction| {
                                    construction
                                        .neutron_role
                                        .eq_ignore_ascii_case(selectors[0].occurrence_role.as_str())
                                },
                            )
                    })
                    .count();
                frame.reference_record_index == *construction_record_index
                    && scope
                        .reference_members()
                        .values()
                        .filter(|record_index| **record_index == *construction_record_index)
                        .count()
                        == 1
                    && *construction_byte_offset > scope.paired_byte_offset()
                    && construction_byte_offset.checked_add(48)
                        == Some(*construction_transform_offset)
                    && construction_byte_offset.checked_add(193)
                        == Some(axis_record_index_offsets[0])
                    && construction_byte_offset.checked_add(209)
                        == Some(axis_record_index_offsets[1])
                    && construction_byte_offset.checked_add(380)
                        == Some(*construction_paired_byte_offset)
                    && design_header_matches(
                        records_by_index,
                        stream,
                        *construction_record_index,
                        construction_class_tag.as_str(),
                        *construction_byte_offset,
                    )
                    && selectors_ordered
                    && valid_axial_selector_identity(
                        records_by_index,
                        stream,
                        scope,
                        &selectors[0],
                        selectors[1].axis_byte_offset,
                    )
                    && valid_axial_selector_identity(
                        records_by_index,
                        stream,
                        scope,
                        &selectors[1],
                        *construction_byte_offset,
                    )
                    && selectors[0].selects_same_object(&selectors[1])
                    && selectors[0]
                        .occurrence_role
                        .as_str()
                        .eq_ignore_ascii_case(selectors[1].occurrence_role.as_str())
                    && component_scopes == 1
            }
            records::feature::assembly::DesignAssemblyAxialOperandTarget::DocumentRootJointOrigin {
                scope_record_index,
            } => {
                frame.reference_record_index == *scope_record_index
                    && native
                        .design_parameter_scopes
                        .iter()
                        .filter(|target_scope| {
                            design_stream(&target_scope.id) == stream
                                && target_scope.kind()
                                    == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::JointOrigin
                                && target_scope.record_index == *scope_record_index
                                && target_scope
                        .joint_origin_transform()
                        .is_some_and(|stored| stored.agrees_with(frame.transform))
                        })
                        .count()
                        == 1
            }
        })
}

pub(super) fn validate_component_occurrences(ctx: &Ctx<'_, '_>, findings: &mut Vec<Finding>) {
    struct LowerAscii<'a>(&'a str);
    impl std::fmt::Display for LowerAscii<'_> {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            for character in self.0.chars() {
                write!(formatter, "{}", character.to_ascii_lowercase())?;
            }
            Ok(())
        }
    }
    let mut identities = HashSet::new();
    let mut record_indices = HashSet::new();
    for occurrence in &ctx.native.design_component_occurrences {
        let stream = design_stream(&occurrence.id);
        let key = format!("{}", LowerAscii(occurrence.occurrence_guid.as_str()));
        let unique_identity = identities.insert((stream, key));
        let unique_record = record_indices.insert((stream, occurrence.record_index));
        let placement_admitted = !occurrence.is_class_256_first_matrix();
        for (holds, message) in [
            (
                unique_identity,
                "Fusion Design component occurrence GUID repeats in its Design stream",
            ),
            (
                unique_record,
                "Fusion Design component occurrence record index repeats in its Design stream",
            ),
            (
                placement_admitted,
                "Fusion Design class-256 component occurrence has a placed frame at ordinal one",
            ),
        ] {
            if !holds {
                push_constant_finding(
                    findings,
                    Check::NativeLinks,
                    message,
                    Some(occurrence.id.clone()),
                );
            }
        }
    }
}

pub(super) fn valid_component_pattern_occurrences(
    native: &native::F3dNative,
    stream: &str,
    instances: &records::feature::patterns::DesignRectangularPatternInstances,
) -> bool {
    let records::feature::patterns::DesignRectangularPatternInstances::Components {
        component_guid,
        seed,
        generated,
    } = instances
    else {
        return true;
    };
    native
        .design_component_occurrences
        .iter()
        .any(|occurrence| {
            design_stream(&occurrence.id) == stream
                && occurrence
                    .component_guid
                    .as_str()
                    .eq_ignore_ascii_case(component_guid.as_str())
                && occurrence
                    .occurrence_guid
                    .as_str()
                    .eq_ignore_ascii_case(seed.occurrence_guid.as_str())
                && matches!(
                    occurrence.placement(),
                    cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrencePlacement::Base
                )
        })
        && generated.iter().enumerate().all(|(ordinal, row)| {
            native
                .design_component_occurrences
                .iter()
                .any(|occurrence| {
                    design_stream(&occurrence.id) == stream
                        && occurrence
                            .component_guid
                            .as_str()
                            .eq_ignore_ascii_case(component_guid.as_str())
                        && occurrence
                            .occurrence_guid
                            .as_str()
                            .eq_ignore_ascii_case(row.occurrence_guid.as_str())
                        && u32::try_from(ordinal).ok().and_then(|ordinal| ordinal.checked_add(2)) == Some(occurrence.occurrence_ordinal())
                        && occurrence.transform() == Some(row.instance.transform)
                })
        })
}

pub(super) fn joint_activation_offsets_hold(
    motion: &records::feature::joint_motion::DesignJointMotion,
) -> bool {
    use crate::layout::{
        assembly_freedom_entry as entry, assembly_motion_suffix as suffix,
        assembly_motion_v2_state as v2_state,
    };
    let Some(activation) = motion.activation else {
        return true;
    };
    let (Some(lock_to_code), Some(after_delta), Some(before_delta), Some(code_to_entry_end)) = (
        entry::CODE.checked_sub(entry::LOCKED).map(u64_from_index),
        suffix::LIGHT_BULB
            .checked_sub(suffix::SUPPRESSED)
            .map(u64_from_index),
        v2_state::SUPPRESSED
            .checked_sub(v2_state::LIGHT_BULB)
            .map(u64_from_index),
        entry::LEN.checked_sub(entry::CODE).map(u64_from_index),
    ) else {
        return false;
    };
    let [suppressed, light_bulb] = [activation.suppressed.offset, activation.light_bulb.offset];
    let after_slots = suppressed.checked_add(after_delta) == Some(light_bulb);
    let before_slots = light_bulb.checked_add(before_delta) == Some(suppressed);
    let entries_hold = match (
        activation.locked,
        motion.freedoms.first(),
        motion.freedoms.last(),
    ) {
        (None, None, None) => true,
        (Some(locked), Some(first), Some(last)) => {
            locked
                .offset
                .checked_add(lock_to_code)
                .is_some_and(|code| code <= first.offset)
                && if after_slots {
                    last.offset
                        .checked_add(code_to_entry_end)
                        .is_some_and(|entries_end| entries_end <= suppressed)
                } else {
                    light_bulb
                        .checked_add(u64_from_index(v2_state::LEN))
                        .is_some_and(|slots| slots < locked.offset)
                }
        }
        _ => false,
    };
    entries_hold && motion.freedoms.len() <= 3 && (after_slots || before_slots)
}

pub(super) fn joint_freedom_columns_hold(
    motion: &records::feature::joint_motion::DesignJointMotion,
) -> bool {
    let one_per_freedom = |length: usize| length == 0 || length == motion.freedoms.len();
    let mut records = std::collections::HashSet::from([motion.motion_record_index]);
    one_per_freedom(motion.entry_words.len())
        && one_per_freedom(motion.lanes.len())
        && motion.instances.iter().all(|instance| {
            records.insert(instance.motion_record_index)
                && one_per_freedom(instance.entry_words.len())
                && instance.entry_words != motion.entry_words
        })
}

pub(super) fn validate_joint_activations(ctx: &Ctx<'_, '_>, findings: &mut Vec<Finding>) {
    for motion in &ctx.native.design_joint_motions {
        if !joint_activation_offsets_hold(motion) {
            push_constant_finding(
                findings,
                Check::NativeLinks,
                "joint motion activation bytes lie outside its motion record layout",
                Some(motion.id.clone()),
            );
        }
        if !joint_freedom_columns_hold(motion) {
            push_constant_finding(
                findings,
                Check::NativeLinks,
                "joint motion columns do not hold one value for each freedom",
                Some(motion.id.clone()),
            );
        }
    }
}
