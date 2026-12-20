// SPDX-License-Identifier: Apache-2.0
//! The bare-binary transmit form (`parasolid.md` §1.1).
//!
//! A bare-binary stream states the neutral-binary node sequence in
//! little-endian byte order behind a one-byte `B` signature. [`neutral_from_bare`]
//! frames the node sequence with the field lists its schema token selects and
//! rewrites each multi-byte value in big-endian order, so that every neutral
//! reader applies to the result.

use super::{base, schema_header, BaseVersion, DataType, HeaderRead};
use crate::records::read_edit_program;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use std::collections::BTreeMap;
use std::rc::Rc;

use super::SchemaPlan;

/// The neutral-binary reading of one stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BareRead {
    /// The stream does not open with a bare-binary transmit header.
    NotBare,
    /// The neutral-binary form of a node sequence that frames to its
    /// terminator.
    Neutral(Vec<u8>),
    /// The node sequence does not frame to its terminator with the field
    /// lists its schema token selects.
    Unframed {
        /// Byte offset in the bare stream where framing stopped.
        offset: usize,
    },
}

/// The neutral-binary form of the bare-binary stream `stream`.
///
/// The neutral form is one byte longer: its signature `PS` replaces the bare
/// signature `B`. Every other byte offset shifts by one.
///
/// # Errors
///
/// Returns an error when an embedded field name is outside printable ASCII.
pub fn neutral_from_bare(stream: &[u8]) -> Result<BareRead, CodecError> {
    let mut walk = Walk {
        input: View::over_retained(stream),
        out: Vec::with_capacity(stream.len()),
    };
    let Some(header) = walk.header() else {
        return Ok(BareRead::NotBare);
    };
    let body = walk.input.position();
    let (version, maximum, embedded, assumed) =
        match schema_header(&header.token, header.embedded, header.maximum, body + 1) {
            HeaderRead::Framed(header, _) | HeaderRead::Assumed(header, _) => (
                header.version,
                header.maximum,
                header.embedded,
                header.assumed,
            ),
            HeaderRead::UnestablishedBase { .. } | HeaderRead::NotPrimary => {
                return Ok(BareRead::Unframed { offset: body });
            }
        };
    let mut plans = BTreeMap::<u16, Rc<SchemaPlan>>::new();
    loop {
        let start = walk.input.position();
        let Some(kind) = walk.u16() else {
            return Ok(BareRead::Unframed { offset: start });
        };
        if kind == 1 {
            if walk.pointer() != Some(1) {
                return Ok(BareRead::Unframed { offset: start });
            }
            walk.out.extend_from_slice(walk.input.unread());
            return Ok(BareRead::Neutral(walk.out));
        }
        if kind > maximum {
            return Ok(BareRead::Unframed { offset: start });
        }
        let plan = match plans.get(&kind) {
            Some(plan) => Rc::clone(plan),
            None => {
                let plan = if embedded {
                    walk.declaration(version, kind)?
                } else {
                    match assumed {
                        Some(assumed) => base::assumed_fields(assumed.lists, kind),
                        None => base::fields(version, kind),
                    }
                    .map(|fields| super::own_definition(kind, fields))
                    .transpose()?
                };
                let Some(plan) = plan else {
                    return Ok(BareRead::Unframed { offset: start });
                };
                let plan = Rc::new(plan);
                plans.insert(kind, Rc::clone(&plan));
                plan
            }
        };
        if walk.node(&plan).is_none() {
            return Ok(BareRead::Unframed { offset: start });
        }
    }
}

/// The schema fields of a bare-binary transmit header.
struct BareHeader {
    token: String,
    embedded: bool,
    maximum: Option<u16>,
}

/// A little-endian input cursor and its big-endian output.
struct Walk<'a> {
    input: View<'a>,
    out: Vec<u8>,
}

impl Walk<'_> {
    /// Read the header: `B`, a `u32` description length and its bytes, a
    /// `u32` schema-token length and its bytes, a `u16` maximum node type in
    /// the embedded form, and the `u32` user-field size.
    fn header(&mut self) -> Option<BareHeader> {
        (self.input.u8()? == b'B').then_some(())?;
        self.out.extend_from_slice(b"PS");
        let description = usize::try_from(self.u32()?).ok()?;
        self.copy(description)?;
        let length = usize::try_from(self.u32()?).ok()?;
        let token_bytes = self.input.take(length)?;
        self.out.extend_from_slice(token_bytes);
        let token = crate::find_schema_token(token_bytes)?;
        (token.value().as_bytes() == token_bytes).then_some(())?;
        let embedded = match token.value().split('_').count() {
            3 => false,
            4 => true,
            _ => return None,
        };
        let maximum = if embedded { Some(self.u16()?) } else { None };
        self.u32()?;
        Some(BareHeader {
            token: token.value().to_owned(),
            embedded,
            maximum,
        })
    }

    /// Rewrite one node after its type: the variable count, the index, and
    /// the transmitted fields of `plan`.
    fn node(&mut self, plan: &SchemaPlan) -> Option<()> {
        let variable = if plan.fields.iter().any(|field| field.n_elements == 1) {
            Some(self.u32()?)
        } else {
            None
        };
        self.pointer().filter(|index| *index > 1)?;
        for field in plan.fields.iter().filter(|field| field.transmit) {
            let count = if field.n_elements == 1 {
                variable.unwrap_or(0)
            } else {
                field.n_elements.max(1)
            };
            let count = usize::try_from(count)
                .ok()
                .filter(|count| *count <= self.input.remaining())?;
            self.field(field.data_type, count)?;
        }
        Some(())
    }

    fn field(&mut self, data_type: DataType, count: usize) -> Option<()> {
        let (width, words) = match data_type {
            DataType::Pointer => {
                for _ in 0..count {
                    self.pointer().filter(|value| *value != 0)?;
                }
                return Some(());
            }
            DataType::Byte | DataType::Char | DataType::Logical => {
                return self.copy(count);
            }
            DataType::Short | DataType::Word => (2, 1),
            DataType::Integer => (4, 1),
            DataType::Real => (8, 1),
            DataType::Interval => (8, 2),
            DataType::Vector | DataType::Hvec => (8, 3),
            DataType::Box => (8, 6),
            DataType::Unestablished(_) => return None,
        };
        let values = count.checked_mul(words)?;
        let bytes = self.input.take(values.checked_mul(width)?)?;
        for value in bytes.chunks_exact(width) {
            self.out.extend(value.iter().rev());
        }
        Some(())
    }

    /// Rewrite the first-use declaration of `kind` after its type and return
    /// the field list it establishes.
    fn declaration(
        &mut self,
        version: BaseVersion,
        kind: u16,
    ) -> Result<Option<SchemaPlan>, CodecError> {
        let Some(count) = self.input.u8() else {
            return Ok(None);
        };
        self.out.push(count);
        let declared = self.out.len();
        let rewritten = match base::fields(version, kind) {
            _ if count == 255 => Some(()),
            Some(_) => self.edit_program(),
            None => self.type_declaration(count),
        };
        if rewritten.is_none() {
            return Ok(None);
        }
        let mut view = View::over_retained(&self.out);
        if view.seek(declared).is_none() {
            return Ok(None);
        }
        let program = read_edit_program(&mut view, version, kind, count)?;
        Ok(program
            .filter(|_| view.position() == self.out.len())
            .map(|program| program.plan().clone()))
    }

    fn edit_program(&mut self) -> Option<()> {
        loop {
            let opcode = self.input.u8()?;
            self.out.push(opcode);
            match opcode {
                b'Z' => return Some(()),
                b'I' | b'A' => self.descriptor()?,
                _ => {}
            }
        }
    }

    fn type_declaration(&mut self, count: u8) -> Option<()> {
        self.short_string()?;
        self.short_string()?;
        for _ in 0..count {
            self.descriptor()?;
        }
        Some(())
    }

    /// Rewrite one field declaration: name, pointer class, extent, the type
    /// of a non-pointer field, and the transmit flag of a variable field.
    fn descriptor(&mut self) -> Option<()> {
        self.short_string()?;
        let class = self.u16()?;
        let extent = self.pointer()?;
        if class == 0 {
            self.short_string()?;
        }
        if extent == 2 {
            self.copy(1)?;
        }
        Some(())
    }

    fn short_string(&mut self) -> Option<()> {
        let count = self.input.u8()?;
        self.out.push(count);
        self.copy(usize::from(count))
    }

    fn copy(&mut self, count: usize) -> Option<()> {
        let bytes = self.input.take(count)?;
        self.out.extend_from_slice(bytes);
        Some(())
    }

    fn u16(&mut self) -> Option<u16> {
        let value = self.input.u16_le()?;
        self.out.extend_from_slice(&value.to_be_bytes());
        Some(value)
    }

    fn u32(&mut self) -> Option<u32> {
        let value = self.input.u32_le()?;
        self.out.extend_from_slice(&value.to_be_bytes());
        Some(value)
    }

    /// Rewrite one encoded pointer and return its encoded value: one `i16`
    /// word, or a negative remainder word and a positive quotient word.
    fn pointer(&mut self) -> Option<u32> {
        let mut at = self.out.len();
        let first = self.input.i16_le()?;
        self.out.extend_from_slice(&first.to_be_bytes());
        if first < 0 {
            let quotient = self.input.i16_le()?;
            self.out.extend_from_slice(&quotient.to_be_bytes());
        }
        crate::pointer::read_at(&self.out, &mut at)
    }
}

#[cfg(test)]
mod tests;
