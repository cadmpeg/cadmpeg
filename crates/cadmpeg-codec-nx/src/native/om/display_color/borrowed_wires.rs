// SPDX-License-Identifier: Apache-2.0
//! Borrowed color-assignment row encodings and display token.

use cadmpeg_ir::native::bytes::NativeBytes;

use super::super::column_row::wire::{LinkedRowEncodingWire, TargetRowEncodingWire};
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
        #[serde(flatten)]
        fields: LinkedRowEncodingWire<RawCompactIndex>,
    },
    Target {
        #[serde(flatten)]
        fields: TargetRowEncodingWire<RawCompactIndex>,
    },
}

impl From<&RmDisplayColorAssignmentEncoding> for EncodingView {
    fn from(value: &RmDisplayColorAssignmentEncoding) -> Self {
        match value {
            RmDisplayColorAssignmentEncoding::Linked(row) => {
                let first = row.first_index();
                let (object_index, raw_object_index, object_index_source_offset) =
                    super::super::column_row::wire::atom_triple(
                        first.atom,
                        first.offset,
                        RawCompactIndex,
                    );
                Self::Linked {
                    object_index,
                    raw_object_index,
                    object_index_source_offset,
                    fields: LinkedRowEncodingWire::from_borrowed(row),
                }
            }
            RmDisplayColorAssignmentEncoding::Target(row) => Self::Target {
                fields: TargetRowEncodingWire::from_borrowed(row),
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
