// SPDX-License-Identifier: Apache-2.0
//! Borrowed serialization of the structured EXTRUDE branch.

use cadmpeg_ir::native::bytes::NativeBytes;

use super::super::borrowed_wires::{
    serialize_feature_header, serialize_located_tokens, serialize_token_pair,
};
use super::FeatureExtrudePayload32Branch;
use crate::om::compact::RawCompactIndex;
use serde::ser::SerializeMap;
use serde::Serialize;

impl Serialize for FeatureExtrudePayload32Branch {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        let frame = &self.frame;
        serialize_feature_header(&mut wire, &self.id, &self.operation_label)?;
        wire.serialize_entry("body_object_index", &frame.terminal().value())?;
        wire.serialize_entry("scalar", &frame.scalar().value().get())?;
        wire.serialize_entry("raw_scalar", &NativeBytes::from(frame.scalar().raw()))?;
        serialize_located_tokens(
            &mut wire,
            (
                "atom_indices",
                "atoms_be",
                Some("atom_data_blocks"),
                Some("atom_source_offsets"),
            ),
            frame.atoms().map(|(token, binding, offset)| {
                (token.value(), token.raw(), binding.as_deref(), offset)
            }),
        )?;
        serialize_located_tokens(
            &mut wire,
            (
                "first_indices",
                "raw_first_indices",
                Some("first_data_blocks"),
                Some("first_index_source_offsets"),
            ),
            frame.first_indices().map(|(token, binding, offset)| {
                (
                    token.value(),
                    RawCompactIndex(token),
                    binding.as_deref(),
                    offset,
                )
            }),
        )?;
        serialize_located_tokens(
            &mut wire,
            (
                "second_indices",
                "raw_second_indices",
                Some("second_data_blocks"),
                Some("second_index_source_offsets"),
            ),
            frame.second_indices().map(|(token, binding, offset)| {
                (
                    token.value(),
                    RawCompactIndex(token),
                    binding.as_deref(),
                    offset,
                )
            }),
        )?;
        serialize_token_pair(
            &mut wire,
            "terminal_object_index",
            "raw_terminal_object_index",
            frame.terminal().value(),
            frame.terminal().raw(),
        )?;
        wire.serialize_entry("terminal_source_offset", &frame.terminal_offset())?;
        wire.serialize_entry("source_offset", &frame.origin())?;
        wire.end()
    }
}
