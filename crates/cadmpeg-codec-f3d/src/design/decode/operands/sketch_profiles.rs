// SPDX-License-Identifier: Apache-2.0
//! Sketch profile frames, regions, and profile curve selections.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::extrude_selections::utf16_decimal_u64;
use super::face_sources::{indexed_operand_headers, OperandHeaderIndex};
use super::lost_references::{lost_references, LostReferences, PROFILE_REFERENCE_LOST};
use super::operand_candidates::{sketch_profile_other_selection, sketch_profile_text_picks};
use super::tail_marker::{
    nested_record_delta, sketch_profile_selection_delta, NESTED_WITHOUT_MARKER,
};
use crate::container::ContainerScan;
use crate::design::decode::scopes::shared_frames::marked_record_reference;
use crate::design::decode::text::{design_record_id, relaxed_guid_end};
use crate::design::scope_members::ScopeGroups;
use crate::design::{design_feature_family, DesignFeatureFamily};
use crate::layout::{
    compact_reference_profile_chain_record as compact_profile_chain,
    compact_reference_profile_identity_record as compact_profile_identity,
    compact_reference_profile_selection_prefix as compact_profile_selection,
    indexed_design_record_header as indexed_header,
    legacy_extrude_sketch_profile_tail as compact_tail,
    sketch_profile_region_member as region_member,
    sketch_profile_region_selection_prefix as region_selection,
    typed_reference_profile_chain_record as typed_chain,
    typed_reference_profile_identity_record as typed_identity,
    typed_reference_profile_selection_prefix as typed_selection,
};
use crate::metastream::{
    indexed_record_header_at, next_indexed_record_offset, IndexedRecordOffsets,
};
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::{lp_ascii_filtered_view, lp_utf16_bounded, take_reference};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::entity_header::DesignEntityHeader;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::entity_selection::{
    DesignProfileCurveEntry, DesignProfileCurveLoop, DesignProfileCurveSelection,
    DesignProfileRegionGroup,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeOperandRole;
use cadmpeg_f3d_native::records::topology::sketch_profile::{
    valid_member_form, DesignSketchProfileAtomicRegion, DesignSketchProfileOperand,
    DesignSketchProfileRegion, DesignSketchProfileRegionMember, DesignSketchProfileRegionSelection,
    ASSUMED_MEMBER_KIND, MEMBER_LENS,
};
use cadmpeg_ir::report::loss::LossNote;
use std::cell::OnceCell;
use std::collections::HashMap;

pub(crate) fn profile_flags_assumption_loss(
    operand: &DesignSketchProfileOperand,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    let [first, second] = operand
        .compact_tail_flags
        .filter(|flags| flags.iter().any(|flag| *flag))?;
    Some(crate::loss::F3dLossCode::FeatureSketchProfileFlagsAssumed.note(format!(
        "Sketch-profile operand record {} has compact tail flags [{}, {}]; the flags are assumed not to change the profile interpretation.",
        operand.record_index,
        u8::from(first),
        u8::from(second),
    )))
}

pub(crate) fn profile_member_kind_assumption_loss(
    operand: &DesignSketchProfileOperand,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    operand.has_assumed_member_kind().then(|| {
        crate::loss::F3dLossCode::FeatureProfileEntryKindAssumed.note(format!(
            "Sketch-profile operand record {} stores curve members of kind {ASSUMED_MEMBER_KIND}, which are read as members of kind 2 (DR-124).",
            operand.record_index
        ))
    })
}

pub(crate) fn unresolved_profile_group_loss(
    owner: &str,
    profile_count: usize,
) -> cadmpeg_ir::report::loss::LossNote {
    crate::loss::F3dLossCode::FeatureExtrudeProfileGroupNative.note(format!(
        "Feature {owner}: {profile_count} Sketch-profile operands remain native because their group composition is unresolved.",
    )).with_entity(owner)
}

pub(crate) fn composable_sketch_profiles(profiles: &[DesignSketchProfileOperand]) -> bool {
    let Some(first) = profiles.first() else {
        return false;
    };
    profiles.len() > 1
        && profiles.iter().all(|profile| {
            profile.entity_id == first.entity_id && profile.region_selection.is_some()
        })
}

/// Several Sketch-profile operands of one Extrude select regions of more than
/// one Sketch when they name different registered Sketches and each carries a
/// region selection.
pub(crate) fn separate_sketch_profiles(profiles: &[DesignSketchProfileOperand]) -> bool {
    let Some(first) = profiles.first() else {
        return false;
    };
    profiles
        .iter()
        .all(|profile| !profile.sketch_absent && profile.planar_region_selection().is_some())
        && profiles
            .iter()
            .any(|profile| profile.entity_id != first.entity_id)
}

pub(crate) fn bind_sketch_profiles(
    scan: &ContainerScan,
    scopes: &mut [DesignParameterScope],
    headers: &OperandHeaderIndex,
    entities: &[DesignEntityHeader],
    text_extrude_candidates: &mut Vec<
        crate::design::sketch_text_extrude::SketchTextExtrudeCandidate,
    >,
) -> Result<Vec<cadmpeg_ir::report::loss::LossNote>, CodecError> {
    let mut losses = Vec::new();
    let entity_index = OnceCell::new();
    let mut record_offsets = HashMap::<_, OnceCell<_>>::new();
    for scope in scopes.iter_mut().filter(|scope| {
        design_feature_family(&scope.kind()) == Some(DesignFeatureFamily::Extrude)
            || design_feature_family(&scope.kind()) == Some(DesignFeatureFamily::Sweep)
            || scope.emboss_operand_construction().is_some()
            || scope.kind()
                == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::BaseFlange
    }) {
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        let mut profiles = Vec::new();
        let mut unread = false;
        for (ordinal, record_index) in scope.reference_members().values().copied().enumerate() {
            if scope.emboss_operand_construction().is_some() && ordinal != 1 {
                continue;
            }
            let (Ok(ordinal), Some(header)) =
                (u32::try_from(ordinal), headers.get(&(stream, record_index)))
            else {
                continue;
            };
            let profile = parse_indexed_frame(
                bytes,
                stream,
                ordinal,
                header,
                entities,
                &entity_index,
                record_offsets.entry(entry.name.as_str()).or_default(),
            );
            let Some(profile) = profile else {
                continue;
            };
            if lacks_selection(bytes, &profile) {
                unread = true;
                break;
            }
            profiles.push(profile);
        }
        if unread {
            continue;
        }
        let is_extrude = design_feature_family(&scope.kind()) == Some(DesignFeatureFamily::Extrude);
        if profiles.iter().any(|profile| profile.sketch_absent) {
            if is_extrude {
                let feature = crate::record_ids::neutral_feature_id(scope);
                if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::Extrude(
                    slot,
                ) = scope.payload_mut()
                {
                    let absent = profiles
                        .iter()
                        .filter(|profile| profile.sketch_absent)
                        .count();
                    losses.push(crate::loss::F3dLossCode::FeatureExtrudeProfileSketchAbsent.note(
                        format!("Feature {feature}: {absent} Sketch-profile operand(s) name a Sketch that the Design stream does not register; the profile stays native."),
                    ).with_entity(feature.as_str()));
                    slot.get_or_insert_with(Default::default)
                        .extrude_native_profiles = Some(profiles);
                    continue;
                }
            } else {
                profiles.retain(|profile| !profile.sketch_absent);
            }
        }
        if profiles.len() > 1 {
            let scope_id = scope.id.clone();
            let feature = crate::record_ids::neutral_feature_id(scope);
            if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::Extrude(
                slot,
            ) = scope.payload_mut()
            {
                match sketch_profile_text_picks(&profiles) {
                    Some(picks) => text_extrude_candidates.push(
                        crate::design::sketch_text_extrude::SketchTextExtrudeCandidate {
                            scope_id,
                            picks,
                        },
                    ),
                    None if !composable_sketch_profiles(&profiles)
                        && !separate_sketch_profiles(&profiles) =>
                    {
                        losses.push(unresolved_profile_group_loss(
                            feature.as_str(),
                            profiles.len(),
                        ));
                    }
                    None => losses.extend(
                        profiles
                            .iter()
                            .filter_map(profile_member_kind_assumption_loss),
                    ),
                }
                slot.get_or_insert_with(Default::default)
                    .extrude_native_profiles = Some(profiles);
            }
            continue;
        }
        let Some(profile) = profiles.pop() else {
            continue;
        };
        if is_extrude {
            if let Some(picks) = sketch_profile_text_picks(std::slice::from_ref(&profile)) {
                text_extrude_candidates.push(
                    crate::design::sketch_text_extrude::SketchTextExtrudeCandidate {
                        scope_id: scope.id.clone(),
                        picks,
                    },
                );
            }
        }
        losses.extend(profile_flags_assumption_loss(&profile));
        losses.extend(profile_member_kind_assumption_loss(&profile));
        if scope.kind()
            == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::BaseFlange
        {
            if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::BaseFlange(
                slot,
            ) = scope.payload_mut()
            {
                slot.get_or_insert_with(Default::default)
                    .base_flange_profile = Some(profile);
            }
        } else if scope.kind()
            == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Emboss
        {
            if profile.scope_reference_ordinal == 1 {
                if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::Emboss(
                    Some(construction),
                ) = scope.payload_mut()
                {
                    construction.sketch_profile = Some(profile);
                }
            }
        } else if design_feature_family(&scope.kind()) == Some(DesignFeatureFamily::Sweep) {
            if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::Sweep(slot) =
                scope.payload_mut()
            {
                slot.get_or_insert_with(Default::default).sweep_profile = Some(profile);
            }
        } else if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::Extrude(
            slot,
        ) = scope.payload_mut()
        {
            slot.get_or_insert_with(Default::default).extrude_profile = Some(profile);
        }
    }
    Ok(losses)
}

pub(in crate::design) fn parse_sketch_profile(
    bytes: &[u8],
    stream: &str,
    scope_reference_ordinal: u32,
    header: &DesignRecordHeader,
    entities: &[DesignEntityHeader],
) -> Option<DesignSketchProfileOperand> {
    parse_indexed_frame(
        bytes,
        stream,
        scope_reference_ordinal,
        header,
        entities,
        &OnceCell::new(),
        &OnceCell::new(),
    )
    .filter(|profile| !lacks_selection(bytes, profile))
}

fn lacks_selection(bytes: &[u8], profile: &DesignSketchProfileOperand) -> bool {
    profile.region_selection.is_none()
        && usize::try_from(profile.byte_offset())
            .ok()
            .and_then(|start| sketch_profile_selection_delta(bytes, start, profile.record_index))
            == Some(NESTED_WITHOUT_MARKER)
        && profile.text_record_index.is_none()
}

type EntityIndex<'a> = (
    HashMap<(&'a str, u64), Option<&'a str>>,
    HashMap<&'a str, Option<&'a str>>,
);
fn parse_indexed_frame<'a>(
    bytes: &[u8],
    stream: &str,
    scope_reference_ordinal: u32,
    header: &DesignRecordHeader,
    entities: &'a [DesignEntityHeader],
    index: &OnceCell<EntityIndex<'a>>,
    offsets: &OnceCell<IndexedRecordOffsets>,
) -> Option<DesignSketchProfileOperand> {
    let start = usize::try_from(header.byte_offset).ok()?;
    let selection_delta = sketch_profile_selection_delta(bytes, start, header.record_index)?;
    let separate_marker = selection_delta == NESTED_WITHOUT_MARKER;
    if separate_marker
        && nested_record_delta(
            bytes,
            offsets.get_or_init(|| IndexedRecordOffsets::build(bytes)),
            start,
            header.record_index,
        ) != NESTED_WITHOUT_MARKER
    {
        return None;
    }
    let names_marker = |at| {
        separate_marker || marked_record_reference(bytes, at) == header.record_index.checked_add(2)
    };
    let header_end = start.checked_add(11_usize)?;
    if bytes.get(header_end..start.checked_add(21_usize)?)? != [0; 10]
        || View::u32_le_at(bytes, start.checked_add(32_usize)?)? != 1
    {
        return None;
    }
    let asset_start = start.checked_add(36_usize)?;
    relaxed_guid_end(bytes, asset_start)?;
    let (asset_id, after_asset_id) = lp_utf16_bounded(bytes, asset_start, 1..=256)?;
    let (entity_suffix, after_entity_suffix) = utf16_decimal_u64(bytes, after_asset_id)?;
    let paired_at = next_indexed_record_offset(bytes, header_end)?;
    let (paired_class_tag, after_paired_tag) =
        lp_ascii_filtered_view(bytes, paired_at, 0..=2000, u8::is_ascii_graphic)?;
    let tail_length = paired_at.checked_sub(after_entity_suffix)?;
    if View::u32_le_at(bytes, after_paired_tag)? != header.record_index
        || !matches!(tail_length, 82 | 83 | 89 | 93 | 94)
    {
        return None;
    }
    if tail_length == 83 {
        // The 83-byte tail omits the marked reference that follows the third
        // u32 of the 94-byte tail, which is then zero. Its second u32 is
        // zero or one.
        let tail = after_entity_suffix;
        if View::u32_le_at(bytes, tail)? != 1
            || !matches!(View::u32_le_at(bytes, tail.checked_add(4_usize)?)?, 0 | 1)
            || bytes.get(tail.checked_add(8_usize)?..tail.checked_add(16_usize)?)? != [0; 8]
            || View::u32_le_at(bytes, tail.checked_add(16_usize)?)? != 0x41
            || !names_marker(tail.checked_add(46_usize)?)
            || marked_record_reference(bytes, tail.checked_add(60_usize)?)
                != header.record_index.checked_add(1)
            || bytes.get(tail.checked_add(71_usize)?) != Some(&0)
            || marked_record_reference(bytes, tail.checked_add(72_usize)?).is_none()
        {
            return None;
        }
    }
    let mut compact_tail_flags = None;
    if tail_length == 82 {
        // The 82-byte tail is the 83-byte tail with the nested-one reference
        // one byte earlier: two flag bytes that are zero or one precede it.
        let tail = after_entity_suffix;
        let &[first_flag, second_flag] =
            bytes.get(tail.checked_add(57_usize)?..tail.checked_add(59_usize)?)?
        else {
            return None;
        };
        if View::u32_le_at(bytes, tail)? != 1
            || !matches!(View::u32_le_at(bytes, tail.checked_add(4_usize)?)?, 0 | 1)
            || bytes.get(tail.checked_add(8_usize)?..tail.checked_add(16_usize)?)? != [0; 8]
            || View::u32_le_at(bytes, tail.checked_add(16_usize)?)? != 0x41
            || !names_marker(tail.checked_add(46_usize)?)
            || first_flag > 1
            || second_flag > 1
            || marked_record_reference(bytes, tail.checked_add(59_usize)?)
                != header.record_index.checked_add(1)
            || bytes.get(tail.checked_add(70_usize)?) != Some(&0)
            || marked_record_reference(bytes, tail.checked_add(71_usize)?).is_none()
        {
            return None;
        }
        compact_tail_flags = Some([first_flag != 0, second_flag != 0]);
    }
    if matches!(tail_length, 89 | 93) {
        let tail = after_entity_suffix;
        let (nested_two_at, nested_one_at, scope_at) = if tail_length == 89 {
            (53, 66, 78)
        } else {
            (compact_tail::STATUS_RECORD_REFERENCE, 70, 82)
        };
        let nested_one_pos = tail.checked_add(nested_one_at)?;
        let scope_pos = tail.checked_add(scope_at)?;
        let &[first_flag, second_flag] =
            bytes.get(nested_one_pos.checked_sub(2_usize)?..nested_one_pos)?
        else {
            return None;
        };
        marked_record_reference(bytes, scope_pos)?;
        if bytes.get(tail..tail.checked_add(8_usize)?) != Some(&[1, 0, 0, 0, 0, 0, 0, 0])
            || View::u32_le_at(bytes, tail.checked_add(8_usize)?) != Some(1)
            || first_flag > 1
            || second_flag > 1
            || marked_record_reference(bytes, nested_one_pos) != header.record_index.checked_add(1)
            || bytes.get(scope_pos.checked_sub(1_usize)?) != Some(&0)
            || View::u32_le_at(bytes, tail.checked_add(41_usize)?) == Some(0)
            || !names_marker(tail.checked_add(nested_two_at)?)
            || (tail_length == 93
                && View::u32_le_at(bytes, tail.checked_add(41_usize)?)
                    != View::u32_le_at(bytes, tail.checked_add(53_usize)?))
        {
            return None;
        }
        compact_tail_flags = Some([first_flag != 0, second_flag != 0]);
    }
    let (ids, prefixes) = index.get_or_init(|| {
        let mut ids = HashMap::new();
        let mut prefixes = HashMap::new();
        for e in entities.iter().filter(|e| e.in_sketch_module()) {
            let Some(key) = native_stream(&e.id) else {
                continue;
            };
            let id = e.entity_id.as_str();
            cadmpeg_core::decode::insert_unique(&mut ids, (key, e.entity_id.suffix()), id);
            let prefix = id.rsplit_once('_').map(|(p, _)| p);
            cadmpeg_core::collections::insert_consistent_option(&mut prefixes, key, prefix);
        }
        (ids, prefixes)
    });
    let (entity_id_text, sketch_absent) = match ids.get(&(stream, entity_suffix)) {
        Some(Some(id)) => ((*id).to_owned(), false),
        Some(None) => return None,
        None => {
            let prefix = prefixes.get(stream).copied().flatten()?;
            (format!("{prefix}_{entity_suffix}"), true)
        }
    };
    let region_selection = parse_sketch_profile_region_selection_frame(
        bytes,
        header.record_index,
        paired_at,
        selection_delta,
    );
    let (text_record_index, selection_unread) = if region_selection.is_some() {
        (None, false)
    } else {
        sketch_profile_other_selection(bytes, header.record_index, paired_at, selection_delta)
    };
    DesignSketchProfileOperand::try_new(
        cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileOperandDraft {
            sketch_absent,
            scope_reference_ordinal,
            record_index: header.record_index,
            byte_offset: header.byte_offset,
            class_tag: header.class_tag.clone(),
            asset_id: asset_id.try_into().ok()?,
            asset_id_offset: u64::try_from(start.checked_add(40_usize)?).ok()?,
            entity_id: cadmpeg_f3d_native::records::identity::DesignEntityId::try_from(
                entity_id_text,
            )
            .ok()?,
            entity_reference_offset: u64::try_from(after_asset_id.checked_add(4_usize)?).ok()?,
            compact_tail_flags,
            region_selection,
            text_record_index,
            selection_unread,
            paired_class_tag: crate::design::decode::text::class_tag_from_view(paired_class_tag)
                .ok()?,
            paired_byte_offset: u64::try_from(paired_at).ok()?,
        },
    )
    .ok()
}

pub(super) fn parse_sketch_profile_region_selection(
    bytes: &[u8],
    profile_record_index: u32,
    paired_at: usize,
) -> Option<DesignSketchProfileRegionSelection> {
    parse_sketch_profile_region_selection_frame(bytes, profile_record_index, paired_at, 3)
}

pub(super) fn parse_sketch_profile_region_selection_frame(
    bytes: &[u8],
    profile_record_index: u32,
    paired_at: usize,
    selection_delta: u32,
) -> Option<DesignSketchProfileRegionSelection> {
    const COUNT_LEN: usize = 4;
    let fits = |count: u32, after: usize| {
        usize::try_from(count)
            .ok()
            .and_then(|count| count.checked_mul(COUNT_LEN))
            .zip(bytes.len().checked_sub(after))
            .is_some_and(|(needed, left)| needed <= left)
    };

    let next_header = |position, expected| {
        let at = next_indexed_record_offset(bytes, position)?;
        (indexed_record_header_at(bytes, at)?.record_index == expected).then_some(at)
    };
    let mut predecessor = paired_at;
    for delta in 1..selection_delta {
        predecessor = next_header(
            predecessor.checked_add(indexed_header::LEN)?,
            profile_record_index.checked_add(delta)?,
        )?;
    }
    let selection_record_index = profile_record_index.checked_add(selection_delta)?;
    let selection_at = next_header(
        predecessor.checked_add(indexed_header::LEN)?,
        selection_record_index,
    )?;
    let (class_tag, after_class_tag) =
        lp_ascii_filtered_view(bytes, selection_at, 0..=2000, u8::is_ascii_graphic)?;
    if View::u32_le_at(bytes, after_class_tag)? != selection_record_index
        || bytes.get(
            selection_at.checked_add(region_selection::ZERO_RUN_10)?
                ..selection_at.checked_add(region_selection::PROFILE_REFERENCE_MARKER)?,
        )? != [0; 10]
        || marked_record_reference(
            bytes,
            selection_at.checked_add(region_selection::PROFILE_REFERENCE_MARKER)?,
        ) != Some(profile_record_index)
        || bytes.get(
            selection_at.checked_add(region_selection::ZERO_RUN_6)?
                ..selection_at.checked_add(region_selection::REGION_COUNT)?,
        )? != [0; 6]
    {
        return None;
    }
    if selection_at.checked_add(region_selection::LEN)? > bytes.len() {
        return None;
    }
    let region_count = View::u32_le_at(
        bytes,
        selection_at.checked_add(region_selection::REGION_COUNT)?,
    )?;
    let region_count_end = selection_at.checked_add(region_selection::LOOP_COUNT)?;
    if region_count == 0 || !fits(region_count, region_count_end) {
        return None;
    }
    let read = |member_len: usize| {
        let mut cursor = region_count_end;
        let mut regions = Vec::new();
        let mut atomic_regions = Vec::new();
        for region_ordinal in 0..region_count {
            let (loops, next) =
                parse_sketch_profile_region_loops(bytes, cursor, region_ordinal, member_len)?;
            regions.extend(loops);
            let atomic_count = View::u32_le_at(bytes, next)?;
            cursor = next.checked_add(COUNT_LEN)?;
            if !fits(atomic_count, cursor) {
                return None;
            }
            for _ in 0..atomic_count {
                let (loops, next) =
                    parse_sketch_profile_region_loops(bytes, cursor, region_ordinal, member_len)?;
                atomic_regions.push(DesignSketchProfileAtomicRegion {
                    region_ordinal,
                    loop_count_offset: u64::try_from(cursor).ok()?,
                    loops,
                });
                cursor = next;
            }
        }
        (next_header(cursor, selection_record_index)? == cursor).then_some((
            regions,
            atomic_regions,
            cursor,
        ))
    };
    let mut readings = MEMBER_LENS.into_iter().filter_map(read);
    let (Some((regions, atomic_regions, companion_at)), None) = (readings.next(), readings.next())
    else {
        return None;
    };
    let (companion_class_tag, after_companion_class_tag) =
        lp_ascii_filtered_view(bytes, companion_at, 0..=2000, u8::is_ascii_graphic)?;
    if View::u32_le_at(bytes, after_companion_class_tag)? != selection_record_index {
        return None;
    }
    Some(DesignSketchProfileRegionSelection {
        record_index: selection_record_index,
        byte_offset: u64::try_from(selection_at).ok()?,
        class_tag: crate::design::decode::text::class_tag_from_view(class_tag).ok()?,
        region_count_offset: u64::try_from(selection_at.checked_add(region_selection::LOOP_COUNT)?)
            .ok()?,
        regions,
        atomic_regions,
        companion_class_tag: crate::design::decode::text::class_tag_from_view(companion_class_tag)
            .ok()?,
        companion_byte_offset: u64::try_from(companion_at).ok()?,
    })
}

pub(super) fn parse_sketch_profile_region_loops(
    bytes: &[u8],
    at: usize,
    region_ordinal: u32,
    member_len: usize,
) -> Option<(Vec<DesignSketchProfileRegion>, usize)> {
    const COUNT_LEN: usize = 4;
    const EXTERIOR_LEN: usize = 1;
    let loop_count = View::u32_le_at(bytes, at)?;
    let minimum_loop_len = COUNT_LEN
        .checked_add(member_len)?
        .checked_add(EXTERIOR_LEN)?;
    let mut cursor = at.checked_add(COUNT_LEN)?;
    if loop_count == 0
        || usize::try_from(loop_count)
            .ok()?
            .checked_mul(minimum_loop_len)?
            .checked_add(cursor)?
            > bytes.len()
    {
        return None;
    }
    let mut loops = Vec::new();
    for _ in 0..loop_count {
        let (mut ring, next) =
            parse_sketch_profile_region_members(bytes, cursor, EXTERIOR_LEN, member_len)?;
        let &exterior = bytes.get(next).filter(|byte| matches!(byte, 0 | 1))?;
        ring.region_ordinal = region_ordinal;
        ring.hole = exterior == 0;
        loops.push(ring);
        cursor = next.checked_add(EXTERIOR_LEN)?;
    }
    Some((loops, cursor))
}

struct RawRegionEntry {
    offset: usize,
    kind: u32,
    primary_id: u64,
    secondary_id: u64,
    words: [u32; 3],
}

fn read_region_entry(view: &mut View<'_>, member_len: usize) -> Option<RawRegionEntry> {
    const _: () = assert!(
        region_member::CURVE_PRIMARY_ID == 4
            && region_member::ZERO_WORD_AFTER_PRIMARY == 8
            && region_member::CURVE_SECONDARY_ID == 12
            && region_member::ZERO_WORD_AFTER_SECONDARY == 16
    );
    let offset = view.position();
    let kind = view.u32_le()?;
    let primary_id = view.u64_le()?;
    let secondary_id = view.u64_le()?;
    let words = [view.u32_le()?, view.u32_le()?, view.u32_le()?];
    if member_len == 40 && view.take(8) != Some(&[0; 8][..]) {
        return None;
    }
    Some(RawRegionEntry {
        offset,
        kind,
        primary_id,
        secondary_id,
        words,
    })
}

pub(super) fn parse_sketch_profile_region_members(
    bytes: &[u8],
    cursor: usize,
    trailing_minimum_len: usize,
    member_len: usize,
) -> Option<(DesignSketchProfileRegion, usize)> {
    let mut view = View::over_retained(bytes);
    view.seek(cursor)?;
    let member_count_offset = view.position();
    let member_count = usize::try_from(view.u32_le()?).ok()?;
    if member_count == 0 {
        return None;
    }
    let member_run_len = member_count.checked_mul(member_len)?;
    if view
        .position()
        .checked_add(member_run_len)?
        .checked_add(trailing_minimum_len)?
        > bytes.len()
    {
        return None;
    }
    let mut members = Vec::new();
    for _ in 0..member_count {
        let entry = read_region_entry(&mut view, member_len)?;
        let curve_primary_id = std::num::NonZeroU32::new(u32::try_from(entry.primary_id).ok()?)?;
        let curve_secondary_id = u32::try_from(entry.secondary_id).ok()?;
        if !valid_member_form(entry.kind, member_len) || !matches!(entry.words[0], 0 | 1) {
            return None;
        }
        members.push(DesignSketchProfileRegionMember {
            kind: entry.kind,
            kind_offset: u64::try_from(entry.offset).ok()?,
            curve_primary_id,
            curve_primary_id_offset: u64::try_from(
                entry
                    .offset
                    .checked_add(region_member::CURVE_PRIMARY_ID)?,
            )
            .ok()?,
            curve_secondary_id: std::num::NonZeroU32::new(curve_secondary_id),
            incidence_flag: entry.words[0] == 1,
            incidence_values: [
                cadmpeg_f3d_native::records::topology::sketch_profile::DesignRegionIncidence::try_from(
                    entry.words[1],
                )
                .ok()?,
                cadmpeg_f3d_native::records::topology::sketch_profile::DesignRegionIncidence::try_from(
                    entry.words[2],
                )
                .ok()?,
            ],
            incidence_words_offset: u64::try_from(
                entry
                    .offset
                    .checked_add(region_member::ZERO_WORD_AFTER_PRIMARY)?,
            )
            .ok()?,
        });
    }
    Some((
        DesignSketchProfileRegion {
            member_count_offset: u64::try_from(member_count_offset).ok()?,
            members,
            region_ordinal: 0,
            hole: false,
        },
        view.position(),
    ))
}

pub(super) const TYPED_PROFILE_CHAIN_MARKER: [u8; 6] = [1, 1, 1, 0, 0, 0];

pub(crate) fn decode_profile_curve_selections(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    groups: &[DesignConstructionOperandGroup],
    headers: &OperandHeaderIndex,
) -> Result<
    Vec<cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveSelection>,
    CodecError,
> {
    let mut records_by_stream = HashMap::new();
    let mut out = Vec::new();
    for group in groups {
        let Some(stream) = native_stream(&group.id) else {
            continue;
        };
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        for (ordinal, record_index) in group
            .members()
            .iter()
            .map(|member| member.value)
            .enumerate()
        {
            let Ok(ordinal) = u32::try_from(ordinal) else {
                continue;
            };
            let Some(header) = headers.get(&(stream, record_index)) else {
                continue;
            };
            let Ok(start) = usize::try_from(header.byte_offset) else {
                continue;
            };
            let Some(mut reference_end) = start.checked_add(typed_selection::IDENTITY_REFERENCE)
            else {
                continue;
            };
            if take_reference(bytes, &mut reference_end)
                .and_then(|reference| reference.local().map(|(target, _)| target))
                != record_index.checked_add(3).map(u64::from)
            {
                continue;
            }
            let records = records_by_stream
                .entry(stream)
                .or_insert_with(|| IndexedRecordOffsets::build(bytes));
            let Some(mut selection) =
                parse_profile_curve_selection(ctx, bytes, records, group, ordinal, header)?
            else {
                continue;
            };
            selection.id = design_record_id(
                &entry.name,
                ":design-profile-curve-selection#",
                header.byte_offset,
            );
            out.push(selection);
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

const ASSUMED_ENTRY_KIND: u32 = 0;
const TYPED_ENTRY_KINDS: &[u32] = &[ASSUMED_ENTRY_KIND, 2];
const COMPACT_ENTRY_KINDS: &[u32] = &[3];

pub(crate) fn profile_entry_kind_losses(
    selections: &[cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveSelection],
) -> impl Iterator<Item = cadmpeg_ir::report::loss::LossNote> + '_ {
    selections.iter().filter_map(|selection| {
        let kind = selection
            .regions()
            .flatten()
            .flat_map(|loop_| &loop_.entries)
            .find_map(|entry| entry.assumed_kind)?;
        Some(crate::loss::F3dLossCode::FeatureProfileEntryKindAssumed.note(format!(
            "Profile selection {} stores curve entries of kind {kind}, which are read as entries of kind 2 (DR-124).",
            selection.id
        )))
    })
}

pub(super) fn parse_profile_curve_selection_prefix(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    group: &DesignConstructionOperandGroup,
    group_member_ordinal: u32,
    header: &DesignRecordHeader,
) -> Option<(
    cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveSelection,
    usize,
    usize,
    &'static [u32],
)> {
    let Ok(start) = usize::try_from(header.byte_offset) else {
        return None;
    };
    let record_index = header.record_index;
    let (Some(scope_index), Some(identity_index)) =
        (record_index.checked_add(1), record_index.checked_add(3))
    else {
        return None;
    };
    let mut after_reference = start.checked_add(compact_profile_selection::IDENTITY_REFERENCE)?;
    let reference = take_reference(bytes, &mut after_reference)?;
    let (target, inline_type) = reference.local()?;
    let typed = inline_type.is_some();
    let (
        selection_zero,
        selection_reference,
        constant_one,
        asset_at,
        chain_zero,
        chain_marker,
        sketch_reference,
        identity_zero,
        selection_back_reference,
        group_count,
    ) = if typed {
        (
            typed_selection::ZERO_RUN_10,
            typed_selection::IDENTITY_REFERENCE,
            typed_selection::CONSTANT_ONE,
            typed_selection::LEN,
            typed_chain::ZERO_RUN_14,
            typed_chain::CHAIN_MARKER,
            typed_chain::SKETCH_SCOPE_REFERENCE,
            typed_identity::ZERO_RUN_10,
            typed_identity::SELECTION_REFERENCE,
            typed_identity::REGION_GROUP_COUNT,
        )
    } else {
        (
            compact_profile_selection::ZERO_RUN_10,
            compact_profile_selection::IDENTITY_REFERENCE,
            compact_profile_selection::CONSTANT_ONE,
            compact_profile_selection::LEN,
            compact_profile_chain::ZERO_RUN_14,
            compact_profile_chain::CHAIN_MARKER,
            compact_profile_chain::SKETCH_SCOPE_REFERENCE,
            compact_profile_identity::ZERO_RUN_10,
            compact_profile_identity::SELECTION_REFERENCE,
            compact_profile_identity::REGION_GROUP_COUNT,
        )
    };
    let reference_target = |at| {
        let mut end = at;
        let reference = take_reference(bytes, &mut end)?;
        let (target, inline_type) = reference.local()?;
        (inline_type.is_some() == typed).then_some((u32::try_from(target).ok()?, end))
    };
    let constant_one_at = start.checked_add(constant_one)?;
    if bytes.get(start.checked_add(selection_zero)?..start.checked_add(selection_reference)?)
        != Some(&[0; 10][..])
        || target != u64::from(identity_index)
        || after_reference != constant_one_at
        || View::u32_le_at(bytes, constant_one_at) != Some(1)
    {
        return None;
    }
    let (_, after_asset) = lp_utf16_bounded(bytes, start.checked_add(asset_at)?, 36..=36)?;
    let (owner_text, _) = lp_utf16_bounded(bytes, after_asset, 1..=20)?;
    if !owner_text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let scope_at = records.sole_start(bytes, scope_index)?;
    let chain_marker_at = scope_at.checked_add(chain_marker)?;
    let sketch_reference_at = scope_at.checked_add(sketch_reference)?;
    if bytes.get(scope_at.checked_add(chain_zero)?..chain_marker_at) != Some(&[0; 14][..])
        || bytes.get(chain_marker_at..sketch_reference_at) != Some(&TYPED_PROFILE_CHAIN_MARKER[..])
    {
        return None;
    }
    let (sketch_scope_record_index, _) = reference_target(sketch_reference_at)?;
    let scope_sketch_containers = match records.sole_start(bytes, sketch_scope_record_index) {
        Some(at) if typed => typed_sketch_container_references(bytes, at),
        _ => Vec::new(),
    };
    let identity_at = records.sole_start(bytes, identity_index)?;
    let identity_zero_at = identity_at.checked_add(identity_zero)?;
    let selection_back_at = identity_at.checked_add(selection_back_reference)?;
    let (identity_target, groups_start) = reference_target(selection_back_at)?;
    if bytes.get(identity_zero_at..selection_back_at) != Some(&[0; 10][..])
        || identity_target != record_index
        || groups_start != identity_at.checked_add(group_count)?
    {
        return None;
    }
    let identity_end = next_indexed_record_offset(bytes, identity_zero_at)?;
    if !typed && indexed_record_header_at(bytes, identity_end)?.record_index != identity_index {
        return None;
    }
    let lost_reference_records = if typed {
        record_index
            .checked_add(2)
            .and_then(|status_index| records.sole_start(bytes, status_index))
            .map(|status_at| {
                lost_references(bytes, records, status_at)
                    .into_iter()
                    .filter(|(_, marker)| *marker == PROFILE_REFERENCE_LOST)
                    .map(|(record, _)| record)
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    Some((
        DesignProfileCurveSelection {
            id: String::new(),
            scope_record_index: group.scope_record_index,
            group_record_index: group.record_index,
            group_member_ordinal,
            record_index,
            byte_offset: header.byte_offset,
            owner_text_offset: cadmpeg_core::decode::u64_from_index(
                after_asset.checked_add(4_usize)?,
            ),
            owner_text,
            sketch_scope_record_index,
            sketch_scope_offset: cadmpeg_core::decode::u64_from_index(
                sketch_reference_at.checked_add(1_usize)?,
            ),
            scope_sketch_containers,
            identity_record_offset: cadmpeg_core::decode::u64_from_index(identity_at),
            identity_end_offset: cadmpeg_core::decode::u64_from_index(identity_end),
            lost_reference_records,
            groups: Vec::new(),
        },
        identity_end,
        groups_start,
        if typed {
            TYPED_ENTRY_KINDS
        } else {
            COMPACT_ENTRY_KINDS
        },
    ))
}

pub(super) fn typed_sketch_container_references(bytes: &[u8], record_at: usize) -> Vec<u32> {
    use cadmpeg_f3d_native::bytes::{typed_local_reference, TYPED_LOCAL_REFERENCE_LEN};
    let mut containers = Vec::new();
    let Some(mut at) = record_at.checked_add(indexed_header::LEN) else {
        return containers;
    };
    let Some(end) = next_indexed_record_offset(bytes, at) else {
        return containers;
    };
    while at
        .checked_add(TYPED_LOCAL_REFERENCE_LEN)
        .is_some_and(|ref_end| ref_end <= end)
    {
        if bytes.get(at) == Some(&1) {
            if let Some((target, guid)) = typed_local_reference(bytes, at) {
                if guid
                    .eq_ignore_ascii_case(crate::design::decode::sketch::SKETCH_CONTAINER_TYPE_GUID)
                {
                    if !containers.contains(&target) {
                        containers.push(target);
                    }
                    let Some(next) = at.checked_add(TYPED_LOCAL_REFERENCE_LEN) else {
                        break;
                    };
                    at = next;
                    continue;
                }
            }
        }
        let Some(next) = at.checked_add(1_usize) else {
            break;
        };
        at = next;
    }
    containers
}

pub(super) fn parse_profile_curve_selection(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    group: &DesignConstructionOperandGroup,
    ordinal: u32,
    header: &DesignRecordHeader,
) -> Result<
    Option<cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveSelection>,
    CodecError,
> {
    let Some((mut selection, end, groups_start, entry_kinds)) =
        parse_profile_curve_selection_prefix(bytes, records, group, ordinal, header)
    else {
        return Ok(None);
    };
    if entry_kinds == COMPACT_ENTRY_KINDS {
        let Some(paired_at) = usize::try_from(selection.byte_offset)
            .ok()
            .and_then(|start| start.checked_add(indexed_header::LEN))
            .and_then(|start| next_indexed_record_offset(bytes, start))
        else {
            return Ok(None);
        };
        if parse_sketch_profile_region_selection(bytes, header.record_index, paired_at)
            .is_some_and(|selection| !selection.has_secondary_identity())
        {
            return Ok(None);
        }
    }
    let Some(groups) = parse_profile_region_groups(ctx, bytes, groups_start, end, entry_kinds)?
    else {
        return Ok(None);
    };
    selection.groups = groups;
    Ok(selection.valid_layout().then_some(selection))
}

pub(super) const MIN_PROFILE_REGION_BYTES: usize = 49;

pub(super) fn parse_profile_region(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    view: &mut View<'_>,
    entry_kinds: &[u32],
) -> Result<
    Option<Vec<cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveLoop>>,
    CodecError,
> {
    use cadmpeg_f3d_native::records::topology::entity_selection::{
        DesignProfileCurveEntry, DesignProfileCurveLoop,
    };
    macro_rules! field {
        ($value:expr) => {
            match $value {
                Some(value) => value,
                None => return Ok(None),
            }
        };
    }
    let count = field!(view.u32_le());
    let count = field!(view.counted(u64::from(count), 45)).get();
    if count == 0 {
        return Ok(None);
    }
    let mut loops = ctx.alloc_filled(
        count,
        DesignProfileCurveLoop::default(),
        "F3D profile loops",
    )?;
    for loop_ in &mut loops {
        let count = field!(view.u32_le());
        let count = field!(view.counted(u64::from(count), 40)).get();
        if count == 0 {
            return Ok(None);
        }
        loop_.entries = ctx.alloc_filled(
            count,
            DesignProfileCurveEntry::default(),
            "F3D profile curve entries",
        )?;
        for entry in &mut loop_.entries {
            let raw = field!(read_region_entry(view, 40));
            if !entry_kinds.contains(&raw.kind) {
                return Ok(None);
            }
            let primary_id_offset = field!(raw.offset.checked_add(region_member::CURVE_PRIMARY_ID));
            *entry = DesignProfileCurveEntry {
                primary_id: raw.primary_id,
                primary_id_offset: cadmpeg_core::decode::u64_from_index(primary_id_offset),
                secondary_id: raw.secondary_id,
                entry_fields: raw.words,
                assumed_kind: (raw.kind == ASSUMED_ENTRY_KIND).then_some(raw.kind),
            };
        }
        loop_.outer = match view.u8() {
            Some(0) => false,
            Some(1) => true,
            _ => return Ok(None),
        };
    }
    Ok(Some(loops))
}

pub(super) fn parse_profile_region_groups(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    bytes: &[u8],
    start: usize,
    end: usize,
    entry_kinds: &[u32],
) -> Result<
    Option<Vec<cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileRegionGroup>>,
    CodecError,
> {
    use cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileRegionGroup;
    macro_rules! field {
        ($value:expr) => {
            match $value {
                Some(value) => value,
                None => return Ok(None),
            }
        };
    }
    let mut view = field!(View::over_retained(bytes).child(start, end));
    let count = field!(view.u32_le());
    let count = field!(view.counted(
        u64::from(count),
        field!(MIN_PROFILE_REGION_BYTES.checked_add(4_usize)),
    ))
    .get();
    if count == 0 {
        return Ok(None);
    }
    let mut groups = Vec::new();
    for _ in 0..count {
        let mut after_count = view;
        let is_lone = after_count.u32_le() == Some(0);
        let first = if is_lone {
            view = after_count;
            Vec::new()
        } else {
            field!(parse_profile_region(ctx, &mut view, entry_kinds)?)
        };
        let count = field!(view.u32_le());
        let count = field!(view.counted(u64::from(count), MIN_PROFILE_REGION_BYTES)).get();
        let mut further = ctx.alloc_filled(count, Vec::new(), "F3D profile regions")?;
        for region in &mut further {
            *region = field!(parse_profile_region(ctx, &mut view, entry_kinds)?);
        }
        if !is_lone {
            groups.push(DesignProfileRegionGroup {
                region: first,
                further,
                ..DesignProfileRegionGroup::default()
            });
            continue;
        }
        if further.is_empty() {
            return Ok(None);
        }
        for (ordinal, region) in (0_u32..).zip(further) {
            groups.push(DesignProfileRegionGroup {
                region,
                lone_ordinal: Some(ordinal),
                ..DesignProfileRegionGroup::default()
            });
        }
    }
    Ok((view.remaining() == 0).then_some(groups))
}

pub(super) const SKETCHLESS_PROFILE_CHAIN_MARKER: [u8; 6] = [1, 1, 0, 0, 0, 0];

/// The asset GUID and the owner text of a selection whose chain record names no
/// Sketch.
fn sketchless_profile_selection(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    header: &DesignRecordHeader,
) -> Option<(String, String)> {
    use crate::layout::compact_reference_sketchless_profile_chain_record as compact_chain;
    use crate::layout::typed_reference_sketchless_profile_chain_record as typed_chain;
    let start = usize::try_from(header.byte_offset).ok()?;
    let record_index = header.record_index;
    let chain_index = record_index.checked_add(1)?;
    let identity_index = record_index.checked_add(3)?;
    let local_target = |at: usize| {
        let mut end = at;
        let reference = take_reference(bytes, &mut end)?;
        let (target, inline_type) = reference.local()?;
        Some((target, inline_type.is_some(), end))
    };
    let (target, typed, after_reference) =
        local_target(start.checked_add(typed_selection::IDENTITY_REFERENCE)?)?;
    let (constant_one, asset_at, zero_run, marker, selection_reference) = if typed {
        (
            typed_selection::CONSTANT_ONE,
            typed_selection::LEN,
            typed_chain::ZERO_RUN_14,
            typed_chain::CHAIN_MARKER,
            typed_chain::SELECTION_REFERENCE,
        )
    } else {
        (
            compact_profile_selection::CONSTANT_ONE,
            compact_profile_selection::LEN,
            compact_chain::ZERO_RUN_14,
            compact_chain::CHAIN_MARKER,
            compact_chain::SELECTION_REFERENCE,
        )
    };
    let constant_one_at = start.checked_add(constant_one)?;
    if bytes.get(
        start.checked_add(typed_selection::ZERO_RUN_10)?
            ..start.checked_add(typed_selection::IDENTITY_REFERENCE)?,
    ) != Some(&[0; 10][..])
        || target != u64::from(identity_index)
        || after_reference != constant_one_at
        || View::u32_le_at(bytes, constant_one_at) != Some(1)
    {
        return None;
    }
    let (asset_guid, after_asset) = lp_utf16_bounded(bytes, start.checked_add(asset_at)?, 36..=36)?;
    let (owner_text, _) = lp_utf16_bounded(bytes, after_asset, 1..=36)?;
    if !(owner_text.len() <= 20 && owner_text.bytes().all(|byte| byte.is_ascii_digit())
        || cadmpeg_core::text::is_guid_hyphenated(&owner_text))
    {
        return None;
    }
    let chain_at = records.sole_start(bytes, chain_index)?;
    let chain_marker_at = chain_at.checked_add(marker)?;
    let chain_selection_at = chain_at.checked_add(selection_reference)?;
    let chain_reference = local_target(chain_selection_at)?;
    if bytes.get(chain_at.checked_add(zero_run)?..chain_marker_at) != Some(&[0; 14][..])
        || bytes.get(chain_marker_at..chain_selection_at)
            != Some(&SKETCHLESS_PROFILE_CHAIN_MARKER[..])
        || chain_reference.0 != u64::from(record_index)
        || chain_reference.1 != typed
    {
        return None;
    }
    Some((asset_guid, owner_text))
}

/// The selection of an Extrude whose sole profile member names no Sketch, or
/// one that the Design does not register, with its stored rings.
pub(crate) struct SketchlessProfile {
    pub(crate) scope_id: String,
    /// Empty for a Sketch that the Design does not register.
    pub(crate) asset_guid: String,
    /// Whether the asset GUID is not the one of the Design.
    pub(crate) is_foreign: bool,
    pub(crate) owner_text: String,
    /// The profile normal that the scope stores.
    pub(crate) normal: cadmpeg_ir::math::Vector3,
    pub(crate) groups: Vec<DesignProfileRegionGroup>,
    /// The number of selected faces, for a selection of faces that the design
    /// lost and uses from its cache. Such a selection has no groups.
    pub(crate) cached_faces: Option<usize>,
    /// Whether an occurrence can turn the normal in the component of the
    /// Extrude.
    pub(crate) is_turned: bool,
}

pub(crate) fn sketchless_profiles(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    groups: &[DesignConstructionOperandGroup],
    headers: &[DesignRecordHeader],
    extrusions: &[crate::design::extrusions::Extrusion<'_>],
    lost: &LostReferences,
) -> Result<Vec<SketchlessProfile>, CodecError> {
    use crate::design::decode::scopes::extrude::pick_normal::pick_normal;

    let headers = indexed_operand_headers(headers);
    let mut found = Vec::new();
    let scope_groups = ScopeGroups::of(groups);
    for extrusion in extrusions {
        let scope = extrusion.scope;
        let Some((stream, prologue)) = native_stream(&scope.id).zip(scope.extrude_prologue())
        else {
            continue;
        };
        let Some(member) = sole_profile_group(extrusion, &scope_groups).and_then(sole_member)
        else {
            continue;
        };
        if !gives_way_to_rings(&extrusion.profile, lost.selects_nothing(stream, member)) {
            continue;
        }
        let Some(header) = headers.get(&(stream, member)) else {
            continue;
        };
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        let records = scan.design_record_offsets(&entry.name)?;
        let Some((asset_guid, owner_text)) = sketchless_profile_selection(bytes, &records, header)
        else {
            continue;
        };
        if cadmpeg_core::text::is_guid_hyphenated(&owner_text) {
            continue;
        }
        let Some((normal, _)) = pick_normal(bytes, prologue) else {
            continue;
        };
        let Some(groups) = sketchless_rings(ctx, bytes, &records, header.record_index)? else {
            continue;
        };
        found.push(SketchlessProfile {
            scope_id: scope.id.clone(),
            is_foreign: is_foreign_asset(&asset_guid, scan.design_asset_guid()),
            asset_guid,
            owner_text,
            normal,
            groups,
            cached_faces: None,
            is_turned: false,
        });
    }
    Ok(found)
}

impl SketchlessProfile {
    /// The stored kind of an entry whose kind is read by assumption. The curve
    /// selection of a Sketch that the Design does not register reports it.
    pub(crate) fn assumed_kind(&self) -> Option<u32> {
        if self.asset_guid.is_empty() {
            return None;
        }
        self.groups
            .iter()
            .flat_map(|group| std::iter::once(&group.region).chain(&group.further))
            .flatten()
            .flat_map(|ring| &ring.entries)
            .find_map(|entry| entry.assumed_kind)
    }
}

/// Whether the stored rings of a selection without a Sketch can give the profile
/// of an Extrude that is read as `profile`. The local identities beside a
/// selection of Sketch curves name no face, so a face that the design lost gives
/// way.
fn gives_way_to_rings(profile: &crate::design::profiles::ProfileRef, is_lost: bool) -> bool {
    use crate::design::profiles::{PlanarProfileRef, ProfileRef};

    match profile {
        ProfileRef::Planar(PlanarProfileRef::Native(_)) => true,
        ProfileRef::Planar(
            PlanarProfileRef::HistoricalFaces { .. } | PlanarProfileRef::Faces(_),
        ) => is_lost,
        _ => false,
    }
}

/// The record indices of the sole profile group of `extrusion` and of its sole
/// member, when the profile is not read.
fn sole_native_member(
    extrusion: &crate::design::extrusions::Extrusion<'_>,
    groups: &ScopeGroups<'_>,
) -> Option<(u32, u32)> {
    let group = sole_native_group(extrusion, groups)?;
    Some((group.record_index, sole_member(group)?))
}

fn sole_member(group: &DesignConstructionOperandGroup) -> Option<u32> {
    match group.members() {
        [member] => Some(member.value),
        _ => None,
    }
}

/// The sole profile group of `extrusion`, when the profile is not read.
fn sole_native_group<'g>(
    extrusion: &crate::design::extrusions::Extrusion<'_>,
    groups: &ScopeGroups<'g>,
) -> Option<&'g DesignConstructionOperandGroup> {
    use crate::design::profiles::{PlanarProfileRef, ProfileRef};

    matches!(
        extrusion.profile,
        ProfileRef::Planar(PlanarProfileRef::Native(_))
    )
    .then(|| sole_profile_group(extrusion, groups))
    .flatten()
}

fn sole_profile_group<'g>(
    extrusion: &crate::design::extrusions::Extrusion<'_>,
    groups: &ScopeGroups<'g>,
) -> Option<&'g DesignConstructionOperandGroup> {
    let mut profiles = groups
        .of_scope(extrusion.scope)
        .iter()
        .copied()
        .filter(|group| group.extrude_role() == Some(DesignExtrudeOperandRole::Profile));
    let (Some(group), None) = (profiles.next(), profiles.next()) else {
        return None;
    };
    Some(group)
}

/// The selections that name curves of a Sketch by an entity suffix that the
/// Design registers for no Sketch. A Base Feature can hold such a Sketch: the
/// chain record then names the result owner of the Base Feature.
pub(crate) fn unregistered_sketch_profiles(
    scan: &ContainerScan<'_>,
    groups: &[DesignConstructionOperandGroup],
    curves: &[DesignProfileCurveSelection],
    entities: &[DesignEntityHeader],
    extrusions: &[crate::design::extrusions::Extrusion<'_>],
) -> Result<Vec<SketchlessProfile>, CodecError> {
    use crate::design::decode::scopes::extrude::pick_normal::pick_normal;

    let mut found = Vec::new();
    let scope_groups = ScopeGroups::of(groups);
    for extrusion in extrusions {
        let scope = extrusion.scope;
        let Some((stream, prologue)) = native_stream(&scope.id).zip(scope.extrude_prologue())
        else {
            continue;
        };
        let Some((group, member)) = sole_native_member(extrusion, &scope_groups) else {
            continue;
        };
        let mut selections = curves.iter().filter(|selection| {
            selection.record_index == member
                && selection.group_record_index == group
                && selection.scope_record_index == scope.record_index
                && native_stream(&selection.id) == Some(stream)
        });
        let (Some(selection), None) = (selections.next(), selections.next()) else {
            continue;
        };
        let Ok(owner) = selection.owner_text.parse::<u64>() else {
            continue;
        };
        if entities.iter().any(|entity| {
            entity.entity_id.suffix() == owner && native_stream(&entity.id) == Some(stream)
        }) {
            continue;
        }
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let Some((normal, _)) = pick_normal(scan.entry_bytes(&entry.name)?, prologue) else {
            continue;
        };
        found.push(SketchlessProfile {
            scope_id: scope.id.clone(),
            asset_guid: String::new(),
            is_foreign: false,
            owner_text: selection.owner_text.clone(),
            normal,
            groups: selection.groups.clone(),
            cached_faces: None,
            is_turned: false,
        });
    }
    Ok(found)
}

/// The Sketch-profile operands that name a Sketch that the Design does not
/// register, each the sole profile member of an Extrude that is not in `read`.
pub(crate) fn absent_sketch_operands(
    scan: &ContainerScan<'_>,
    groups: &[DesignConstructionOperandGroup],
    extrusions: &[crate::design::extrusions::Extrusion<'_>],
    read: &[SketchlessProfile],
) -> Result<Vec<SketchlessProfile>, CodecError> {
    use crate::design::decode::scopes::extrude::pick_normal::pick_normal;

    let mut found = Vec::new();
    let scope_groups = ScopeGroups::of(groups);
    for extrusion in extrusions {
        let scope = extrusion.scope;
        let Some([operand]) = scope.extrude_native_profiles() else {
            continue;
        };
        let is_sole = sole_native_member(extrusion, &scope_groups)
            .is_some_and(|(_, member)| member == operand.record_index);
        if !is_sole || !operand.sketch_absent || read.iter().any(|held| held.scope_id == scope.id) {
            continue;
        }
        let Some(((selection, stream), prologue)) = operand
            .region_selection
            .as_ref()
            .zip(native_stream(&scope.id))
            .zip(scope.extrude_prologue())
        else {
            continue;
        };
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let Some((normal, _)) = pick_normal(scan.entry_bytes(&entry.name)?, prologue) else {
            continue;
        };
        found.push(SketchlessProfile {
            scope_id: scope.id.clone(),
            is_foreign: is_foreign_asset(operand.asset_id.as_str(), scan.design_asset_guid()),
            asset_guid: operand.asset_id.as_str().to_owned(),
            owner_text: operand.entity_id.suffix().to_string(),
            normal,
            groups: region_groups(selection),
            cached_faces: None,
            is_turned: false,
        });
    }
    Ok(found)
}

/// The profiles of Extrudes that are not in `read` and whose members all select
/// faces that the design lost and uses from its cache.
pub(crate) fn cached_face_profiles(
    scan: &ContainerScan<'_>,
    groups: &[DesignConstructionOperandGroup],
    extrusions: &[crate::design::extrusions::Extrusion<'_>],
    lost: &LostReferences,
    read: &[SketchlessProfile],
) -> Result<Vec<SketchlessProfile>, CodecError> {
    use crate::design::decode::scopes::extrude::pick_normal::pick_normal;

    let mut found = Vec::new();
    let scope_groups = ScopeGroups::of(groups);
    for extrusion in extrusions {
        let scope = extrusion.scope;
        let Some((stream, prologue)) = native_stream(&scope.id).zip(scope.extrude_prologue())
        else {
            continue;
        };
        let Some(group) = sole_native_group(extrusion, &scope_groups) else {
            continue;
        };
        let members = group.members();
        let is_cached = members
            .iter()
            .all(|member| lost.uses_cache(stream, member.value));
        let is_read = read.iter().any(|held| held.scope_id == scope.id);
        if members.is_empty() || !is_cached || is_read {
            continue;
        }
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let Some((normal, _)) = pick_normal(scan.entry_bytes(&entry.name)?, prologue) else {
            continue;
        };
        found.push(SketchlessProfile {
            scope_id: scope.id.clone(),
            asset_guid: String::new(),
            is_foreign: false,
            owner_text: String::new(),
            normal,
            groups: Vec::new(),
            cached_faces: Some(members.len()),
            is_turned: false,
        });
    }
    Ok(found)
}

/// The selected regions of a Sketch-profile operand as region groups.
fn region_groups(selection: &DesignSketchProfileRegionSelection) -> Vec<DesignProfileRegionGroup> {
    let region = |rings: &[&DesignSketchProfileRegion]| {
        rings
            .iter()
            .map(|ring| DesignProfileCurveLoop {
                entries: ring.members.iter().map(curve_entry).collect(),
                outer: !ring.hole,
            })
            .collect::<Vec<_>>()
    };
    selection
        .selected_regions()
        .iter()
        .map(|selected| DesignProfileRegionGroup {
            region: region(&selected.own),
            further: selected.atomic.iter().map(|rings| region(rings)).collect(),
            ..DesignProfileRegionGroup::default()
        })
        .collect()
}

fn curve_entry(member: &DesignSketchProfileRegionMember) -> DesignProfileCurveEntry {
    let [second, third] = member.incidence_values.map(u32::from);
    DesignProfileCurveEntry {
        primary_id: member.curve_primary_id.get().into(),
        primary_id_offset: member.curve_primary_id_offset,
        secondary_id: member
            .curve_secondary_id
            .map_or(0, |secondary| secondary.get().into()),
        entry_fields: [u32::from(member.incidence_flag), second, third],
        assumed_kind: (member.kind == ASSUMED_MEMBER_KIND).then_some(member.kind),
    }
}

/// The region groups of the identity record behind the selection record
/// `record_index`.
fn sketchless_rings(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_index: u32,
) -> Result<
    Option<Vec<cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileRegionGroup>>,
    CodecError,
> {
    let Some((start, end)) = sketchless_rings_span(bytes, records, record_index) else {
        return Ok(None);
    };
    for kinds in [TYPED_ENTRY_KINDS, COMPACT_ENTRY_KINDS] {
        if let Some(groups) = parse_profile_region_groups(ctx, bytes, start, end, kinds)? {
            return Ok(Some(groups));
        }
    }
    Ok(None)
}

fn sketchless_rings_span(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_index: u32,
) -> Option<(usize, usize)> {
    let identity_index = record_index.checked_add(3)?;
    let identity_at = records.sole_start(bytes, identity_index)?;
    let zeros = identity_at.checked_add(compact_profile_identity::ZERO_RUN_10)?;
    let mut start = identity_at.checked_add(compact_profile_identity::SELECTION_REFERENCE)?;
    if bytes.get(zeros..start) != Some(&[0; 10][..]) {
        return None;
    }
    let (target, _) = take_reference(bytes, &mut start)?.local()?;
    let end = next_indexed_record_offset(bytes, zeros)?;
    (target == u64::from(record_index)
        && indexed_record_header_at(bytes, end)?.record_index == identity_index)
        .then_some((start, end))
}

fn is_foreign_asset(asset_guid: &str, design_asset_guid: Option<&str>) -> bool {
    design_asset_guid.is_some_and(|design| !design.eq_ignore_ascii_case(asset_guid))
}

pub(super) fn sketchless_profile_selection_loss(
    selection_record: u32,
    feature: &str,
    asset_guid: &str,
    design_asset_guid: Option<&str>,
) -> LossNote {
    let message = if is_foreign_asset(asset_guid, design_asset_guid) {
        format!(
            "Feature {feature}: profile selection record {selection_record} has a chain record that names no Sketch; its asset GUID {asset_guid} is not the Design's asset GUID, and the profile stays native."
        )
    } else {
        format!(
            "Feature {feature}: profile selection record {selection_record} has a chain record that names no Sketch, and the profile stays native."
        )
    };
    crate::loss::F3dLossCode::FeatureExtrudeProfileSketchAbsent
        .note(message)
        .with_entity(feature)
}

pub(crate) fn sketchless_profile_selection_losses(
    scan: &ContainerScan,
    scopes: &[DesignParameterScope],
    groups: &[DesignConstructionOperandGroup],
    headers: &OperandHeaderIndex,
    extrusions: &[crate::design::extrusions::Extrusion<'_>],
) -> Result<Vec<LossNote>, CodecError> {
    use crate::design::profiles::{PlanarProfileRef, ProfileRef};

    let native_profiles = extrusions
        .iter()
        .filter(|extrusion| {
            matches!(
                extrusion.profile,
                ProfileRef::Planar(PlanarProfileRef::Native(_))
            )
        })
        .map(|extrusion| (extrusion.scope.id.as_str(), &extrusion.feature))
        .collect::<HashMap<_, _>>();
    let extrude_scopes = scopes
        .iter()
        .filter(|scope| design_feature_family(&scope.kind()) == Some(DesignFeatureFamily::Extrude))
        .filter_map(|scope| {
            let feature = *native_profiles.get(scope.id.as_str())?;
            Some(((native_stream(&scope.id)?, scope.record_index), feature))
        })
        .collect::<HashMap<_, _>>();
    let mut records_by_stream = HashMap::new();
    let mut losses = Vec::new();
    for group in groups {
        let Some(stream) = native_stream(&group.id) else {
            continue;
        };
        let Some(feature) = extrude_scopes
            .get(&(stream, group.scope_record_index))
            .filter(|_| group.extrude_role() == Some(DesignExtrudeOperandRole::Profile))
        else {
            continue;
        };
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        for member in group.members() {
            let Some(header) = headers.get(&(stream, member.value)) else {
                continue;
            };
            let records = records_by_stream
                .entry(stream)
                .or_insert_with(|| IndexedRecordOffsets::build(bytes));
            let Some((asset_guid, _)) = sketchless_profile_selection(bytes, records, header) else {
                continue;
            };
            losses.push(sketchless_profile_selection_loss(
                header.record_index,
                feature.as_str(),
                &asset_guid,
                scan.design_asset_guid(),
            ));
        }
    }
    Ok(losses)
}

#[cfg(test)]
mod tests;
