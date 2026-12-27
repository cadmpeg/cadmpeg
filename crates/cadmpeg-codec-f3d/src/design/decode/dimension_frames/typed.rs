// SPDX-License-Identifier: Apache-2.0
//! Read dimension frames whose references are 51-byte typed local references.

use cadmpeg_core::text::is_decimal_digits;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::num::NonZeroU32;
use std::ops::Range;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_core::CodecError;

use super::{
    annotation_property_block, dimension_geometry_indices, dimension_parameter_index,
    registered_dimension_frames, sketch_entity_indices, DimensionDecodeInputs, NullLocus,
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
use cadmpeg_f3d_native::bytes::{
    lp_ascii_filtered_view, typed_local_reference, TYPED_LOCAL_REFERENCE_LEN,
};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::dimensions::{
    DesignDimensionAnnotationFrame, DesignDimensionAnnotationFrameDraft,
    DesignDimensionAnnotationOperand,
};
use cadmpeg_f3d_native::records::entity_header::DesignEntityHeader;
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::parameters::DesignParameter;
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
    /// Each owner whose parameter is a dimension, by record index.
    governed_owners: HashMap<u32, GovernedOwner<'a>>,
    /// The owned payload of each companion and the companion's record index,
    /// in stream order.
    payloads: Vec<(Range<u64>, u32)>,
}

/// A parameter owner whose parameter is a dimension.
struct GovernedOwner<'a> {
    byte_offset: u64,
    companion_record_index: u32,
    parameter: &'a DesignParameter,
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

    /// The companion whose owned payload holds the bytes of `range`.
    fn holding_companion(&self, range: &Range<u64>) -> Option<u32> {
        let before = self
            .payloads
            .partition_point(|(payload, _)| payload.start <= range.start);
        let (payload, companion) = self.payloads.get(before.checked_sub(1)?)?;
        (range.end <= payload.end).then_some(*companion)
    }

    fn class_type(&self, bytes: &[u8], at: usize) -> Option<&str> {
        let (class_tag, _) = lp_ascii_filtered_view(bytes, at, 3..=3, u8::is_ascii_digit)?;
        self.class_types
            .get(&class_tag.parse::<u32>().ok()?)
            .copied()
    }
}

const PAIRED_FLAG_NOTES: usize = 16;

/// Decode the typed-reference dimension frames: the records of a dimension
/// frame type, each before the parameter owner that it names. A frame whose
/// paired flag byte is `1` is read as with flag byte `0` and charged a loss.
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
    let geometry = dimension_geometry_indices(points, curves);
    let entities = sketch_entity_indices(entities);
    let types = decode_types(scan)?;
    let no_indices = HashSet::new();
    let mut governed = BTreeMap::<&str, HashMap<u32, GovernedOwner<'_>>>::new();
    for owner in owners {
        let Some(stream) = native_stream(owner.id()) else {
            continue;
        };
        if let Some(parameter) = parameters.get(&(stream, owner.parameter_record_index())) {
            governed.entry(stream).or_default().insert(
                owner.record_index(),
                GovernedOwner {
                    byte_offset: owner.byte_offset(),
                    companion_record_index: owner.companion_record_index(),
                    parameter,
                },
            );
        }
    }
    let mut payloads = HashMap::<&str, Vec<(Range<u64>, u32)>>::new();
    for companion in companions {
        let (Some(stream), Some(payload)) = (native_stream(companion.id()), companion.payload())
        else {
            continue;
        };
        let start = payload.byte_offset();
        if let Some(end) = start.checked_add(payload.byte_length()) {
            payloads
                .entry(stream)
                .or_default()
                .push((start..end, companion.record_index()));
        }
    }
    let mut out = Vec::new();
    for (stream, governed_owners) in governed {
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let records = registered_dimension_frames(scan, &entry.name)?;
        if records.is_empty() {
            continue;
        }
        let mut payloads = payloads.remove(stream).unwrap_or_default();
        payloads.sort_by_key(|(payload, _)| payload.start);
        let context = StreamContext {
            record_types: stream_types_by_entity(&types, &entry.name),
            class_types: stream_types_by_class_tag(&types, &entry.name)
                .into_iter()
                .map(|(class_tag, design_type)| (class_tag, design_type.type_guid.as_str()))
                .collect(),
            null_locus: NullLocus::of_stream(scan, &entry.name),
            geometry_indices: geometry.get(stream).unwrap_or(&no_indices),
            sketch_entities: entities.get(stream).unwrap_or(&no_indices),
            governed_owners,
            payloads,
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        for record in &records {
            let Some(mut frame) = parse_typed_dimension_frame(bytes, record, &context) else {
                continue;
            };
            frame.id = design_record_id(
                &entry.name,
                ":design-dimension-annotation-frame#",
                frame.byte_offset(),
            );
            out.push(frame);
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

/// Parse `record` as a typed-reference dimension frame.
fn parse_typed_dimension_frame(
    bytes: &[u8],
    record: &CachedDesignPrimaryFrame,
    context: &StreamContext<'_>,
) -> Option<DesignDimensionAnnotationFrame> {
    let start = record.start;
    let frame_type = context.class_type(bytes, start)?;
    let (_, source_kind) = FRAME_TYPES
        .iter()
        .find(|(type_guid, _)| type_guid.eq_ignore_ascii_case(frame_type))?;
    if bytes.get(start + head::ZERO_RUN..start + head::MARKER) != Some(&head::ZERO_RUN_VALUE)
        || bytes.get(start + head::MARKER) != Some(&head::MARKER_VALUE)
        || !context.is_null_locus(bytes, start + head::NULL_LOCUS)
    {
        return None;
    }
    let record_index = u32::try_from(record.entity_id).ok()?;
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
    let paired_byte_offset = record.member_end;
    let (paired_class_tag, _) =
        lp_ascii_filtered_view(bytes, paired_byte_offset, 3..=3, u8::is_ascii_digit)?;
    if !context
        .class_type(bytes, paired_byte_offset)?
        .eq_ignore_ascii_case(DIMENSION_PRESENTATION_V3_PAIR_TYPE_GUID)
    {
        return None;
    }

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
    let governing_owner = context.governed_owners.get(&governing_owner_record_index)?;
    if !is_source_kind_instance(governing_owner.parameter.source_kind_str(), source_kind) {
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

    let end = paired_byte_offset
        .checked_add(paired::CONTAINER_CLOSING)?
        .checked_add(TYPED_LOCAL_REFERENCE_LEN)?;
    let range = u64_from_index(start)..u64_from_index(end);
    if range.end > governing_owner.byte_offset {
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
        companion_record_index: context.holding_companion(&range),
        governing_companion_record_index: governing_owner.companion_record_index,
        byte_offset: u64_from_index(start),
        class_tag: record.class_tag.clone(),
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
