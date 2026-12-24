// SPDX-License-Identifier: Apache-2.0
//! The little-endian encodings of the transmit grammar.
//!
//! The bare-binary form (`parasolid.md` §1.1) keeps the biased index words of
//! the neutral-binary form. The native binary form (§9) stores each logical
//! index as a u32 and the description length as a u16.

use cadmpeg_core::decode::View;

use super::{write_index, Encoding, StringKind, TransmitStopReason as Stop};
use crate::records::DataType;

/// Which little-endian form a stream has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LittleEndianForm {
    /// `parasolid.md` §1.1.
    Bare,
    /// `parasolid.md` §9.
    Native,
}

impl LittleEndianForm {
    /// The first byte of a stream of this form.
    pub(crate) const fn signature(self) -> u8 {
        match self {
            Self::Bare => b'B',
            Self::Native => 0x41,
        }
    }
}

/// A little-endian transmit stream.
pub(crate) struct LittleEndian<'a> {
    pub(crate) view: View<'a>,
    form: LittleEndianForm,
}

impl<'a> LittleEndian<'a> {
    pub(crate) fn new(stream: &'a [u8], form: LittleEndianForm) -> Self {
        Self {
            view: View::over_retained(stream),
            form,
        }
    }
}

impl Encoding for LittleEndian<'_> {
    fn position(&mut self) -> usize {
        self.view.position()
    }

    fn remaining(&self) -> usize {
        self.view.remaining()
    }

    fn signature(&mut self) -> Result<(), Stop> {
        (self.view.u8() == Some(self.form.signature()))
            .then_some(())
            .ok_or(Stop::Header)
    }

    fn string_length(&mut self, kind: StringKind) -> Result<u32, Stop> {
        match (kind, self.form) {
            (StringKind::Short, _) => self.byte().map(u32::from),
            (StringKind::Description, LittleEndianForm::Native) => self.short().map(u32::from),
            (StringKind::Description | StringKind::SchemaToken, _) => self.integer(),
        }
    }

    fn string_bytes(&mut self, count: usize, out: &mut Vec<u8>) -> Result<(), Stop> {
        out.extend_from_slice(self.view.take(count).ok_or(Stop::Truncated)?);
        Ok(())
    }

    fn character(&mut self) -> Result<u8, Stop> {
        self.byte()
    }

    fn byte(&mut self) -> Result<u8, Stop> {
        self.view.u8().ok_or(Stop::Truncated)
    }

    fn short(&mut self) -> Result<u16, Stop> {
        self.view.u16_le().ok_or(Stop::Truncated)
    }

    fn integer(&mut self) -> Result<u32, Stop> {
        self.view.u32_le().ok_or(Stop::Truncated)
    }

    fn index(&mut self) -> Result<u32, Stop> {
        match self.form {
            LittleEndianForm::Bare => {
                let mut truncated = false;
                let mut word = || {
                    let word = self.view.i16_le();
                    truncated |= word.is_none();
                    word
                };
                crate::pointer::from_words(&mut word)
                    .and_then(|encoded| encoded.checked_sub(1))
                    .ok_or(if truncated {
                        Stop::Truncated
                    } else {
                        Stop::InvalidToken
                    })
            }
            LittleEndianForm::Native => self.integer(),
        }
    }

    fn elements(
        &mut self,
        data_type: DataType,
        count: usize,
        out: &mut Vec<u8>,
    ) -> Result<(), Stop> {
        let (width, words) = match data_type {
            DataType::Pointer => {
                for _ in 0..count {
                    let index = self.index()?;
                    write_index(out, index)?;
                }
                return Ok(());
            }
            DataType::Byte | DataType::Char | DataType::Logical => {
                return self.string_bytes(count, out);
            }
            DataType::Short | DataType::Word => (2, 1),
            DataType::Integer => (4, 1),
            DataType::Real => (8, 1),
            DataType::Interval => (8, 2),
            DataType::Vector | DataType::Hvec => (8, 3),
            DataType::Box => (8, 6),
            DataType::Unestablished(_) => return Err(Stop::UnsupportedField),
        };
        let bytes = count
            .checked_mul(words * width)
            .and_then(|length| self.view.take(length))
            .ok_or(Stop::Truncated)?;
        for value in bytes.chunks_exact(width) {
            out.extend(value.iter().rev());
        }
        Ok(())
    }
}
