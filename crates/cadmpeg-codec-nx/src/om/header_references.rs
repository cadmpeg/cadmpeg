// SPDX-License-Identifier: Apache-2.0
//! Four nullable feature references in operation-header order.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::native::bytes::NativeBytes;

use super::reference_index::FeatureReferenceToken;

/// Position in the four-reference operation header.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
    cadmpeg_derive::WireCode,
)]
#[serde(try_from = "u8", into = "u8")]
#[repr(u8)]
#[wire(repr = u8, method = number, error = "input_slot/input_slots: expected 0..=3")]
pub(crate) enum HeaderSlot {
    Zero = 0,
    One = 1,
    Two = 2,
    Three = 3,
}

impl HeaderSlot {
    pub(crate) const ALL: [Self; 4] = [Self::Zero, Self::One, Self::Two, Self::Three];
    pub(crate) fn index(self) -> usize {
        usize::from(self.number())
    }
}

impl std::fmt::Display for HeaderSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.number(), f)
    }
}

// Five marker bytes, eight scalar bytes, and two ff bytes precede the slots.
const FIXED_HEADER_LEN: u8 = 5 + 8 + 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(try_from = "HeaderReferencesWire")]
pub(crate) struct HeaderReferences(pub(crate) [Option<FeatureReferenceToken>; 4]);

impl HeaderReferences {
    pub(super) fn read(bytes: &[u8]) -> Option<Self> {
        let mut at = 0_usize;
        let tokens = super::read_fixed_array(bytes, &mut at, |bytes, offset| {
            if *bytes.get(offset)? == 0xff {
                Some((None, 1))
            } else {
                let value = FeatureReferenceToken::read(bytes.get(offset..)?)?;
                Some((Some(value), value.raw().len()))
            }
        })?;
        Some(Self(tokens))
    }

    pub(crate) fn values(self) -> [Option<u32>; 4] {
        self.0.map(|token| token.map(FeatureReferenceToken::value))
    }

    pub(crate) fn from_wire(values: [Option<u32>; 4], raw: [&[u8]; 4]) -> Result<Self, String> {
        let mut tokens = [None; 4];
        for (slot, (value, raw)) in values.into_iter().zip(raw).enumerate() {
            tokens[slot] = match value {
                None if raw == [0xff] => None,
                None => return Err(format!("raw_object_indices[{slot}]: null requires ff")),
                Some(value) => Some(FeatureReferenceToken::from_wire(value, raw).map_err(
                    |error| format!("object_indices/raw_object_indices[{slot}]: {error}"),
                )?),
            };
        }
        Ok(Self(tokens))
    }
}

#[derive(serde::Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
struct HeaderReferencesWire {
    object_indices: [Option<u32>; 4],
    raw_object_indices: [NativeBytes<Vec<u8>>; 4],
}

#[derive(serde::Serialize)]
struct HeaderReferencesRef<'a> {
    object_indices: [Option<u32>; 4],
    raw_object_indices: [NativeBytes<&'a [u8]>; 4],
}

impl serde::Serialize for HeaderReferences {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        HeaderReferencesRef {
            object_indices: self.values(),
            raw_object_indices: (self.0.each_ref().map(|token| {
                token
                    .as_ref()
                    .map_or(&[0xff][..], FeatureReferenceToken::raw)
            }))
            .map(Into::into),
        }
        .serialize(serializer)
    }
}

impl TryFrom<HeaderReferencesWire> for HeaderReferences {
    type Error = String;

    fn try_from(wire: HeaderReferencesWire) -> Result<Self, Self::Error> {
        Self::from_wire(
            wire.object_indices,
            wire.raw_object_indices.each_ref().map(|raw| raw.as_slice()),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OperationHeader<O = usize> {
    offset: O,
    objects: HeaderReferences,
    byte_len: u8,
    end_offset: O,
    object_offsets: [O; 4],
}

macro_rules! checked_header {
    ($offset:ty) => {
        impl OperationHeader<$offset> {
            pub(crate) fn new(offset: $offset, objects: HeaderReferences) -> Option<Self> {
                let start = offset.checked_add(<$offset>::from(FIXED_HEADER_LEN))?;
                let width = |token: &Option<FeatureReferenceToken>| {
                    token
                        .as_ref()
                        .map_or(1, |token| usize::from(token.byte_len()))
                };
                let object_offsets: [$offset; 4] = super::compact::positioned_compact_stream(
                    &objects.0,
                    start,
                    width,
                    |_, current| current,
                )
                .collect::<Vec<_>>()
                .try_into()
                .ok()?;
                let objects_len =
                    u8::try_from(super::compact::byte_len_sum(objects.0.iter(), width)).ok()?;
                let end_offset = start.checked_add(<$offset>::from(objects_len))?;
                let byte_len = FIXED_HEADER_LEN.checked_add(objects_len)?;
                Some(Self {
                    offset,
                    objects,
                    byte_len,
                    end_offset,
                    object_offsets,
                })
            }
        }
    };
}
checked_header!(usize);
checked_header!(u64);

impl<O: Copy> OperationHeader<O> {
    pub(crate) fn offset(self) -> O {
        self.offset
    }
    pub(crate) fn objects(self) -> HeaderReferences {
        self.objects
    }
    pub(crate) fn byte_len(self) -> u8 {
        self.byte_len
    }
    pub(crate) fn end_offset(self) -> O {
        self.end_offset
    }
    pub(crate) fn object_offsets(self) -> [O; 4] {
        self.object_offsets
    }
}

#[cfg(test)]
mod tests {
    use super::HeaderSlot;
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn header_slots_keep_numeric_wire_order_and_id_padding() {
        for (number, slot) in (0u8..4).zip(HeaderSlot::ALL) {
            assert_eq!(slot.number(), number);
            assert_eq!(slot.index(), usize::from(number));
            assert_eq!(HeaderSlot::try_from(number), Ok(slot));
            assert_eq!(format!("{slot:010}"), format!("{number:010}"));
            let wire = number.to_string();
            assert_eq!(json::to_string(&slot).unwrap(), wire);
            assert_eq!(serde_json::from_str::<HeaderSlot>(&wire).unwrap(), slot);
        }
        for number in 4u8..=255 {
            let error = serde_json::from_str::<HeaderSlot>(&number.to_string()).unwrap_err();
            assert!(error.to_string().contains("input_slot"));
        }
    }
}
