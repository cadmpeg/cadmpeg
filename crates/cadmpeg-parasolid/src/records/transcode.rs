// SPDX-License-Identifier: Apache-2.0
//! The transmit grammar of `parasolid.md` §1 and §2 walked once for each
//! stored encoding.
//!
//! The text (§3.2), bare-binary (§1.1), and native binary (§9) forms state
//! the same header, first-use declarations, and nodes in the same order. An
//! [`Encoding`] reads one stored value; [`transcode`] walks the grammar and
//! writes each value in the neutral-binary encoding, so that one node reader
//! serves every form.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::btree_map::Entry;
use std::collections::BTreeMap;

use cadmpeg_core::decode::index_from_u32;
use cadmpeg_core::printable::PrintableString;
use cadmpeg_core::CodecError;

use super::primary::{header, Header, HeaderRead, Sequence};
use super::{base_plan, node_type, read_edit_program, DataType, SchemaPlan, SchemaSource};
use crate::stream::{read as read_transmit_header, TransmitForm};

pub(crate) mod little_endian;

const EMBEDDED_TOKEN_COMPONENTS: usize = 4;

/// Where and why a stored transmit stream stopped before its terminator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransmitStop {
    /// Byte offset of the value that stopped the read, in the stored stream.
    pub offset: usize,
    /// Why the read stopped.
    pub reason: TransmitStopReason,
}

/// Why a stored transmit stream stopped before its terminator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransmitStopReason {
    /// The header values do not frame a transmit header.
    Header,
    /// The header frames, but names no node sequence the transmit form reads.
    NotPrimary,
    /// The header declares user fields, whose node encoding is not
    /// established.
    UserFields {
        /// The declared user-field size.
        size: u32,
    },
    /// The schema names a base without established field lists.
    UnestablishedBase {
        /// Base schema number from the schema token.
        base: u32,
    },
    /// A token is not a value of its field type.
    InvalidToken,
    /// A node type is outside the declared range.
    InvalidKind,
    /// A first-use declaration does not frame.
    InvalidDefinition,
    /// A field type has no established instance encoding.
    UnsupportedField,
    /// The stream ends before the terminator.
    Truncated,
}

impl std::fmt::Display for TransmitStopReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Header => "its header tokens frame no transmit header",
            Self::NotPrimary => "its header names no partition or transmit node sequence",
            Self::UserFields { size } => {
                return write!(f, "its header declares user fields of size {size}");
            }
            Self::UnestablishedBase { .. } => {
                "the declared schema base has no established field lists"
            }
            Self::InvalidToken => "a token is not a value of its field type",
            Self::InvalidKind => "a node type is outside the declared range",
            Self::InvalidDefinition => "a first-use declaration does not frame",
            Self::UnsupportedField => "a field type has no established instance encoding",
            Self::Truncated => "the stream ends before the terminator",
        })
    }
}

#[derive(Clone, Copy)]
pub(crate) enum StringKind {
    Description,
    SchemaToken,
    Short,
}

pub(crate) trait Encoding {
    /// Byte offset of the next value.
    fn position(&mut self) -> usize;
    /// Unread bytes. Every value of the encoding takes at least one.
    fn remaining(&self) -> usize;
    /// Reads the signature of the encoding.
    fn signature(&mut self) -> Result<(), TransmitStopReason>;
    fn string_length(&mut self, kind: StringKind) -> Result<u32, TransmitStopReason>;
    /// Copies the `count` bytes of a string.
    fn string_bytes(&mut self, count: usize, out: &mut Vec<u8>) -> Result<(), TransmitStopReason>;
    /// One character byte, such as an edit operation.
    fn character(&mut self) -> Result<u8, TransmitStopReason>;
    fn byte(&mut self) -> Result<u8, TransmitStopReason>;
    /// Transmit flag of a declared variable field.
    fn transmit_flag(&mut self) -> Result<u8, TransmitStopReason>;
    fn short(&mut self) -> Result<u16, TransmitStopReason>;
    fn integer(&mut self) -> Result<u32, TransmitStopReason>;
    /// One logical index: zero is null.
    fn index(&mut self) -> Result<u32, TransmitStopReason>;
    /// Writes `count` elements of `data_type` in the neutral-binary encoding.
    fn elements(
        &mut self,
        data_type: DataType,
        count: usize,
        out: &mut Vec<u8>,
    ) -> Result<(), TransmitStopReason>;
    /// Whether this encoding consumes trailing `user_fields` integer words
    /// after each non-terminator node.
    fn allows_user_fields(&self) -> bool {
        false
    }
}

pub(crate) fn write_index(out: &mut Vec<u8>, index: u32) -> Result<(), TransmitStopReason> {
    index
        .checked_add(1)
        .and_then(|encoded| crate::pointer::write(out, encoded))
        .ok_or(TransmitStopReason::InvalidToken)
}

#[derive(Debug)]
pub(crate) struct Transcoded {
    pub(crate) stop: Option<TransmitStop>,
    pub(crate) new_types: usize,
    pub(crate) transmit_flags: usize,
    pub(crate) user_field_words: u32,
    pub(crate) nonzero_user_fields: bool,
}

pub(crate) fn transcode(
    source: &mut impl Encoding,
    mut keep: impl FnMut(&[u8]) -> Result<(), CodecError>,
) -> Result<Transcoded, CodecError> {
    let mut walk = Walk::new(source);
    let start = walk.source.position();
    let header = match walk.header() {
        Ok(header) => header,
        Err(reason) => {
            return Ok(walk.end(Some(TransmitStop {
                offset: start,
                reason,
            })))
        }
    };
    keep(&walk.out)?;
    let (header, user_fields) = match header {
        Ok(header) => header,
        Err(reason) => {
            let offset = walk.source.position();
            return Ok(walk.end(Some(TransmitStop { offset, reason })));
        }
    };
    let mut plans = BTreeMap::new();
    let mut user_field_buf = Vec::new();
    loop {
        walk.out.clear();
        let offset = walk.source.position();
        match walk.node(&header, user_fields, &mut user_field_buf, &mut plans) {
            Ok(terminated) => {
                keep(&walk.out)?;
                if terminated {
                    return Ok(walk.end(None));
                }
            }
            Err(NodeFault::Stop(reason)) => {
                return Ok(walk.end(Some(TransmitStop { offset, reason })));
            }
            Err(NodeFault::Codec(error)) => return Err(error),
        }
    }
}

pub(crate) fn binary_header(source: &mut impl Encoding) -> Option<Vec<u8>> {
    let mut walk = Walk::new(source);
    if walk.header().is_err() {
        return None;
    }
    read_transmit_header(&walk.out, TransmitForm::Transmit)?;
    Some(walk.out)
}

enum NodeFault {
    Stop(TransmitStopReason),
    Codec(CodecError),
}

impl From<TransmitStopReason> for NodeFault {
    fn from(reason: TransmitStopReason) -> Self {
        Self::Stop(reason)
    }
}

impl From<CodecError> for NodeFault {
    fn from(error: CodecError) -> Self {
        Self::Codec(error)
    }
}

struct Walk<'s, S> {
    source: &'s mut S,
    out: Vec<u8>,
    new_types: usize,
    transmit_flags: usize,
    user_field_words: u32,
    nonzero_user_fields: bool,
}

impl<'s, S: Encoding> Walk<'s, S> {
    fn new(source: &'s mut S) -> Self {
        Self {
            source,
            out: Vec::new(),
            new_types: 0,
            transmit_flags: 0,
            user_field_words: 0,
            nonzero_user_fields: false,
        }
    }

    fn end(self, stop: Option<TransmitStop>) -> Transcoded {
        Transcoded {
            stop,
            new_types: self.new_types,
            transmit_flags: self.transmit_flags,
            user_field_words: self.user_field_words,
            nonzero_user_fields: self.nonzero_user_fields,
        }
    }

    fn character(&mut self) -> Result<u8, TransmitStopReason> {
        let value = self.source.character()?;
        self.out.push(value);
        Ok(value)
    }

    fn byte(&mut self) -> Result<u8, TransmitStopReason> {
        let value = self.source.byte()?;
        self.out.push(value);
        Ok(value)
    }

    fn short(&mut self) -> Result<u16, TransmitStopReason> {
        let value = self.source.short()?;
        self.out.extend_from_slice(&value.to_be_bytes());
        Ok(value)
    }

    fn integer(&mut self) -> Result<u32, TransmitStopReason> {
        let value = self.source.integer()?;
        self.out.extend_from_slice(&value.to_be_bytes());
        Ok(value)
    }

    fn index(&mut self) -> Result<u32, TransmitStopReason> {
        let value = self.source.index()?;
        write_index(&mut self.out, value)?;
        Ok(value)
    }

    fn long_string(&mut self, kind: StringKind) -> Result<usize, TransmitStopReason> {
        let length = self.source.string_length(kind)?;
        self.out.extend_from_slice(&length.to_be_bytes());
        let start = self.out.len();
        self.source
            .string_bytes(index_from_u32(length), &mut self.out)?;
        Ok(start)
    }

    fn short_string(&mut self) -> Result<String, TransmitStopReason> {
        let length = self.source.string_length(StringKind::Short)?;
        self.out
            .push(u8::try_from(length).map_err(|_| TransmitStopReason::InvalidDefinition)?);
        let start = self.out.len();
        self.source
            .string_bytes(index_from_u32(length), &mut self.out)?;
        let bytes = self.out.get(start..).unwrap_or_default();
        let text = std::str::from_utf8(bytes).map_err(|_| TransmitStopReason::InvalidDefinition)?;
        PrintableString::new(text).map_err(|_| TransmitStopReason::InvalidDefinition)?;
        Ok(text.to_owned())
    }

    fn header(&mut self) -> Result<Result<(Header, u32), TransmitStopReason>, TransmitStopReason> {
        self.source.signature()?;
        self.out.extend_from_slice(b"PS");
        self.long_string(StringKind::Description)?;
        let token = self.long_string(StringKind::SchemaToken)?;
        let components = self
            .out
            .get(token..)
            .unwrap_or_default()
            .split(|byte| *byte == b'_')
            .count();
        if components == EMBEDDED_TOKEN_COMPONENTS {
            self.short()?;
        }
        let size = self.integer()?;
        if size != 0 {
            if !self.source.allows_user_fields() {
                return Ok(Err(TransmitStopReason::UserFields { size }));
            }
            self.user_field_words = size;
            let len = self.out.len();
            if let Some(slot) = len
                .checked_sub(4)
                .and_then(|start| self.out.get_mut(start..len))
            {
                slot.copy_from_slice(&0_u32.to_be_bytes());
            }
        }
        Ok(match header(&self.out, Sequence::Transmit) {
            HeaderRead::Framed(header, _) | HeaderRead::Assumed(header, _) => Ok((header, size)),
            HeaderRead::UnestablishedBase { base, .. } => {
                Err(TransmitStopReason::UnestablishedBase { base })
            }
            HeaderRead::NotPrimary => Err(TransmitStopReason::NotPrimary),
        })
    }

    fn node(
        &mut self,
        header: &Header,
        user_fields: u32,
        user_field_buf: &mut Vec<u8>,
        plans: &mut BTreeMap<u16, SchemaPlan>,
    ) -> Result<bool, NodeFault> {
        let kind = self.short()?;
        if kind == node_type::TERMINATOR {
            if self.index()? != 0 {
                return Err(TransmitStopReason::InvalidToken.into());
            }
            return Ok(true);
        }
        if kind == 0 || kind > header.maximum {
            return Err(TransmitStopReason::InvalidKind.into());
        }
        let plan = match plans.entry(kind) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(self.first_use(header, kind)?),
        };
        let variable = if plan.fields.iter().any(|field| field.n_elements == 1) {
            self.integer()?
        } else {
            0
        };
        if self.index()? == 0 {
            return Err(TransmitStopReason::InvalidToken.into());
        }
        for field in plan.fields.iter().filter(|field| field.transmit) {
            let count = index_from_u32(if field.n_elements == 1 {
                variable
            } else {
                field.n_elements.max(1)
            });
            if count > self.source.remaining() {
                return Err(TransmitStopReason::Truncated.into());
            }
            self.source
                .elements(field.data_type, count, &mut self.out)?;
        }
        if user_fields != 0 {
            let count = index_from_u32(user_fields);
            if count > self.source.remaining() {
                return Err(TransmitStopReason::Truncated.into());
            }
            user_field_buf.clear();
            self.source
                .elements(DataType::Integer, count, user_field_buf)?;
            if user_field_buf.iter().any(|&byte| byte != 0) {
                self.nonzero_user_fields = true;
            }
        }
        Ok(false)
    }

    fn first_use(&mut self, header: &Header, kind: u16) -> Result<SchemaPlan, NodeFault> {
        let plan = if header.embedded {
            let count = self.byte()?;
            let plan = read_edit_program(self, header.version, kind, count)?;
            if plan.as_ref().is_some_and(|plan| plan.custom_name.is_some()) {
                self.new_types = self.new_types.checked_add(1).ok_or_else(|| {
                    CodecError::Malformed("Parasolid custom type count overflow".into())
                })?;
            }
            plan
        } else {
            base_plan(
                header.version,
                header.assumed.map(|assumed| assumed.lists),
                kind,
            )?
        };
        plan.ok_or_else(|| TransmitStopReason::InvalidDefinition.into())
    }
}

impl<S: Encoding> SchemaSource for Walk<'_, S> {
    type Error = TransmitStopReason;

    fn opcode(&mut self) -> Result<Option<u8>, Self::Error> {
        self.character().map(Some)
    }

    fn short_string(&mut self) -> Result<Option<String>, Self::Error> {
        self.short_string().map(Some)
    }

    fn short(&mut self) -> Result<Option<u16>, Self::Error> {
        self.short().map(Some)
    }

    fn index(&mut self) -> Result<Option<u32>, Self::Error> {
        self.index().map(Some)
    }

    fn transmit_flag(&mut self) -> Result<Option<u8>, Self::Error> {
        let flag = self.source.transmit_flag()?;
        self.out.push(flag);
        Ok(Some(flag))
    }
}
