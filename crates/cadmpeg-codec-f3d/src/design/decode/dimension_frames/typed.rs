// SPDX-License-Identifier: Apache-2.0
//! Read dimension frames whose references are 51-byte typed local references.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::text::is_decimal_digits;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::num::NonZeroU32;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_core::CodecError;

use super::{
    annotation_property_block, dimension_class_tag, dimension_companion_keys,
    dimension_geometry_indices, dimension_parameter_index, registered_dimension_frames,
    sketch_entity_indices, DimensionDecodeInputs, NullLocus,
    DIMENSION_PRESENTATION_V3_PAIR_TYPE_GUID, DIMENSION_PRESENTATION_V3_TYPE_GUID,
};
use crate::design::decode::meta::{
    decode_types, stream_types_by_class_tag, stream_types_by_entity, CachedDesignPrimaryFrame,
    ASSET_SETTINGS_TYPE_GUID,
};
use crate::design::decode::parameters::PARAMETER_OWNER_TYPE_GUID;
use crate::design::decode::sketch::SKETCH_CONTAINER_TYPE_GUID;
use crate::design::decode::text::design_record_id;
use crate::layout::sketch_item_dimension_frame_head_typed as head;
use crate::layout::sketch_item_dimension_frame_paired_typed as paired;
use crate::loss::F3dLossCode;
use crate::metastream::{indexed_record_offsets, IndexedRecordOffsets};
use cadmpeg_f3d_native::bytes::{typed_local_reference, TYPED_LOCAL_REFERENCE_LEN};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::dimensions::{
    DesignDimensionAnnotationFrame, DesignDimensionAnnotationFrameDraft,
    DesignDimensionAnnotationOperand, DesignDimensionLocusPair, DesignDimensionPresentationFrame,
};
use cadmpeg_f3d_native::records::entity_header::DesignEntityHeader;
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::parameters::{DesignParameter, DesignParameterOwner};
use cadmpeg_ir::report::loss::LossNote;

const OPERAND_LEN: usize = TYPED_LOCAL_REFERENCE_LEN + 4;

/// The frame type of a sketch dimension and the source kind of its parameter
/// (`f3d.md` §3.1 "**Sketch dimensions.**").
const FRAME_TYPES: [(&str, &str); 4] = [
    (DIMENSION_PRESENTATION_V3_TYPE_GUID, "Linear Dimension"),
    ("6EEAFDE5-59C4-424D-8EBE-77CDBC562017", "Angular Dimension"),
    ("664AD49F-207F-4CD5-8555-DD269E9F09EA", "Diameter Dimension"),
    ("8EDAC24D-35D4-4591-B8E7-B3EA081C9DF0", "Radial Dimension"),
];

/// The frame type of a tangent dimension. No typed-reference frame of this
/// type has a settled layout.
const TANGENT_FRAME_TYPE_GUID: &str = "A9E23439-6F4F-4ED3-A610-319F0AFABEED";

/// Whether `type_guid` is the frame type of a sketch dimension.
pub(super) fn is_dimension_frame_type(type_guid: &str) -> bool {
    TANGENT_FRAME_TYPE_GUID.eq_ignore_ascii_case(type_guid)
        || FRAME_TYPES
            .iter()
            .any(|(frame_type, _)| frame_type.eq_ignore_ascii_case(type_guid))
}

fn is_source_kind_instance(source_kind: &str, kind: &str) -> bool {
    source_kind
        .strip_prefix(kind)
        .and_then(|rest| rest.strip_prefix('-'))
        .is_some_and(is_decimal_digits)
}

struct StreamContext<'a> {
    record_types: crate::design::decode::meta::StreamTypes<'a>,
    class_types: HashMap<u32, &'a str>,
    null_locus: NullLocus,
    geometry_indices: &'a HashSet<u32>,
    sketch_entities: &'a HashSet<u32>,
    governed_owners: HashMap<u32, (&'a DesignParameterOwner, &'a DesignParameter)>,
}

/// How the reader found a frame.
enum Source<'a> {
    /// In the owned payload, which ends at `end`, of a dimension companion.
    Payload {
        companion_record_index: u32,
        end: usize,
        headers: &'a IndexedRecordOffsets,
    },
    /// In the primary record index.
    Index(&'a CachedDesignPrimaryFrame),
}

/// Whether the paired part at `paired_byte_offset` ends at or before `limit`.
fn paired_part_ends_by(paired_byte_offset: u64, limit: u64) -> bool {
    const PAIRED_CLOSING_END: usize = paired::CONTAINER_CLOSING + TYPED_LOCAL_REFERENCE_LEN;
    paired_byte_offset
        .checked_add(u64_from_index(PAIRED_CLOSING_END))
        .is_some_and(|end| end <= limit)
}

/// Whether the paired part at `paired_byte_offset` ends at or before `owner`.
pub(crate) fn paired_part_precedes(paired_byte_offset: u64, owner: &DesignParameterOwner) -> bool {
    paired_part_ends_by(paired_byte_offset, owner.byte_offset())
}

impl StreamContext<'_> {
    fn record_type(&self, record_index: u32) -> Option<&str> {
        self.record_types
            .get(u64::from(record_index))
            .map(|(type_guid, _)| type_guid)
    }

    fn typed_reference(&self, bytes: &[u8], at: usize) -> Option<u32> {
        let (target, type_guid) = typed_local_reference(bytes, at)?;
        self.record_type(target)
            .is_some_and(|registered| registered.eq_ignore_ascii_case(type_guid))
            .then_some(target)
    }

    fn geometry_reference(&self, bytes: &[u8], at: usize) -> Option<NonZeroU32> {
        let target = NonZeroU32::new(self.typed_reference(bytes, at)?)?;
        self.geometry_indices
            .contains(&target.get())
            .then_some(target)
    }

    fn is_null_locus(&self, bytes: &[u8], at: usize) -> bool {
        typed_local_reference(bytes, at).is_some_and(|(target, type_guid)| {
            type_guid.eq_ignore_ascii_case(ASSET_SETTINGS_TYPE_GUID)
                && self.null_locus.names(target, self.geometry_indices)
        })
    }

    fn class_type(&self, bytes: &[u8], at: usize) -> Option<&str> {
        let (class_tag, _) = dimension_class_tag(bytes, at)?;
        self.class_types
            .get(&class_tag.parse::<u32>().ok()?)
            .copied()
    }
}

/// Whether `frame` stores typed references and lies in no payload of a dimension
/// companion.
pub(crate) fn is_outside_each_payload(frame: &DesignDimensionAnnotationFrame) -> bool {
    frame.typed_paired_flag().is_some() && frame.companion_record_index.is_none()
}

/// The frames that keep a parameter companion open past a `Position` scope
/// (DR-4471), by identity and offset.
pub(crate) fn payload_followers(
    frames: &[DesignDimensionAnnotationFrame],
) -> impl Iterator<Item = (&str, u64)> {
    frames
        .iter()
        .filter(|frame| !is_outside_each_payload(frame))
        .map(|frame| (frame.id.as_str(), frame.byte_offset()))
}

const PAIRED_FLAG_NOTES: usize = 16;

/// The companions of the dimensions that a record without typed references
/// states, each with its stream.
pub(crate) fn companions_of_other_records<'a>(
    annotations: &'a [DesignDimensionAnnotationFrame],
    presentations: &'a [DesignDimensionPresentationFrame],
    pairs: [&'a [DesignDimensionLocusPair]; 2],
) -> HashSet<(&'a str, u32)> {
    let annotations = annotations
        .iter()
        .map(|frame| (&frame.id, frame.governing_companion_record_index));
    let presentations = presentations
        .iter()
        .map(|frame| (&frame.id, frame.governing_companion_record_index));
    let pairs = pairs
        .into_iter()
        .flatten()
        .map(|pair| (&pair.id, pair.governing_companion_record_index));
    annotations
        .chain(presentations)
        .chain(pairs)
        .filter_map(|(id, companion)| Some((native_stream(id)?, companion)))
        .collect()
}

/// Decode the typed-reference dimension frames in the owned payloads of the
/// dimension companions, then each other record that the primary record index
/// gives to a dimension frame type. The latter is read only where no other
/// frame and no record in `stated` states its dimension. A frame whose paired
/// flag byte is `1` is read as with flag byte `0` and charged a loss.
pub(crate) fn decode_typed_dimension_frames(
    inputs: &DimensionDecodeInputs<'_>,
    entities: &[DesignEntityHeader],
    stated: &HashSet<(&str, u32)>,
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
    let mut by_stream = BTreeMap::<&str, (Vec<_>, Vec<_>)>::new();
    for companion in companions {
        let Some(stream) = native_stream(companion.id())
            .filter(|stream| dimension_companions.contains(&(*stream, companion.record_index())))
        else {
            continue;
        };
        by_stream.entry(stream).or_default().1.push(companion);
    }
    for owner in owners {
        let Some(stream) = native_stream(owner.id()).filter(|stream| {
            dimension_companions.contains(&(*stream, owner.companion_record_index()))
        }) else {
            continue;
        };
        by_stream.entry(stream).or_default().0.push(owner);
    }
    let mut out = Vec::new();
    for (stream, (stream_owners, stream_companions)) in by_stream {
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
            context
                .governed_owners
                .insert(owner.record_index(), (owner, *parameter));
        }
        let bytes = scan.entry_bytes(&entry.name)?;
        let first = out.len();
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
            let mut offsets = Vec::new();
            for header in indexed_record_offsets(scan_bytes.get(start..).unwrap_or_default()) {
                let at = start.checked_add(header.offset).ok_or_else(|| {
                    CodecError::malformed("F3D typed dimension frame offset overflow")
                })?;
                if at < end {
                    let class_tag: [u8; 3] = header
                        .class_tag
                        .as_str()
                        .as_bytes()
                        .try_into()
                        .map_err(|_| CodecError::malformed("F3D dimension class tag length"))?;
                    offsets.push(crate::metastream::RawIndexedRecordHeader {
                        offset: at,
                        record_index: header.record_index,
                        class_tag,
                    });
                }
            }
            let header_offsets = offsets
                .iter()
                .map(|header| header.offset)
                .collect::<Vec<_>>();
            let interval = IndexedRecordOffsets::from_headers(offsets);
            let mut position = start;
            for at in header_offsets {
                if at < position {
                    continue;
                }
                let source = Source::Payload {
                    companion_record_index: companion.record_index(),
                    end,
                    headers: &interval,
                };
                let Some(mut frame) = parse_typed_dimension_frame(bytes, at, &source, &context)
                else {
                    continue;
                };
                position = usize::try_from(frame.paired_byte_offset())
                    .ok()
                    .and_then(|offset| offset.checked_add(1))
                    .ok_or_else(|| {
                        CodecError::malformed(
                            "F3D typed dimension frame offset is not representable",
                        )
                    })?;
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
        let mut read = HashSet::new();
        let mut frames_of = HashMap::<u32, usize>::new();
        for frame in &out[first..] {
            read.insert(u64::from(frame.record_index));
            let count = frames_of
                .entry(frame.governing_companion_record_index)
                .or_default();
            *count = count
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("F3D typed dimension frame count overflow"))?;
        }
        let mut outside = Vec::new();
        for record in registered_dimension_frames(scan, &entry.name)? {
            if read.contains(&record.entity_id) {
                continue;
            }
            let source = Source::Index(&record);
            if let Some(mut frame) =
                parse_typed_dimension_frame(bytes, record.start, &source, &context)
            {
                frame.id = design_record_id(
                    &entry.name,
                    ":design-dimension-annotation-frame#",
                    frame.byte_offset(),
                );
                let count = frames_of
                    .entry(frame.governing_companion_record_index)
                    .or_default();
                *count = count.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("F3D typed dimension frame count overflow")
                })?;
                outside.push(frame);
            }
        }
        out.extend(outside.into_iter().filter(|frame| {
            let companion = frame.governing_companion_record_index;
            frames_of.get(&companion) == Some(&1) && !stated.contains(&(stream, companion))
        }));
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

fn parse_typed_dimension_frame(
    bytes: &[u8],
    start: usize,
    source: &Source<'_>,
    context: &StreamContext<'_>,
) -> Option<DesignDimensionAnnotationFrame> {
    let (class_tag, after_tag) = dimension_class_tag(bytes, start)?;
    let frame_type = context.class_type(bytes, start)?;
    let head_bytes = bytes.get(start..)?;
    if head_bytes.get(head::ZERO_RUN..head::MARKER) != Some(&head::ZERO_RUN_VALUE)
        || head_bytes.get(head::MARKER) != Some(&head::MARKER_VALUE)
        || !context.is_null_locus(bytes, start.checked_add(head::NULL_LOCUS)?)
    {
        return None;
    }
    let record_index = View::u32_le_at(bytes, after_tag)?;
    let count = usize::try_from(View::u32_le_at(head_bytes, head::OPERAND_COUNT)?).ok()?;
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
        let role_at = at.checked_add(TYPED_LOCAL_REFERENCE_LEN)?;
        operands.push(DesignDimensionAnnotationOperand {
            geometry_record_index,
            geometry_reference_offset: u64_from_index(at.checked_add(1)?),
            role: View::u32_le_at(bytes, role_at)?,
            role_offset: u64_from_index(role_at),
        });
    }
    let after_operands = start
        .checked_add(head::NULL_LOCUS)?
        .checked_add(count.checked_mul(OPERAND_LEN)?)?;
    let (entity_genesis, metadata_absent, annotation_byte_offset) =
        annotation_property_block(bytes, after_operands)?;
    let paired_byte_offset = match source {
        Source::Payload { headers, .. } => {
            headers.first_at_or_after(annotation_byte_offset, record_index)?
        }
        Source::Index(record) if record.member_end < record.end => record.member_end,
        Source::Index(_) => return None,
    };
    let (paired_class_tag, _) = dimension_class_tag(bytes, paired_byte_offset)?;
    if !context
        .class_type(bytes, paired_byte_offset)?
        .eq_ignore_ascii_case(DIMENSION_PRESENTATION_V3_PAIR_TYPE_GUID)
    {
        return None;
    }

    let member_count = count.checked_sub(1)?;
    let members_at = paired_byte_offset
        .checked_sub(1)?
        .checked_sub(member_count.checked_mul(TYPED_LOCAL_REFERENCE_LEN)?)?;
    let owner_at = members_at
        .checked_sub(4)?
        .checked_sub(TYPED_LOCAL_REFERENCE_LEN)?;
    if bytes.get(paired_byte_offset.checked_sub(1)?) != Some(&0)
        || View::u32_le_at(bytes, members_at.checked_sub(4)?)
            .and_then(|stored| usize::try_from(stored).ok())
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
    let (governing_owner, parameter) =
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
            offset: u64_from_index(at.checked_add(1)?),
        });
    }

    let (companion_record_index, in_extent) = match source {
        Source::Payload {
            companion_record_index,
            end,
            ..
        } => (
            Some(*companion_record_index),
            paired_part_ends_by(u64_from_index(paired_byte_offset), u64_from_index(*end)),
        ),
        Source::Index(_) => (
            None,
            paired_part_precedes(u64_from_index(paired_byte_offset), governing_owner),
        ),
    };
    if !in_extent {
        return None;
    }
    let container = paired_byte_offset.checked_add(paired::CONTAINER)?;
    let paired_bytes = bytes.get(paired_byte_offset..)?;
    let owner_reference = context.typed_reference(bytes, container)?;
    let flag = *bytes.get(paired_byte_offset.checked_add(paired::FLAG)?)?;
    if !context.sketch_entities.contains(&owner_reference)
        || !context
            .record_type(owner_reference)?
            .eq_ignore_ascii_case(SKETCH_CONTAINER_TYPE_GUID)
        || paired_bytes.get(paired::ZERO_RUN..paired::CONTAINER) != Some(&paired::ZERO_RUN_VALUE)
        || paired_bytes.get(paired::ZERO_RUN_2..paired::SCALE) != Some(&paired::ZERO_RUN_2_VALUE)
        || View::f32_le_at(paired_bytes, paired::SCALE) != Some(paired::SCALE_VALUE)
        || paired_bytes.get(paired::ZERO) != Some(&paired::ZERO_VALUE)
        || typed_local_reference(
            bytes,
            paired_byte_offset.checked_add(paired::CONTAINER_CLOSING)?,
        ) != typed_local_reference(bytes, container)
    {
        return None;
    }

    let draft = DesignDimensionAnnotationFrameDraft {
        id: String::new(),
        companion_record_index,
        governing_companion_record_index: governing_owner.companion_record_index(),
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
        governing_owner_reference_offset: u64_from_index(owner_at.checked_add(1)?),
        return_members,
        paired_class_tag: crate::design::decode::text::class_tag_from_view(paired_class_tag)
            .ok()?,
        paired_byte_offset: u64_from_index(paired_byte_offset),
        owner_reference,
        owner_reference_offset: u64_from_index(container.checked_add(1)?),
    };
    DesignDimensionAnnotationFrame::try_new_typed(draft, flag).ok()
}

#[cfg(test)]
mod tests;
