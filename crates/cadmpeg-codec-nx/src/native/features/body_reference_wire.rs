// SPDX-License-Identifier: Apache-2.0
//! Borrowed serialization of operation body-reference lanes.

use super::borrowed_wires::serialize_feature_header;
use super::{
    FeatureOperationBodyReferenceLane, FeatureOperationBodyReferenceLaneEncoding,
    FeatureOperationBodyReferences,
};
use cadmpeg_core::iter_wire::IterWire;
use serde::ser::SerializeMap;
use serde::Serialize;

impl Serialize for FeatureOperationBodyReferenceLane {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        serialize_feature_header(&mut wire, &self.id, &self.operation_label)?;
        wire.serialize_entry("body_reference_ordinal", &self.body_reference_ordinal)?;
        wire.serialize_entry("body_object_index", &self.body_object_index)?;
        wire.serialize_entry("branch", &self.branch)?;
        macro_rules! columns {
            ($references:expr, $encoding:expr) => {{
                wire.serialize_entry("encoding", &$encoding)?;
                wire.serialize_entry(
                    "object_indices",
                    &IterWire($references.iter().map(|reference| reference.token.value())),
                )?;
                wire.serialize_entry(
                    "raw_object_indices",
                    &IterWire($references.iter().map(|reference| {
                        cadmpeg_ir::native::bytes::NativeBytes::from(reference.token.raw())
                    })),
                )?;
                wire.serialize_entry(
                    "data_blocks",
                    &IterWire(
                        $references
                            .iter()
                            .map(|reference| reference.data_block.as_deref()),
                    ),
                )?;
                wire.serialize_entry(
                    "source_offsets",
                    &IterWire($references.iter().map(|reference| reference.source_offset)),
                )?;
            }};
        }
        match &self.references {
            FeatureOperationBodyReferences::CompactIndex(references) => {
                columns!(
                    references,
                    FeatureOperationBodyReferenceLaneEncoding::CompactIndex
                );
            }
            FeatureOperationBodyReferences::PayloadObjectIndex(references) => {
                columns!(
                    references,
                    FeatureOperationBodyReferenceLaneEncoding::PayloadObjectIndex
                );
            }
        }
        wire.end()
    }
}
