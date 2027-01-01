// SPDX-License-Identifier: Apache-2.0
//! Complete operation-state tagged integer tokens.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::native::bytes::NativeBytes;

use serde::ser::SerializeStruct;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokenBytes {
    Short([u8; 3]),
    Medium([u8; 4]),
    Wide([u8; 5]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StateTaggedValue(TokenBytes);

impl StateTaggedValue {
    pub(crate) fn read_at(bytes: &[u8], at: usize) -> Option<Self> {
        let token = match bytes.get(at..)? {
            [marker @ 0xa0..=0xbf, a, b, ..] => TokenBytes::Short([*marker, *a, *b]),
            [marker @ 0xc0..=0xdf, a, b, c, ..] => TokenBytes::Medium([*marker, *a, *b, *c]),
            [marker @ (0xe0 | 0xff), a, b, c, d, ..] => TokenBytes::Wide([*marker, *a, *b, *c, *d]),
            _ => return None,
        };
        Some(Self(token))
    }

    pub(super) fn raw(&self) -> &[u8] {
        match &self.0 {
            TokenBytes::Short(bytes) => bytes,
            TokenBytes::Medium(bytes) => bytes,
            TokenBytes::Wide(bytes) => bytes,
        }
    }

    pub(crate) fn marker(self) -> u8 {
        match self.0 {
            TokenBytes::Short([marker, ..])
            | TokenBytes::Medium([marker, ..])
            | TokenBytes::Wide([marker, ..]) => marker,
        }
    }

    /// The number that the token states (`siemens_nx.md` §3.4), as the 32-bit
    /// word of its two's complement.
    pub(crate) fn value(self) -> u32 {
        match self.0 {
            TokenBytes::Short([marker, a, b]) => {
                // `b0..bf` state the numbers from -2^20.
                let high = if marker < 0xb0 {
                    u32::from(marker & 0x0f)
                } else {
                    u32::from(marker) | 0xfff0
                };
                (high << 16) | (u32::from(a) << 8) | u32::from(b)
            }
            TokenBytes::Medium([marker, a, b, c]) => {
                // `d0..df` state the numbers from -2^28.
                let high = if marker < 0xd0 {
                    marker & 0x0f
                } else {
                    marker | 0xf0
                };
                (u32::from(high) << 24) | (u32::from(a) << 16) | (u32::from(b) << 8) | u32::from(c)
            }
            TokenBytes::Wide([_, a, b, c, d]) => {
                (u32::from(a) << 24) | (u32::from(b) << 16) | (u32::from(c) << 8) | u32::from(d)
            }
        }
    }
}

impl Serialize for StateTaggedValue {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct("StateTaggedValue", 3)?;
        state.serialize_field("value_marker", &self.marker())?;
        state.serialize_field("value", &self.value())?;
        state.serialize_field("raw_value", &NativeBytes::from(self.raw()))?;
        state.end()
    }
}

impl<'de> Deserialize<'de> for StateTaggedValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Wire {
            value_marker: u8,
            value: u32,
            raw_value: NativeBytes<Vec<u8>>,
        }
        cadmpeg_core::absent_key::deserialize_admitted(
            deserializer,
            |wire: Wire| -> Result<Self, String> {
                let value = super::check_wire(
                    Self::read_at(&wire.raw_value, 0)
                        .filter(|v| v.raw().len() == wire.raw_value.len()),
                    |v| v.marker() == wire.value_marker,
                    "raw_value: invalid tagged integer token",
                    "value_marker: disagrees with raw_value",
                )?;
                if value.value() != wire.value {
                    return Err("value: disagrees with raw_value".into());
                }
                Ok(value)
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::StateTaggedValue;
    use crate::test_support::test_wire::assert_canonical_wire;

    #[test]
    fn tagged_wire_preserves_width_marker_and_value() {
        for json in [
            r#"{"value_marker":175,"value":1048575,"raw_value":"afffff"}"#,
            r#"{"value_marker":176,"value":4293918721,"raw_value":"b00001"}"#,
            r#"{"value_marker":191,"value":4294967295,"raw_value":"bfffff"}"#,
            r#"{"value_marker":223,"value":4294967295,"raw_value":"dfffffff"}"#,
            r#"{"value_marker":224,"value":4294967295,"raw_value":"e0ffffffff"}"#,
            r#"{"value_marker":255,"value":4294967295,"raw_value":"ffffffffff"}"#,
        ] {
            assert_canonical_wire::<StateTaggedValue>(json);
        }
    }

    #[test]
    fn tagged_wire_rejects_incomplete_tokens_and_inconsistent_projections() {
        for (json, field) in [
            (
                r#"{"value_marker":160,"value":0,"raw_value":""}"#,
                "raw_value",
            ),
            (
                r#"{"value_marker":160,"value":0,"raw_value":"a000"}"#,
                "raw_value",
            ),
            (
                r#"{"value_marker":160,"value":0,"raw_value":"a0000000"}"#,
                "raw_value",
            ),
            (
                r#"{"value_marker":176,"value":1048577,"raw_value":"b00001"}"#,
                "value",
            ),
            (
                r#"{"value_marker":225,"value":0,"raw_value":"e100000000"}"#,
                "raw_value",
            ),
            (
                r#"{"value_marker":255,"value":0,"raw_value":"e000000000"}"#,
                "value_marker",
            ),
            (
                r#"{"value_marker":160,"value":1,"raw_value":"a00000"}"#,
                "value",
            ),
        ] {
            assert!(serde_json::from_str::<StateTaggedValue>(json)
                .unwrap_err()
                .to_string()
                .contains(field));
        }
    }
}
