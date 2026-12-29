// SPDX-License-Identifier: Apache-2.0
//! Retain placement construction members by semantic type registration.

use crate::container::ContainerScan;
use crate::design::decode::scopes::shared_frames::zeros;
use crate::layout::placement_indexed_prefix as long;
use crate::loss::named_records::NamedRecords;
use crate::metastream::primary_record_frames;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::placement_construction::{
    supported_version, DesignPlacementConstruction, PlacementConstructionWire, PlacementFields,
};
use cadmpeg_f3d_native::records::references::DesignClassTag;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;

pub(crate) mod coils;
pub(crate) mod cylinders;
mod fields;
pub(crate) mod joint_origins;
pub(crate) mod spheres;
pub(crate) mod work_planes;

pub(in crate::design::decode) const TYPE_GUID: &str = "7B6C3C2D-4096-4E6D-B225-699E8C2D9355";
/// The oldest type version whose members are known.
const OLDEST_VERSION: u32 = 4;
const BASE_GUID: &str = "2CA5A1CD-C99B-4C9B-91AF-57989148E841";

/// Whether `scope` references the record of `placement`, in the same stream.
pub(crate) fn references(
    scope: &DesignParameterScope,
    placement: &DesignPlacementConstruction,
) -> bool {
    native_stream(&scope.id).is_some_and(|stream| native_stream(&placement.id) == Some(stream))
        && u32::try_from(placement.record_index).is_ok_and(|index| scope.names_record(index))
}

/// The only placement that `scope` references.
pub(crate) fn sole_referenced<'a>(
    scope: &DesignParameterScope,
    placements: &'a [DesignPlacementConstruction],
) -> Option<&'a DesignPlacementConstruction> {
    sole(
        placements
            .iter()
            .filter(|placement| references(scope, placement)),
    )
}

/// The only placement with record index `record` in the stream of `scope`.
pub(crate) fn sole_record<'a>(
    scope: &DesignParameterScope,
    record: u32,
    placements: &'a [DesignPlacementConstruction],
) -> Option<&'a DesignPlacementConstruction> {
    let stream = native_stream(&scope.id)?;
    sole(placements.iter().filter(|placement| {
        placement.record_index == u64::from(record) && native_stream(&placement.id) == Some(stream)
    }))
}

pub(crate) fn has_inferred_axis(placement: &DesignPlacementConstruction) -> bool {
    placement.fields.inferred_x_axis.value != 0 || placement.fields.inferred_z_axis.value != 0
}

/// The stored right-handed frame of `placement`, and whether it is taken in
/// spite of flags that the decoder does not resolve.
pub(crate) fn support_frame(
    placement: &DesignPlacementConstruction,
) -> Option<(Located<SketchPlacementMatrix>, bool)> {
    let checked = checked_solved_frame(placement);
    let frame = checked.or_else(|| stored_frame(placement))?;
    frame
        .value
        .is_right_handed()
        .then_some((frame, checked.is_none() || has_inferred_axis(placement)))
}

fn stored_frame(placement: &DesignPlacementConstruction) -> Option<Located<SketchPlacementMatrix>> {
    stored_matrix(&placement.fields)
}

fn stored_matrix<Ref, List>(
    fields: &PlacementFields<Ref, List>,
) -> Option<Located<SketchPlacementMatrix>> {
    fields.matrix.or_else(|| {
        fields
            .identity
            .filter(|identity| identity.value)
            .map(|identity| Located {
                value: SketchPlacementMatrix::IDENTITY,
                offset: identity.offset,
            })
    })
}

pub(crate) fn checked_solved_frame(
    placement: &DesignPlacementConstruction,
) -> Option<Located<SketchPlacementMatrix>> {
    if placement.fields.z_flip.value != 0
        || placement
            .fields
            .axis_flipped
            .as_ref()
            .is_some_and(|value| value.value != 0)
        || placement
            .fields
            .use_u_direction
            .as_ref()
            .is_some_and(|value| value.value > 1)
        || placement
            .fields
            .periodic_face_mode
            .as_ref()
            .is_some_and(|value| value.value != 0)
    {
        return None;
    }
    let frame = stored_frame(placement)?;
    crate::design::datum::Frame::from(frame.value).origin()?;
    Some(frame)
}

pub(crate) struct DecodedPlacements {
    pub(crate) records: Vec<DesignPlacementConstruction>,
    pub(crate) unparsed: NamedRecords,
    pub(crate) given_up: Vec<crate::design::decode::record::GivenUpFrame>,
}

impl DecodedPlacements {
    pub(crate) fn untyped_loss(&self) -> Option<cadmpeg_ir::report::loss::LossNote> {
        (!self.unparsed.is_empty()).then(|| {
            crate::loss::F3dLossCode::PlacementConstructionUntyped.note_records(
                &self.unparsed,
                "placement construction record(s) remain source-only because their registration or bounded member layout is unsupported or ambiguous.",
            )
        })
    }
}

fn prefix(mut view: View<'_>, length: usize) -> Option<View<'_>> {
    let start = view.start();
    view.seek(start.checked_add(long::ZERO_PREFIX)?)?;
    zeros(&mut view, length.checked_sub(long::ZERO_PREFIX)?)?;
    Some(view)
}

/// The view of the record `frame` behind its zero prefix. A property block,
/// which is empty, ends the prefix where the presence byte is set.
pub(in crate::design::decode) fn behind_properties(mut frame: View<'_>) -> Option<View<'_>> {
    frame.seek(frame.start().checked_add(long::ZERO_PREFIX)?)?;
    let presence = long::LEN.checked_sub(1)?;
    zeros(&mut frame, presence.checked_sub(long::ZERO_PREFIX)?)?;
    let present = match frame.u8()? {
        0 => false,
        1 => true,
        _ => return None,
    };
    (!present || frame.u32_le()? == 0).then_some(frame)
}

/// The members of a placement of type version `version`, and its base level.
fn scan(members: View<'_>, version: u32) -> Option<(fields::BorrowedFields<'_>, View<'_>)> {
    let marked = fields::scan(members, version, true);
    let unmarked = if version == 4 {
        fields::scan(members, version, false)
    } else {
        None
    };
    match (marked, unmarked) {
        (Some(read), None) | (None, Some(read)) => Some(read),
        _ => None,
    }
}

/// The matrix of `frame`, a placement of type version `version`, and its base
/// level.
pub(in crate::design::decode) fn frame_and_base(
    frame: View<'_>,
    version: u32,
) -> Option<(SketchPlacementMatrix, View<'_>)> {
    if version < OLDEST_VERSION {
        return None;
    }
    let (fields, base) = scan(behind_properties(frame)?, version)?;
    Some((stored_matrix(&fields)?.value, base))
}

pub(crate) fn decode_frame(
    ctx: &DecodeContext<'_>,
    id: String,
    mut frame: View<'_>,
    version: u32,
) -> Result<Option<DesignPlacementConstruction>, CodecError> {
    if !supported_version(version) {
        return Ok(None);
    }
    let byte_offset = u64_from_index(frame.start());
    let paired_byte_offset = u64_from_index(frame.end());
    let Some(length) = frame.u32_le() else {
        return Ok(None);
    };
    if length != 3 {
        return Ok(None);
    }
    let Some(raw_class) = frame.take(3) else {
        return Ok(None);
    };
    let Some(class_tag) = std::str::from_utf8(raw_class)
        .ok()
        .and_then(|text| DesignClassTag::try_from(text.to_owned()).ok())
    else {
        return Ok(None);
    };
    let Some(record_index) = frame.u32_le().map(u64::from) else {
        return Ok(None);
    };
    let Some((raw, base)) = prefix(frame, long::LEN).and_then(|view| scan(view, version)) else {
        return Ok(None);
    };
    let Some(member_offset) = byte_offset.checked_add(u64_from_index(long::LEN)) else {
        return Ok(None);
    };
    let fields = fields::retain(ctx, &raw)?;
    let mut base_bytes = ctx.alloc_filled(base.remaining(), 0u8, "placement base-level bytes")?;
    base_bytes.copy_from_slice(base.unread());
    DesignPlacementConstruction::try_from(PlacementConstructionWire {
        id,
        record_index,
        class_tag,
        type_version: version,
        byte_offset,
        member_offset,
        paired_byte_offset,
        fields,
        base_level: Located {
            offset: u64_from_index(base.position()),
            value: base_bytes.into(),
        },
    })
    .map(Some)
    .map_err(CodecError::Malformed)
}

fn paired_header(mut view: View<'_>, entity: u64) -> Option<()> {
    (view.u32_le()? == 3).then_some(())?;
    view.take(3)?.iter().all(u8::is_ascii_digit).then_some(())?;
    (u64::from(view.u32_le()?) == entity).then_some(())
}

pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
) -> Result<DecodedPlacements, CodecError> {
    let mut result = DecodedPlacements {
        records: Vec::new(),
        unparsed: NamedRecords::default(),
        given_up: Vec::new(),
    };
    for entry in &scan.entries {
        if !cadmpeg_f3d_native::ids::is_meta_stream(&entry.name) {
            continue;
        }
        let Some(meta_view) = scan.entry_view(&entry.name) else {
            continue;
        };
        if !meta_view
            .window()
            .windows(TYPE_GUID.len())
            .any(|bytes| bytes.eq_ignore_ascii_case(TYPE_GUID.as_bytes()))
        {
            continue;
        }
        let meta = scan.parsed_metastream(&entry.name)?;
        let Some((bulk_name, root)) = scan
            .paired_bulk(&entry.name)
            .and_then(|bulk| Some((&bulk.name, scan.entry_view(&bulk.name)?)))
        else {
            continue;
        };
        let frames = primary_record_frames(&meta, root.remaining())?;
        let by_entity: std::collections::HashMap<_, _> = frames
            .into_iter()
            .map(|frame| (frame.entity_id, frame))
            .collect();
        let unparsed = |entity: &u64| format!("record {entity} of {bulk_name}");
        for (ordinal, kind) in meta.types.iter().enumerate() {
            if !kind.is_type(TYPE_GUID) {
                continue;
            }
            let registration_valid = kind.has_base(BASE_GUID) && kind.module == "Fusion";
            for entity in kind.entities.values() {
                let Some(frame) = by_entity.get(entity).copied() else {
                    result.unparsed.push(&unparsed(entity));
                    continue;
                };
                if !registration_valid
                    || root
                        .child(frame.member_end, frame.end)
                        .and_then(|view| paired_header(view, frame.entity_id))
                        .is_none()
                {
                    result.unparsed.push(&unparsed(entity));
                    continue;
                }
                let Some(view) = root.child(frame.start, frame.member_end) else {
                    result.unparsed.push(&unparsed(entity));
                    continue;
                };
                if View::u32_le_at(
                    view.window(),
                    crate::layout::indexed_design_record_header::RECORD_INDEX,
                )
                .map(u64::from)
                    != Some(frame.entity_id)
                {
                    result.unparsed.push(&unparsed(entity));
                    continue;
                }
                let id = super::text::design_record_id(
                    bulk_name,
                    ":design-placement-construction#",
                    u64_from_index(frame.start),
                );
                let Some(parsed) = crate::design::decode::record::recover_frame(
                    decode_frame(ctx, id, view, kind.version),
                    &mut result.given_up,
                    cadmpeg_ir::unknown::part::Cause::Unreadable,
                    crate::design::decode::record::RecordFrame::new(
                        bulk_name,
                        frame.start,
                        frame.end,
                    ),
                    format_args!(
                        "Placement construction record {} version {} in {bulk_name}",
                        frame.entity_id, kind.version
                    ),
                )?
                else {
                    continue;
                };
                let Some(record) = parsed else {
                    result.unparsed.push(&unparsed(entity));
                    continue;
                };
                if record.record_index != frame.entity_id
                    || record.class_tag.dynamic_ordinal() != Some(ordinal)
                {
                    result.unparsed.push(&unparsed(entity));
                    continue;
                }
                result.records.push(record);
            }
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests;
