// SPDX-License-Identifier: Apache-2.0
//! Borrowed serialization of datum-plane payloads and descriptors.

use super::borrowed_wires::serialize_feature_header;
use super::{
    FeatureDatumPlaneDescriptor, FeatureDatumPlanePayload, FeaturePayloadBlock,
    FeaturePayloadContent,
};
use crate::om::compact::RawCompactIndex;
use crate::om::datum_index::DatumIndexLane;
use serde::ser::SerializeMap;
use serde::Serialize;

#[derive(Serialize)]
struct PayloadRef<'a> {
    id: &'a str,
    operation_label: &'a str,
    datum_plane_header: &'a str,
    #[serde(flatten)]
    content: &'a FeaturePayloadContent<Vec<FeaturePayloadBlock>>,
    #[serde(flatten)]
    index: IndexColumns<'a>,
}

struct IndexColumns<'a>(Option<&'a DatumIndexLane<u64>>);

impl Serialize for IndexColumns<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        if let Some(lane) = self.0 {
            wire.serialize_entry("index_lane_offset", &lane.offset())?;
            wire.serialize_entry(
                "index_lane_declared_count",
                &usize::from(lane.declared_count()),
            )?;
            super::borrowed_wires::serialize_located_tokens(
                &mut wire,
                (
                    "index_lane_values",
                    "index_lane_raw_indices",
                    None,
                    Some("index_lane_value_offsets"),
                ),
                lane.indices().map(|entry| {
                    (
                        entry.atom.value(),
                        RawCompactIndex(entry.atom),
                        None,
                        entry.offset,
                    )
                }),
            )?;
            wire.serialize_entry("index_lane_trailer", &lane.trailer())?;
        }
        wire.end()
    }
}

impl Serialize for FeatureDatumPlanePayload {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        PayloadRef {
            id: &self.id,
            operation_label: &self.operation_label,
            datum_plane_header: &self.datum_plane_header,
            content: &self.content,
            index: IndexColumns(self.index_lane.as_ref()),
        }
        .serialize(serializer)
    }
}

impl Serialize for FeatureDatumPlaneDescriptor {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        serialize_feature_header(&mut wire, &self.id, &self.operation_label)?;
        wire.serialize_entry("datum_plane_header", &self.datum_plane_header)?;
        wire.serialize_entry("ordinal", &self.ordinal)?;
        wire.serialize_entry("data_block", &self.data_block)?;
        wire.serialize_entry("identity", self.descriptor.identity())?;
        wire.serialize_entry(
            "suffix",
            &cadmpeg_ir::native::bytes::NativeBytes::iter_wire(self.descriptor.suffix_bytes()),
        )?;
        wire.serialize_entry("schema_index", &self.descriptor.schema_index())?;
        wire.serialize_entry("label", self.descriptor.label())?;
        wire.serialize_entry("source_offset", &self.source_offset)?;
        wire.end()
    }
}
