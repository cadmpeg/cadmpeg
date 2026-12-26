// SPDX-License-Identifier: Apache-2.0

use super::point_direction::{point_direction_carrier_at, PointDirectionBoundary};
use crate::design::decode::operands::entity_selections::sole_identity_selection;
use crate::design::decode::text::fixed_guid_end;
use crate::layout::{
    silhouette_split_scope_header as header, silhouette_split_selection_prefix as selection,
};
use crate::loss::F3dLossCode;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::local_reference_target;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::silhouette_split::{
    DesignSilhouetteDirection, DesignSilhouetteSplit,
};
use cadmpeg_f3d_native::records::feature::work_geometry::POINT_DIRECTION_TYPE_GUID;
use cadmpeg_ir::report::loss::LossNote;

pub(super) const TYPE_GUID: &str = "D1C361B7-FA73-4D59-9406-066780667135";

const LOCAL_REFERENCE_LEN: usize = 11;

pub(super) fn decode(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    types: &crate::design::decode::meta::StreamTypes<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<DesignSilhouetteSplit>, CodecError> {
    if !types
        .get(u64::from(scope.record_index))
        .is_some_and(|(guid, version)| guid.eq_ignore_ascii_case(TYPE_GUID) && version == 0)
    {
        return Ok(None);
    }
    let Some((mode_word, carrier, selector)) = prefix(bytes, scope) else {
        losses.push(
            F3dLossCode::FeatureSilhouetteSplitPrefixUnparsed.note(format!(
                "Silhouette Split {} has no admitted control prefix.",
                scope.id
            )),
        );
        return Ok(None);
    };
    Ok(Some(DesignSilhouetteSplit {
        mode_word,
        planar_cut: false,
        carrier: direction_carrier(ctx, bytes, records, types, carrier, selector)?,
    }))
}

fn prefix(bytes: &[u8], scope: &DesignParameterScope) -> Option<(u32, u32, u32)> {
    let count_at = scope.reference_count_offset();
    let first_offset = count_at.checked_add(5)?;
    let last_offset = first_offset.checked_add(u64_from_index(3 * LOCAL_REFERENCE_LEN))?;
    if !scope
        .reference_members()
        .offsets()
        .copied()
        .eq((first_offset..=last_offset).step_by(LOCAL_REFERENCE_LEN))
    {
        return None;
    }
    let mut members = scope.reference_members().values().copied();
    let carrier = members.next()?;
    let selector = members.next()?;
    let group = members.next()?;
    let member = members.next()?;
    if [carrier, selector, group, member].contains(&0) || members.next().is_some() {
        return None;
    }
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let table_at = usize::try_from(count_at).ok()?;
    let bytes = bytes.get(..table_at)?;
    let fixed_header = bytes.get(start..)?.get(..header::LEN)?;
    if fixed_header[header::ZERO_RUN..header::PROPERTY_FLAG] != [0; 9] {
        return None;
    }
    let mut view = View::over_retained(bytes);
    view.seek(start.checked_add(header::LEN)?)?;
    match fixed_header[header::PROPERTY_FLAG] {
        0 => {}
        1 if view.u32_le()? == 0 => {}
        _ => return None,
    }
    let fixed = view.take(selection::LEN)?;
    if fixed[selection::ZERO_RUN..selection::CARRIER] != [0; 8]
        || local_reference_target(fixed, selection::CARRIER, false) != Some(carrier)
        || View::u32_le_at(fixed, selection::ZERO_WORD)? != 0
    {
        return None;
    }
    let mode_word = View::u32_le_at(fixed, selection::RESULT_MODE)?;
    let browser_count = View::u32_le_at(fixed, selection::BROWSER_COUNT)?;
    let count = view
        .counted(u64::from(browser_count), LOCAL_REFERENCE_LEN)?
        .get();
    let browser = view.take(count.checked_mul(LOCAL_REFERENCE_LEN)?)?;
    if !browser.chunks_exact(LOCAL_REFERENCE_LEN).all(|reference| {
        local_reference_target(reference, 0, false).is_some_and(|target| target != 0)
    }) || view.u32_le()? != 0
        || view.u32_le()? != 1
        || local_reference_target(view.take(LOCAL_REFERENCE_LEN)?, 0, false) != Some(group)
    {
        return None;
    }
    let after_guid = fixed_guid_end(bytes, view.position())?;
    view.seek(after_guid)?;
    (view.take(3)? == [0; 3] && view.is_empty()).then_some((mode_word, carrier, selector))
}

fn direction_carrier(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &crate::design::decode::meta::StreamTypes<'_>,
    carrier: u32,
    selector: u32,
) -> Result<Option<DesignSilhouetteDirection>, CodecError> {
    let Some((guid, version)) = types.get(u64::from(carrier)) else {
        return Ok(None);
    };
    if !guid.eq_ignore_ascii_case(POINT_DIRECTION_TYPE_GUID) || version != 4 {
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
        version,
    )?
    else {
        return Ok(None);
    };
    let [input] = decoded.inputs.as_slice() else {
        return Ok(None);
    };
    if !decoded.inputs_complete || input.value.local() != Some((u64::from(selector), None)) {
        return Ok(None);
    }
    let (Some(position), Some(direction), Some(reference_type)) =
        (decoded.position, decoded.direction, decoded.reference_type)
    else {
        return Ok(None);
    };
    Ok(Some(DesignSilhouetteDirection {
        position,
        direction,
        reference_type,
        frame: decoded.frame(bytes, version, |record| {
            Some((
                *records.offsets(record).first()?,
                types.get(u64::from(record))?,
            ))
        }),
        selection: records
            .offsets(selector)
            .first()
            .and_then(|start| sole_identity_selection(bytes, selector, *start)),
    }))
}
