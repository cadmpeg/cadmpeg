// SPDX-License-Identifier: Apache-2.0
//! Read dimension frames whose references are 51-byte typed local references.

use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_core::CodecError;

use super::{
    annotation_property_block, dimension_companion_keys, dimension_geometry_indices,
    dimension_parameter_index, sketch_entity_indices, DimensionDecodeInputs, NullLocus,
    DIMENSION_PRESENTATION_V3_PAIR_TYPE_GUID, DIMENSION_PRESENTATION_V3_TYPE_GUID,
};
use crate::bytes::{lp_ascii_filtered_view, typed_local_reference, TYPED_LOCAL_REFERENCE_LEN};
use crate::design::decode::meta::{
    decode_types, stream_types_by_class_tag, stream_types_by_entity, ASSET_SETTINGS_TYPE_GUID,
};
use crate::design::decode::parameters::PARAMETER_OWNER_TYPE_GUID;
use crate::design::decode::sketch::SKETCH_CONTAINER_TYPE_GUID;
use crate::design::decode::text::design_record_id;
use crate::ids::native_stream;
use crate::layout::sketch_item_dimension_frame_head_typed as head;
use crate::layout::sketch_item_dimension_frame_paired_typed as paired;
use crate::loss::F3dLossCode;
use crate::metastream::indexed_record_offsets;
use crate::records::dimensions::{
    DesignDimensionAnnotationFrame, DesignDimensionAnnotationFrameDraft,
    DesignDimensionAnnotationOperand,
};
use crate::records::entity_header::DesignEntityHeader;
use crate::records::identity::Located;
use crate::records::parameters::DesignParameter;
use cadmpeg_ir::report::loss::LossNote;

/// Each operand: a typed reference and its u32 relation ordinal.
const OPERAND_LEN: usize = TYPED_LOCAL_REFERENCE_LEN + 4;

/// The frame type of a sketch dimension and the source kind of its parameter
/// (`f3d.md` §3.1 "**Sketch dimensions.**").
const FRAME_TYPES: [(&str, &str); 4] = [
    (DIMENSION_PRESENTATION_V3_TYPE_GUID, "Linear Dimension"),
    ("6EEAFDE5-59C4-424D-8EBE-77CDBC562017", "Angular Dimension"),
    ("664AD49F-207F-4CD5-8555-DD269E9F09EA", "Diameter Dimension"),
    ("8EDAC24D-35D4-4591-B8E7-B3EA081C9DF0", "Radial Dimension"),
];

/// Whether `source_kind` is `kind` with a numeric suffix `-k`.
fn is_source_kind_instance(source_kind: &str, kind: &str) -> bool {
    source_kind
        .strip_prefix(kind)
        .and_then(|rest| rest.strip_prefix('-'))
        .is_some_and(|instance| {
            !instance.is_empty() && instance.bytes().all(|byte| byte.is_ascii_digit())
        })
}

/// What a frame of one stream is checked against.
struct StreamContext<'a> {
    /// Type GUID of each registered record.
    record_types: HashMap<u64, (&'a str, u32)>,
    /// Type GUID of each class tag.
    class_types: HashMap<u32, &'a str>,
    null_locus: NullLocus,
    geometry_indices: &'a HashSet<u32>,
    sketch_entities: &'a HashSet<u32>,
    /// Companion record and dimension parameter of each owner whose
    /// parameter is a dimension.
    governed_owners: HashMap<u32, (u32, &'a DesignParameter)>,
}

/// The indexed headers of one companion interval, by record index in
/// ascending offset order.
struct IntervalHeaders(HashMap<u32, Vec<usize>>);

impl IntervalHeaders {
    /// The first header at or after `from` with `record_index`.
    fn next_with_index(&self, from: usize, record_index: u32) -> Option<usize> {
        let offsets = self.0.get(&record_index)?;
        offsets
            .get(offsets.partition_point(|at| *at < from))
            .copied()
    }
}

impl StreamContext<'_> {
    fn record_type(&self, record_index: u32) -> Option<&str> {
        self.record_types
            .get(&u64::from(record_index))
            .map(|(type_guid, _)| *type_guid)
    }

    /// The typed reference at `at` when its type GUID is the type of its
    /// target.
    fn typed_reference(&self, bytes: &[u8], at: usize) -> Option<u32> {
        let (target, type_guid) = typed_local_reference(bytes, at)?;
        self.record_type(target)
            .is_some_and(|registered| registered.eq_ignore_ascii_case(type_guid))
            .then_some(target)
    }

    /// The typed reference at `at` when it names typed sketch geometry.
    fn geometry_reference(&self, bytes: &[u8], at: usize) -> Option<NonZeroU32> {
        let target = NonZeroU32::new(self.typed_reference(bytes, at)?)?;
        self.geometry_indices
            .contains(&target.get())
            .then_some(target)
    }

    /// Whether the typed reference at `at` is the null locus: record index `0`
    /// or the registered `AssetSettings` record, with the `AssetSettings` type.
    fn is_null_locus(&self, bytes: &[u8], at: usize) -> bool {
        typed_local_reference(bytes, at).is_some_and(|(target, type_guid)| {
            type_guid.eq_ignore_ascii_case(ASSET_SETTINGS_TYPE_GUID)
                && self.null_locus.names(target, self.geometry_indices)
        })
    }

    fn class_type(&self, bytes: &[u8], at: usize) -> Option<&str> {
        let (class_tag, _) = lp_ascii_filtered_view(bytes, at, 3..=3, u8::is_ascii_digit)?;
        self.class_types
            .get(&class_tag.parse::<u32>().ok()?)
            .copied()
    }
}

/// The most paired-flag notes one decode charges by frame; one further note
/// counts the frames past this bound.
const PAIRED_FLAG_NOTES: usize = 16;

/// Decode the typed-reference dimension frames in the owned payloads of
/// dimension parameter companions. A frame whose paired flag byte is `1` is
/// read as with flag byte `0` and charged a loss.
pub(crate) fn decode_typed_dimension_frames(
    inputs: &DimensionDecodeInputs<'_>,
    entities: &[DesignEntityHeader],
    losses: &mut Vec<LossNote>,
) -> Result<Vec<DesignDimensionAnnotationFrame>, CodecError> {
    let &DimensionDecodeInputs {
        scan,
        parameters,
        owners,
        companions,
        points,
        curves,
        ..
    } = inputs;
    let parameters = dimension_parameter_index(parameters);
    let dimension_companions = dimension_companion_keys(owners, &parameters);
    let geometry = dimension_geometry_indices(points, curves);
    let entities = sketch_entity_indices(entities);
    let types = decode_types(scan)?;
    let no_indices = HashSet::new();
    let mut streams = Vec::new();
    let mut by_stream = HashMap::<&str, (Vec<_>, Vec<_>)>::new();
    for companion in companions {
        let Some(stream) = native_stream(companion.id())
            .filter(|stream| dimension_companions.contains(&(*stream, companion.record_index())))
        else {
            continue;
        };
        by_stream
            .entry(stream)
            .or_insert_with(|| {
                streams.push(stream);
                (Vec::new(), Vec::new())
            })
            .1
            .push(companion);
    }
    for owner in owners {
        let Some(stream) = native_stream(owner.id()).filter(|stream| {
            dimension_companions.contains(&(*stream, owner.companion_record_index()))
        }) else {
            continue;
        };
        if let Some((stream_owners, _)) = by_stream.get_mut(stream) {
            stream_owners.push(owner);
        }
    }
    let mut out = Vec::new();
    for stream in streams {
        let Some((stream_owners, stream_companions)) = by_stream.remove(stream) else {
            continue;
        };
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let mut context = StreamContext {
            record_types: stream_types_by_entity(&types, &entry.name),
            class_types: stream_types_by_class_tag(&types, &entry.name)
                .into_iter()
                .map(|(class_tag, design_type)| (class_tag, design_type.type_guid.as_str()))
                .collect(),
            null_locus: NullLocus::of_stream(scan, &entry.name),
            geometry_indices: geometry.get(stream).unwrap_or(&no_indices),
            sketch_entities: entities.get(stream).unwrap_or(&no_indices),
            governed_owners: HashMap::new(),
        };
        for owner in stream_owners {
            let Some(parameter) = parameters.get(&(stream, owner.parameter_record_index())) else {
                continue;
            };
            context.governed_owners.insert(
                owner.record_index(),
                (owner.companion_record_index(), *parameter),
            );
        }
        let bytes = scan.entry_bytes(&entry.name)?;
        let mut decoded = HashSet::new();
        for companion in stream_companions {
            let Some(payload) = companion.payload() else {
                continue;
            };
            let Some(start) = usize::try_from(payload.byte_offset()).ok() else {
                continue;
            };
            let Some(end) = usize::try_from(payload.byte_length())
                .ok()
                .and_then(|length| start.checked_add(length))
                .filter(|end| *end <= bytes.len())
            else {
                continue;
            };
            let scan_bytes = &bytes[..end
                .checked_add(11)
                .map_or(bytes.len(), |limit| limit.min(bytes.len()))];
            let offsets = indexed_record_offsets(scan_bytes.get(start..).unwrap_or_default())
                .map(|header| (start + header.offset, header.record_index))
                .filter(|(at, _)| *at < end)
                .collect::<Vec<_>>();
            let mut by_index = HashMap::<u32, Vec<usize>>::new();
            for (at, record_index) in &offsets {
                by_index.entry(*record_index).or_default().push(*at);
            }
            let interval = IntervalHeaders(by_index);
            let mut position = start;
            for (at, _) in offsets {
                if at < position {
                    continue;
                }
                let Some(mut frame) = parse_typed_dimension_frame(
                    bytes,
                    at,
                    end,
                    &interval,
                    companion.record_index(),
                    &context,
                ) else {
                    continue;
                };
                position = usize::try_from(frame.paired_byte_offset()).map_err(|_| {
                    CodecError::malformed("F3D typed dimension frame offset is not representable")
                })? + 1;
                if decoded.insert(frame.byte_offset()) {
                    frame.id = design_record_id(
                        &entry.name,
                        ":design-dimension-annotation-frame#",
                        frame.byte_offset(),
                    );
                    out.push(frame);
                }
            }
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    let flagged = out
        .iter()
        .filter(|frame| frame.typed_paired_flag() == Some(1))
        .map(|frame| frame.id.as_str())
        .collect::<Vec<_>>();
    charge_paired_flags(&flagged, losses);
    Ok(out)
}

/// Charge one loss for each frame of `flagged`, up to [`PAIRED_FLAG_NOTES`],
/// and one loss that counts the rest.
fn charge_paired_flags(flagged: &[&str], losses: &mut Vec<LossNote>) {
    for id in flagged.iter().take(PAIRED_FLAG_NOTES) {
        losses.push(F3dLossCode::DimensionPairedFlagAssumed.note(format!(
            "Typed-reference dimension frame {id} stores paired flag byte 1; its dimension is read as with flag byte 0."
        )));
    }
    let rest = flagged.get(PAIRED_FLAG_NOTES..).map_or(0, <[_]>::len);
    if rest != 0 {
        losses.push(F3dLossCode::DimensionPairedFlagAssumed.note(format!(
            "{rest} further typed-reference dimension frame(s) store paired flag byte 1; their dimensions are read as with flag byte 0."
        )));
    }
}

/// Parse the typed-reference dimension frame at `start`, inside a companion
/// interval that ends at `end` and whose indexed headers are `interval`.
fn parse_typed_dimension_frame(
    bytes: &[u8],
    start: usize,
    end: usize,
    interval: &IntervalHeaders,
    companion_record_index: u32,
    context: &StreamContext<'_>,
) -> Option<DesignDimensionAnnotationFrame> {
    let (class_tag, after_tag) = lp_ascii_filtered_view(bytes, start, 3..=3, u8::is_ascii_digit)?;
    let frame_type = context.class_type(bytes, start)?;
    if bytes.get(start + head::ZERO_RUN..start + head::MARKER) != Some(&head::ZERO_RUN_VALUE)
        || bytes.get(start + head::MARKER) != Some(&head::MARKER_VALUE)
        || !context.is_null_locus(bytes, start + head::NULL_LOCUS)
    {
        return None;
    }
    let record_index = View::u32_le_at(bytes, after_tag)?;
    let count = usize::try_from(View::u32_le_at(bytes, start + head::OPERAND_COUNT)?).ok()?;
    if !(2..=3).contains(&count) {
        return None;
    }
    let mut operands = Vec::with_capacity(count);
    for ordinal in 0..count {
        let at = start
            .checked_add(head::NULL_LOCUS)?
            .checked_add(ordinal.checked_mul(OPERAND_LEN)?)?;
        let geometry_record_index = if ordinal == 0 {
            None
        } else {
            Some(context.geometry_reference(bytes, at)?)
        };
        operands.push(DesignDimensionAnnotationOperand {
            geometry_record_index,
            geometry_reference_offset: u64_from_index(at + 1),
            role: View::u32_le_at(bytes, at + TYPED_LOCAL_REFERENCE_LEN)?,
            role_offset: u64_from_index(at + TYPED_LOCAL_REFERENCE_LEN),
        });
    }
    let after_operands = start
        .checked_add(head::NULL_LOCUS)?
        .checked_add(count.checked_mul(OPERAND_LEN)?)?;
    let (entity_genesis, metadata_absent, annotation_byte_offset) =
        annotation_property_block(bytes, after_operands)?;
    let paired_byte_offset = interval.next_with_index(annotation_byte_offset, record_index)?;
    let (paired_class_tag, _) =
        lp_ascii_filtered_view(bytes, paired_byte_offset, 3..=3, u8::is_ascii_digit)?;
    if !context
        .class_type(bytes, paired_byte_offset)?
        .eq_ignore_ascii_case(DIMENSION_PRESENTATION_V3_PAIR_TYPE_GUID)
    {
        return None;
    }

    // The primary part ends with the owner reference, the u32 member count,
    // the typed members, and one zero byte.
    let member_count = count - 1;
    let members_at = paired_byte_offset
        .checked_sub(1)?
        .checked_sub(member_count.checked_mul(TYPED_LOCAL_REFERENCE_LEN)?)?;
    let owner_at = members_at
        .checked_sub(4)?
        .checked_sub(TYPED_LOCAL_REFERENCE_LEN)?;
    if bytes.get(paired_byte_offset - 1) != Some(&0)
        || View::u32_le_at(bytes, members_at - 4).and_then(|stored| usize::try_from(stored).ok())
            != Some(member_count)
    {
        return None;
    }
    let governing_owner_record_index = context.typed_reference(bytes, owner_at)?;
    if !context
        .record_type(governing_owner_record_index)?
        .eq_ignore_ascii_case(PARAMETER_OWNER_TYPE_GUID)
    {
        return None;
    }
    let (governing_companion_record_index, parameter) =
        *context.governed_owners.get(&governing_owner_record_index)?;
    if !FRAME_TYPES.iter().any(|(type_guid, source_kind)| {
        type_guid.eq_ignore_ascii_case(frame_type)
            && is_source_kind_instance(parameter.source_kind_str(), source_kind)
    }) {
        return None;
    }
    let mut return_members = Vec::with_capacity(member_count);
    for ordinal in 0..member_count {
        let at = members_at.checked_add(ordinal.checked_mul(TYPED_LOCAL_REFERENCE_LEN)?)?;
        return_members.push(Located {
            value: context.geometry_reference(bytes, at)?,
            offset: u64_from_index(at + 1),
        });
    }

    if paired_byte_offset
        .checked_add(paired::CONTAINER_CLOSING)?
        .checked_add(TYPED_LOCAL_REFERENCE_LEN)?
        > end
    {
        return None;
    }
    let container = paired_byte_offset.checked_add(paired::CONTAINER)?;
    let owner_reference = context.typed_reference(bytes, container)?;
    let flag = *bytes.get(paired_byte_offset.checked_add(paired::FLAG)?)?;
    if !context.sketch_entities.contains(&owner_reference)
        || !context
            .record_type(owner_reference)?
            .eq_ignore_ascii_case(SKETCH_CONTAINER_TYPE_GUID)
        || bytes.get(paired_byte_offset + paired::ZERO_RUN..paired_byte_offset + paired::CONTAINER)
            != Some(&paired::ZERO_RUN_VALUE)
        || bytes.get(paired_byte_offset + paired::ZERO_RUN_2..paired_byte_offset + paired::SCALE)
            != Some(&paired::ZERO_RUN_2_VALUE)
        || View::f32_le_at(bytes, paired_byte_offset + paired::SCALE) != Some(paired::SCALE_VALUE)
        || bytes.get(paired_byte_offset + paired::ZERO) != Some(&paired::ZERO_VALUE)
        || typed_local_reference(bytes, paired_byte_offset + paired::CONTAINER_CLOSING)
            != typed_local_reference(bytes, container)
    {
        return None;
    }

    let draft = DesignDimensionAnnotationFrameDraft {
        id: String::new(),
        companion_record_index: Some(companion_record_index),
        governing_companion_record_index,
        byte_offset: u64_from_index(start),
        class_tag: crate::design::decode::text::class_tag_from_view(class_tag).ok()?,
        record_index,
        frame_length: u64::try_from(paired_byte_offset.checked_sub(start)?).ok()?,
        operands,
        entity_genesis,
        metadata_absent,
        annotation_bytes: bytes.get(annotation_byte_offset..owner_at)?.to_vec(),
        annotation_byte_offset: u64_from_index(annotation_byte_offset),
        governing_owner_record_index,
        governing_owner_reference_offset: u64_from_index(owner_at + 1),
        return_members,
        paired_class_tag: crate::design::decode::text::class_tag_from_view(paired_class_tag)
            .ok()?,
        paired_byte_offset: u64_from_index(paired_byte_offset),
        owner_reference,
        owner_reference_offset: u64_from_index(container + 1),
    };
    DesignDimensionAnnotationFrame::try_new_typed(draft, flag).ok()
}

#[cfg(test)]
mod tests;
