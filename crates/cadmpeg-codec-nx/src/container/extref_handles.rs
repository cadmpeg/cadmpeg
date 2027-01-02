// SPDX-License-Identifier: Apache-2.0
//! Ordered EXTREFSTREAM handle tokens and their derived prefix fields.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use serde::{Deserialize, Serialize};

use super::extref_entries::count_token_len;
use crate::layout::extrefstream_handle_set_record;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "HandlesWire")]
pub(crate) struct ExtrefHandles(Vec<u32>);

#[derive(Serialize)]
struct HandlesRef<'a> {
    handles: &'a [u32],
    closing_duplicate: bool,
    prefix_byte_len: u64,
}

impl Serialize for ExtrefHandles {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        HandlesRef {
            handles: self.values(),
            closing_duplicate: self.closing_duplicate(),
            prefix_byte_len: u64::try_from(self.prefix_byte_len())
                .map_err(serde::ser::Error::custom)?,
        }
        .serialize(serializer)
    }
}

impl ExtrefHandles {
    pub(crate) fn new(tokens: Vec<u32>) -> Result<Self, &'static str> {
        if count_token_len(tokens.len()).is_none() {
            return Err("handles: encoded token count must be at most 4095");
        }
        if !tokens.windows(2).all(|pair| pair[0] <= pair[1]) {
            return Err("handles: must be non-decreasing");
        }
        Ok(Self(tokens))
    }

    pub(crate) fn serialized(&self) -> &[u32] {
        &self.0
    }

    pub(super) fn closing_duplicate(&self) -> bool {
        matches!(self.0.as_slice(), [.., a, b] if a == b)
    }

    pub(super) fn values(&self) -> &[u32] {
        if self.closing_duplicate() {
            self.0.split_last().map_or(&self.0, |(_, head)| head)
        } else {
            &self.0
        }
    }

    pub(crate) fn prefix_byte_len(&self) -> usize {
        // The second byte of a longer count stands before the handles and behind them.
        // ExtrefHandles::new bounds the token count to 4095, so the byte sum always fits.
        let longer: usize = match count_token_len(self.0.len()) {
            Some(2) => 2,
            _ => 0,
        };
        self.0
            .len()
            .checked_mul(5_usize)
            .and_then(|bytes| bytes.checked_add(extrefstream_handle_set_record::LEN))
            .and_then(|bytes| bytes.checked_add(1_usize))
            .and_then(|bytes| bytes.checked_add(longer))
            .unwrap_or(extrefstream_handle_set_record::LEN)
    }
}

#[derive(Deserialize)]
#[cfg_attr(test, derive(Serialize))]
struct HandlesWire {
    handles: Vec<u32>,
    closing_duplicate: bool,
    prefix_byte_len: u64,
}

#[cfg(test)]
impl From<ExtrefHandles> for HandlesWire {
    fn from(value: ExtrefHandles) -> Self {
        Self {
            handles: value.values().to_vec(),
            closing_duplicate: value.closing_duplicate(),
            prefix_byte_len: cadmpeg_core::decode::u64_from_index(value.prefix_byte_len()),
        }
    }
}

impl TryFrom<HandlesWire> for ExtrefHandles {
    type Error = &'static str;

    fn try_from(mut wire: HandlesWire) -> Result<Self, Self::Error> {
        if wire.closing_duplicate {
            let last = *wire
                .handles
                .last()
                .ok_or("closing_duplicate: requires a handle")?;
            wire.handles.push(last);
        }
        let value = Self::new(wire.handles)?;
        if value.closing_duplicate() != wire.closing_duplicate {
            return Err("closing_duplicate: must match the final encoded handle pair");
        }
        if cadmpeg_core::decode::u64_from_index(value.prefix_byte_len()) != wire.prefix_byte_len {
            return Err("prefix_byte_len: must match the encoded handle count");
        }
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::ExtrefHandles;
    use crate::test_support::test_wire::assert_borrowed_matches_owned;
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn wire_preserves_handle_occurrences_and_derived_fields() {
        for (tokens, handles, closing, length) in [
            (vec![], vec![], false, 26),
            (vec![7], vec![7], false, 31),
            (vec![7, 7], vec![7], true, 36),
            (vec![7, 7, 7], vec![7, 7], true, 41),
            (vec![7, 7, 9], vec![7, 7, 9], false, 41),
            (vec![7; 126], vec![7; 125], true, 656),
            (vec![7; 127], vec![7; 126], true, 663),
            (vec![7; 4095], vec![7; 4094], true, 20503),
        ] {
            let value = ExtrefHandles::new(tokens.clone()).unwrap();
            assert_eq!(value.serialized(), tokens);
            let wire = cadmpeg_core::json!({
                "handles": handles, "closing_duplicate": closing, "prefix_byte_len": length,
            });
            assert_eq!(json::to_value(&value).unwrap(), wire);
            assert_borrowed_matches_owned::<_, super::HandlesWire>(&value);
            assert_eq!(json::from_value::<ExtrefHandles>(wire).unwrap(), value);
        }
    }

    #[test]
    fn construction_rejects_inconsistent_prefixes() {
        for tokens in [vec![7; 4096], vec![9, 7]] {
            assert!(ExtrefHandles::new(tokens).is_err());
        }
        for (handles, closing, length, field) in [
            (vec![], true, 26, "closing_duplicate"),
            (vec![7, 7], false, 36, "closing_duplicate"),
            (vec![7], false, 36, "prefix_byte_len"),
            (vec![9, 7], false, 36, "handles"),
        ] {
            let error = json::from_value::<ExtrefHandles>(cadmpeg_core::json!({
                "handles": handles, "closing_duplicate": closing, "prefix_byte_len": length,
            }))
            .unwrap_err();
            assert!(error.to_string().contains(field));
        }
    }
}
