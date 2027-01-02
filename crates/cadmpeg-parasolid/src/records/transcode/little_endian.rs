// SPDX-License-Identifier: Apache-2.0
//! The little-endian encodings of the transmit grammar.
//!
//! The bare-binary form (`parasolid.md` §1.1) keeps the biased index words of
//! the neutral-binary form. The native binary form (§9) stores each logical
//! index as a u32 and the description length as a u16.

#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

use super::{transcode, write_index, Encoding, StringKind, Transcoded, TransmitStopReason as Stop};
use crate::records::DataType;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LittleEndianForm {
    /// `parasolid.md` §1.1.
    Bare,
    /// `parasolid.md` §9.
    Native,
}

impl LittleEndianForm {
    pub(crate) const fn signature(self) -> u8 {
        match self {
            Self::Bare => b'B',
            Self::Native => 0x41,
        }
    }
}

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

/// Read `stream` into the neutral-binary encoding.
///
/// When the walk reaches the terminator, the unread tail is appended. A stop
/// leaves that tail out; the caller decides whether a stop is an error.
pub(crate) fn transcode_to_vec(
    stream: &[u8],
    form: LittleEndianForm,
) -> Result<(Vec<u8>, Transcoded), CodecError> {
    let mut source = LittleEndian::new(stream, form);
    let mut out = Vec::new();
    // discarded-value: best-effort preallocation bounded by caller stream.len()
    let _ = out.try_reserve(stream.len());
    let transcoded = transcode(&mut source, |bytes| {
        out.extend_from_slice(bytes);
        Ok(())
    })?;
    if transcoded.stop.is_none() {
        out.extend_from_slice(source.view.unread());
    }
    Ok((out, transcoded))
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

    fn transmit_flag(&mut self) -> Result<u8, Stop> {
        self.byte()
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
        let (width, words): (usize, usize) = match data_type {
            DataType::Pointer | DataType::Tag => {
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
        let bytes = words
            .checked_mul(width)
            .and_then(|element_width| count.checked_mul(element_width))
            .and_then(|length| self.view.take(length))
            .ok_or(Stop::Truncated)?;
        for value in bytes.chunks_exact(width) {
            out.extend(value.iter().rev());
        }
        Ok(())
    }

    fn allows_user_fields(&self) -> bool {
        true
    }
}
