// SPDX-License-Identifier: Apache-2.0
//! Borrowed serialization of creation-display row forms.

use super::super::column_row::wire::{LinkedRowEncodingWire, TargetRowEncodingWire};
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
        #[serde(flatten)]
        fields: LinkedRowEncodingWire<RawCompactIndex>,
    },
    Target {
        #[serde(flatten)]
        fields: TargetRowEncodingWire<RawCompactIndex>,
    },
}

impl From<&RmCreationDisplayDataEncoding> for EncodingView {
    fn from(value: &RmCreationDisplayDataEncoding) -> Self {
        match value {
            RmCreationDisplayDataEncoding::Index(row) => {
                let (indices, raw_indices, index_source_offsets) =
                    super::super::column_row::wire::index_columns(&row.indices(), RawCompactIndex);
                Self::Index {
                    flag: u8::from(row.flag()),
                    indices,
                    raw_indices,
                    index_source_offsets,
                }
            }
            RmCreationDisplayDataEncoding::Linked { row, .. } => Self::Linked {
                fields: LinkedRowEncodingWire::from_borrowed(row),
            },
            RmCreationDisplayDataEncoding::Target { row, .. } => Self::Target {
                fields: TargetRowEncodingWire::from_borrowed(row),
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
            crate::native::features::borrowed_wires::serialize_token_pair(
                &mut wire,
                "first_index",
                "raw_first_index",
                first.atom.value(),
                first.atom.raw(),
            )?;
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
