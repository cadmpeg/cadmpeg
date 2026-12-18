// SPDX-License-Identifier: Apache-2.0
//! Read dimension frames whose references are 51-byte typed local references.

use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_core::CodecError;

use super::{
    dimension_companion_keys, dimension_geometry_indices, dimension_parameter_index,
    sketch_entity_indices, CompanionBounds, DimensionDecodeInputs,
    DIMENSION_PRESENTATION_V3_PAIR_TYPE_GUID, DIMENSION_PRESENTATION_V3_TYPE_GUID,
};
use crate::bytes::{lp_ascii_filtered_view, typed_local_reference, TYPED_LOCAL_REFERENCE_LEN};
use crate::design::decode::meta::{
    asset_settings_registration, decode_types, stream_types_by_class_tag, stream_types_by_entity,
    AssetSettingsRegistration, ASSET_SETTINGS_TYPE_GUID,
};
use crate::design::decode::parameters::PARAMETER_OWNER_TYPE_GUID;
use crate::design::decode::sketch::SKETCH_CONTAINER_TYPE_GUID;
use crate::design::decode::text::design_record_id;
use crate::ids::native_stream;
use crate::layout::dimension_annotation_absent_metadata as annotation_absent_metadata;
use crate::layout::dimension_annotation_genesis_metadata as annotation_genesis;
use crate::layout::dimension_annotation_metadata_header as annotation_metadata;
use crate::layout::sketch_item_dimension_frame_head_typed as head;
use crate::layout::sketch_item_dimension_frame_paired_typed as paired;
use crate::loss::F3dLossCode;
use crate::metastream::{next_indexed_record_offset, next_indexed_record_offset_with_index};
use crate::records::dimensions::{
    DesignDimensionAnnotationFrame, DesignDimensionAnnotationFrameDraft,
    DesignDimensionAnnotationOperand,
};
use crate::records::entity_header::DesignEntityHeader;
use crate::records::identity::Located;
use crate::records::parameters::DesignParameter;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{SourceProvenance, StreamName};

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

/// What a frame of one stream is checked against.
struct StreamContext<'a> {
    /// Type GUID of each registered record.
    record_types: HashMap<u64, (&'a str, u32)>,
    /// Type GUID of each class tag.
    class_types: HashMap<u32, &'a str>,
    asset_settings: AssetSettingsRegistration,
    geometry_indices: &'a HashSet<u32>,
    sketch_entities: &'a HashSet<u32>,
    /// Companion record of each owner whose parameter is a dimension.
    governed_owners: HashMap<u32, u32>,
    /// Dimension parameter of each such owner.
    owner_parameters: HashMap<u32, &'a DesignParameter>,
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
                && (target == 0
                    || (self.asset_settings == AssetSettingsRegistration::Record(target)
                        && !self.geometry_indices.contains(&target)))
        })
    }

    fn class_type(&self, bytes: &[u8], at: usize) -> Option<&str> {
        let (class_tag, _) = lp_ascii_filtered_view(bytes, at, 3..=3, u8::is_ascii_digit)?;
        self.class_types
            .get(&class_tag.parse::<u32>().ok()?)
            .copied()
    }
}

/// Decode the typed-reference dimension frames in the owned payloads of
/// dimension parameter companions. Each frame whose paired flag byte is `1`
/// charges one loss, because the meaning of that byte is not read.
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
        scopes,
        headers,
        points,
        curves,
        ..
    } = inputs;
    let parameters = dimension_parameter_index(parameters);
    let dimension_companions = dimension_companion_keys(owners, &parameters);
    let bounds = CompanionBounds::new(parameters.values().copied(), owners, scopes, headers);
    let geometry = dimension_geometry_indices(points, curves);
    let entities = sketch_entity_indices(entities);
    let types = decode_types(scan)?;
    let no_indices = HashSet::new();
    let mut streams = HashSet::new();
    let mut out = Vec::new();
    for stream in companions
        .iter()
        .filter_map(|companion| native_stream(companion.id()))
    {
        if !streams.insert(stream) {
            continue;
        }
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
            asset_settings: asset_settings_registration(scan, &entry.name),
            geometry_indices: geometry.get(stream).unwrap_or(&no_indices),
            sketch_entities: entities.get(stream).unwrap_or(&no_indices),
            governed_owners: HashMap::new(),
            owner_parameters: HashMap::new(),
        };
        for owner in owners.iter().filter(|owner| {
            native_stream(owner.id()) == Some(stream)
                && dimension_companions.contains(&(stream, owner.companion_record_index()))
        }) {
            let Some(parameter) = parameters.get(&(stream, owner.parameter_record_index())) else {
                continue;
            };
            context
                .governed_owners
                .insert(owner.record_index(), owner.companion_record_index());
            context
                .owner_parameters
                .insert(owner.record_index(), *parameter);
        }
        let bytes = scan.entry_bytes(&entry.name)?;
        let stream_name =
            StreamName::try_from(entry.name.clone()).map_err(CodecError::malformed)?;
        let mut decoded = HashSet::new();
        for companion in companions.iter().filter(|companion| {
            native_stream(companion.id()) == Some(stream)
                && dimension_companions.contains(&(stream, companion.record_index()))
        }) {
            let Some((start, end)) = bounds.interval(companion, bytes.len()) else {
                continue;
            };
            let scan_bytes = &bytes[..end
                .checked_add(11)
                .map_or(bytes.len(), |limit| limit.min(bytes.len()))];
            let mut position = start;
            while let Some(at) =
                next_indexed_record_offset(scan_bytes, position).filter(|at| *at < end)
            {
                let Some(mut frame) =
                    parse_typed_dimension_frame(bytes, at, end, companion.record_index(), &context)
                else {
                    position = at + 1;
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
                    if frame.typed_paired_flag() == Some(1) {
                        losses.push(
                            F3dLossCode::DimensionPairedFlagUnread
                                .note(
                                    "A typed-reference dimension frame stores paired flag byte 1, whose meaning is not read.",
                                )
                                .with_provenance(SourceProvenance::in_stream(
                                    "f3d",
                                    stream_name.clone(),
                                    frame.paired_byte_offset() + u64_from_index(paired::FLAG),
                                )),
                        );
                    }
                    out.push(frame);
                }
            }
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

/// The property block after the operands at `at`: the `EntityGenesis` value,
/// whether the block is absent, and the offset after it.
fn property_block(bytes: &[u8], at: usize) -> Option<(Option<u64>, bool, usize)> {
    if bytes.get(at + annotation_absent_metadata::PRESENT)
        == Some(&annotation_absent_metadata::PRESENT_VALUE)
    {
        return Some((None, true, at.checked_add(annotation_absent_metadata::LEN)?));
    }
    if bytes.get(at + annotation_metadata::PRESENT) != Some(&annotation_metadata::PRESENT_VALUE) {
        return None;
    }
    match View::u32_le_at(bytes, at + annotation_metadata::ENTRY_COUNT)? {
        0 => Some((None, false, at.checked_add(annotation_metadata::LEN)?)),
        annotation_genesis::ENTRY_COUNT_VALUE => {
            let (key, after_key) = lp_ascii_filtered_view(
                bytes,
                at.checked_add(annotation_metadata::LEN)?,
                0..=2000,
                u8::is_ascii_graphic,
            )?;
            let (meta_type, after_type) =
                lp_ascii_filtered_view(bytes, after_key, 0..=2000, u8::is_ascii_graphic)?;
            (key.as_bytes() == annotation_genesis::KEY_VALUE.as_slice()
                && meta_type.as_bytes() == annotation_genesis::META_TYPE_VALUE.as_slice()
                && after_type == at.checked_add(annotation_genesis::ENTITY_GENESIS)?)
            .then_some(())?;
            Some((
                Some(View::u64_le_at(bytes, after_type)?),
                false,
                at.checked_add(annotation_genesis::LEN)?,
            ))
        }
        _ => None,
    }
}

/// Parse the typed-reference dimension frame at `start`, inside a companion
/// interval that ends at `end`.
fn parse_typed_dimension_frame(
    bytes: &[u8],
    start: usize,
    end: usize,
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
    if !(2..=64).contains(&count) {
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
        property_block(bytes, after_operands)?;

    let scan_bytes = &bytes[..end
        .checked_add(11)
        .map_or(bytes.len(), |limit| limit.min(bytes.len()))];
    let paired_byte_offset =
        next_indexed_record_offset_with_index(scan_bytes, annotation_byte_offset, record_index)
            .filter(|at| *at < end)?;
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
    if owner_at < annotation_byte_offset
        || bytes.get(paired_byte_offset - 1) != Some(&0)
        || View::u32_le_at(bytes, members_at - 4).and_then(|stored| usize::try_from(stored).ok())
            != Some(member_count)
    {
        return None;
    }
    let (governing_owner_record_index, owner_type) = typed_local_reference(bytes, owner_at)?;
    if !owner_type.eq_ignore_ascii_case(PARAMETER_OWNER_TYPE_GUID) {
        return None;
    }
    let governing_companion_record_index =
        *context.governed_owners.get(&governing_owner_record_index)?;
    let parameter = context
        .owner_parameters
        .get(&governing_owner_record_index)?;
    if !FRAME_TYPES.iter().any(|(type_guid, source_kind)| {
        type_guid.eq_ignore_ascii_case(frame_type)
            && parameter.source_kind_str().starts_with(source_kind)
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
        || flag > 1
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
