// SPDX-License-Identifier: Apache-2.0
//! Projection links from sketch curves to the model edges they follow.

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use serde::{Deserialize, Serialize};

use super::member_curve;
use crate::pmdc::{
    content_header, state_content_header, u32_list_with_context, Cursor, PmDcContentHeader,
    PmDcReference, PmDcU32List,
};
use crate::record_identity::RecordTypeId;

pub(super) const TYPE: [u8; 16] = [
    0xf3, 0x16, 0xde, 0x64, 0xd1, 0x11, 0xa8, 0xf1, 0x00, 0x08, 0x38, 0xb1, 0xd2, 0xdd, 0xdc, 0x09,
];
pub(super) const EDGE_ITEM_TYPE: [u8; 16] = [
    0x82, 0x69, 0x5c, 0x37, 0xd1, 0x11, 0x51, 0x6b, 0x00, 0x08, 0xa1, 0xba, 0x32, 0xa3, 0xdc, 0x09,
];

/// The curve-kind code of a projection link tail, by the curve's record type.
pub(super) fn kind_code(type_id: &RecordTypeId) -> Option<u16> {
    for (bytes, code) in [
        (super::LINE_TYPE, 23u16),
        (super::CIRCLE_TYPE, 11),
        (super::ELLIPSE_TYPE, 17),
        (member_curve::TYPE, 54),
    ] {
        if *type_id == RecordTypeId::from_bytes(bytes) {
            return Some(code);
        }
    }
    None
}

/// A projection link: the sketch curve, its sketch transform, and the edge
/// item of the model edge the curve was projected from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct ProjectionLinkPayload {
    save_version_major: u8,
    header: PmDcContentHeader,
    value: u32,
    pub(crate) curve: PmDcReference,
    transform: PmDcReference,
    pub(crate) edge_item: PmDcReference,
    pub(crate) kind: u16,
}

/// An edge item: the source indexes of the edge naming selectors that name
/// the edges of one picked model edge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct EdgeItemPayload {
    save_version_major: u8,
    pub(crate) header: PmDcContentHeader,
    pub(crate) indices: PmDcU32List,
    pub(crate) index_value: i32,
    pub(crate) value: u32,
}

/// The source index of an edge naming selector that an edge item names. The
/// selector record grammar is the one the feature edge selections read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct SelectorSourcePayload {
    save_version_major: u8,
    pub(crate) source_index: u32,
}

pub(crate) fn parse_link(
    source: View<'_>,
    version: u8,
) -> Result<ProjectionLinkPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = state_content_header(&mut cursor, version)?;
    let value = cursor.u32("projection link value")?;
    let curve = cursor.reference("projection link curve reference")?;
    let transform = cursor.reference("projection link transform reference")?;
    let edge_item = cursor.reference("projection link edge-item reference")?;
    let kind = cursor.u16("projection link curve kind")?;
    cursor.finish("projection link")?;
    if curve.index() == 0 || transform.index() == 0 || edge_item.index() == 0 {
        return Err(CodecError::NotImplemented(
            "Inventor projection link has a null reference".into(),
        ));
    }
    Ok(ProjectionLinkPayload {
        save_version_major: version,
        header,
        value,
        curve,
        transform,
        edge_item,
        kind,
    })
}

pub(crate) fn parse_edge_item(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<EdgeItemPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let indices = u32_list_with_context(ctx, &mut cursor, 2, "edge item index list")?;
    let index_value = if indices.values().is_empty() {
        -1
    } else {
        cursor.i32("edge item index value")?
    };
    let value = cursor.u32("edge item value")?;
    cursor.finish("edge item")?;
    Ok(EdgeItemPayload {
        save_version_major: version,
        header,
        indices,
        index_value,
        value,
    })
}

pub(crate) fn parse_selector_source(
    source: View<'_>,
    version: u8,
) -> Result<SelectorSourcePayload, CodecError> {
    let source_index = crate::feature::edge_selection::historical::source(source, version)?;
    Ok(SelectorSourcePayload {
        save_version_major: version,
        source_index,
    })
}

impl crate::record_identity::RecordPayload for ProjectionLinkPayload {
    const KIND: &'static str = "sketch-projection-link";
}

impl crate::record_identity::RecordPayload for EdgeItemPayload {
    const KIND: &'static str = "sketch-edge-item";
}

impl crate::record_identity::RecordPayload for SelectorSourcePayload {
    const KIND: &'static str = "sketch-edge-selector";
}

#[cfg(test)]
mod tests;
