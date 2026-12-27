// SPDX-License-Identifier: Apache-2.0
//! Framed CATIA `7C0B` value blocks.

use cadmpeg_ir::native::bytes::NativeBytes;

use cadmpeg_core::decode::View;
use serde::{Deserialize, Serialize};

use crate::layout::value_block_7c0b as value_block;
use crate::wire::source_frame::blocks;
use crate::wire::tokens::{catalog_entry, entity_identity};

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
        value_block::LEN + self.payload.len()
    }

    pub(crate) fn total_len(&self) -> usize {
        self.declared_len() + 1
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
    fn peek(&self) -> Option<u8>;
    fn advance(&mut self, count: usize) -> Option<()>;
    fn read_slice(&mut self, skip: usize, len: usize) -> Option<&'a [u8]>;
    fn read_selector(&mut self) -> Option<u32>;
    fn read_name(&mut self) -> Option<()>;
    fn read_framed(&mut self) -> Option<()>;
    fn read_tag_8f(&mut self) -> Option<()>;
    fn read_tag_8e_extended(&mut self, _code: u8) -> Option<()> {
        None
    }
    fn charge(&mut self) -> bool {
        true
    }
}

pub(crate) fn walk_display_value<'a, C: DisplayValueCursor<'a>>(
    cursor: &mut C,
    depth: usize,
) -> Option<Option<&'a [u8]>> {
    let kind = cursor.peek()?;
    cursor.advance(1)?;
    match kind {
        0x81 => {}
        0x8f => cursor.read_tag_8f()?,
        0x83..=0x86 => {
            cursor.read_selector()?;
        }
        0x87 => {
            let step = match cursor.peek()? {
                0xe6 => 9,
                0xe7..=0xe9 => 1,
                _ => return None,
            };
            cursor.advance(step)?;
        }
        0x8c => cursor.read_name()?,
        0x8d if depth < MAX_VALUE_DEPTH => {
            for _ in 0..cursor.read_selector()? {
                cursor.charge().then_some(())?;
                walk_display_value(cursor, depth + 1)?;
            }
        }
        0x8e => match cursor.peek()? {
            0xe5 => {
                cursor.advance(1)?;
                cursor.read_framed()?;
            }
            code @ 0xe8..=0xef => {
                return Some(Some(cursor.read_slice(2, usize::from(code - 0xe7))?));
            }
            code @ 0xf0..=0xfd => cursor.read_tag_8e_extended(code)?,
            _ => return None,
        },
        0xe5 => cursor.read_framed()?,
        _ => return None,
    }
    Some(None)
}

struct PayloadCursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> DisplayValueCursor<'a> for PayloadCursor<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn advance(&mut self, count: usize) -> Option<()> {
        let end = self.at.checked_add(count)?;
        (end <= self.bytes.len()).then(|| self.at = end)
    }

    fn read_slice(&mut self, skip: usize, len: usize) -> Option<&'a [u8]> {
        let start = self.at.checked_add(skip)?;
        let end = start.checked_add(len)?;
        let slice = self.bytes.get(start..end)?;
        self.at = end;
        Some(slice)
    }

    fn read_selector(&mut self) -> Option<u32> {
        let (value, next) = entity_identity(self.bytes, self.at)?;
        self.at = next;
        u32::try_from(value).ok()
    }

    fn read_name(&mut self) -> Option<()> {
        self.at = catalog_entry(self.bytes, self.at)?.1;
        Some(())
    }

    fn read_framed(&mut self) -> Option<()> {
        let length = usize::try_from(View::u32_le_at(self.bytes, self.at)?).ok()?;
        let end = self.at.checked_add(4)?.checked_add(length)?;
        (end <= self.bytes.len()).then(|| self.at = end)
    }

    fn read_tag_8f(&mut self) -> Option<()> {
        self.read_name()
    }

    fn read_tag_8e_extended(&mut self, code: u8) -> Option<()> {
        if self.bytes.get(self.at.checked_add(1)?) != Some(&0x04) {
            return None;
        }
        self.read_slice(2, usize::from(code - 0xe7))?;
        Some(())
    }
}

fn property_value(payload: &[u8], at: usize, depth: usize) -> Option<(Option<&[u8]>, usize)> {
    let mut cursor = PayloadCursor { bytes: payload, at };
    let inline = walk_display_value(&mut cursor, depth)?;
    Some((inline, cursor.at))
}

pub(crate) fn parse(bytes: &[u8]) -> Vec<ValueBlock> {
    blocks(bytes, 0x0b, 1, |frame| {
        let (terminator, payload) = bytes
            .get(frame.start + value_block::LEN..frame.end)?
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
        if let Some(bits) = payload
            .get(at..at + 2)
            .filter(|prefix| *prefix == [0x87, 0xe6])
            .and_then(|_| View::u64_le_at(payload, at + 2))
        {
            fields.push(ValueField::Binary64 { bits, offset });
            at += 10;
        } else if payload.get(at) == Some(&0x87)
            && payload
                .get(at + 1)
                .is_some_and(|code| matches!(code, 0xe7 | 0xe8))
        {
            fields.push(ValueField::Marker {
                code: payload[at + 1],
                offset,
            });
            at += 2;
        } else if payload[at] == 0x37 {
            fields.push(ValueField::Separator { offset });
            at += 1;
        } else if payload
            .get(at)
            .is_some_and(|code| (0xe6..=0xe9).contains(code))
        {
            fields.push(ValueField::Opcode {
                code: payload[at],
                offset,
            });
            at += 1;
        } else if payload.get(at) == Some(&0x8e)
            && payload
                .get(at + 1)
                .is_some_and(|code| (0xe8..=0xef).contains(code))
            && payload.get(at + 2) == Some(&0x84)
        {
            let code = payload[at + 1];
            let len = usize::from(code - 0xe7);
            let end = at + 3 + len;
            if end <= payload.len() {
                fields.push(ValueField::Inline {
                    bytes: InlineBytes(payload[at + 3..end].to_vec().into()),
                    offset,
                });
                at = end;
            } else {
                fields.push(ValueField::Literal {
                    value: payload[at],
                    offset,
                });
                at += 1;
            }
        } else if let Some(len) = payload
            .get(at)
            .filter(|tag| **tag == 0xe5)
            .and_then(|_| View::u32_le_at(payload, at + 1))
        {
            let len = usize::try_from(len).ok();
            let end = len.and_then(|len| at.checked_add(5)?.checked_add(len));
            if let Some(end) = end.filter(|end| *end <= payload.len()) {
                fields.push(ValueField::ByteString {
                    bytes: payload[at + 5..end].to_vec().into(),
                    offset,
                });
                at = end;
            } else {
                fields.push(ValueField::Literal {
                    value: payload[at],
                    offset,
                });
                at += 1;
            }
        } else if let Some(ordinal) = payload
            .get(at)
            .filter(|tag| **tag == 0x32)
            .and_then(|_| View::u32_le_at(payload, at + 1))
        {
            fields.push(ValueField::SchemaSelector { ordinal, offset });
            at += 5;
        } else if payload
            .get(at)
            .is_some_and(|byte| (0x80..=0xd0).contains(byte))
        {
            fields.push(ValueField::Atom {
                value: u32::from(payload[at] - 0x80),
                width: 1,
                offset,
            });
            at += 1;
        } else if payload
            .get(at)
            .is_some_and(|byte| (0xd1..=0xe4).contains(byte))
            && at + 2 <= payload.len()
        {
            fields.push(ValueField::Atom {
                value: u32::from(payload[at] - 0xd1) * 256 + u32::from(payload[at + 1]) + 1,
                width: 2,
                offset,
            });
            at += 2;
        } else if payload[at] == 0xfe {
            fields.push(ValueField::Terminator { offset });
            at += 1;
        } else {
            fields.push(ValueField::Literal {
                value: payload[at],
                offset,
            });
            at += 1;
        }
    }
    fields
}

#[cfg(test)]
mod tests;
