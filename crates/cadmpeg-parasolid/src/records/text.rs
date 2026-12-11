// SPDX-License-Identifier: Apache-2.0
//! The text transmit form (`parasolid.md` §3.2) read into the neutral-binary
//! stream of §1 and §2.
//!
//! The text form states the same header values, schema declarations, and node
//! fields as the binary form, in the same order, as tokens. [`read`] writes
//! each token as its binary encoding, so the node framing, field access, and
//! decode of the binary form apply to the result unchanged.

use super::primary::{header, Header, HeaderRead, Sequence};
use super::{base, own_definition, read_edit_program, BaseVersion, DataType, SchemaPlan};
use crate::records::fields::NULL_REAL;
use cadmpeg_core::decode::{DecodeContext, ExpandSpec, View};
use cadmpeg_core::CodecError;
use std::collections::BTreeMap;
use std::rc::Rc;

/// The most bytes of one decimal token. A binary64 value in the shortest
/// round-trip decimal form takes at most 17 digits, a sign, a point, and a
/// signed three-digit exponent.
// resource-cap: MAX_NUMBER_TOKEN_BYTES = 1
const MAX_NUMBER_TOKEN_BYTES: usize = 32;

/// The text byte that opens a text transmit stream.
const TEXT_SIGNATURE: u8 = b'T';

/// The separator byte that ends each decimal token.
const SEPARATOR: u8 = b' ';

/// The token of a null real, and of a composite real value whose reals are
/// all null.
const NULL_TOKEN: u8 = b'?';

/// The logical tokens.
const TRUE_TOKEN: u8 = b'T';
const FALSE_TOKEN: u8 = b'F';

/// The underscore-separated components of a schema token that declares
/// embedded schema edits and a maximum node type.
const EMBEDDED_TOKEN_COMPONENTS: usize = 4;

/// The node type of the terminator.
const TERMINATOR_KIND: u16 = 1;

/// The first-use count that declares the base field list.
const BASE_LIST_COUNT: u8 = 0xff;

/// One text stream read into its neutral-binary encoding.
#[derive(Debug)]
pub struct TextStream<'a> {
    /// The neutral-binary stream: the header and every node read before the
    /// terminator or the stop.
    pub binary: View<'a>,
    /// Where reading stopped before the terminator.
    pub stop: Option<TextStop>,
    /// The token readings that apply an assumed encoding.
    pub assumed: TextAssumptions,
}

/// Counts of the token readings that apply an assumed encoding.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TextAssumptions {
    /// Declared variable fields whose transmit flag reads as a decimal.
    pub transmit_flags: usize,
    /// Declarations of node types absent from the base schema, whose name
    /// and description read as strings.
    pub new_types: usize,
    /// Interval, Hvec, and box values whose leading null token reads as a
    /// value of null reals.
    pub null_composites: usize,
}

impl TextAssumptions {
    /// Whether any reading applied an assumed encoding.
    #[must_use]
    pub const fn any(self) -> bool {
        self.transmit_flags > 0 || self.new_types > 0 || self.null_composites > 0
    }
}

/// Where and why a text stream stopped before its terminator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextStop {
    /// Byte offset of the token that stopped the read, in the space of the
    /// text view.
    pub offset: usize,
    /// Why the read stopped.
    pub reason: TextStopReason,
}

/// Why a text stream stopped before its terminator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextStopReason {
    /// The header tokens do not frame a transmit header.
    Header,
    /// The header frames, but names no node sequence the transmit form reads.
    NotPrimary,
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

/// Reads the text transmit stream `text` into its neutral-binary encoding.
///
/// The view starts at the byte after the end-of-header line. The binary
/// result holds the header and each node up to the terminator, or the header
/// and the nodes before [`TextStream::stop`].
///
/// # Errors
///
/// Returns an error when the decode budget refuses the binary stream, or when
/// an embedded field name is outside printable ASCII.
pub fn read<'a>(ctx: &DecodeContext<'a>, text: View<'_>) -> Result<TextStream<'a>, CodecError> {
    let mut tokens = Tokens { view: text };
    let mut writer = ctx.begin_expand(ExpandSpec::Unknown)?;
    let mut out = Out::default();
    let mut assumed = TextAssumptions::default();
    let at = tokens.position();
    let lists = match read_header(&mut tokens, &mut out) {
        Ok(lists) => lists,
        Err(reason) => {
            return Ok(TextStream {
                binary: writer.finalize()?,
                stop: Some(TextStop { offset: at, reason }),
                assumed,
            });
        }
    };
    writer.write(&out.bytes)?;
    let stop = match lists {
        Err(reason) => Some(TextStop {
            offset: tokens.position(),
            reason,
        }),
        Ok(lists) => {
            let mut schemas = BTreeMap::<u16, Rc<SchemaPlan>>::new();
            loop {
                out.bytes.clear();
                let at = tokens.position();
                match read_node(&mut tokens, &mut out, &lists, &mut schemas, &mut assumed) {
                    Ok(terminated) => {
                        writer.write(&out.bytes)?;
                        if terminated {
                            break None;
                        }
                    }
                    Err(NodeFault::Stop(reason)) => break Some(TextStop { offset: at, reason }),
                    Err(NodeFault::Codec(error)) => return Err(error),
                }
            }
        }
    };
    Ok(TextStream {
        binary: writer.finalize()?,
        stop,
        assumed,
    })
}

/// The neutral-binary transmit header that the header tokens of `text` state.
///
/// Returns `None` when the tokens do not frame a header.
#[must_use]
pub fn binary_header(text: View<'_>) -> Option<Vec<u8>> {
    let mut out = Out::default();
    read_header(&mut Tokens { view: text }, &mut out)
        .is_ok()
        .then_some(out.bytes)
}

/// Token reads over one text stream. Line terminators are line wrapping: a
/// reader deletes them before it reads tokens.
struct Tokens<'v> {
    view: View<'v>,
}

impl Tokens<'_> {
    fn skip_line_breaks(&mut self) {
        let mut next = self.view;
        while let Some(byte) = next.u8() {
            if byte != b'\n' && byte != b'\r' {
                break;
            }
            self.view = next;
        }
    }

    fn position(&mut self) -> usize {
        self.skip_line_breaks();
        self.view.position()
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_line_breaks();
        let mut next = self.view;
        next.u8()
    }

    fn byte(&mut self) -> Result<u8, TextStopReason> {
        self.skip_line_breaks();
        self.view.u8().ok_or(TextStopReason::Truncated)
    }

    /// One decimal token and its separator. The last token of the stream can
    /// end at the end of input.
    fn number(&mut self) -> Result<NumberToken, TextStopReason> {
        let mut token = NumberToken {
            bytes: [0; MAX_NUMBER_TOKEN_BYTES],
            len: 0,
        };
        loop {
            self.skip_line_breaks();
            let Some(byte) = self.view.u8() else {
                break;
            };
            if byte == SEPARATOR {
                break;
            }
            if !(byte.is_ascii_digit() || matches!(byte, b'-' | b'+' | b'.' | b'e' | b'E')) {
                return Err(TextStopReason::InvalidToken);
            }
            let slot = token
                .bytes
                .get_mut(token.len)
                .ok_or(TextStopReason::InvalidToken)?;
            *slot = byte;
            token.len += 1;
        }
        if token.len == 0 {
            return Err(if self.view.is_empty() {
                TextStopReason::Truncated
            } else {
                TextStopReason::InvalidToken
            });
        }
        Ok(token)
    }

    fn integer(&mut self) -> Result<i64, TextStopReason> {
        self.number()?.integer()
    }

    fn unsigned<T: TryFrom<i64>>(&mut self) -> Result<T, TextStopReason> {
        T::try_from(self.integer()?).map_err(|_| TextStopReason::InvalidToken)
    }

    /// One real: the null token or a decimal token.
    fn real(&mut self) -> Result<[u8; 8], TextStopReason> {
        if self.peek() == Some(NULL_TOKEN) {
            self.byte()?;
            return Ok(NULL_REAL);
        }
        Ok(self.number()?.real()?.to_be_bytes())
    }

    /// A decimal length, its separator, and that many bytes.
    fn string(&mut self, out: &mut Vec<u8>) -> Result<usize, TextStopReason> {
        let length: u64 = self.unsigned()?;
        let length = self
            .view
            .counted(length, 1)
            .ok_or(TextStopReason::Truncated)?
            .get();
        for _ in 0..length {
            out.push(self.byte()?);
        }
        Ok(length)
    }
}

/// The bytes of one decimal token.
struct NumberToken {
    bytes: [u8; MAX_NUMBER_TOKEN_BYTES],
    len: usize,
}

impl NumberToken {
    fn text(&self) -> Result<&str, TextStopReason> {
        self.bytes
            .get(..self.len)
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .ok_or(TextStopReason::InvalidToken)
    }

    fn integer(&self) -> Result<i64, TextStopReason> {
        self.text()?
            .parse()
            .map_err(|_| TextStopReason::InvalidToken)
    }

    fn real(&self) -> Result<f64, TextStopReason> {
        self.text()?
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
            .ok_or(TextStopReason::InvalidToken)
    }
}

/// The neutral-binary bytes of one header or node.
#[derive(Default)]
struct Out {
    bytes: Vec<u8>,
}

impl Out {
    fn u8(&mut self, value: u8) {
        self.bytes.push(value);
    }

    fn u16(&mut self, value: u16) {
        self.bytes.extend_from_slice(&value.to_be_bytes());
    }

    fn u32(&mut self, value: u32) {
        self.bytes.extend_from_slice(&value.to_be_bytes());
    }

    fn real(&mut self, value: [u8; 8]) {
        self.bytes.extend_from_slice(&value);
    }

    /// One logical index; the binary form stores it plus one.
    fn index(&mut self, index: u32) -> Result<(), TextStopReason> {
        let encoded = index.checked_add(1).ok_or(TextStopReason::InvalidToken)?;
        crate::pointer::write(&mut self.bytes, encoded).ok_or(TextStopReason::InvalidToken)
    }

    /// A short string: a byte count and the bytes.
    fn short_string(&mut self, tokens: &mut Tokens<'_>) -> Result<(), TextStopReason> {
        let at = self.bytes.len();
        self.bytes.push(0);
        let length = tokens.string(&mut self.bytes)?;
        let slot = self
            .bytes
            .get_mut(at)
            .ok_or(TextStopReason::InvalidDefinition)?;
        *slot = u8::try_from(length).map_err(|_| TextStopReason::InvalidDefinition)?;
        Ok(())
    }

    /// A u32 length and the bytes.
    fn long_string(&mut self, tokens: &mut Tokens<'_>) -> Result<Vec<u8>, TextStopReason> {
        let mut bytes = Vec::new();
        let length = tokens.string(&mut bytes)?;
        self.u32(u32::try_from(length).map_err(|_| TextStopReason::Header)?);
        self.bytes.extend_from_slice(&bytes);
        Ok(bytes)
    }
}

/// Reads the header tokens into `out`. The inner result is the field-list
/// state, or why the header names no node sequence that the reader frames.
fn read_header(
    tokens: &mut Tokens<'_>,
    out: &mut Out,
) -> Result<Result<Header, TextStopReason>, TextStopReason> {
    if tokens.byte()? != TEXT_SIGNATURE {
        return Err(TextStopReason::Header);
    }
    out.bytes.extend_from_slice(b"PS");
    out.long_string(tokens)?;
    let schema = out.long_string(tokens)?;
    if schema.split(|byte| *byte == b'_').count() == EMBEDDED_TOKEN_COMPONENTS {
        out.u16(tokens.unsigned()?);
    }
    out.u32(tokens.unsigned()?);
    Ok(match header(&out.bytes, Sequence::Transmit) {
        HeaderRead::Framed(header, _) | HeaderRead::Assumed(header, _) => Ok(header),
        HeaderRead::UnestablishedBase { base, .. } => {
            Err(TextStopReason::UnestablishedBase { base })
        }
        HeaderRead::NotPrimary => Err(TextStopReason::NotPrimary),
    })
}

/// Why one node read ended early: a stop in the text, or a decode error.
enum NodeFault {
    Stop(TextStopReason),
    Codec(CodecError),
}

impl From<TextStopReason> for NodeFault {
    fn from(reason: TextStopReason) -> Self {
        Self::Stop(reason)
    }
}

impl From<CodecError> for NodeFault {
    fn from(error: CodecError) -> Self {
        Self::Codec(error)
    }
}

/// Reads one node into `out` and returns whether it is the terminator.
fn read_node(
    tokens: &mut Tokens<'_>,
    out: &mut Out,
    header: &Header,
    schemas: &mut BTreeMap<u16, Rc<SchemaPlan>>,
    assumed: &mut TextAssumptions,
) -> Result<bool, NodeFault> {
    let kind: u16 = tokens.unsigned()?;
    out.u16(kind);
    if kind == TERMINATOR_KIND {
        let index: u32 = tokens.unsigned()?;
        if index != 0 {
            return Err(TextStopReason::InvalidToken.into());
        }
        out.index(index)?;
        return Ok(true);
    }
    if kind < TERMINATOR_KIND || kind > header.maximum {
        return Err(TextStopReason::InvalidKind.into());
    }
    let definition = if let Some(definition) = schemas.get(&kind) {
        Rc::clone(definition)
    } else {
        let definition = if header.embedded {
            let count: u8 = tokens.unsigned()?;
            out.u8(count);
            let start = out.bytes.len();
            read_declaration(tokens, out, header.version, kind, count, assumed)?;
            let mut view = View::over_retained(out.bytes.get(start..).unwrap_or_default());
            read_edit_program(&mut view, header.version, kind, count)?
                .map(|program| program.plan().clone())
        } else {
            match header.assumed {
                Some(assumed) => base::assumed_fields(assumed.lists, kind),
                None => base::fields(header.version, kind),
            }
            .map(|fields| own_definition(kind, fields))
            .transpose()?
        };
        let definition = Rc::new(definition.ok_or(TextStopReason::InvalidDefinition)?);
        schemas.insert(kind, Rc::clone(&definition));
        definition
    };
    let variable_length = if definition.fields.iter().any(|field| field.n_elements == 1) {
        let count: u32 = tokens.unsigned()?;
        out.u32(count);
        Some(count)
    } else {
        None
    };
    let index: u32 = tokens.unsigned()?;
    if index == 0 {
        return Err(TextStopReason::InvalidToken.into());
    }
    out.index(index)?;
    for field in definition.fields.iter().filter(|field| field.transmit) {
        let count = if field.n_elements == 1 {
            variable_length.unwrap_or(0)
        } else {
            field.n_elements.max(1)
        };
        if tokens.view.counted(u64::from(count), 1).is_none() {
            return Err(TextStopReason::Truncated.into());
        }
        for _ in 0..count {
            read_value(tokens, out, field.data_type, assumed)?;
        }
    }
    Ok(false)
}

/// Reads one first-use declaration after its count into `out`: an edit
/// program over the base list, or the complete declaration of a type that the
/// base schema lacks.
fn read_declaration(
    tokens: &mut Tokens<'_>,
    out: &mut Out,
    version: BaseVersion,
    kind: u16,
    count: u8,
    assumed: &mut TextAssumptions,
) -> Result<(), TextStopReason> {
    if count == BASE_LIST_COUNT {
        return Ok(());
    }
    if base::fields(version, kind).is_some() {
        loop {
            let opcode = tokens.byte()?;
            out.u8(opcode);
            match opcode {
                b'Z' => return Ok(()),
                b'C' | b'D' => {}
                b'I' | b'A' => read_descriptor(tokens, out, assumed)?,
                _ => return Err(TextStopReason::InvalidDefinition),
            }
        }
    }
    assumed.new_types += 1;
    out.short_string(tokens)?;
    out.short_string(tokens)?;
    for _ in 0..count {
        read_descriptor(tokens, out, assumed)?;
    }
    Ok(())
}

/// Reads one field declaration: name, pointer class, extent, the type when
/// the class is zero, and the transmit flag of a variable field.
fn read_descriptor(
    tokens: &mut Tokens<'_>,
    out: &mut Out,
    assumed: &mut TextAssumptions,
) -> Result<(), TextStopReason> {
    out.short_string(tokens)?;
    let class: u16 = tokens.unsigned()?;
    out.u16(class);
    let extent: u32 = tokens.unsigned()?;
    out.index(extent)?;
    if class == 0 {
        out.short_string(tokens)?;
    }
    if extent == 1 {
        out.u8(tokens.unsigned()?);
        assumed.transmit_flags += 1;
    }
    Ok(())
}

/// Reads one field element of `data_type` into its binary encoding.
fn read_value(
    tokens: &mut Tokens<'_>,
    out: &mut Out,
    data_type: DataType,
    assumed: &mut TextAssumptions,
) -> Result<(), TextStopReason> {
    match data_type {
        DataType::Pointer => out.index(tokens.unsigned()?)?,
        DataType::Byte => out.u8(tokens.unsigned()?),
        DataType::Char => out.u8(tokens.byte()?),
        DataType::Logical => out.u8(match tokens.byte()? {
            TRUE_TOKEN => 1,
            FALSE_TOKEN => 0,
            _ => return Err(TextStopReason::InvalidToken),
        }),
        DataType::Short | DataType::Word => {
            let value = tokens.integer()?;
            out.u16(
                u16::try_from(value)
                    .or_else(|_| i16::try_from(value).map(i16::cast_unsigned))
                    .map_err(|_| TextStopReason::InvalidToken)?,
            );
        }
        DataType::Integer => {
            let value = tokens.integer()?;
            out.u32(
                u32::try_from(value)
                    .or_else(|_| i32::try_from(value).map(i32::cast_unsigned))
                    .map_err(|_| TextStopReason::InvalidToken)?,
            );
        }
        DataType::Real => out.real(tokens.real()?),
        DataType::Vector => {
            read_reals(tokens, out, 3)?;
        }
        DataType::Interval | DataType::Hvec | DataType::Box => {
            let count = match data_type {
                DataType::Interval => 2,
                DataType::Box => 6,
                _ => 3,
            };
            if read_reals(tokens, out, count)? {
                assumed.null_composites += 1;
            }
        }
        DataType::Unestablished(_) => return Err(TextStopReason::UnsupportedField),
    }
    Ok(())
}

/// Reads the `count` reals of one composite value and returns whether a null
/// token in place of the first real stated the whole value.
fn read_reals(
    tokens: &mut Tokens<'_>,
    out: &mut Out,
    count: usize,
) -> Result<bool, TextStopReason> {
    if tokens.peek() == Some(NULL_TOKEN) {
        tokens.byte()?;
        for _ in 0..count {
            out.real(NULL_REAL);
        }
        return Ok(true);
    }
    for _ in 0..count {
        out.real(tokens.real()?);
    }
    Ok(false)
}

#[cfg(test)]
mod tests;
