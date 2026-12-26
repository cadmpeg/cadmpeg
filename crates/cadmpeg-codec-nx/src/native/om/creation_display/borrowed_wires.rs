// SPDX-License-Identifier: Apache-2.0
//! Borrowed serialization of creation-display row forms.

use super::{RmCreationDisplayDataEncoding, RmCreationDisplayDataRelation, CLASS_NAME};
use crate::om::compact::RawCompactIndex;
use serde::ser::SerializeMap;
use serde::Serialize;

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum EncodingView {
    Index {
        flag: u8,
        indices: [u32; 4],
        raw_indices: [RawCompactIndex; 4],
        index_source_offsets: [u64; 4],
    },
    Linked {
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

impl From<&RmCreationDisplayDataEncoding> for EncodingView {
    fn from(value: &RmCreationDisplayDataEncoding) -> Self {
        match value {
            RmCreationDisplayDataEncoding::Index(row) => Self::Index {
                flag: u8::from(row.flag()),
                indices: row.indices().map(|index| index.atom.value()),
                raw_indices: row.indices().map(|index| RawCompactIndex(index.atom)),
                index_source_offsets: row.indices().map(|index| index.offset),
            },
            RmCreationDisplayDataEncoding::Linked { row, .. } => Self::Linked {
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
            RmCreationDisplayDataEncoding::Target { row, .. } => Self::Target {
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

impl Serialize for RmCreationDisplayDataRelation {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("ordinal", &self.ordinal)?;
        let first = match &self.encoding {
            RmCreationDisplayDataEncoding::Index(row) => Some(row.first_index()),
            RmCreationDisplayDataEncoding::Linked { row, .. } => Some(row.first_index()),
            RmCreationDisplayDataEncoding::Target { .. } => None,
        };
        if let Some(first) = first {
            wire.serialize_entry("first_index", &first.atom.value())?;
            wire.serialize_entry("raw_first_index", &RawCompactIndex(first.atom))?;
            wire.serialize_entry("first_index_source_offset", &first.offset)?;
        }
        wire.serialize_entry("class_name", CLASS_NAME)?;
        wire.serialize_entry("class_definition", &self.class_definition)?;
        wire.serialize_entry("encoding", &EncodingView::from(&self.encoding))?;
        let target = match &self.encoding {
            RmCreationDisplayDataEncoding::Index(_) => None,
            RmCreationDisplayDataEncoding::Linked {
                target_object_id, ..
            }
            | RmCreationDisplayDataEncoding::Target {
                target_object_id, ..
            } => target_object_id.as_ref(),
        };
        if let Some(target) = target {
            wire.serialize_entry("target_object_id", target)?;
        }
        wire.serialize_entry("source_entry", &self.source_entry)?;
        wire.serialize_entry("source_offset", &self.encoding.offset())?;
        wire.end()
    }
}
