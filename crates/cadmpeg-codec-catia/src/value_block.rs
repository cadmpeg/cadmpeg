// SPDX-License-Identifier: Apache-2.0
//! Framed CATIA `7C0B` value blocks.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::native::bytes::NativeBytes;

use cadmpeg_core::decode::View;
use serde::{Deserialize, Serialize};

use crate::layout::value_block_7c0b as value_block;
use crate::wire::source_frame::blocks;
use crate::wire::tokens::{catalog_entry, compact_atom, entity_identity};

/// One exact `7C0B` value block immediately preceding a schema catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "ValueBlockWire", into = "ValueBlockWire")]
pub(crate) struct ValueBlock {
    /// Byte offset of the `7C0B` marker.
    pub(crate) pos: usize,
    /// Value payload between the six-byte header and terminator.
    pub(crate) payload: Vec<u8>,
}

impl ValueBlock {
    fn declared_len(&self) -> usize {
        [value_block::LEN, self.payload.len()].into_iter().sum()
    }

    pub(crate) fn total_len(&self) -> usize {
        [self.declared_len(), 1_usize].into_iter().sum()
    }
}

#[derive(Serialize, Deserialize)]
struct ValueBlockWire {
    pos: usize,
    declared_len: usize,
    payload: NativeBytes<Vec<u8>>,
}

impl From<ValueBlock> for ValueBlockWire {
    fn from(block: ValueBlock) -> Self {
        Self {
            pos: block.pos,
            declared_len: block.declared_len(),
            payload: (block.payload).into(),
        }
    }
}

impl TryFrom<ValueBlockWire> for ValueBlock {
    type Error = &'static str;

    fn try_from(wire: ValueBlockWire) -> Result<Self, Self::Error> {
        let block = Self {
            pos: wire.pos,
            payload: wire.payload.into_inner(),
        };
        if wire.declared_len != block.declared_len() {
            return Err("value block length disagrees with payload");
        }
        Ok(block)
    }
}

/// One through eight inline bytes with a derived length code.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "InlineBytesWire")]
pub(crate) struct InlineBytes(NativeBytes);

impl InlineBytes {
    pub(crate) fn code(&self) -> Result<u8, &'static str> {
        let length = u8::try_from(self.0.len()).map_err(|_| "inline length exceeds byte range")?;
        0xe7_u8
            .checked_add(length)
            .ok_or("inline code exceeds byte range")
    }
}

impl TryFrom<Vec<u8>> for InlineBytes {
    type Error = &'static str;
    fn try_from(bytes: Vec<u8>) -> Result<Self, Self::Error> {
        if !(1..=8).contains(&bytes.len()) {
            return Err("bytes must contain one through eight inline bytes");
        }
        Ok(Self(bytes.into()))
    }
}

#[derive(Serialize, Deserialize)]
struct InlineBytesWire {
    code: u8,
    bytes: NativeBytes<Vec<u8>>,
}

#[derive(Serialize)]
struct InlineBytesWireRef<'a> {
    code: u8,
    bytes: NativeBytes<&'a [u8]>,
}

impl Serialize for InlineBytes {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        InlineBytesWireRef {
            code: self.code().map_err(serde::ser::Error::custom)?,
            bytes: (&self.0).into(),
        }
        .serialize(serializer)
    }
}

#[cfg(test)]
impl From<InlineBytes> for InlineBytesWire {
    fn from(value: InlineBytes) -> Self {
        Self {
            code: value.code().expect("validated inline bytes"),
            bytes: (value.0),
        }
    }
}
impl TryFrom<InlineBytesWire> for InlineBytes {
    type Error = &'static str;
    fn try_from(wire: InlineBytesWire) -> Result<Self, Self::Error> {
        let bytes = Self::try_from(wire.bytes.into_inner())?;
        if wire.code != bytes.code()? {
            return Err("code disagrees with inline bytes length");
        }
        Ok(bytes)
    }
}

/// One token in a `7C0B` value payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum ValueField {
    /// `0x32` followed by a one-based source-schema ordinal.
    SchemaSelector {
        /// Stored one-based ordinal.
        ordinal: u32,
        /// Byte offset within the value payload.
        offset: usize,
    },
    /// `87 E6` followed by the exact IEEE-754 binary64 bits.
    Binary64 {
        /// Stored little-endian binary64 bits.
        bits: u64,
        /// Byte offset within the value payload.
        offset: usize,
    },
    /// Zero-payload `87 E7` or `87 E8` marker.
    Marker {
        /// Marker code, either `E7` or `E8`.
        code: u8,
        /// Byte offset within the value payload.
        offset: usize,
    },
    /// One untagged value-program opcode in `E6..E9`.
    Opcode {
        /// Stored opcode byte.
        code: u8,
        /// Byte offset within the value payload.
        offset: usize,
    },
    /// `0x37` value-packet separator.
    Separator {
        /// Byte offset within the value payload.
        offset: usize,
    },
    /// `8E E8..EF 84` followed by one through eight inline bytes.
    Inline {
        /// Exact inline bytes and their derived length code.
        #[serde(flatten)]
        bytes: InlineBytes,
        /// Byte offset within the value payload.
        offset: usize,
    },
    /// `E5 <length:u32le> <bytes[length]>` length-framed byte string.
    ByteString {
        /// Exact stored bytes.
        bytes: NativeBytes<Vec<u8>>,
        /// Byte offset within the value payload.
        offset: usize,
    },
    /// Compact unsigned atom.
    Atom {
        /// Decoded unsigned value.
        value: u32,
        /// Stored width, one or two bytes.
        width: u8,
        /// Byte offset within the value payload.
        offset: usize,
    },
    /// `0xFE` value-program terminator.
    Terminator {
        /// Byte offset within the value payload.
        offset: usize,
    },
    /// One byte outside the assigned multi-byte token forms.
    Literal {
        /// Exact stored byte.
        value: u8,
        /// Byte offset within the value payload.
        offset: usize,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Property<'b> {
    pub(crate) key: usize,
    pub(crate) value: &'b [u8],
    pub(crate) inline: Option<&'b [u8]>,
}

pub(crate) fn groups(payload: &[u8]) -> Option<Vec<Vec<Property<'_>>>> {
    let mut groups = Vec::new();
    let mut at = 0;
    while at < payload.len() {
        let (count, mut next) = entity_identity(payload, at)?;
        let mut group = Vec::new();
        for _ in 0..count {
            let (key, start) = catalog_entry(payload, next)?;
            let inline;
            (inline, next) = property_value(payload, start, 0)?;
            let value = payload.get(start..next)?;
            group.push(Property { key, value, inline });
        }
        groups.push(group);
        at = next;
    }
    Some(groups)
}

// resource-cap: MAX_VALUE_DEPTH = 2
pub(crate) const MAX_VALUE_DEPTH: usize = 16;

pub(crate) trait DisplayValueCursor<'a> {
    fn bytes(&self) -> &'a [u8];
    fn at(&mut self) -> &mut usize;
    fn read_selector(&mut self) -> Option<u32>;
    fn read_name(&mut self) -> Option<()>;
    fn read_tag_8f(&mut self) -> Option<()>;
    fn read_u32(&self, at: usize) -> Option<u32>;
    fn allows_extended_8e(&self) -> bool {
        false
    }
    fn charge(&mut self) -> bool {
        true
    }
}

pub(crate) enum DisplayWalk<'a> {
    Value,
    Inline(&'a [u8]),
}

pub(crate) fn walk_display_value<'a, C: DisplayValueCursor<'a>>(
    cursor: &mut C,
    depth: usize,
) -> Option<DisplayWalk<'a>> {
    let bytes = cursor.bytes();
    let peek = |at: usize| bytes.get(at).copied();
    let at = *cursor.at();
    let kind = peek(at)?;
    *cursor.at() = at.checked_add(1)?;
    let next = *cursor.at();
    let framed = |cursor: &C, at: usize| {
        let len = usize::try_from(cursor.read_u32(at)?).ok()?;
        let end = at.checked_add(4)?.checked_add(len)?;
        (end <= bytes.len()).then_some(end)
    };
    let take_slice = |at: usize, skip: usize, len: usize| {
        let start = at.checked_add(skip)?;
        let end = start.checked_add(len)?;
        Some((bytes.get(start..end)?, end))
    };
    let end = match kind {
        0x81 => next,
        0x8f => {
            cursor.read_tag_8f()?;
            *cursor.at()
        }
        0x83..=0x86 => {
            cursor.read_selector()?;
            *cursor.at()
        }
        0x87 => {
            let step = match peek(next)? {
                0xe6 => 9,
                0xe7..=0xe9 => 1,
                _ => return None,
            };
            next.checked_add(step)?
        }
        0x8c => {
            cursor.read_name()?;
            *cursor.at()
        }
        0x8d if depth < MAX_VALUE_DEPTH => {
            for _ in 0..cursor.read_selector()? {
                cursor.charge().then_some(())?;
                walk_display_value(cursor, depth.checked_add(1)?)?;
            }
            *cursor.at()
        }
        0x8e => match peek(next)? {
            0xe5 => framed(cursor, next.checked_add(1)?)?,
            code @ 0xe8..=0xef => {
                let (slice, end) = take_slice(next, 2, usize::from(code.checked_sub(0xe7)?))?;
                *cursor.at() = end;
                return Some(DisplayWalk::Inline(slice));
            }
            code @ 0xf0..=0xfd if cursor.allows_extended_8e() => {
                if peek(next.checked_add(1)?) != Some(0x04) {
                    return None;
                }
                take_slice(next, 2, usize::from(code.checked_sub(0xe7)?))?.1
            }
            _ => return None,
        },
        0xe5 => framed(cursor, next)?,
        _ => return None,
    };
    (end <= bytes.len()).then(|| {
        *cursor.at() = end;
        DisplayWalk::Value
    })
}

struct PayloadCursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> DisplayValueCursor<'a> for PayloadCursor<'a> {
    fn bytes(&self) -> &'a [u8] {
        self.bytes
    }
    fn at(&mut self) -> &mut usize {
        &mut self.at
    }
    fn read_selector(&mut self) -> Option<u32> {
        let (value, next) = entity_identity(self.bytes, self.at)?;
        self.at = next;
        Some(value)
    }
    fn read_name(&mut self) -> Option<()> {
        self.at = catalog_entry(self.bytes, self.at)?.1;
        Some(())
    }
    fn read_tag_8f(&mut self) -> Option<()> {
        self.read_name()
    }
    fn read_u32(&self, at: usize) -> Option<u32> {
        View::u32_le_at(self.bytes, at)
    }
    fn allows_extended_8e(&self) -> bool {
        true
    }
}

fn property_value(payload: &[u8], at: usize, depth: usize) -> Option<(Option<&[u8]>, usize)> {
    let mut cursor = PayloadCursor { bytes: payload, at };
    let inline = match walk_display_value(&mut cursor, depth)? {
        DisplayWalk::Value => None,
        DisplayWalk::Inline(slice) => Some(slice),
    };
    Some((inline, cursor.at))
}

pub(crate) fn parse(bytes: &[u8]) -> Vec<ValueBlock> {
    blocks(bytes, 0x0b, 1, |frame| {
        let (terminator, payload) = bytes
            .get(frame.start.checked_add(value_block::LEN)?..frame.end)?
            .split_last()?;
        (*terminator == 0xfe && bytes.get(frame.end..)?.starts_with(&[0x7c, 0x02])).then(|| {
            ValueBlock {
                pos: frame.start,
                payload: payload.to_vec(),
            }
        })
    })
}

pub(crate) fn tokenize(payload: &[u8]) -> Vec<ValueField> {
    let mut fields = Vec::new();
    let mut at = 0;
    while at < payload.len() {
        let offset = at;
        let next1 = at.checked_add(1);
        let next2 = at.checked_add(2);
        if let Some(bits) = next2
            .and_then(|end| payload.get(at..end))
            .filter(|prefix| *prefix == [0x87, 0xe6])
            .and_then(|_| next2.and_then(|pos| View::u64_le_at(payload, pos)))
        {
            fields.push(ValueField::Binary64 { bits, offset });
            let Some(next) = at.checked_add(10) else {
                break;
            };
            at = next;
        } else if let (Some(0x87), Some(&code @ (0xe7 | 0xe8))) =
            (payload.get(at), next1.and_then(|pos| payload.get(pos)))
        {
            fields.push(ValueField::Marker { code, offset });
            let Some(next) = next2 else {
                break;
            };
            at = next;
        } else if payload[at] == 0x37 {
            fields.push(ValueField::Separator { offset });
            let Some(next) = next1 else {
                break;
            };
            at = next;
        } else if payload
            .get(at)
            .is_some_and(|code| (0xe6..=0xe9).contains(code))
        {
            fields.push(ValueField::Opcode {
                code: payload[at],
                offset,
            });
            let Some(next) = next1 else {
                break;
            };
            at = next;
        } else if let (Some(0x8e), Some(&code @ 0xe8..=0xef), Some(0x84)) = (
            payload.get(at),
            next1.and_then(|pos| payload.get(pos)),
            next2.and_then(|pos| payload.get(pos)),
        ) {
            let inline = code.checked_sub(0xe7).map(usize::from).and_then(|len| {
                let start = at.checked_add(3)?;
                let end = start.checked_add(len)?;
                Some((payload.get(start..end)?, end))
            });
            if let Some((slice, end)) = inline {
                fields.push(ValueField::Inline {
                    bytes: InlineBytes(slice.to_vec().into()),
                    offset,
                });
                at = end;
            } else {
                fields.push(ValueField::Literal {
                    value: payload[at],
                    offset,
                });
                let Some(next) = next1 else {
                    break;
                };
                at = next;
            }
        } else if let Some(len) = payload
            .get(at)
            .filter(|tag| **tag == 0xe5)
            .and_then(|_| next1.and_then(|pos| View::u32_le_at(payload, pos)))
        {
            let byte_string = usize::try_from(len).ok().and_then(|len| {
                let start = at.checked_add(5)?;
                let end = start.checked_add(len)?;
                Some((payload.get(start..end)?, end))
            });
            if let Some((slice, end)) = byte_string {
                fields.push(ValueField::ByteString {
                    bytes: slice.to_vec().into(),
                    offset,
                });
                at = end;
            } else {
                fields.push(ValueField::Literal {
                    value: payload[at],
                    offset,
                });
                let Some(next) = next1 else {
                    break;
                };
                at = next;
            }
        } else if let Some(ordinal) = payload
            .get(at)
            .filter(|tag| **tag == 0x32)
            .and_then(|_| next1.and_then(|pos| View::u32_le_at(payload, pos)))
        {
            fields.push(ValueField::SchemaSelector { ordinal, offset });
            let Some(next) = at.checked_add(5) else {
                break;
            };
            at = next;
        } else if let Some((value, end)) = compact_atom(payload, at) {
            fields.push(ValueField::Atom {
                value,
                width: if end.checked_sub(at) == Some(1) { 1 } else { 2 },
                offset,
            });
            at = end;
        } else if payload[at] == 0xfe {
            fields.push(ValueField::Terminator { offset });
            let Some(next) = next1 else {
                break;
            };
            at = next;
        } else {
            fields.push(ValueField::Literal {
                value: payload[at],
                offset,
            });
            let Some(next) = next1 else {
                break;
            };
            at = next;
        }
    }
    fields
}

#[cfg(test)]
mod tests;
