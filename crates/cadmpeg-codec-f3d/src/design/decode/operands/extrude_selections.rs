// SPDX-License-Identifier: Apache-2.0
//! Extrude selection groups, members, and identity frames.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::construction_groups::take_record_reference;
use super::face_sources::OperandHeaderIndex;
use crate::container::ContainerScan;
use crate::design::decode::text::design_record_id;
use crate::design::{design_feature_family, DesignFeatureFamily};
use crate::layout::{
    extrude_selection_member_fixed_frame as extrude_member,
    typed_reference_extrude_selection_group_prefix as typed_group,
};
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::local_reference_len;
use cadmpeg_f3d_native::bytes::{is_guid_relaxed, lp_ascii_filtered_view, lp_utf16_bounded};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::identity::located_references_at;
use cadmpeg_f3d_native::records::sketch_geometry::{SketchCurveIdentity, SketchPoint};
use cadmpeg_f3d_native::records::sketch_relations::SketchRelationOperand;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandIdentity;
use cadmpeg_f3d_native::records::topology::extrude_selection::{
    DesignExtrudeSelectionGroup, DesignExtrudeSelectionMember, DesignExtrudeSelectionScopeTail,
};
use std::collections::{HashMap, HashSet};

pub(crate) fn decode_extrude_selection_groups(
    scan: &ContainerScan,
    scopes: &[DesignParameterScope],
    headers: &OperandHeaderIndex,
) -> Result<Vec<DesignExtrudeSelectionGroup>, CodecError> {
    let mut out = Vec::new();
    for scope in scopes.iter().filter(|scope| {
        design_feature_family(&scope.kind()) == Some(DesignFeatureFamily::Extrude)
            || scope.emboss_operand_construction().is_some()
    }) {
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        for (ordinal, record_index) in scope.reference_members().values().copied().enumerate() {
            if scope.emboss_operand_construction().is_some() && ordinal != 8 {
                continue;
            }
            let Ok(ordinal) = u32::try_from(ordinal) else {
                continue;
            };
            let Some(header) = headers.get(&(stream, record_index)) else {
                continue;
            };
            if let Some(group) = parse_extrude_selection_group(bytes, scope, ordinal, header)? {
                push_extrude_selection_group(&mut out, group, &entry.name, header.byte_offset);
            }
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

pub(super) fn push_extrude_selection_group(
    out: &mut Vec<DesignExtrudeSelectionGroup>,
    mut group: DesignExtrudeSelectionGroup,
    stream: &str,
    offset: u64,
) {
    group.id = design_record_id(stream, ":design-extrude-selection-group#", offset);
    out.push(group);
}

pub(super) fn parse_extrude_selection_group(
    bytes: &[u8],
    scope: &DesignParameterScope,
    scope_reference_ordinal: u32,
    header: &DesignRecordHeader,
) -> Result<Option<DesignExtrudeSelectionGroup>, CodecError> {
    let wire = (|| -> Option<
        Result<
            cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeSelectionGroupWire,
            CodecError,
        >,
    > {
        let start = usize::try_from(header.byte_offset).ok()?;
        let scope_reference_at = start.checked_add(typed_group::SCOPE_REFERENCE)?;
        if bytes.get(start.checked_add(typed_group::ZERO_RUN_10)?..scope_reference_at)? != [0; 10] {
            return None;
        }
        let typed = cadmpeg_f3d_native::bytes::typed_local_reference_target(bytes, scope_reference_at).is_some();
        let width = local_reference_len(typed);
        let reference = |at: usize| cadmpeg_f3d_native::bytes::local_reference_target(bytes, at, typed);
        if reference(scope_reference_at)? != scope.record_index {
            return None;
        }
        let member_count_at = scope_reference_at.checked_add(width)?;
        let (run, position) = located_references_at(bytes, member_count_at, typed)?;
        if run.is_empty() {
            return None;
        }
        let (members, member_offsets) = run
            .into_iter()
            .map(|member| (member.value, member.offset))
            .unzip::<_, _, Vec<_>, Vec<_>>();
        let opaque_scalar_at = position.checked_add(4_usize)?;
        let opaque_index = View::u32_le_at(bytes, position)?;
        let opaque_scalar = View::f64_le_at(bytes, opaque_scalar_at)?;
        if View::u32_le_at(bytes, position.checked_add(12_usize)?)? != opaque_index {
            return None;
        }
        let close = super::tail_marker::exact_selection_close(
            bytes,
            position.checked_add(16_usize)?,
            header.record_index,
            scope.record_index,
            None,
        )?;
        let variant = match close.separator {
            [0, 0] => None,
            [1, variant @ (0 | 1), 0] if !typed => Some(*variant != 0),
            _ => return None,
        };
        let paired_at = close.paired_at;
        let (paired_class_tag, after_paired_tag) =
            lp_ascii_filtered_view(bytes, paired_at, 0..=2000, u8::is_ascii_graphic)?;
        if View::u32_le_at(bytes, after_paired_tag)? != header.record_index {
            return None;
        }
        let paired_class_tag =
            crate::design::decode::text::class_tag_from_view(paired_class_tag).ok()?;
        Some(Ok(
            cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeSelectionGroupWire {
                id: String::new(),
                scope_record_index: scope.record_index,
                scope_reference_ordinal,
                record_index: header.record_index,
                byte_offset: header.byte_offset,
                class_tag: header.class_tag.clone().into(),
                member_count_offset: u64::try_from(member_count_at).ok()?,
                members,
                member_offsets,
                opaque_index,
                opaque_index_offset: u64::try_from(position).ok()?,
                opaque_scalar,
                opaque_scalar_offset: u64::try_from(opaque_scalar_at).ok()?,
                variant,
                typed_references: typed,
                paired_class_tag: paired_class_tag.into(),
                paired_byte_offset: u64::try_from(paired_at).ok()?,
            },
        ))
    })();
    let Some(wire) = wire else {
        return Ok(None);
    };
    Ok(DesignExtrudeSelectionGroup::try_from(wire?).ok())
}

pub(crate) fn decode_extrude_selection_members(
    scan: &ContainerScan,
    scopes: &[DesignParameterScope],
    groups: &[DesignExtrudeSelectionGroup],
    headers: &OperandHeaderIndex,
) -> Result<Vec<DesignExtrudeSelectionMember>, CodecError> {
    let extrude_scopes = scopes
        .iter()
        .filter_map(|scope| {
            (design_feature_family(&scope.kind()) == Some(DesignFeatureFamily::Extrude))
                .then(|| native_stream(&scope.id).map(|stream| (stream, scope.record_index)))
                .flatten()
        })
        .collect::<HashSet<_>>();
    let mut out = Vec::new();
    for group in groups {
        let Some(stream) = native_stream(&group.id) else {
            continue;
        };
        if !extrude_scopes.contains(&(stream, group.scope_record_index)) {
            continue;
        }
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
            if let Some(mut member) = parse_extrude_selection_member(bytes, group, ordinal, header)
            {
                member.id = design_record_id(
                    &entry.name,
                    ":design-extrude-selection-member#",
                    header.byte_offset,
                );

                out.push(member);
            }
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

pub(crate) fn member_geometry(
    member: &DesignExtrudeSelectionMember,
    stream: &str,
    sketch: u32,
    points: &[SketchPoint],
    curves: &[SketchCurveIdentity],
) -> Option<SketchRelationOperand> {
    let point_operands = points.iter().filter_map(|point| {
        (native_stream(&point.id) == Some(stream)
            && (point.owner_reference.is_none() || point.owner_reference == Some(sketch))
            && point.persistent_id() == Some(member.local_id))
        .then_some(SketchRelationOperand::Point {
            record_index: point.record_index,
            persistent_id: point.persistent_id(),
        })
    });
    let curve_operands = curves.iter().filter_map(|curve| {
        (native_stream(&curve.id) == Some(stream)
            && (curve.owner_reference.is_none() || curve.owner_reference == Some(sketch))
            && (curve.primary_id.get() == member.local_id
                || curve.secondary_id != 0 && curve.secondary_id == member.local_id))
            .then_some(SketchRelationOperand::Curve {
                record_index: curve.record_index,
                primary_id: curve.primary_id.get(),
                secondary_id: curve.secondary_id,
            })
    });
    let mut matches = point_operands.chain(curve_operands);
    let resolved = matches.next()?;
    matches.next().is_none().then_some(resolved)
}

pub(crate) fn member_identities<'a>(
    member: &DesignExtrudeSelectionMember,
    stream: &str,
    identities: &'a [DesignConstructionOperandIdentity],
) -> Vec<&'a DesignConstructionOperandIdentity> {
    let mut matches = identities
        .iter()
        .filter(|identity| {
            native_stream(&identity.id) == Some(stream)
                && identity.following_record_index() == member.record_index()
                && identity.following_byte_offset() == member.byte_offset()
                && identity.persistent_identity().is_some_and(|persistent| {
                    persistent.local_id == member.local_id
                        && persistent.asset_id.same_guid(&member.asset_id)
                        && persistent.context_id.same_guid(&member.context_id)
                })
        })
        .collect::<Vec<_>>();
    matches.sort_by_key(|identity| {
        identity
            .wrappers()
            .first()
            .map(|wrapper| wrapper.byte_offset)
    });
    matches
}

pub(crate) fn bind_extrude_selection_geometry(
    members: &mut [DesignExtrudeSelectionMember],
    groups: &[DesignExtrudeSelectionGroup],
    scopes: &[DesignParameterScope],
    points: &[SketchPoint],
    curves: &[SketchCurveIdentity],
) {
    let mut selected_sketches = HashMap::new();
    for group in groups {
        let Some(stream) = native_stream(&group.id) else {
            continue;
        };
        let Some(scope) = scopes.iter().find(|scope| {
            native_stream(&scope.id) == Some(stream)
                && scope.record_index == group.scope_record_index
        }) else {
            continue;
        };
        let Some(profile) = scope.extrude_profile() else {
            continue;
        };
        let key = (stream, group.record_index);
        selected_sketches.insert(key, profile.entity_id.suffix());
    }
    for member in members {
        let Some(stream) = native_stream(&member.id) else {
            continue;
        };
        let Some(entity_suffix) = selected_sketches.get(&(stream, member.group_record_index))
        else {
            continue;
        };
        let Ok(entity_suffix) = u32::try_from(*entity_suffix) else {
            continue;
        };
        member.resolved_geometry = member_geometry(member, stream, entity_suffix, points, curves);
    }
}

pub(crate) fn bind_extrude_selection_identities(
    members: &mut [DesignExtrudeSelectionMember],
    identities: &[DesignConstructionOperandIdentity],
) {
    for member in members {
        let Some(stream) = native_stream(&member.id) else {
            continue;
        };
        member.operand_identity_ids = member_identities(member, stream, identities)
            .into_iter()
            .map(|identity| identity.id.clone())
            .collect();
    }
}

pub(super) fn parse_extrude_selection_member(
    bytes: &[u8],
    group: &DesignExtrudeSelectionGroup,
    group_member_ordinal: u32,
    header: &DesignRecordHeader,
) -> Option<DesignExtrudeSelectionMember> {
    let start = usize::try_from(header.byte_offset).ok()?;
    let member = parse_extrude_identity_member(bytes, start, Some(group.scope_record_index))?;
    DesignExtrudeSelectionMember::try_new(
        cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeSelectionMemberDraft {
            id: String::new(),
            group_record_index: group.record_index,
            group_member_ordinal,
            record_index: header.record_index,
            byte_offset: header.byte_offset,
            class_tag: header.class_tag.clone(),
            local_id: member.local_id,
            local_id_offset: member.local_id_offset,
            asset_id: member.asset_id.try_into().ok()?,
            asset_id_offset: member.asset_id_offset,
            context_id: member.context_id.try_into().ok()?,
            context_id_offset: member.context_id_offset,
            tail_slot_present: member.tail_slot_present,
            tail_slot_offset: member.tail_slot_offset,
            scope_tail: member.scope_tail,
            resolved_geometry: None,
            operand_identity_ids: Vec::new(),
            historical: None,
            next_record_index: member.next_record_index,
            next_byte_offset: member.next_byte_offset,
        },
    )
    .ok()
}

pub(super) const MARKED_REFERENCE_LEN: usize = 11;
pub(super) const EXTRUDE_SCOPE_TAIL_SEPARATOR: [u8; 3] = [1, 0, 0];

pub(super) struct ParsedExtrudeIdentityMember {
    pub(super) local_id: u64,
    pub(super) local_id_offset: u64,
    pub(super) asset_id: String,
    pub(super) asset_id_offset: u64,
    pub(super) context_id: String,
    pub(super) context_id_offset: u64,
    pub(super) tail_slot_present: bool,
    pub(super) tail_slot_offset: u64,
    pub(super) scope_tail: Option<DesignExtrudeSelectionScopeTail>,
    pub(super) next_record_index: u32,
    pub(super) next_byte_offset: u64,
}

/// Parse the fifty-byte scope tail that follows a 190-byte member frame.
///
/// Returns the tail and the offset where the tail ends. The closing marked
/// reference has to name `scope_record_index`.
pub(super) fn parse_extrude_selection_scope_tail(
    bytes: &[u8],
    tail_start: usize,
    scope_record_index: u32,
) -> Option<(DesignExtrudeSelectionScopeTail, usize)> {
    use crate::layout::extrude_selection_member_scope_tail as tail;
    let tail_end = tail_start.checked_add(tail::LEN)?;
    bytes.get(tail_start..tail_end)?;
    let marked_reference = |offset: usize| -> Option<u32> {
        let mut cursor = tail_start.checked_add(offset)?;
        let (record_index, _) = take_record_reference(bytes, &mut cursor)?;
        (cursor
            == tail_start
                .checked_add(offset)?
                .checked_add(MARKED_REFERENCE_LEN)?)
        .then_some(record_index)
    };
    if bytes.get(tail_start.checked_add(tail::LEADING_ZERO)?) != Some(&tail::LEADING_ZERO_VALUE)
        || View::u32_le_at(bytes, tail_start.checked_add(tail::OPAQUE_WORD)?)?
            != tail::OPAQUE_WORD_VALUE
        || bytes.get(
            tail_start.checked_add(tail::SEPARATOR)?
                ..tail_start.checked_add(tail::CHAIN_REFERENCE_SECOND)?,
        )? != EXTRUDE_SCOPE_TAIL_SEPARATOR
        || bytes.get(tail_start.checked_add(tail::SECOND_SEPARATOR)?)
            != Some(&tail::SECOND_SEPARATOR_VALUE)
    {
        return None;
    }
    let first = marked_reference(tail::CHAIN_REFERENCE_FIRST)?;
    let second = marked_reference(tail::CHAIN_REFERENCE_SECOND)?;
    let scope = marked_reference(tail::SCOPE_REFERENCE)?;
    if scope != scope_record_index {
        return None;
    }
    Some((
        DesignExtrudeSelectionScopeTail {
            opaque_scalar_bits: View::u64_le_at(
                bytes,
                tail_start.checked_add(tail::OPAQUE_SCALAR)?,
            )?,
            opaque_word: tail::OPAQUE_WORD_VALUE,
            chain_references: [first, second],
            scope_record_index: scope,
        },
        tail_end,
    ))
}

pub(super) struct ExtrudeIdentityFrame {
    pub(super) local_id: u64,
    pub(super) asset_id: String,
    pub(super) after_asset_id: usize,
    pub(super) context_id: String,
    pub(super) after_context_id: usize,
    pub(super) tail_slot_offset: usize,
    pub(super) tail_slot_present: bool,
}

pub(super) fn parse_extrude_identity_frame(
    bytes: &[u8],
    start: usize,
) -> Option<ExtrudeIdentityFrame> {
    let local_id_at = start.checked_add(extrude_member::LOCAL_IDENTITY)?;
    if bytes.get(start.checked_add(extrude_member::ZERO_RUN_10)?..local_id_at)? != [0; 10] {
        return None;
    }
    let local_id = View::u64_le_at(bytes, local_id_at)?;
    let (asset_id, after_asset_id) = lp_utf16_bounded(
        bytes,
        start.checked_add(extrude_member::ASSET_UUID_LENGTH)?,
        1..=256,
    )?;
    let (context_id, after_context_id) = lp_utf16_bounded(bytes, after_asset_id, 1..=256)?;
    let tail_slot_offset = after_context_id.checked_add(4)?;
    let tail_slot_present = match bytes.get(tail_slot_offset)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    if !is_guid_relaxed(&asset_id)
        || !is_guid_relaxed(&context_id)
        || View::u32_le_at(bytes, after_context_id)? != 2
    {
        return None;
    }
    Some(ExtrudeIdentityFrame {
        local_id,
        asset_id,
        after_asset_id,
        context_id,
        after_context_id,
        tail_slot_offset,
        tail_slot_present,
    })
}

pub(super) const EXTRUDE_EXTENDED_TAIL_MAX: usize = 1024;

/// End of an extended selection-member tail that starts at `tail_start`.
///
/// The tail runs to the next indexed record header: u32 `3`, three ASCII
/// digits and a u32 record index. When no header follows, the
/// tail runs to the end of the stream and the record index is zero. Returns
/// the record index and the end offset. The fourteen-byte and fifty-byte
/// lengths belong to the typed tail forms and are not extended.
pub(super) fn extended_extrude_tail_end(bytes: &[u8], tail_start: usize) -> Option<(u32, usize)> {
    let is_header = |at: usize| -> Option<u32> {
        let header = bytes.get(at..at.checked_add(11)?)?;
        (header[..4] == 3u32.to_le_bytes() && header[4..7].iter().all(u8::is_ascii_digit))
            .then(|| View::u32_le_at(bytes, at.checked_add(7_usize)?))?
    };
    let typed_length = |end: usize| matches!(end.checked_sub(tail_start), Some(14 | 50));
    for at in tail_start.checked_add(1)?..bytes.len() {
        if let Some(index) = is_header(at) {
            return (at
                .checked_sub(tail_start)
                .is_some_and(|len| len <= EXTRUDE_EXTENDED_TAIL_MAX)
                && !typed_length(at))
            .then_some((index, at));
        }
    }
    (bytes.len() > tail_start && !typed_length(bytes.len())).then_some((0, bytes.len()))
}

pub(super) fn parse_extrude_identity_member(
    bytes: &[u8],
    start: usize,
    scope_record_index: Option<u32>,
) -> Option<ParsedExtrudeIdentityMember> {
    parse_extrude_identity_member_exact(bytes, start, scope_record_index).or_else(|| {
        scope_record_index?;
        let frame = parse_extrude_identity_frame(bytes, start)?;
        let fixed_end = start.checked_add(extrude_member::LEN)?;
        if View::u32_le_at(bytes, frame.tail_slot_offset.checked_add(1_usize)?) != Some(0)
            || frame.after_context_id.checked_add(9)? != fixed_end
        {
            return None;
        }
        let (next_record_index, tail_end) = extended_extrude_tail_end(bytes, fixed_end)?;
        Some(ParsedExtrudeIdentityMember {
            local_id: frame.local_id,
            local_id_offset: u64::try_from(start.checked_add(extrude_member::LOCAL_IDENTITY)?)
                .ok()?,
            asset_id: frame.asset_id,
            asset_id_offset: u64::try_from(start.checked_add(extrude_member::ASSET_UUID_UTF16)?)
                .ok()?,
            context_id: frame.context_id,
            context_id_offset: u64::try_from(frame.after_asset_id.checked_add(4_usize)?).ok()?,
            tail_slot_present: frame.tail_slot_present,
            tail_slot_offset: u64::try_from(frame.tail_slot_offset).ok()?,
            scope_tail: None,
            next_record_index,
            next_byte_offset: u64::try_from(tail_end).ok()?,
        })
    })
}

pub(super) fn parse_extrude_identity_member_exact(
    bytes: &[u8],
    start: usize,
    scope_record_index: Option<u32>,
) -> Option<ParsedExtrudeIdentityMember> {
    let ExtrudeIdentityFrame {
        local_id,
        asset_id,
        after_asset_id,
        context_id,
        after_context_id,
        tail_slot_offset,
        tail_slot_present,
    } = parse_extrude_identity_frame(bytes, start)?;
    let fixed_end = start.checked_add(extrude_member::LEN)?;
    let tail_flag_at = tail_slot_offset.checked_add(1_usize)?;
    if let Some(scope_record_index) = scope_record_index {
        if !tail_slot_present
            && View::u32_le_at(bytes, tail_flag_at) == Some(0)
            && after_context_id.checked_add(9)? == fixed_end
            && bytes.get(fixed_end) == Some(&0)
        {
            if let Some((scope_tail, tail_end)) =
                parse_extrude_selection_scope_tail(bytes, fixed_end, scope_record_index)
            {
                let (next_record_index, next_byte_offset) = if tail_end == bytes.len() {
                    (0, u64::try_from(tail_end).ok()?)
                } else {
                    let (_, after_next_tag) =
                        lp_ascii_filtered_view(bytes, tail_end, 1..=2000, u8::is_ascii_graphic)?;
                    (
                        View::u32_le_at(bytes, after_next_tag)?,
                        u64::try_from(tail_end).ok()?,
                    )
                };
                return Some(ParsedExtrudeIdentityMember {
                    local_id,
                    local_id_offset: u64::try_from(
                        start.checked_add(extrude_member::LOCAL_IDENTITY)?,
                    )
                    .ok()?,
                    asset_id,
                    asset_id_offset: u64::try_from(
                        start.checked_add(extrude_member::ASSET_UUID_UTF16)?,
                    )
                    .ok()?,
                    context_id,
                    context_id_offset: u64::try_from(after_asset_id.checked_add(4_usize)?).ok()?,
                    tail_slot_present,
                    tail_slot_offset: u64::try_from(tail_slot_offset).ok()?,
                    scope_tail: Some(scope_tail),
                    next_record_index,
                    next_byte_offset,
                });
            }
        }
    }
    let fixed_end = if tail_slot_present
        && View::u32_le_at(bytes, tail_flag_at) == Some(0)
        && after_context_id.checked_add(9)? == fixed_end
        && bytes.get(fixed_end) == Some(&0)
    {
        use crate::layout::extrude_selection_member_long_tail as tail;
        if bytes.get(fixed_end.checked_add(tail::LEADING_ZERO)?) != Some(&tail::LEADING_ZERO_VALUE)
            || View::u32_le_at(bytes, fixed_end.checked_add(tail::KIND)?) != Some(tail::KIND_VALUE)
            || View::u64_le_at(bytes, fixed_end.checked_add(tail::VALUE)?)
                != Some(tail::VALUE_VALUE)
            || bytes.get(fixed_end.checked_add(tail::TRAILING_ZERO)?)
                != Some(&tail::TRAILING_ZERO_VALUE)
        {
            return None;
        }
        fixed_end.checked_add(tail::LEN)?
    } else {
        fixed_end
    };
    let (next_record_index, next_byte_offset) = if View::u32_le_at(bytes, tail_flag_at) == Some(0)
        && after_context_id.checked_add(9)? == start.checked_add(extrude_member::LEN)?
    {
        if fixed_end == bytes.len() {
            (0, u64::try_from(fixed_end).ok()?)
        } else {
            let (_, after_next_tag) =
                lp_ascii_filtered_view(bytes, fixed_end, 1..=2000, u8::is_ascii_graphic)?;
            (
                View::u32_le_at(bytes, after_next_tag)?,
                u64::try_from(fixed_end).ok()?,
            )
        }
    } else if bytes.get(tail_flag_at..tail_slot_offset.checked_add(4_usize)?)? == [0; 3] {
        let mut cursor = tail_slot_offset.checked_add(4)?;
        let (next_record_index, _) = take_record_reference(bytes, &mut cursor)?;
        let next_at = cursor;
        let (_, after_next_tag) =
            lp_ascii_filtered_view(bytes, next_at, 1..=2000, u8::is_ascii_graphic)?;
        if View::u32_le_at(bytes, after_next_tag)? != next_record_index {
            return None;
        }
        (next_record_index, u64::try_from(next_at).ok()?)
    } else {
        return None;
    };
    Some(ParsedExtrudeIdentityMember {
        local_id,
        local_id_offset: u64::try_from(start.checked_add(extrude_member::LOCAL_IDENTITY)?).ok()?,
        asset_id,
        asset_id_offset: u64::try_from(start.checked_add(extrude_member::ASSET_UUID_UTF16)?)
            .ok()?,
        context_id,
        context_id_offset: u64::try_from(after_asset_id.checked_add(4_usize)?).ok()?,
        tail_slot_present,
        tail_slot_offset: u64::try_from(tail_slot_offset).ok()?,
        scope_tail: None,
        next_record_index,
        next_byte_offset,
    })
}

pub(super) struct ParsedEdgeIdentityMember {
    pub(super) layout:
        cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeIdentityLayout,
    pub(super) local_id: u64,
    pub(super) asset_id: String,
    pub(super) asset_id_offset: u64,
    pub(super) context_id: String,
    pub(super) context_id_offset: u64,
}

pub(super) fn parse_edge_identity_member(
    bytes: &[u8],
    start: usize,
) -> Option<ParsedEdgeIdentityMember> {
    use cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeIdentityLayout;
    let header_end = start.checked_add(11_usize)?;
    let layout = if start
        .checked_add(23_usize)
        .and_then(|end| bytes.get(header_end..end))
        == Some(&[0; 12])
    {
        DesignEdgeIdentityLayout::Full
    } else if start
        .checked_add(22_usize)
        .and_then(|end| bytes.get(header_end..end))
        == Some(&[0; 11])
    {
        DesignEdgeIdentityLayout::Compact
    } else if start
        .checked_add(21_usize)
        .and_then(|end| bytes.get(header_end..end))
        == Some(&[0; 10])
    {
        DesignEdgeIdentityLayout::Shortest
    } else {
        return None;
    };
    let marker_offset = usize::try_from(layout.marker_offset()).ok()?;
    let marker_at = start.checked_add(marker_offset)?;
    let local_id_at = marker_at.checked_add(1_usize)?;
    let asset_at = marker_at.checked_add(15_usize)?;
    let zero_end = marker_at.checked_add(11_usize)?;
    if bytes.get(marker_at) != Some(&1)
        || bytes.get(marker_at.checked_add(5_usize)?..zero_end)? != [0; 6]
        || View::u32_le_at(bytes, zero_end)? != 1
    {
        return None;
    }
    let local_id = u64::from(View::u32_le_at(bytes, local_id_at)?);
    let (asset_id, after_asset_id) = lp_utf16_bounded(bytes, asset_at, 1..=256)?;
    let (context_id, _after_context_id) = lp_utf16_bounded(bytes, after_asset_id, 1..=256)?;
    if !is_guid_relaxed(&asset_id) || !is_guid_relaxed(&context_id) {
        return None;
    }
    Some(ParsedEdgeIdentityMember {
        layout,
        local_id,
        asset_id,
        asset_id_offset: u64::try_from(asset_at.checked_add(4_usize)?).ok()?,
        context_id,
        context_id_offset: u64::try_from(after_asset_id.checked_add(4_usize)?).ok()?,
    })
}

pub(super) fn utf16_decimal_u64(bytes: &[u8], at: usize) -> Option<(u64, usize)> {
    let count = usize::try_from(View::u32_le_at(bytes, at)?).ok()?;
    if !(1..=256).contains(&count) {
        return None;
    }
    let start = at.checked_add(4)?;
    let end = start.checked_add(count.checked_mul(2)?)?;
    bytes.get(start..end)?;
    let mut value = 0u64;
    let mut digits = 0usize;
    for index in 0..count {
        let unit = View::u16_le_at(bytes, start.checked_add(index.checked_mul(2)?)?)?;
        if index == 0 && unit == u16::from(b'+') {
            continue;
        }
        let digit = u8::try_from(unit).ok()?.checked_sub(b'0')?;
        if digit > 9 {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(u64::from(digit))?;
        digits = digits.checked_add(1_usize)?;
    }
    (digits > 0).then_some((value, end))
}
