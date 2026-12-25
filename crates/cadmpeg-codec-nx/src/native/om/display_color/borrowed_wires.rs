// SPDX-License-Identifier: Apache-2.0
//! Borrowed color-assignment row encodings and display token.

use cadmpeg_ir::native::bytes::NativeBytes;

use super::{RmDisplayColorAssignment, RmDisplayColorAssignmentEncoding};
use crate::om::compact::RawCompactIndex;
use serde::ser::SerializeMap;
use serde::Serialize;

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum EncodingView {
    Linked {
        object_index: u32,
        raw_object_index: RawCompactIndex,
        object_index_source_offset: u64,
        discriminator: crate::om::discriminators::LinkedIndexDiscriminator,
        target_index: u32,
        raw_target_index: RawCompactIndex,
        target_index_source_offset: u64,
        indices: [u32; 3],
        raw_indices: [RawCompactIndex; 3],
        index_source_offsets: [u64; 3],
        flag: crate::om::discriminators::LinkedIndexFlag,
        mode: crate::om::discriminators::IndexRowMode,
    },
    Target {
        target_index: u32,
        raw_target_index: RawCompactIndex,
        target_index_source_offset: u64,
        indices: [u32; 3],
        raw_indices: [RawCompactIndex; 3],
        index_source_offsets: [u64; 3],
        mode: crate::om::discriminators::IndexRowMode,
    },
}

impl From<&RmDisplayColorAssignmentEncoding> for EncodingView {
    fn from(value: &RmDisplayColorAssignmentEncoding) -> Self {
        match value {
            RmDisplayColorAssignmentEncoding::Linked(row) => Self::Linked {
                object_index: row.first_index().atom.value(),
                raw_object_index: RawCompactIndex(row.first_index().atom),
                object_index_source_offset: row.first_index().offset,
                discriminator: row.discriminator(),
                target_index: row.target_index().atom.value(),
                raw_target_index: RawCompactIndex(row.target_index().atom),
                target_index_source_offset: row.target_index().offset,
                indices: row.indices().map(|index| index.atom.value()),
                raw_indices: row.indices().map(|index| RawCompactIndex(index.atom)),
                index_source_offsets: row.indices().map(|index| index.offset),
                flag: row.flag(),
                mode: row.mode(),
            },
            RmDisplayColorAssignmentEncoding::Target(row) => Self::Target {
                target_index: row.target_index().atom.value(),
                raw_target_index: RawCompactIndex(row.target_index().atom),
                target_index_source_offset: row.target_index().offset,
                indices: row.indices().map(|index| index.atom.value()),
                raw_indices: row.indices().map(|index| RawCompactIndex(index.atom)),
                index_source_offsets: row.indices().map(|index| index.offset),
                mode: row.mode(),
            },
        }
    }
}

impl Serialize for RmDisplayColorAssignmentEncoding {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        EncodingView::from(self).serialize(serializer)
    }
}

impl Serialize for RmDisplayColorAssignment {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        let (raw, width) = self.frame.color_index.display_token();
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("ordinal", &self.ordinal)?;
        wire.serialize_entry("encoding", &self.frame.encoding)?;
        if let Some(target) = &self.target_object_id {
            wire.serialize_entry("target_object_id", target)?;
        }
        wire.serialize_entry("color_index", &self.frame.color_index.value())?;
        wire.serialize_entry("color_definition", &self.color_definition)?;
        wire.serialize_entry("raw_color_index", &NativeBytes::from(&raw[..width]))?;
        wire.serialize_entry("source_entry", &self.source_entry)?;
        wire.serialize_entry("source_offset", &self.frame.offset())?;
        wire.serialize_entry("row_source_offset", &self.frame.encoding.offset())?;
        wire.end()
    }
}
