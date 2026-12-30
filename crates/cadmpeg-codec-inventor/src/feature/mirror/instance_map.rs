// SPDX-License-Identifier: Apache-2.0
//! Single-entry Mirror instance maps.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;

use crate::feature::{property, PmDcFeaturePropertyKind, PmDcFeaturePropertyPayload};
use crate::pmdc::{state_content_header, PmDcReference};
use crate::reader::Cursor;

pub(crate) const TYPE: [u8; 16] = [
    0x54, 0xff, 0x26, 0x1a, 0x4a, 0x42, 0x57, 0x67, 0x64, 0x92, 0x95, 0xab, 0xae, 0x7c, 0x3d, 0xb8,
];

pub(crate) fn parse(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<Option<PmDcFeaturePropertyPayload>, CodecError> {
    use crate::layout::pm_dc_mirror_instance_map_single_tail as layout;

    if !matches!(version, 19 | 25) {
        return Ok(None);
    }
    let mut cursor = Cursor::new(source);
    let header = state_content_header(&mut cursor, version)?;
    if cursor.remaining() != layout::LEN {
        return Ok(None);
    }
    let mut tail = cursor.into_view();
    if tail.req_i32_le()? != layout::STATE_VALUE
        || tail.req_u16_le()? != layout::MAP_MARKER_VALUE
        || tail.req_u16_le()? != layout::MAP_SIGNATURE_VALUE
        || tail.req_u32_le()? != layout::MAP_COUNT_VALUE
        || tail.req_u32_le()? != layout::MAP_VALUE_VALUE
        || tail.req_u32_le()? != layout::SOURCE_TAG_VALUE
    {
        return Ok(None);
    }
    let source = PmDcReference::from_packed(tail.req_u32_le()?);
    if tail.req_u16_le()? != layout::RESULT_MARKER_VALUE
        || tail.req_u16_le()? != layout::RESULT_SIGNATURE_VALUE
        || tail.req_u32_le()? != layout::RESULT_COUNT_VALUE
        || tail.req_u32_le()? != layout::RESULT_METADATA0_VALUE
        || tail.req_u32_le()? != layout::RESULT_METADATA1_VALUE
    {
        return Ok(None);
    }
    let result = PmDcReference::from_packed(tail.req_u32_le()?);
    if tail.req_u32_le()? != layout::TERMINAL_VALUE_VALUE
        || tail.req_u32_le()? != layout::OWNER_COUNT_VALUE
    {
        return Ok(None);
    }
    let owner = PmDcReference::from_packed(tail.req_u32_le()?);
    let definition = if version == 19 {
        if !reference_form(&[source, result, owner]) {
            return Ok(None);
        }
        super::Property::InstanceMap {
            source,
            result,
            owner,
        }
    } else {
        if source.qualified() || source.index() == 0 || !reference_form(&[result, owner]) {
            return Ok(None);
        }
        super::Property::PlaneMap {
            source_index: source.index(),
            result,
            owner,
        }
    };
    Ok(Some(property(
        version,
        header,
        PmDcFeaturePropertyKind::Mirror { definition },
    )))
}

/// Whether the references are qualified, nonzero, and distinct.
pub(super) fn reference_form(references: &[PmDcReference]) -> bool {
    let mut remaining = references;
    while let Some((reference, rest)) = remaining.split_first() {
        if !reference.qualified() || reference.index() == 0 || rest.contains(reference) {
            return false;
        }
        remaining = rest;
    }
    true
}
