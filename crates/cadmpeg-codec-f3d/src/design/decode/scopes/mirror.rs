// SPDX-License-Identifier: Apache-2.0
//! Exact mirror scopes and mirror construction binding.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design::decode::operands::face_operands::recover_face_operand;
use cadmpeg_f3d_native::bytes::empty_prologue_end;
use cadmpeg_f3d_native::bytes::lp_ascii_filtered_view;
use cadmpeg_f3d_native::bytes::lp_utf16_bounded;
use cadmpeg_ir::report::loss::LossNote;

use crate::container::ContainerScan;
use crate::design::decode::meta::StreamTypesIndex;
use crate::design::decode::operands::entity_selections::selection_plane_frame;
use crate::design::decode::operands::face_operand_frames::{
    parse_face_operand_with_index, RecipeIndex,
};
use crate::design::decode::operands::face_sources::OperandHeaderIndex;
use crate::design::decode::scopes::shared_frames::{located_flag, marked_record_reference};
use crate::metastream::{next_indexed_record_offset, IndexedRecordOffsets};

use crate::design::design_feature_family;
use crate::design::DesignFeatureFamily;
use crate::layout::design_mirror_scope_class441_count_owner as mirror_441_count;
use crate::layout::mirror_settings_prefix as settings_prefix;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::entity_header::SegmentType;
use cadmpeg_f3d_native::records::feature::mirror;
use cadmpeg_f3d_native::records::feature::mirror::{
    DesignMirrorConstruction, MIRROR_SETTINGS_TYPE,
};
use cadmpeg_f3d_native::records::feature::scope;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::parameters::DesignParameterOwner;
use cadmpeg_f3d_native::records::recipes::ConstructionRecipe;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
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

fn mirror_seed_group<'a>(
    kind: &cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind,
    scope_groups: &[&'a cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup],
) -> UniqueMatch<
    &'a cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup,
> {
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

pub(crate) fn bind_mirror_constructions(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    scopes: &mut [DesignParameterScope],
    groups: &[cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup],
    (headers_by_record, types): (&OperandHeaderIndex, &[SegmentType]),
    owners: &[DesignParameterOwner],
    recipes: &[ConstructionRecipe],
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut types_by_stream = HashMap::new();
    let stream_types_index = std::cell::OnceCell::new();
    let recipe_index = std::cell::OnceCell::new();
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
                .and_then(|ordinal| {
                    scopes[index]
                        .reference_members()
                        .values()
                        .nth(ordinal.checked_add(1)?)
                })
                .and_then(|record_index| headers_by_record.get(&(stream.as_str(), *record_index)))
                .map(|next| next.byte_offset)
                .filter(|next| *next > plane_header.byte_offset);
            parse_face_operand_with_index(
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
                recipe_index.get_or_init(|| RecipeIndex::new(recipes)),
            )
            .map(|operand| recover_face_operand(operand, losses, &entry.name, plane_header))
            .transpose()?
            .flatten()
            .is_some()
        };
        let plane_frame = {
            let records = scan.design_record_offsets(&entry.name)?;
            let stream_types = types_by_stream.entry(stream.clone()).or_insert_with(|| {
                stream_types_index
                    .get_or_init(|| StreamTypesIndex::new(types))
                    .by_entity(&entry.name)
            });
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
        let count =
            unique_match(scopes[index].owners_among(owners).filter(|owner| {
                owner.local_ordinal() == 0 && owner.evaluated_value().get() == 2.0
            }));
        let inline_count = exact_legacy_mirror_scope_count(bytes, &records, &scopes[index]);
        let tolerance = unique_match(
            scopes[index]
                .owners_among(owners)
                .filter(|owner| owner.local_ordinal() == 1)
                .filter_map(|owner| {
                    Some((owner, PositiveReal::try_from(owner.evaluated_value()).ok()?))
                }),
        );
        let count_record_index = match (count, inline_count) {
            (UniqueMatch::One(count), None) => Some(Located {
                value: count.record_index(),
                offset: count.evaluated_value_offset(),
            }),
            (UniqueMatch::Zero, Some((value, offset))) => Some(Located { value, offset }),
            _ => None,
        };
        let stitch_tolerance = match tolerance {
            UniqueMatch::Zero | UniqueMatch::Many => None,
            UniqueMatch::One((owner, value)) => Some(mirror::DesignMirrorStitchTolerance {
                value,
                offset: owner.evaluated_value_offset(),
                owner_record_index: owner.record_index(),
            }),
        };
        {
            let construction = Some(DesignMirrorConstruction {
                count_record_index,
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

pub(crate) fn bind_mirror_combine(
    scan: &ContainerScan,
    scopes: &mut [DesignParameterScope],
    types: &[SegmentType],
) -> Result<(), CodecError> {
    let mut types_by_stream = HashMap::new();
    let stream_types_index = std::cell::OnceCell::new();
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
        let stream_types = types_by_stream.entry(stream).or_insert_with(|| {
            stream_types_index
                .get_or_init(|| StreamTypesIndex::new(types))
                .by_entity(&entry.name)
        });
        let combine = mirror_combine(bytes, &records, scope, stream_types);
        if let Some(construction) = scope.mirror_construction_mut() {
            construction.combine = combine;
        }
    }
    Ok(())
}

fn mirror_combine(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Option<Located<bool>> {
    let construction = scope.mirror_construction()?;
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let record = marked_record_reference(bytes, empty_prologue_end(bytes, start)?)?;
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
    let at = |delta: usize| start.checked_add(delta);
    if bytes.get(at(11)?..at(21)?) != Some(&[0; 10][..])
        || bytes.get(at(21)?) != Some(&1)
        || View::u32_le_at(bytes, at(22)?) != header.record_index.checked_add(3)
        || bytes.get(at(26)?..at(32)?) != Some(&[0; 6][..])
        || View::u32_le_at(bytes, at(32)?) != Some(1)
    {
        return None;
    }
    let (asset_id, after_asset_id) = lp_utf16_bounded(bytes, at(36)?, 1..=256)?;
    let (context_id, after_context_id) = lp_utf16_bounded(bytes, after_asset_id, 1..=256)?;
    if !cadmpeg_f3d_native::bytes::is_guid_relaxed(&asset_id)
        || !cadmpeg_f3d_native::bytes::is_guid_relaxed(&context_id)
        || View::u32_le_at(bytes, after_context_id) != Some(2)
        || bytes.get(after_context_id.checked_add(4)?..after_context_id.checked_add(8)?)
            != Some(&[0; 4][..])
    {
        return None;
    }
    (|| {
        let paired_at = next_indexed_record_offset(bytes, after_context_id.checked_add(8)?)?;
        let nested_one_at = next_indexed_record_offset(bytes, paired_at.checked_add(11)?)?;
        let nested_two_at = next_indexed_record_offset(bytes, nested_one_at.checked_add(11)?)?;
        let identity_at = next_indexed_record_offset(bytes, nested_two_at.checked_add(11)?)?;
        let next_at = next_indexed_record_offset(bytes, identity_at.checked_add(11)?)?;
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
        let id_at = |delta: usize| identity_at.checked_add(delta);
        if identity_at.checked_add(29)? != next_at
            || bytes.get(id_at(11)?..id_at(21)?)? != [0; 10]
            || bytes.get(id_at(25)?..id_at(29)?)? != [0; 4]
        {
            return None;
        }
        let value_at = id_at(21)?;
        Some((
            View::u32_le_at(bytes, value_at)?,
            u64::try_from(value_at).ok()?,
        ))
    })()
}

#[cfg(test)]
mod tests;
