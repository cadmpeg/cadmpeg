// SPDX-License-Identifier: Apache-2.0
//! Borrowed native wires for hole feature records.

use super::{
    FeatureHolePackageConstructionGroupLane, FeatureSimpleHoleConstructionGroup,
    FeatureSimpleHoleRepeatedScalarLane, FeatureSimpleHoleRepeatedScalarLaneBlockReferences,
    FeatureSymbolicThreadTextFrame,
};
use cadmpeg_core::iter_wire::IterWire;
use serde::ser::SerializeMap;
use serde::Serialize;

impl Serialize for FeatureSymbolicThreadTextFrame {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("symbolic_thread", &self.symbolic_thread)?;
        wire.serialize_entry("ordinal", &self.ordinal)?;
        wire.serialize_entry("marker", &3_u8)?;
        wire.serialize_entry("value", &self.value)?;
        wire.serialize_entry("source_offset", &self.source_offset)?;
        wire.end()
    }
}

impl Serialize for FeatureSimpleHoleRepeatedScalarLane {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
        wire.serialize_entry(
            "values",
            &IterWire(self.values.iter().map(|token| token.scalar.value().get())),
        )?;
        wire.serialize_entry(
            "raw_values",
            &IterWire(
                self.values
                    .iter()
                    .map(|token| cadmpeg_ir::native::bytes::NativeBytes::from(token.scalar.raw())),
            ),
        )?;
        wire.serialize_entry(
            "first_witness_offsets",
            &IterWire(self.values.iter().map(|token| token.witness_offsets[0])),
        )?;
        wire.serialize_entry(
            "second_witness_offsets",
            &IterWire(self.values.iter().map(|token| token.witness_offsets[1])),
        )?;
        wire.end()
    }
}

impl Serialize for FeatureSimpleHoleRepeatedScalarLaneBlockReferences {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
        wire.serialize_entry(
            "first_data_blocks",
            &self
                .first
                .references
                .each_ref()
                .map(|item| item.data_block.as_str()),
        )?;
        wire.serialize_entry(
            "second_data_blocks",
            &self
                .second
                .references
                .each_ref()
                .map(|item| item.data_block.as_str()),
        )?;
        if self.first.wrapped {
            wire.serialize_entry(
                "first_reference_prefix",
                &cadmpeg_ir::native::bytes::NativeBytes::from(
                    crate::om::simple_hole_references::FIRST_PREFIX,
                ),
            )?;
        }
        if self.second.wrapped {
            wire.serialize_entry(
                "second_reference_prefix",
                &cadmpeg_ir::native::bytes::NativeBytes::from(
                    crate::om::simple_hole_references::SECOND_PREFIX,
                ),
            )?;
        }
        wire.serialize_entry(
            "first_reference_offsets",
            &self
                .first
                .references
                .each_ref()
                .map(|item| item.source_offset),
        )?;
        wire.serialize_entry(
            "second_reference_offsets",
            &self
                .second
                .references
                .each_ref()
                .map(|item| item.source_offset),
        )?;
        wire.end()
    }
}

impl Serialize for FeatureSimpleHoleConstructionGroup {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("first_data_blocks", &self.first_data_blocks)?;
        wire.serialize_entry("second_data_blocks", &self.second_data_blocks)?;
        wire.serialize_entry(
            "operation_labels",
            &IterWire(
                self.members
                    .iter()
                    .map(|item| item.operation_label.as_str()),
            ),
        )?;
        wire.serialize_entry(
            "scalar_lanes",
            &IterWire(self.members.iter().map(|item| item.scalar_lane.as_str())),
        )?;
        wire.serialize_entry(
            "block_references",
            &IterWire(
                self.members
                    .iter()
                    .map(|item| item.block_reference.as_str()),
            ),
        )?;
        wire.end()
    }
}

impl Serialize for FeatureHolePackageConstructionGroupLane {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
        wire.serialize_entry("selector", &self.selector.get())?;
        wire.serialize_entry("branch", &self.branch.get())?;
        wire.serialize_entry(
            "object_indices",
            &self.references.each_ref().map(|item| item.token.value()),
        )?;
        wire.serialize_entry(
            "raw_object_indices",
            &self
                .references
                .each_ref()
                .map(|item| cadmpeg_ir::native::bytes::NativeBytes::from(item.token.raw())),
        )?;
        wire.serialize_entry(
            "data_blocks",
            &self
                .references
                .each_ref()
                .map(|item| item.data_block.as_str()),
        )?;
        wire.serialize_entry("payload_offset", &self.payload_offset)?;
        wire.serialize_entry("source_offset", &self.source_offset)?;
        wire.serialize_entry(
            "reference_source_offsets",
            &self.references.each_ref().map(|item| item.source_offset),
        )?;
        wire.end()
    }
}
