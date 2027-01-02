// SPDX-License-Identifier: Apache-2.0
//! Borrowed compact lane wire columns.

use super::{DataBlockAbrReferenceLane, DataBlockCountedIndexLane};
use crate::om::compact::{CompactIndexAtom, RawCompactIndex};
use serde::ser::SerializeMap;
use serde::Serialize;

struct RawNullableIndex(Option<CompactIndexAtom>);

impl Serialize for RawNullableIndex {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            Some(atom) => RawCompactIndex(atom).serialize(serializer),
            None => cadmpeg_ir::native::bytes::NativeBytes::from([0xff_u8]).serialize(serializer),
        }
    }
}

impl Serialize for DataBlockCountedIndexLane {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        let anchor = self.frame.anchor();
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("data_block", &self.data_block)?;
        wire.serialize_entry("ordinal", &self.ordinal)?;
        wire.serialize_entry("declared_count", &self.frame.declared_count())?;
        crate::native::features::borrowed_wires::serialize_compact_index(
            &mut wire,
            "anchor_index",
            "raw_anchor_index",
            anchor.atom,
        )?;
        wire.serialize_entry("anchor_data_block", anchor.target)?;
        crate::native::features::borrowed_wires::serialize_located_tokens(
            &mut wire,
            (
                "member_indices",
                "raw_member_indices",
                Some("member_data_blocks"),
                None,
            ),
            self.frame.members().map(|index| {
                (
                    index.atom.value(),
                    RawCompactIndex(index.atom),
                    Some(index.target.as_str()),
                    index.offset,
                )
            }),
        )?;
        wire.serialize_entry("source_offset", &self.frame.offset())?;
        wire.serialize_entry("anchor_source_offset", &anchor.offset)?;
        crate::native::features::borrowed_wires::serialize_column(
            &mut wire,
            "member_source_offsets",
            self.frame.members(),
            |index| index.offset,
        )?;
        wire.end()
    }
}

impl Serialize for DataBlockAbrReferenceLane {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("section_ordinal", &self.section_ordinal)?;
        wire.serialize_entry("ordinal", &self.ordinal)?;
        let slots = self.frame.slots();
        crate::native::features::borrowed_wires::serialize_located_tokens(
            &mut wire,
            (
                "slot_indices",
                "raw_slot_indices",
                Some("slot_data_blocks"),
                Some("slot_source_offsets"),
            ),
            slots.iter().map(|slot| {
                (
                    slot.atom.map(|index| index.atom.value()),
                    RawNullableIndex(slot.atom.map(|index| index.atom)),
                    slot.atom.map(|index| index.target.as_str()),
                    slot.offset,
                )
            }),
        )?;
        wire.serialize_entry("source_entry", &self.source_entry)?;
        wire.serialize_entry("source_offset", &self.frame.offset())?;
        wire.end()
    }
}
