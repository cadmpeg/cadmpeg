// SPDX-License-Identifier: Apache-2.0
//! Borrowed serialization of the structured EXTRUDE branch.

use cadmpeg_ir::native::bytes::NativeBytes;

use super::super::borrowed_wires::serialize_feature_header;
use super::FeatureExtrudePayload32Branch;
use crate::om::compact::RawCompactIndex;
use cadmpeg_core::iter_wire::IterWire;
use serde::ser::SerializeMap;
use serde::Serialize;

struct RawFeatureToken(crate::om::reference_index::FeatureReferenceToken);

impl Serialize for RawFeatureToken {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        cadmpeg_ir::native::bytes::NativeBytes::from(self.0.raw()).serialize(serializer)
    }
}

impl Serialize for FeatureExtrudePayload32Branch {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        let frame = &self.frame;
        serialize_feature_header(&mut wire, &self.id, &self.operation_label)?;
        wire.serialize_entry("body_object_index", &frame.terminal().value())?;
        wire.serialize_entry("scalar", &frame.scalar().value().get())?;
        wire.serialize_entry("raw_scalar", &NativeBytes::from(frame.scalar().raw()))?;
        wire.serialize_entry(
            "atoms_be",
            &IterWire(frame.atoms().map(|(token, _, _)| token.raw())),
        )?;
        wire.serialize_entry(
            "atom_source_offsets",
            &IterWire(frame.atoms().map(|(_, _, offset)| offset)),
        )?;
        wire.serialize_entry(
            "atom_indices",
            &IterWire(frame.atoms().map(|(token, _, _)| token.value())),
        )?;
        wire.serialize_entry(
            "atom_data_blocks",
            &IterWire(frame.atoms().map(|(_, binding, _)| binding.as_deref())),
        )?;
        wire.serialize_entry(
            "first_indices",
            &IterWire(frame.first_indices().map(|(token, _, _)| token.value())),
        )?;
        wire.serialize_entry(
            "raw_first_indices",
            &IterWire(
                frame
                    .first_indices()
                    .map(|(token, _, _)| RawCompactIndex(token)),
            ),
        )?;
        wire.serialize_entry(
            "first_index_source_offsets",
            &IterWire(frame.first_indices().map(|(_, _, offset)| offset)),
        )?;
        wire.serialize_entry(
            "first_data_blocks",
            &IterWire(
                frame
                    .first_indices()
                    .map(|(_, binding, _)| binding.as_deref()),
            ),
        )?;
        wire.serialize_entry(
            "second_indices",
            &IterWire(frame.second_indices().map(|(token, _, _)| token.value())),
        )?;
        wire.serialize_entry(
            "raw_second_indices",
            &IterWire(
                frame
                    .second_indices()
                    .map(|(token, _, _)| RawCompactIndex(token)),
            ),
        )?;
        wire.serialize_entry(
            "second_index_source_offsets",
            &IterWire(frame.second_indices().map(|(_, _, offset)| offset)),
        )?;
        wire.serialize_entry(
            "second_data_blocks",
            &IterWire(
                frame
                    .second_indices()
                    .map(|(_, binding, _)| binding.as_deref()),
            ),
        )?;
        wire.serialize_entry("terminal_object_index", &frame.terminal().value())?;
        wire.serialize_entry(
            "raw_terminal_object_index",
            &RawFeatureToken(frame.terminal()),
        )?;
        wire.serialize_entry("terminal_source_offset", &frame.terminal_offset())?;
        wire.serialize_entry("source_offset", &frame.origin())?;
        wire.end()
    }
}
