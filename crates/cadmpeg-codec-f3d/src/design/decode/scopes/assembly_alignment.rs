// SPDX-License-Identifier: Apache-2.0
//! Exact assembly alignment scopes.

use super::assembly_operand_frames::exact_as_built_operand_frames;
use super::assembly_operand_frames::exact_assembly_operand_frames;
use super::assembly_operand_paths::exact_assembly_operand_paths;
use super::legacy_operand_paths::exact_legacy_class_383_operand_paths;
use super::legacy_operand_paths::exact_legacy_class_388_operand_paths;
use super::legacy_operand_paths::exact_legacy_class_388_scope;
use super::legacy_operand_paths::CLASS_383_OWNER_REFERENCE_ORDINALS;
use super::legacy_operand_paths::CLASS_388_OWNER_REFERENCE_ORDINALS;
use crate::design::assembly::{compact_placement_as_built_prefix_shift, AS_BUILT_SCOPE_TYPE_GUID};
use crate::design::decode::assembly::exact_legacy_as_built_421_alignment;
use crate::design::decode::assembly::exact_legacy_as_built_421_solved_frame;
use crate::design::design_feature_family;
use crate::design::DesignFeatureFamily;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::{local_reference_target, TYPED_LOCAL_REFERENCE_LEN};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::assembly;
use cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyAlignment;
use cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyOperandFrame;
use cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyOperandPath;
use cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyOperandQualifier;
use cadmpeg_f3d_native::records::feature::scope;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::identity::Located;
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

pub(super) fn scope_owners<'a>(
    scope: &'a DesignParameterScope,
    owners: &'a [DesignParameterOwner],
) -> impl Iterator<Item = &'a DesignParameterOwner> {
    let stream = native_stream(&scope.id);
    owners.iter().filter(move |owner| {
        native_stream(owner.id()) == stream && owner.scope_record_index() == scope.record_index
    })
}

/// The parameter owners of `scope` in local order, when their ordinals count
/// from 0 without a gap.
pub(super) fn contiguous_scope_owners<'a>(
    scope: &'a DesignParameterScope,
    owners: &'a [DesignParameterOwner],
) -> Option<Vec<&'a DesignParameterOwner>> {
    let mut lanes = scope_owners(scope, owners).collect::<Vec<_>>();
    lanes.sort_by_key(|owner| owner.local_ordinal());
    (0_u32..)
        .zip(&lanes)
        .all(|(ordinal, owner)| owner.local_ordinal() == ordinal)
        .then_some(lanes)
}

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
    scope
        .reference_members()
        .values_in(start..start + owners.len())
        .is_some_and(|values| values.eq(owners.iter().map(|owner| &owner.value)))
}

/// Whether the reference table of `scope` names `owners` contiguously at one
/// place only.
fn members_match_once(scope: &DesignParameterScope, owners: &[Located<u32>]) -> bool {
    sole((0..scope.reference_members().len()).filter(|&at| members_match_at(scope, at, owners)))
        .is_some()
}

/// The run of `count` owner references that follows its u32 count.
pub(super) fn read_owner_run(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    count: Located<u32>,
    stride: usize,
) -> Result<Option<assembly::DesignAssemblyOwnerRun>, CodecError> {
    let Some((start, len)) = usize::try_from(count.offset)
        .ok()
        .and_then(|at| at.checked_add(size_of::<u32>()))
        .zip(usize::try_from(count.value).ok())
        .filter(|(start, len)| {
            len.checked_mul(stride)
                .is_some_and(|span| span <= bytes.len().saturating_sub(*start))
        })
    else {
        return Ok(None);
    };
    let mut references = ctx.alloc_filled(
        len,
        Located {
            value: 0,
            offset: 0,
        },
        "decode F3D assembly additional-owner references",
    )?;
    for (ordinal, reference) in references.iter_mut().enumerate() {
        let at = start + ordinal * stride;
        let Some(value) = local_reference_target(bytes, at, stride == TYPED_LOCAL_REFERENCE_LEN)
        else {
            return Ok(None);
        };
        *reference = Located {
            value,
            offset: u64_from_index(at),
        };
    }
    Ok(Some(assembly::DesignAssemblyOwnerRun { count, references }))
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
    let stored = View::u32_le_at(bytes, start + as_built::ADDITIONAL_OWNER_COUNT + shift);
    let additional_owners = lanes.get(4..).unwrap_or_default();
    let table = scope.reference_members();
    let compact = compact_shift.is_some();
    let unextended_positions_hold = compact || count != 0 || members_match_at(scope, 5, owners);
    unextended_positions_hold
        && stored.and_then(|stored| usize::try_from(stored).ok()) == Some(count)
        && (compact || table.len() == 9 + count)
        && additional_owners.len() == count
        && additional_owners
            .iter()
            .enumerate()
            .all(|(ordinal, owner)| {
                super::shared_frames::marked_record_reference(
                    bytes,
                    start + as_built::ADDITIONAL_OWNER_REFERENCES + shift + 11 * ordinal,
                ) == Some(owner.record_index())
                    && table.values().any(|value| *value == owner.record_index())
            })
        && members_match_once(scope, owners)
}

pub(super) fn exact_assembly_alignment_with_types(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    parameter_owners: &[DesignParameterOwner],
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
    grammar: Option<&super::assembly_v3::ScopeGrammar>,
) -> Result<Option<DesignAssemblyAlignment>, CodecError> {
    use super::assembly_v3;
    let stated = match grammar {
        Some(grammar) => assembly_v3::alignment(
            ctx,
            bytes,
            records,
            scope,
            parameter_owners,
            stream_types,
            grammar,
        )?,
        None => None,
    };
    let registered = assembly_v3::registered(scope, stream_types);
    if registered && assembly_v3::version(scope, stream_types) == Some(5)
        || stated
            .as_ref()
            .is_some_and(|alignment| alignment.paths_place_occurrences)
    {
        return Ok(stated);
    }
    let Some(mut fixed) = legacy_assembly_alignment(
        ctx,
        bytes,
        records,
        scope,
        parameter_owners,
        stream_types,
        grammar,
    )?
    else {
        return Ok(stated);
    };
    let skips_index = registered
        && fixed.operand_path_refs().is_some_and(|paths| {
            paths.into_iter().any(|path| {
                crate::design::assembly::path_has_wrapper_gap(scope, path, stream_types)
            })
        });
    eprintln!(
        "TMPDUAL version {:?} len {} class {}/{} grammar {} stated {:?} fixed {:?} gap {}",
        assembly_v3::version(scope, stream_types),
        scope.frame_length(),
        scope.class_tag.as_str(),
        scope.paired_class_tag.as_str(),
        grammar.is_some(),
        stated
            .as_ref()
            .map(|a| (a.operand_path_refs().is_some(), a.frame_sense)),
        (
            fixed.operand_path_refs().is_some(),
            fixed.form.is_some(),
            fixed.frame_sense
        ),
        skips_index
    );
    if !skips_index {
        return Ok(Some(fixed));
    }
    Ok(stated.or_else(|| {
        fixed.form = fixed
            .operand_frames()
            .map(|frames| assembly::DesignAssemblyAlignmentForm::Frames { frames });
        Some(fixed)
    }))
}

fn legacy_assembly_alignment(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    parameter_owners: &[DesignParameterOwner],
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
    grammar: Option<&super::assembly_v3::ScopeGrammar>,
) -> Result<Option<DesignAssemblyAlignment>, CodecError> {
    use assembly::DesignAssemblyAlignmentForm;
    if design_feature_family(&scope.kind()) != Some(DesignFeatureFamily::Assemble)
        || native_stream(&scope.id).is_none()
    {
        return Ok(None);
    }
    if scope.kind() == scope::DesignFeatureKind::AsBuilt
        && matches!(
            scope.canonical_name_frame_length(),
            Some(378 | 382 | 422 | 426 | 444 | 448)
        )
        && !crate::design::assembly::wide_as_built_scope(scope)
    {
        return Ok(None);
    }
    if let Some(count) = crate::design::assembly::ownerless_as_built_owner_count(scope) {
        use crate::layout::assembly_ownerless_as_built_scope as layout;
        let Some(start) = usize::try_from(scope.byte_offset()).ok() else {
            return Ok(None);
        };
        if !stream_types
            .get(u64::from(scope.record_index))
            .is_some_and(|(guid, version)| {
                version == 1 && guid.eq_ignore_ascii_case(AS_BUILT_SCOPE_TYPE_GUID)
            })
            || bytes.get(start + 11..start + layout::FIRST_LEADING_REFERENCE) != Some(&[0; 10])
            || [
                layout::FIRST_LEADING_REFERENCE,
                layout::SECOND_LEADING_REFERENCE,
            ]
            .into_iter()
            .any(|offset| {
                super::shared_frames::marked_record_reference(bytes, start + offset)
                    .is_none_or(|target| target == 0)
            })
            || View::u32_le_at(bytes, start + layout::ADDITIONAL_OWNER_COUNT)
                .and_then(|v| usize::try_from(v).ok())
                != Some(count)
            || super::shared_frames::marked_record_reference(
                bytes,
                start + layout::JOINT_REFERENCE + 11 * count,
            ) != scope.record_index.checked_sub(1)
        {
            return Ok(None);
        }
        for ordinal in 0..count {
            let Some(index) = super::shared_frames::marked_record_reference(
                bytes,
                start + layout::ADDITIONAL_OWNER_COUNT + 4 + 11 * ordinal,
            ) else {
                return Ok(None);
            };
            if scope
                .reference_members()
                .values()
                .filter(|value| **value == index)
                .count()
                != 1
                || !scope_owners(scope, parameter_owners).any(|owner| {
                    usize::try_from(owner.local_ordinal()).ok() == Some(ordinal)
                        && owner.record_index() == index
                })
            {
                return Ok(None);
            }
        }
    }
    if let Some((count, shift)) = crate::design::assembly::wide_placement_as_built_layout(scope) {
        use crate::layout::assembly_as_built_scope_381_403_prefix as property;
        use crate::layout::assembly_ownerless_as_built_scope as prefix;
        let Some(start) = usize::try_from(scope.byte_offset()).ok() else {
            return Ok(None);
        };
        if (shift != 0
            && (bytes.get(start + property::PROPERTY_PRESENCE).copied()
                != Some(property::PROPERTY_PRESENCE_VALUE)
                || View::u32_le_at(bytes, start + property::PROPERTY_COUNT)
                    != Some(property::PROPERTY_COUNT_VALUE)))
            || super::shared_frames::marked_record_reference(
                bytes,
                start + prefix::JOINT_REFERENCE + 11 * count + shift,
            ) != scope.record_index.checked_sub(1)
        {
            return Ok(None);
        }
    }
    let Some(lanes) = contiguous_scope_owners(scope, parameter_owners) else {
        return Ok(None);
    };
    let Some((mut alignment, owner_count)) = (|| {
        if let Some(shift) = compact_placement_as_built_prefix_shift(scope) {
            use crate::layout::assembly_as_built_scope_378 as frame;
            use crate::layout::assembly_as_built_scope_381_403_prefix as shifted;
            use crate::layout::assembly_operand_path_locator_reference_run as locators;
            let start = usize::try_from(scope.byte_offset()).ok()?;
            let joint = scope.record_index.checked_sub(1)?;
            let joint_reference =
                start.checked_add(frame::LOCATOR_COUNT + locators::LEN + shift)?;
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
        let as_built_421 = crate::design::assembly::legacy_as_built_421_generation(
            scope.frame_length(),
            scope.class_tag.as_str(),
            scope.paired_class_tag.as_str(),
        )
        .is_some();
        let legacy_class_383 = crate::design::assembly::legacy_class_383_258_scope(
            scope.frame_length(),
            scope.class_tag.as_str(),
            scope.paired_class_tag.as_str(),
        );
        let generation = crate::design::assembly::AssemblyScopeGeneration::for_scope(scope);
        let legacy_class_388 = matches!(
            generation.operand_frame_variant(),
            Some(crate::design::assembly::AssemblyOperandFrameVariant::LegacyClass388)
        );
        if legacy_class_388 {
            exact_legacy_class_388_scope(bytes, scope)?;
        }

        if as_built_421 {
            let exact = exact_legacy_as_built_421_alignment(bytes, scope, &lanes)?;
            let form = match exact_legacy_as_built_421_solved_frame(bytes, records, scope) {
                Some(solved_frame) => DesignAssemblyAlignmentForm::SolvedOnly {
                    solved_frame,
                    limits: Some(exact.limits),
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
        let (angle, offset, owners) =
            {
                if matches!(scope.frame_length(), 671 | 744 | 748)
                    && generation.operand_frame_variant().is_none()
                {
                    return None;
                }
                if matches!(scope.frame_length(), 422 | 444)
                    && scope.kind()
                        != cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::AsBuilt
                {
                    return None;
                }
                let (alignment_start, alignment_end) =
                    generation.alignment_lane_bounds(lanes.len())?;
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
                if legacy_class_388 {
                    let owner_reference_order_matches = CLASS_388_OWNER_REFERENCE_ORDINALS
                        .into_iter()
                        .zip(lanes.iter())
                        .all(|(scope_ordinal, owner)| {
                            scope.reference_members().values().nth(scope_ordinal)
                                == Some(&owner.record_index())
                        });
                    if lanes.iter().any(|owner| {
                        owner.class_tag().as_str() != "282" || owner.frame_length() != 103
                    }) || !owner_reference_order_matches
                        || !members_match_at(scope, 4, &owners)
                    {
                        return None;
                    }
                } else if legacy_class_383 {
                    let owner_reference_order_matches = CLASS_383_OWNER_REFERENCE_ORDINALS
                        .into_iter()
                        .zip(lanes.iter())
                        .all(|(scope_ordinal, owner)| {
                            scope.reference_members().values().nth(scope_ordinal)
                                == Some(&owner.record_index())
                        });
                    if lanes.iter().any(|owner| {
                        owner.class_tag().as_str() != "284" || owner.frame_length() != 103
                    }) || !owner_reference_order_matches
                        || !members_match_at(scope, 8, &owners)
                    {
                        return None;
                    }
                } else if !placement_ordered
                    && !crate::design::assembly::rigid_as_built_scope(scope)
                    && crate::design::assembly::variable_reference_assembly_generation(
                        scope.class_tag.as_str(),
                        scope.paired_class_tag.as_str(),
                    )
                {
                    if lanes.iter().any(|owner| {
                        owner.class_tag().as_str() != "289" || owner.frame_length() != 103
                    }) || !members_match_once(scope, &owners)
                    {
                        return None;
                    }
                } else if generation.operand_frame_variant().is_some_and(
                    crate::design::assembly::AssemblyOperandFrameVariant::is_wide_family,
                ) {
                    if !members_match_at(scope, 0, &owners) {
                        return None;
                    }
                } else if placement_ordered {
                    if !placement_ordered_owner_run(bytes, scope, &lanes, &owners) {
                        return None;
                    }
                } else if !trailing_reference_members_match(scope, &owners) {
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
        } else if let Some(frames) = exact_assembly_operand_frames(bytes, scope) {
            let qualifiers = if legacy_class_383 {
                let paths = exact_legacy_class_383_operand_paths(bytes, records, scope, &frames);
                paths.map(|paths| {
                    paths.map(|path| DesignAssemblyOperandQualifier::OccurrencePath { path })
                })
            } else if legacy_class_388 {
                let paths = exact_legacy_class_388_operand_paths(bytes, records, scope);
                paths.map(|paths| {
                    paths.map(|path| DesignAssemblyOperandQualifier::OccurrencePath { path })
                })
            } else if !crate::design::assembly::rigid_as_built_scope(scope)
                && crate::design::assembly::variable_reference_assembly_generation(
                    scope.class_tag.as_str(),
                    scope.paired_class_tag.as_str(),
                )
            {
                let direct =
                    super::assembly_carrier_paths::exact_variable_reference_operand_qualifiers(
                        bytes, records, scope, &frames,
                    );
                if direct.is_some() {
                    direct
                } else {
                    let paths =
                        exact_assembly_operand_paths(bytes, records, scope, stream_types, grammar);
                    paths.map(|paths| {
                        paths.map(|path| DesignAssemblyOperandQualifier::OccurrencePath { path })
                    })
                }
            } else {
                let paths =
                    exact_assembly_operand_paths(bytes, records, scope, stream_types, grammar);
                paths.map(|paths| {
                    paths.map(|path| DesignAssemblyOperandQualifier::OccurrencePath { path })
                })
            };
            Some(match qualifiers {
                Some(qualifiers) => DesignAssemblyAlignmentForm::qualified(frames, qualifiers),
                None => DesignAssemblyAlignmentForm::Frames { frames },
            })
        } else {
            None
        };
        // The wide forms store how the operand frames mate: 1 opposed, 0
        // aligned.
        let sense_at = match generation.operand_frame_variant() {
            Some(crate::design::assembly::AssemblyOperandFrameVariant::Wide) => {
                Some(crate::layout::assembly_wide_scope::FRAME_SENSE)
            }
            Some(crate::design::assembly::AssemblyOperandFrameVariant::CompactWide) => {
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
        let owner_count = if crate::design::assembly::placement_ordered_as_built_scope(scope)
            || crate::design::assembly::ownerless_as_built_owner_count(scope)
                .is_some_and(|count| count != 0)
        {
            let shift = compact_placement_as_built_prefix_shift(scope)
                .or_else(|| {
                    crate::design::assembly::wide_placement_as_built_layout(scope)
                        .map(|(_, shift)| shift)
                })
                .unwrap_or_default();
            let at = usize::try_from(scope.byte_offset()).ok()?
                + as_built::ADDITIONAL_OWNER_COUNT
                + shift;
            Some(Located {
                value: View::u32_le_at(bytes, at)?,
                offset: u64_from_index(at),
            })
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
            .map(|alignment| (alignment, owner_count))
    })() else {
        return Ok(None);
    };
    if let Some(count) = owner_count {
        let run = read_owner_run(ctx, bytes, count, 11)?;
        if run.is_none() {
            return Ok(None);
        }
        alignment.additional_owner_run = run;
    }
    Ok(Some(alignment))
}
