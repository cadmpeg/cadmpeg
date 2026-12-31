// SPDX-License-Identifier: Apache-2.0
//! Complete state-journal rows with derived extents.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::native::bytes::NativeBytes;

use super::state_index::{read_framed_row, StateIndexToken};
use super::state_tagged_value::StateTaggedValue;
use cadmpeg_core::decode::View;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct JournalRow<O = u64> {
    offset: O,
    end_offset: O,
    timestamp: u32,
    value: StateTaggedValue,
    schema: StateIndexToken,
    ordinal: StateIndexToken,
}

impl<O: Copy> JournalRow<O> {
    pub(crate) fn offset(self) -> O {
        self.offset
    }
    pub(super) fn timestamp(self) -> u32 {
        self.timestamp
    }
    pub(crate) fn value(self) -> StateTaggedValue {
        self.value
    }
    pub(crate) fn schema(self) -> StateIndexToken {
        self.schema
    }
    pub(crate) fn ordinal(self) -> StateIndexToken {
        self.ordinal
    }
    /// The number of the save.
    pub(crate) fn save(self) -> Option<u32> {
        self.ordinal.object_number()
    }
    pub(super) fn byte_len(self) -> usize {
        [
            6_usize,
            self.value.raw().len(),
            self.schema.raw().len(),
            self.ordinal.raw().len(),
        ]
        .into_iter()
        .sum()
    }
}

impl JournalRow<usize> {
    pub(super) fn read(bytes: &[u8], at: usize, end: usize, base: usize) -> Option<Self> {
        let slice = bytes.get(..end)?;
        let (offset, (timestamp, value, schema, ordinal, end_offset)) =
            read_framed_row(slice, at, base, 0xe0, 0x13, |tail, cursor| {
                let timestamp = View::u32_be_at(tail, *cursor)?;
                *cursor = cursor.checked_add(4)?;
                let value = StateTaggedValue::read_at(tail, *cursor)?;
                *cursor = cursor.checked_add(value.raw().len())?;
                let schema = StateIndexToken::read_at(tail, *cursor)?;
                *cursor = cursor.checked_add(schema.raw().len())?;
                let ordinal = StateIndexToken::read_at(tail, *cursor)?;
                ordinal.object_number()?;
                *cursor = cursor.checked_add(ordinal.raw().len())?;
                Some((timestamp, value, schema, ordinal, *cursor))
            })?;
        Some(Self {
            offset,
            end_offset,
            timestamp,
            value,
            schema,
            ordinal,
        })
    }

    pub(super) fn into_absolute(self, base: u64) -> Option<JournalRow> {
        JournalRow::new(
            super::checked_relocate(base, self.offset)?,
            self.timestamp,
            self.value,
            self.schema,
            self.ordinal,
        )
        .ok()
    }
}

impl JournalRow {
    pub(crate) fn new(
        offset: u64,
        timestamp: u32,
        value: StateTaggedValue,
        schema: StateIndexToken,
        ordinal: StateIndexToken,
    ) -> Result<Self, &'static str> {
        let mut row = Self {
            offset,
            end_offset: offset,
            timestamp,
            value,
            schema,
            ordinal,
        };
        row.end_offset = crate::om::checked_relocate(offset, row.byte_len())
            .ok_or("source_offset: journal row extent overflows")?;
        Ok(row)
    }

    pub(super) fn end_offset(self) -> u64 {
        self.end_offset
    }
}

#[derive(Serialize, Deserialize)]
struct Wire {
    timestamp: u32,
    #[serde(flatten)]
    value: StateTaggedValue,
    schema_id: u32,
    raw_schema_id: NativeBytes<Vec<u8>>,
    state_ordinal: u32,
    raw_state_ordinal: NativeBytes<Vec<u8>>,
    source_offset: u64,
    end_offset: u64,
}

impl Serialize for JournalRow {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        Wire {
            timestamp: self.timestamp(),
            value: self.value(),
            schema_id: self.schema().value(),
            raw_schema_id: (self.schema().raw().to_vec()).into(),
            state_ordinal: self
                .save()
                .ok_or_else(|| serde::ser::Error::custom("state_ordinal: no save number"))?,
            raw_state_ordinal: (self.ordinal().raw().to_vec()).into(),
            source_offset: self.offset(),
            end_offset: self.end_offset(),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for JournalRow {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        cadmpeg_core::absent_key::deserialize_admitted(deserializer, |wire: Wire| {
            let schema = StateIndexToken::from_wire(wire.schema_id, &wire.raw_schema_id)
                .map_err(|error| format!("schema_id/raw_schema_id: {error}"))?;
            let ordinal = StateIndexToken::from_number(wire.state_ordinal, &wire.raw_state_ordinal)
                .map_err(|error| format!("state_ordinal/raw_state_ordinal: {error}"))?;
            let row = Self::new(
                wire.source_offset,
                wire.timestamp,
                wire.value,
                schema,
                ordinal,
            )
            .map_err(ToString::to_string)?;
            if wire.end_offset != row.end_offset() {
                return Err("end_offset: disagrees with journal row extent".to_string());
            }
            Ok(row)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::JournalRow;
    use crate::test_support::test_wire::assert_canonical_wire;
    use crate::test_support::test_wire::assert_extent_bounds;

    #[test]
    fn journal_row_wire_preserves_tokens_and_derives_end() {
        let json = r#"{"timestamp":0,"value_marker":255,"value":0,"raw_value":"ff00000000","schema_id":0,"raw_schema_id":"900000","state_ordinal":0,"raw_state_ordinal":"a00000","source_offset":100,"end_offset":117}"#;
        assert_canonical_wire::<JournalRow>(json);
        assert_extent_bounds::<JournalRow>(
            json,
            ("end_offset", 116),
            &[("source_offset", u64::MAX - 17), ("end_offset", u64::MAX)],
            &[("source_offset", u64::MAX - 16), ("end_offset", u64::MAX)],
        );
    }
}
