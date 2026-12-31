// SPDX-License-Identifier: Apache-2.0
//! Native operation-state index projections at the JSON boundary.

use cadmpeg_ir::native::bytes::NativeBytes;

use super::{OmAuditTrailRow, OmOperationStateCounter};
use crate::om::roll_forward::OperationStateGroupRow;
use crate::om::state_index::{NumberToken, ShortToken, StateIndexToken};
use crate::om::state_slots::StateSlots;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub(super) struct OmAuditTrailRowWire<S = String, B = NativeBytes<Vec<u8>>> {
    id: S,
    section_link: S,
    ordinal: u16,
    raw_ordinal: B,
    last_object_id: u32,
    raw_last_object_id: B,
    closing_number: u16,
    raw_closing_number: B,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_frame_selector"
    )]
    frame_selector: Option<u8>,
    timestamp: u32,
    #[serde(flatten)]
    value: crate::om::state_tagged_value::StateTaggedValue,
    raw: B,
    source_entry: S,
    source_offset: u64,
    end_offset: u64,
}

impl Serialize for OmAuditTrailRow {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let record = self.record();
        let (raw, len) = record.raw_array();
        OmAuditTrailRowWire {
            id: self.id.as_str(),
            section_link: self.section_link.as_str(),
            ordinal: record.save.number(),
            raw_ordinal: NativeBytes::<&[u8]>::from(record.save.raw()),
            last_object_id: record.last_object_id.number(),
            raw_last_object_id: NativeBytes::<&[u8]>::from(record.last_object_id.raw()),
            closing_number: record.closing_number.number(),
            raw_closing_number: NativeBytes::<&[u8]>::from(record.closing_number.raw()),
            frame_selector: record.frame_selector,
            timestamp: record.timestamp,
            value: record.value,
            raw: NativeBytes::<&[u8]>::from(&raw[..len]),
            source_entry: self.source_entry.as_str(),
            source_offset: self.source_offset,
            end_offset: self.end_offset(),
        }
        .serialize(serializer)
    }
}

#[cfg(test)]
impl From<OmAuditTrailRow> for OmAuditTrailRowWire {
    fn from(value: OmAuditTrailRow) -> Self {
        let record = value.record();
        let end_offset = value.end_offset();
        Self {
            id: value.id,
            section_link: value.section_link,
            ordinal: record.save.number(),
            raw_ordinal: (record.save.raw().to_vec()).into(),
            last_object_id: record.last_object_id.number(),
            raw_last_object_id: (record.last_object_id.raw().to_vec()).into(),
            closing_number: record.closing_number.number(),
            raw_closing_number: (record.closing_number.raw().to_vec()).into(),
            frame_selector: record.frame_selector,
            timestamp: record.timestamp,
            value: record.value,
            raw: (record.raw()).into(),
            source_entry: value.source_entry,
            source_offset: value.source_offset,
            end_offset,
        }
    }
}

impl TryFrom<OmAuditTrailRowWire> for OmAuditTrailRow {
    type Error = String;
    fn try_from(wire: OmAuditTrailRowWire) -> Result<Self, Self::Error> {
        let record = crate::om::audit::AuditRecord {
            frame_selector: wire.frame_selector,
            timestamp: wire.timestamp,
            value: wire.value,
            last_object_id: NumberToken::from_wire(wire.last_object_id, &wire.raw_last_object_id)
                .map_err(|error| {
                format!("last_object_id/raw_last_object_id: {error}")
            })?,
            save: ShortToken::from_wire(wire.ordinal, &wire.raw_ordinal)
                .map_err(|error| format!("ordinal/raw_ordinal: {error}"))?,
            closing_number: ShortToken::from_wire(wire.closing_number, &wire.raw_closing_number)
                .map_err(|error| format!("closing_number/raw_closing_number: {error}"))?,
        };
        if wire.raw != record.raw() {
            return Err("raw: disagrees with the audit fields".to_string());
        }
        let value = Self::new(
            wire.id,
            wire.section_link,
            record,
            wire.source_entry,
            wire.source_offset,
        )
        .ok_or("source_offset: audit extent exceeds u64")?;
        if wire.end_offset != value.end_offset() {
            return Err("end_offset: disagrees with the audit frame extent".to_string());
        }
        Ok(value)
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct OmOperationStateCounterWire {
    id: String,
    section_link: String,
    ordinal: u32,
    row_kind: crate::om::discriminators::OperationStateCounterKind,
    object_index: u32,
    raw_object_index: NativeBytes<Vec<u8>>,
    introduced_state: u16,
    modified_state: u16,
    object_index_source_offset: u64,
    source_entry: String,
    source_offset: u64,
}

#[derive(Serialize)]
struct OmOperationStateCounterRef<'a> {
    id: &'a str,
    section_link: &'a str,
    ordinal: u32,
    row_kind: crate::om::discriminators::OperationStateCounterKind,
    object_index: u32,
    raw_object_index: NativeBytes<&'a [u8]>,
    introduced_state: u16,
    modified_state: u16,
    object_index_source_offset: u64,
    source_entry: &'a str,
    source_offset: u64,
}

impl Serialize for OmOperationStateCounter {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let object = self.frame.object();
        OmOperationStateCounterRef {
            id: &self.id,
            section_link: &self.section_link,
            ordinal: self.ordinal,
            row_kind: self.frame.kind(),
            object_index: object.value(),
            raw_object_index: (object.raw()).into(),
            introduced_state: self.frame.introduced(),
            modified_state: self.frame.modified(),
            object_index_source_offset: self.frame.object_offset(),
            source_entry: &self.source_entry,
            source_offset: self.frame.offset(),
        }
        .serialize(serializer)
    }
}

#[cfg(test)]
impl From<OmOperationStateCounter> for OmOperationStateCounterWire {
    fn from(value: OmOperationStateCounter) -> Self {
        Self {
            id: value.id,
            section_link: value.section_link,
            ordinal: value.ordinal,
            row_kind: value.frame.kind(),
            object_index: value.frame.object().value(),
            raw_object_index: (value.frame.object().raw().to_vec()).into(),
            introduced_state: value.frame.introduced(),
            modified_state: value.frame.modified(),
            object_index_source_offset: value.frame.object_offset(),
            source_entry: value.source_entry,
            source_offset: value.frame.offset(),
        }
    }
}

impl TryFrom<OmOperationStateCounterWire> for OmOperationStateCounter {
    type Error = String;
    fn try_from(wire: OmOperationStateCounterWire) -> Result<Self, Self::Error> {
        let object = StateIndexToken::from_wire(wire.object_index, &wire.raw_object_index)
            .map_err(|error| format!("object_index/raw_object_index: {error}"))?;
        let frame = crate::om::state_counter::StateCounter::new(
            wire.source_offset,
            wire.row_kind,
            object,
            wire.introduced_state,
            wire.modified_state,
        )?;
        if wire.object_index_source_offset != frame.object_offset() {
            return Err("object_index_source_offset: expected source_offset + 2".into());
        }
        Ok(Self {
            id: wire.id,
            section_link: wire.section_link,
            ordinal: wire.ordinal,
            frame,
            source_entry: wire.source_entry,
        })
    }
}

#[derive(Deserialize)]
struct OmOperationStateSlotWire {
    ordinal: u32,
    object_index: Option<u32>,
    raw_object_index: NativeBytes<Vec<u8>>,
}

impl OmOperationStateSlotWire {
    fn into_slot(self, ordinal: u32) -> Result<Option<StateIndexToken>, String> {
        if self.ordinal != ordinal {
            return Err("slots.ordinal: disagrees with slot position".to_string());
        }
        match (self.object_index, self.raw_object_index.as_slice()) {
            (None, [0xff]) => Ok(None),
            (Some(value), raw) => StateIndexToken::from_wire(value, raw)
                .map(Some)
                .map_err(|error| format!("object_index/raw_object_index: {error}")),
            _ => Err("object_index/raw_object_index: null requires the ff token".to_string()),
        }
    }
}

#[derive(Serialize)]
struct OmOperationStateSlotRef<'a> {
    ordinal: u32,
    object_index: Option<u32>,
    raw_object_index: NativeBytes<&'a [u8]>,
}

impl<'a> OmOperationStateSlotRef<'a> {
    fn from_slot(ordinal: u32, value: Option<&'a StateIndexToken>) -> Self {
        Self {
            ordinal,
            object_index: value.copied().map(StateIndexToken::value),
            raw_object_index: (value.map_or(&[0xff_u8][..], StateIndexToken::raw)).into(),
        }
    }
}

impl Serialize for StateSlots<Option<StateIndexToken>> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(
            self.iter()
                .map(|(ordinal, slot)| OmOperationStateSlotRef::from_slot(ordinal, slot.as_ref())),
        )
    }
}

impl<'de> Deserialize<'de> for StateSlots<Option<StateIndexToken>> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        cadmpeg_core::absent_key::deserialize_admitted(
            deserializer,
            |wire: Vec<OmOperationStateSlotWire>| {
                StateSlots::new(wire)
                    .map_err(ToString::to_string)?
                    .try_map_slots(|ordinal, slot| slot.into_slot(ordinal))
            },
        )
    }
}

#[derive(Serialize, Deserialize)]
pub(super) enum OmRollForwardStateRowWire {
    List {
        ordinal: u32,
        object_index: u32,
        raw_object_index: NativeBytes<Vec<u8>>,
        position: u32,
        raw_position: NativeBytes<Vec<u8>>,
        source_offset: u64,
    },
    Pair {
        ordinal: u32,
        tag: crate::om::discriminators::OperationStatePairTag,
        first: u32,
        raw_first: NativeBytes<Vec<u8>>,
        second: u32,
        raw_second: NativeBytes<Vec<u8>>,
        source_offset: u64,
    },
}

impl OmRollForwardStateRowWire {
    #[cfg(test)]
    pub(super) fn from_row(ordinal: u8, source_offset: u64, value: OperationStateGroupRow) -> Self {
        let ordinal = u32::from(ordinal);
        match value {
            OperationStateGroupRow::List {
                object_index,
                position,
            } => Self::List {
                ordinal,
                object_index: object_index.value(),
                raw_object_index: object_index.raw().to_vec().into(),
                position: position.value(),
                raw_position: position.raw().to_vec().into(),
                source_offset,
            },
            OperationStateGroupRow::Pair { tag, first, second } => Self::Pair {
                ordinal,
                tag,
                first: first.value(),
                raw_first: first.raw().to_vec().into(),
                second: second.value(),
                raw_second: second.raw().to_vec().into(),
                source_offset,
            },
        }
    }

    pub(super) fn into_row(
        self,
        expected_ordinal: u8,
        expected_offset: u64,
    ) -> Result<OperationStateGroupRow, String> {
        let source_offset = match &self {
            Self::List { source_offset, .. } | Self::Pair { source_offset, .. } => *source_offset,
        };
        if source_offset != expected_offset {
            return Err("rows.source_offset: disagrees with row position".to_string());
        }
        let ordinal = match &self {
            Self::List { ordinal, .. } | Self::Pair { ordinal, .. } => *ordinal,
        };
        if ordinal != u32::from(expected_ordinal) {
            return Err("rows.ordinal: disagrees with row position".to_string());
        }
        Ok(match self {
            OmRollForwardStateRowWire::List {
                ordinal: _,
                object_index,
                raw_object_index,
                position,
                raw_position,
                source_offset: _,
            } => OperationStateGroupRow::List {
                object_index: StateIndexToken::from_wire(object_index, &raw_object_index)
                    .map_err(|error| format!("object_index/raw_object_index: {error}"))?,
                position: StateIndexToken::from_wire(position, &raw_position)
                    .map_err(|error| format!("position/raw_position: {error}"))?,
            },
            OmRollForwardStateRowWire::Pair {
                ordinal: _,
                tag,
                first,
                raw_first,
                second,
                raw_second,
                source_offset: _,
            } => OperationStateGroupRow::Pair {
                tag,
                first: StateIndexToken::from_wire(first, &raw_first)
                    .map_err(|error| format!("first/raw_first: {error}"))?,
                second: StateIndexToken::from_wire(second, &raw_second)
                    .map_err(|error| format!("second/raw_second: {error}"))?,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::OmAuditTrailRow;
    use super::super::OmOperationStateCounter;
    use super::OmOperationStateSlotWire;
    use crate::test_support::test_wire::assert_canonical_wire;
    use crate::test_support::test_wire::assert_extent_bounds;
    use crate::test_support::test_wire::with_member;
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn audit_wire_rejects_raw_and_extent_disagreement() {
        let json = r#"{"id":"audit","section_link":"section","ordinal":1,"raw_ordinal":"02","last_object_id":3,"raw_last_object_id":"04","closing_number":18,"raw_closing_number":"13","timestamp":0,"value_marker":160,"value":0,"raw_value":"a00000","raw":"e000000000a00000040213","source_entry":"om","source_offset":0,"end_offset":11}"#;
        let wire: serde_json::Value = serde_json::from_str(json).unwrap();
        for (field, replacement) in [
            ("raw", cadmpeg_core::json!("")),
            ("end_offset", cadmpeg_core::json!(12)),
            ("source_offset", cadmpeg_core::json!(u64::MAX)),
        ] {
            assert!(
                json::from_value::<OmAuditTrailRow>(with_member(&wire, field, replacement))
                    .unwrap_err()
                    .to_string()
                    .contains(field)
            );
        }
        let mut boundary = wire;
        boundary["source_offset"] = (u64::MAX - 11).into();
        boundary["end_offset"] = u64::MAX.into();
        let row = json::from_value::<OmAuditTrailRow>(boundary).unwrap();
        assert_eq!(row.end_offset(), u64::MAX);
    }

    #[test]
    fn counter_rows_derive_index_position_and_bound_full_extent() {
        let json = r#"{"id":"counter","section_link":"section","ordinal":0,"row_kind":1,"object_index":0,"raw_object_index":"900000","introduced_state":1,"modified_state":2,"object_index_source_offset":102,"source_entry":"om","source_offset":100}"#;
        assert_canonical_wire::<OmOperationStateCounter>(json);
        assert_extent_bounds::<OmOperationStateCounter>(
            json,
            ("object_index_source_offset", 103),
            &[
                ("source_offset", u64::MAX - 8),
                ("object_index_source_offset", u64::MAX - 6),
            ],
            &[
                ("source_offset", u64::MAX - 7),
                ("object_index_source_offset", u64::MAX - 5),
            ],
        );
    }

    #[test]
    fn counter_rows_bound_two_byte_timestamp_extents() {
        let json = r#"{"id":"counter","section_link":"section","ordinal":0,"row_kind":1,"object_index":0,"raw_object_index":"900000","introduced_state":128,"modified_state":2,"object_index_source_offset":102,"source_entry":"om","source_offset":100}"#;
        assert_canonical_wire::<OmOperationStateCounter>(json);
        assert_extent_bounds::<OmOperationStateCounter>(
            json,
            ("object_index_source_offset", 103),
            &[
                ("source_offset", u64::MAX - 9),
                ("object_index_source_offset", u64::MAX - 7),
            ],
            &[
                ("source_offset", u64::MAX - 8),
                ("object_index_source_offset", u64::MAX - 6),
            ],
        );
        let mut out_of_range: serde_json::Value = serde_json::from_str(json).unwrap();
        out_of_range["introduced_state"] = cadmpeg_core::json!(0x1_0000);
        assert!(json::from_value::<OmOperationStateCounter>(out_of_range).is_err());
    }

    #[test]
    fn index_slots_reject_null_value_and_token_disagreement() {
        for json in [
            r#"{"ordinal":0,"object_index":null,"raw_object_index":""}"#,
            r#"{"ordinal":0,"object_index":null,"raw_object_index":"00"}"#,
            r#"{"ordinal":0,"object_index":0,"raw_object_index":"ff"}"#,
            r#"{"ordinal":0,"object_index":1,"raw_object_index":"00"}"#,
            r#"{"ordinal":0,"object_index":0,"raw_object_index":"9000"}"#,
            r#"{"ordinal":0,"object_index":0,"raw_object_index":"0000"}"#,
        ] {
            assert!(serde_json::from_str::<OmOperationStateSlotWire>(json)
                .unwrap()
                .into_slot(0)
                .unwrap_err()
                .clone()
                .contains("object_index/raw_object_index"));
        }
    }
}

cadmpeg_core::named_optional_field!(deserialize_frame_selector, u8, "frame_selector");
