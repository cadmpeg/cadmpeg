// SPDX-License-Identifier: Apache-2.0
//! Borrowed serialization of resolved column rows.

use super::DataBlockColumnRow;
use crate::om::column_row::{IndexRow, LinkedRow, TargetRow};
use crate::om::compact::{CompactIndexAtom, PositionedIndex};
use serde::ser::SerializeMap;
use serde::Serialize;

trait ColumnRowFrameWire {
    fn offset(&self) -> u64;
    fn serialize_fields<M: SerializeMap>(&self, wire: &mut M) -> Result<(), M::Error>;
    fn serialize_offsets<M: SerializeMap>(&self, wire: &mut M) -> Result<(), M::Error>;
}

fn serialize_compact_index<M: SerializeMap>(
    wire: &mut M,
    field: &str,
    raw_field: &str,
    atom: CompactIndexAtom,
) -> Result<(), M::Error> {
    crate::native::features::borrowed_wires::serialize_token_pair(
        wire,
        field,
        raw_field,
        atom.value(),
        atom.raw(),
    )
}

fn serialize_indices<M: SerializeMap, const N: usize>(
    wire: &mut M,
    indices: &[PositionedIndex<'_, String, u64>; N],
) -> Result<(), M::Error> {
    crate::native::features::borrowed_wires::serialize_located_tokens(
        wire,
        ("indices", "raw_indices", None, None),
        indices.iter().map(|index| {
            (
                index.atom.value(),
                crate::om::compact::RawCompactIndex(index.atom),
                None,
                index.offset,
            )
        }),
    )
}

fn serialize_target_and_indices<M: SerializeMap>(
    wire: &mut M,
    target: &PositionedIndex<'_, String, u64>,
    indices: &[PositionedIndex<'_, String, u64>; 3],
) -> Result<(), M::Error> {
    serialize_compact_index(wire, "target_index", "raw_target_index", target.atom)?;
    serialize_indices(wire, indices)?;
    wire.serialize_entry(
        "data_blocks",
        &super::wire::target_and_index_blocks(target, indices, String::as_str),
    )
}

impl ColumnRowFrameWire for IndexRow<String, u64> {
    fn offset(&self) -> u64 {
        self.offset()
    }
    fn serialize_fields<M: SerializeMap>(&self, wire: &mut M) -> Result<(), M::Error> {
        let indices = self.indices();
        serialize_compact_index(
            wire,
            "first_index",
            "raw_first_index",
            self.first_index().atom,
        )?;
        wire.serialize_entry("flag", &u8::from(self.flag()))?;
        serialize_indices(wire, &indices)?;
        wire.serialize_entry(
            "data_blocks",
            &indices.each_ref().map(|index| index.target.as_str()),
        )
    }
    fn serialize_offsets<M: SerializeMap>(&self, wire: &mut M) -> Result<(), M::Error> {
        wire.serialize_entry("first_index_source_offset", &self.first_index().offset)?;
        wire.serialize_entry(
            "index_source_offsets",
            &self.indices().map(|index| index.offset),
        )
    }
}

fn serialize_target_offsets<M: SerializeMap>(
    wire: &mut M,
    target: &crate::om::compact::PositionedIndex<'_, String, u64>,
    indices: &[crate::om::compact::PositionedIndex<'_, String, u64>; 3],
) -> Result<(), M::Error> {
    wire.serialize_entry("target_index_source_offset", &target.offset)?;
    wire.serialize_entry(
        "index_source_offsets",
        &indices.each_ref().map(|index| index.offset),
    )
}

impl ColumnRowFrameWire for LinkedRow<String, u64> {
    fn offset(&self) -> u64 {
        self.offset()
    }
    fn serialize_fields<M: SerializeMap>(&self, wire: &mut M) -> Result<(), M::Error> {
        let target = self.target_index();
        let indices = self.indices();
        serialize_compact_index(
            wire,
            "first_index",
            "raw_first_index",
            self.first_index().atom,
        )?;
        wire.serialize_entry("discriminator", &self.discriminator())?;
        serialize_target_and_indices(wire, &target, &indices)?;
        wire.serialize_entry("flag", &self.flag())?;
        wire.serialize_entry("mode", &self.mode())
    }
    fn serialize_offsets<M: SerializeMap>(&self, wire: &mut M) -> Result<(), M::Error> {
        wire.serialize_entry("first_index_source_offset", &self.first_index().offset)?;
        serialize_target_offsets(wire, &self.target_index(), &self.indices())
    }
}

impl ColumnRowFrameWire for TargetRow<String, u64> {
    fn offset(&self) -> u64 {
        self.offset()
    }
    fn serialize_fields<M: SerializeMap>(&self, wire: &mut M) -> Result<(), M::Error> {
        let target = self.target_index();
        let indices = self.indices();
        serialize_target_and_indices(wire, &target, &indices)?;
        wire.serialize_entry("mode", &self.mode())
    }
    fn serialize_offsets<M: SerializeMap>(&self, wire: &mut M) -> Result<(), M::Error> {
        serialize_target_offsets(wire, &self.target_index(), &self.indices())
    }
}

impl<F: ColumnRowFrameWire> Serialize for DataBlockColumnRow<F> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("section_ordinal", &self.section_ordinal)?;
        wire.serialize_entry("ordinal", &self.ordinal)?;
        self.frame.serialize_fields(&mut wire)?;
        wire.serialize_entry("source_entry", &self.source_entry)?;
        wire.serialize_entry("opening_data_block", &self.opening_data_block)?;
        wire.serialize_entry("opening_block_offset", &self.opening_block_offset)?;
        wire.serialize_entry("source_offset", &self.frame.offset())?;
        self.frame.serialize_offsets(&mut wire)?;
        wire.end()
    }
}
