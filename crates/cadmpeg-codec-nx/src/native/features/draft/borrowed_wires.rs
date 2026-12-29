// SPDX-License-Identifier: Apache-2.0
//! Borrowed serialization of draft construction lanes.

use cadmpeg_ir::native::bytes::NativeBytes;

use super::super::borrowed_wires::{serialize_located_tokens, serialize_payload_scalar_lane};
use super::{
    FeatureDraftConstructionBinary32Lane, FeatureDraftConstructionBinary64Lane,
    FeatureDraftConstructionIdentityFrame, FeatureDraftConstructionIndexLane,
    FeatureDraftConstructionIndices, FeatureDraftConstructionTerminalLane,
};
use crate::om::compact::RawCompactIndex;
use cadmpeg_core::iter_wire::IterWire;
use serde::ser::SerializeMap;
use serde::Serialize;

impl Serialize for FeatureDraftConstructionIndexLane {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
        macro_rules! indices {
            ($frame:expr) => {{
                wire.serialize_entry("declared_count", &usize::from($frame.declared_count()))?;
                wire.serialize_entry(
                    "indices",
                    &IterWire($frame.indices().map(|index| index.atom.value())),
                )?;
                wire.serialize_entry(
                    "raw_indices",
                    &IterWire($frame.indices().map(|index| RawCompactIndex(index.atom))),
                )?;
            }};
        }
        match &self.indices {
            FeatureDraftConstructionIndices::Unresolved(frame) => {
                indices!(frame);
                wire.serialize_entry(
                    "source_offsets",
                    &IterWire(frame.indices().map(|index| index.offset)),
                )?;
            }
            FeatureDraftConstructionIndices::Resolved(frame) => {
                indices!(frame);
                wire.serialize_entry(
                    "data_blocks",
                    &IterWire(frame.indices().map(|index| index.target.as_str())),
                )?;
                wire.serialize_entry(
                    "source_offsets",
                    &IterWire(frame.indices().map(|index| index.offset)),
                )?;
            }
        }
        wire.end()
    }
}

impl Serialize for FeatureDraftConstructionBinary64Lane {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        serialize_payload_scalar_lane(
            &mut wire,
            (
                &self.id,
                &self.operation_label,
                "graph_payload",
                &self.graph_payload,
                self.ordinal,
            ),
            |_| Ok(()),
            (&self.lane, self.source_offset),
            |atom| atom.value().get(),
            |atom| NativeBytes::from(atom.raw()),
        )?;
        wire.end()
    }
}

impl Serialize for FeatureDraftConstructionBinary32Lane {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        serialize_payload_scalar_lane(
            &mut wire,
            (
                &self.id,
                &self.operation_label,
                "graph_payload",
                &self.graph_payload,
                self.ordinal,
            ),
            |wire| {
                wire.serialize_entry(
                    "discriminator",
                    &NativeBytes::from(self.lane.form().discriminator()),
                )?;
                wire.serialize_entry("branch", &u8::from(self.lane.form()))
            },
            (&self.lane, self.source_offset),
            |atom| atom.value().get(),
            |atom| NativeBytes::from(atom.raw()),
        )?;
        wire.end()
    }
}

impl Serialize for FeatureDraftConstructionIdentityFrame {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (prefix, length) = self.frame.prefix_stack();
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
        wire.serialize_entry(
            "draft_construction_payload",
            &self.draft_construction_payload,
        )?;
        wire.serialize_entry("ordinal", &self.ordinal)?;
        wire.serialize_entry("prefix", &NativeBytes::from(&prefix[..length]))?;
        wire.serialize_entry("form", &self.frame.form())?;
        wire.serialize_entry("identity", self.frame.identity())?;
        wire.serialize_entry("payload_offset", &self.frame.offset())?;
        wire.serialize_entry("identity_payload_offset", &self.frame.identity_offset())?;
        wire.serialize_entry("source_offset", &self.source_offset)?;
        wire.serialize_entry("identity_source_offset", &self.identity_source_offset)?;
        wire.end()
    }
}

impl Serialize for FeatureDraftConstructionTerminalLane {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
        serialize_located_tokens(
            &mut wire,
            ("indices", "raw_indices", None, None),
            self.lane.indices().iter().map(|token| {
                (
                    token.atom.value(),
                    token.atom.raw().as_slice(),
                    None,
                    token.offset,
                )
            }),
        )?;
        wire.serialize_entry("tail", &NativeBytes::from(self.lane.tail()))?;
        wire.serialize_entry(
            "index_source_offsets",
            &self.lane.indices().map(|token| token.offset),
        )?;
        wire.serialize_entry("source_offset", &self.lane.offset())?;
        wire.end()
    }
}
