// SPDX-License-Identifier: Apache-2.0
//! Borrowed serialization of operation body-reference lanes.

use super::borrowed_wires::{serialize_feature_header, serialize_located_tokens};
use super::{
    FeatureOperationBodyReferenceLane, FeatureOperationBodyReferenceLaneEncoding,
    FeatureOperationBodyReferences,
};
use serde::ser::SerializeMap;
use serde::Serialize;

impl Serialize for FeatureOperationBodyReferenceLane {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        serialize_feature_header(&mut wire, &self.id, &self.operation_label)?;
        wire.serialize_entry("body_reference_ordinal", &self.body_reference_ordinal)?;
        wire.serialize_entry("body_object_index", &self.body_object_index)?;
        wire.serialize_entry("branch", &self.branch)?;
        match &self.references {
            FeatureOperationBodyReferences::CompactIndex(references) => {
                wire.serialize_entry(
                    "encoding",
                    &FeatureOperationBodyReferenceLaneEncoding::CompactIndex,
                )?;
                serialize_located_tokens(
                    &mut wire,
                    (
                        "object_indices",
                        "raw_object_indices",
                        Some("data_blocks"),
                        Some("source_offsets"),
                    ),
                    references.iter().map(|r| {
                        (
                            r.token.value(),
                            cadmpeg_ir::native::bytes::NativeBytes::from(r.token.raw()),
                            r.data_block.as_deref(),
                            r.source_offset,
                        )
                    }),
                )?;
            }
            FeatureOperationBodyReferences::PayloadObjectIndex(references) => {
                wire.serialize_entry(
                    "encoding",
                    &FeatureOperationBodyReferenceLaneEncoding::PayloadObjectIndex,
                )?;
                serialize_located_tokens(
                    &mut wire,
                    (
                        "object_indices",
                        "raw_object_indices",
                        Some("data_blocks"),
                        Some("source_offsets"),
                    ),
                    references.iter().map(|r| {
                        (
                            r.token.value(),
                            cadmpeg_ir::native::bytes::NativeBytes::from(r.token.raw()),
                            r.data_block.as_deref(),
                            r.source_offset,
                        )
                    }),
                )?;
            }
        }
        wire.end()
    }
}
