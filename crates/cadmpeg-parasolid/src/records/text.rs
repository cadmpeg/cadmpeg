// SPDX-License-Identifier: Apache-2.0
//! The text transmit form (`parasolid.md` §3.2) read into the neutral-binary
//! stream of §1 and §2.
//!
//! The text form states the same header values, schema declarations, and node
//! fields as the binary form, in the same order, as tokens. [`read`] writes
//! each token as its binary encoding, so the node framing, field access, and
//! decode of the binary form apply to the result unchanged.

use super::transcode::{
    self, transcode, write_index, Encoding, StringKind, TransmitStop, TransmitStopReason,
};
use super::DataType;
use crate::records::fields::NULL_REAL;
use cadmpeg_core::decode::{DecodeContext, ExpandSpec, View};
use cadmpeg_core::CodecError;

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

/// One text stream read into its neutral-binary encoding.
#[derive(Debug)]
pub struct TextStream<'a> {
    /// The neutral-binary stream: the header and every node read before the
    /// terminator or the stop.
    pub binary: View<'a>,
    /// Where reading stopped before the terminator.
    pub stop: Option<TransmitStop>,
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
    let mut tokens = Tokens::new(text);
    let mut writer = ctx.begin_expand(ExpandSpec::Unknown)?;
    let read = transcode(&mut tokens, |bytes| writer.write(bytes))?;
    Ok(TextStream {
        binary: writer.finalize()?,
        stop: read.stop,
        assumed: TextAssumptions {
            transmit_flags: read.transmit_flags,
            new_types: read.new_types,
            null_composites: tokens.null_composites,
        },
    })
}

/// The neutral-binary transmit header that the header tokens of `text` state.
///
/// Returns `None` when the tokens do not frame a header.
#[must_use]
pub fn binary_header(text: View<'_>) -> Option<Vec<u8>> {
    transcode::binary_header(&mut Tokens::new(text))
}

/// Token reads over one text stream. Line terminators are line wrapping: a
/// reader deletes them before it reads tokens.
struct Tokens<'v> {
    view: View<'v>,
    /// Interval, Hvec, and box values whose leading null token stated null
    /// reals.
    null_composites: usize,
}

impl<'v> Tokens<'v> {
    fn new(view: View<'v>) -> Self {
        Self {
            view,
            null_composites: 0,
        }
    }

    fn skip_line_breaks(&mut self) {
        let mut next = self.view;
        while let Some(byte) = next.u8() {
            if byte != b'\n' && byte != b'\r' {
                break;
            }
            self.view = next;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_line_breaks();
        let mut next = self.view;
        next.u8()
    }

    fn stored_byte(&mut self) -> Result<u8, TransmitStopReason> {
        self.skip_line_breaks();
        self.view.u8().ok_or(TransmitStopReason::Truncated)
    }

    /// One decimal token and its separator. The last token of the stream can
    /// end at the end of input.
    fn number(&mut self) -> Result<NumberToken, TransmitStopReason> {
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
                return Err(TransmitStopReason::InvalidToken);
            }
            let slot = token
                .bytes
                .get_mut(token.len)
                .ok_or(TransmitStopReason::InvalidToken)?;
            *slot = byte;
            token.len += 1;
        }
        if token.len == 0 {
            return Err(if self.view.is_empty() {
                TransmitStopReason::Truncated
            } else {
                TransmitStopReason::InvalidToken
            });
        }
        Ok(token)
    }

    fn decimal(&mut self) -> Result<i64, TransmitStopReason> {
        self.number()?.integer()
    }

    fn unsigned<T: TryFrom<i64>>(&mut self) -> Result<T, TransmitStopReason> {
        T::try_from(self.decimal()?).map_err(|_| TransmitStopReason::InvalidToken)
    }

    /// One real: the null token or a decimal token.
    fn real(&mut self) -> Result<[u8; 8], TransmitStopReason> {
        if self.peek() == Some(NULL_TOKEN) {
            self.stored_byte()?;
            return Ok(NULL_REAL);
        }
        Ok(self.number()?.real()?.to_be_bytes())
    }

    /// Writes the `count` reals of one composite value and returns whether a
    /// null token in place of the first real stated the whole value.
    fn reals(&mut self, count: usize, out: &mut Vec<u8>) -> Result<bool, TransmitStopReason> {
        if self.peek() == Some(NULL_TOKEN) {
            self.stored_byte()?;
            for _ in 0..count {
                out.extend_from_slice(&NULL_REAL);
            }
            return Ok(true);
        }
        for _ in 0..count {
            out.extend_from_slice(&self.real()?);
        }
        Ok(false)
    }

    /// Writes one field element of `data_type`.
    fn element(
        &mut self,
        data_type: DataType,
        out: &mut Vec<u8>,
    ) -> Result<(), TransmitStopReason> {
        match data_type {
            DataType::Pointer => write_index(out, self.index()?)?,
            DataType::Byte => out.push(self.byte()?),
            DataType::Char => out.push(self.character()?),
            DataType::Logical => out.push(match self.character()? {
                TRUE_TOKEN => 1,
                FALSE_TOKEN => 0,
                _ => return Err(TransmitStopReason::InvalidToken),
            }),
            DataType::Short | DataType::Word => {
                let value = self.decimal()?;
                let value = u16::try_from(value)
                    .or_else(|_| i16::try_from(value).map(i16::cast_unsigned))
                    .map_err(|_| TransmitStopReason::InvalidToken)?;
                out.extend_from_slice(&value.to_be_bytes());
            }
            DataType::Integer => {
                let value = self.decimal()?;
                let value = u32::try_from(value)
                    .or_else(|_| i32::try_from(value).map(i32::cast_unsigned))
                    .map_err(|_| TransmitStopReason::InvalidToken)?;
                out.extend_from_slice(&value.to_be_bytes());
            }
            DataType::Real => out.extend_from_slice(&self.real()?),
            DataType::Vector => {
                self.reals(3, out)?;
            }
            DataType::Interval | DataType::Hvec | DataType::Box => {
                let count = match data_type {
                    DataType::Interval => 2,
                    DataType::Box => 6,
                    _ => 3,
                };
                if self.reals(count, out)? {
                    self.null_composites += 1;
                }
            }
            DataType::Unestablished(_) => return Err(TransmitStopReason::UnsupportedField),
        }
        Ok(())
    }
}

impl Encoding for Tokens<'_> {
    fn position(&mut self) -> usize {
        self.skip_line_breaks();
        self.view.position()
    }

    fn remaining(&self) -> usize {
        self.view.remaining()
    }

    fn signature(&mut self) -> Result<(), TransmitStopReason> {
        if self.stored_byte()? == TEXT_SIGNATURE {
            Ok(())
        } else {
            Err(TransmitStopReason::Header)
        }
    }

    fn string_length(&mut self, _kind: StringKind) -> Result<u32, TransmitStopReason> {
        self.unsigned()
    }

    fn string_bytes(&mut self, count: usize, out: &mut Vec<u8>) -> Result<(), TransmitStopReason> {
        if count > self.view.remaining() {
            return Err(TransmitStopReason::Truncated);
        }
        for _ in 0..count {
            out.push(self.stored_byte()?);
        }
        Ok(())
    }

    fn character(&mut self) -> Result<u8, TransmitStopReason> {
        self.stored_byte()
    }

    fn byte(&mut self) -> Result<u8, TransmitStopReason> {
        self.unsigned()
    }

    fn short(&mut self) -> Result<u16, TransmitStopReason> {
        self.unsigned()
    }

    fn integer(&mut self) -> Result<u32, TransmitStopReason> {
        self.unsigned()
    }

    fn index(&mut self) -> Result<u32, TransmitStopReason> {
        self.unsigned()
    }

    fn elements(
        &mut self,
        data_type: DataType,
        count: usize,
        out: &mut Vec<u8>,
    ) -> Result<(), TransmitStopReason> {
        for _ in 0..count {
            self.element(data_type, out)?;
        }
        Ok(())
    }
}

/// The bytes of one decimal token.
struct NumberToken {
    bytes: [u8; MAX_NUMBER_TOKEN_BYTES],
    len: usize,
}

impl NumberToken {
    fn text(&self) -> Result<&str, TransmitStopReason> {
        self.bytes
            .get(..self.len)
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .ok_or(TransmitStopReason::InvalidToken)
    }

    fn integer(&self) -> Result<i64, TransmitStopReason> {
        self.text()?
            .parse()
            .map_err(|_| TransmitStopReason::InvalidToken)
    }

    fn real(&self) -> Result<f64, TransmitStopReason> {
        self.text()?
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
            .ok_or(TransmitStopReason::InvalidToken)
    }
}

#[cfg(test)]
mod tests;
