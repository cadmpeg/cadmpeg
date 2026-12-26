// SPDX-License-Identifier: Apache-2.0
//! Borrowed serialization of resolved column rows.

use super::{DataBlockIndexRow, DataBlockLinkedIndexRow, DataBlockTargetIndexRow};
use crate::om::compact::RawCompactIndex;
use serde::ser::SerializeMap;
use serde::Serialize;

macro_rules! common_open {
    ($wire:ident, $row:ident) => {
        $wire.serialize_entry("id", &$row.id)?;
        $wire.serialize_entry("section_ordinal", &$row.section_ordinal)?;
        $wire.serialize_entry("ordinal", &$row.ordinal)?;
    };
}
macro_rules! common_source {
    ($wire:ident, $row:ident) => {
        $wire.serialize_entry("source_entry", &$row.source_entry)?;
        $wire.serialize_entry("opening_data_block", &$row.opening_data_block)?;
        $wire.serialize_entry("opening_block_offset", &$row.opening_block_offset)?;
        $wire.serialize_entry("source_offset", &$row.frame.offset())?;
    };
}
macro_rules! indices {
    ($wire:ident, $row:ident) => {
        $wire.serialize_entry(
            "indices",
            &$row.frame.indices().map(|index| index.atom.value()),
        )?;
        $wire.serialize_entry(
            "raw_indices",
            &$row
                .frame
                .indices()
                .map(|index| RawCompactIndex(index.atom)),
        )?;
    };
}

impl Serialize for DataBlockIndexRow {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        common_open!(wire, self);
        wire.serialize_entry("first_index", &self.frame.first_index().atom.value())?;
        wire.serialize_entry(
            "raw_first_index",
            &RawCompactIndex(self.frame.first_index().atom),
        )?;
        wire.serialize_entry("flag", &u8::from(self.frame.flag()))?;
        indices!(wire, self);
        wire.serialize_entry(
            "data_blocks",
            &self.frame.indices().map(|index| index.target.as_str()),
        )?;
        common_source!(wire, self);
        wire.serialize_entry(
            "first_index_source_offset",
            &self.frame.first_index().offset,
        )?;
        wire.serialize_entry(
            "index_source_offsets",
            &self.frame.indices().map(|index| index.offset),
        )?;
        wire.end()
    }
}

impl Serialize for DataBlockLinkedIndexRow {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        common_open!(wire, self);
        wire.serialize_entry("first_index", &self.frame.first_index().atom.value())?;
        wire.serialize_entry(
            "raw_first_index",
            &RawCompactIndex(self.frame.first_index().atom),
        )?;
        wire.serialize_entry("discriminator", &self.frame.discriminator())?;
        wire.serialize_entry("target_index", &self.frame.target_index().atom.value())?;
        wire.serialize_entry(
            "raw_target_index",
            &RawCompactIndex(self.frame.target_index().atom),
        )?;
        indices!(wire, self);
        wire.serialize_entry(
            "data_blocks",
            &[
                self.frame.target_index().target.as_str(),
                self.frame.indices()[0].target.as_str(),
                self.frame.indices()[1].target.as_str(),
                self.frame.indices()[2].target.as_str(),
            ],
        )?;
        wire.serialize_entry("flag", &self.frame.flag())?;
        wire.serialize_entry("mode", &self.frame.mode())?;
        common_source!(wire, self);
        wire.serialize_entry(
            "first_index_source_offset",
            &self.frame.first_index().offset,
        )?;
        wire.serialize_entry(
            "target_index_source_offset",
            &self.frame.target_index().offset,
        )?;
        wire.serialize_entry(
            "index_source_offsets",
            &self.frame.indices().map(|index| index.offset),
        )?;
        wire.end()
    }
}

impl Serialize for DataBlockTargetIndexRow {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        common_open!(wire, self);
        wire.serialize_entry("target_index", &self.frame.target_index().atom.value())?;
        wire.serialize_entry(
            "raw_target_index",
            &RawCompactIndex(self.frame.target_index().atom),
        )?;
        indices!(wire, self);
        wire.serialize_entry(
            "data_blocks",
            &[
                self.frame.target_index().target.as_str(),
                self.frame.indices()[0].target.as_str(),
                self.frame.indices()[1].target.as_str(),
                self.frame.indices()[2].target.as_str(),
            ],
        )?;
        wire.serialize_entry("mode", &self.frame.mode())?;
        common_source!(wire, self);
        wire.serialize_entry(
            "target_index_source_offset",
            &self.frame.target_index().offset,
        )?;
        wire.serialize_entry(
            "index_source_offsets",
            &self.frame.indices().map(|index| index.offset),
        )?;
        wire.end()
    }
}
