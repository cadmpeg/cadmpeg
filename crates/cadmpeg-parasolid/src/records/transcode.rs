// SPDX-License-Identifier: Apache-2.0
//! The transmit grammar of `parasolid.md` §1 and §2 walked once for each
//! stored encoding.
//!
//! The text (§3.2), bare-binary (§1.1), and native binary (§9) forms state
//! the same header, first-use declarations, and nodes in the same order. An
//! [`Encoding`] reads one stored value; [`transcode`] walks the grammar and
//! writes each value in the neutral-binary encoding, so that one node reader
//! serves every form.

use std::collections::btree_map::Entry;
use std::collections::BTreeMap;

use cadmpeg_core::decode::{index_from_u32, View};
use cadmpeg_core::CodecError;

use super::primary::{header, Header, HeaderRead, Sequence};
use super::{base, base_plan, own_definition, read_edit_program, DataType, SchemaPlan};
use crate::xt::stream::{read as read_transmit_header, TransmitForm};

pub(crate) mod little_endian;

/// The underscore-separated components of a schema token that declares
/// embedded schema edits and a maximum node type.
const EMBEDDED_TOKEN_COMPONENTS: usize = 4;

/// The node type of the terminator.
const TERMINATOR_KIND: u16 = 1;

/// The first-use count that declares the base field list.
const BASE_LIST_COUNT: u8 = 0xff;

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

/// The strings of the transmit grammar, by the field that states their
/// length.
#[derive(Clone, Copy)]
pub(crate) enum StringKind {
    Description,
    SchemaToken,
    /// A name in a first-use declaration.
    Short,
}

/// The value readings of one stored encoding.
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
}

/// Writes one logical index as its encoded pointer.
pub(crate) fn write_index(out: &mut Vec<u8>, index: u32) -> Result<(), TransmitStopReason> {
    index
        .checked_add(1)
        .and_then(|encoded| crate::pointer::write(out, encoded))
        .ok_or(TransmitStopReason::InvalidToken)
}

/// What one walk read.
#[derive(Debug)]
pub(crate) struct Transcoded {
    /// Where the walk stopped before the terminator.
    pub(crate) stop: Option<TransmitStop>,
    /// Declarations of node types absent from the base schema.
    pub(crate) new_types: usize,
    /// Declared variable fields, each of which states a transmit flag.
    pub(crate) transmit_flags: usize,
}

/// Writes the transmit stream of `source` in the neutral-binary encoding.
///
/// `keep` receives the header, then each complete node up to and including
/// the terminator. A walk that stops earlier has kept every node before the
/// stop.
///
/// # Errors
///
/// Returns an error of `keep`, or an error when an embedded field name is
/// outside printable ASCII.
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
    let header = match header {
        Ok(header) => header,
        Err(reason) => {
            let offset = walk.source.position();
            return Ok(walk.end(Some(TransmitStop { offset, reason })));
        }
    };
    let mut plans = BTreeMap::new();
    loop {
        walk.out.clear();
        let offset = walk.source.position();
        match walk.node(&header, &mut plans) {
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

/// The neutral-binary transmit header that `source` states, or `None` when
/// its values frame none.
pub(crate) fn binary_header(source: &mut impl Encoding) -> Option<Vec<u8>> {
    let mut walk = Walk::new(source);
    if walk.header().is_err() {
        return None;
    }
    read_transmit_header(&walk.out, TransmitForm::Transmit)?;
    Some(walk.out)
}

/// Why one node read ended early: a stop in the stream, or a decode error.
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

/// One stored source and the neutral-binary bytes of its current header or
/// node.
struct Walk<'s, S> {
    source: &'s mut S,
    out: Vec<u8>,
    new_types: usize,
    transmit_flags: usize,
}

impl<'s, S: Encoding> Walk<'s, S> {
    fn new(source: &'s mut S) -> Self {
        Self {
            source,
            out: Vec::new(),
            new_types: 0,
            transmit_flags: 0,
        }
    }

    fn end(self, stop: Option<TransmitStop>) -> Transcoded {
        Transcoded {
            stop,
            new_types: self.new_types,
            transmit_flags: self.transmit_flags,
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

    /// A u32 length and the bytes. Returns the offset of the bytes.
    fn long_string(&mut self, kind: StringKind) -> Result<usize, TransmitStopReason> {
        let length = self.source.string_length(kind)?;
        self.out.extend_from_slice(&length.to_be_bytes());
        let start = self.out.len();
        self.source
            .string_bytes(index_from_u32(length), &mut self.out)?;
        Ok(start)
    }

    /// A byte count and the bytes.
    fn short_string(&mut self) -> Result<(), TransmitStopReason> {
        let length = self.source.string_length(StringKind::Short)?;
        self.out
            .push(u8::try_from(length).map_err(|_| TransmitStopReason::InvalidDefinition)?);
        self.source
            .string_bytes(index_from_u32(length), &mut self.out)
    }

    /// Reads the header. The inner result is the field-list state, or why
    /// the header names no node sequence that the walk frames.
    fn header(&mut self) -> Result<Result<Header, TransmitStopReason>, TransmitStopReason> {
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
            return Ok(Err(TransmitStopReason::UserFields { size }));
        }
        Ok(match header(&self.out, Sequence::Transmit) {
            HeaderRead::Framed(header, _) | HeaderRead::Assumed(header, _) => Ok(header),
            HeaderRead::UnestablishedBase { base, .. } => {
                Err(TransmitStopReason::UnestablishedBase { base })
            }
            HeaderRead::NotPrimary => Err(TransmitStopReason::NotPrimary),
        })
    }

    /// Reads one node and returns whether it is the terminator.
    fn node(
        &mut self,
        header: &Header,
        plans: &mut BTreeMap<u16, SchemaPlan>,
    ) -> Result<bool, NodeFault> {
        let kind = self.short()?;
        if kind == TERMINATOR_KIND {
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
        Ok(false)
    }

    /// The field list that the first node of type `kind` establishes.
    fn first_use(&mut self, header: &Header, kind: u16) -> Result<SchemaPlan, NodeFault> {
        let plan = if header.embedded {
            let count = self.byte()?;
            let start = self.out.len();
            self.declaration(base::fields(header.version, kind).is_some(), count)?;
            let mut view = View::over_retained(self.out.get(start..).unwrap_or_default());
            read_edit_program(&mut view, header.version, kind, count)?
                .map(|program| program.plan().clone())
        } else {
            match header.assumed {
                Some(assumed) => base::assumed_fields(assumed.lists, kind)
                    .map(|fields| own_definition(kind, fields))
                    .transpose()?,
                None => base_plan(header.version, kind)?,
            }
        };
        plan.ok_or_else(|| TransmitStopReason::InvalidDefinition.into())
    }

    /// Reads one first-use declaration after its count: an edit program over
    /// the base list, or the complete declaration of a type that the base
    /// schema lacks.
    fn declaration(&mut self, in_base: bool, count: u8) -> Result<(), TransmitStopReason> {
        if count == BASE_LIST_COUNT {
            return Ok(());
        }
        if in_base {
            loop {
                match self.character()? {
                    b'Z' => return Ok(()),
                    b'C' | b'D' => {}
                    b'I' | b'A' => self.descriptor()?,
                    _ => return Err(TransmitStopReason::InvalidDefinition),
                }
            }
        }
        self.new_types += 1;
        self.short_string()?;
        self.short_string()?;
        for _ in 0..count {
            self.descriptor()?;
        }
        Ok(())
    }

    /// Reads one field declaration: name, pointer class, extent, the type
    /// when the class is zero, and the transmit flag of a variable field.
    fn descriptor(&mut self) -> Result<(), TransmitStopReason> {
        self.short_string()?;
        let class = self.short()?;
        let extent = self.index()?;
        if class == 0 {
            self.short_string()?;
        }
        if extent == 1 {
            self.byte()?;
            self.transmit_flags += 1;
        }
        Ok(())
    }
}
