// SPDX-License-Identifier: Apache-2.0
//! Exact assembly alignment scopes.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::assembly_operand_frames::exact_as_built_operand_frames;
use super::assembly_operand_frames::exact_assembly_operand_frames;
use super::assembly_operand_paths::exact_assembly_operand_paths;
use super::legacy_operand_paths::exact_legacy_class_383_operand_paths;
use super::legacy_operand_paths::exact_legacy_class_388_operand_paths;
use super::legacy_operand_paths::exact_legacy_class_388_scope;
use super::legacy_operand_paths::CLASS_383_OWNER_REFERENCE_ORDINALS;
use super::legacy_operand_paths::CLASS_388_OWNER_REFERENCE_ORDINALS;
use crate::design::assembly::AssemblyOperandFrameVariant;
use crate::design::assembly::{compact_placement_as_built_prefix_shift, AS_BUILT_SCOPE_TYPE_GUID};
use crate::design::decode::assembly::exact_legacy_as_built_421_alignment;
use crate::design::decode::assembly::exact_legacy_as_built_421_solved_frame;
use crate::design::design_feature_family;
use crate::design::DesignFeatureFamily;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::assembly;
use cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyAlignment;
use cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyOperandFrame;
use cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyOperandPath;
use cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyOperandQualifier;
use cadmpeg_f3d_native::records::feature::scope;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::identity::{located_references, located_references_at, Located};
use cadmpeg_f3d_native::records::parameters::DesignParameterOwner;

struct AsBuiltAlignmentDraft {
    paths: [DesignAssemblyOperandPath; 2],
    frames: Option<[DesignAssemblyOperandFrame; 2]>,
}

impl TryFrom<AsBuiltAlignmentDraft> for assembly::DesignAssemblyAlignmentForm {
    type Error = &'static str;

    fn try_from(draft: AsBuiltAlignmentDraft) -> Result<Self, Self::Error> {
        Ok(Self::qualified(
            draft.frames.ok_or("as-built operand_frames are required")?,
            draft
                .paths
                .map(|path| DesignAssemblyOperandQualifier::OccurrencePath { path }),
        ))
    }
}

use crate::layout::assembly_as_built_scope_owner_run as as_built;

pub(super) fn trailing_reference_members_match(
    scope: &DesignParameterScope,
    owners: &[Located<u32>],
) -> bool {
    let table = scope.reference_members();
    table
        .len()
        .checked_sub(owners.len())
        .is_some_and(|start| members_match_at(scope, start, owners))
}

fn members_match_at(scope: &DesignParameterScope, start: usize, owners: &[Located<u32>]) -> bool {
    let Some(end) = start.checked_add(owners.len()) else {
        return false;
    };
    scope
        .reference_members()
        .values_in(start..end)
        .is_some_and(|values| values.eq(owners.iter().map(|owner| &owner.value)))
}

/// Whether the reference table of `scope` names `owners` contiguously at one
/// place only.
fn members_match_once(scope: &DesignParameterScope, owners: &[Located<u32>]) -> bool {
    sole((0..scope.reference_members().len()).filter(|&at| members_match_at(scope, at, owners)))
        .is_some()
}

/// Read a counted run of additional owners. The offset of each reference is that
/// of its marker.
pub(super) fn read_owner_run(
    view: &mut View<'_>,
    typed: bool,
) -> Option<assembly::DesignAssemblyOwnerRun> {
    let offset = u64_from_index(view.position());
    let mut references = located_references(view, typed)?;
    for reference in &mut references {
        reference.offset = reference.offset.checked_sub(1)?;
    }
    Some(assembly::DesignAssemblyOwnerRun {
        count: Located {
            value: u32::try_from(references.len()).ok()?,
            offset,
        },
        references,
    })
}

/// Whether a placement-ordered `As-built` scope stores its owner run: the u32
/// additional-owner count at offset 43 is the count its frame length implies, the
/// marked references after it name the owners after the four alignment owners
/// in local order, the reference table has nine entries more than that count,
/// the four alignment owners appear once and contiguously in it, and every
/// additional owner appears in it.
fn placement_ordered_owner_run(
    bytes: &[u8],
    scope: &DesignParameterScope,
    lanes: &[&DesignParameterOwner],
    owners: &[Located<u32>],
) -> bool {
    let Some(count) = crate::design::assembly::as_built_additional_owner_count(scope) else {
        return false;
    };
    let Ok(start) = usize::try_from(scope.byte_offset()) else {
        return false;
    };
    let compact_shift = compact_placement_as_built_prefix_shift(scope);
    let shift = compact_shift
        .or_else(|| {
            crate::design::assembly::wide_placement_as_built_layout(scope).map(|(_, shift)| shift)
        })
        .unwrap_or_default();
    let Some(stored_at) = start
        .checked_add(as_built::ADDITIONAL_OWNER_COUNT)
        .and_then(|at| at.checked_add(shift))
    else {
        return false;
    };
    let Some(expected_table_len) = 9_usize.checked_add(count) else {
        return false;
    };
    let stored = located_references_at(bytes, stored_at, false);
    let additional_owners = lanes.get(4..).unwrap_or_default();
    let table = scope.reference_members();
    let compact = compact_shift.is_some();
    let unextended_positions_hold = compact || count != 0 || members_match_at(scope, 5, owners);
    unextended_positions_hold
        && additional_owners.len() == count
        && stored.is_some_and(|(stored, _)| {
            stored
                .iter()
                .map(|owner| owner.value)
                .eq(additional_owners.iter().map(|owner| owner.record_index()))
        })
        && (compact || table.len() == expected_table_len)
        && additional_owners
            .iter()
            .all(|owner| scope.names_record(owner.record_index()))
        && members_match_once(scope, owners)
}

fn lanes_are_of_class(lanes: &[&DesignParameterOwner], class_tag: &str) -> bool {
    lanes
        .iter()
        .all(|owner| owner.class_tag().as_str() == class_tag && owner.frame_length() == 103)
}

fn references_name_lanes(
    scope: &DesignParameterScope,
    ordinals: &[usize],
    lanes: &[&DesignParameterOwner],
) -> bool {
    ordinals.iter().zip(lanes).all(|(ordinal, owner)| {
        scope.reference_members().values().nth(*ordinal) == Some(&owner.record_index())
    })
}

pub(super) fn exact_assembly_alignment_with_types(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    parameter_owners: &[DesignParameterOwner],
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
    grammar: Option<&super::assembly_v3::ScopeGrammar>,
) -> Option<DesignAssemblyAlignment> {
    use super::assembly_v3;
    let stated = match grammar {
        Some(grammar) => assembly_v3::alignment(
            bytes,
            records,
            scope,
            parameter_owners,
            stream_types,
            grammar,
        ),
        None => None,
    };
    let names_operands = stated
        .as_ref()
        .is_some_and(|alignment| alignment.operand_path_refs().is_some());
    let registered = assembly_v3::registered(scope, stream_types);
    if names_operands || registered && assembly_v3::version(scope, stream_types) == Some(5) {
        return stated;
    }
    let Some(mut fixed) = legacy_assembly_alignment(
        bytes,
        records,
        scope,
        parameter_owners,
        stream_types,
        grammar,
    ) else {
        return stated;
    };
    let skips_index = |path| {
        registered && crate::design::assembly::path_has_wrapper_gap(scope, path, stream_types)
    };
    match fixed.operand_path_refs() {
        Some(paths) if !paths.into_iter().any(skips_index) => return Some(fixed),
        Some(_) => {
            fixed.form = fixed
                .operand_frames()
                .map(|frames| assembly::DesignAssemblyAlignmentForm::Frames { frames });
        }
        None => {}
    }
    stated.or(Some(fixed))
}

fn legacy_assembly_alignment(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    parameter_owners: &[DesignParameterOwner],
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
    grammar: Option<&super::assembly_v3::ScopeGrammar>,
) -> Option<DesignAssemblyAlignment> {
    use assembly::DesignAssemblyAlignmentForm;
    if design_feature_family(&scope.kind()) != Some(DesignFeatureFamily::Assemble)
        || native_stream(&scope.id).is_none()
    {
        return None;
    }
    if scope.kind() == scope::DesignFeatureKind::AsBuilt
        && matches!(
            scope.canonical_name_frame_length(),
            Some(378 | 382 | 422 | 426 | 444 | 448)
        )
        && !crate::design::assembly::wide_as_built_scope(scope)
    {
        return None;
    }
    if let Some(count) = crate::design::assembly::ownerless_as_built_owner_count(scope) {
        use crate::layout::assembly_ownerless_as_built_scope as layout;
        let start = usize::try_from(scope.byte_offset()).ok()?;
        if !stream_types
            .get(u64::from(scope.record_index))
            .is_some_and(|(guid, version)| {
                version == 1 && guid.eq_ignore_ascii_case(AS_BUILT_SCOPE_TYPE_GUID)
            })
            || bytes
                .get(start.checked_add(11)?..start.checked_add(layout::FIRST_LEADING_REFERENCE)?)
                != Some(&[0; 10])
            || [
                layout::FIRST_LEADING_REFERENCE,
                layout::SECOND_LEADING_REFERENCE,
            ]
            .into_iter()
            .any(|offset| {
                start
                    .checked_add(offset)
                    .and_then(|at| super::shared_frames::marked_record_reference(bytes, at))
                    .is_none_or(|target| target == 0)
            })
            || super::shared_frames::marked_record_reference(
                bytes,
                start
                    .checked_add(layout::JOINT_REFERENCE)?
                    .checked_add(11_usize.checked_mul(count)?)?,
            ) != scope.record_index.checked_sub(1)
        {
            return None;
        }
        let (owners, _) = located_references_at(
            bytes,
            start.checked_add(layout::ADDITIONAL_OWNER_COUNT)?,
            false,
        )
        .filter(|(owners, _)| owners.len() == count)?;
        for (ordinal, index) in owners.iter().map(|owner| owner.value).enumerate() {
            if scope
                .reference_members()
                .values()
                .filter(|value| **value == index)
                .count()
                != 1
                || !scope
                    .owners_at(index, parameter_owners)
                    .any(|owner| usize::try_from(owner.local_ordinal()).ok() == Some(ordinal))
            {
                return None;
            }
        }
    }
    if let Some((count, shift)) = crate::design::assembly::wide_placement_as_built_layout(scope) {
        use crate::layout::assembly_as_built_scope_381_403_prefix as property;
        use crate::layout::assembly_ownerless_as_built_scope as prefix;
        let start = usize::try_from(scope.byte_offset()).ok()?;
        if (shift != 0
            && (bytes
                .get(start.checked_add(property::PROPERTY_PRESENCE)?)
                .copied()
                != Some(property::PROPERTY_PRESENCE_VALUE)
                || View::u32_le_at(bytes, start.checked_add(property::PROPERTY_COUNT)?)
                    != Some(property::PROPERTY_COUNT_VALUE)))
            || super::shared_frames::marked_record_reference(
                bytes,
                start
                    .checked_add(prefix::JOINT_REFERENCE)?
                    .checked_add(11_usize.checked_mul(count)?)?
                    .checked_add(shift)?,
            ) != scope.record_index.checked_sub(1)
        {
            return None;
        }
    }
    let lanes = scope.contiguous_owners(parameter_owners)?;
    let (mut alignment, owner_count_at) = (|| {
        if let Some(shift) = compact_placement_as_built_prefix_shift(scope) {
            use crate::layout::assembly_as_built_scope_378 as frame;
            use crate::layout::assembly_as_built_scope_381_403_prefix as shifted;
            use crate::layout::assembly_operand_path_locator_reference_run as locators;
            let start = usize::try_from(scope.byte_offset()).ok()?;
            let joint = scope.record_index.checked_sub(1)?;
            let joint_reference = start
                .checked_add(frame::LOCATOR_COUNT)?
                .checked_add(locators::LEN)?
                .checked_add(shift)?;
            if shift != 0 {
                let mut property = View::over_retained(bytes);
                property.seek(start.checked_add(shifted::PROPERTY_PRESENCE)?)?;
                if property.u8()? != shifted::PROPERTY_PRESENCE_VALUE
                    || property.u32_le()? != shifted::PROPERTY_COUNT_VALUE
                {
                    return None;
                }
            }
            if !stream_types
                .get(u64::from(scope.record_index))
                .is_some_and(|(guid, version)| {
                    version == 1 && guid.eq_ignore_ascii_case(AS_BUILT_SCOPE_TYPE_GUID)
                })
                || !stream_types
                    .get(u64::from(joint))
                    .is_some_and(|(guid, version)| {
                        matches!(version, 4 | 5)
                            && guid.eq_ignore_ascii_case(
                                crate::design::decode::joint_motion::JOINT_TYPE_GUID,
                            )
                    })
                || super::shared_frames::marked_record_reference(bytes, joint_reference)
                    != Some(joint)
            {
                return None;
            }
        }
        let as_built_421 =
            crate::design::assembly::LegacyAsBuilt421Generation::for_scope(scope).is_some();
        let generation = crate::design::assembly::AssemblyScopeGeneration::for_scope(scope);
        let frame_variant = generation.operand_frame_variant();
        if frame_variant == Some(AssemblyOperandFrameVariant::LegacyClass388) {
            exact_legacy_class_388_scope(bytes, scope)?;
        }

        if as_built_421 {
            let exact = exact_legacy_as_built_421_alignment(bytes, scope, &lanes)?;
            let form = match exact_legacy_as_built_421_solved_frame(bytes, records, scope) {
                Some(solved_frame) => DesignAssemblyAlignmentForm::Solved {
                    solved_frame,
                    limits: Some(exact.limits),
                    carriers: None,
                },
                None => DesignAssemblyAlignmentForm::LimitsOnly {
                    limits: exact.limits,
                },
            };
            return DesignAssemblyAlignment::try_new(
                exact.angle,
                exact.offset,
                exact.owners,
                Some(form),
            )
            .ok()
            .map(|alignment| (alignment, None));
        }
        let (angle, offset, owners) = {
            let (alignment_start, alignment_end) = generation.alignment_lane_bounds(lanes.len())?;
            let alignment_lanes = lanes.get(alignment_start..alignment_end)?;
            let placement_ordered =
                crate::design::assembly::placement_ordered_as_built_scope(scope);
            let (angle, offset) = match alignment_lanes {
                [offset_x, offset_y, offset_z, angle] if placement_ordered => (
                    angle.evaluated_value().get(),
                    [
                        offset_x.evaluated_value().get(),
                        offset_y.evaluated_value().get(),
                        offset_z.evaluated_value().get(),
                    ],
                ),
                [angle, offset_x, offset_y, offset_z] => (
                    angle.evaluated_value().get(),
                    [
                        offset_x.evaluated_value().get(),
                        offset_y.evaluated_value().get(),
                        offset_z.evaluated_value().get(),
                    ],
                ),
                [angle, axial_offset] => (
                    angle.evaluated_value().get(),
                    [0.0, 0.0, axial_offset.evaluated_value().get()],
                ),
                [] if crate::design::assembly::rigid_as_built_scope(scope)
                    || crate::design::assembly::ownerless_as_built_scope(scope) =>
                {
                    (0.0, [0.0; 3])
                }
                _ => return None,
            };
            let mut owners = Vec::new();
            for owner in alignment_lanes {
                owners.push(Located {
                    value: owner.record_index(),
                    offset: owner.evaluated_value_offset(),
                });
            }
            let references_hold = match frame_variant {
                Some(AssemblyOperandFrameVariant::LegacyClass388) => {
                    lanes_are_of_class(&lanes, "282")
                        && references_name_lanes(scope, &CLASS_388_OWNER_REFERENCE_ORDINALS, &lanes)
                        && members_match_at(scope, 4, &owners)
                }
                Some(AssemblyOperandFrameVariant::LegacyClass383) => {
                    lanes_are_of_class(&lanes, "284")
                        && references_name_lanes(scope, &CLASS_383_OWNER_REFERENCE_ORDINALS, &lanes)
                        && members_match_at(scope, 8, &owners)
                }
                Some(AssemblyOperandFrameVariant::VariableReference) => {
                    lanes_are_of_class(&lanes, "289") && members_match_once(scope, &owners)
                }
                Some(variant) if variant.is_wide_family() => members_match_at(scope, 0, &owners),
                _ if placement_ordered => {
                    placement_ordered_owner_run(bytes, scope, &lanes, &owners)
                }
                _ => trailing_reference_members_match(scope, &owners),
            };
            if !references_hold {
                return None;
            }
            (angle, offset, owners)
        };
        let mut additional_members = Vec::new();
        let form = if scope.kind() == scope::DesignFeatureKind::AsBuilt {
            let paths = exact_assembly_operand_paths(bytes, records, scope, stream_types, grammar);
            if let Some(leading) = paths
                .as_ref()
                .filter(|_| crate::design::assembly::rigid_as_built_scope(scope))
            {
                let member_paths = super::assembly_operand_paths::exact_rigid_group_member_paths(
                    bytes,
                    records,
                    scope,
                    stream_types,
                    leading,
                )?;
                for path in member_paths {
                    let frame = super::assembly_operand_frames::exact_as_built_operand_frame(
                        bytes,
                        &path,
                        scope,
                        stream_types,
                    )?;
                    additional_members.push(assembly::DesignQualifiedAssemblyOperand {
                        frame,
                        qualifier: DesignAssemblyOperandQualifier::OccurrencePath { path },
                    });
                }
            }
            paths
                .map(|paths| {
                    DesignAssemblyAlignmentForm::try_from(AsBuiltAlignmentDraft {
                        frames: exact_as_built_operand_frames(bytes, &paths, scope, stream_types),
                        paths,
                    })
                })
                .transpose()
                .ok()?
        } else if let (Some(variant), Some(frames)) = (
            frame_variant,
            exact_assembly_operand_frames(bytes, scope, generation),
        ) {
            let direct = (variant == AssemblyOperandFrameVariant::VariableReference)
                .then(|| {
                    super::assembly_carrier_paths::exact_variable_reference_operand_qualifiers(
                        bytes, records, scope, &frames,
                    )
                })
                .flatten();
            let qualifiers = direct.or_else(|| {
                let paths = match variant {
                    AssemblyOperandFrameVariant::LegacyClass383 => {
                        exact_legacy_class_383_operand_paths(bytes, records, scope, &frames)
                    }
                    AssemblyOperandFrameVariant::LegacyClass388 => {
                        exact_legacy_class_388_operand_paths(bytes, records, scope)
                    }
                    _ => exact_assembly_operand_paths(bytes, records, scope, stream_types, grammar),
                };
                paths.map(|paths| {
                    paths.map(|path| DesignAssemblyOperandQualifier::OccurrencePath { path })
                })
            });
            Some(match qualifiers {
                Some(qualifiers) => DesignAssemblyAlignmentForm::qualified(frames, qualifiers),
                None => DesignAssemblyAlignmentForm::Frames { frames },
            })
        } else {
            None
        };
        // The wide forms store how the operand frames mate: 1 opposed, 0
        // aligned.
        let sense_at = match frame_variant {
            Some(AssemblyOperandFrameVariant::Wide) => {
                Some(crate::layout::assembly_wide_scope::FRAME_SENSE)
            }
            Some(AssemblyOperandFrameVariant::CompactWide) => {
                Some(crate::layout::assembly_compact_wide_scope::OPERAND_FLAG)
            }
            _ => None,
        };
        let frame_sense = sense_at
            .and_then(|at| usize::try_from(scope.byte_offset()).ok()?.checked_add(at))
            .and_then(|at| match bytes.get(at) {
                Some(1) => Some(assembly::DesignJointFrameSense::Opposed),
                Some(0) => Some(assembly::DesignJointFrameSense::Aligned),
                _ => None,
            });
        let owner_count_at = if crate::design::assembly::placement_ordered_as_built_scope(scope)
            || crate::design::assembly::ownerless_as_built_owner_count(scope)
                .is_some_and(|count| count != 0)
        {
            let shift = compact_placement_as_built_prefix_shift(scope)
                .or_else(|| {
                    crate::design::assembly::wide_placement_as_built_layout(scope)
                        .map(|(_, shift)| shift)
                })
                .unwrap_or_default();
            Some(
                usize::try_from(scope.byte_offset())
                    .ok()?
                    .checked_add(as_built::ADDITIONAL_OWNER_COUNT)?
                    .checked_add(shift)?,
            )
        } else {
            None
        };
        DesignAssemblyAlignment::try_new(angle, offset, owners, form)
            .and_then(|alignment| {
                alignment
                    .with_frame_sense(frame_sense)
                    .with_additional_members(additional_members)
            })
            .ok()
            .map(|alignment| (alignment, owner_count_at))
    })()?;
    if let Some(count_at) = owner_count_at {
        let mut view = View::over_retained(bytes);
        view.seek(count_at)?;
        alignment.additional_owner_run = Some(read_owner_run(&mut view, false)?);
    }
    Some(alignment)
}

#[cfg(test)]
mod tests;
