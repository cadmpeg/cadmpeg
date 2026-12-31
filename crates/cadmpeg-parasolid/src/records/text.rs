// SPDX-License-Identifier: Apache-2.0
//! The text transmit form (`parasolid.md` §3.2) read into the neutral-binary
//! stream of §1 and §2.
//!
//! The text form states the same header values, schema declarations, and node
//! fields as the binary form, in the same order, as tokens. [`read`] writes
//! each token as its binary encoding, so the node framing, field access, and
//! decode of the binary form apply to the result unchanged.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::transcode::{
    self, transcode, write_index, Encoding, StringKind, TransmitStop, TransmitStopReason,
};
use super::DataType;
use crate::records::fields::NULL_REAL_BYTES;
use cadmpeg_core::decode::{DecodeContext, ExpandSpec, View};
use cadmpeg_core::CodecError;

// resource-cap: MAX_NUMBER_TOKEN_BYTES = 1
const MAX_NUMBER_TOKEN_BYTES: usize = 32;

const TEXT_SIGNATURE: u8 = b'T';

const SEPARATOR: u8 = b' ';

const NULL_TOKEN: u8 = b'?';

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
    /// Declared count of user-field words skipped after each node.
    pub user_field_words: u32,
    /// Whether any skipped user-field word was nonzero.
    pub nonzero_user_fields: bool,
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
    /// Real tokens whose decimal separator is a comma rather than a period.
    pub comma_decimals: usize,
}

impl TextAssumptions {
    /// Whether any reading applied an assumed encoding.
    #[must_use]
    pub const fn any(self) -> bool {
        self.transmit_flags > 0
            || self.new_types > 0
            || self.null_composites > 0
            || self.comma_decimals > 0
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
        user_field_words: read.user_field_words,
        nonzero_user_fields: read.nonzero_user_fields,
        assumed: TextAssumptions {
            transmit_flags: read.transmit_flags,
            new_types: read.new_types,
            null_composites: tokens.null_composites,
            comma_decimals: tokens.comma_decimals,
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

struct Tokens<'v> {
    view: View<'v>,
    null_composites: usize,
    comma_decimals: usize,
}

impl<'v> Tokens<'v> {
    fn new(view: View<'v>) -> Self {
        Self {
            view,
            null_composites: 0,
            comma_decimals: 0,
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

    fn number(&mut self) -> Result<NumberToken, TransmitStopReason> {
        let mut token = NumberToken {
            bytes: [0; MAX_NUMBER_TOKEN_BYTES],
            len: 0,
        };
        let mut saw_dot = false;
        let mut saw_comma = false;
        loop {
            self.skip_line_breaks();
            let Some(byte) = self.view.u8() else {
                break;
            };
            if byte == SEPARATOR {
                break;
            }
            if byte == b'.' {
                if saw_comma {
                    return Err(TransmitStopReason::InvalidToken);
                }
                saw_dot = true;
            } else if byte == b',' {
                if saw_dot || saw_comma {
                    return Err(TransmitStopReason::InvalidToken);
                }
                saw_comma = true;
            } else if !(byte.is_ascii_digit() || matches!(byte, b'-' | b'+' | b'e' | b'E')) {
                return Err(TransmitStopReason::InvalidToken);
            }
            let slot = token
                .bytes
                .get_mut(token.len)
                .ok_or(TransmitStopReason::InvalidToken)?;
            *slot = byte;
            token.len = token
                .len
                .checked_add(1)
                .ok_or(TransmitStopReason::InvalidToken)?;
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

    fn real(&mut self) -> Result<[u8; 8], TransmitStopReason> {
        if self.peek() == Some(NULL_TOKEN) {
            self.stored_byte()?;
            return Ok(NULL_REAL_BYTES);
        }
        let (value, used_comma) = self.number()?.real()?;
        if used_comma {
            self.comma_decimals = self
                .comma_decimals
                .checked_add(1)
                .ok_or(TransmitStopReason::InvalidToken)?;
        }
        Ok(value.to_be_bytes())
    }

    fn reals(&mut self, count: usize, out: &mut Vec<u8>) -> Result<bool, TransmitStopReason> {
        if self.peek() == Some(NULL_TOKEN) {
            self.stored_byte()?;
            for _ in 0..count {
                out.extend_from_slice(&NULL_REAL_BYTES);
            }
            return Ok(true);
        }
        for _ in 0..count {
            out.extend_from_slice(&self.real()?);
        }
        Ok(false)
    }

    fn element(
        &mut self,
        data_type: DataType,
        out: &mut Vec<u8>,
    ) -> Result<(), TransmitStopReason> {
        match data_type {
            DataType::Pointer | DataType::Tag => write_index(out, self.index()?)?,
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
                    self.null_composites = self
                        .null_composites
                        .checked_add(1)
                        .ok_or(TransmitStopReason::InvalidToken)?;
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

    fn transmit_flag(&mut self) -> Result<u8, TransmitStopReason> {
        match self.character()? {
            TRUE_TOKEN => Ok(1),
            FALSE_TOKEN => Ok(0),
            _ => Err(TransmitStopReason::InvalidToken),
        }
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

    fn allows_user_fields(&self) -> bool {
        true
    }
}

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

    fn real(&self) -> Result<(f64, bool), TransmitStopReason> {
        let raw = self
            .bytes
            .get(..self.len)
            .ok_or(TransmitStopReason::InvalidToken)?;
        if let Some(comma) = raw.iter().position(|byte| *byte == b',') {
            let mut normalized = [0_u8; MAX_NUMBER_TOKEN_BYTES];
            let slice = cadmpeg_core::bytes::slot_mut(&mut normalized, 0, self.len)
                .map_err(|_| TransmitStopReason::InvalidToken)?;
            slice.copy_from_slice(raw);
            if let Some(slot) = slice.get_mut(comma) {
                *slot = b'.';
            }
            let value = std::str::from_utf8(slice)
                .ok()
                .and_then(|text| text.parse::<f64>().ok())
                .filter(|value| value.is_finite())
                .ok_or(TransmitStopReason::InvalidToken)?;
            return Ok((value, true));
        }
        let value = self
            .text()?
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
            .ok_or(TransmitStopReason::InvalidToken)?;
        Ok((value, false))
    }
}

#[cfg(test)]
mod tests;
