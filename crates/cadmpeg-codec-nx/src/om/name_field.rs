// SPDX-License-Identifier: Apache-2.0
//! Bounded graphic names with a type-free leading or compact-typed frame.

use super::compact::{CompactIndexAtom, CompactIndexTarget, PositionedIndex};
use cadmpeg_core::decode::u64_from_index;
use std::ops::Add;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Form<O, T> {
    Leading,
    Typed {
        offset: O,
        code: CompactIndexTarget<T>,
    },
}

/// A complete name frame. The type-free form starts at payload offset zero.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NameField<S, O = u64, T = Option<u64>> {
    form: Form<O, T>,
    value: S,
}

impl<S: AsRef<str>, O: Copy + From<u8> + Add<Output = O>, T> NameField<S, O, T> {
    pub(crate) fn offset(&self) -> O {
        match self.form {
            Form::Leading => O::from(0),
            Form::Typed { offset, .. } => offset,
        }
    }

    pub(crate) fn code(&self) -> Option<PositionedIndex<'_, T, O>> {
        match &self.form {
            Form::Leading => None,
            Form::Typed { offset, code } => Some(PositionedIndex {
                atom: code.atom,
                target: &code.target,
                offset: *offset + O::from(1),
            }),
        }
    }

    pub(crate) fn value(&self) -> &str {
        self.value.as_ref()
    }
}

impl<T> NameField<String, u64, T> {
    pub(crate) fn new(
        value: String,
        offset: u64,
        code: Option<CompactIndexTarget<T>>,
    ) -> Result<Self, &'static str> {
        let text = value.as_str();
        if text.is_empty() || text.len() > 253 || !text.bytes().all(|byte| byte.is_ascii_graphic())
        {
            return Err("value: expected 1..=253 graphic ASCII bytes");
        }
        let form = match code {
            None if offset == 0 => Form::Leading,
            None => return Err("payload_offset: payload-leading name must start at zero"),
            Some(code) => {
                let byte_len = 4
                    + cadmpeg_core::decode::u64_from_index(code.atom.raw().len())
                    + cadmpeg_core::decode::u64_from_index(text.len());
                offset
                    .checked_add(byte_len)
                    .ok_or("payload_offset: name frame extent overflow")?;
                Form::Typed { offset, code }
            }
        };
        Ok(Self { form, value })
    }
}

impl NameField<&str, usize, ()> {
    /// The field with its own copy of the name.
    pub(crate) fn into_owned(self) -> NameField<String, usize, ()> {
        NameField {
            form: self.form,
            value: self.value.to_owned(),
        }
    }
}

impl NameField<String, usize, ()> {
    pub(crate) fn into_native(
        self,
        source_offset: impl FnOnce(u64) -> Option<u64>,
    ) -> Option<NameField<String>> {
        let offset = u64::try_from(self.offset()).ok()?;
        let code = self.code().map(|code| CompactIndexTarget {
            atom: code.atom,
            target: source_offset(u64_from_index(code.offset)),
        });
        NameField::new(self.value, offset, code).ok()
    }
}

/// Decode exact `66, compact_type, 03, declared_len, text, 00` fields.
pub(crate) fn scan(bytes: &[u8]) -> Vec<NameField<&str, usize, ()>> {
    let mut fields = Vec::new();
    if bytes.first() == Some(&3) {
        if let Some(value) = name_text(bytes, 1) {
            fields.push(NameField {
                form: Form::Leading,
                value,
            });
        }
    }
    for start in bytes
        .len()
        .checked_sub(5)
        .into_iter()
        .flat_map(|last| 0..last)
    {
        if bytes[start] != 0x66 {
            continue;
        }
        let Some(atom) = bytes.get(start + 1..).and_then(CompactIndexAtom::read) else {
            continue;
        };
        let marker = start + 1 + atom.raw().len();
        if bytes.get(marker) != Some(&3) {
            continue;
        }
        let Some(value) = name_text(bytes, marker + 1) else {
            continue;
        };
        fields.push(NameField {
            form: Form::Typed {
                offset: start,
                code: atom.into(),
            },
            value,
        });
    }
    fields
}

fn name_text(bytes: &[u8], length_offset: usize) -> Option<&str> {
    let text_len = usize::from(bytes.get(length_offset).copied()?.checked_sub(2)?);
    let text_start = length_offset.checked_add(1)?;
    let text_end = text_start.checked_add(text_len)?;
    let text = bytes.get(text_start..text_end)?;
    if text.is_empty() || !text.iter().all(u8::is_ascii_graphic) || bytes.get(text_end) != Some(&0)
    {
        return None;
    }
    std::str::from_utf8(text).ok()
}
