// SPDX-License-Identifier: Apache-2.0
//! Complete state-journal rows with derived extents.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::native::bytes::NativeBytes;

use super::state_index::{NumberToken, ShortToken};
use super::state_tagged_value::StateTaggedValue;
use cadmpeg_core::decode::View;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct JournalRow<O = u64> {
    offset: O,
    end_offset: O,
    timestamp: u32,
    value: StateTaggedValue,
    schema: NumberToken,
    save: ShortToken,
    closing_number: ShortToken,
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
    pub(crate) fn schema(self) -> NumberToken {
        self.schema
    }
    /// The number of the save.
    pub(crate) fn save(self) -> u32 {
        self.save.number().into()
    }
    pub(super) fn byte_len(self) -> usize {
        [
            5_usize,
            self.value.raw().len(),
            self.schema.raw().len(),
            self.save.raw().len(),
            self.closing_number.raw().len(),
        ]
        .into_iter()
        .sum()
    }
}

impl JournalRow<usize> {
    pub(super) fn read(bytes: &[u8], at: usize, end: usize, base: usize) -> Option<Self> {
        let entry = bytes.get(at..end)?;
        if entry.first() != Some(&0xe0) {
            return None;
        }
        let mut cursor: usize = 1;
        let timestamp = View::u32_be_at(entry, cursor)?;
        cursor = cursor.checked_add(4)?;
        let value = StateTaggedValue::read_at(entry, cursor)?;
        cursor = cursor.checked_add(value.raw().len())?;
        let schema = NumberToken::read_at(entry, cursor)?;
        cursor = cursor.checked_add(schema.raw().len())?;
        let save = ShortToken::read_at(entry, cursor)?;
        cursor = cursor.checked_add(save.raw().len())?;
        let closing_number = ShortToken::read_at(entry, cursor)?;
        cursor = cursor.checked_add(closing_number.raw().len())?;
        let offset = base.checked_add(at)?;
        Some(Self {
            offset,
            end_offset: offset.checked_add(cursor)?,
            timestamp,
            value,
            schema,
            save,
            closing_number,
        })
    }

    pub(super) fn into_absolute(self, base: u64) -> Option<JournalRow> {
        JournalRow::new(
            super::checked_relocate(base, self.offset)?,
            self.timestamp,
            self.value,
            self.schema,
            self.save,
            self.closing_number,
        )
        .ok()
    }
}

impl JournalRow {
    pub(crate) fn new(
        offset: u64,
        timestamp: u32,
        value: StateTaggedValue,
        schema: NumberToken,
        save: ShortToken,
        closing_number: ShortToken,
    ) -> Result<Self, &'static str> {
        let mut row = Self {
            offset,
            end_offset: offset,
            timestamp,
            value,
            schema,
            save,
            closing_number,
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
    state_ordinal: u16,
    raw_state_ordinal: NativeBytes<Vec<u8>>,
    closing_number: u16,
    raw_closing_number: NativeBytes<Vec<u8>>,
    source_offset: u64,
    end_offset: u64,
}

impl Serialize for JournalRow {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        Wire {
            timestamp: self.timestamp(),
            value: self.value(),
            schema_id: self.schema().number(),
            raw_schema_id: (self.schema().raw().to_vec()).into(),
            state_ordinal: self.save.number(),
            raw_state_ordinal: (self.save.raw().to_vec()).into(),
            closing_number: self.closing_number.number(),
            raw_closing_number: (self.closing_number.raw().to_vec()).into(),
            source_offset: self.offset(),
            end_offset: self.end_offset(),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for JournalRow {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        cadmpeg_core::absent_key::deserialize_admitted(deserializer, |wire: Wire| {
            let schema = NumberToken::from_wire(wire.schema_id, &wire.raw_schema_id)
                .map_err(|error| format!("schema_id/raw_schema_id: {error}"))?;
            let save = ShortToken::from_wire(wire.state_ordinal, &wire.raw_state_ordinal)
                .map_err(|error| format!("state_ordinal/raw_state_ordinal: {error}"))?;
            let closing_number =
                ShortToken::from_wire(wire.closing_number, &wire.raw_closing_number)
                    .map_err(|error| format!("closing_number/raw_closing_number: {error}"))?;
            let row = Self::new(
                wire.source_offset,
                wire.timestamp,
                wire.value,
                schema,
                save,
                closing_number,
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
    fn the_last_object_id_is_the_number_that_the_audit_trail_reads() {
        let entry = [0xe0, 0, 0, 0, 1, 0xa0, 0, 0, 0x04, 0x02, 0x13];
        let row = JournalRow::read(&entry, 0, entry.len(), 0).unwrap();
        assert_eq!(row.schema().number(), 3);
    }

    #[test]
    fn journal_row_wire_preserves_tokens_and_derives_end() {
        let json = r#"{"timestamp":0,"value_marker":255,"value":0,"raw_value":"ff00000000","schema_id":0,"raw_schema_id":"900000","state_ordinal":0,"raw_state_ordinal":"8000","closing_number":18,"raw_closing_number":"13","source_offset":100,"end_offset":116}"#;
        assert_canonical_wire::<JournalRow>(json);
        assert_extent_bounds::<JournalRow>(
            json,
            ("end_offset", 115),
            &[("source_offset", u64::MAX - 16), ("end_offset", u64::MAX)],
            &[("source_offset", u64::MAX - 15), ("end_offset", u64::MAX)],
        );
    }
}
