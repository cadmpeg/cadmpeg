// SPDX-License-Identifier: Apache-2.0
//! `SurfaceRuled` operation scopes.

use super::point_direction::{point_direction_carrier_at, PointDirectionBoundary};
use crate::bytes::local_reference_target;
use crate::design::decode::operands::entity_selections::sole_identity_selection;
use crate::design::decode::text::fixed_relaxed_guid_text;
use crate::layout::{surface_ruled_controls as controls, surface_ruled_scope_header as header};
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::surface_ops::{
    DesignRuledSurfaceCorner, DesignRuledSurfaceDirection, DesignRuledSurfaceMethod,
    DesignRuledSurfaceOperation,
};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use std::collections::HashMap;

const LOCAL_REFERENCE_LEN: usize = 11;
const NULL_GUID: &str = "00000000-0000-0000-0000-000000000000";

/// The operation that the prefix of a `SurfaceRuled` scope stores, without the
/// solved direction, which [`direction`] reads from its carrier record. A zero
/// u32 follows the presence byte, and after presence byte `0` it can be absent.
/// Its last byte stands in the place of the marker byte of the angle-owner
/// reference, so at most one of the two headers fits.
pub(super) fn exact_ruled_surface_operation(
    bytes: &[u8],
    start: usize,
    paired_at: usize,
    reference_count_at: usize,
    reference_members: &[u32],
) -> Option<DesignRuledSurfaceOperation> {
    if paired_at <= reference_count_at {
        return None;
    }
    let bytes = bytes.get(..reference_count_at)?;
    [true, false].into_iter().find_map(|property_block| {
        ruled_surface_at(bytes, start, property_block, reference_members)
    })
}

/// The operation of the scope at `start`, when a zero u32 follows its presence
/// byte exactly if `property_block`.
fn ruled_surface_at(
    bytes: &[u8],
    start: usize,
    property_block: bool,
    reference_members: &[u32],
) -> Option<DesignRuledSurfaceOperation> {
    let fixed_header = bytes.get(start..)?.get(..header::LEN)?;
    if fixed_header[header::ZERO_RUN..header::PROPERTY_FLAG] != [0; 9] {
        return None;
    }
    let mut view = View::over_retained(bytes);
    view.seek(start.checked_add(header::LEN)?)?;
    let property_flag = fixed_header[header::PROPERTY_FLAG];
    if property_block && view.u32_le()? != 0 {
        return None;
    }
    let controls_at = view.position();
    let fixed = view.take(controls::LEN)?;
    if fixed[controls::ZERO_BYTE] != 0 {
        return None;
    }
    let alternate_face = boolean(fixed[controls::ALTERNATE_FACE])?;
    let corner = if boolean(fixed[controls::MITERED_CORNER])? {
        DesignRuledSurfaceCorner::Mitered
    } else {
        DesignRuledSurfaceCorner::Rounded
    };
    let method = match View::u32_le_at(fixed, controls::RULED_TYPE)? {
        0 => DesignRuledSurfaceMethod::Normal,
        1 => DesignRuledSurfaceMethod::Tangent,
        2 => DesignRuledSurfaceMethod::Direction,
        _ => return None,
    };
    let angle_owner_record_index =
        local_reference_target(fixed, controls::ANGLE_OWNER_REFERENCE, false)?;
    let distance_owner_record_index =
        local_reference_target(fixed, controls::DISTANCE_OWNER_REFERENCE, false)?;
    let edge_group_record_indices = references(&mut view)?;
    if view.u32_le()? != 0 {
        return None;
    }
    let auxiliary_record_indices = references(&mut view)?;
    if view.u32_le()? != 0 {
        return None;
    }
    let input_record_indices = references(&mut view)?;
    let (entity_guid, after_guid) = fixed_relaxed_guid_text(bytes, view.position())
        .ok()
        .flatten()?;
    view.seek(after_guid)?;
    if view.take(3)? != [0; 3] || !view.is_empty() {
        return None;
    }
    let offset = |field: usize| controls_at.checked_add(field).map(u64_from_index);
    let operation = DesignRuledSurfaceOperation {
        property_flag,
        property_block,
        method,
        method_offset: offset(controls::RULED_TYPE)?,
        corner,
        corner_offset: offset(controls::MITERED_CORNER)?,
        alternate_face,
        alternate_face_offset: offset(controls::ALTERNATE_FACE)?,
        angle_owner_record_index,
        distance_owner_record_index,
        edge_group_record_indices,
        auxiliary_record_indices,
        input_record_indices,
        entity_guid: Some(entity_guid).filter(|guid| guid.as_str() != NULL_GUID),
        direction: None,
    };
    (operation.header_holds() && operation.references_hold(reference_members)).then_some(operation)
}

fn boolean(byte: u8) -> Option<bool> {
    match byte {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// A u32 count and that many local references.
fn references(view: &mut View<'_>) -> Option<Vec<u32>> {
    let stored = view.u32_le()?;
    let count = view.counted(u64::from(stored), LOCAL_REFERENCE_LEN)?.get();
    let run = view.take(count.checked_mul(LOCAL_REFERENCE_LEN)?)?;
    run.chunks_exact(LOCAL_REFERENCE_LEN)
        .map(|reference| local_reference_target(reference, 0, false))
        .collect()
}

/// The solved direction of a `Direction` operation: the point-direction record
/// that ends the input run, whose sole input is the selection of the direction.
pub(super) fn direction(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    operation: &DesignRuledSurfaceOperation,
    types: &HashMap<u64, (&str, u32)>,
) -> Result<Option<DesignRuledSurfaceDirection>, CodecError> {
    let Some(carrier) = operation
        .input_record_indices
        .last()
        .copied()
        .filter(|_| operation.method == DesignRuledSurfaceMethod::Direction)
    else {
        return Ok(None);
    };
    let Some((guid, version)) = types.get(&u64::from(carrier)) else {
        return Ok(None);
    };
    if !DesignRuledSurfaceDirection::carrier_type_holds(guid, *version) {
        return Ok(None);
    }
    let mut frames = records.frames(carrier);
    let (Some((start, end)), None) = (frames.next(), frames.next()) else {
        return Ok(None);
    };
    let Some(decoded) = point_direction_carrier_at(
        ctx,
        bytes,
        start,
        PointDirectionBoundary::Indexed(end),
        carrier,
        *version,
    )?
    else {
        return Ok(None);
    };
    let ([input], Some(vector)) = (decoded.inputs.as_slice(), decoded.direction) else {
        return Ok(None);
    };
    let selector = input
        .value
        .local()
        .filter(|_| decoded.inputs_complete)
        .and_then(|(target, _)| u32::try_from(target).ok())
        .filter(|target| {
            scope
                .reference_members()
                .values()
                .any(|member| member == target)
        });
    Ok(
        selector.map(|selector_record_index| DesignRuledSurfaceDirection {
            carrier_record_index: carrier,
            selector_record_index,
            vector,
            frame: decoded.frame(bytes, *version, |record| {
                Some((
                    *records.offsets(record).first()?,
                    *types.get(&u64::from(record))?,
                ))
            }),
            selection: records
                .offsets(selector_record_index)
                .first()
                .and_then(|start| sole_identity_selection(bytes, selector_record_index, *start)),
        }),
    )
}

#[cfg(test)]
mod tests;
