// SPDX-License-Identifier: Apache-2.0
//! Exact assembly alignment scopes.

use super::assembly_operand_frames::exact_as_built_operand_frames;
use super::assembly_operand_frames::exact_assembly_operand_frames;
use super::assembly_operand_paths::exact_assembly_operand_paths;
use super::assembly_v3::separate_joint::{JointClaims, Sources};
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
use crate::ids::native_stream;
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::assembly;
use crate::records::feature::assembly::DesignAssemblyAlignment;
use crate::records::feature::assembly::DesignAssemblyOperandFrame;
use crate::records::feature::assembly::DesignAssemblyOperandPath;
use crate::records::feature::assembly::DesignAssemblyOperandQualifier;
use crate::records::feature::scope;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::parameters::DesignParameterOwner;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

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

/// [`exact_assembly_alignment_with_types`] without the stream's record types.
#[cfg(test)]
pub(super) fn exact_assembly_alignment(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    parameter_owners: &[DesignParameterOwner],
) -> Result<Option<DesignAssemblyAlignment>, CodecError> {
    crate::test_support::with_decode_context(|ctx| {
        exact_assembly_alignment_with_types(
            ctx,
            bytes,
            records,
            scope,
            parameter_owners,
            &std::collections::HashMap::new(),
        )
    })
}

use crate::layout::assembly_as_built_scope_owner_run as as_built;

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
    owners: &[crate::records::identity::Located<u32>],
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
    let unextended_positions_hold = compact
        || count != 0
        || table
            .values_in(5..9)
            .is_some_and(|values| values.eq(owners.iter().map(|owner| &owner.value)));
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
        && (0..table.len())
            .filter(|&at| {
                table
                    .values_in(at..at + owners.len())
                    .is_some_and(|values| values.eq(owners.iter().map(|owner| &owner.value)))
            })
            .count()
            == 1
}

/// [`assembly_alignment`] without its losses.
#[cfg(test)]
pub(super) fn exact_assembly_alignment_with_types(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    parameter_owners: &[DesignParameterOwner],
    stream_types: &super::assembly_operand_paths::StreamTypes<'_>,
) -> Result<Option<DesignAssemblyAlignment>, CodecError> {
    let claims = JointClaims::new();
    assembly_alignment(
        ctx,
        &Sources {
            bytes,
            records,
            types: stream_types,
            owners: parameter_owners,
            occurrences: &[],
        },
        scope,
        || &claims,
        &mut Vec::new(),
    )
}

/// The alignment of an assembly scope. The record types of `sources` admit
/// typed operand-path records and select the grammar of a registered
/// `Assemble` scope. `claims` gives the scopes that claim the joint records of
/// the stream. `losses` receives the values of a version-3 scope that its
/// grammar does not confirm.
pub(super) fn assembly_alignment<'c>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    sources: &Sources<'_>,
    scope: &DesignParameterScope,
    claims: impl FnOnce() -> &'c JointClaims,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Option<DesignAssemblyAlignment>, CodecError> {
    let Sources {
        bytes,
        records,
        types,
        owners,
        ..
    } = *sources;
    let version = types
        .get(&u64::from(scope.record_index))
        .filter(|(guid, _)| guid.eq_ignore_ascii_case(super::assembly_v3::TYPE_GUID))
        .map(|(_, version)| *version);
    let by_version = || super::assembly_v3::alignment(ctx, bytes, records, scope, owners, types);
    let by_span = || legacy_assembly_alignment(bytes, records, scope, owners, types);
    match version {
        Some(5) => by_version(),
        Some(3) if scope.kind() == scope::DesignFeatureKind::Assemble => {
            let mut stated = by_version()?;
            if let Some(stated) = &mut stated {
                super::assembly_v3::separate_joint::bind(sources, scope, stated, claims)?;
            }
            Ok(match by_span()? {
                Some(fixed) => Some(with_fixed_layout(sources, scope, stated, fixed, losses)),
                None => stated,
            })
        }
        _ => {
            let existing = by_span()?;
            if existing.is_some() {
                return Ok(existing);
            }
            by_version()
        }
    }
}

/// The alignment of a version-3 scope that a fixed layout reads as `fixed`.
/// The values of the version-3 grammar, `stated`, come first, but the operands
/// are those of the fixed layout. Where the two differ, the joint record at
/// another index stays unbound, and the losses name what the operands assume.
fn with_fixed_layout(
    sources: &Sources<'_>,
    scope: &DesignParameterScope,
    stated: Option<DesignAssemblyAlignment>,
    mut fixed: DesignAssemblyAlignment,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> DesignAssemblyAlignment {
    // A fixed layout does not state the operands of a path whose wrapper skips
    // an index.
    if super::assembly_v3::has_wrapper_gap(scope, &fixed, sources.types) {
        fixed.form = fixed
            .operand_frames()
            .map(|frames| assembly::DesignAssemblyAlignmentForm::Frames { frames });
    }
    if let Some(mut stated) = stated {
        if !is_qualified(&fixed) {
            return stated;
        }
        let replaced = stated.form != fixed.form;
        if replaced {
            stated.form.clone_from(&fixed.form);
            stated.joint_reference = None;
        }
        stated.paths_place_occurrences = true;
        if super::assembly_v3::valid_alignment(scope, &stated, sources.types, sources.owners) {
            if replaced {
                losses.extend(super::assembly_v3::assumed_operand_paths(
                    sources.bytes,
                    scope,
                    sources.types,
                ));
            }
            return stated;
        }
    }
    losses.push(super::assembly_v3::unread_scope_grammar(scope));
    fixed
}

fn is_qualified(alignment: &DesignAssemblyAlignment) -> bool {
    matches!(
        alignment.form,
        Some(assembly::DesignAssemblyAlignmentForm::Qualified(_))
    )
}

fn legacy_assembly_alignment(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    parameter_owners: &[DesignParameterOwner],
    stream_types: &super::assembly_operand_paths::StreamTypes<'_>,
) -> Result<Option<DesignAssemblyAlignment>, CodecError> {
    use assembly::DesignAssemblyAlignmentForm;
    if design_feature_family(&scope.kind()) != Some(DesignFeatureFamily::Assemble) {
        return Ok(None);
    }
    let Some(stream) = native_stream(&scope.id) else {
        return Ok(None);
    };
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
            .get(&u64::from(scope.record_index))
            .is_some_and(|(guid, version)| {
                *version == 1 && guid.eq_ignore_ascii_case(AS_BUILT_SCOPE_TYPE_GUID)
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
                || !parameter_owners.iter().any(|owner| {
                    native_stream(owner.id()) == Some(stream)
                        && owner.scope_record_index() == scope.record_index
                        && usize::try_from(owner.local_ordinal()).ok() == Some(ordinal)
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
    let matching = |owner: &&DesignParameterOwner| {
        native_stream(owner.id()) == Some(stream)
            && owner.scope_record_index() == scope.record_index
    };

    let mut lanes = Vec::new();
    lanes.extend(parameter_owners.iter().filter(matching));
    lanes.sort_by(|left, right| {
        let left_key = {
            let owner = left;
            owner.local_ordinal()
        };
        let right_key = {
            let owner = right;
            owner.local_ordinal()
        };
        left_key.cmp(&right_key)
    });
    (|| -> Option<Result<DesignAssemblyAlignment, CodecError>> {
        if let Some(shift) = compact_placement_as_built_prefix_shift(scope) {
            use crate::layout::assembly_as_built_scope_378 as frame;
            use crate::layout::assembly_as_built_scope_381_403_prefix as shifted;
            use crate::layout::assembly_operand_path_locator_reference_run as locators;
            let start = usize::try_from(scope.byte_offset()).ok()?;
            let joint = scope.record_index.checked_sub(1)?;
            let joint_reference = start.checked_add(frame::LOCATOR_COUNT + locators::LEN + shift)?;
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
                .get(&u64::from(scope.record_index))
                .is_some_and(|(guid, version)| {
                    *version == 1 && guid.eq_ignore_ascii_case(AS_BUILT_SCOPE_TYPE_GUID)
                })
                || !stream_types
                    .get(&u64::from(joint))
                    .is_some_and(|(guid, version)| {
                        matches!(*version, 4 | 5)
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
        if lanes
            .iter()
            .enumerate()
            .any(|(ordinal, owner)| u32::try_from(ordinal) != Ok(owner.local_ordinal()))
        {
            return None;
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
            .map(Ok);
        }
        let (angle, offset, owners) = {
            if matches!(scope.frame_length(), 671 | 744 | 748)
                && generation.operand_frame_variant().is_none()
            {
                return None;
            }
            // Only an `As-built` scope has the additional-owner run.
            if matches!(scope.frame_length(), 422 | 444)
                && scope.kind() != crate::records::feature::scope::DesignFeatureKind::AsBuilt
            {
                return None;
            }
            let (alignment_start, alignment_end) = generation.alignment_lane_bounds(lanes.len())?;
            let alignment_lanes = lanes.get(alignment_start..alignment_end)?;
            let placement_ordered = crate::design::assembly::placement_ordered_as_built_scope(scope);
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
                // A rigid as-built joint has no alignment owners.
                [] if crate::design::assembly::rigid_as_built_scope(scope)
                    || crate::design::assembly::ownerless_as_built_scope(scope) =>
                {
                    (0.0, [0.0; 3])
                }
                _ => return None,
            };
            // Both supported alignment lanes use one fixed four-owner allocation.
            let mut owners = Vec::new();
            for owner in alignment_lanes {
                owners.push(crate::records::identity::Located {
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
                if lanes
                    .iter()
                    .any(|owner| owner.class_tag().as_str() != "282" || owner.frame_length() != 103)
                    || !owner_reference_order_matches
                    || !scope
                        .reference_members()
                        .values()
                        .skip(4)
                        .take(4)
                        .eq(owners.iter().map(|owner| &owner.value))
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
                if lanes
                    .iter()
                    .any(|owner| owner.class_tag().as_str() != "284" || owner.frame_length() != 103)
                    || !owner_reference_order_matches
                    || !scope
                        .reference_members()
                        .values()
                        .skip(8)
                        .take(4)
                        .eq(owners.iter().map(|owner| &owner.value))
                {
                    return None;
                }
            } else if !placement_ordered
                && !crate::design::assembly::rigid_as_built_scope(scope)
                && crate::design::assembly::variable_reference_assembly_generation(
                scope.class_tag.as_str(),
                scope.paired_class_tag.as_str(),
            ) {
                if lanes
                    .iter()
                    .any(|owner| owner.class_tag().as_str() != "289" || owner.frame_length() != 103)
                    || (0..scope.reference_members().len())
                        .filter(|&start| {
                            scope
                                .reference_members()
                                .values_in(start..start + owners.len())
                                .is_some_and(|values| {
                                    values.eq(owners.iter().map(|owner| &owner.value))
                                })
                        })
                        .count()
                        != 1
                {
                    return None;
                }
            } else if generation
                .operand_frame_variant()
                .is_some_and(crate::design::assembly::AssemblyOperandFrameVariant::is_wide_family)
            {
                // The wide scope lists its four owners first in its reference table.
                if !scope
                    .reference_members()
                    .values()
                    .take(owners.len())
                    .eq(owners.iter().map(|owner| &owner.value))
                {
                    return None;
                }
            } else if placement_ordered {
                if !placement_ordered_owner_run(bytes, scope, &lanes, &owners) {
                    return None;
                }
            } else if !scope
                .reference_members()
                .values()
                .rev()
                .take(owners.len())
                .eq(owners.iter().map(|owner| &owner.value).rev())
            {
                return None;
            }
            (angle, offset, owners)
        };
        let mut additional_members = Vec::new();
        let form = if scope.kind() == scope::DesignFeatureKind::AsBuilt {
            let paths = match exact_assembly_operand_paths(bytes, records, scope, stream_types) {
                Ok(paths) => paths,
                Err(error) => return Some(Err(error)),
            };
            // A rigid group's members after its first two tie to its first.
            if let Some(leading) = paths.as_ref().filter(|_| {
                crate::design::assembly::rigid_as_built_scope(scope)
            }) {
                let member_paths = match super::assembly_operand_paths::exact_rigid_group_member_paths(
                    bytes,
                    records,
                    scope,
                    stream_types,
                    leading,
                ) {
                    Ok(member_paths) => member_paths?,
                    Err(error) => return Some(Err(error)),
                };
                for path in member_paths {
                    let frame = super::assembly_operand_frames::exact_as_built_operand_frame(
                        bytes, &path, scope, stream_types,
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
                        frames: exact_as_built_operand_frames(
                            bytes,
                            &paths,
                            scope,
                            stream_types,
                        ),
                        paths,
                    })
                })
                .transpose()
                .ok()?
        } else if let Some(frames) = exact_assembly_operand_frames(bytes, scope) {
            let qualifiers = if legacy_class_383 {
                let paths = match exact_legacy_class_383_operand_paths(bytes, records, scope, &frames) {
                    Ok(paths) => paths,
                    Err(error) => return Some(Err(error)),
                };
                paths.map(|paths| paths.map(|path| DesignAssemblyOperandQualifier::OccurrencePath { path }))
            } else if legacy_class_388 {
                let paths = match exact_legacy_class_388_operand_paths(bytes, records, scope) {
                    Ok(paths) => paths,
                    Err(error) => return Some(Err(error)),
                };
                paths.map(|paths| {
                    paths.map(|path| DesignAssemblyOperandQualifier::OccurrencePath { path })
                })
            } else if !crate::design::assembly::rigid_as_built_scope(scope)
                && crate::design::assembly::variable_reference_assembly_generation(
                scope.class_tag.as_str(),
                scope.paired_class_tag.as_str(),
            ) {
                let direct = match super::assembly_carrier_paths::exact_variable_reference_operand_qualifiers(bytes, records, scope, &frames) {
                    Ok(value) => value,
                    Err(error) => return Some(Err(error)),
                };
                if direct.is_some() {
                    direct
                } else {
                    let paths = match exact_assembly_operand_paths(bytes, records, scope, stream_types) {
                        Ok(paths) => paths,
                        Err(error) => return Some(Err(error)),
                    };
                    paths.map(|paths| {
                        paths.map(|path| DesignAssemblyOperandQualifier::OccurrencePath { path })
                    })
                }
            } else {
                let paths = match exact_assembly_operand_paths(bytes, records, scope, stream_types) {
                    Ok(paths) => paths,
                    Err(error) => return Some(Err(error)),
                };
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
        let additional_owner_run = if crate::design::assembly::placement_ordered_as_built_scope(scope)
            || crate::design::assembly::ownerless_as_built_owner_count(scope).is_some_and(|count| count != 0) {
            let start = usize::try_from(scope.byte_offset()).ok()?;
            let shift = compact_placement_as_built_prefix_shift(scope).or_else(|| crate::design::assembly::wide_placement_as_built_layout(scope).map(|(_, shift)| shift)).unwrap_or_default();
            let count_at = start + as_built::ADDITIONAL_OWNER_COUNT + shift;
            let count = View::u32_le_at(bytes, count_at)?;
            let references = (0..usize::try_from(count).ok()?).map(|ordinal| {
                let at = start + as_built::ADDITIONAL_OWNER_REFERENCES + shift + 11 * ordinal;
                Some(crate::records::identity::Located {
                    value: super::shared_frames::marked_record_reference(bytes, at)?,
                    offset: cadmpeg_core::decode::u64_from_index(at),
                })
            }).collect::<Option<Vec<_>>>()?;
            Some(assembly::DesignAssemblyOwnerRun {
                count: crate::records::identity::Located {
                    value: count,
                    offset: cadmpeg_core::decode::u64_from_index(count_at),
                },
                references,
            })
        } else {
            None
        };
        DesignAssemblyAlignment::try_new(angle, offset, owners, form)
            .and_then(|mut alignment| {
                alignment.additional_owner_run = additional_owner_run;
                alignment
                    .with_frame_sense(frame_sense)
                    .with_additional_members(additional_members)
            })
            .ok()
            .map(Ok)
    })()
    .transpose()
}
