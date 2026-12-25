// SPDX-License-Identifier: Apache-2.0
//! Exact mirror scopes and mirror construction binding.

use crate::bytes::lp_ascii_filtered_view;
use crate::bytes::lp_utf16_bounded;

use crate::container::ContainerScan;
use crate::design::decode::meta::stream_types_by_entity;
use crate::design::decode::operands::entity_selections::selection_plane_frame;
use crate::design::decode::operands::face_operand_frames::parse_face_operand;
use crate::design::decode::scopes::shared_frames::{located_flag, marked_record_reference};
use crate::metastream::{next_indexed_record_offset, IndexedRecordOffsets};

use crate::design::design_feature_family;
use crate::design::DesignFeatureFamily;
use crate::ids::native_stream;
use crate::layout::design_mirror_scope_class441_count_owner as mirror_441_count;
use crate::layout::mirror_settings_prefix as settings_prefix;
use crate::records::decal::DesignRecordHeader;
use crate::records::entity_header::SegmentType;
use crate::records::feature::mirror;
use crate::records::feature::mirror::{DesignMirrorConstruction, MIRROR_SETTINGS_TYPE};
use crate::records::feature::scope;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::identity::Located;
use crate::records::parameters::DesignParameterOwner;
use crate::records::recipes::ConstructionRecipe;
use crate::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::PositiveReal;
use std::collections::HashMap;

/// Parse the class-441 Mirror count owner carried outside the ordinary owner
/// arena.
///
/// The scope's fourth reference names a class-426 frame paired with class 267.
/// Its exact compact scalar envelope carries count two and has no decoded
/// Design-parameter backlink.
fn exact_legacy_mirror_scope_count(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
) -> Option<(u32, u64)> {
    if (scope.class_tag.as_str(), scope.paired_class_tag.as_str()) != ("441", "267") {
        return None;
    }
    let count_record_index = *scope.reference_members().values().nth(3)?;
    let [start, paired] = records.offsets(count_record_index) else {
        return None;
    };
    if paired.checked_sub(*start)? != mirror_441_count::LEN {
        return None;
    }
    let (paired_class_tag, paired_after_tag) =
        lp_ascii_filtered_view(bytes, *paired, 0..=2000, u8::is_ascii_graphic)?;
    if paired_class_tag != "267"
        || paired_after_tag != paired.checked_add(7)?
        || View::u32_le_at(bytes, paired_after_tag) != Some(count_record_index)
    {
        return None;
    }
    let frame = bytes.get(*start..*paired)?;
    let owner = crate::design::decode::parameters::parse_parameter_owner(frame)?;
    if owner.class_tag.as_str() != "426"
        || owner.record_index != count_record_index
        || owner.scope_record_index != scope.record_index
        || owner.local_ordinal != mirror_441_count::LOCAL_ORDINAL_VALUE
        || owner.owned_ordinal != mirror_441_count::OWNED_ORDINAL_VALUE
        || owner.evaluated_value.get() != f64::from(mirror_441_count::COUNT_VALUE)
        || owner.frame_length != u64::try_from(mirror_441_count::LEN).ok()?
        || owner.parameter_record_index != count_record_index.checked_add(2)?
        || owner.companion_record_index != count_record_index.checked_add(1)?
        || owner.evaluated_value_offset
            != crate::design::decode::parameters::FrameRelative(
                i128::try_from(mirror_441_count::COUNT).ok()?,
            )
    {
        return None;
    }
    Some((
        count_record_index,
        owner
            .evaluated_value_offset
            .absolute(u64::try_from(*start).ok()?)?,
    ))
}

/// The seed group among the construction groups of one Mirror scope.
fn mirror_seed_group<'a>(
    kind: &crate::records::feature::scope::DesignFeatureKind,
    scope_groups: &[&'a crate::records::topology::construction::DesignConstructionOperandGroup],
) -> UniqueMatch<&'a crate::records::topology::construction::DesignConstructionOperandGroup> {
    match unique_match(scope_groups.iter().copied().filter(|group| {
        matches!(
            group.role(),
            DesignOperandRole::BODIES_A | DesignOperandRole::BODIES_B
        ) && !group.members().is_empty()
    })) {
        UniqueMatch::Zero => unique_match(
            scope_groups
                .iter()
                .copied()
                .filter(|group| crate::design::is_pattern_face_seed_group(kind, group)),
        ),
        role_groups => role_groups,
    }
}

/// Count matching records without retaining the input-sized run.
enum UniqueMatch<T> {
    Zero,
    One(T),
    Many,
}

fn unique_match<I: Iterator>(mut items: I) -> UniqueMatch<I::Item> {
    match (items.next(), items.next()) {
        (None, _) => UniqueMatch::Zero,
        (Some(item), None) => UniqueMatch::One(item),
        (Some(_), Some(_)) => UniqueMatch::Many,
    }
}

/// Join a Mirror scope's two operand groups and fixed parameters with either a
/// referenced `WorkPlane` or a persistent plane-face selection.
pub(crate) fn bind_mirror_constructions(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    scopes: &mut [DesignParameterScope],
    groups: &[crate::records::topology::construction::DesignConstructionOperandGroup],
    (headers, types): (&[DesignRecordHeader], &[SegmentType]),
    owners: &[DesignParameterOwner],
    recipes: &[ConstructionRecipe],
) -> Result<(), CodecError> {
    let mut headers_by_record = HashMap::new();
    for header in headers {
        let Some(stream) = native_stream(&header.id) else {
            continue;
        };
        let key = (stream, header.record_index);
        headers_by_record.insert(key, header);
    }
    let mut types_by_stream = HashMap::new();
    for index in 0..scopes.len() {
        if design_feature_family(&scopes[index].kind()) != Some(DesignFeatureFamily::Mirror) {
            continue;
        }
        let Some(stream) = native_stream(&scopes[index].id) else {
            continue;
        };
        let stream = stream.to_owned();
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, &stream)
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        let scope_record_index = scopes[index].record_index;
        let scope_groups = || {
            groups.iter().filter(|group| {
                native_stream(&group.id) == Some(stream.as_str())
                    && group.scope_record_index == scope_record_index
            })
        };
        let seed_groups =
            mirror_seed_group(&scopes[index].kind(), &scope_groups().collect::<Vec<_>>());
        let plane_groups = unique_match(groups.iter().filter(|group| {
            native_stream(&group.id) == Some(stream.as_str())
                && group.scope_record_index == scope_record_index
                && group.role() == DesignOperandRole::ROLE_0X5
        }));
        let (UniqueMatch::One(seed_group), UniqueMatch::One(plane_group)) =
            (seed_groups, plane_groups)
        else {
            continue;
        };
        let [Located {
            value: plane_member,
            ..
        }] = plane_group.members()
        else {
            continue;
        };
        let Some(plane_header) = headers_by_record.get(&(stream.as_str(), *plane_member)) else {
            continue;
        };
        let work_plane = compact_feature_reference(bytes, plane_header).and_then(
            |(plane_reference, plane_reference_offset)| {
                plane_reference
                    .checked_add(1)
                    .filter(|record_index| {
                        scopes.iter().any(|scope| {
                            native_stream(&scope.id) == Some(stream.as_str())
                                && scope.record_index == *record_index
                                && scope.kind() == scope::DesignFeatureKind::WorkPlane
                                && scope.work_plane_frame().is_some()
                        })
                    })
                    .map(|record_index| (record_index, plane_reference_offset))
            },
        );
        let face_recipe = {
            let records = scan.design_record_offsets(&entry.name)?;
            let next_byte_offset = scopes[index]
                .reference_members()
                .values()
                .position(|candidate| candidate == plane_member)
                .and_then(|ordinal| scopes[index].reference_members().values().nth(ordinal + 1))
                .and_then(|record_index| headers_by_record.get(&(stream.as_str(), *record_index)))
                .map(|next| next.byte_offset)
                .filter(|next| *next > plane_header.byte_offset);
            parse_face_operand(
                ctx,
                bytes,
                &records,
                crate::design::decode::operands::face_operand_frames::FaceOperandFrame {
                    registered_frame: None,
                    scope: &scopes[index],
                    scope_reference_ordinal: plane_group.scope_reference_ordinal,
                    group_ownership: Some((plane_group.record_index, 0)),
                    next_byte_offset,
                    header: plane_header,
                },
                recipes,
            )
            .transpose()?
            .is_some()
        };
        let plane_frame = {
            let records = scan.design_record_offsets(&entry.name)?;
            let stream_types = types_by_stream
                .entry(stream.clone())
                .or_insert_with(|| stream_types_by_entity(types, &entry.name));
            selection_plane_frame(bytes, &records, plane_header, stream_types)
        };
        let (plane_scope_record_index, plane_selection_record_index) =
            if let Some((plane_scope_record_index, plane_reference_offset)) = work_plane {
                (
                    Some(Located {
                        value: plane_scope_record_index,
                        offset: plane_reference_offset,
                    }),
                    None,
                )
            } else if crate::design::decode::operands::entity_selections::parse_entity_selection_operand(
                bytes,
                plane_group,
                0,
                plane_header,
            )
            .is_some()
                || face_recipe
                || plane_frame.is_some()
            {
                (None, Some(*plane_member))
            } else {
                continue;
            };
        let seed_feature = match seed_group.members() {
            _ if seed_group.role() != DesignOperandRole::BODIES_B => None,
            [Located { value: member, .. }] => {
                match headers_by_record.get(&(stream.as_str(), *member)) {
                    Some(header) => {
                        compact_feature_reference(bytes, header).filter(|(record_index, _)| {
                            scopes.iter().any(|scope| {
                                native_stream(&scope.id) == Some(stream.as_str())
                                    && scope.record_index == *record_index
                            })
                        })
                    }
                    None => None,
                }
            }
            _ => None,
        };
        let records = scan.design_record_offsets(&entry.name)?;
        let count = unique_match(owners.iter().filter(|owner| {
            native_stream(owner.id()) == Some(stream.as_str())
                && owner.scope_record_index() == scope_record_index
                && owner.local_ordinal() == 0
                && owner.evaluated_value().get() == 2.0
        }));
        let inline_count = exact_legacy_mirror_scope_count(bytes, &records, &scopes[index]);
        let tolerance = unique_match(
            owners
                .iter()
                .filter(|owner| {
                    native_stream(owner.id()) == Some(stream.as_str())
                        && owner.scope_record_index() == scope_record_index
                })
                .filter(|owner| owner.local_ordinal() == 1)
                .filter_map(|owner| {
                    Some((owner, PositiveReal::try_from(owner.evaluated_value()).ok()?))
                }),
        );
        let count = match (count, inline_count) {
            (UniqueMatch::One(count), None) => {
                Some((count.record_index(), count.evaluated_value_offset()))
            }
            (UniqueMatch::Zero, Some(count)) => Some(count),
            _ => None,
        };
        let stitch_tolerance = match tolerance {
            UniqueMatch::Zero => None,
            UniqueMatch::One((owner, value)) => Some(mirror::DesignMirrorStitchTolerance {
                value,
                offset: owner.evaluated_value_offset(),
                owner_record_index: owner.record_index(),
            }),
            UniqueMatch::Many => continue,
        };
        let Some((count_record_index, count_offset)) = count else {
            continue;
        };
        {
            let construction = Some(DesignMirrorConstruction {
                count_record_index,
                count_offset,
                stitch_tolerance,
                seed_group_record_index: seed_group.record_index,
                plane_group_record_index: plane_group.record_index,
                seed_feature_scope_record_index: seed_feature
                    .map(|(value, offset)| Located { value, offset }),
                plane_scope_record_index,
                plane_selection_record_index,
                plane: None,
                plane_frame,
                construction_plane_scope: None,
                assumed_plane_scope: None,
                combine: None,
            });
            if let scope::DesignScopePayloadMut::Mirror(slot) = scopes[index].payload_mut() {
                *slot = construction;
            }
        }
    }
    Ok(())
}

/// Read the Combine setting of every Mirror scope with a construction from
/// its settings record.
pub(crate) fn bind_mirror_combine(
    scan: &ContainerScan,
    scopes: &mut [DesignParameterScope],
    types: &[SegmentType],
) -> Result<(), CodecError> {
    let mut types_by_stream = HashMap::new();
    for scope in scopes {
        if scope.mirror_construction().is_none() {
            continue;
        }
        let Some(stream) = native_stream(&scope.id).map(str::to_owned) else {
            continue;
        };
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, &stream)
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        let records = scan.design_record_offsets(&entry.name)?;
        let stream_types = types_by_stream
            .entry(stream)
            .or_insert_with(|| stream_types_by_entity(types, &entry.name));
        let combine = mirror_combine(bytes, &records, scope, stream_types);
        if let Some(construction) = scope.mirror_construction_mut() {
            construction.combine = combine;
        }
    }
    Ok(())
}

/// The Combine setting in the settings record that the first reference of a
/// Mirror scope names. The record repeats the stitch-tolerance owner and the
/// plane group of the scope.
fn mirror_combine(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Option<Located<bool>> {
    let construction = scope.mirror_construction()?;
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let prefix = bytes.get(start.checked_add(11)?..start.checked_add(25)?)?;
    let reference_at = match prefix.split_at(9) {
        ([0, 0, 0, 0, 0, 0, 0, 0, 0], [0, ..]) => start.checked_add(21)?,
        ([0, 0, 0, 0, 0, 0, 0, 0, 0], [1, 0, 0, 0, 0]) => start.checked_add(25)?,
        _ => return None,
    };
    let record = marked_record_reference(bytes, reference_at)?;
    if stream_types.get(u64::from(record)) != Some(MIRROR_SETTINGS_TYPE) {
        return None;
    }
    let at = *records.offsets(record).first()?;
    let frame = bytes.get(at..at.checked_add(settings_prefix::LEN)?)?;
    let agrees = frame.get(settings_prefix::ZERO_RUN_10..settings_prefix::COMBINE)? == [0; 10]
        && marked_record_reference(frame, settings_prefix::STITCH_TOLERANCE_REFERENCE)
            == construction
                .stitch_tolerance
                .map(|tolerance| tolerance.owner_record_index)
        && marked_record_reference(frame, settings_prefix::PLANE_GROUP_REFERENCE)
            == Some(construction.plane_group_record_index);
    if !agrees {
        return None;
    }
    located_flag(bytes, at.checked_add(settings_prefix::COMBINE)?)
}

fn compact_feature_reference(bytes: &[u8], header: &DesignRecordHeader) -> Option<(u32, u64)> {
    let start = usize::try_from(header.byte_offset).ok()?;
    if bytes.get(start + 11..start + 21) != Some(&[0; 10][..])
        || bytes.get(start + 21) != Some(&1)
        || View::u32_le_at(bytes, start + 22) != header.record_index.checked_add(3)
        || bytes.get(start + 26..start + 32) != Some(&[0; 6][..])
        || View::u32_le_at(bytes, start + 32) != Some(1)
    {
        return None;
    }
    let (asset_id, after_asset_id) = lp_utf16_bounded(bytes, start + 36, 1..=256)?;
    let (context_id, after_context_id) = lp_utf16_bounded(bytes, after_asset_id, 1..=256)?;
    if !crate::bytes::is_guid_relaxed(&asset_id)
        || !crate::bytes::is_guid_relaxed(&context_id)
        || View::u32_le_at(bytes, after_context_id) != Some(2)
        || bytes.get(after_context_id + 4..after_context_id + 8) != Some(&[0; 4][..])
    {
        return None;
    }
    (|| {
        let paired_at = next_indexed_record_offset(bytes, after_context_id + 8)?;
        let nested_one_at = next_indexed_record_offset(bytes, paired_at + 11)?;
        let nested_two_at = next_indexed_record_offset(bytes, nested_one_at + 11)?;
        let identity_at = next_indexed_record_offset(bytes, nested_two_at + 11)?;
        let next_at = next_indexed_record_offset(bytes, identity_at + 11)?;
        for (offset, expected) in [
            (paired_at, header.record_index),
            (nested_one_at, header.record_index.checked_add(1)?),
            (nested_two_at, header.record_index.checked_add(2)?),
            (identity_at, header.record_index.checked_add(3)?),
            (next_at, header.record_index.checked_add(4)?),
        ] {
            let (_, after_tag) =
                lp_ascii_filtered_view(bytes, offset, 0..=2000, u8::is_ascii_graphic)?;
            if View::u32_le_at(bytes, after_tag)? != expected {
                return None;
            }
        }
        if identity_at.checked_add(29)? != next_at
            || bytes.get(identity_at + 11..identity_at + 21)? != [0; 10]
            || bytes.get(identity_at + 25..identity_at + 29)? != [0; 4]
        {
            return None;
        }
        Some((
            View::u32_le_at(bytes, identity_at + 21)?,
            u64::try_from(identity_at + 21).ok()?,
        ))
    })()
}

#[cfg(test)]
mod tests;
